//! End-to-end dispatch tests for `mentisdb::cli` (`src/cli/mod.rs`), covering
//! subcommand classification, help routing, error exit codes, `bearertoken`,
//! `add`, `backup`, `restore`, `migrate`, `key`, `cert`, `setup`, and remote
//! command dispatch.
#![cfg(feature = "server")]

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::Router;
use mentisdb::cli::{
    bearer_authorization_header, is_subcommand, parse_args, run_with_io, CliCommand,
    BEARER_TOKEN_ENV, REMOTE_GROUP_SUMMARIES,
};
use mentisdb::integrations::IntegrationKind;
use mentisdb::operator::DataDirLock;
use mentisdb::{MentisDb, ThoughtInput, ThoughtType};
use std::io::Cursor;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

fn run_cli<I, T>(args: I, stdin: &str) -> (ExitCode, String, String)
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString>,
{
    let mut input = Cursor::new(stdin.as_bytes());
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_with_io(args, &mut input, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).expect("utf-8 stdout"),
        String::from_utf8(err).expect("utf-8 stderr"),
    )
}

fn is_exit(code: ExitCode, expected: u8) -> bool {
    format!("{code:?}") == format!("{:?}", ExitCode::from(expected))
}

#[test]
fn is_subcommand_matches_local_commands_and_remote_groups_only() {
    for local in [
        "setup",
        "wizard",
        "add",
        "backup",
        "restore",
        "bearertoken",
        "cert",
        "key",
        "migrate",
    ] {
        assert!(
            is_subcommand(local),
            "expected local subcommand '{local}' to be recognized"
        );
    }

    for &(group, _) in REMOTE_GROUP_SUMMARIES {
        assert!(
            is_subcommand(group),
            "expected remote group '{group}' to be recognized"
        );
    }

    for non_sub in ["--headless", "--help", "-h", "--mode", "", "not-a-command"] {
        assert!(
            !is_subcommand(non_sub),
            "expected '{non_sub}' not to be treated as a subcommand"
        );
    }
}

#[test]
fn help_routes_return_success_and_expected_sections() {
    let cases: &[(&[&str], &str)] = &[
        (&["mentisdb"], "mentisdb CLI"),
        (&["mentisdb", "--help"], "mentisdb CLI"),
        (&["mentisdb", "setup", "--help"], "mentisdb setup"),
        (&["mentisdb", "wizard", "--help"], "mentisdb wizard"),
        (&["mentisdb", "add", "--help"], "mentisdb add"),
        (&["mentisdb", "key"], "mentisdb key generate"),
        (&["mentisdb", "key", "--help"], "mentisdb key generate"),
        (&["mentisdb", "migrate"], "mentisdb migrate"),
        (&["mentisdb", "migrate", "--help"], "mentisdb migrate"),
        (&["mentisdb", "backup", "--help"], "mentisdb backup"),
        (&["mentisdb", "restore", "--help"], "mentisdb restore"),
        (&["mentisdb", "bearertoken"], "Manage bearer tokens"),
        (
            &["mentisdb", "bearertoken", "--help"],
            "Manage bearer tokens",
        ),
        (&["mentisdb", "cert", "--help"], "mentisdb cert"),
        (&["mentisdb", "thought", "--help"], "thought"),
        (&["mentisdb", "help", "thought"], "thought"),
    ];

    for (argv, needle) in cases {
        let (code, stdout, stderr) = run_cli(argv.iter().copied(), "");
        assert!(
            is_exit(code, 0),
            "{argv:?} failed with {code:?}: stderr={stderr}"
        );
        assert!(stderr.is_empty(), "{argv:?} wrote stderr: {stderr}");
        assert!(
            stdout.contains(needle),
            "{argv:?} stdout missing '{needle}':\n{stdout}"
        );
    }
}

#[test]
fn unknown_command_and_bad_daemon_command_exit_2_with_distinct_stderr() {
    let (code, stdout, stderr) = run_cli(["mentisdb", "definitely-unknown-cmd"], "");
    assert!(is_exit(code, 2), "expected exit 2, got {code:?}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("Unknown subcommand"));
    assert!(
        stderr.contains("mentisdb CLI"),
        "non-daemon parse error should include overview help: {stderr}"
    );

    let (code, stdout, stderr) = run_cli(["mentisdb", "thought", "definitely-unknown-sub"], "");
    assert!(is_exit(code, 2), "expected exit 2, got {code:?}");
    assert!(stdout.is_empty());
    assert!(
        !stderr.contains("mentisdb CLI"),
        "daemon command parse error should omit full CLI overview: {stderr}"
    );
}

#[test]
fn bearertoken_create_list_filter_revoke_remove_and_error_paths() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().to_str().unwrap();

    // Empty store lists cleanly.
    let (code, out, err) = run_cli(["mentisdb", "bearertoken", "list", "--dir", dir], "");
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("No bearer tokens."), "{out}");

    // Create global and chain-scoped tokens.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "create",
            "--global",
            "admin-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("alias: admin-tok"), "{out}");
    assert!(out.contains("scope: global"), "{out}");
    assert!(out.contains("token: "), "{out}");
    assert!(out.contains("export MENTISDB_MCP_TOKEN=\""), "{out}");

    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "create",
            "--chain",
            "alpha",
            "--chain",
            "beta",
            "pair-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("alias: pair-tok"), "{out}");

    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "create",
            "--chain",
            "gamma",
            "gamma-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");

    // Duplicate alias fails with exit 1.
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "create",
            "--global",
            "admin-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 1), "expected exit 1, got {code:?}");
    assert!(err.contains("bearertoken failed:"), "{err}");

    // Unfiltered list renders table header and all 3 active rows.
    let (code, out, err) = run_cli(["mentisdb", "bearertoken", "list", "--dir", dir], "");
    assert!(is_exit(code, 0), "{err}");
    assert!(
        out.contains("alias") && out.contains("last_used_at"),
        "{out}"
    );
    assert!(out.contains("admin-tok") && out.contains("active"), "{out}");
    assert!(out.contains("pair-tok"), "{out}");
    assert!(out.contains("gamma-tok"), "{out}");

    // Global filter excludes chain-scoped tokens.
    let (code, out, err) = run_cli(
        ["mentisdb", "bearertoken", "list", "--global", "--dir", dir],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("admin-tok"), "{out}");
    assert!(!out.contains("pair-tok"), "{out}");
    assert!(!out.contains("gamma-tok"), "{out}");

    // Multi-chain filter matches global + pair-tok, excludes gamma-tok.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "list",
            "--chain",
            "alpha",
            "--chain",
            "beta",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("admin-tok"), "{out}");
    assert!(out.contains("pair-tok"), "{out}");
    assert!(!out.contains("gamma-tok"), "{out}");

    // Revoke marks status as revoked while keeping audit row.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "revoke",
            "pair-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("revoked bearer token: pair-tok"), "{out}");

    let (code, out, err) = run_cli(["mentisdb", "bearertoken", "list", "--dir", dir], "");
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("revoked"), "{out}");

    // Revoking an unknown alias fails with exit 1.
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "revoke",
            "no-such-token",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(err.contains("bearertoken failed:"), "{err}");

    // Remove deletes tokens permanently.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "remove",
            "pair-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("deleted bearer token: pair-tok"), "{out}");

    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "remove",
            "admin-tok",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");

    // Filter with no matching tokens prints empty message.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "list",
            "--chain",
            "unmatched-chain",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("No bearer tokens."), "{out}");

    // Removing unknown alias fails with exit 1.
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "bearertoken",
            "remove",
            "no-such-token",
            "--dir",
            dir,
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(err.contains("bearertoken failed:"), "{err}");
}

#[test]
fn setup_cert_key_and_migrate_dispatch_cover_ok_false_and_error_paths() {
    let tmp = tempdir().unwrap();

    // setup --dry-run succeeds without mutating files.
    let (code, out, err) = run_cli(["mentisdb", "setup", "codex", "--dry-run"], "");
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("MentisDB setup plan"), "{out}");
    assert!(out.contains("Codex"), "{out}");

    // cert creates cert.pem & key.pem; passing a regular file as --out-dir fails with exit 1.
    let tls_dir = tmp.path().join("tls");
    let tls_arg = tls_dir.to_str().unwrap();
    let (code, _, err) = run_cli(
        ["mentisdb", "cert", "--out-dir", tls_arg, "--no-env-update"],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(tls_dir.join("cert.pem").exists());
    assert!(tls_dir.join("key.pem").exists());

    let blocker = tmp.path().join("not-a-dir");
    std::fs::write(&blocker, b"file").unwrap();
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "cert",
            "--out-dir",
            blocker.to_str().unwrap(),
            "--no-env-update",
        ],
        "",
    );
    assert!(is_exit(code, 1), "cert with file as --out-dir must fail");
    assert!(err.contains("cert failed:"), "{err}");

    // key generate succeeds; key show on missing path fails with exit 1.
    let key_file = tmp.path().join("dispatch.key");
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "key",
            "generate",
            "--out",
            key_file.to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("public_key_hex:"), "{out}");

    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "key",
            "show",
            tmp.path().join("missing.key").to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(err.contains("key failed:"), "{err}");

    // migrate status on empty dir -> Ok(true) -> exit 0.
    let mig_dir = tmp.path().join("mig");
    std::fs::create_dir_all(&mig_dir).unwrap();
    let mig_arg = mig_dir.to_str().unwrap();
    let (code, out, err) = run_cli(["mentisdb", "migrate", "status", "--dir", mig_arg], "");
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("No chains need migration."), "{out}");

    // migrate rollback on nonexistent chain -> Err -> exit 1 with "migrate failed:".
    let (code, _, err) = run_cli(
        [
            "mentisdb", "migrate", "rollback", "--chain", "missing", "--dir", mig_arg,
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(err.contains("migrate failed:"), "{err}");

    // migrate verify on corrupted chain file -> Ok(false) -> exit 1 with FAILED on stdout.
    let corrupt_live = mentisdb::migration::MigrationPaths::new(&mig_dir, "corrupt").live;
    std::fs::write(&corrupt_live, b"not-a-valid-chain").unwrap();
    let (code, out, err) = run_cli(
        [
            "mentisdb", "migrate", "verify", "--chain", "corrupt", "--dir", mig_arg,
        ],
        "",
    );
    assert!(is_exit(code, 1), "corrupt verify must exit 1");
    assert!(out.contains("corrupt: FAILED:"), "{out}");
    assert!(err.is_empty(), "{err}");
}

#[test]
fn backup_and_restore_dispatch_cover_missing_paths_roundtrip_and_conflict_prompts() {
    let tmp = tempdir().unwrap();

    // Missing source dir fails cleanly.
    let missing_src = tmp.path().join("does-not-exist");
    let (code, _, err) = run_cli(
        ["mentisdb", "backup", "--dir", missing_src.to_str().unwrap()],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(
        err.contains("backup failed: source directory does not exist"),
        "{err}"
    );

    // Missing archive fails cleanly.
    let missing_archive = tmp.path().join("missing.mentis");
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "restore",
            missing_archive.to_str().unwrap(),
            "--dir",
            tmp.path().join("unused").to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(
        err.contains("restore failed: backup archive not found"),
        "{err}"
    );

    // Create a real temp MentisDB chain and back it up.
    let src_dir = tmp.path().join("src_data");
    std::fs::create_dir_all(&src_dir).unwrap();
    {
        let mut db = MentisDb::open_with_key(&src_dir, "cli-test-chain").unwrap();
        db.append_thought(
            "agent-cli",
            ThoughtInput::new(ThoughtType::FactLearned, "backup roundtrip fact"),
        )
        .unwrap();
    }

    let archive = tmp.path().join("snapshot.mentis");
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "backup",
            "--dir",
            src_dir.to_str().unwrap(),
            "-o",
            archive.to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 0), "backup failed: {err}");
    assert!(archive.exists());
    assert!(out.contains("Backup created:"), "{out}");
    assert!(out.contains("mentisdb version:"), "{out}");
    assert!(out.contains("operator/operator.key"), "{out}");

    // Restore into a fresh empty directory.
    let dst_dir = tmp.path().join("dst_data");
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "restore",
            archive.to_str().unwrap(),
            "--dir",
            dst_dir.to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 0), "restore failed: {err}");
    assert!(out.contains("Restore archive:"), "{out}");
    assert!(
        out.contains("Mode: preserve existing files (idempotent)"),
        "{out}"
    );
    assert!(out.contains("Restore complete."), "{out}");
    assert!(out.contains("operator/operator.key"), "{out}");

    let restored = MentisDb::open_with_key(&dst_dir, "cli-test-chain").unwrap();
    assert_eq!(restored.thoughts().len(), 1);
    assert_eq!(restored.thoughts()[0].content, "backup roundtrip fact");
    drop(restored);

    // Restoring again into the non-empty directory prompts, and goes on only for a yes.
    let address = dst_dir.join("mentisdb.rest-url");
    std::fs::write(&address, "http://127.0.0.1:1").unwrap();
    for answer in ["n\n", "cancel\n", "q\n", "yeah nah\n", "\n", ""] {
        let (code, out, err) = run_cli(
            [
                "mentisdb",
                "restore",
                archive.to_str().unwrap(),
                "--dir",
                dst_dir.to_str().unwrap(),
            ],
            answer,
        );
        assert!(is_exit(code, 0), "{err}");
        assert!(
            out.contains("Restore cancelled — no files were modified."),
            "{answer:?}: {out}"
        );
        assert!(address.exists(), "{answer:?} modified files");
    }

    // While another process uses the directory, restore says so before it asks
    // anything.
    let in_use = mentisdb::operator::DataDirLock::claim(&dst_dir).unwrap();
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "restore",
            archive.to_str().unwrap(),
            "--dir",
            dst_dir.to_str().unwrap(),
        ],
        "y\n",
    );
    drop(in_use);
    assert!(is_exit(code, 1), "{out}");
    assert!(err.contains("restore failed"), "{err}");
    assert!(!out.contains("already exist"), "{out}");

    // Answering 'y' to the conflict prompt proceeds with restore.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "restore",
            archive.to_str().unwrap(),
            "--dir",
            dst_dir.to_str().unwrap(),
        ],
        "y\n",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("Restore complete."), "{out}");

    // --overwrite reports overwrite mode and succeeds without prompt.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "restore",
            archive.to_str().unwrap(),
            "--dir",
            dst_dir.to_str().unwrap(),
            "--overwrite",
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("Mode: overwrite existing files"), "{out}");
    assert!(out.contains("Restore complete."), "{out}");

    // --yes skips the interactive conflict prompt.
    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "restore",
            archive.to_str().unwrap(),
            "--dir",
            dst_dir.to_str().unwrap(),
            "--yes",
        ],
        "",
    );
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("Restore complete."), "{out}");

    // Corrupt archive triggers list_backup_contents error -> exit 1.
    let corrupt_archive = tmp.path().join("bad.mentis");
    std::fs::write(&corrupt_archive, b"not a zip").unwrap();
    let (code, _, err) = run_cli(
        [
            "mentisdb",
            "restore",
            corrupt_archive.to_str().unwrap(),
            "--dir",
            tmp.path().join("bad_dst").to_str().unwrap(),
        ],
        "",
    );
    assert!(is_exit(code, 1));
    assert!(
        err.contains("restore failed: list_backup_contents:"),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn add_and_remote_dispatch_exercise_http_success_and_error_paths() {
    let captured: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
    let router = Router::new()
        .route(
            "/v1/thoughts",
            post(
                |State(log): State<Arc<Mutex<Vec<serde_json::Value>>>>,
                 axum::Json(body): axum::Json<serde_json::Value>| async move {
                    log.lock().unwrap().push(body);
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({ "ok": true, "index": 0 })),
                    )
                },
            ),
        )
        .route(
            "/badjson/v1/thoughts",
            post(|| async { (StatusCode::OK, "not-json") }),
        )
        .route(
            "/v1/head",
            post(|| async {
                (
                    StatusCode::OK,
                    axum::Json(serde_json::json!({ "head": null, "len": 0 })),
                )
            }),
        )
        .with_state(Arc::clone(&captured));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    // Reserve and drop a closed port to test connection-refused errors cleanly.
    let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);

    let base_url = format!("http://{addr}");
    let bad_json_url = format!("http://{addr}/badjson");
    let closed_url = format!("http://127.0.0.1:{closed_port}");

    // 1. Valid `mentisdb add` posts expected JSON body and prints pretty JSON response.
    let url = base_url.clone();
    let (code, out, err) = tokio::task::spawn_blocking(move || {
        run_cli(
            [
                "mentisdb",
                "add",
                "CLI dispatch works",
                "--type",
                "insight",
                "--scope",
                "session",
                "--tag",
                "ops",
                "--tag",
                "cli",
                "--agent",
                "agent-1",
                "--chain",
                "chain-1",
                "--url",
                &url,
            ],
            "",
        )
    })
    .await
    .unwrap();
    assert!(is_exit(code, 0), "{err}");
    let parsed_out: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed_out["ok"], true);
    {
        let recorded = captured.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0]["content"], "CLI dispatch works");
        assert_eq!(recorded[0]["thought_type"], "Insight");
        assert_eq!(recorded[0]["scope"], "session");
        assert_eq!(recorded[0]["tags"], serde_json::json!(["ops", "cli"]));
        assert_eq!(recorded[0]["agent_id"], "agent-1");
        assert_eq!(recorded[0]["chain_key"], "chain-1");
    }

    // 2. Invalid --type fails locally before HTTP.
    let url = base_url.clone();
    let (code, _, err) = tokio::task::spawn_blocking(move || {
        run_cli(
            [
                "mentisdb", "add", "bad type", "--type", "bogus", "--url", &url,
            ],
            "",
        )
    })
    .await
    .unwrap();
    assert!(is_exit(code, 1));
    assert!(err.contains("add failed:"), "{err}");
    assert!(err.contains("Unknown ThoughtType"), "{err}");

    // 3. Invalid JSON response from daemon fails with parse response error.
    let url = bad_json_url.clone();
    let (code, _, err) = tokio::task::spawn_blocking(move || {
        run_cli(["mentisdb", "add", "bad json", "--url", &url], "")
    })
    .await
    .unwrap();
    assert!(is_exit(code, 1));
    assert!(err.contains("add failed: parse response:"), "{err}");

    // 4. Connection refused for `add` fails with POST error.
    let url = closed_url.clone();
    let (code, _, err) = tokio::task::spawn_blocking(move || {
        run_cli(["mentisdb", "add", "unreachable", "--url", &url], "")
    })
    .await
    .unwrap();
    assert!(is_exit(code, 1));
    assert!(err.contains("add failed: POST"), "{err}");

    // 5. Remote daemon command succeeds against mock server and fails on closed port.
    let url = base_url.clone();
    let (code, out, err) = tokio::task::spawn_blocking(move || {
        run_cli(["mentisdb", "chain", "head", "--url", &url, "--json"], "")
    })
    .await
    .unwrap();
    assert!(is_exit(code, 0), "{err}");
    let head_json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(head_json["len"], 0);

    let url = closed_url.clone();
    let (code, _, err) = tokio::task::spawn_blocking(move || {
        run_cli(["mentisdb", "chain", "head", "--url", &url, "--json"], "")
    })
    .await
    .unwrap();
    assert!(is_exit(code, 1));
    assert!(err.contains("failed:"), "{err}");
}

#[test]
fn bearer_authorization_header_trims_and_rejects_blank_values() {
    assert_eq!(BEARER_TOKEN_ENV, "MENTISDB_BEARER_TOKEN");
    assert_eq!(bearer_authorization_header(None), None);
    assert_eq!(bearer_authorization_header(Some("")), None);
    assert_eq!(bearer_authorization_header(Some("  \t\r\n  ")), None);
    assert_eq!(
        bearer_authorization_header(Some("  secret-token \n")).as_deref(),
        Some("Bearer secret-token")
    );
}

/// `setup` accepts the canonical name of every integration there is, so a new
/// kind cannot be offered by `all` and the wizard yet refused by name.
#[test]
fn setup_parses_every_integration_kind() {
    for kind in IntegrationKind::ALL {
        let name = kind.as_str();
        match parse_args(["mentisdb", "setup", name]) {
            Ok(CliCommand::Setup(setup)) => assert_eq!(setup.integrations, [kind], "{name}"),
            other => panic!("setup {name}: {other:?}"),
        }
    }
}

/// A stand-in daemon: holds `dir`, publishes its address and answers the flush.
fn stand_in_daemon(dir: &std::path::Path, reply: &'static str) -> DataDirLock {
    let lock = DataDirLock::claim(dir).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    lock.publish_rest_addr(listener.local_addr().unwrap())
        .unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut request = [0u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = std::io::Write::write_all(&mut stream, reply.as_bytes());
        }
    });
    lock
}

const FAILED_FLUSH: &str = "HTTP/1.1 500 Internal Server Error\r\n\
    content-type: application/json\r\ncontent-length: 35\r\nconnection: close\r\n\r\n\
    {\"failed_chains\":[\"alpha\",\"bravo\"]}";

/// Backup names the chains the daemon could not flush and still writes the
/// archive, and never says they were flushed.
#[test]
fn backup_names_the_chains_the_daemon_could_not_flush() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let _daemon = stand_in_daemon(&data, FAILED_FLUSH);
    let archive = tmp.path().join("partial.mentis");

    let (code, out, err) = run_cli(
        [
            "mentisdb",
            "backup",
            "--dir",
            data.to_str().unwrap(),
            "--output",
            archive.to_str().unwrap(),
        ],
        "",
    );

    assert!(is_exit(code, 0), "{err}");
    assert!(
        out.contains("could not flush these chains: alpha, bravo"),
        "{out}"
    );
    assert!(out.contains("Recent thoughts may be missing"), "{out}");
    assert!(!out.contains("chains flushed"), "{out}");
    assert!(archive.exists());
}

/// With `--flush` a backup that cannot be flushed fails and writes no archive.
/// With no daemon there is nothing to flush, and it succeeds.
#[test]
fn backup_with_flush_fails_when_the_daemon_cannot_be_flushed() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let archive = tmp.path().join("required.mentis");
    let args = [
        "mentisdb",
        "backup",
        "--flush",
        "--dir",
        data.to_str().unwrap(),
        "--output",
        archive.to_str().unwrap(),
    ];

    let daemon = stand_in_daemon(&data, FAILED_FLUSH);
    let (code, _, err) = run_cli(args, "");
    assert!(!is_exit(code, 0), "{err}");
    assert!(err.contains("alpha, bravo"), "{err}");
    assert!(err.contains("no archive was written"), "{err}");
    assert!(!archive.exists());
    drop(daemon);

    // A directory no process has held.
    let idle = tmp.path().join("idle");
    std::fs::create_dir(&idle).unwrap();
    let mut idle_args = args;
    idle_args[4] = idle.to_str().unwrap();
    let (code, out, err) = run_cli(idle_args, "");
    assert!(is_exit(code, 0), "{err}");
    assert!(out.contains("Daemon not running"), "{out}");
    assert!(archive.exists());
}

#![cfg(feature = "server")]
//! A new thought needs content, on every path that takes one from a caller. A
//! chain that already holds an empty thought keeps working.

use std::path::Path;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::backup::{create_backup, restore_backup, BackupOptions, RestoreOptions};
use mentisdb::server::{mcp_router, rest_router, MentisDbServiceConfig};
use mentisdb::{
    MentisDb, StorageAdapterKind, ThoughtInput, ThoughtRelation, ThoughtRelationKind, ThoughtType,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const BLANK: [&str; 3] = ["", "   ", "\n\t\r\n"];
const REFUSAL: &str = "thought content is empty";

/// REST route, MCP tool and the fields a save needs besides its content.
fn save_operations() -> [(&'static str, &'static str, Value); 3] {
    [
        (
            "/v1/thoughts",
            "mentisdb_append",
            json!({"thought_type": "Insight"}),
        ),
        (
            "/v1/retrospectives",
            "mentisdb_append_retrospective",
            json!({}),
        ),
        ("/v1/bootstrap", "mentisdb_bootstrap", json!({})),
    ]
}

fn config(dir: &Path) -> MentisDbServiceConfig {
    MentisDbServiceConfig::new(dir.to_path_buf(), "default", StorageAdapterKind::Binary)
}

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap()
}

/// A chain `key` whose second of three thoughts is empty.
fn chain_with_an_empty_thought(dir: &Path, key: &str) -> MentisDb {
    let mut chain = open(dir, key);
    chain.append("red", ThoughtType::Insight, "first").unwrap();
    chain
        .append_copied_thought("red", ThoughtInput::new(ThoughtType::Insight, ""))
        .unwrap();
    chain.append("red", ThoughtType::Insight, "third").unwrap();
    chain
}

fn contents(chain: &MentisDb) -> Vec<&str> {
    chain
        .thoughts()
        .iter()
        .map(|t| t.content.as_str())
        .collect()
}

async fn post(router: &axum::Router, uri: &str, body: Value) -> (StatusCode, String) {
    let request = Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// Every save over REST and MCP refuses blank content as a client error, and a
/// refused save does not create the chain it names. The same save with content works.
#[tokio::test]
async fn a_save_without_content_is_refused_and_creates_no_chain() {
    for (route, tool, fields) in save_operations() {
        let dir = tempfile::tempdir().unwrap();
        let (rest, mcp) = (
            rest_router(config(dir.path())),
            mcp_router(config(dir.path())),
        );
        let save = |content: &str| {
            let mut body = fields.clone();
            body["chain_key"] = json!("project");
            body["agent_id"] = json!("red");
            body["content"] = json!(content);
            body
        };
        for blank in BLANK {
            let (status, reply) = post(&rest, route, save(blank)).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "{route} {blank:?}: {reply}"
            );
            assert!(reply.contains(REFUSAL), "{route}: {reply}");
            let call = json!({"tool": tool, "parameters": save(blank)});
            let (_, reply) = post(&mcp, "/tools/execute", call).await;
            assert!(reply.contains(REFUSAL), "{tool} {blank:?}: {reply}");
        }
        assert!(
            !mentisdb::load_registered_chains(dir.path())
                .unwrap()
                .chains
                .contains_key("project"),
            "{route}"
        );
        let (status, reply) = post(&rest, route, save("a thought")).await;
        assert_eq!(status, StatusCode::OK, "{route}: {reply}");
    }
}

/// Bootstrapping a chain that has thoughts writes nothing, so it needs no content.
#[tokio::test]
async fn a_bootstrap_of_a_chain_in_use_needs_no_content() {
    let dir = tempfile::tempdir().unwrap();
    drop(chain_with_an_empty_thought(dir.path(), "project"));
    let (status, reply) = post(
        &rest_router(config(dir.path())),
        "/v1/bootstrap",
        json!({"chain_key": "project", "content": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(open(dir.path(), "project").thoughts().len(), 3);
}

/// A refused replacement leaves the chain and the thought it names as they were.
#[test]
fn a_refused_replacement_leaves_the_old_thought_current() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = open(dir.path(), "project");
    let old = chain
        .append("red", ThoughtType::Decision, "keep me")
        .unwrap()
        .id;
    let head = chain.head_hash().map(str::to_string);
    for kind in [
        ThoughtRelationKind::Supersedes,
        ThoughtRelationKind::Corrects,
        ThoughtRelationKind::Invalidates,
    ] {
        for blank in BLANK {
            let input = ThoughtInput::new(ThoughtType::Decision, blank).with_relations(vec![
                ThoughtRelation {
                    kind,
                    target_id: old,
                    chain_key: None,
                    valid_at: None,
                    invalid_at: None,
                },
            ]);
            let error = chain.append_thought("red", input).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains(REFUSAL), "{error}");
        }
    }
    assert_eq!(chain.thoughts().len(), 1);
    assert_eq!(chain.head_hash().map(str::to_string), head);
    assert!(chain.to_memory_markdown(None).contains("keep me"));
    drop(chain);
    assert_eq!(contents(&open(dir.path(), "project")), ["keep me"]);
}

/// The simple append methods refuse blank content too.
#[test]
fn the_simple_append_methods_refuse_blank_content() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = open(dir.path(), "project");
    for blank in BLANK {
        assert!(chain.append("red", ThoughtType::Insight, blank).is_err());
        assert!(chain
            .append_with_refs("red", ThoughtType::Insight, blank, vec![])
            .is_err());
    }
    assert!(chain.thoughts().is_empty());
}

/// `mentisdb add`, `thought append` and `thought retro` fail on blank content,
/// given as an argument or on standard input.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_fails_on_blank_content() {
    let dir = tempfile::tempdir().unwrap();
    let router = rest_router(config(dir.path()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = router.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });

    for (command, stdin) in [
        (vec!["thought", "append", "-"], ""),
        (vec!["thought", "append", "-"], " \n"),
        (vec!["thought", "append", " "], ""),
        (vec!["thought", "retro", "-"], ""),
        (vec!["add", " "], ""),
    ] {
        let argv: Vec<String> = std::iter::once("mentisdb")
            .chain(command.iter().copied())
            .chain(["--chain", "project", "--agent", "red", "--url", &url])
            .map(str::to_string)
            .collect();
        let (code, err) = tokio::task::spawn_blocking(move || {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = mentisdb::cli::run_with_io(argv, &mut stdin.as_bytes(), &mut out, &mut err);
            (format!("{code:?}"), String::from_utf8(err).unwrap())
        })
        .await
        .unwrap();
        assert_ne!(
            code,
            format!("{:?}", std::process::ExitCode::SUCCESS),
            "{command:?}"
        );
        if command[0] == "add" {
            assert!(err.contains("400"), "{command:?}: {err}");
        } else {
            assert!(err.contains(REFUSAL), "{command:?}: {err}");
        }
    }
}

/// A markdown import skips a line that has no content and keeps the others.
#[test]
fn an_import_skips_a_line_without_content() {
    let dir = tempfile::tempdir().unwrap();
    let markdown = chain_with_an_empty_thought(dir.path(), "source").to_memory_markdown(None);
    let mut target = open(dir.path(), "target");
    target
        .import_from_memory_markdown(&markdown, "red")
        .unwrap();
    assert_eq!(contents(&target), ["first", "third"]);
}

/// A chain that holds an empty thought opens, verifies, takes new thoughts,
/// branches, and comes back from a backup.
#[test]
fn a_chain_with_a_stored_empty_thought_keeps_working() {
    let dir = tempfile::tempdir().unwrap();
    drop(chain_with_an_empty_thought(dir.path(), "project"));

    let mut chain = open(dir.path(), "project");
    assert_eq!(contents(&chain), ["first", "", "third"]);
    assert!(chain.verify_integrity());
    chain.append("red", ThoughtType::Insight, "fourth").unwrap();
    let empty = chain.thoughts()[1].id;
    drop(chain);
    let branch = MentisDb::branch_from(dir.path(), "project", empty, "fork").unwrap();
    assert!(branch.verify_integrity());
    drop(branch);

    let away = tempfile::tempdir().unwrap();
    let archive = away.path().join("chains.mbak");
    create_backup(&BackupOptions {
        source_dir: dir.path().to_path_buf(),
        output_path: Some(archive.clone()),
        flush_before_backup: false,
        include_tls: false,
    })
    .unwrap();
    let restored = away.path().join("restored");
    restore_backup(
        archive,
        restored.clone(),
        RestoreOptions { overwrite: false },
    )
    .unwrap();
    let chain = open(&restored, "project");
    assert_eq!(contents(&chain), ["first", "", "third", "fourth"]);
    assert!(chain.verify_integrity());
}

/// A merge over REST carries a stored empty thought along with the others.
#[tokio::test]
async fn a_merge_carries_a_stored_empty_thought() {
    let dir = tempfile::tempdir().unwrap();
    drop(chain_with_an_empty_thought(dir.path(), "source"));
    open(dir.path(), "target")
        .append("red", ThoughtType::Insight, "already here")
        .unwrap();
    let (status, reply) = post(
        &rest_router(config(dir.path())),
        "/v1/chains/merge",
        json!({"source_chain_key": "source", "target_chain_key": "target"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let target = open(dir.path(), "target");
    assert_eq!(contents(&target), ["already here", "first", "", "third"]);
    assert!(target.verify_integrity());
}

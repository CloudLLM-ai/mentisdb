#![cfg(feature = "server")]
//! The built `mentisdb` binary, launched for real against a temporary data
//! directory: one daemon per directory, the lock dies with the process, and the
//! offline and migration writers refuse while a daemon runs.
//!
//! Every daemon here is headless, bound to loopback with the MCP and REST ports
//! set to 0 (the OS picks free ephemeral ports) and the HTTPS and dashboard
//! listeners disabled. Nothing touches ports 9471-9475 or the user's own data
//! directory, and `HOME` points at the scratch directory too.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use mentisdb::backup::list_backup_contents;
use mentisdb::operator::DataDirLock;
use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mentisdb_daemon_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mentisdb"));
    cmd.env("MENTISDB_DIR", dir)
        .env("HOME", dir)
        .env("MENTISDB_BIND_HOST", "127.0.0.1")
        .env("MENTISDB_MCP_PORT", "0")
        .env("MENTISDB_REST_PORT", "0")
        .env("MENTISDB_HTTPS_MCP_PORT", "0")
        .env("MENTISDB_HTTPS_REST_PORT", "0")
        .env("MENTISDB_DASHBOARD_PORT", "0")
        .env_remove("MENTISDB_BEARER_TOKEN")
        .stdin(Stdio::null());
    cmd
}

/// A running daemon, killed when dropped so that a failing test leaves none.
struct Daemon(Child);

impl Daemon {
    fn id(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Start a headless daemon and wait until it reports its listeners.
fn start_daemon(dir: &Path) -> Daemon {
    spawn_daemon(&mut command(dir))
}

/// [`start_daemon`] for a command with further settings.
fn spawn_daemon(command: &mut Command) -> Daemon {
    let child = command
        .arg("--headless")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut daemon = Daemon(child);
    let stderr = daemon.0.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if line.contains("[mentisdb headless] MCP http://") {
                let _ = tx.send(());
                // Keep draining so the daemon never blocks on a full pipe.
            }
        }
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(60)).is_ok(),
        "daemon did not become ready"
    );
    daemon
}

fn run(dir: &Path, args: &[&str]) -> Output {
    run_in(Path::new("."), dir, args)
}

/// [`run`] from the working directory `cwd`.
fn run_in(cwd: &Path, dir: &Path, args: &[&str]) -> Output {
    command(dir)
        .current_dir(cwd)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn kill(mut daemon: Daemon) {
    daemon.0.kill().unwrap(); // SIGKILL on Unix: no cleanup code runs.
    daemon.0.wait().unwrap();
}

fn seed_chain(dir: &Path) {
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(dir, "vault", StorageAdapterKind::Binary).unwrap();
    chain
        .append("alice", ThoughtType::Insight, "hello")
        .unwrap();
    chain.flush().unwrap();
}

/// A second daemon on a directory in use exits nonzero and says who has it.
#[test]
fn second_daemon_on_the_same_directory_is_refused() {
    let dir = scratch("second");
    let first = start_daemon(&dir);
    let started = Instant::now();
    let second = run(&dir, &["--headless"]);
    assert!(!second.status.success(), "{}", text(&second));
    let message = text(&second);
    assert!(
        message.contains(&format!(
            "another mentisdb process (pid {}) is using {}",
            first.id(),
            dir.display()
        )),
        "{message}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "refusal is immediate"
    );
    kill(first);
}

/// SIGKILL runs no cleanup, yet a new daemon starts at once: the OS released
/// the lock, and no stale lock file blocks it.
#[test]
fn lock_is_released_when_the_daemon_is_killed() {
    let dir = scratch("kill");
    let first = start_daemon(&dir);
    assert!(dir.join("mentisdb.lock").exists());
    kill(first);
    let second = start_daemon(&dir);
    kill(second);
}

/// Offline operator commands refuse while the daemon runs, and work after.
#[test]
fn offline_operator_command_is_refused_while_the_daemon_runs() {
    let dir = scratch("offline");
    seed_chain(&dir);
    let data = dir.to_str().unwrap();
    let args = [
        "chain",
        "access",
        "set",
        "private",
        "--chain",
        "vault",
        "--offline",
        "--data-dir",
        data,
    ];
    let daemon = start_daemon(&dir);
    let refused = run(&dir, &args);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains(&format!("pid {}", daemon.id())),
        "{}",
        text(&refused)
    );
    assert!(
        !dir.join("operator").join("operator.key").exists(),
        "nothing written"
    );
    kill(daemon);
    let applied = run(&dir, &args);
    assert!(applied.status.success(), "{}", text(&applied));
}

/// The migrate CLI cannot write while the daemon owns the directory; its
/// read-only forms still work.
#[test]
fn migrate_cannot_write_while_the_daemon_runs() {
    let dir = scratch("migrate");
    seed_chain(&dir);
    let data = dir.to_str().unwrap();
    let daemon = start_daemon(&dir);
    for args in [
        vec!["migrate", "run", "--dir", data],
        vec!["migrate", "retry", "--chain", "vault", "--dir", data],
        vec!["migrate", "skip", "--chain", "vault", "--dir", data],
        vec!["migrate", "rollback", "--chain", "vault", "--dir", data],
        vec![
            "migrate",
            "purge-backups",
            "--older-than-days",
            "1",
            "--dir",
            data,
        ],
    ] {
        let out = run(&dir, &args);
        assert!(!out.status.success(), "{args:?}: {}", text(&out));
        assert!(
            text(&out).contains(&format!("pid {}", daemon.id())),
            "{args:?}: {}",
            text(&out)
        );
    }
    let status = run(&dir, &["migrate", "status", "--dir", data]);
    assert!(status.status.success(), "{}", text(&status));
    let dry = run(&dir, &["migrate", "run", "--dry-run", "--dir", data]);
    assert!(dry.status.success(), "{}", text(&dry));
    kill(daemon);
    let after = run(&dir, &["migrate", "run", "--dir", data]);
    assert!(after.status.success(), "{}", text(&after));
}

/// Backup flushes the daemon that owns the directory, whatever port it has, so
/// an archive holds a thought the daemon still buffers. Restoring elsewhere
/// does not mind that daemon; restoring into its directory does.
#[test]
fn backup_flushes_the_daemon_that_owns_the_directory() {
    let dir = scratch("backup");
    let elsewhere = scratch("backup_out");
    let daemon = spawn_daemon(command(&dir).env("MENTISDB_AUTO_FLUSH", "false"));
    let url = DataDirLock::published_rest_url(&dir).expect("the daemon publishes its address");
    for content in ["on disk or not", "still buffered"] {
        let added = run(&dir, &["add", content, "--chain", "notes", "--url", &url]);
        assert!(added.status.success(), "{}", text(&added));
    }
    let archive = elsewhere.join("flushed.mentis");
    let archive = archive.to_str().unwrap();

    let backup = run(&dir, &["backup", "--output", archive]);
    assert!(backup.status.success(), "{}", text(&backup));
    assert!(
        text(&backup).contains("chains flushed"),
        "{}",
        text(&backup)
    );

    // The daemon's address and lock stay out of the archive.
    let archived = list_backup_contents(archive.into()).unwrap();
    assert!(
        archived
            .iter()
            .all(|file| !file.relative_path.starts_with("mentisdb.")),
        "{archived:?}"
    );

    let target = elsewhere.join("restored");
    let restore = run(
        &dir,
        &["restore", archive, "--dir", target.to_str().unwrap()],
    );
    assert!(restore.status.success(), "{}", text(&restore));
    let chain = MentisDb::open_with_key(&target, "notes").unwrap();
    assert_eq!(chain.thoughts().len(), 2);

    let refused = run(&dir, &["restore", archive, "--yes"]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains(&format!("pid {}", daemon.id())),
        "{}",
        text(&refused)
    );

    // A directory no daemon holds is read as it is.
    let idle = elsewhere.join("idle");
    seed_chain(&idle);
    let other = run(
        &dir,
        &[
            "backup",
            "--dir",
            idle.to_str().unwrap(),
            "--output",
            elsewhere.join("idle.mentis").to_str().unwrap(),
        ],
    );
    assert!(
        text(&other).contains("Daemon not running"),
        "{}",
        text(&other)
    );

    // A killed daemon leaves its address behind; nothing is sent to it.
    kill(daemon);
    assert!(dir.join("mentisdb.rest-url").exists());
    let after = run(&dir, &["backup", "--flush", "--output", archive]);
    assert!(
        text(&after).contains("Daemon not running"),
        "{}",
        text(&after)
    );
}

/// A daemon that requires tokens refuses an unauthenticated flush: backup says
/// so and still writes the archive.
#[test]
fn backup_warns_when_the_daemon_refuses_the_flush() {
    let dir = scratch("refused");
    seed_chain(&dir);
    let daemon = spawn_daemon(command(&dir).env("MENTISDB_BEARER_TOKEN_ACCESS", "true"));
    let archive = dir.join("warned.mentis");

    let backup = run(&dir, &["backup", "--output", archive.to_str().unwrap()]);

    assert!(backup.status.success(), "{}", text(&backup));
    for expected in ["HTTP 401", "Recent thoughts may be missing"] {
        assert!(text(&backup).contains(expected), "{}", text(&backup));
    }
    assert!(
        !text(&backup).contains("chains flushed"),
        "{}",
        text(&backup)
    );
    assert!(archive.exists());
    kill(daemon);
}

/// Without `--output` the archive is named after the time, and backup prints the
/// name it used even when it took longer than a second.
#[test]
fn backup_prints_the_name_of_the_archive_it_wrote() {
    let dir = scratch("named");
    let out = scratch("named_out");
    seed_chain(&dir);
    std::fs::write(
        dir.join("filler.vectors.model.json"),
        vec![b' '; 96 * 1024 * 1024],
    )
    .unwrap();

    let backup = run_in(&out, &dir, &["backup"]);

    assert!(backup.status.success(), "{}", text(&backup));
    let archives: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(archives.len(), 1, "{archives:?}");
    assert!(
        text(&backup).contains(&format!("Backup created: {}", archives[0])),
        "{archives:?} {}",
        text(&backup)
    );
}

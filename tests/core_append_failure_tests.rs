//! Regression tests for failure handling after the canonical write and for
//! concurrent derived-state flushes.

use mentisdb::search::{sidecar_wal_path, LocalTextEmbeddingProvider};
use mentisdb::{MentisDb, ThoughtType};
use std::sync::{Arc, RwLock};
use tempfile::tempdir;

/// A registry persistence failure after the thought was written must not turn
/// the append into an error (clients would retry and duplicate the thought).
#[test]
fn test_append_succeeds_when_registry_persist_fails_after_canonical_write() {
    let dir = tempdir().unwrap();
    let mut chain = MentisDb::open_with_key(dir.path(), "fail").unwrap();
    chain.append("a", ThoughtType::Finding, "first").unwrap();
    chain.flush().unwrap();

    let registry = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(".agents.json"))
        .expect("agent registry file");
    std::fs::remove_file(&registry).unwrap();
    std::fs::create_dir(&registry).unwrap();

    chain
        .append("a", ThoughtType::Finding, "second")
        .expect("derived registry failure must not fail a persisted append");
    assert_eq!(chain.thoughts().len(), 2);
    chain.flush().unwrap();
    std::fs::remove_dir(&registry).unwrap();
    drop(chain);

    let reopened = MentisDb::open_with_key(dir.path(), "fail").unwrap();
    assert_eq!(reopened.thoughts().len(), 2, "exactly one copy persisted");
}

/// When a queued derived write fails, the writes that were not yet attempted
/// are kept and flushed by the next call instead of being dropped.
#[test]
fn test_failed_derived_flush_requeues_unprocessed_writes() {
    let dir = tempdir().unwrap();
    let provider = LocalTextEmbeddingProvider::new();
    let metadata = mentisdb::search::EmbeddingProvider::metadata(&provider).clone();
    let mut chain = MentisDb::open_with_key(dir.path(), "requeue").unwrap();
    chain.manage_vector_sidecar(provider).unwrap();
    let wal = sidecar_wal_path(&chain.vector_sidecar_path(&metadata).unwrap());

    for text in ["one", "two"] {
        chain.defer_next_derived_flush();
        chain.append("a", ThoughtType::Finding, text).unwrap();
    }
    // Sabotage the first queued WAL write: a directory cannot be appended to.
    std::fs::create_dir(&wal).unwrap();
    assert!(chain.flush_pending_derived().is_err());
    std::fs::remove_dir(&wal).unwrap();

    chain.flush_pending_derived().unwrap();
    assert!(
        wal.exists(),
        "the second WAL record survived the failed flush and was written"
    );
}

/// Concurrent flushes under a shared lock serialize and all queued WAL
/// records reach disk before any caller returns.
#[test]
fn test_concurrent_flushes_do_not_lose_or_reorder_wal_records() {
    let dir = tempdir().unwrap();
    let provider = LocalTextEmbeddingProvider::new();
    let metadata = mentisdb::search::EmbeddingProvider::metadata(&provider).clone();
    let mut chain = MentisDb::open_with_key(dir.path(), "concurrent").unwrap();
    chain.manage_vector_sidecar(provider).unwrap();
    let shared = Arc::new(RwLock::new(chain));

    for round in 0..10 {
        {
            let mut guard = shared.write().unwrap();
            guard.defer_next_derived_flush();
            guard
                .append("a", ThoughtType::Finding, &format!("round {round}"))
                .unwrap();
        }
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || shared.read().unwrap().flush_pending_derived().unwrap())
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    }
    drop(shared);

    let reopened = MentisDb::open_with_key(dir.path(), "concurrent").unwrap();
    let sidecar = reopened
        .load_vector_sidecar(&metadata)
        .unwrap()
        .expect("sidecar loads (WAL digest chain intact)");
    assert_eq!(sidecar.entries.len(), 10);
}

/// Once the cause of a failed write is gone, the chain takes appends again.
#[cfg(unix)]
#[test]
fn test_a_chain_takes_appends_again_after_a_failed_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    MentisDb::open_with_key(dir.path(), "full")
        .unwrap()
        .append("a", ThoughtType::Finding, "first")
        .unwrap();
    let mut chain = MentisDb::open_with_key(dir.path(), "full").unwrap();
    let file = dir.path().join(mentisdb::chain_storage_filename(
        "full",
        mentisdb::StorageAdapterKind::Binary,
    ));
    let mode = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode));

    mode(0o400).unwrap();
    chain
        .append("a", ThoughtType::Finding, "refused")
        .unwrap_err();
    assert_eq!(chain.thoughts().len(), 1);
    assert!(chain.write_failure().is_some());
    mode(0o600).unwrap();

    chain.append("a", ThoughtType::Finding, "second").unwrap();
    assert_eq!(chain.write_failure(), None);
    chain.flush().unwrap();
    drop(chain);
    let reopened = MentisDb::open_with_key(dir.path(), "full").unwrap();
    let contents: Vec<&str> = reopened
        .thoughts()
        .iter()
        .map(|thought| thought.content.as_str())
        .collect();
    assert_eq!(contents, ["first", "second"]);
}

/// A new chain has no file before its first write; a write that fails part-way
/// must not stop it either. The part that appends runs in a process of its own,
/// under a limit on the size of the files it may write.
#[cfg(unix)]
#[test]
fn test_a_new_chain_takes_appends_after_a_write_that_failed_part_way() {
    const DIR: &str = "MENTISDB_TEST_SMALL_FILES";
    if let Ok(dir) = std::env::var(DIR) {
        let mut chain = MentisDb::open_with_key(dir, "new").unwrap();
        chain
            .append("a", ThoughtType::Finding, &"large ".repeat(20_000))
            .unwrap_err();
        chain.append("a", ThoughtType::Finding, "small").unwrap();
        return;
    }
    let dir = tempdir().unwrap();
    // The output is captured through pipes, which the limit does not apply to.
    let child = std::process::Command::new("sh")
        .args(["-c", r#"trap '' XFSZ; ulimit -f 16; exec "$0" "$@""#])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "test_a_new_chain_takes_appends_after_a_write_that_failed_part_way",
        ])
        .env(DIR, dir.path())
        // Under coverage the limit would cut the child's profile short, which
        // fails the whole report: it writes that one to its temp dir.
        .env("LLVM_PROFILE_FILE", dir.path().join("child.profraw"))
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );

    let reopened = MentisDb::open_with_key(dir.path(), "new").unwrap();
    assert_eq!(reopened.thoughts().len(), 1);
    assert_eq!(reopened.thoughts()[0].content, "small");
}

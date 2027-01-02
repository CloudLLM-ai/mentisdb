#![cfg(feature = "server")]
//! What a merge of one chain into another keeps, refuses and deletes.

use mcp::ToolProtocol;
use mentisdb::server::{MentisDbMcpProtocol, MentisDbService, MentisDbServiceConfig};
use mentisdb::{
    load_registered_chains, MentisDb, StorageAdapterKind, Thought, ThoughtInput, ThoughtRelation,
    ThoughtRelationKind, ThoughtType,
};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const KIND: StorageAdapterKind = StorageAdapterKind::Binary;

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, KIND).unwrap()
}

fn service(dir: &Path) -> Arc<MentisDbService> {
    Arc::new(MentisDbService::new(MentisDbServiceConfig::new(
        dir.into(),
        "default",
        KIND,
    )))
}

async fn merge(service: &Arc<MentisDbService>, source: &str, target: &str) -> Result<(), String> {
    let request = json!({"source_chain_key": source, "target_chain_key": target});
    MentisDbMcpProtocol::new(Arc::clone(service))
        .execute("mentisdb_merge_chains", request)
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn listed(dir: &Path) -> Vec<String> {
    let mut keys: Vec<String> = load_registered_chains(dir)
        .unwrap()
        .chains
        .into_keys()
        .collect();
    keys.sort();
    keys
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_into_a_chain_that_does_not_exist_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path(), "source")
        .append("a", ThoughtType::Insight, "kept")
        .unwrap();

    let error = merge(&service(dir.path()), "source", "tagret")
        .await
        .unwrap_err();

    assert!(error.contains("does not exist"), "{error}");
    assert_eq!(listed(dir.path()), ["source"]);
}

fn save(dir: &Path, key: &str, texts: &[&str]) {
    let mut chain = open(dir, key);
    for text in texts {
        chain.append("a", ThoughtType::Insight, text).unwrap();
    }
}

fn thoughts(dir: &Path, key: &str) -> Vec<Thought> {
    open(dir, key).thoughts().to_vec()
}

fn contents(dir: &Path, key: &str) -> Vec<String> {
    let mut contents: Vec<String> = thoughts(dir, key)
        .into_iter()
        .map(|thought| thought.content)
        .collect();
    contents.sort();
    contents
}

/// A save that reaches the source while it is being merged is refused, not
/// answered and then deleted with the chain.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_during_a_merge_is_never_lost() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), "a-source", &["moved"]);
    save(dir.path(), "target", &["there"]);
    let service = service(dir.path());
    let source = service.existing_chain_handle("a-source").await.unwrap();
    let target = service.existing_chain_handle("target").await.unwrap();

    // A reader holds the target, so the merge stops before it copies.
    let reading = target.read().await;
    let merging = tokio::spawn({
        let service = Arc::clone(&service);
        async move { merge(&service, "a-source", "target").await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let saving = tokio::spawn(async move {
        let mut chain = source.write().await;
        chain
            .append("a", ThoughtType::Insight, "late")
            .map(drop)
            .map_err(|error| error.to_string())
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(reading);

    merging.await.unwrap().unwrap();
    let saved = saving.await.unwrap();
    let kept = contents(dir.path(), "target").contains(&"late".to_string());
    assert!(
        kept || saved.is_err(),
        "the save was answered and then lost"
    );
}

#[test]
fn a_removed_chain_refuses_thoughts() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = open(dir.path(), "gone");
    chain.detach_persistence();

    let error = chain.append("a", ThoughtType::Insight, "late").unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_keeps_what_the_thoughts_say_about_each_other() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), "target", &["there"]);
    let elsewhere = Uuid::new_v4();
    let originals = {
        let mut source = open(dir.path(), "source");
        let old = source.append("a", ThoughtType::Insight, "old").unwrap().id;
        let mut newer = ThoughtInput::new(ThoughtType::Correction, "newer");
        newer.relations = vec![ThoughtRelation::new(ThoughtRelationKind::Supersedes, old)];
        newer.entity_type = Some("release".into());
        newer.source_episode = Some("episode-1".into());
        source.append_thought("a", newer).unwrap();
        let mut last = ThoughtInput::new(ThoughtType::Insight, "last");
        last.refs = vec![0];
        let mut other = ThoughtRelation::new(ThoughtRelationKind::RelatedTo, elsewhere);
        other.chain_key = Some("third".into());
        last.relations = vec![other];
        source.append_thought("a", last).unwrap();
        source.thoughts().to_vec()
    };

    merge(&service(dir.path()), "source", "target")
        .await
        .unwrap();

    let merged = thoughts(dir.path(), "target");
    let copy = |content: &str| merged.iter().find(|t| t.content == content).unwrap();
    let relation = |content: &str, kind| {
        let relations: Vec<_> = copy(content)
            .relations
            .iter()
            .filter(|relation| relation.kind == kind)
            .collect();
        assert_eq!(relations.len(), 1, "{content}: {relations:?}");
        relations[0]
    };
    let supersedes = relation("newer", ThoughtRelationKind::Supersedes);
    assert_eq!(supersedes.target_id, copy("old").id);
    assert_eq!(supersedes.chain_key, None);
    assert_eq!(copy("newer").entity_type.as_deref(), Some("release"));
    assert_eq!(copy("newer").source_episode.as_deref(), Some("episode-1"));
    assert_eq!(copy("last").refs, [copy("old").index]);
    let referenced = relation("last", ThoughtRelationKind::References);
    assert_eq!(referenced.target_id, copy("old").id);
    assert_eq!(referenced.valid_at, originals[2].relations[1].valid_at);
    let third = relation("last", ThoughtRelationKind::RelatedTo);
    assert_eq!(third.target_id, elsewhere);
    assert_eq!(third.chain_key.as_deref(), Some("third"));
}

/// The target holds what was copied before the failure, and a second try adds
/// only the rest. The first try runs under a limit on the size of files.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_that_fails_part_way_keeps_the_source_and_can_be_repeated() {
    const DIR: &str = "MENTISDB_TEST_MERGE_LIMIT";
    const NAME: &str = "a_merge_that_fails_part_way_keeps_the_source_and_can_be_repeated";
    if let Ok(dir) = std::env::var(DIR) {
        let failed = merge(&service(Path::new(&dir)), "source", "target").await;
        assert!(failed.is_err(), "the second thought does not fit");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let large = "large ".repeat(20_000);
    save(dir.path(), "source", &["small", &large]);
    save(dir.path(), "target", &["there"]);
    let child = std::process::Command::new("sh")
        .args(["-c", r#"trap '' XFSZ; ulimit -f 64; exec "$0" "$@""#])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", NAME])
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
    assert_eq!(listed(dir.path()), ["source", "target"]);
    assert_eq!(thoughts(dir.path(), "source").len(), 2);
    assert_eq!(contents(dir.path(), "target"), ["small", "there"]);

    merge(&service(dir.path()), "source", "target")
        .await
        .unwrap();

    assert_eq!(listed(dir.path()), ["target"]);
    assert_eq!(thoughts(dir.path(), "target").len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn opposite_merges_do_not_block_each_other() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), "one", &["first"]);
        save(dir.path(), "two", &["second"]);
        let service = service(dir.path());

        let both =
            async { tokio::join!(merge(&service, "one", "two"), merge(&service, "two", "one")) };
        let (a, b) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the two merges block each other");

        assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
        let survivor = listed(dir.path());
        assert_eq!(survivor.len(), 1);
        assert_eq!(contents(dir.path(), &survivor[0]), ["first", "second"]);
    }
}

/// A second try may map the agents differently, since the first changed the
/// counts that break a tie; it must still add nothing twice.
#[test]
fn copies_made_again_are_not_added_twice_under_another_agent() {
    let dir = tempfile::tempdir().unwrap();
    save(dir.path(), "source", &["first", "second"]);
    let originals = thoughts(dir.path(), "source");
    let mut target = open(dir.path(), "target");

    let added = target.append_copies(&originals, "source", true, |_| "one".into());
    assert_eq!(added.unwrap(), 2);
    let added = target.append_copies(&originals, "source", true, |_| "two".into());

    assert_eq!(added.unwrap(), 0);
    assert_eq!(target.thoughts().len(), 2);
}

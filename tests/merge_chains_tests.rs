#![cfg(feature = "server")]
//! What a merge of one chain into another keeps, refuses and deletes.

use mcp::ToolProtocol;
use mentisdb::server::{MentisDbMcpProtocol, MentisDbService, MentisDbServiceConfig};
use mentisdb::{load_registered_chains, MentisDb, StorageAdapterKind, Thought, ThoughtType};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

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

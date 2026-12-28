#![cfg(feature = "server")]
//! A chain that is being merged away is not opened again meanwhile.

use mcp::ToolProtocol;
use mentisdb::server::{MentisDbMcpProtocol, MentisDbService, MentisDbServiceConfig};
use mentisdb::{load_registered_chains, MentisDb, StorageAdapterKind, ThoughtType};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
async fn a_chain_merged_away_is_not_opened_again_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    for key in ["source", "target"] {
        MentisDb::open_with_key_and_storage_kind(dir.path(), key, StorageAdapterKind::Binary)
            .unwrap()
            .append("a", ThoughtType::Insight, key)
            .unwrap();
    }
    let service = Arc::new(MentisDbService::new(MentisDbServiceConfig::new(
        dir.path().into(),
        "target",
        StorageAdapterKind::Binary,
    )));
    let source = service.existing_chain_handle("source").await.unwrap();
    let target = service.existing_chain_handle("target").await.unwrap();

    // A reader holds the source, so the merge stops between evicting its
    // handle and deleting its files.
    let reading = source.read().await;
    let merge = tokio::spawn({
        let protocol = MentisDbMcpProtocol::new(Arc::clone(&service));
        async move {
            let request = json!({"source_chain_key": "source", "target_chain_key": "target"});
            protocol
                .execute("mentisdb_merge_chains", request)
                .await
                .map_err(|error| error.to_string())
        }
    });
    while target.read().await.thoughts().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Long enough for the merge to get from its last append to the wait.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let open = tokio::spawn({
        let service = Arc::clone(&service);
        async move { service.existing_chain_handle("source").await.is_ok() }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!open.is_finished(), "the chain was opened during the merge");
    drop(reading);

    merge.await.unwrap().unwrap();
    assert!(!open.await.unwrap(), "a deleted chain was opened");
    let registry = load_registered_chains(dir.path()).unwrap();
    assert!(!registry.chains.contains_key("source"));
}

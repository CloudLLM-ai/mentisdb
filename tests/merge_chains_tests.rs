#![cfg(feature = "server")]
//! What a merge of one chain into another keeps, refuses and deletes.

use mcp::ToolProtocol;
use mentisdb::server::{MentisDbMcpProtocol, MentisDbService, MentisDbServiceConfig};
use mentisdb::{load_registered_chains, MentisDb, StorageAdapterKind, ThoughtType};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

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

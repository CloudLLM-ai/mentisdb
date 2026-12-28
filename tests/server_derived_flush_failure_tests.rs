#![cfg(feature = "server")]
//! A failed derived-state flush after a durable append must not fail the
//! request: the thought is already in the chain, so an error would make the
//! client retry and write it twice.

use axum::body::Body;
use axum::http::{Request, StatusCode};
#[cfg(feature = "local-embeddings")]
use mentisdb::search::LocalTextEmbeddingProvider;
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::{chain_storage_filename, MentisDb, StorageAdapterKind, ThoughtType};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tower::util::ServiceExt;

async fn append(app: &axum::Router, content: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/thoughts")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"chain_key":"flush","agent_id":"t","thought_type":"Insight","content":content})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn sidecar_wal(dir: &Path) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(".json.wal"))
        .expect("the first append created the vector sidecar WAL")
}

/// Sabotaging the sidecar WAL (a directory cannot be appended to) makes the
/// post-append flush fail. The append still answers 200, the thought is stored
/// exactly once, and once the WAL is usable again the next append flushes the
/// queued record instead of losing it.
#[tokio::test]
async fn test_append_succeeds_when_the_derived_flush_fails() {
    let dir = tempfile::tempdir().unwrap();
    let app = rest_router(MentisDbServiceConfig::new(
        dir.path().to_path_buf(),
        "flush",
        StorageAdapterKind::Binary,
    ));
    assert_eq!(append(&app, "first thought").await.0, StatusCode::OK);

    let wal = sidecar_wal(dir.path());
    std::fs::remove_file(&wal).unwrap();
    std::fs::create_dir(&wal).unwrap();

    let (status, body) = append(&app, "second thought").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a durable thought must not be reported as an error: {body}"
    );
    assert_eq!(body["thought"]["content"], "second thought", "{body}");

    std::fs::remove_dir(&wal).unwrap();
    assert_eq!(append(&app, "third thought").await.0, StatusCode::OK);
    drop(app);

    let reopened = MentisDb::open_with_key(dir.path(), "flush").unwrap();
    let contents: Vec<&str> = reopened
        .thoughts()
        .iter()
        .map(|t| t.content.as_str())
        .collect();
    assert_eq!(
        contents,
        ["first thought", "second thought", "third thought"]
    );
}

async fn post(app: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn append_to(app: &axum::Router, chain: &str, content: &str) {
    let thought =
        json!({"chain_key":chain,"agent_id":"t","thought_type":"Insight","content":content});
    let (status, body) = post(app, "/v1/thoughts", thought).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// A flush that fails answers 500 and names every chain it failed for, and the
/// healthy chain still reaches disk.
#[tokio::test(flavor = "multi_thread")]
async fn test_flush_reports_the_chains_it_could_not_flush() {
    let dir = tempfile::tempdir().unwrap();
    let chains = ["healthy", "broken-a", "broken-b"];
    for chain in chains {
        let mut chain = MentisDb::open_with_key(dir.path(), chain).unwrap();
        chain.append("t", ThoughtType::Insight, "first").unwrap();
    }
    let app = rest_router(
        MentisDbServiceConfig::new(
            dir.path().to_path_buf(),
            "healthy",
            StorageAdapterKind::Binary,
        )
        .with_auto_flush(false),
    );
    for chain in chains {
        append_to(&app, chain, "buffered").await;
    }
    // The buffered records are not on disk yet, and the writer has not opened
    // the file: a directory in its place makes the flush fail.
    for chain in ["broken-a", "broken-b"] {
        let path = dir
            .path()
            .join(chain_storage_filename(chain, StorageAdapterKind::Binary));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
    }

    let (status, body) = post(&app, "/v1/admin/flush", json!({})).await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(
        body["failed_chains"],
        json!(["broken-a", "broken-b"]),
        "{body}"
    );
    // Read while the service is alive: dropping it would flush.
    let healthy = MentisDb::open_with_key(dir.path(), "healthy").unwrap();
    assert_eq!(healthy.thoughts().len(), 2);
}

/// A derived file that cannot be written does not keep buffered thoughts off
/// disk, and the flush still fails.
#[cfg(feature = "local-embeddings")]
#[test]
fn test_a_failed_derived_write_does_not_keep_thoughts_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = MentisDb::open_with_key(dir.path(), "derived").unwrap();
    chain.append("t", ThoughtType::Insight, "first").unwrap();
    chain
        .manage_vector_sidecar(LocalTextEmbeddingProvider::new())
        .unwrap();
    chain.append("t", ThoughtType::Insight, "second").unwrap();
    chain.set_auto_flush(false).unwrap();
    chain.flush().unwrap();

    let wal = sidecar_wal(dir.path());
    std::fs::remove_file(&wal).unwrap();
    std::fs::create_dir(&wal).unwrap();
    chain.defer_next_derived_flush();
    chain.append("t", ThoughtType::Insight, "third").unwrap();

    chain.flush().unwrap_err();
    let on_disk = MentisDb::open_with_key(dir.path(), "derived").unwrap();
    assert_eq!(on_disk.thoughts().len(), 3);
}

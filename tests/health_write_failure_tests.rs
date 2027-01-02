#![cfg(all(feature = "server", unix))]
//! `/health` says when a chain could not be written, without naming it.

use axum::body::Body;
use axum::http::Request;
use axum::Router;
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::{chain_storage_filename, MentisDb, StorageAdapterKind, ThoughtType};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use tower::util::ServiceExt;

async fn call(app: &Router, method: &str, path: &str, body: Value) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn health_is_degraded_until_the_failed_chain_takes_a_write() {
    let dir = tempfile::tempdir().unwrap();
    MentisDb::open_with_key(dir.path(), "secret")
        .unwrap()
        .append("a", ThoughtType::Insight, "first")
        .unwrap();
    let file = dir
        .path()
        .join(chain_storage_filename("secret", StorageAdapterKind::Binary));
    let mode = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode));
    let app = rest_router(MentisDbServiceConfig::new(
        dir.path().into(),
        "default",
        StorageAdapterKind::Binary,
    ));
    let save = json!({"chain_key": "secret", "agent_id": "a",
        "thought_type": "Insight", "content": "second"});

    mode(0o400).unwrap();
    let (status, _) = call(&app, "POST", "/v1/thoughts", save.clone()).await;
    assert_ne!(status, 200);
    let (status, health) = call(&app, "GET", "/health", Value::Null).await;
    assert_eq!((status, &health["status"]), (200, &json!("degraded")));
    assert_eq!(health["chains_with_write_failure"], 1);
    assert!(!health.to_string().contains("secret"), "{health}");

    mode(0o600).unwrap();
    let (status, body) = call(&app, "POST", "/v1/thoughts", save).await;
    assert_eq!(status, 200, "{body}");
    let (_, health) = call(&app, "GET", "/health", Value::Null).await;
    assert_eq!(health["status"], "ok");
}

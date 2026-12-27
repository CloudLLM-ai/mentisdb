#![cfg(feature = "server")]
//! A branch made over REST is set up like any chain the service opens. One test
//! in its own binary, because the webhook policy is read from the environment.

mod webhook_listener;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::StorageAdapterKind;
use serde_json::{json, Value};
use tower::util::ServiceExt;
use webhook_listener::Listener;

async fn post(app: &axum::Router, uri: &str, body: Value) -> Value {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

async fn append(app: &axum::Router, chain_key: &str, content: &str) -> Value {
    let body = json!({
        "chain_key": chain_key,
        "agent_id": "a",
        "thought_type": "Insight",
        "content": content,
    });
    post(app, "/v1/thoughts", body).await["thought"].clone()
}

#[test]
fn a_branch_made_over_rest_reaches_the_webhook_and_is_deduplicated() {
    // Before the runtime, so no other thread reads the environment meanwhile.
    std::env::set_var("MENTISDB_WEBHOOK_ALLOWED_CIDRS", "127.0.0.1/32");
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let app = rest_router(
            MentisDbServiceConfig::new(
                dir.path().to_path_buf(),
                "source",
                StorageAdapterKind::Binary,
            )
            .with_dedup_threshold(Some(0.5)),
        );
        let mut listener = Listener::start().await;
        post(
            &app,
            "/v1/webhooks",
            json!({"url": listener.url, "chain_key_filter": "fork"}),
        )
        .await;
        let point = append(&app, "source", "one").await;

        post(
            &app,
            "/v1/chains/branch",
            json!({
                "source_chain_key": "source",
                "branch_thought_id": point["id"],
                "branch_chain_key": "fork",
            }),
        )
        .await;
        let first = append(&app, "fork", "the daemon listens on port nine").await;
        let again = append(&app, "fork", "the daemon listens on port nine").await;

        listener
            .expect("fork", "the daemon listens on port nine")
            .await;
        let superseded = again["relations"].as_array().is_some_and(|relations| {
            relations
                .iter()
                .any(|r| r["kind"] == "Supersedes" && r["target_id"] == first["id"])
        });
        assert!(superseded, "{again}");
    });
}

//! An MCP `tools/call` that fails because of the request says why.
//!
//! The streamable MCP layer replaces any error that is not a `ToolError` with
//! `Internal server error (request id ...)`. Service errors are plain boxed
//! errors, so a missing skill, an unregistered uploader or a malformed request
//! all reached an agent as that same opaque message, and only the server log
//! said what had happened. A request fault must keep its message; a server
//! fault must still be hidden.
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use mentisdb::server::{standard_mcp_router, MentisDbServiceConfig};
use mentisdb::StorageAdapterKind;
use serde_json::{json, Value};
use tower::util::ServiceExt;

const CHAIN: &str = "tool-errors";

fn with_peer(mut request: Request<Body>) -> Request<Body> {
    request
        .extensions_mut()
        .insert(ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            49011,
        ))));
    request
}

/// The JSON-RPC `error` object of a failing `tools/call`.
async fn failing_call(dir: &tempfile::TempDir, tool: &str, arguments: Value) -> Value {
    std::env::set_var("MENTISDB_EMBEDDINGS", "off");
    let config =
        MentisDbServiceConfig::new(dir.path().to_path_buf(), CHAIN, StorageAdapterKind::Binary)
            .with_bearer_token_access(false);
    let (router, _events) =
        standard_mcp_router(config, std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let request = Request::builder()
        .method("POST")
        .uri("/")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}})
            .to_string(),
        ))
        .unwrap();
    let response = router.oneshot(with_peer(request)).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value.get("error").is_some(), "{tool} should fail: {value}");
    value["error"].clone()
}

fn message(error: &Value) -> &str {
    error["message"].as_str().expect("error message")
}

#[tokio::test]
async fn test_reading_a_skill_that_does_not_exist_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let error = failing_call(
        &dir,
        "mentisdb_read_skill",
        json!({"skill_id": "mentisdb-write"}),
    )
    .await;
    assert!(
        message(&error).contains("No skill 'mentisdb-write' found"),
        "{error}"
    );
    assert!(
        !message(&error).contains("Internal server error"),
        "{error}"
    );
}

#[tokio::test]
async fn test_uploading_as_an_unregistered_agent_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let error = failing_call(
        &dir,
        "mentisdb_upload_skill",
        json!({"agent_id": "norman", "content": "---\nname: x\ndescription: y\n---\nbody\n"}),
    )
    .await;
    assert!(
        message(&error).contains("No agent 'norman' is registered"),
        "{error}"
    );
    assert!(
        !message(&error).contains("Internal server error"),
        "{error}"
    );
}

#[tokio::test]
async fn test_a_malformed_request_is_an_invalid_params_error() {
    let dir = tempfile::tempdir().unwrap();
    // `skill_id` is required and the wrong type here.
    let error = failing_call(&dir, "mentisdb_read_skill", json!({"skill_id": 7})).await;
    assert_eq!(error["code"], json!(-32602), "{error}");
    assert!(
        !message(&error).contains("Internal server error"),
        "{error}"
    );
}

//! What a default daemon (bearer tokens off) lets a non-loopback peer do to the
//! global skills through REST and MCP. The dashboard refuses skill changes
//! without a PIN since 0.13.1.62; these routes are guarded only by bearer
//! tokens (`MENTISDB_BEARER_TOKEN_ACCESS`), and this test records that so the
//! release notes cannot claim otherwise. It runs in-process, with no daemon.
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use mentisdb::server::{rest_router, standard_mcp_router, MentisDbServiceConfig};
use mentisdb::{MentisDb, StorageAdapterKind};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const STRANGER: [u8; 4] = [203, 0, 113, 9];

/// One unauthenticated request from a public address.
async fn from_stranger(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(std::net::SocketAddr::from((STRANGER, 49101))));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: about {name}\n---\n\n# {name}\n\nBody of {name}.\n")
}

/// A successful MCP tool call: the body parsed, has no JSON-RPC error, and its
/// result is not an error result.
fn assert_tool_succeeded(what: &str, body: &Value) {
    assert!(body.is_object(), "{what}: not JSON: {body}");
    assert!(body["error"].is_null(), "{what}: {body}");
    assert_eq!(body["result"]["isError"], json!(false), "{what}: {body}");
}

fn tool(name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
           "params": {"name": name, "arguments": arguments}})
}

/// With bearer tokens off, a public peer can upload, deprecate, revoke and
/// delete global skills over REST and over MCP.
#[tokio::test]
async fn test_a_default_daemon_lets_a_remote_peer_change_global_skills_over_rest_and_mcp() {
    std::env::set_var("MENTISDB_EMBEDDINGS", "off");
    let dir = std::env::temp_dir().join(format!(
        "mentisdb_open_skills_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    MentisDb::open_with_key(&dir, "alpha").unwrap();
    let config = MentisDbServiceConfig::new(dir.clone(), "alpha", StorageAdapterKind::Binary);
    assert!(
        !config
            .bearer_token_access
            .load(std::sync::atomic::Ordering::Relaxed),
        "the default is no bearer tokens"
    );
    let rest = rest_router(config.clone());
    let (mcp, _events) =
        standard_mcp_router(config, std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));

    let (status, body) = from_stranger(
        &rest,
        "POST",
        "/v1/agents/upsert",
        Some(json!({"chain_key": "alpha", "agent_id": "norman", "display_name": "Norman"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // REST: upload, deprecate, revoke, delete.
    let upload = json!({"agent_id": "norman", "content": skill("Planted")});
    let (status, body) = from_stranger(&rest, "POST", "/v1/skills/upload", Some(upload)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skill"]["skill_id"], "planted");
    let named = json!({"skill_id": "planted", "reason": "test"});
    for route in ["deprecate", "revoke", "delete"] {
        let uri = format!("/v1/skills/{route}");
        let (status, body) = from_stranger(&rest, "POST", &uri, Some(named.clone())).await;
        assert_eq!(status, StatusCode::OK, "{route}: {body}");
    }

    // MCP: upload, deprecate, revoke and delete.
    let upload = tool(
        "mentisdb_upload_skill",
        json!({"agent_id": "norman", "content": skill("Planted Too")}),
    );
    let (status, body) = from_stranger(&mcp, "POST", "/", Some(upload)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_tool_succeeded("upload", &body);
    for name in ["mentisdb_deprecate_skill", "mentisdb_revoke_skill"] {
        let change = tool(name, json!({"skill_id": "planted-too", "reason": "test"}));
        let (status, body) = from_stranger(&mcp, "POST", "/", Some(change)).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        assert_tool_succeeded(name, &body);
    }
    let delete = tool("mentisdb_delete_skill", json!({"skill_id": "planted-too"}));
    let (status, body) = from_stranger(&mcp, "POST", "/", Some(delete)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_tool_succeeded("delete", &body);
    let _ = std::fs::remove_dir_all(&dir);
}

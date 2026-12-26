//! A chain-scoped token stays in its chains whatever JSON shape a request has:
//! what the authorizer cannot read as named fields must not reach a handler.
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use mentisdb::auth::BearerTokenScope;
use mentisdb::server::{mcp_router, rest_router, standard_mcp_router, MentisDbServiceConfig};
use mentisdb::{MentisDb, StorageAdapterKind, ThoughtInput, ThoughtType};
use serde_json::{json, Value};
use tower::util::ServiceExt;

struct Fixture {
    dir: tempfile::TempDir,
    config: MentisDbServiceConfig,
    /// Limited to `mine`; the server default chain is `main`.
    token: String,
    thought_id: String,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut thought_id = String::new();
    for key in ["mine", "main", "other"] {
        let mut chain = MentisDb::open_with_key(dir.path(), key).unwrap();
        let input = ThoughtInput::new(ThoughtType::Constraint, format!("first of {key}"));
        thought_id = chain.append_thought("owner", input).unwrap().id.to_string();
    }
    let config =
        MentisDbServiceConfig::new(dir.path().to_path_buf(), "main", StorageAdapterKind::Binary)
            .with_bearer_token_access(true);
    let scope = BearerTokenScope::chain("mine").unwrap();
    let token = config.bearer_token_store.create("t", scope).unwrap().token;
    Fixture {
        dir,
        config,
        token,
        thought_id,
    }
}

impl Fixture {
    fn mcp(&self) -> axum::Router {
        let localhost = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        standard_mcp_router(self.config.clone(), localhost).0
    }

    /// The other chains exist and hold exactly what they held.
    fn assert_others_unchanged(&self, after: &str) {
        for key in ["main", "other"] {
            let chain = MentisDb::open_with_key(self.dir.path(), key).unwrap();
            let contents: Vec<_> = chain.thoughts().iter().map(|t| t.content.clone()).collect();
            assert_eq!(contents, [format!("first of {key}")], "{key} after {after}");
        }
    }
}

async fn send(router: &axum::Router, uri: &str, token: &str, body: &str) -> (StatusCode, String) {
    let mut request = Request::post(uri)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("Authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let peer = std::net::SocketAddr::from(([127, 0, 0, 1], 49100));
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn mcp_arguments_must_be_an_object() {
    let fx = fixture();
    let (mcp, legacy) = (fx.mcp(), mcp_router(fx.config.clone()));
    let calls = [
        ("mentisdb_merge_chains", json!(["other", "main"])),
        (
            "mentisdb_branch_from",
            json!(["other", fx.thought_id, "stolen"]),
        ),
        ("mentisdb_federated_search", json!([["other"], "first"])),
        ("mentisdb_head", json!(["other"])),
    ];
    for (name, arguments) in calls {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}});
        let (status, reply) = send(&mcp, "/", &fx.token, &body.to_string()).await;
        assert!(status.is_client_error(), "{name}: {status} {reply}");
        let body = json!({"tool":name,"parameters":arguments});
        let (status, reply) = send(&legacy, "/tools/execute", &fx.token, &body.to_string()).await;
        assert!(status.is_client_error(), "{name}: {status} {reply}");
        fx.assert_others_unchanged(name);
    }
    let branch = fx.dir.path();
    assert!(!mentisdb::load_registered_chains(branch)
        .unwrap()
        .chains
        .contains_key("stolen"));
}

#[tokio::test]
async fn an_mcp_envelope_the_authorizer_cannot_read_is_refused() {
    let fx = fixture();
    let call = r#"{"name":"mentisdb_append","arguments":{"agent_id":"w","thought_type":"Insight","content":"x"}}"#;
    // An array envelope, and one with a string only a lenient parser skips.
    let mcp_bodies = [
        format!(r#"["2.0",1,"tools/call",{call}]"#),
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{call},"z":"\ud800"}}"#),
    ];
    for body in mcp_bodies {
        let (status, reply) = send(&fx.mcp(), "/", &fx.token, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {reply}");
        fx.assert_others_unchanged(&body);
    }
    let parameters = r#"{"agent_id":"w","thought_type":"Insight","content":"x"}"#;
    let legacy = mcp_router(fx.config.clone());
    let body = format!(r#"["mentisdb_append",{parameters}]"#);
    let (status, reply) = send(&legacy, "/tools/execute", &fx.token, &body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    fx.assert_others_unchanged(&body);
}

#[tokio::test]
async fn a_rest_body_the_authorizer_cannot_read_is_refused() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    let named = r#"{"chain_key":"other","agent_id":"w","thought_type":"Insight","content":"x","z":"\ud800"}"#;
    let requests = [
        (
            "/v1/chains/merge?chain_key=mine",
            r#"["other","main"]"#.to_string(),
        ),
        ("/v1/head?chain_key=mine", r#"["other"]"#.to_string()),
        ("/v1/thoughts?chain_key=mine", named.to_string()),
        (
            "/v1/thoughts?chain_key=mine",
            named.replace(r#""\ud800""#, "1e999"),
        ),
    ];
    for (uri, body) in requests {
        let (status, reply) = send(&rest, uri, &fx.token, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri} {body}: {reply}");
        fx.assert_others_unchanged(uri);
    }
}

#[tokio::test]
async fn relations_must_be_objects() {
    let fx = fixture();
    let append = |relation: Value| {
        json!({"chain_key":"mine","agent_id":"w","thought_type":"Correction","content":"x",
            "relations":[relation]})
        .to_string()
    };
    let rest = rest_router(fx.config.clone());
    let array = append(json!(["Supersedes", fx.thought_id, "other"]));
    let (status, reply) = send(&rest, "/v1/thoughts", &fx.token, &array).await;
    assert!(status.is_client_error(), "{status} {reply}");
    let own = append(json!({"kind":"References","target_id":fx.thought_id}));
    let (status, reply) = send(&rest, "/v1/thoughts", &fx.token, &own).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let mine = MentisDb::open_with_key(fx.dir.path(), "mine").unwrap();
    assert_eq!(mine.thoughts().len(), 2);
}

#[tokio::test]
async fn ordinary_calls_still_work_and_omitted_arguments_mean_the_tokens_chain() {
    let fx = fixture();
    let mcp = fx.mcp();
    for params in [
        json!({"name":"mentisdb_recent_context"}),
        json!({"name":"mentisdb_recent_context","arguments":{}}),
        json!({"name":"mentisdb_recent_context","arguments":null}),
    ] {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":params});
        let (status, reply) = send(&mcp, "/", &fx.token, &body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert!(reply.contains("first of mine"), "{reply}");
    }
    for method in ["initialize", "ping", "tools/list"] {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method});
        let (status, reply) = send(&mcp, "/", &fx.token, &body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{method}: {reply}");
    }
    let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let (status, _) = send(&mcp, "/", &fx.token, initialized).await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

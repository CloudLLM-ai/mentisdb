//! Chain-scoped skills through the REST and MCP routers with bearer tokens on:
//! who can publish, see and change a skill that is private to a chain.
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use mentisdb::auth::BearerTokenScope;
use mentisdb::server::{
    mcp_tool_auth, rest_route_auth, rest_router, standard_mcp_router, MentisDbServiceConfig,
    OperationAuth,
};
use mentisdb::{MentisDb, StorageAdapterKind};
use serde_json::{json, Value};
use std::path::PathBuf;
use tower::util::ServiceExt;

struct Fixture {
    dir: PathBuf,
    config: MentisDbServiceConfig,
    alpha: String,
    beta: String,
    global: String,
}

fn fixture() -> Fixture {
    std::env::set_var("MENTISDB_EMBEDDINGS", "off");
    let dir = std::env::temp_dir().join(format!(
        "mentisdb_skill_scope_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for key in ["alpha", "beta"] {
        MentisDb::open_with_key(&dir, key).unwrap();
    }
    let config = MentisDbServiceConfig::new(dir.clone(), "alpha", StorageAdapterKind::Binary)
        .with_bearer_token_access(true);
    let store = config.bearer_token_store.clone();
    let token = |alias: &str, scope: BearerTokenScope| store.create(alias, scope).unwrap().token;
    let alpha = token("alpha", BearerTokenScope::chain("alpha").unwrap());
    let beta = token("beta", BearerTokenScope::chain("beta").unwrap());
    let global = token("admin", BearerTokenScope::Global);
    Fixture {
        dir,
        config,
        alpha,
        beta,
        global,
    }
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .header("Authorization", format!("Bearer {token}"))
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            49101,
        ))));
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

/// Registers `norman` on both chains so uploads validate.
async fn register_agents(app: &axum::Router, fx: &Fixture) {
    for chain in ["alpha", "beta"] {
        let (status, body) = call(
            app,
            "POST",
            "/v1/agents/upsert",
            &fx.global,
            Some(json!({"chain_key": chain, "agent_id": "norman", "display_name": "Norman"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

async fn ids(app: &axum::Router, token: &str, query: &str) -> Vec<String> {
    let (status, body) = call(app, "GET", &format!("/v1/skills{query}"), token, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut ids: Vec<String> = body["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["skill_id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

async fn upload(app: &axum::Router, token: &str, name: &str, extra: Value) -> (StatusCode, Value) {
    let mut body = json!({"agent_id": "norman", "content": skill(name)});
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    call(app, "POST", "/v1/skills/upload", token, Some(body)).await
}

#[tokio::test]
async fn test_a_chain_token_publishes_private_skills_by_default() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;

    // No chain_key, no scope: the token's chain, private.
    let (status, body) = upload(&app, &fx.alpha, "Family Rules", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skill"]["skill_id"], "alpha/family-rules");
    assert_eq!(body["skill"]["chain_scope"], "alpha");

    assert_eq!(ids(&app, &fx.alpha, "").await, ["alpha/family-rules"]);
    assert!(ids(&app, &fx.beta, "").await.is_empty());
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_a_chain_token_cannot_publish_a_global_skill_or_name_another_chain() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;

    let (status, body) = upload(&app, &fx.alpha, "Rules", json!({"scope": "global"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("global token"), "{body}");

    let (status, _) = upload(&app, &fx.alpha, "Rules", json!({"chain_key": "beta"})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "another chain's key");
    assert!(ids(&app, &fx.global, "?all_chains=true").await.is_empty());
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_the_operator_publishes_global_by_default_and_private_on_request() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;

    let (status, body) = upload(&app, &fx.global, "Shared", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skill"]["skill_id"], "shared");
    let (status, body) = upload(
        &app,
        &fx.global,
        "Family Rules",
        json!({"chain_key": "alpha", "scope": "chain"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skill"]["skill_id"], "alpha/family-rules");

    assert_eq!(
        ids(&app, &fx.alpha, "").await,
        ["alpha/family-rules", "shared"]
    );
    assert_eq!(ids(&app, &fx.beta, "").await, ["shared"]);
    let (status, body) = upload(&app, &fx.global, "X", json!({"scope": "everywhere"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_another_chain_cannot_read_search_or_list_the_versions_of_a_private_skill() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    upload(&app, &fx.alpha, "Family Rules", json!({})).await;

    for (uri, body) in [
        ("/v1/skills/read", json!({"skill_id": "alpha/family-rules"})),
        (
            "/v1/skills/versions",
            json!({"skill_id": "alpha/family-rules"}),
        ),
    ] {
        let (status, _) = call(&app, "POST", uri, &fx.alpha, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{uri} by its own chain");
        let (status, body) = call(&app, "POST", uri, &fx.beta, Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
    }
    let (status, body) = call(
        &app,
        "POST",
        "/v1/skills/search",
        &fx.beta,
        Some(json!({"text": "family"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["skills"].as_array().unwrap().is_empty(), "{body}");
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_a_chain_token_changes_its_own_skills_and_never_a_global_one() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    upload(&app, &fx.global, "Shared", json!({})).await;
    upload(&app, &fx.alpha, "Family Rules", json!({})).await;

    let (status, body) = call(
        &app,
        "POST",
        "/v1/skills/deprecate",
        &fx.alpha,
        Some(json!({"skill_id": "shared"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/v1/skills/deprecate",
        &fx.beta,
        Some(json!({"skill_id": "alpha/family-rules"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/v1/skills/deprecate",
        &fx.alpha,
        Some(json!({"skill_id": "alpha/family-rules", "reason": "old"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["skill"]["status"], "deprecated");
    let (status, _) = call(
        &app,
        "POST",
        "/v1/skills/delete",
        &fx.alpha,
        Some(json!({"skill_id": "alpha/family-rules"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&app, &fx.global, "?all_chains=true").await, ["shared"]);
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_only_a_global_token_can_list_every_chains_skills() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    upload(&app, &fx.alpha, "A Rules", json!({})).await;
    upload(&app, &fx.beta, "B Rules", json!({})).await;

    assert_eq!(
        ids(&app, &fx.global, "?all_chains=true").await,
        ["alpha/a-rules", "beta/b-rules"]
    );
    // Without the flag even the operator sees one chain's view (the default).
    assert_eq!(ids(&app, &fx.global, "").await, ["alpha/a-rules"]);
    assert_eq!(
        ids(&app, &fx.global, "?chain_key=beta").await,
        ["beta/b-rules"]
    );
    let (status, body) = call(&app, "GET", "/v1/skills?all_chains=true", &fx.alpha, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_bootstrap_lists_only_the_skills_of_its_chain() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    upload(&app, &fx.global, "Shared", json!({})).await;
    upload(&app, &fx.alpha, "A Rules", json!({})).await;

    for (token, chain, expected) in [
        (&fx.alpha, "alpha", vec!["alpha/a-rules", "shared"]),
        (&fx.beta, "beta", vec!["shared"]),
    ] {
        let (status, body) = call(
            &app,
            "POST",
            "/v1/bootstrap",
            token,
            Some(json!({"chain_key": chain, "content": "start"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut got: Vec<&str> = body["available_skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["skill_id"].as_str().unwrap())
            .collect();
        got.sort_unstable();
        assert_eq!(got, expected, "{chain}");
    }
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn test_mcp_tools_follow_the_same_rules() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    register_agents(&rest, &fx).await;
    let (mcp, _events) = standard_mcp_router(
        fx.config.clone(),
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
    );
    let tool = |name: &str, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
               "params": {"name": name, "arguments": arguments}})
    };

    // Upload as the alpha token, then list as each chain.
    let (status, body) = call(
        &mcp,
        "POST",
        "/",
        &fx.alpha,
        Some(tool(
            "mentisdb_upload_skill",
            json!({"agent_id": "norman", "content": skill("Family Rules")}),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let listed = |body: &Value| -> usize {
        let text = body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("{}");
        let parsed: Value = serde_json::from_str(text).unwrap();
        parsed["skills"].as_array().map_or(0, Vec::len)
    };
    let (_, alpha) = call(
        &mcp,
        "POST",
        "/",
        &fx.alpha,
        Some(tool("mentisdb_list_skills", json!({}))),
    )
    .await;
    let (_, beta) = call(
        &mcp,
        "POST",
        "/",
        &fx.beta,
        Some(tool("mentisdb_list_skills", json!({}))),
    )
    .await;
    assert_eq!(listed(&alpha), 1, "{alpha}");
    assert_eq!(listed(&beta), 0, "{beta}");

    // A chain token may now call these; they used to need a global token.
    assert_eq!(
        mcp_tool_auth("mentisdb_upload_skill"),
        OperationAuth::ChainScoped
    );
    assert_eq!(
        mcp_tool_auth("mentisdb_list_skills"),
        OperationAuth::AnyToken
    );
    assert_eq!(
        rest_route_auth("/v1/skills/delete", "post"),
        OperationAuth::ChainScoped
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}

/// A new version of a private skill, named by its full id, stays private. The
/// id's `/` used to become `-`, which published the text as a global skill.
#[tokio::test]
async fn test_a_new_version_named_by_full_id_stays_in_its_chain() {
    let fx = fixture();
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    let (status, body) = upload(&app, &fx.alpha, "Family Rules", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = "alpha/family-rules";

    for (token, extra) in [
        (&fx.alpha, json!({"skill_id": id})),
        (&fx.global, json!({"skill_id": id, "chain_key": "alpha"})),
        (
            &fx.global,
            json!({"skill_id": id, "chain_key": "alpha", "scope": "chain"}),
        ),
    ] {
        let (status, body) = upload(&app, token, "Family Rules", extra).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["skill"]["skill_id"], id);
    }
    // Asking for a global skill under that id, or from another chain, fails.
    for extra in [
        json!({"skill_id": id, "chain_key": "alpha", "scope": "global"}),
        json!({"skill_id": id, "chain_key": "beta"}),
        json!({"skill_id": "alpha/no-such-skill", "chain_key": "beta"}),
        json!({"skill_id": "alpha /family-rules", "chain_key": "beta"}),
        json!({"skill_id": "alpha\t/family-rules", "chain_key": "beta"}),
        json!({"skill_id": "gone/family-rules", "chain_key": "beta"}),
    ] {
        let (status, body) = upload(&app, &fx.global, "Family Rules", extra).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(ids(&app, &fx.global, "?all_chains=true").await, [id]);
    let ask = json!({"skill_id": id, "chain_key": "alpha"});
    let (_, body) = call(&app, "POST", "/v1/skills/versions", &fx.global, Some(ask)).await;
    assert_eq!(body["versions"].as_array().unwrap().len(), 4, "{body}");
    let _ = std::fs::remove_dir_all(&fx.dir);
}

/// A token for several chains that names none, on a server whose default chain
/// is not one of them, sees the global skills and must name a chain to upload.
#[tokio::test]
async fn test_a_token_for_several_chains_without_a_named_one_sees_global_skills() {
    let fx = fixture();
    let store = fx.config.bearer_token_store.clone();
    let several = BearerTokenScope::chains(["beta", "gamma"]).unwrap();
    let several = store.create("several", several).unwrap().token;
    let app = rest_router(fx.config.clone());
    register_agents(&app, &fx).await;
    upload(&app, &fx.global, "Shared", json!({})).await;
    upload(&app, &fx.alpha, "Family Rules", json!({})).await;
    upload(&app, &fx.beta, "Beta Rules", json!({})).await;

    assert_eq!(ids(&app, &several, "").await, ["shared"]);
    let named = ids(&app, &several, "?chain_key=beta").await;
    assert_eq!(named, ["beta/beta-rules", "shared"]);
    let (status, body) = upload(&app, &several, "Lost", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let _ = std::fs::remove_dir_all(&fx.dir);
}

/// Without bearer tokens anybody can name a chain. When that chain is private,
/// naming it must not hand out its skills, on any route.
#[tokio::test]
async fn test_a_private_chains_skills_need_more_than_its_name() {
    use mentisdb::access::AccessMode;
    use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
    use mentisdb::read_auth::{fresh_nonce, sign_request};
    use mentisdb::signing::to_hex;
    use mentisdb::{SkillFormat, SkillRegistry, SkillUpload};
    const SEED: [u8; 32] = [7; 32];

    let fx = fixture();
    // Newest last: the hidden ones would come first in a search.
    for (chain, name) in [
        ("alpha", "alpha rules"),
        ("gone", "gone rules"),
        ("beta", "beta rules"),
    ] {
        let content = skill(name);
        let upload = SkillUpload::new("norman", SkillFormat::Markdown, &content);
        let mut registry = SkillRegistry::open(&fx.dir).unwrap();
        registry
            .upload_skill(upload.with_chain_scope(chain))
            .unwrap();
    }
    {
        let mut chain = MentisDb::open_with_key(&fx.dir, "beta").unwrap();
        let operator = OperatorIdentity::load_or_create(&fx.dir).unwrap();
        let private = OperatorOp::SetMode {
            mode: AccessMode::Allowlist,
            keys: vec![],
        };
        apply(&mut chain, &operator, &private).unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key();
        let allow = OperatorOp::AllowKey {
            agent_id: "norman".into(),
            key_id: "n1".into(),
            public_key: to_hex(&key.to_bytes()),
        };
        apply(&mut chain, &operator, &allow).unwrap();
    }
    let open = MentisDbServiceConfig::new(fx.dir.clone(), "alpha", StorageAdapterKind::Binary);
    let app = rest_router(open);

    assert!(ids(&app, "", "?chain_key=beta").await.is_empty());
    assert_eq!(
        ids(&app, "", "?chain_key=alpha").await,
        ["alpha/alpha-rules"]
    );
    assert_eq!(
        ids(&app, "", "?all_chains=true").await,
        ["alpha/alpha-rules"]
    );
    // Nor does a limit give a hidden match away.
    let guess = json!({"chain_key": "beta", "text": "rules", "limit": 1, "all_chains": true});
    let (_, body) = call(&app, "POST", "/v1/skills/search", "", Some(guess)).await;
    assert_eq!(body["skills"][0]["skill_id"], "alpha/alpha-rules", "{body}");
    // A skill whose chain was deleted stays hidden: the chain may have been private.
    let ask = json!({"skill_id": "gone/gone-rules", "chain_key": "gone"});
    let (status, body) = call(&app, "POST", "/v1/skills/read", "", Some(ask)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // Nor can a stray space add a version to a hidden skill.
    let sneaky = json!({"skill_id": "beta /beta-rules", "chain_key": "alpha"});
    let (status, body) = upload(&app, "", "beta rules", sneaky).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let named = json!({"skill_id": "beta/beta-rules", "chain_key": "beta"});
    for route in ["read", "versions", "deprecate", "revoke"] {
        let uri = format!("/v1/skills/{route}");
        let (status, body) = call(&app, "POST", &uri, "", Some(named.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{route}: {body}");
        // Nor through another chain's name.
        let other = json!({"skill_id": "beta/beta-rules", "chain_key": "alpha"});
        let (status, body) = call(&app, "POST", &uri, "", Some(other)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{route}: {body}");
    }
    let (_, body) = call(
        &app,
        "POST",
        "/v1/bootstrap",
        "",
        Some(json!({"chain_key": "beta", "content": "hello"})),
    )
    .await;
    assert!(!body.to_string().contains("beta-rules"), "{body}");

    // Whoever proved the right to read the chain gets them.
    let text = named.to_string();
    let uri = "/v1/skills/read";
    let now = chrono::Utc::now().timestamp();
    let proof = sign_request(
        &SEED,
        "norman",
        "n1",
        "POST",
        uri,
        text.as_bytes(),
        now,
        &fresh_nonce(),
    );
    let mut request = Request::post(uri)
        .header("content-type", "application/json")
        .header("x-mentis-auth", proof)
        .body(Body::from(text))
        .unwrap();
    let peer = std::net::SocketAddr::from(([127, 0, 0, 1], 49102));
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let _ = std::fs::remove_dir_all(&fx.dir);
}

//! Daemon-wide dashboard routes (settings, bearer tokens, restart, login) and
//! the guards in front of every mutating route.

#![cfg(feature = "server")]

pub use mentisdb::access;
pub use mentisdb::audience;
pub use mentisdb::auth;
pub use mentisdb::operator;
pub use mentisdb::search;
pub use mentisdb::{
    chain_storage_filename, deregister_chain, load_registered_chains, AgentStatus,
    BinaryStorageAdapter, ManagedVectorProviderKind, MentisDb, PublicKeyAlgorithm,
    RankedSearchGraph, RankedSearchHit, RankedSearchQuery, SkillFormat, SkillRegistry, SkillUpload,
    StorageAdapterKind, Thought, ThoughtInput, ThoughtQuery, ThoughtRelation, ThoughtRelationKind,
    ThoughtRole, ThoughtType,
};

#[path = "../src/dashboard.rs"]
mod dashboard_impl;

mod dashboard_cov_common;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use dashboard_cov_common::{open_with, protected_with, reopen, seed_chain, send, Fixture, PIN};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const SETTINGS: &str = "/dashboard/api/settings";
const TOKENS: &str = "/dashboard/api/bearer-tokens";

/// Held by the test that saves settings and by the one that checks a refused
/// save changed nothing: tests of one binary share the process environment.
static SETTINGS_ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn seed(dir: &std::path::Path) {
    seed_chain(dir, "source", &[("astro", ThoughtType::Summary, "hello")]);
}

/// A rejected save changes neither the process environment nor the `.env` file.
#[tokio::test]
async fn invalid_settings_are_refused_and_nothing_is_saved() {
    let _env = SETTINGS_ENV.lock().await;
    let fx = protected_with(seed);
    let bad = [
        ("NOT_A_SETTING", "x"),
        ("MENTISDB_MCP_PORT", "70000"),
        ("MENTISDB_DASHBOARD_PIN", "   "),
        ("MENTISDB_DASHBOARD_PIN", " padded "),
        ("MENTISDB_MAX_BODY_BYTES", "-1"),
        ("MENTISDB_GROUP_COMMIT_MS", "1.5"),
        ("MENTISDB_DEDUP_SCAN_WINDOW", "1e3"),
        ("MENTISDB_HNSW_EF_SEARCH", "0"),
        ("MENTISDB_DEDUP_THRESHOLD", "1.5"),
        ("MENTISDB_BIND_HOST", "localhost"),
        ("MENTISDB_STORAGE_ADAPTER", "sqlite"),
        ("MENTISDB_VECTOR_FUSION", "max"),
        ("MENTISDB_DF_SCOPE", "chain"),
        ("MENTISDB_EMBEDDINGS", "sometimes"),
        ("MENTISDB_COLLAPSE_DUPLICATES", "2"),
        ("MENTISDB_WEBHOOK_ALLOWED_CIDRS", "10.0.0.0/99"),
        ("MENTISDB_FSYNC", "maybe"),
        ("MENTISDB_REST_PORT", "abc"),
        ("MENTISDB_UPDATE_REPO", "a\nMENTISDB_DIR=/x"),
        ("MENTISDB_UPDATE_REPO", "a\u{0}b"),
    ];
    for (name, value) in bad {
        let before = std::env::var(name).ok();
        let (status, out) = fx
            .call_as(
                "POST",
                SETTINGS,
                Some(json!({"settings": {name: value}})),
                Some(PIN),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}={value:?}: {out}");
        assert!(out["message"].as_str().unwrap().contains(name), "{out}");
        assert_eq!(std::env::var(name).ok(), before, "{name}");
    }
    assert!(!fx.path().join(".env").exists());
}

/// The only test in this binary that changes the process environment.
#[tokio::test]
async fn saving_settings_persists_hot_reloads_and_reports_restart() {
    let _env = SETTINGS_ENV.lock().await;
    let fx = protected_with(seed);
    let save = |settings: Value| {
        let fx = &fx;
        async move {
            let (status, out) = fx
                .call_as(
                    "POST",
                    SETTINGS,
                    Some(json!({ "settings": settings })),
                    Some(PIN),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{out}");
            out
        }
    };
    let env_file = || std::fs::read_to_string(fx.path().join(".env")).unwrap();

    let out = save(json!({"MENTISDB_AUTO_FLUSH": "false",
                          "MENTISDB_BEARER_TOKEN_ACCESS": "true",
                          "MENTISDB_COLLAPSE_DUPLICATES": "off"}))
    .await;
    assert_eq!(out["restart_required"], false);
    assert_eq!(out["message"], "Settings saved.");
    assert!(env_file().contains("MENTISDB_AUTO_FLUSH=false"));
    assert_eq!(std::env::var("MENTISDB_AUTO_FLUSH").unwrap(), "false");
    let (_, version) = fx
        .call_as("GET", "/dashboard/api/version", None, Some(PIN))
        .await;
    assert_eq!(version["version"], env!("CARGO_PKG_VERSION"));

    let out = save(json!({"MENTISDB_VERBOSE": "false"})).await;
    assert_eq!(out["restart_required"], true);

    save(json!({"MENTISDB_AUTO_FLUSH": "", "MENTISDB_BEARER_TOKEN_ACCESS": ""})).await;
    assert!(std::env::var("MENTISDB_AUTO_FLUSH").is_err());
    assert!(!env_file().contains("MENTISDB_AUTO_FLUSH"));
    assert!(env_file().contains("MENTISDB_VERBOSE=false"));
}

#[tokio::test]
async fn unreadable_env_file_is_reported_and_left_alone() {
    let fx = protected_with(seed);
    let env_file = fx.path().join(".env");
    std::fs::write(&env_file, "this is not = = an env line\n\"").unwrap();
    let before = std::fs::read_to_string(&env_file).unwrap();
    let (status, out) = fx
        .call_as(
            "POST",
            SETTINGS,
            Some(json!({"settings": {"MENTISDB_THOUGHT_SOUNDS": "true"}})),
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{out}");
    assert_eq!(out["error"], "Settings not saved");
    assert_eq!(std::fs::read_to_string(&env_file).unwrap(), before);
    assert!(std::env::var("MENTISDB_THOUGHT_SOUNDS").is_err());
}

#[tokio::test]
async fn bearer_token_errors_have_client_statuses() {
    let fx = protected_with(seed);
    let call = |method: &'static str, uri: String, body: Option<Value>| {
        let fx = &fx;
        async move { fx.call_as(method, &uri, body, Some(PIN)).await }
    };
    let create = |body: Value| call("POST", TOKENS.to_string(), Some(body));

    let (status, out) = create(
        json!({"alias": "bot", "scope": "chain", "chain_key": "source", "chain_keys": ["other"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert!(out["scope"].as_str().unwrap().contains("source"));

    for body in [
        json!({"alias": "bot", "scope": "global"}),
        json!({"alias": "b2", "scope": "planet"}),
        json!({"alias": "b3", "scope": "chain"}),
        json!({"alias": "b4", "scope": "chain", "chain_key": "  "}),
        json!({"alias": "bad alias!", "scope": "global"}),
    ] {
        let (status, out) = create(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {out}");
    }
    for (method, uri) in [
        ("POST", format!("{TOKENS}/ghost/revoke")),
        ("DELETE", format!("{TOKENS}/ghost")),
    ] {
        assert_eq!(call(method, uri, None).await.0, StatusCode::NOT_FOUND);
    }
    let (_, list) = call("GET", TOKENS.to_string(), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["status"], "active");
}

#[tokio::test]
async fn a_corrupt_token_store_is_a_500_without_host_paths() {
    let fx = protected_with(seed);
    let (status, _) = fx
        .call_as(
            "POST",
            TOKENS,
            Some(json!({"alias": "bot", "scope": "global"})),
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let registry = std::fs::read_dir(fx.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("bearer")
        })
        .expect("token registry file");
    std::fs::write(registry, "{corrupt").unwrap();
    let (status, out) = fx.call_as("GET", TOKENS, None, Some(PIN)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(out, json!({"error": "internal server error"}));
}

#[tokio::test]
async fn restart_migrations_and_static_pages_answer() {
    let fx = protected_with(seed);
    let (status, out) = fx
        .call_as("POST", "/dashboard/api/restart", None, Some(PIN))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["success"], true);
    let (status, out) = fx
        .call_as("GET", "/dashboard/api/migrations", None, Some(PIN))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out, json!({"active": false, "chains": []}));

    let login = fx
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard/login")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    assert!(login.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    assert!(login.headers().contains_key("x-frame-options"));
}

/// Every state-changing API route, against the seeded chain.
fn mutating_routes() -> Vec<(&'static str, &'static str, Value)> {
    let chains = "/dashboard/api/chains";
    let agent = "/dashboard/api/agents/source/astro";
    vec![
        ("POST", chains, json!({"chain_key": "new", "content": "x"})),
        ("DELETE", "/dashboard/api/chains/source", Value::Null),
        (
            "POST",
            "/dashboard/api/chains/merge",
            json!({"source_chain_key": "source", "target_chain_key": "other"}),
        ),
        ("POST", "/dashboard/api/chains/branch", json!({})),
        (
            "POST",
            "/dashboard/api/chains/source/import-markdown",
            json!({"markdown": "- [Summary] x"}),
        ),
        (
            "POST",
            "/dashboard/api/chains/source/access",
            json!({"op": "show"}),
        ),
        (
            "POST",
            "/dashboard/api/chains/source/vectors/local-text-v1/disable",
            Value::Null,
        ),
        (
            "POST",
            "/dashboard/api/agents",
            json!({"chain_key": "source", "agent_id": "evil"}),
        ),
        ("PATCH", agent, json!({"display_name": "evil"})),
        (
            "POST",
            "/dashboard/api/agents/source/astro/revoke",
            Value::Null,
        ),
        (
            "POST",
            "/dashboard/api/agents/source/astro/copy-to/stolen",
            Value::Null,
        ),
        ("POST", "/dashboard/api/agents/source/astro/keys", json!({})),
        (
            "POST",
            "/dashboard/api/skills",
            json!({"agent_id": "astro", "content": "x"}),
        ),
        ("DELETE", "/dashboard/api/skills/any", Value::Null),
        (
            "POST",
            SETTINGS,
            json!({"settings": {"MENTISDB_STARTUP_SOUND": "false"}}),
        ),
        ("POST", "/dashboard/api/restart", Value::Null),
        ("POST", TOKENS, json!({"alias": "evil", "scope": "global"})),
        ("DELETE", "/dashboard/api/bearer-tokens/any", Value::Null),
    ]
}

fn request(method: &str, uri: &str, body: &Value, extra: &[(&str, &str)]) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn assert_untouched(fx: &Fixture) {
    let chain = reopen(fx.path(), "source");
    assert_eq!(chain.thoughts().len(), 1);
    assert_eq!(chain.agent_registry().agents.len(), 1);
    let astro = chain.get_agent("astro").unwrap();
    assert_eq!(astro.status, AgentStatus::Active);
    assert_eq!(astro.display_name, "astro");
    let chains: Vec<_> = load_registered_chains(fx.path())
        .unwrap()
        .chains
        .into_keys()
        .collect();
    assert_eq!(chains, ["source"]);
    assert!(!fx.path().join(".env").exists());
}

#[tokio::test]
async fn cross_origin_requests_change_nothing_on_any_mutating_route() {
    let fx = open_with(seed);
    for (method, uri, body) in mutating_routes() {
        let req = request(
            method,
            uri,
            &body,
            &[
                ("host", "localhost:9475"),
                ("origin", "https://evil.example"),
                ("x-mentisdb-dashboard", "1"),
            ],
        );
        let (status, _) = send(&fx.app, req).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert_untouched(&fx);
}

#[tokio::test]
async fn foreign_host_names_change_nothing_on_any_mutating_route() {
    let fx = open_with(seed);
    for (method, uri, body) in mutating_routes() {
        let req = request(
            method,
            uri,
            &body,
            &[
                ("host", "rebind.evil.example"),
                ("x-mentisdb-dashboard", "1"),
            ],
        );
        let (status, out) = send(&fx.app, req).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert!(out["error"].as_str().unwrap().contains("not allowed"));
    }
    assert_untouched(&fx);
}

#[tokio::test]
async fn without_the_pin_every_mutating_route_redirects_to_login() {
    let fx = protected_with(seed);
    for (method, uri, body) in mutating_routes() {
        // No credentials at all: wrong PINs would spend the process-wide
        // limiter budget that the other tests of this binary share.
        let req = request(method, uri, &body, &[("x-mentisdb-dashboard", "1")]);
        let response = fx.app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{method} {uri}");
        assert_eq!(response.headers()[header::LOCATION], "/dashboard/login");
    }
    assert_untouched(&fx);
}

#[tokio::test]
async fn a_wrong_bearer_pin_changes_nothing() {
    let fx = protected_with(seed);
    let req = request(
        "DELETE",
        "/dashboard/api/chains/source",
        &Value::Null,
        &[
            ("x-mentisdb-dashboard", "1"),
            ("authorization", "Bearer wrong-pin"),
        ],
    );
    let response = fx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_untouched(&fx);
}

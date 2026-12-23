//! Retrieval filters and limits: a memory scope narrows every other filter,
//! graph budgets and filter arrays are bounded. In-process routers only.
#![cfg(feature = "server")]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::migration::fixtures::{semantic_chain, write_fixture, FixtureFormat};
use mentisdb::migration::{MigrationBlock, MigrationConfig, MigrationManager};
use mentisdb::search::probe::ProbeConvergenceOptions;
use mentisdb::server::{
    mcp_router, rest_router, start_servers_with_migrations, MentisDbServerConfig,
    MentisDbServiceConfig, MAX_GRAPH_DEPTH, MAX_GRAPH_VISITED,
};
use mentisdb::{
    chain_storage_filename, MemoryScope, MentisDb, RankedSearchQuery, StorageAdapterKind,
    ThoughtInput, ThoughtQuery, ThoughtType,
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::util::ServiceExt;

const CHAIN: &str = "review-limits";

fn service_config(dir: &TempDir) -> MentisDbServiceConfig {
    MentisDbServiceConfig::new(dir.path().into(), CHAIN, StorageAdapterKind::Binary)
}

/// Status and body of a JSON `POST`; a non-JSON body comes back as a string.
async fn post(router: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, json)
}

async fn mcp(router: &axum::Router, tool: &str, parameters: Value) -> (StatusCode, Value) {
    let body = json!({"tool": tool, "parameters": parameters});
    post(router, "/tools/execute", body).await
}

/// The thought contents, out of those this file writes, found anywhere in `reply`.
fn found(reply: &Value) -> Vec<&'static str> {
    let text = reply.to_string();
    [WANTED, OTHER_SCOPE, OTHER_TAG]
        .into_iter()
        .filter(|content| text.contains(content))
        .collect()
}

const WANTED: &str = "rollout checklist kept for the user";
const OTHER_SCOPE: &str = "rollout checklist of one session";
const OTHER_TAG: &str = "rollout checklist about billing";

const FIXTURE: [(&str, MemoryScope, &str); 3] = [
    (WANTED, MemoryScope::User, "ops"),
    (OTHER_SCOPE, MemoryScope::Session, "ops"),
    (OTHER_TAG, MemoryScope::User, "billing"),
];

fn scoped_chain(dir: &TempDir) -> MentisDb {
    let mut chain = MentisDb::open_with_key(dir.path(), CHAIN).unwrap();
    for (content, scope, tag) in FIXTURE {
        let input = ThoughtInput::new(ThoughtType::Summary, content)
            .with_tags([tag])
            .with_scope(scope);
        chain.append_thought("a1", input).unwrap();
    }
    chain
}

fn user_ops_query() -> RankedSearchQuery {
    RankedSearchQuery::new()
        .with_scope(MemoryScope::User)
        .with_filter(ThoughtQuery::new().with_tags_any(["ops"]))
        .with_text("rollout checklist")
        .with_limit(10)
}

#[test]
fn library_scope_is_required_in_addition_to_tags_any() {
    let dir = tempfile::tempdir().unwrap();
    let chain = scoped_chain(&dir);
    // Both builder orders: `with_filter` after `with_scope` must not drop it.
    let after = RankedSearchQuery::new()
        .with_filter(ThoughtQuery::new().with_tags_any(["ops"]))
        .with_scope(MemoryScope::User)
        .with_text("rollout checklist")
        .with_limit(10);
    for query in [user_ops_query(), after] {
        let ranked = chain.query_ranked(&query);
        let contents: Vec<_> = ranked
            .hits
            .iter()
            .map(|h| h.thought.content.as_str())
            .collect();
        assert_eq!(contents, [WANTED]);

        let bundles = chain.query_context_bundles(&query);
        let seeds: Vec<_> = bundles
            .bundles
            .iter()
            .map(|b| b.seed.locator.thought_id)
            .collect();
        assert_eq!(seeds, [ranked.hits[0].thought.id]);

        let probed = chain.query_probes(
            &query,
            &["rollout checklist".to_string()],
            ProbeConvergenceOptions::default(),
        );
        assert_eq!(probed.probes[0].result.hits.len(), 1);

        let federated = chain.query_federated(CHAIN, &[], &query, &BTreeMap::new(), 10, 0);
        assert_eq!(federated.hits.len(), 1);
        assert_eq!(federated.hits[0].thought.content, WANTED);
    }
}

/// A replacement outside the asked scope is not offered in place of a hit.
#[test]
fn a_successor_in_another_scope_is_not_returned() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = scoped_chain(&dir);
    let old = chain.thoughts()[0].id;
    let replacement = ThoughtInput::new(ThoughtType::Correction, "replacement for this session")
        .with_tags(["ops"])
        .with_scope(MemoryScope::Session)
        .with_relations(vec![mentisdb::ThoughtRelation {
            kind: mentisdb::ThoughtRelationKind::Supersedes,
            target_id: old,
            chain_key: None,
            valid_at: None,
            invalid_at: None,
        }]);
    chain.append_thought("a1", replacement).unwrap();
    let ranked = chain.query_ranked(&user_ops_query());
    assert!(ranked.hits.iter().all(|h| h.thought.content == WANTED) || ranked.hits.is_empty());
    for bundle in chain.query_context_bundles(&user_ops_query()).bundles {
        assert_ne!(bundle.seed.locator.thought_id, chain.thoughts()[3].id);
    }
}

async fn append_fixture(router: &axum::Router) {
    for (content, scope, tag) in FIXTURE {
        let scope = scope.as_tag().trim_start_matches("scope:");
        let body = json!({
            "chain_key": CHAIN, "agent_id": "a1", "thought_type": "Summary",
            "content": content, "tags": [tag], "scope": scope,
        });
        let (status, reply) = post(router, "/v1/thoughts", body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
    }
}

/// Every REST search route that takes a scope, with a body asking for `scope`.
fn rest_scoped_searches(scope: &str) -> [(&'static str, Value); 4] {
    let base = json!({"chain_key": CHAIN, "scope": scope, "tags_any": ["ops"]});
    let with = |key: &str, value: Value| {
        let mut body = base.clone();
        body[key] = value;
        body
    };
    [
        (
            "/v1/ranked-search",
            with("text", json!("rollout checklist")),
        ),
        (
            "/v1/context-bundles",
            with("text", json!("rollout checklist")),
        ),
        ("/v1/probe", with("probes", json!(["rollout checklist"]))),
        (
            "/v1/federated-search",
            json!({"chain_keys": [CHAIN], "scope": scope, "tags_any": ["ops"],
                   "text": "rollout checklist"}),
        ),
    ]
}

#[tokio::test]
async fn rest_routes_require_the_scope_and_reject_unknown_ones() {
    let dir = tempfile::tempdir().unwrap();
    let app = rest_router(service_config(&dir));
    append_fixture(&app).await;
    for (uri, body) in rest_scoped_searches("user") {
        let (status, reply) = post(&app, uri, body).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {reply}");
        if uri == "/v1/context-bundles" {
            assert_eq!(reply["total_bundles"], 1, "{uri}: {reply}");
        }
        assert!(found(&reply) == [WANTED], "{uri}: {reply}");
    }
    for (uri, body) in rest_scoped_searches("usr") {
        let (status, reply) = post(&app, uri, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {reply}");
        let error = reply.to_string();
        assert!(
            error.contains("usr") && error.contains("user, session, agent"),
            "{uri}: {reply}"
        );
    }
}

#[tokio::test]
async fn an_unknown_scope_on_append_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = rest_router(service_config(&dir));
    let body = json!({
        "chain_key": CHAIN, "agent_id": "a1", "thought_type": "Summary",
        "content": WANTED, "scope": "global",
    });
    let (status, reply) = post(&app, "/v1/thoughts", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    let (_, stored) = post(&app, "/v1/search", json!({"chain_key": CHAIN})).await;
    assert!(found(&stored).is_empty(), "{stored}");
}

#[tokio::test]
async fn mcp_tools_require_the_scope_and_reject_unknown_ones() {
    let dir = tempfile::tempdir().unwrap();
    let app = mcp_router(service_config(&dir));
    for (content, scope, tag) in FIXTURE {
        let scope = scope.as_tag().trim_start_matches("scope:");
        let body = json!({
            "chain_key": CHAIN, "agent_id": "a1", "thought_type": "Summary",
            "content": content, "tags": [tag], "scope": scope,
        });
        let (status, reply) = mcp(&app, "mentisdb_append", body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
    }
    let tools = [
        "mentisdb_ranked_search",
        "mentisdb_context_bundles",
        "mentisdb_probe",
        "mentisdb_federated_search",
    ];
    for (tool, (uri, body)) in tools.into_iter().zip(rest_scoped_searches("user")) {
        let (status, reply) = mcp(&app, tool, body).await;
        assert_eq!(status, StatusCode::OK, "{tool} {uri}: {reply}");
        assert!(found(&reply) == [WANTED], "{tool}: {reply}");
    }
    for (tool, (_, body)) in tools.into_iter().zip(rest_scoped_searches("usr")) {
        let (_, reply) = mcp(&app, tool, body).await;
        assert!(
            reply.to_string().contains("user, session, agent"),
            "{tool}: {reply}"
        );
    }
}

/// Every search route that takes a `graph` object, asking for `graph`.
fn graph_searches(graph: Value) -> [(&'static str, &'static str, Value); 4] {
    let one = |key: &str, value: Value| {
        let mut body = json!({"chain_key": CHAIN, "graph": graph});
        body[key] = value;
        body
    };
    [
        (
            "/v1/ranked-search",
            "mentisdb_ranked_search",
            one("text", json!("rollout")),
        ),
        (
            "/v1/context-bundles",
            "mentisdb_context_bundles",
            one("text", json!("rollout")),
        ),
        (
            "/v1/probe",
            "mentisdb_probe",
            one("probes", json!(["rollout"])),
        ),
        (
            "/v1/federated-search",
            "mentisdb_federated_search",
            json!({"chain_keys": [CHAIN], "text": "rollout", "graph": graph}),
        ),
    ]
}

#[tokio::test]
async fn graph_budgets_are_bounded_on_every_route() {
    let dir = tempfile::tempdir().unwrap();
    drop(scoped_chain(&dir));
    let rest = rest_router(service_config(&dir));
    let tools = mcp_router(service_config(&dir));
    let at_limit = json!({"max_depth": MAX_GRAPH_DEPTH, "max_visited": MAX_GRAPH_VISITED});
    for (uri, _, body) in graph_searches(at_limit) {
        let (status, reply) = post(&rest, uri, body).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {reply}");
        assert!(!found(&reply).is_empty(), "{uri}: {reply}");
    }
    for (graph, name) in [
        (json!({"max_depth": MAX_GRAPH_DEPTH + 1}), "max_depth"),
        (json!({"max_visited": MAX_GRAPH_VISITED + 1}), "max_visited"),
        (json!({"max_visited": u64::MAX}), "max_visited"),
    ] {
        for (uri, tool, body) in graph_searches(graph) {
            let (status, reply) = post(&rest, uri, body.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {reply}");
            assert!(reply.to_string().contains(name), "{uri}: {reply}");
            let (status, reply) = mcp(&tools, tool, body).await;
            assert_ne!(status, StatusCode::OK, "{tool}: {reply}");
            assert!(reply.to_string().contains(name), "{tool}: {reply}");
        }
    }
}

/// Each route that filters, the fields it filters by, and a body for it.
fn filtering_routes() -> Vec<(&'static str, &'static str, Vec<&'static str>, Value)> {
    let all = vec![
        "thought_types",
        "roles",
        "tags_any",
        "concepts_any",
        "agent_ids",
        "agent_names",
        "agent_owners",
    ];
    vec![
        (
            "/v1/search",
            "mentisdb_search",
            all.clone(),
            json!({"chain_key": CHAIN}),
        ),
        (
            "/v1/thoughts/traverse",
            "mentisdb_traverse_thoughts",
            all.clone(),
            json!({"chain_key": CHAIN}),
        ),
        (
            "/v1/lexical-search",
            "mentisdb_lexical_search",
            vec!["agent_ids", "thought_types"],
            json!({"chain_key": CHAIN, "text": "rollout"}),
        ),
        (
            "/v1/ranked-search",
            "mentisdb_ranked_search",
            all.clone(),
            json!({"chain_key": CHAIN, "text": "rollout"}),
        ),
        (
            "/v1/context-bundles",
            "mentisdb_context_bundles",
            all.clone(),
            json!({"chain_key": CHAIN, "text": "rollout"}),
        ),
        (
            "/v1/probe",
            "mentisdb_probe",
            all.clone(),
            json!({"chain_key": CHAIN, "probes": ["rollout"]}),
        ),
        (
            "/v1/federated-search",
            "mentisdb_federated_search",
            all.clone(),
            json!({"chain_keys": [CHAIN], "text": "rollout"}),
        ),
        (
            "/v1/summary-candidates",
            "mentisdb_summary_candidates",
            all,
            json!({"chain_key": CHAIN}),
        ),
    ]
}

#[tokio::test]
async fn filter_arrays_are_capped_on_rest_and_mcp() {
    let dir = tempfile::tempdir().unwrap();
    drop(scoped_chain(&dir));
    let rest = rest_router(service_config(&dir));
    let tools = mcp_router(service_config(&dir));
    for (uri, tool, fields, base) in filtering_routes() {
        for field in fields {
            let filled = |length: usize| {
                let entry = if field == "thought_types" {
                    "Summary"
                } else if field == "roles" {
                    "Memory"
                } else {
                    "x"
                };
                let mut body = base.clone();
                body[field] = json!(vec![entry; length]);
                body
            };
            let (status, reply) = post(&rest, uri, filled(100)).await;
            assert_eq!(status, StatusCode::OK, "{uri} {field}: {reply}");
            let (status, reply) = post(&rest, uri, filled(101)).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{uri} {field}: {reply}"
            );
            assert!(reply.to_string().contains(field), "{uri}: {reply}");
            let (status, reply) = mcp(&tools, tool, filled(101)).await;
            assert_ne!(status, StatusCode::OK, "{tool} {field}: {reply}");
            let text = reply.to_string();
            assert!(
                text.contains(field) && text.contains("maximum length of 100"),
                "{tool}: {reply}"
            );
        }
    }
}

/// The cause of a quarantine names files on the server, so it is for operators:
/// the block a client is answered with carries neither its text nor the field.
#[test]
fn a_quarantine_block_shown_to_clients_omits_the_cause() {
    let block = MigrationBlock::Quarantined {
        chain_key: "bad".into(),
        error: "cannot read /srv/secret/mentisdb/bad.tcbin".into(),
    };
    let json = serde_json::to_value(&block).unwrap();
    for text in [block.to_string(), json.to_string()] {
        assert!(!text.contains("/srv/secret"), "{text}");
    }
    assert_eq!(json, json!({"state": "quarantined", "chain_key": "bad"}));
    assert!(block.to_string().contains("mentisdb migrate status"));
}

#[tokio::test]
async fn quarantine_cause_reaches_operators_but_not_clients() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(chain_storage_filename("bad", StorageAdapterKind::Binary));
    write_fixture(&path, FixtureFormat::Schema3Base, &semantic_chain(12)).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    std::fs::write(&path, &bytes).unwrap();

    let mut migration = MigrationConfig::new(dir.path());
    migration.backup_retention = None;
    let manager = MigrationManager::start(migration).unwrap();
    let waiting = manager.clone();
    assert!(
        tokio::task::spawn_blocking(move || waiting.wait_idle(Duration::from_secs(60)))
            .await
            .unwrap()
    );
    let cause = manager.status("bad").unwrap().error.unwrap();

    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    let config = MentisDbServerConfig {
        service: service_config(&dir),
        mcp_addr: any_port,
        rest_addr: any_port,
        https_mcp_addr: None,
        https_rest_addr: None,
        tls_cert_path: dir.path().join("cert.pem"),
        tls_key_path: dir.path().join("key.pem"),
        dashboard_addr: None,
        dashboard_pin: None,
    };
    let handles = start_servers_with_migrations(config, None, Some(manager))
        .await
        .unwrap();
    let rest = format!("http://{}", handles.rest.local_addr());
    let mcp = format!("http://{}", handles.mcp.local_addr());
    let client = reqwest::Client::new();
    let send = |url: String, body: Value| {
        let request = client
            .post(url)
            .header("content-type", "application/json")
            .body(body.to_string());
        async move { request.send().await.unwrap().text().await.unwrap() }
    };

    let head = json!({"chain_key": "bad"});
    let tool = json!({"tool": "mentisdb_head", "parameters": head});
    for reply in [
        send(format!("{rest}/v1/head"), head.clone()).await,
        send(format!("{mcp}/tools/execute"), tool).await,
    ] {
        assert!(reply.contains("quarantined"), "{reply}");
        assert!(!reply.contains(&cause), "{reply}");
    }
    let status = client
        .get(format!("{rest}/v1/migrations"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&status).unwrap();
    assert_eq!(status["chains"][0]["error"], Value::String(cause));
}

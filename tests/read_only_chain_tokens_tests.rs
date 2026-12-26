//! A bearer token can be limited to reading some of its chains (issue #28).
#![cfg(feature = "server")]

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use mentisdb::auth::{BearerTokenError, BearerTokenScope, BearerTokenStore};
use mentisdb::cli::run_with_io;
use mentisdb::server::{
    mcp_router, mcp_tool_auth, rest_router, standard_mcp_router, MentisDbServiceConfig,
    OperationAuth, CHAIN_READ_OPERATIONS,
};
use mentisdb::{MentisDb, StorageAdapterKind, ThoughtInput, ThoughtType};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const RULE: &str = "Deploy window rule: only on Tuesday";
const REFUSAL: &str = "may only read chain 'shared'";

struct Fixture {
    dir: tempfile::TempDir,
    config: MentisDbServiceConfig,
    /// Reads `shared`, reads and writes `project` (a branch of `shared`).
    agent: String,
    rule_id: String,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let rule_id = {
        let mut shared = MentisDb::open_with_key(dir.path(), "shared").unwrap();
        let id = shared
            .append_thought(
                "coordinator",
                ThoughtInput::new(ThoughtType::Constraint, RULE),
            )
            .unwrap()
            .id;
        shared.branch_into(id, "project").unwrap();
        MentisDb::open_with_key(dir.path(), "secret").unwrap();
        id.to_string()
    };
    let config = MentisDbServiceConfig::new(
        dir.path().to_path_buf(),
        "shared",
        StorageAdapterKind::Binary,
    )
    .with_bearer_token_access(true);
    let agent = config
        .bearer_token_store
        .create(
            "agent",
            BearerTokenScope::with_read_only(["project"], ["shared"]).unwrap(),
        )
        .unwrap()
        .token;
    Fixture {
        dir,
        config,
        agent,
        rule_id,
    }
}

impl Fixture {
    fn token(&self, alias: &str, scope: BearerTokenScope) -> String {
        let created = self.config.bearer_token_store.create(alias, scope);
        created.unwrap().token
    }

    fn shared_thoughts(&self) -> Vec<String> {
        let chain = MentisDb::open_with_key(self.dir.path(), "shared").unwrap();
        chain.thoughts().iter().map(|t| t.content.clone()).collect()
    }

    fn mcp(&self) -> axum::Router {
        let localhost = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        standard_mcp_router(self.config.clone(), localhost).0
    }
}

async fn post(router: &axum::Router, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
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
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::String(text));
    (status, json)
}

async fn tool(
    router: &axum::Router,
    token: &str,
    name: &str,
    arguments: Value,
) -> (StatusCode, Value) {
    let body = json!({"jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":name,"arguments":arguments}});
    post(router, "/", token, body).await
}

fn append_with(chain: &str, relations: Value) -> Value {
    json!({"chain_key":chain,"agent_id":"worker","thought_type":"Constraint",
        "content":"Deploy window rule: any day","relations":relations})
}

/// Arguments that name `shared` in every field an operation may read.
fn aimed_at_shared(rule_id: &str) -> Value {
    json!({
        "chain_key":"shared","chain_keys":["shared"],"chain_key_filter":"shared",
        "source_chain_key":"shared","target_chain_key":"shared","branch_chain_key":"shared",
        "branch_thought_id":rule_id,"thought_id":rule_id,"agent_id":"worker",
        "thought_type":"Constraint","content":"x","text":"deploy","markdown":"- x",
        "url":"https://example.com/hook","skill_id":"s","entity_type":"e","label":"e",
        "description":"d","alias":"a","display_name":"n","anchor":"genesis","reason":"r",
    })
}

#[tokio::test]
async fn reads_and_branch_searches_cover_a_read_only_chain_over_rest_and_mcp() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    for chain in ["shared", "project"] {
        let query = json!({"chain_key":chain,"text":"deploy window"});
        let (status, body) = post(&rest, "/v1/ranked-search", &fx.agent, query.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.to_string().contains(RULE), "{chain}: {body}");
        let (status, body) = tool(&fx.mcp(), &fx.agent, "mentisdb_ranked_search", query).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.to_string().contains(RULE), "{chain}: {body}");
    }
    let both = json!({"chain_keys":["shared","project"],"text":"deploy window"});
    let (status, body) = post(&rest, "/v1/federated-search", &fx.agent, both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains(RULE), "{body}");
}

/// Walks the server's own tool list, so a tool added later is refused here
/// until someone decides it is a read.
#[tokio::test]
async fn every_mcp_tool_not_listed_as_a_read_refuses_a_read_only_chain() {
    let fx = fixture();
    let mcp = fx.mcp();
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let (_, body) = post(&mcp, "/", &fx.agent, list).await;
    let tools = body["result"]["tools"].as_array().unwrap().clone();
    let (mut reads, mut writes) = (0, 0);
    for entry in &tools {
        let name = entry["name"].as_str().unwrap();
        if mcp_tool_auth(name) == OperationAuth::GlobalOnly {
            continue;
        }
        let (status, body) = tool(&mcp, &fx.agent, name, aimed_at_shared(&fx.rule_id)).await;
        let refused = body.to_string().contains(REFUSAL);
        if CHAIN_READ_OPERATIONS.iter().any(|(_, read)| *read == name) {
            reads += 1;
            assert_ne!(status, StatusCode::UNAUTHORIZED, "{name}");
            assert!(!refused, "{name} is a read: {body}");
        } else {
            writes += 1;
            assert!(refused, "{name} is a write: {status} {body}");
            assert_eq!(body["result"]["isError"], true, "{name}");
            assert_eq!(body["id"], 7, "{name}");
        }
    }
    assert_eq!(reads, CHAIN_READ_OPERATIONS.len(), "every read is a tool");
    assert!(writes >= 14, "only {writes} writes seen");
    assert_eq!(fx.shared_thoughts(), [RULE]);
}

#[tokio::test]
async fn every_rest_route_not_listed_as_a_read_refuses_a_read_only_chain() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    let writes = [
        "/v1/bootstrap",
        "/v1/thoughts",
        "/v1/retrospectives",
        "/v1/import-markdown",
        "/v1/chains/branch",
        "/v1/chains/merge",
        "/v1/agents/upsert",
        "/v1/agents/description",
        "/v1/agents/aliases",
        "/v1/agents/keys",
        "/v1/agents/keys/revoke",
        "/v1/agents/disable",
        "/v1/entity-types/upsert",
        "/v1/vectors/rebuild",
        "/v1/webhooks",
        "/v1/skills/upload",
        "/v1/skills/deprecate",
        "/v1/skills/revoke",
        "/v1/skills/delete",
        "/v1/a-route-added-later",
    ];
    for route in writes {
        let (status, body) = post(&rest, route, &fx.agent, aimed_at_shared(&fx.rule_id)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}: {body}");
        assert!(body.to_string().contains(REFUSAL), "{route}: {body}");
    }
    for (route, _) in CHAIN_READ_OPERATIONS {
        let (status, body) = post(&rest, route, &fx.agent, aimed_at_shared(&fx.rule_id)).await;
        assert_ne!(status, StatusCode::UNAUTHORIZED, "{route}: {body}");
        assert_ne!(status, StatusCode::FORBIDDEN, "{route}: {body}");
    }
    assert_eq!(fx.shared_thoughts(), [RULE]);
}

#[tokio::test]
async fn the_legacy_mcp_route_refuses_writes_with_a_reason() {
    let fx = fixture();
    let app = mcp_router(fx.config.clone());
    let body = json!({"tool":"mentisdb_append","parameters":append_with("shared", json!([]))});
    let (status, body) = post(&app, "/tools/execute", &fx.agent, body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(body.to_string().contains(REFUSAL), "{body}");
    let body = json!({"tool":"mentisdb_head","parameters":{"chain_key":"shared"}});
    let (status, body) = post(&app, "/tools/execute", &fx.agent, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(fx.shared_thoughts(), [RULE]);
}

#[tokio::test]
async fn another_chain_cannot_replace_a_read_only_thought_but_may_link_to_it() {
    let fx = fixture();
    let (rest, mcp) = (rest_router(fx.config.clone()), fx.mcp());
    let link = |kind: &str| json!([{"kind":kind,"target_id":fx.rule_id,"chain_key":"shared"}]);
    for kind in [
        "Supersedes",
        "super-sedes",
        "CORRECTS",
        "Invalidates",
        "Replaces",
    ] {
        let body = append_with("project", link(kind));
        let (status, reply) = post(&rest, "/v1/thoughts", &fx.agent, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{kind}: {reply}");
        let (_, reply) = tool(&mcp, &fx.agent, "mentisdb_append", body).await;
        assert!(reply.to_string().contains(REFUSAL), "{kind}: {reply}");
    }
    // One harmless link does not cover for a replacing one next to it.
    let mut mixed = link("References");
    mixed
        .as_array_mut()
        .unwrap()
        .extend(link("Supersedes").as_array().unwrap().clone());
    let body = append_with("project", mixed);
    let (status, _) = post(&rest, "/v1/thoughts", &fx.agent, body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for kind in ["References", "Supports", "derived_from"] {
        let body = append_with("project", link(kind));
        let (status, reply) = post(&rest, "/v1/thoughts", &fx.agent, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{kind}: {reply}");
        let (_, reply) = tool(&mcp, &fx.agent, "mentisdb_append", body).await;
        assert_eq!(reply["result"]["isError"], false, "{kind}: {reply}");
    }
    // Written as an array, a relation hides its fields from the check.
    let array = json!([["Supersedes", fx.rule_id, "shared"]]);
    let body = append_with("project", array);
    let (status, reply) = post(&rest, "/v1/thoughts", &fx.agent, body.clone()).await;
    assert!(status.is_client_error(), "{status} {reply}");
    let (_, reply) = tool(&mcp, &fx.agent, "mentisdb_append", body).await;
    assert_ne!(reply["result"]["isError"], false, "{reply}");

    // A link never opens the chain that is appended to.
    let body = append_with("shared", link("References"));
    let (status, _) = post(&rest, "/v1/thoughts", &fx.agent, body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let query = json!({"chain_key":"project","text":"deploy window rule"});
    let (_, body) = post(&rest, "/v1/ranked-search", &fx.agent, query).await;
    assert!(body.to_string().contains(RULE), "{body}");
}

#[tokio::test]
async fn a_read_only_chain_can_be_branched_but_not_merged() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    let scope = BearerTokenScope::with_read_only(["project", "project-b"], ["shared"]).unwrap();
    let token = fx.token("brancher", scope);
    let branch = |source: &str, target: &str| {
        json!({"source_chain_key":source,"branch_chain_key":target,
            "branch_thought_id":fx.rule_id})
    };
    let body = branch("shared", "project-b");
    let (status, reply) = post(&rest, "/v1/chains/branch", &token, body).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let body = branch("shared", "elsewhere");
    let (status, _) = post(&rest, "/v1/chains/branch", &token, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for (source, target) in [("shared", "project"), ("project", "shared")] {
        let body = json!({"source_chain_key":source,"target_chain_key":target});
        let (status, _) = post(&rest, "/v1/chains/merge", &token, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{source} into {target}");
    }
    assert_eq!(fx.shared_thoughts(), [RULE]);
}

#[tokio::test]
async fn an_omitted_chain_means_the_only_writable_one() {
    let fx = fixture();
    let (rest, mcp) = (rest_router(fx.config.clone()), fx.mcp());
    let append = json!({"agent_id":"worker","thought_type":"Insight","content":"unnamed"});
    let (status, body) = post(&rest, "/v1/thoughts", &fx.agent, append.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = tool(&mcp, &fx.agent, "mentisdb_append", append.clone()).await;
    assert_eq!(body["result"]["isError"], false, "{body}");
    assert_eq!(fx.shared_thoughts(), [RULE], "the default chain is shared");

    // A decoy field does not turn the default chain into a readable-only one.
    let two = BearerTokenScope::with_read_only(["project", "other"], ["shared"]).unwrap();
    let two = fx.token("two", two);
    let mut decoy = append.clone();
    decoy["target_chain_key"] = json!("project");
    let (status, _) = post(&rest, "/v1/thoughts", &two, decoy.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, body) = tool(&mcp, &two, "mentisdb_append", decoy).await;
    assert!(body.to_string().contains(REFUSAL), "{body}");

    // A token that only reads one chain reads it unnamed and writes nowhere.
    let reader = BearerTokenScope::with_read_only([""; 0], ["shared"]).unwrap();
    let reader = fx.token("reader", reader);
    let (status, body) = post(&rest, "/v1/head", &reader, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = post(&rest, "/v1/thoughts", &reader, append).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(fx.shared_thoughts(), [RULE]);
}

#[tokio::test]
async fn a_read_only_token_is_not_an_operator_and_chains_outside_it_stay_closed() {
    let fx = fixture();
    let (rest, mcp) = (rest_router(fx.config.clone()), fx.mcp());
    let head = json!({"chain_key":"secret"});
    let (status, _) = post(&rest, "/v1/head", &fx.agent, head.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = tool(&mcp, &fx.agent, "mentisdb_head", head).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Naming a closed chain as well gives the closed chain's answer.
    let body = append_with(
        "shared",
        json!([{"kind":"References","target_id":fx.rule_id,"chain_key":"secret"}]),
    );
    let (status, _) = post(&rest, "/v1/thoughts", &fx.agent, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = tool(&mcp, &fx.agent, "mentisdb_list_chains", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let global_skill = json!({"chain_key":"project","agent_id":"worker","scope":"global",
        "content":"---\nname: s\ndescription: d\n---\nbody"});
    let (status, body) = post(&rest, "/v1/skills/upload", &fx.agent, global_skill).await;
    assert!(!status.is_success(), "{body}");
}

#[tokio::test]
async fn tools_any_token_may_call_work_whatever_the_token_reads() {
    let fx = fixture();
    let mcp = fx.mcp();
    let reader = BearerTokenScope::with_read_only([] as [&str; 0], ["shared"]).unwrap();
    let mixed = BearerTokenScope::with_read_only(["project", "second"], ["shared"]).unwrap();
    let tokens = [
        fx.agent.clone(),
        fx.token("reader", reader),
        fx.token("mixed", mixed),
    ];
    for token in &tokens {
        for name in ["mentisdb_list_skills", "mentisdb_skill_manifest"] {
            for arguments in [json!({}), json!({"chain_key":"shared"})] {
                let (status, body) = tool(&mcp, token, name, arguments).await;
                assert_eq!(status, StatusCode::OK, "{name}: {body}");
                assert_eq!(body["result"]["isError"], false, "{name}: {body}");
            }
        }
        let elsewhere = json!({"chain_key":"elsewhere"});
        let (status, body) = tool(&mcp, token, "mentisdb_list_skills", elsewhere).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    }
}

#[tokio::test]
async fn skills_of_a_read_only_chain_can_be_read_but_not_changed() {
    let fx = fixture();
    let rest = rest_router(fx.config.clone());
    let admin = fx.token("admin", BearerTokenScope::Global);
    let agent = json!({"chain_key":"shared","agent_id":"coordinator"});
    let (status, reply) = post(&rest, "/v1/agents/upsert", &admin, agent).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let upload = json!({"chain_key":"shared","agent_id":"coordinator","scope":"chain",
        "skill_id":"deploying","content":"---\nname: deploying\ndescription: How to deploy\n---\n\n# Deploying\n\nOn Tuesday."});
    let (status, reply) = post(&rest, "/v1/skills/upload", &admin, upload.clone()).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let id = reply["skill"]["skill_id"].as_str().unwrap().to_string();

    let named = |chain: &str| json!({"chain_key":chain,"skill_id":id});
    let (status, reply) = post(&rest, "/v1/skills/read", &fx.agent, named("shared")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, _) = post(&rest, "/v1/skills/upload", &fx.agent, upload).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for chain in ["shared", "project"] {
        for action in ["deprecate", "revoke", "delete"] {
            let route = format!("/v1/skills/{action}");
            let (status, reply) = post(&rest, &route, &fx.agent, named(chain)).await;
            assert!(status.is_client_error(), "{action} via {chain}: {reply}");
        }
    }
    let (status, reply) = post(&rest, "/v1/skills/read", &fx.agent, named("shared")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(!reply.to_string().contains("revoked\":true"), "{reply}");
}

#[test]
fn scopes_keep_reading_and_writing_apart() {
    let scope = BearerTokenScope::with_read_only(["b", "a"], [" shared "]).unwrap();
    assert_eq!(scope.to_string(), "chains:a,b;read:shared");
    assert!(scope.allows_chain("a") && scope.allows_read("a") && !scope.is_read_only("a"));
    assert!(!scope.allows_chain("shared") && scope.allows_read("shared"));
    assert!(!scope.allows_read("other"));
    assert_eq!(scope.chain_keys().unwrap(), ["a", "b"]);
    assert_eq!(scope.read_only_chain_keys(), ["shared"]);
    assert_eq!(scope.sole_chain(), None);

    for text in [
        "chain:a;read:shared",
        "chains:a,b;read:c,d",
        "read:c",
        "read:c,d",
    ] {
        assert_eq!(text.parse::<BearerTokenScope>().unwrap().to_string(), text);
    }
    for text in ["read:", "global;read:a", "chain:a;read:a"] {
        assert!(text.parse::<BearerTokenScope>().is_err(), "{text}");
    }
    assert_eq!(
        BearerTokenScope::with_read_only(["a"], [""; 0]).unwrap(),
        BearerTokenScope::chain("a").unwrap()
    );
    assert!(matches!(
        BearerTokenScope::with_read_only(["a"], ["a"]),
        Err(BearerTokenError::InvalidScope(_))
    ));
    assert!(BearerTokenScope::with_read_only([""; 0], [""; 0]).is_err());

    let dir = tempfile::tempdir().unwrap();
    let store = BearerTokenStore::new(dir.path());
    let token = store.create("agent", scope).unwrap().token;
    assert!(store.authorize_for_chain(&token, "a"));
    assert!(!store.authorize_for_chain(&token, "shared"));
    assert!(!store.authorize_for_chains(&token, &["a".into(), "shared".into()]));
    assert!(!store.authorize_global(&token));
}

/// How 0.13.1.62 and earlier read a scope: unknown fields are ignored, and one
/// scope without a usable chain key makes the whole token file unreadable.
#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OldScope {
    Global,
    Chain { chain_key: String },
    Chains { chain_keys: Vec<String> },
}

#[test]
fn an_older_release_reading_the_file_never_gains_write_access() {
    let dir = tempfile::tempdir().unwrap();
    let store = BearerTokenStore::new(dir.path());
    let scopes = [
        ("global", BearerTokenScope::Global),
        ("plain", BearerTokenScope::chain("a").unwrap()),
        (
            "one",
            BearerTokenScope::with_read_only(["a"], ["shared"]).unwrap(),
        ),
        (
            "two",
            BearerTokenScope::with_read_only(["a", "b"], ["shared"]).unwrap(),
        ),
        (
            "reader",
            BearerTokenScope::with_read_only([""; 0], ["shared"]).unwrap(),
        ),
    ];
    for (alias, scope) in &scopes {
        store.create(alias, scope.clone()).unwrap();
    }
    let file = std::fs::read_to_string(store.path()).unwrap();
    let records: Vec<Value> = serde_json::from_str(&file).unwrap();
    assert_eq!(
        records[1]["scope"],
        json!({"type":"chain","chain_key":"a"}),
        "existing tokens are stored as before"
    );
    for record in &records {
        let keys = match serde_json::from_value(record["scope"].clone()).unwrap() {
            OldScope::Global => continue,
            OldScope::Chain { chain_key } => vec![chain_key],
            OldScope::Chains { chain_keys } => chain_keys,
        };
        assert!(!keys.is_empty() && keys.iter().all(|key| !key.trim().is_empty()));
        assert!(!keys.contains(&"shared".to_string()), "{record}");
        if record["alias"] == "reader" {
            assert!(mentisdb::validate_chain_key(&keys[0]).is_err());
        }
    }
    // This release reads back exactly what it wrote.
    let reread = BearerTokenStore::new(dir.path()).list().unwrap();
    for ((alias, scope), record) in scopes.iter().zip(&reread) {
        assert_eq!((alias, scope), (&record.alias.as_str(), &record.scope));
    }
}

#[test]
fn a_chain_listed_twice_in_the_file_is_read_only() {
    let scope: BearerTokenScope = serde_json::from_value(json!({
        "type":"chains","chain_keys":["a","shared "],"read_only_chain_keys":["shared"]}))
    .unwrap();
    assert_eq!(scope.to_string(), "chain:a;read:shared");
}

fn cli(args: &[&str]) -> (bool, String) {
    let (mut input, mut out, mut err) = (std::io::empty(), Vec::new(), Vec::new());
    let mut full = vec!["mentisdb", "bearertoken"];
    full.extend(args);
    let args = full.iter().map(std::ffi::OsString::from);
    let code = run_with_io(args, &mut input, &mut out, &mut err);
    out.extend(err);
    (
        format!("{code:?}") == format!("{:?}", std::process::ExitCode::SUCCESS),
        String::from_utf8(out).unwrap(),
    )
}

#[test]
fn the_cli_creates_and_lists_read_only_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_str().unwrap();
    let issue = [
        "create",
        "project-agent",
        "--read",
        "shared-rules",
        "--chain",
        "project-a",
        "--dir",
        dir,
    ];
    let (ok, out) = cli(&issue);
    assert!(ok, "{out}");
    assert!(
        out.contains("scope: chain:project-a;read:shared-rules"),
        "{out}"
    );
    assert!(cli(&["create", "reader", "--read", "shared-rules", "--dir", dir]).0);
    assert!(cli(&["create", "other", "--chain", "other", "--dir", dir]).0);
    let (_, listed) = cli(&["list", "--chain", "shared-rules", "--dir", dir]);
    assert!(
        listed.contains("project-agent") && listed.contains("reader"),
        "{listed}"
    );
    assert!(!listed.contains("other"), "{listed}");

    for bad in [
        &["create", "x", "--global", "--read", "a", "--dir", dir][..],
        &["create", "x", "--read", "a", "--global", "--dir", dir],
        &["create", "x", "--read", "a", "--chain", "a", "--dir", dir],
        &["create", "x", "--dir", dir, "--read"],
        &["list", "--read", "a", "--dir", dir],
        &["revoke", "reader", "--read", "a", "--dir", dir],
    ] {
        assert!(!cli(bad).0, "{bad:?}");
    }
}

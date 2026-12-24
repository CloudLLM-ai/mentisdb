//! Agent, key, chain-access and skill routes of the dashboard.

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

use axum::http::StatusCode;
use dashboard_cov_common::{open_with, protected_with, reopen, seed_chain, Fixture, PIN};
use serde_json::{json, Value};

const AGENTS: &str = "/dashboard/api/agents";

fn seed(dir: &std::path::Path) {
    seed_chain(dir, "source", &[("astro", ThoughtType::Summary, "hello")]);
}

fn skill_markdown(body: &str) -> String {
    format!(
        "---\nschema_version: 1\nname: cov-skill\ndescription: coverage skill\n---\n\n# Steps\n\n{body}\n"
    )
}

async fn upload(fx: &Fixture, content: &str) -> Value {
    let (status, out) = fx
        .call_as(
            "POST",
            "/dashboard/api/skills",
            Some(json!({"agent_id": "astro", "content": content, "skill_id": "cov-skill"})),
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    out
}

#[tokio::test]
async fn agents_can_be_listed_created_patched_and_revoked() {
    let fx = open_with(seed);
    let (status, out) = fx
        .post(
            AGENTS,
            json!({"chain_key": "source", "agent_id": "nova", "display_name": "Nova",
                   "agent_owner": "@team", "description": "reviewer"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["display_name"], "Nova");

    let (status, all) = fx.get(AGENTS).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all["source"]["total_agents"], 2);
    assert_eq!(all["source"]["total_thoughts"], 1);
    let (_, list) = fx.get("/dashboard/api/agents/source").await;
    assert_eq!(list.as_array().unwrap().len(), 2);

    let (status, patched) = fx
        .call_as(
            "PATCH",
            "/dashboard/api/agents/source/nova",
            Some(json!({"display_name": "Nova II", "description": "lead"})),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["display_name"], "Nova II");
    assert_eq!(patched["owner"], "@team");

    for (op, expected) in [
        ("revoke", AgentStatus::Revoked),
        ("activate", AgentStatus::Active),
    ] {
        let uri = format!("/dashboard/api/agents/source/nova/{op}");
        let (status, _) = fx.call_as("POST", &uri, None, None).await;
        assert_eq!(status, StatusCode::OK, "{op}");
        let chain = reopen(fx.path(), "source");
        let record = &chain.agent_registry().agents["nova"];
        assert_eq!(record.status, expected, "{op}");
        assert_eq!(record.description.as_deref(), Some("lead"));
    }

    let (status, one) = fx.get("/dashboard/api/agents/source/astro").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["thought_count"], 1);
    for uri in [
        "/dashboard/api/agents/source/ghost",
        "/dashboard/api/agents/ghost",
    ] {
        assert_eq!(fx.get(uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

/// A typo in an agent id must not create a phantom (possibly revoked) agent.
#[tokio::test]
async fn mutating_an_unknown_agent_is_404_and_creates_nothing() {
    let fx = open_with(seed);
    for (method, uri, body) in [
        (
            "PATCH",
            "/dashboard/api/agents/source/ghost",
            Some(json!({"display_name": "G"})),
        ),
        ("POST", "/dashboard/api/agents/source/ghost/revoke", None),
        ("POST", "/dashboard/api/agents/source/ghost/activate", None),
    ] {
        let (status, _) = fx.call_as(method, uri, body, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }
    assert!(!reopen(fx.path(), "source")
        .agent_registry()
        .agents
        .contains_key("ghost"));
}

#[tokio::test]
async fn creating_an_agent_with_a_blank_id_is_a_client_error() {
    let fx = open_with(seed);
    let (status, body) = fx
        .post(AGENTS, json!({"chain_key": "source", "agent_id": "   "}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("agent_id"));
    let (status, _) = fx
        .post(AGENTS, json!({"chain_key": "ghost", "agent_id": "a"}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(reopen(fx.path(), "source").agent_registry().agents.len(), 1);
}

#[tokio::test]
async fn key_routes_need_a_pin_and_reject_bad_input() {
    let keys = "/dashboard/api/agents/source/astro/keys";
    let well_formed = json!({
        "key_id": "k1", "algorithm": "ed25519", "public_key_hex": "11".repeat(32),
        "registered_at_unix_secs": 1, "registration_signature_hex": "22".repeat(64),
    });

    let open = open_with(seed);
    let (status, _) = open.post(keys, well_formed.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = open
        .call_as("DELETE", &format!("{keys}/k1"), None, None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let fx = protected_with(seed);
    let with = |field: &str, value: Value| {
        let mut body = well_formed.clone();
        body[field] = value;
        body
    };
    for body in [
        with("algorithm", json!("rsa")),
        with("public_key_hex", json!("zz")),
        with("registration_signature_hex", json!("zz")),
        // A stale, forged proof.
        well_formed.clone(),
    ] {
        let (status, out) = fx
            .call_as("POST", keys, Some(body.clone()), Some(PIN))
            .await;
        assert!(status.is_client_error(), "{body} -> {status} {out}");
    }
    assert!(reopen(fx.path(), "source").agent_registry().agents["astro"]
        .public_keys
        .is_empty());
}

#[tokio::test]
async fn deleting_an_unknown_key_is_404() {
    let fx = protected_with(seed);
    for uri in [
        "/dashboard/api/agents/source/astro/keys/nope",
        "/dashboard/api/agents/source/ghost/keys/nope",
    ] {
        let (status, body) = fx.call_as("DELETE", uri, None, Some(PIN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
    }
}

#[tokio::test]
async fn chain_access_is_pin_only_and_applies_operations() {
    let uri = "/dashboard/api/chains/source/access";
    let open = open_with(seed);
    assert_eq!(open.get(uri).await.0, StatusCode::FORBIDDEN);
    let (status, _) = open.post(uri, json!({"op": "show"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let fx = protected_with(seed);
    let (status, shown) = fx.call_as("GET", uri, None, Some(PIN)).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let register = json!({"op": "register_key", "agent_id": "astro", "key_id": "op-k",
        "public_key": "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c"});
    let (status, out) = fx.call_as("POST", uri, Some(register), Some(PIN)).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(
        reopen(fx.path(), "source").agent_registry().agents["astro"].public_keys[0].key_id,
        "op-k"
    );

    let revoke = json!({"op": "revoke_key", "agent_id": "astro", "key_id": "missing"});
    let (status, _) = fx.call_as("POST", uri, Some(revoke), Some(PIN)).await;
    assert!(status.is_client_error(), "{status}");
    let (status, _) = fx
        .call_as("GET", "/dashboard/api/chains/ghost/access", None, Some(PIN))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn skills_upload_read_version_diff_and_status_changes() {
    let fx = protected_with(seed);
    upload(&fx, &skill_markdown("first step")).await;
    let second = upload(&fx, &skill_markdown("second step")).await;
    assert_eq!(second["version_count"], 2, "{second}");

    let (_, list) = fx
        .call_as("GET", "/dashboard/api/skills", None, Some(PIN))
        .await;
    assert_eq!(list[0]["skill_id"], "cov-skill");
    let (status, versions) = fx
        .call_as(
            "GET",
            "/dashboard/api/skills/cov-skill/versions",
            None,
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let from = versions[0]["version_id"].as_str().unwrap().to_string();
    let (status, diff) = fx
        .call_as(
            "GET",
            &format!("/dashboard/api/skills/cov-skill/diff?from={from}"),
            None,
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let patch = diff["diff"].as_str().unwrap();
    assert!(
        patch.contains("-first step") && patch.contains("+second step"),
        "{patch}"
    );
    for uri in [
        "/dashboard/api/skills/cov-skill/diff?from=bad",
        "/dashboard/api/skills/cov-skill/diff?to=bad",
        "/dashboard/api/skills/cov-skill?version=bad",
    ] {
        assert_eq!(
            fx.call_as("GET", uri, None, Some(PIN)).await.0,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }

    let (status, out) = fx
        .call_as(
            "POST",
            "/dashboard/api/skills/cov-skill/deprecate",
            Some(json!({"reason": "old"})),
            Some(PIN),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(out["status"], "deprecated");
    let (_, read) = fx
        .call_as("GET", "/dashboard/api/skills/cov-skill", None, Some(PIN))
        .await;
    assert_eq!(read["status"], "deprecated");
}

/// Every skill route answers an unknown skill with 404, not a server error.
#[tokio::test]
async fn unknown_skill_is_404_on_every_route() {
    let fx = protected_with(seed);
    for (method, uri) in [
        ("GET", "/dashboard/api/skills/nope"),
        ("GET", "/dashboard/api/skills/nope/versions"),
        ("GET", "/dashboard/api/skills/nope/diff"),
        ("POST", "/dashboard/api/skills/nope/revoke"),
        ("POST", "/dashboard/api/skills/nope/deprecate"),
        ("DELETE", "/dashboard/api/skills/nope"),
    ] {
        let body = (method == "POST").then(|| json!({}));
        let (status, out) = fx.call_as(method, uri, body, Some(PIN)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {out}");
    }
}

#[tokio::test]
async fn uploading_unusable_content_is_a_client_error_and_stores_nothing() {
    let fx = protected_with(seed);
    for body in [
        json!({"agent_id": "astro", "content": ""}),
        json!({"agent_id": "astro", "content": "{not json", "format": "JSON"}),
    ] {
        let (status, out) = fx
            .call_as(
                "POST",
                "/dashboard/api/skills",
                Some(body.clone()),
                Some(PIN),
            )
            .await;
        assert!(status.is_client_error(), "{body} -> {status} {out}");
    }
    let (_, list) = fx
        .call_as("GET", "/dashboard/api/skills", None, Some(PIN))
        .await;
    assert_eq!(list, json!([]));
}

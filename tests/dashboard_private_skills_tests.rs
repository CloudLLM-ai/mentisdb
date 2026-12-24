//! A dashboard without a PIN must not show or change chain-private skills
//! (`<chain>/<name>`): reading one answers like a skill that does not exist, and
//! every change to a skill, private or global, is refused.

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
use dashboard_cov_common::{open_with, protected_with, Fixture, PIN};
use serde_json::{json, Value};

const PRIVATE: &str = "vault%2Ffamily-rules";
const MISSING: &str = "vault%2Fno-such-skill";

fn markdown(name: &str, body: &str) -> String {
    format!("---\nschema_version: 1\nname: {name}\ndescription: d\n---\n\n# Steps\n\n{body}\n")
}

/// One global skill and one private to the chain `vault`, with two versions.
fn seed(dir: &std::path::Path) {
    let mut registry = SkillRegistry::open(dir).unwrap();
    let global = markdown("shared-rules", "global step");
    registry
        .upload_skill(SkillUpload::new("astro", SkillFormat::Markdown, &global))
        .unwrap();
    for body in ["secret one", "secret two"] {
        let content = markdown("family-rules", body);
        let upload =
            SkillUpload::new("astro", SkillFormat::Markdown, &content).with_chain_scope("vault");
        registry.upload_skill(upload).unwrap();
    }
}

/// Every route that names one skill, for the id `skill`.
fn skill_routes(skill: &str) -> Vec<(&'static str, String)> {
    let base = format!("/dashboard/api/skills/{skill}");
    vec![
        ("GET", base.clone()),
        ("GET", format!("{base}/versions")),
        ("GET", format!("{base}/diff")),
        ("POST", format!("{base}/revoke")),
        ("POST", format!("{base}/deprecate")),
        ("DELETE", base),
    ]
}

async fn call(fx: &Fixture, method: &str, uri: &str, pin: Option<&str>) -> (StatusCode, Value) {
    let body = (method == "POST").then(|| json!({"reason": "r"}));
    fx.call_as(method, uri, body, pin).await
}

fn private_summary(fx: &Fixture) -> (usize, String) {
    let registry = SkillRegistry::open(fx.path()).unwrap();
    let versions = registry.skill_versions("vault/family-rules").unwrap().len();
    let status = registry
        .list_skills()
        .into_iter()
        .find(|s| s.skill_id == "vault/family-rules")
        .map(|s| s.status.to_string())
        .unwrap();
    (versions, status)
}

fn listed(list: &Value) -> Vec<&str> {
    let mut ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["skill_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn without_a_pin_private_skills_are_not_listed() {
    let fx = open_with(seed);
    let (status, list) = fx.get("/dashboard/api/skills").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed(&list), ["shared-rules"]);
}

#[tokio::test]
async fn without_a_pin_every_route_answers_a_private_skill_like_a_missing_one() {
    let fx = open_with(seed);
    let before = private_summary(&fx);
    for ((method, hidden), (_, missing)) in
        skill_routes(PRIVATE).into_iter().zip(skill_routes(MISSING))
    {
        let (status, body) = call(&fx, method, &hidden, None).await;
        let (missing_status, missing_body) = call(&fx, method, &missing, None).await;
        let expected = if method == "GET" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(status, expected, "{method} {hidden}: {body}");
        assert_eq!(missing_status, status, "{method} {missing}");
        assert_eq!(
            body.to_string(),
            missing_body
                .to_string()
                .replace("no-such-skill", "family-rules"),
            "{method} {hidden}"
        );
    }
    assert_eq!(private_summary(&fx), before);
}

/// Without a PIN the upload route cannot reach a private skill either.
#[tokio::test]
async fn an_upload_cannot_reach_a_private_skill() {
    let fx = open_with(seed);
    let before = private_summary(&fx);
    for name in ["family-rules", "no-such-skill"] {
        let content = markdown(name, "overwritten");
        let id = format!("vault/{name}");
        let body = json!({"agent_id": "mallory", "content": content, "skill_id": id});
        let (status, out) = fx.post("/dashboard/api/skills", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{out}");
        assert!(!out.to_string().contains(name), "{out}");
    }
    assert_eq!(private_summary(&fx), before);
}

/// The Edit button posts the skill's own id: the new version stays private.
#[tokio::test]
async fn editing_a_private_skill_does_not_publish_it() {
    let fx = protected_with(seed);
    let id = "vault/family-rules";
    let content = markdown("family-rules", "new text");
    let body = json!({"agent_id": "astro", "content": content, "skill_id": id});
    let (status, out) = fx
        .call_as("POST", "/dashboard/api/skills", Some(body), Some(PIN))
        .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["skill_id"], id);
    let (_, list) = call(&fx, "GET", "/dashboard/api/skills", Some(PIN)).await;
    assert_eq!(listed(&list), ["shared-rules", id]);
    assert_eq!(private_summary(&fx).0, 3);
}

#[tokio::test]
async fn without_a_pin_global_skills_can_be_read_but_not_changed() {
    let fx = open_with(seed);
    for (method, uri) in skill_routes("shared-rules") {
        let (status, body) = call(&fx, method, &uri, None).await;
        if method == "GET" {
            assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
        } else {
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
            let error = body["error"].as_str().unwrap();
            assert!(error.contains("MENTISDB_DASHBOARD_PIN"), "{body}");
        }
    }
    for id in ["shared-rules", "brand-new"] {
        let body = json!({"agent_id": "mallory", "content": markdown(id, "evil"), "skill_id": id});
        let (status, out) = fx.post("/dashboard/api/skills", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{id}: {out}");
    }
    let registry = SkillRegistry::open(fx.path()).unwrap();
    assert_eq!(registry.skill_versions("shared-rules").unwrap().len(), 1);
    assert!(registry.skill_versions("brand-new").is_err());
    let shared = registry
        .list_skills()
        .into_iter()
        .find(|s| s.skill_id == "shared-rules")
        .unwrap();
    assert_eq!(shared.status.to_string(), "active");
}

#[tokio::test]
async fn with_the_pin_private_skills_are_listed_read_and_changed() {
    let fx = protected_with(seed);
    let (_, list) = call(&fx, "GET", "/dashboard/api/skills", Some(PIN)).await;
    assert_eq!(listed(&list), ["shared-rules", "vault/family-rules"]);
    for (method, uri) in skill_routes(PRIVATE) {
        let (status, body) = call(&fx, method, &uri, Some(PIN)).await;
        assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    }
    let registry = SkillRegistry::open(fx.path()).unwrap();
    assert!(registry.skill_versions("vault/family-rules").is_err());
}

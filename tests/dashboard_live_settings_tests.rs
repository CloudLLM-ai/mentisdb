#![cfg(feature = "server")]
//! A chain the dashboard opens, reloads, creates or branches is set up like one
//! the REST service opens: its appends reach webhooks and are deduplicated.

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
mod webhook_listener;

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dashboard_cov_common::{seed_chain, send, state};
use dashboard_impl::{dashboard_router, DashboardState};
use mentisdb::webhooks::{WebhookManager, WebhookUrlPolicy};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::RwLock;
use webhook_listener::Listener;

/// A dashboard whose chains tell `listener` of appends to `chain_key`.
async fn hooked(dir: &Path, chain_key: &str) -> (DashboardState, Listener) {
    let listener = Listener::start().await;
    let webhooks =
        WebhookManager::new_with_policy(dir.to_path_buf(), WebhookUrlPolicy::AllowPrivate).unwrap();
    webhooks
        .register_webhook(listener.url.clone(), Some(chain_key.to_string()), None)
        .unwrap();
    let mut state = state(dir, None);
    state.chain_settings.webhooks = Some(webhooks);
    (state, listener)
}

async fn call(state: &DashboardState, method: &str, uri: &str, body: Value) -> Value {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-mentisdb-dashboard", "1")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, body) = send(&dashboard_router(state.clone()), request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn open(state: &DashboardState, key: &str) -> Arc<RwLock<MentisDb>> {
    let uri = format!("/dashboard/api/chains/{key}/thoughts");
    call(state, "GET", &uri, Value::Null).await;
    live(state, key)
}

fn live(state: &DashboardState, key: &str) -> Arc<RwLock<MentisDb>> {
    state.chains.get(key).unwrap().clone()
}

async fn append(chain: &Arc<RwLock<MentisDb>>, content: &str) -> Thought {
    let mut chain = chain.write().await;
    chain
        .append("a", ThoughtType::Insight, content)
        .unwrap()
        .clone()
}

fn seeded() -> TempDir {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    dir
}

#[tokio::test]
async fn an_append_to_a_chain_the_dashboard_opened_reaches_the_webhook() {
    let dir = seeded();
    let (state, mut listener) = hooked(dir.path(), "source").await;

    let chain = open(&state, "source").await;
    append(&chain, "after the first open").await;

    listener.expect("source", "after the first open").await;
}

#[tokio::test]
async fn a_reloaded_chain_still_reaches_the_webhook() {
    let dir = seeded();
    let (state, mut listener) = hooked(dir.path(), "source").await;
    let first = open(&state, "source").await;
    // Another process appends, so the dashboard reloads the chain.
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "two")]);

    let reloaded = open(&state, "source").await;
    assert!(
        !Arc::ptr_eq(&first, &reloaded),
        "the chain was not reloaded"
    );
    append(&reloaded, "after the reload").await;

    listener.expect("source", "after the reload").await;
}

#[tokio::test]
async fn a_chain_the_dashboard_created_reaches_the_webhook() {
    let dir = TempDir::new().unwrap();
    let (state, mut listener) = hooked(dir.path(), "fresh").await;

    call(
        &state,
        "POST",
        "/dashboard/api/chains",
        json!({"chain_key": "fresh", "content": "the first thought"}),
    )
    .await;

    listener.expect("fresh", "the first thought").await;
}

#[tokio::test]
async fn a_branch_the_dashboard_made_reaches_the_webhook() {
    let dir = seeded();
    let (state, mut listener) = hooked(dir.path(), "fork").await;
    let point = open(&state, "source").await.read().await.thoughts()[0].id;

    call(
        &state,
        "POST",
        "/dashboard/api/chains/branch",
        json!({
            "source_chain_key": "source",
            "branch_thought_id": point.to_string(),
            "branch_chain_key": "fork",
        }),
    )
    .await;
    append(&live(&state, "fork"), "on the branch").await;

    listener.expect("fork", "on the branch").await;
}

#[tokio::test]
async fn a_chain_the_dashboard_opened_is_deduplicated() {
    let dir = seeded();
    let mut state = state(dir.path(), None);
    state.chain_settings.dedup_threshold = Some(0.5);

    let chain = open(&state, "source").await;
    let first = append(&chain, "the daemon listens on port nine").await;
    let again = append(&chain, "the daemon listens on port nine").await;

    assert!(
        again.relations.iter().any(|relation| {
            relation.kind == ThoughtRelationKind::Supersedes && relation.target_id == first.id
        }),
        "{:?}",
        again.relations
    );
}

#![cfg(feature = "server")]
//! The dashboard opens, creates and reloads a chain only while holding the
//! chain's open lock, which it shares with the REST service, so that a chain
//! never has two live handles.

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

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dashboard_cov_common::{seed_chain, send, state};
use dashboard_impl::{dashboard_router, lock_chain_open, DashboardState, OpenLocks};
use mentisdb::access::AccessMode;
use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::RwLock;

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("x-mentisdb-dashboard", "1")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn open_handle(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap()
}

/// What another opener does: put its handle in the live map.
fn publish(state: &DashboardState, key: &str, chain: MentisDb) -> Arc<RwLock<MentisDb>> {
    let arc = Arc::new(RwLock::new(chain));
    state.chains.insert(key.to_string(), Arc::clone(&arc));
    arc
}

fn is_live(state: &DashboardState, key: &str, arc: &Arc<RwLock<MentisDb>>) -> bool {
    state
        .chains
        .get(key)
        .is_some_and(|live| Arc::ptr_eq(&live, arc))
}

/// References to the open lock of `key`: the map's, the holder's and one for
/// each waiter.
fn references(locks: &OpenLocks, key: &str) -> usize {
    locks.get(key).map_or(0, |lock| Arc::strong_count(&lock))
}

/// Send `request` while the test holds the open lock of `key`, as another
/// opener would. The request must wait; `meanwhile` then runs before the lock
/// is released.
async fn while_another_opens<T>(
    state: &DashboardState,
    key: &str,
    request: Request<Body>,
    meanwhile: impl FnOnce() -> T,
) -> (T, StatusCode, Value) {
    let app = dashboard_router(state.clone());
    let held = lock_chain_open(&state.open_locks, key).await;
    let task = tokio::spawn(async move { send(&app, request).await });
    while !task.is_finished() && references(&state.open_locks, key) < 3 {
        tokio::task::yield_now().await;
    }
    assert!(!task.is_finished(), "the request did not wait for the lock");
    let made = meanwhile();
    drop(held);
    let (status, body) = task.await.unwrap();
    (made, status, body)
}

#[tokio::test]
async fn a_first_open_waits_and_uses_the_handle_opened_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);

    let (theirs, status, body) = while_another_opens(
        &state,
        "source",
        get("/dashboard/api/chains/source/thoughts"),
        || publish(&state, "source", open_handle(dir.path(), "source")),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(is_live(&state, "source", &theirs));
    assert!(state.open_locks.is_empty());
}

#[tokio::test]
async fn a_reload_waits_and_keeps_the_handle_reloaded_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);
    let app = dashboard_router(state.clone());
    let uri = "/dashboard/api/chains/source/thoughts";
    assert_eq!(send(&app, get(uri)).await.0, StatusCode::OK);
    // Another process appends, so the live handle is behind the file.
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "two")]);

    let (theirs, status, body) = while_another_opens(&state, "source", get(uri), || {
        publish(&state, "source", open_handle(dir.path(), "source"))
    })
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(is_live(&state, "source", &theirs));
    assert!(state.open_locks.is_empty());
}

#[tokio::test]
async fn a_bootstrap_waits_and_does_not_replace_a_chain_created_meanwhile() {
    let dir = TempDir::new().unwrap();
    let state = state(dir.path(), None);

    let (theirs, status, body) = while_another_opens(
        &state,
        "fresh",
        post(
            "/dashboard/api/chains",
            json!({"chain_key": "fresh", "content": "from the dashboard"}),
        ),
        || {
            let mut chain = open_handle(dir.path(), "fresh");
            chain
                .append("a", ThoughtType::Insight, "from the other opener")
                .unwrap();
            publish(&state, "fresh", chain)
        },
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bootstrapped"], false);
    assert!(is_live(&state, "fresh", &theirs));
    assert_eq!(theirs.read().await.thoughts().len(), 1);
    assert!(state.open_locks.is_empty());
}

#[tokio::test]
async fn a_chain_created_private_meanwhile_stays_closed_without_a_pin() {
    let dir = TempDir::new().unwrap();
    let state = state(dir.path(), None);

    let (_, status, body) = while_another_opens(
        &state,
        "fresh",
        post(
            "/dashboard/api/chains",
            json!({"chain_key": "fresh", "content": "from the dashboard"}),
        ),
        || {
            let operator = OperatorIdentity::load_or_create(dir.path()).unwrap();
            let mut chain = open_handle(dir.path(), "fresh");
            apply(
                &mut chain,
                &operator,
                &OperatorOp::SetMode {
                    mode: AccessMode::Allowlist,
                    keys: vec![],
                },
            )
            .unwrap();
            publish(&state, "fresh", chain)
        },
    )
    .await;

    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn an_agent_copy_waits_and_copies_into_the_handle_opened_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);

    let (theirs, status, body) = while_another_opens(
        &state,
        "target",
        post("/dashboard/api/agents/source/a/copy-to/target", json!({})),
        || publish(&state, "target", open_handle(dir.path(), "target")),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["copied"], 1);
    assert!(is_live(&state, "target", &theirs));
    assert_eq!(theirs.read().await.thoughts().len(), 1);
    assert!(state.open_locks.is_empty());
}

#[tokio::test]
async fn a_branch_waits_and_does_not_replace_a_chain_created_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);
    let point = open_handle(dir.path(), "source").thoughts()[0].id;

    let (theirs, status, body) = while_another_opens(
        &state,
        "fork",
        post(
            "/dashboard/api/chains/branch",
            json!({
                "source_chain_key": "source",
                "branch_thought_id": point.to_string(),
                "branch_chain_key": "fork",
            }),
        ),
        || publish(&state, "fork", open_handle(dir.path(), "fork")),
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(is_live(&state, "fork", &theirs));
    assert!(state.open_locks.is_empty());
}

#[tokio::test]
async fn the_lock_entry_stays_while_someone_waits_and_goes_with_the_last() {
    let locks = Arc::new(OpenLocks::new());
    let first = lock_chain_open(&locks, "k").await;
    let waiter = tokio::spawn({
        let locks = Arc::clone(&locks);
        async move {
            let _second = lock_chain_open(&locks, "k").await;
            // The waiter holds the same lock as the entry in the map.
            references(&locks, "k")
        }
    });
    while references(&locks, "k") < 3 {
        tokio::task::yield_now().await;
    }
    drop(first);
    assert_eq!(waiter.await.unwrap(), 2);
    assert!(locks.is_empty());
}

/// Deletes `key` as the dashboard and REST do, for a caller that already holds
/// its open lock.
fn delete_files(dir: &Path, key: &str) {
    deregister_chain(dir, key).unwrap();
}

#[tokio::test]
async fn a_first_open_does_not_bring_back_a_chain_deleted_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);

    let ((), status, body) = while_another_opens(
        &state,
        "source",
        get("/dashboard/api/chains/source/thoughts"),
        || delete_files(dir.path(), "source"),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(state.chains.is_empty());
    let registry = load_registered_chains(dir.path()).unwrap();
    assert!(!registry.chains.contains_key("source"));
}

#[tokio::test]
async fn a_reload_does_not_bring_back_a_chain_deleted_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);
    let app = dashboard_router(state.clone());
    let uri = "/dashboard/api/chains/source/thoughts";
    assert_eq!(send(&app, get(uri)).await.0, StatusCode::OK);
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "two")]);

    let ((), status, body) = while_another_opens(&state, "source", get(uri), || {
        let (_, live) = state.chains.remove("source").unwrap();
        live.try_write().unwrap().detach_persistence();
        delete_files(dir.path(), "source");
    })
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(state.chains.is_empty());
}

#[tokio::test]
async fn deleting_and_merging_away_wait_for_an_opener_and_remove_its_handle() {
    let delete = Request::builder()
        .method("DELETE")
        .uri("/dashboard/api/chains/source")
        .header("x-mentisdb-dashboard", "1")
        .body(Body::empty())
        .unwrap();
    let merge = post(
        "/dashboard/api/chains/merge",
        json!({"source_chain_key": "source", "target_chain_key": "target"}),
    );
    for request in [delete, merge] {
        let dir = TempDir::new().unwrap();
        for key in ["source", "target"] {
            seed_chain(dir.path(), key, &[("a", ThoughtType::Insight, "one")]);
        }
        let state = state(dir.path(), None);
        // Loaded already, so the only wait is the one for the removal.
        for key in ["source", "target"] {
            publish(&state, key, open_handle(dir.path(), key));
        }

        let (_, status, body) = while_another_opens(&state, "source", request, || {
            publish(&state, "source", open_handle(dir.path(), "source"))
        })
        .await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!state.chains.contains_key("source"));
        assert!(state.open_locks.is_empty());
        let registry = load_registered_chains(dir.path()).unwrap();
        assert!(!registry.chains.contains_key("source"));
    }
}

#[tokio::test]
async fn a_branch_does_not_bring_back_a_source_deleted_meanwhile() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "source", &[("a", ThoughtType::Insight, "one")]);
    let state = state(dir.path(), None);
    let point = open_handle(dir.path(), "source").thoughts()[0].id;
    let request = post(
        "/dashboard/api/chains/branch",
        json!({
            "source_chain_key": "source",
            "branch_thought_id": point.to_string(),
            "branch_chain_key": "fork",
        }),
    );

    let ((), status, body) = while_another_opens(&state, "fork", request, || {
        state.chains.remove("source");
        deregister_chain(dir.path(), "source").unwrap();
    })
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let chains = load_registered_chains(dir.path()).unwrap().chains;
    assert!(chains.is_empty(), "{:?}", chains.keys());
    assert!(!state.chains.contains_key("fork"));
}

#![cfg(feature = "server")]
//! The registry's `has_private` flag must be on disk as soon as a chain is made
//! private: a daemon that is killed (or restarts with `exec`) never runs `Drop`,
//! and `GET /v1/chains` trusts the flag for chains it has not opened.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
use mentisdb::server::{rest_router, MentisDbServiceConfig};
use mentisdb::{
    load_registered_chains, refresh_registered_chain_counts, MentisDb, StorageAdapterKind,
    ThoughtType,
};
use serde_json::Value;
use tower::util::ServiceExt;

/// Two public thoughts, then `set mode allowlist`, then the process "dies":
/// the handle is leaked, so nothing is flushed on drop.
fn killed_after_going_private(dir: &std::path::Path) {
    let operator = OperatorIdentity::load_or_create(dir).unwrap();
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(dir, "vault", StorageAdapterKind::Binary).unwrap();
    for text in ["public one", "public two"] {
        chain.append("alice", ThoughtType::Insight, text).unwrap();
    }
    let op = OperatorOp::SetMode {
        mode: mentisdb::access::AccessMode::Allowlist,
        keys: vec![],
    };
    apply(&mut chain, &operator, &op).unwrap();
    std::mem::forget(chain);
}

#[test]
fn going_private_is_registered_before_the_writer_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    killed_after_going_private(dir.path());
    let entry = load_registered_chains(dir.path()).unwrap().chains["vault"].clone();
    assert!(entry.has_private, "{entry:?}");
    assert_eq!(entry.public_thought_count, 2, "{entry:?}");
}

#[tokio::test]
async fn a_restarted_daemon_masks_the_chain_it_has_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    killed_after_going_private(dir.path());
    // What daemon startup does before serving: it repairs counts, not flags.
    refresh_registered_chain_counts(dir.path()).unwrap();

    let router = rest_router(MentisDbServiceConfig::new(
        dir.path().to_path_buf(),
        "other",
        StorageAdapterKind::Binary,
    ));
    let mut request = Request::get("/v1/chains").body(Body::empty()).unwrap();
    let peer = std::net::SocketAddr::from(([127, 0, 0, 1], 40000));
    request
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(peer));
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let listing: Value = serde_json::from_slice(&bytes).unwrap();
    let vault = listing["chains"]
        .as_array()
        .unwrap()
        .iter()
        .find(|chain| chain["chain_key"] == "vault")
        .unwrap();
    assert_eq!(vault["thought_count"], 2, "{vault}");
    assert_eq!(vault["agent_count"], 1, "the public author only: {vault}");
    assert_eq!(vault["storage_location"], "", "{vault}");
}

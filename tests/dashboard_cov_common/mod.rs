//! Helpers shared by the `dashboard_cov_*` test binaries. Each binary mounts
//! `src/dashboard.rs` as `crate::dashboard_impl` and drives its router over HTTP.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dashmap::DashMap;
use mentisdb::{MentisDb, SkillRegistry, StorageAdapterKind, ThoughtInput, ThoughtType};
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::RwLock;
use tower::util::ServiceExt;

use crate::dashboard_impl::{dashboard_router, DashboardState};

/// PIN used by the protected dashboards in these tests.
pub const PIN: &str = "cov-pin-1234";

/// One dashboard over its own temporary storage directory.
pub struct Fixture {
    pub dir: TempDir,
    pub app: axum::Router,
}

impl Fixture {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Send `method uri` with an optional JSON body and the CSRF opt-in header,
    /// signing in with the PIN bearer when `pin` is given.
    pub async fn call_as(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        pin: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-mentisdb-dashboard", "1");
        if let Some(pin) = pin {
            builder = builder.header("authorization", format!("Bearer {pin}"));
        }
        let body = match body {
            Some(value) => {
                builder = builder.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        send(&self.app, builder.body(body).unwrap()).await
    }

    pub async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.call_as("GET", uri, None, None).await
    }

    pub async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.call_as("POST", uri, Some(body), None).await
    }
}

/// Send one request and decode the body as JSON (`Null` when it is not JSON).
pub async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A dashboard state over `dir` with an optional PIN.
pub fn state(dir: &Path, pin: Option<&str>) -> DashboardState {
    DashboardState {
        chains: Arc::new(DashMap::<String, Arc<RwLock<MentisDb>>>::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(dir).unwrap())),
        mentisdb_dir: dir.to_path_buf(),
        default_chain_key: "source".to_string(),
        dashboard_pin: pin.map(str::to_string),
        sessions: Arc::new(Mutex::new(HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        auto_flush: Arc::new(AtomicBool::new(true)),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    }
}

/// A fresh dashboard without a PIN, after `seed` has prepared its directory.
pub fn open_with(seed: impl FnOnce(&Path)) -> Fixture {
    build(None, seed)
}

/// A fresh PIN-protected dashboard, after `seed` has prepared its directory.
pub fn protected_with(seed: impl FnOnce(&Path)) -> Fixture {
    build(Some(PIN), seed)
}

fn build(pin: Option<&str>, seed: impl FnOnce(&Path)) -> Fixture {
    let dir = TempDir::new().unwrap();
    seed(dir.path());
    let app = dashboard_router(state(dir.path(), pin));
    Fixture { dir, app }
}

/// Append `(agent, type, content)` thoughts to the chain `key` in `dir`.
pub fn seed_chain(dir: &Path, key: &str, thoughts: &[(&str, ThoughtType, &str)]) {
    let mut chain =
        MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap();
    for (agent, kind, content) in thoughts {
        chain
            .append_thought(agent, ThoughtInput::new(*kind, *content))
            .unwrap();
    }
}

/// Reopen the chain from disk: what the dashboard persisted, not what it cached.
pub fn reopen(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap()
}

/// Read an atomic flag of the dashboard state.
pub fn flag(value: &AtomicBool) -> bool {
    value.load(Ordering::Relaxed)
}

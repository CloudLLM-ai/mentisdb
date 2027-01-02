//! Web dashboard for the `mentisdb` binary.
//!
//! This module exposes a self-contained HTML dashboard at `/dashboard` on a
//! configurable port (default 9475).  All static HTML is embedded via
//! `include_str!` so the binary has no runtime file-system dependency on
//! frontend assets.
//!
//! # Authentication
//!
//! When [`DashboardState::dashboard_pin`] is set, every request under
//! `/dashboard` (except the login page itself) is gated by a PIN check:
//!
//! - `Authorization: Bearer <pin>` HTTP header, **or**
//! - `mentisdb_pin=<pin>` browser cookie (set automatically after a
//!   successful `/dashboard/login` form POST).
//!
//! If neither is present the request is redirected to `/dashboard/login`.

use crate::{
    auth::{
        parse_bearer_token_access, BearerTokenError, BearerTokenRecord, BearerTokenScope,
        BearerTokenStore, MENTISDB_BEARER_TOKEN_ACCESS_ENV,
    },
    deregister_chain, load_registered_chains, AgentStatus, BinaryStorageAdapter,
    ManagedVectorProviderKind, MentisDb, PublicKeyAlgorithm, RankedSearchGraph, RankedSearchQuery,
    SkillFormat, SkillRegistry, SkillUpload, StorageAdapterKind, Thought, ThoughtInput,
    ThoughtQuery, ThoughtRelationKind, ThoughtRole, ThoughtType,
};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
    Form, Json, Router,
};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use tokio::sync::RwLock;
use uuid::Uuid;

use pin_guard::PinCheck;

/// Data endpoint and embedded files of the 3D memory view. Declared here, with a path, so the test
/// binaries that mount this file get it too.
#[path = "dashboard_graph.rs"]
pub(crate) mod graph;
#[path = "dashboard_ui.rs"]
pub(crate) mod ui;

/// Known devices and the lifetime guess budget behind the dashboard PIN.
#[path = "dashboard_pin.rs"]
pub(crate) mod pin_guard;

// ── Embedded static HTML ──────────────────────────────────────────────────────

/// Main dashboard page HTML.
const DASHBOARD_HTML: &str = include_str!("dashboard_static/index.html");

/// Login page HTML (used only when a PIN is configured), before the version is
/// written into it.
const LOGIN_HTML: &str = include_str!("dashboard_static/login.html");

/// Where [`LOGIN_HTML`] shows the running version, under the PIN box.
const LOGIN_VERSION_PLACEHOLDER: &str = "{{MENTISDB_VERSION}}";

/// The login page as served: [`LOGIN_HTML`] with the crate version written in
/// once, so the page needs no script and no request to show it.
static LOGIN_PAGE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    LOGIN_HTML.replace(LOGIN_VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"))
});

// ── State ─────────────────────────────────────────────────────────────────────

/// Shared state threaded through every dashboard handler.
///
/// All fields wrap their data in `Arc` so cloning the state is cheap; the
/// clone is used by the PIN authentication middleware.
#[derive(Clone)]
pub(crate) struct DashboardState {
    /// Live chain map shared with the REST service.
    pub chains: Arc<DashMap<String, Arc<RwLock<MentisDb>>>>,
    /// Per-chain open locks shared with the REST service.
    pub open_locks: Arc<OpenLocks>,
    /// Live skill registry shared with the REST service.
    pub skills: Arc<RwLock<SkillRegistry>>,
    /// On-disk directory where chain files are stored.
    pub mentisdb_dir: PathBuf,
    /// Default chain key resolved when none is specified.
    #[allow(dead_code)]
    pub default_chain_key: String,
    /// Optional PIN required to access the dashboard.
    pub dashboard_pin: Option<String>,
    /// Server-side session tokens issued after successful PIN login.
    /// Maps random session token → issue time, so the PIN itself is never
    /// stored in the browser cookie.
    pub sessions: Arc<StdMutex<HashMap<String, Instant>>>,
    /// Storage adapter kind used when opening chains from disk.
    pub default_storage_adapter: StorageAdapterKind,
    /// How newly opened chains are set up, shared with the REST service.
    pub chain_settings: ChainSettings,
    /// Whether MCP HTTP endpoints require bearer-token authorization.
    pub bearer_token_access: Arc<AtomicBool>,
    /// Optional TUI state so the dashboard can push live config updates back
    /// to the terminal UI when settings are edited from the web interface.
    #[cfg(not(test))]
    pub tui_state: Option<Arc<std::sync::Mutex<crate::tui::TuiState>>>,
}

// ── Live chain settings ──────────────────────────────────────────────────────

/// What every live chain handle is set up with, whoever opens it. The REST
/// service and the dashboard share one, so the dashboard's auto flush setting
/// reaches the handles the service opens too.
#[derive(Clone)]
pub struct ChainSettings {
    /// Whether each append reaches disk by itself rather than in a group.
    pub auto_flush: Arc<AtomicBool>,
    /// Similarity above which a new thought supersedes an earlier one.
    pub dedup_threshold: Option<f32>,
    /// How many recent thoughts deduplication compares with.
    pub dedup_scan_window: usize,
    /// Told of every thought appended; `None` delivers nothing.
    pub webhooks: Option<mentisdb::webhooks::WebhookManager>,
}

impl Default for ChainSettings {
    fn default() -> Self {
        Self {
            auto_flush: Arc::new(AtomicBool::new(true)),
            dedup_threshold: None,
            dedup_scan_window: 64,
            webhooks: None,
        }
    }
}

impl ChainSettings {
    /// Set up a handle just opened, before it goes into the live map.
    pub fn apply(&self, chain: &mut MentisDb) -> std::io::Result<()> {
        chain.set_auto_flush(self.auto_flush.load(Ordering::Relaxed))?;
        chain.with_dedup_threshold(self.dedup_threshold);
        chain.with_dedup_scan_window(self.dedup_scan_window);
        if let Some(webhooks) = &self.webhooks {
            chain.with_webhook_manager(webhooks.clone());
        }
        chain.apply_persisted_managed_vector_sidecars()?;
        Ok(())
    }
}

// ── Chain open locks ─────────────────────────────────────────────────────────

/// One lock per chain key, held while the chain's live handle is opened,
/// created or replaced, so that a chain never has two live handles.
pub type OpenLocks = DashMap<String, Arc<tokio::sync::Mutex<()>>>;

/// The open lock of one chain, held until dropped. The map entry goes with the
/// last holder, so no two callers ever hold different locks for one chain.
pub struct OpenGuard<'a> {
    locks: &'a OpenLocks,
    chain_key: String,
    held: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for OpenGuard<'_> {
    fn drop(&mut self) {
        self.held = None;
        // One reference is the map's own: any other belongs to a waiter.
        self.locks
            .remove_if(&self.chain_key, |_, lock| Arc::strong_count(lock) == 1);
    }
}

/// Wait for the open lock of `chain_key`.
pub async fn lock_chain_open<'a>(locks: &'a OpenLocks, chain_key: &str) -> OpenGuard<'a> {
    let lock = Arc::clone(&locks.entry(chain_key.to_string()).or_default());
    OpenGuard {
        locks,
        chain_key: chain_key.to_string(),
        held: Some(lock.lock_owned().await),
    }
}

/// Delete a chain: evict its live handle, then its registry entry and files.
///
/// Holds the chain's open lock throughout, so that nobody opens the files
/// again between the two and keeps a deleted chain alive.
pub async fn remove_chain(
    chains: &DashMap<String, Arc<RwLock<MentisDb>>>,
    locks: &OpenLocks,
    chain_dir: &std::path::Path,
    chain_key: &str,
) -> std::io::Result<()> {
    let _open = lock_chain_open(locks, chain_key).await;
    if let Some((_, arc)) = chains.remove(chain_key) {
        // Surviving handles must not write the chain back when they drop.
        arc.write().await.detach_persistence();
    }
    deregister_chain(chain_dir, chain_key)
}

/// What a merge moved.
pub(crate) struct Merged {
    pub(crate) thoughts_copied: usize,
    pub(crate) agents_remapped: usize,
}

/// Move the thoughts of chain `source_key` into `target_key` and delete the
/// source, as the MCP, REST and dashboard merges do. Both chains must be open.
///
/// Both stay locked until the source is gone: a save to it waits and then finds
/// it removed, so none is answered and then deleted with it. If a copy fails
/// the source stays, and the target keeps the copies made until then.
///
/// # Errors
///
/// `InvalidInput` for one chain given twice or a source that must not be
/// merged, `NotFound` for a chain that is gone, the access error of a target
/// that takes signed thoughts only, and any error of writing or deleting.
pub(crate) async fn merge_chain(
    chains: &DashMap<String, Arc<RwLock<MentisDb>>>,
    locks: &OpenLocks,
    chain_dir: &std::path::Path,
    source_key: &str,
    target_key: &str,
) -> std::io::Result<Merged> {
    use std::io::{Error, ErrorKind};
    let same = || {
        Error::new(
            ErrorKind::InvalidInput,
            "source and target chain must differ",
        )
    };
    if source_key == target_key {
        return Err(same());
    }
    // In key order, so that two opposite merges cannot block each other.
    let source_first = source_key < target_key;
    let (first, second) = if source_first {
        (source_key, target_key)
    } else {
        (target_key, source_key)
    };
    let _first = lock_chain_open(locks, first).await;
    let _second = lock_chain_open(locks, second).await;
    let live = |key: &str| {
        chains
            .get(key)
            .map(|chain| Arc::clone(chain.value()))
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("chain '{key}' not found")))
    };
    let (source, target) = (live(source_key)?, live(target_key)?);
    if Arc::ptr_eq(&source, &target) {
        return Err(same());
    }
    let (mut src, mut tgt) = if source_first {
        let src = source.write().await;
        (src, target.write().await)
    } else {
        let tgt = target.write().await;
        (source.write().await, tgt)
    };
    if src.storage_location() == tgt.storage_location() {
        return Err(same());
    }
    // Merged thoughts are re-appended unsigned, which a signed or allowlist
    // target refuses thought by thought; refuse up front instead.
    if tgt.access_policy().mode != crate::access::AccessMode::Open {
        return Err(crate::access::AccessError::SignatureRequired.into_io());
    }
    // Merging re-appends thoughts unsigned and deletes the source: it would
    // publish private segments and discard signatures, so it is refused.
    if let Some(reason) = src.merge_blocker() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("cannot merge '{source_key}': {reason}"),
        ));
    }

    let agents = agent_remap(&src, &tgt);
    let mut thoughts_copied = 0;
    // Governance records are bound to their chain's key and head, and
    // `append_thought` refuses the reserved type.
    for thought in src
        .thoughts()
        .iter()
        .filter(|thought| thought.thought_type != ThoughtType::AccessPolicy)
    {
        let agent = agents.get(&thought.agent_id).unwrap_or(&thought.agent_id);
        let mut input = ThoughtInput::new(thought.thought_type, thought.content.clone());
        input.role = thought.role;
        input.importance = thought.importance;
        input.confidence = thought.confidence;
        input.tags = thought.tags.clone();
        input.concepts = thought.concepts.clone();
        tgt.append_copied_thought(agent, input)
            .map_err(|error| kept(source_key, error))?;
        thoughts_copied += 1;
    }
    tgt.flush().map_err(|error| kept(source_key, error))?;

    // Everything is in the target: the source goes.
    chains.remove(source_key);
    src.detach_persistence();
    deregister_chain(chain_dir, source_key)?;
    Ok(Merged {
        thoughts_copied,
        agents_remapped: agents.iter().filter(|(from, to)| from != to).count(),
    })
}

/// The error of a merge that stopped before its source was deleted.
fn kept(source_key: &str, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(
        error.kind(),
        format!("merge failed, '{source_key}' is kept as it was: {error}"),
    )
}

/// The target agent that takes over each source agent: the same id if the
/// target has it, else the one whose id shares the most characters, then the
/// one with more thoughts. A target without agents takes the ids as they are.
fn agent_remap(source: &MentisDb, target: &MentisDb) -> HashMap<String, String> {
    let mut counts: HashMap<&str, u64> = HashMap::new();
    for thought in target.thoughts() {
        *counts.entry(&thought.agent_id).or_insert(0) += 1;
    }
    let candidates: Vec<&String> = target.agent_registry().agents.keys().collect();
    let mut remap = HashMap::new();
    for thought in source.thoughts() {
        let from = &thought.agent_id;
        if remap.contains_key(from) {
            continue;
        }
        let to = if candidates.contains(&from) {
            from.clone()
        } else {
            let chars: std::collections::HashSet<char> = from.chars().collect();
            let count = |id: &str| counts.get(id).copied().unwrap_or(0);
            candidates
                .iter()
                .max_by(|a, b| {
                    jaccard_char_similarity(&chars, a)
                        .partial_cmp(&jaccard_char_similarity(&chars, b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| count(a).cmp(&count(b)))
                })
                .map_or_else(|| from.clone(), |best| (*best).clone())
        };
        remap.insert(from.clone(), to);
    }
    remap
}

// ── Exposure warnings ─────────────────────────────────────────────────────────

/// Set by `start_servers` when an MCP or REST listener (plain or HTTPS) is
/// bound to a non-loopback address (`MENTISDB_BIND_HOST=0.0.0.0`, the Docker
/// image's default, or a LAN/VPS address).
pub(crate) static API_EXPOSED: AtomicBool = AtomicBool::new(false);

/// Set by `start_servers` when the dashboard listener is bound to a
/// non-loopback address.
pub(crate) static DASHBOARD_EXPOSED: AtomicBool = AtomicBool::new(false);

/// Operator-facing warnings for a daemon that other machines can reach but
/// that is not (fully) authenticated.
///
/// - `api_exposed`: an MCP or REST listener is bound to a non-loopback address.
/// - `dashboard_exposed`: the dashboard listener is bound to one.
/// - `bearer_on`: bearer-token enforcement (`MENTISDB_BEARER_TOKEN_ACCESS`).
/// - `pin_set`: the dashboard has a PIN.
///
/// A loopback-only daemon is the safe default and returns no warnings. The
/// texts name the fix; they never refuse to start, so existing Docker users
/// keep running. The same list feeds the startup log, the terminal UI and the
/// dashboard banner.
pub(crate) fn exposure_warnings(
    api_exposed: bool,
    dashboard_exposed: bool,
    bearer_on: bool,
    pin_set: bool,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if api_exposed && !bearer_on {
        warnings.push(
            "SECURITY: MCP and REST are reachable from other machines and bearer-token \
             enforcement is OFF, so anyone who can reach them can read and write every \
             chain. Set MENTISDB_BEARER_TOKEN_ACCESS=true and create tokens \
             (`mentisdb bearertoken create`), or bind to loopback. In Docker, publish \
             the ports on loopback only: -p 127.0.0.1:9471:9471 -p 127.0.0.1:9472:9472."
                .to_string(),
        );
    }
    if dashboard_exposed && !pin_set {
        warnings.push(
            "SECURITY: the dashboard is reachable from other machines and has no PIN. \
             Set MENTISDB_DASHBOARD_PIN (a long one: it is the only barrier) or bind \
             to loopback."
                .to_string(),
        );
    }
    warnings
}

// ── Router builder ────────────────────────────────────────────────────────────

/// Build and return the complete dashboard [`Router`].
///
/// Routes under `/dashboard` and `/dashboard/api/**` are protected by the
/// PIN middleware when `state.dashboard_pin` is set.  The login endpoints
/// are always public so the user can authenticate.
pub(crate) fn dashboard_router(state: DashboardState) -> Router {
    // ── API sub-router ────────────────────────────────────────────────────
    let api = Router::new()
        // Chain listing
        .route("/chains", get(api_chains))
        .route("/chains", post(api_bootstrap_chain))
        .route(
            "/chains/{chain_key}",
            get(api_chain_detail).delete(api_delete_chain),
        )
        .route(
            "/chains/{chain_key}/vectors/{provider_key}/enable",
            post(api_enable_vector_sidecar),
        )
        .route(
            "/chains/{chain_key}/vectors/{provider_key}/disable",
            post(api_disable_vector_sidecar),
        )
        .route(
            "/chains/{chain_key}/vectors/{provider_key}/sync",
            post(api_sync_vector_sidecar),
        )
        .route(
            "/chains/{chain_key}/vectors/{provider_key}/rebuild",
            post(api_rebuild_vector_sidecar),
        )
        // Thoughts for a chain
        .route("/chains/{chain_key}/thoughts", get(api_chain_thoughts))
        .route("/chains/{chain_key}/search", get(api_chain_search))
        // Compact window of a chain for the 3D memory view
        .route("/chains/{chain_key}/graph", get(graph::api_chain_graph))
        .route(
            "/chains/{chain_key}/search/bundles",
            get(api_chain_search_bundles),
        )
        .route(
            "/chains/{chain_key}/search/agents",
            get(api_chain_search_agents),
        )
        // Single thought lookup
        .route("/thoughts/{chain_key}/{thought_id}", get(api_get_thought))
        // Thoughts for an agent within a chain
        .route(
            "/chains/{chain_key}/agents/{agent_id}/thoughts",
            get(api_agent_thoughts),
        )
        // Operator-only administration of who may write to, and read, a chain
        .route(
            "/chains/{chain_key}/access",
            get(api_chain_access_show).post(api_chain_access_apply),
        )
        // Agent listing — all chains
        .route("/agents", get(api_agents_all).post(api_create_agent))
        // Agent listing — single chain
        .route("/agents/{chain_key}", get(api_agents_by_chain))
        // Single-agent read + patch
        .route(
            "/agents/{chain_key}/{agent_id}",
            get(api_get_agent).patch(api_patch_agent),
        )
        // Agent lifecycle mutations
        .route(
            "/agents/{chain_key}/{agent_id}/revoke",
            post(api_revoke_agent),
        )
        .route(
            "/agents/{chain_key}/{agent_id}/activate",
            post(api_activate_agent),
        )
        // Agent key management
        .route(
            "/agents/{chain_key}/{agent_id}/keys",
            post(api_add_agent_key),
        )
        .route(
            "/agents/{chain_key}/{agent_id}/keys/{key_id}",
            delete(api_delete_agent_key),
        )
        // Agent memory export
        .route(
            "/agents/{chain_key}/{agent_id}/memory-markdown",
            get(api_agent_memory_markdown),
        )
        // Bulk import from MEMORY.md format
        .route(
            "/chains/{chain_key}/import-markdown",
            post(api_import_markdown),
        )
        // Copy agent memories to another chain
        .route(
            "/agents/{chain_key}/{agent_id}/copy-to/{target_chain_key}",
            post(api_copy_agent_to_chain),
        )
        // Merge all thoughts from a source chain into a target chain, then delete the source
        .route("/chains/merge", post(api_merge_chains))
        .route("/chains/branch", post(api_branch_chain))
        // Skill listing, reading, and uploading
        .route("/skills", get(api_skills).post(api_upload_skill))
        .route(
            "/skills/{skill_id}",
            get(api_get_skill).delete(api_delete_skill),
        )
        .route("/skills/{skill_id}/versions", get(api_skill_versions))
        .route("/skills/{skill_id}/diff", get(api_skill_diff))
        .route("/skills/{skill_id}/revoke", post(api_revoke_skill))
        .route("/skills/{skill_id}/deprecate", post(api_deprecate_skill))
        // Version
        .route("/version", get(api_version))
        // Background storage-format migrations
        .route("/migrations", get(api_migrations))
        // Settings
        .route("/settings", get(api_settings).post(api_update_settings))
        .route("/restart", post(api_restart_daemon))
        // Bearer-token management
        .route(
            "/bearer-tokens",
            get(api_bearer_tokens).post(api_create_bearer_token),
        )
        .route(
            "/bearer-tokens/{alias}/revoke",
            post(api_revoke_bearer_token),
        )
        .route("/bearer-tokens/{alias}", delete(api_delete_bearer_token));

    // ── Protected surface (PIN-gated when pin is set) ─────────────────────
    let api = api.layer(middleware::from_fn(csrf_guard_middleware));

    let protected = Router::new()
        .route("/dashboard", get(serve_dashboard))
        .route("/dashboard/", get(serve_dashboard))
        .route(
            "/dashboard/assets/graph3d/{*path}",
            get(graph::serve_graph_asset),
        )
        .nest("/dashboard/api", api)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            pin_auth_middleware,
        ));

    // ── Full dashboard router ─────────────────────────────────────────────
    // The login POST sits under the same Origin/CSRF check as the API, and the
    // Host allowlist wraps every route (GET included) to defeat DNS rebinding.
    Router::new()
        .merge(protected)
        .route("/dashboard/login", get(serve_login))
        .route("/dashboard/assets/ui/{*path}", get(ui::serve_ui_asset))
        .route(
            "/dashboard/login",
            post(handle_login).layer(middleware::from_fn(csrf_guard_middleware)),
        )
        .with_state(state)
        .layer(middleware::from_fn(host_allowlist_middleware))
        .layer(middleware::from_fn(security_headers_middleware))
}

/// Content-Security-Policy of every dashboard response.
///
/// The single-file UI uses inline script and style, so those stay allowed;
/// everything else is pinned to the same origin. The directives that matter
/// most as defence in depth: `frame-ancestors 'none'` (no clickjacking of the
/// state-changing UI), `base-uri 'none'`, `object-src 'none'`, `form-action 'self'`.
pub(crate) const DASHBOARD_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'";

/// Adds CSP, `nosniff`, `X-Frame-Options` and `Referrer-Policy: same-origin`
/// to every dashboard response so rendered thought content cannot be framed or
/// sniffed into script, and links to other sites never leak the dashboard URL.
///
/// The referrer policy is `same-origin`, not `no-referrer`: under `no-referrer`
/// browsers send `Origin: null` on every POST, including the dashboard's own
/// login form and API calls, which [`csrf_guard_middleware`] cannot tell apart
/// from a cross-site request. `same-origin` keeps the real `Origin` and
/// `Referer` on same-origin requests and sends nothing to other origins.
async fn security_headers_middleware(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("content-security-policy", DASHBOARD_CSP),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
    ] {
        headers.insert(
            header::HeaderName::from_static(name),
            header::HeaderValue::from_static(value),
        );
    }
    response
}

// ── Host allowlist (DNS-rebinding defence) ────────────────────────────────────

/// Environment variable with extra comma-separated hostnames/IPs the dashboard
/// accepts in the `Host` header (e.g. a reverse-proxy or public DNS name).
pub(crate) const DASHBOARD_ALLOWED_HOSTS_ENV: &str = "MENTISDB_DASHBOARD_ALLOWED_HOSTS";

/// Environment variable naming the address or DNS name the daemon is reached by.
const BIND_HOST_ENV: &str = "MENTISDB_BIND_HOST";

/// Well-known alias that resolves to `127.0.0.1` and that the generated TLS
/// certificate always covers.
///
/// The name is a public DNS record MentisDB does not control, so it is a
/// trust anchor only where it has a purpose: on TLS listeners (its job is to
/// be the name the HTTPS certificate carries). Plain-HTTP listeners accept it
/// only when the operator lists it in `MENTISDB_DASHBOARD_ALLOWED_HOSTS`.
const ALIAS_HOST: &str = "my.mentisdb.com";

/// Marker request extension saying whether the connection a request arrived
/// on is TLS.
///
/// MentisDB's own listeners set it on every request: `true` on the HTTPS MCP,
/// HTTPS REST and dashboard listeners, `false` on the plain-HTTP ones. The
/// `Host` policy reads it to decide whether the `my.mentisdb.com` alias is
/// accepted (TLS listeners only, unless it is listed in
/// `MENTISDB_DASHBOARD_ALLOWED_HOSTS`).
///
/// A request without the extension is treated as plain HTTP, the stricter
/// answer. An embedder that serves a MentisDB router behind its own TLS
/// acceptor can add `axum::Extension(ListenerTls(true))` as a layer to get the
/// TLS behaviour.
///
/// # Examples
///
/// ```
/// use mentisdb::server::ListenerTls;
///
/// assert_ne!(ListenerTls(true), ListenerTls(false));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenerTls(
    /// `true` when the connection is TLS (HTTPS), `false` for plain HTTP.
    pub bool,
);

/// Whether a request arrived on a TLS listener; plain HTTP when unmarked.
pub(crate) fn request_is_tls<B>(request: &axum::http::Request<B>) -> bool {
    request
        .extensions()
        .get::<ListenerTls>()
        .is_some_and(|marker| marker.0)
}

/// Strip the port and IPv6 brackets from a `Host` authority and lowercase it.
fn normalize_host(authority: &str) -> String {
    let authority = authority.trim();
    let host = if let Some(rest) = authority.strip_prefix('[') {
        // "[::1]:9475" -> "::1"
        rest.split(']').next().unwrap_or(rest)
    } else {
        // "example.com:9475" -> "example.com" (a bare IPv6 has several colons
        // and no brackets; leave it alone).
        match authority.matches(':').count() {
            1 => authority.split(':').next().unwrap_or(authority),
            _ => authority,
        }
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// The set of `Host` values this daemon answers to, on every listener.
///
/// One policy serves the dashboard, the REST and MCP browser guard and the
/// `cloudllm_mcp` host allowlist, so the listeners cannot drift apart:
/// [`allows`](Self::allows) answers one `Host` header, and
/// [`library_hosts`](Self::library_hosts) renders the same decision as the
/// static list `cloudllm_mcp` 0.4 wants (its check cannot call back into
/// MentisDB, and on a loopback bind it would otherwise accept only
/// `localhost`, `127.0.0.1` and `[::1]`).
///
/// Allowed: `localhost`, `127.0.0.1`, `[::1]`, the configured
/// `MENTISDB_BIND_HOST`, every `MENTISDB_DASHBOARD_ALLOWED_HOSTS` entry, when
/// `MENTISDB_BIND_HOST` is a wildcard address the machine's own interface IPs,
/// and, **on TLS listeners only**, the documented `my.mentisdb.com` alias. A
/// plain-HTTP listener accepts the alias only when it is listed in
/// `MENTISDB_DASHBOARD_ALLOWED_HOSTS`: the alias is a public DNS name, and
/// whoever controls it could otherwise rebind it to `127.0.0.1` and reach a
/// plain listener as "same-origin".
#[derive(Debug, Clone, Default)]
pub(crate) struct HostPolicy {
    /// Entries of `MENTISDB_DASHBOARD_ALLOWED_HOSTS`, trimmed and non-empty.
    extra: Vec<String>,
    /// `MENTISDB_BIND_HOST`, trimmed, when set and non-empty.
    bind: Option<String>,
    /// Whether the policy is for a TLS listener (the alias is accepted).
    tls: bool,
}

impl HostPolicy {
    /// Read the policy for a TLS (`tls == true`) or plain-HTTP listener from
    /// the environment as it is right now.
    pub(crate) fn from_env(tls: bool) -> Self {
        let extra = std::env::var(DASHBOARD_ALLOWED_HOSTS_ENV)
            .map(|list| {
                list.split(',')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let bind = std::env::var(BIND_HOST_ENV)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        Self::new(extra, bind, tls)
    }

    /// A policy from explicit values, as [`from_env`](Self::from_env) would
    /// read them: the entries of `MENTISDB_DASHBOARD_ALLOWED_HOSTS` and the
    /// value of `MENTISDB_BIND_HOST`. Empty entries and an empty bind host
    /// are dropped, so tests need not touch the process environment. `tls`
    /// says whether the policy is for a TLS listener.
    pub(crate) fn new(extra: Vec<String>, bind: Option<String>, tls: bool) -> Self {
        Self {
            tls,
            extra: extra
                .into_iter()
                .map(|entry| entry.trim().to_string())
                .filter(|entry| !entry.is_empty())
                .collect(),
            bind: bind
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        }
    }

    /// Whether `authority` (a `Host` header value) names this daemon.
    pub(crate) fn allows(&self, authority: &str) -> bool {
        let host = normalize_host(authority);
        if host.is_empty() {
            return false;
        }
        if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1")
            || (self.tls && host == ALIAS_HOST)
        {
            return true;
        }
        let host_ip = host.parse::<IpAddr>().ok();
        let same = |candidate: &str| {
            let candidate = normalize_host(candidate);
            match (candidate.parse::<IpAddr>().ok(), host_ip) {
                (Some(a), Some(b)) => a == b,
                _ => candidate == host,
            }
        };
        if self.extra.iter().any(|entry| same(entry)) {
            return true;
        }
        let Some(bind) = &self.bind else {
            return false;
        };
        match bind.parse::<IpAddr>() {
            Ok(bind_ip) if bind_ip.is_unspecified() => {
                // Wildcard bind (LAN/VPS use): accept our own interface IPs.
                match (host_ip, if_addrs::get_if_addrs()) {
                    (Some(ip), Ok(interfaces)) => {
                        interfaces.iter().any(|iface| iface.addr.ip() == ip)
                    }
                    _ => false,
                }
            }
            Ok(bind_ip) => host_ip == Some(bind_ip),
            Err(_) => same(bind),
        }
    }

    /// This policy as the `Host` list `cloudllm_mcp` expects: host names and
    /// IPs without a port, IPv6 in brackets.
    ///
    /// The list says what [`allows`](Self::allows) says at the time of the
    /// call, so build the router after the environment is final. An IPv6
    /// address is listed in its canonical form; a client that writes the same
    /// address in a longer form (`[0:0:0:0:0:0:0:1]`) is turned away by the
    /// library but still accepted by the dashboard.
    // Used by `server.rs`; several integration tests compile this file on its
    // own (`#[path]`) and never reach it.
    #[allow(dead_code)]
    pub(crate) fn library_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "[::1]"]
            .map(str::to_string)
            .into();
        if self.tls {
            hosts.push(ALIAS_HOST.to_string());
        }
        hosts.extend(self.extra.iter().map(|entry| listed(entry)));
        if let Some(bind) = &self.bind {
            match bind.parse::<IpAddr>() {
                Ok(ip) if ip.is_unspecified() => {
                    if let Ok(interfaces) = if_addrs::get_if_addrs() {
                        hosts.extend(interfaces.iter().map(|iface| bracketed(iface.addr.ip())));
                    }
                }
                _ => hosts.push(listed(bind)),
            }
        }
        hosts.sort();
        hosts.dedup();
        hosts
    }
}

/// A configured host name or IP as `cloudllm_mcp` lists it: no port, IPv6 in
/// brackets, lower case.
// Used through `HostPolicy::library_hosts`; see the note there.
#[allow(dead_code)]
fn listed(entry: &str) -> String {
    let host = normalize_host(entry);
    match host.parse::<IpAddr>() {
        Ok(ip) => bracketed(ip),
        Err(_) => host,
    }
}

/// An IP as it appears in a `Host` header: IPv6 in brackets.
// Used through `HostPolicy::library_hosts`; see the note there.
#[allow(dead_code)]
fn bracketed(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

/// Decide whether `authority` (a `Host` header value) names this daemon.
///
/// See [`HostPolicy`] for the rules; `tls` says whether the listener is TLS
/// (see [`ListenerTls`]). This reads the policy from the environment on every
/// call so a change to `.env`-sourced variables in tests takes effect at once.
pub(crate) fn dashboard_host_allowed(authority: &str, tls: bool) -> bool {
    HostPolicy::from_env(tls).allows(authority)
}

/// Reject requests whose `Host` is not one of this daemon's own names.
///
/// A DNS-rebinding page resolves its own hostname to 127.0.0.1 and then talks
/// to the dashboard as "same-origin", bypassing the Origin check and CORS. The
/// browser still sends the attacker's hostname in `Host`, so refusing unknown
/// hosts closes that path for every method. Requests with no Host at all
/// (HTTP/1.0, in-process callers) cannot be browser-driven rebinding.
async fn host_allowlist_middleware(request: axum::extract::Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.as_str().to_string()));
    if let Some(host) = host {
        if !dashboard_host_allowed(&host, request_is_tls(&request)) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!(
                        "host '{host}' is not allowed; set {DASHBOARD_ALLOWED_HOSTS_ENV} to a comma-separated list of permitted hostnames"
                    )
                })),
            )
                .into_response();
        }
    }
    next.run(request).await
}

// ── CSRF guard middleware ─────────────────────────────────────────────────────

/// Name of the custom header non-browser clients must send on state-changing
/// dashboard API requests that carry no `Origin`/`Referer`.
pub(crate) const DASHBOARD_CSRF_HEADER: &str = "x-mentisdb-dashboard";

/// Extract the authority (`host[:port]`) from an origin or referer URL.
fn url_authority(value: &str) -> Option<&str> {
    let rest = value.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() {
        None
    } else {
        Some(authority)
    }
}

/// Reject cross-site state-changing requests to the dashboard API.
///
/// Safe methods (GET/HEAD/OPTIONS) pass. Other methods are checked in this
/// order, and the first signal present decides:
///
/// 1. `Origin`, unless it is the opaque `null`: its authority must equal
///    `Host` (or the URI authority on HTTP/2).
/// 2. `Sec-Fetch-Site`: must be `same-origin`. Browsers set it and page
///    scripts cannot, so it proves a same-origin request even when the browser
///    sent `Origin: null` (an older dashboard build's `Referrer-Policy:
///    no-referrer` still cached by the browser, privacy extensions, or a
///    stricter policy injected by a proxy).
/// 3. `Referer`: its authority must equal `Host`.
/// 4. None of the above (curl, the CLI, scripts): the request must carry
///    `X-MentisDB-Dashboard: 1`. A cross-site page cannot add that header
///    without a CORS preflight, which the dashboard never answers.
///
/// A sandboxed or `data:` attacker page sends `Origin: null` together with
/// `Sec-Fetch-Site: cross-site`, so treating `null` as "no origin" does not
/// let it through.
async fn csrf_guard_middleware(request: axum::extract::Request, next: Next) -> Response {
    use axum::http::Method;
    let method = request.method();
    if method == Method::GET || method == Method::HEAD || method == Method::OPTIONS {
        return next.run(request).await;
    }
    let headers = request.headers();
    // HTTP/2 carries the authority in the request URI rather than a Host header.
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| request.uri().authority().map(|a| a.as_str()));
    let header_str = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    // `Origin: null` is opaque: it says nothing about where the request came
    // from, so fall through to the next signal instead of rejecting outright.
    let origin = header_str("origin").filter(|o| !o.trim().eq_ignore_ascii_case("null"));
    let fetch_site = header_str("sec-fetch-site");
    let referer = header_str("referer");
    let same_host = |url: &str| match (url_authority(url), host) {
        (Some(a), Some(h)) => a.eq_ignore_ascii_case(h),
        _ => false,
    };
    let allowed = if let Some(o) = origin {
        same_host(o)
    } else if let Some(site) = fetch_site {
        site.trim().eq_ignore_ascii_case("same-origin")
    } else if let Some(r) = referer {
        same_host(r)
    } else {
        header_str(DASHBOARD_CSRF_HEADER) == Some("1")
    };
    if allowed {
        next.run(request).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "cross-origin request rejected; non-browser clients must send 'X-MentisDB-Dashboard: 1'"
            })),
        )
            .into_response()
    }
}

// ── PIN authentication middleware ─────────────────────────────────────────────

/// Axum middleware that enforces the dashboard PIN.
///
/// Passes the request through unchanged when no PIN is configured.
/// When a PIN is set it accepts:
///
/// - `Authorization: Bearer <pin>` header
/// - `mentisdb_session=<token>` cookie (random token issued at login)
///
/// Any other request is redirected to `/dashboard/login`.
async fn pin_auth_middleware(
    State(state): State<DashboardState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    if state.dashboard_pin.is_none() {
        // No PIN configured — open access.
        return next.run(request).await;
    }
    let required_pin = state.dashboard_pin.clone().unwrap_or_default();

    // Extract auth-relevant headers into owned values so no borrow of
    // `request` is held when we call `next.run(request).await` below.
    let headers = request.headers();
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let cookie_header = all_cookies(headers);
    // No more borrows of `request` from here on.

    // ── Check Authorization: Bearer <pin> header ──────────────────────────
    // The bearer path is a PIN oracle just like the login form, so it shares
    // the login form's per-IP failure limiter: without it a client could try
    // every PIN at wire speed against any dashboard route. A known device's
    // cookie counts here too.
    let mut bearer_valid = false;
    if let Some(provided) = auth_header
        .as_deref()
        .and_then(|value| value.strip_prefix("Bearer "))
    {
        let ip_key = client_ip_key(
            request
                .extensions()
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>(),
        );
        let device = cookie_header.as_deref().and_then(pin_guard::device_token);
        match pin_guard::check_pin(
            &state.mentisdb_dir,
            &ip_key,
            device,
            provided,
            &required_pin,
        ) {
            PinCheck::Accepted => bearer_valid = true,
            PinCheck::Wrong => {}
            PinCheck::Wait(seconds) => return too_many_pin_attempts(seconds),
            PinCheck::KnownDevicesOnly => return known_devices_only(),
        }
    }

    // ── Check mentisdb_session cookie ─────────────────────────────────────
    // The cookie contains a random session token, not the PIN itself.
    // The token is validated against the server-side session map.
    let mut session_valid = false;
    if let Some(cookie_str) = cookie_header.as_deref() {
        for part in cookie_str.split(';') {
            if let Some(token) = part.trim().strip_prefix("mentisdb_session=") {
                // Check the session token against the server-side map.
                // Expire sessions older than the session timeout.
                if let Ok(sessions) = state.sessions.lock() {
                    if let Some(&issued_at) = sessions.get(token) {
                        if issued_at.elapsed().as_secs() < SESSION_TIMEOUT_SECS {
                            session_valid = true;
                            break;
                        }
                    }
                }
            }
        }
    }

    if bearer_valid || session_valid {
        return next.run(request).await;
    }

    // ── Neither matched — redirect to login ───────────────────────────────
    Redirect::to("/dashboard/login").into_response()
}

// ── Static HTML handlers ──────────────────────────────────────────────────────

/// Serve the main dashboard HTML.
async fn serve_dashboard() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        DASHBOARD_HTML,
    )
}

/// Serve the login page HTML, with the running version under the PIN box.
async fn serve_login() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        LOGIN_PAGE.as_str(),
    )
}

// ── Login POST handler ────────────────────────────────────────────────────────

/// Failed PIN attempts allowed per client within [`RATE_LIMIT_WINDOW_SECS`].
pub(crate) const RATE_LIMIT_MAX_ATTEMPTS: u32 = 5;
/// How long a client's failures count, measured from its latest failure.
pub(crate) const RATE_LIMIT_WINDOW_SECS: u64 = 300; // 5 minutes
/// Most clients the limiter remembers; the oldest entry makes room for a new one.
pub(crate) const RATE_LIMIT_MAX_TRACKED: usize = 4096;
/// Failed PIN attempts, from all clients together, allowed per
/// [`RATE_LIMIT_WINDOW_SECS`] before the whole dashboard backs off.
pub(crate) const GLOBAL_FAILURE_BUDGET: u32 = 50;
/// First global lockout, in seconds; it doubles on every repeat.
pub(crate) const GLOBAL_BACKOFF_BASE_SECS: u64 = 60;
/// Longest global lockout, in seconds.
pub(crate) const GLOBAL_BACKOFF_MAX_SECS: u64 = 3600;

/// Brute-force limiter for the dashboard PIN, shared by the login form and the
/// `Authorization: Bearer <pin>` path.
///
/// Three layers, because each alone has a hole:
///
/// 1. **Per client** ([`limiter_key`]): [`RATE_LIMIT_MAX_ATTEMPTS`] failures
///    within [`RATE_LIMIT_WINDOW_SECS`] block that client. An IPv6 client is
///    one client per `/64`, since a single customer controls a whole `/64`
///    and could otherwise rotate addresses at will. One client's lockout does
///    not touch another's, except behind a NAT or reverse proxy where all
///    clients share an address (`X-Forwarded-For` is ignored, it is spoofable).
/// 2. **Bounded memory**: at most [`RATE_LIMIT_MAX_TRACKED`] clients are
///    remembered; expired entries go first, then the oldest, so a flood of
///    source addresses cannot grow the table.
/// 3. **Global budget with backoff**: more than [`GLOBAL_FAILURE_BUDGET`]
///    failures from all clients together within a window lock *every* PIN
///    attempt, correct ones included (a correct guess must not be
///    distinguishable), for [`GLOBAL_BACKOFF_BASE_SECS`] seconds, doubling on
///    each repeat up to [`GLOBAL_BACKOFF_MAX_SECS`]. This caps an attacker who
///    rotates through many addresses; the price is that an attacker can make
///    the owner wait. A signed-in owner (session cookie) is not affected, and
///    neither is the daemon, only the PIN prompt.
///
/// A short PIN would still be guessable at the rates this allows, so
/// [`pin_guard`] also limits the total for clients that never signed in.
#[derive(Debug)]
pub(crate) struct PinLimiter {
    /// Per client: failures counted and the time of the latest one.
    per_client: HashMap<String, (u32, Instant)>,
    /// Failures from all clients in the current window.
    global_failures: u32,
    /// Start of the current global window.
    global_window_start: Option<Instant>,
    /// While set and in the future, every PIN attempt is refused.
    locked_until: Option<Instant>,
    /// Consecutive global lockouts, which sets the next one's length.
    strikes: u32,
    /// When the latest global lockout began.
    last_strike: Option<Instant>,
}

impl PinLimiter {
    /// An empty limiter.
    pub(crate) fn new() -> Self {
        Self {
            per_client: HashMap::new(),
            global_failures: 0,
            global_window_start: None,
            locked_until: None,
            strikes: 0,
            last_strike: None,
        }
    }

    /// `Some(seconds to wait)` while `key` may not try a PIN, else `None`.
    ///
    /// Expired entries are dropped as a side effect.
    pub(crate) fn blocked(&mut self, key: &str, now: Instant) -> Option<u64> {
        if let Some(until) = self.locked_until {
            if until > now {
                return Some(until.duration_since(now).as_secs().max(1));
            }
            self.locked_until = None;
        }
        self.client_blocked(key, now)
    }

    /// [`PinLimiter::blocked`] without the global lockout, for a client that
    /// strangers must not be able to shut out (a known device).
    pub(crate) fn client_blocked(&mut self, key: &str, now: Instant) -> Option<u64> {
        let (count, last) = self.per_client.get(key).copied()?;
        let age = now.saturating_duration_since(last).as_secs();
        if age >= RATE_LIMIT_WINDOW_SECS {
            self.per_client.remove(key);
            return None;
        }
        (count >= RATE_LIMIT_MAX_ATTEMPTS).then(|| (RATE_LIMIT_WINDOW_SECS - age).max(1))
    }

    /// Count one failed PIN attempt by `key`.
    pub(crate) fn record_failure(&mut self, key: &str, now: Instant) {
        self.count_global_failure(now);
        self.record_client_failure(key, now);
    }

    /// Failures of `key` that still count.
    pub(crate) fn failures(&self, key: &str) -> u32 {
        self.per_client.get(key).map_or(0, |(count, _)| *count)
    }

    /// Count one failed attempt by `key` without touching the global budget.
    pub(crate) fn record_client_failure(&mut self, key: &str, now: Instant) {
        if !self.per_client.contains_key(key) && self.per_client.len() >= RATE_LIMIT_MAX_TRACKED {
            self.per_client.retain(|_, (_, last)| {
                now.saturating_duration_since(*last).as_secs() < RATE_LIMIT_WINDOW_SECS
            });
            if self.per_client.len() >= RATE_LIMIT_MAX_TRACKED {
                if let Some(oldest) = self
                    .per_client
                    .iter()
                    .min_by_key(|(_, (_, last))| *last)
                    .map(|(client, _)| client.clone())
                {
                    self.per_client.remove(&oldest);
                }
            }
        }
        let entry = self.per_client.entry(key.to_string()).or_insert((0, now));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = now;
    }

    /// Forget `key`'s failures after a correct PIN. The global budget is not
    /// refunded: it counts what an attacker spent, not what the owner earned.
    pub(crate) fn record_success(&mut self, key: &str) {
        self.per_client.remove(key);
    }

    /// Clients currently remembered.
    // Used by the integration tests that compile this file through `#[path]`.
    #[allow(dead_code)]
    pub(crate) fn tracked(&self) -> usize {
        self.per_client.len()
    }

    /// Whether `key` is currently remembered.
    // Used by the integration tests that compile this file through `#[path]`.
    #[allow(dead_code)]
    pub(crate) fn remembers(&self, key: &str) -> bool {
        self.per_client.contains_key(key)
    }

    fn count_global_failure(&mut self, now: Instant) {
        // A quiet spell forgives earlier lockouts.
        if self.last_strike.is_some_and(|struck| {
            now.saturating_duration_since(struck).as_secs() >= GLOBAL_BACKOFF_MAX_SECS * 2
        }) {
            self.strikes = 0;
            self.last_strike = None;
        }
        let window_over = self.global_window_start.is_none_or(|start| {
            now.saturating_duration_since(start).as_secs() >= RATE_LIMIT_WINDOW_SECS
        });
        if window_over {
            self.global_window_start = Some(now);
            self.global_failures = 0;
        }
        self.global_failures += 1;
        if self.global_failures > GLOBAL_FAILURE_BUDGET {
            self.strikes = (self.strikes + 1).min(16);
            let seconds = GLOBAL_BACKOFF_BASE_SECS
                .saturating_mul(1u64 << (self.strikes - 1).min(16))
                .min(GLOBAL_BACKOFF_MAX_SECS);
            self.locked_until = Some(now + std::time::Duration::from_secs(seconds));
            self.last_strike = Some(now);
            self.global_failures = 0;
            self.global_window_start = None;
        }
    }
}

/// The process-wide limiter.
static PIN_LIMITER: std::sync::LazyLock<std::sync::Mutex<PinLimiter>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(PinLimiter::new()));

/// The limiter's identity for a peer address: the address itself for IPv4 (an
/// IPv4-mapped IPv6 address counts as the IPv4 one), the `/64` prefix for IPv6.
///
/// # Examples
///
/// Every address of one `/64` is one client.
///
/// ```ignore
/// assert_eq!(limiter_key("2001:db8:0:1::1".parse().unwrap()), limiter_key("2001:db8:0:1:ffff::2".parse().unwrap()));
/// assert_ne!(limiter_key("2001:db8:0:1::1".parse().unwrap()), limiter_key("2001:db8:0:2::1".parse().unwrap()));
/// ```
pub(crate) fn limiter_key(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
    }
}

/// How long a server-side session token remains valid after login.
///
/// This is intentionally independent of the brute-force rate-limit window
/// above. The previous code reused `RATE_LIMIT_WINDOW_SECS * 60` for session
/// expiry — since the rate-limit window is already in seconds (300), the `* 60`
/// made sessions valid for 5 hours instead of the intended 5 minutes, and
/// coupled two unrelated concerns. We now make the session lifetime explicit.
pub(crate) const SESSION_TIMEOUT_SECS: u64 = 8 * 60 * 60; // 8 hours

/// Every cookie the browser sent, as one `name=value; name=value` string.
///
/// Over HTTP/2 a browser may send each cookie in its own `Cookie` header
/// (RFC 9113, section 8.2.3), and cookies ignore the port: a browser that also
/// holds another dashboard's cookie for the same host (MentisChat on the same
/// server, say) can send that one first. Reading only the first header then
/// misses `mentisdb_session`, and a correct PIN bounces back to the login page.
/// `None` when no readable `Cookie` header was sent.
///
/// ```ignore
/// // Two headers, as Chrome sends them over HTTP/2:
/// //   cookie: mentischat_session=a
/// //   cookie: mentisdb_session=b
/// // all_cookies(&headers) == Some("mentischat_session=a; mentisdb_session=b")
/// ```
pub(crate) fn all_cookies(headers: &HeaderMap) -> Option<String> {
    let parts: Vec<&str> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Decide whether the `Secure` attribute should be set on a dashboard cookie.
///
/// Browsers refuse to persist a `Secure` cookie when the page was loaded over
/// plain HTTP, so a session cookie issued over a non-TLS connection (or behind
/// a TLS-terminating reverse proxy that talks plain HTTP to the daemon) would
/// be silently dropped — every subsequent request to `/dashboard` would look
/// unauthenticated and bounce back to `/dashboard/login`.
///
/// We set `Secure` only when the originating request was HTTPS, detected via
/// the de-facto standard `X-Forwarded-Proto` header (used by nginx, Caddy,
/// Traefik, and cloud load balancers) or, as a fallback, when the request has
/// no forwarding header at all and we assume the daemon's own TLS listener is
/// the transport (the dashboard is always served through `start_tls_router`).
pub(crate) fn should_set_secure_cookie(headers: &HeaderMap) -> bool {
    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase())
    {
        return proto == "https";
    }
    // No forwarding header: the dashboard is served through the daemon's own
    // TLS listener, so the direct connection is HTTPS and `Secure` is safe.
    true
}

/// Form body for the `/dashboard/login` POST.
#[derive(Deserialize)]
struct LoginForm {
    pin: String,
}

/// Handle a login form submission.
///
/// On success issues a random `mentisdb_session` server-side token (the PIN
/// itself is never written to the browser), sets it as an
/// `HttpOnly; SameSite=Strict` cookie, and redirects to `/dashboard`. The
/// `Secure` attribute is added only when the originating request was HTTPS
/// (detected via `X-Forwarded-Proto`), so logins performed through a
/// TLS-terminating reverse proxy that talks plain HTTP to the daemon still
/// persist the cookie successfully.
/// Limiter key for a request: the peer IP (the `/64` for IPv6, see
/// [`limiter_key`]), or `"unknown"` for in-process callers.
///
/// `X-Forwarded-For` is deliberately ignored (spoofable); behind a reverse
/// proxy every client shares the proxy's address.
fn client_ip_key(
    connect_info: Option<&axum::extract::ConnectInfo<std::net::SocketAddr>>,
) -> String {
    connect_info
        .map(|axum::extract::ConnectInfo(addr)| limiter_key(addr.ip()))
        .unwrap_or_else(|| "unknown".to_string())
}

/// Whether a request comes from the daemon's own machine: the one place a
/// visitor of a PIN-less dashboard may choose its first PIN.
///
/// It is local only when the connection comes from a loopback address, the
/// `Host` names loopback, and no proxy left a forwarding header. The last two
/// keep out visitors relayed by a reverse proxy on the same machine, which
/// connects from loopback itself. A proxy that forwards to the daemon with a
/// loopback `Host` and adds none of these headers (a plain `proxy_pass` to
/// `127.0.0.1`, or a container port published on the host, depending on the
/// network configuration) cannot be told apart, so the PIN has to be set before
/// the dashboard is exposed that way. Anything unknown is not local.
struct LocalVisitor(bool);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for LocalVisitor {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let peer_is_loopback = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .is_some_and(|info| info.0.ip().to_canonical().is_loopback());
        // HTTP/2 carries the authority in the request URI, not in `Host`.
        let host_is_loopback = parts
            .headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .or_else(|| parts.uri.authority().map(|authority| authority.as_str()))
            .map(normalize_host)
            .is_some_and(|host| {
                host == "localhost"
                    || host
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
            });
        let relayed = [
            "forwarded",
            "via",
            "x-forwarded-for",
            "x-forwarded-host",
            "x-real-ip",
            "x-forwarded-proto",
            "x-forwarded-port",
        ]
        .iter()
        .any(|name| parts.headers.contains_key(*name));
        Ok(Self(peer_is_loopback && host_is_loopback && !relayed))
    }
}

/// The `429` answer for a PIN attempt refused by the limiter.
fn too_many_pin_attempts(retry_after_secs: u64) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, retry_after_secs.to_string())],
        "Too many failed attempts. Try again later.",
    )
        .into_response()
}

/// The `429` answer while only known devices may try the PIN.
fn known_devices_only() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        format!(
            "Too many wrong PINs. Only browsers that have signed in before can sign in now. \
             On the server, set MENTISDB_DASHBOARD_PIN to at least {} characters, or delete {} \
             from the data directory, and restart.",
            pin_guard::STRONG_PIN_CHARS,
            pin_guard::GUARD_FILE
        ),
    )
        .into_response()
}

/// On failure redirects back to `/dashboard/login?error=1`.
///
/// Rate limiting is applied per source IP. Since the dashboard binds to localhost by
/// default, all local users share the same IP — the limit primarily protects against
/// automated brute-force attacks from the same machine.
async fn handle_login(
    State(state): State<DashboardState>,
    connect_info: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    // Key the brute-force limiter per client IP so one attacker cannot lock the
    // owner out. `X-Forwarded-For` is deliberately ignored (spoofable); behind a
    // reverse proxy all clients share the proxy's address.
    let ip_key_owned = client_ip_key(
        connect_info
            .as_ref()
            .map(|axum::Extension(connect_info)| connect_info),
    );
    let ip_key = ip_key_owned.as_str();

    let cookies = all_cookies(&headers);
    let device = cookies.as_deref().and_then(pin_guard::device_token);

    let pin_matches = match state.dashboard_pin.as_deref() {
        // No PIN configured → any submission succeeds.
        None => true,
        Some(required) => {
            match pin_guard::check_pin(&state.mentisdb_dir, ip_key, device, &form.pin, required) {
                PinCheck::Accepted => true,
                PinCheck::Wrong => false,
                PinCheck::Wait(seconds) => return too_many_pin_attempts(seconds),
                PinCheck::KnownDevicesOnly => return known_devices_only(),
            }
        }
    };

    if pin_matches {
        // Issue a random session token so the PIN itself is never stored in
        // the browser cookie.
        let session_token = Uuid::new_v4().to_string();
        if let Ok(mut sessions) = state.sessions.lock() {
            // Evict expired sessions to prevent unbounded growth.
            sessions.retain(|_, issued_at| issued_at.elapsed().as_secs() < SESSION_TIMEOUT_SECS);
            sessions.insert(session_token.clone(), Instant::now());
        }
        // Only emit the `Secure` attribute when the originating request was
        // HTTPS. Browsers silently drop `Secure` cookies over plain HTTP,
        // which would leave the user unable to reach `/dashboard` even after
        // a correct login (e.g. behind a TLS-terminating reverse proxy that
        // talks plain HTTP to the daemon).
        let secure_attr = if should_set_secure_cookie(&headers) {
            "; Secure"
        } else {
            ""
        };
        let mut cookies = vec![format!(
            "mentisdb_session={session_token}; Path=/; HttpOnly{secure_attr}; SameSite=Strict"
        )];
        if state.dashboard_pin.is_some() {
            cookies.push(format!(
                "{}={}; Path=/dashboard; Max-Age={}; HttpOnly{secure_attr}; SameSite=Strict",
                pin_guard::DEVICE_COOKIE,
                pin_guard::remember_device(&state.mentisdb_dir, device),
                pin_guard::DEVICE_COOKIE_MAX_AGE_SECS
            ));
        }
        (
            StatusCode::SEE_OTHER,
            [(header::LOCATION, "/dashboard")],
            axum::response::AppendHeaders(cookies.into_iter().map(|c| (header::SET_COOKIE, c))),
        )
            .into_response()
    } else {
        Redirect::to("/dashboard/login?error=1").into_response()
    }
}

// ── Shared helpers ────────────────────────────────────────────────────────────

/// Build a `500 Internal Server Error` JSON response.
///
/// The body is generic on purpose: error text can carry absolute paths and
/// other host details. The detail is logged server-side instead.
fn internal_error(err: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    log::error!(target: "mentisdb::dashboard", "dashboard internal error: {err}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "internal server error" })),
    )
}

/// Map an I/O error from a chain write: access-control refusals become their
/// client status (403/400) with the reason, everything else stays a generic 500.
fn write_error(error: std::io::Error) -> (StatusCode, Json<Value>) {
    match crate::access::AccessError::from_io(&error) {
        Some(access) => (
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            },
            Json(json!({ "error": access.to_string() })),
        ),
        None if error.kind() == std::io::ErrorKind::InvalidInput => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": error.to_string() })),
        ),
        None if error.kind() == std::io::ErrorKind::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": error.to_string() })),
        ),
        None => internal_error(error),
    }
}

/// Build a `404 Not Found` JSON response.
fn not_found(msg: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": msg.to_string() })),
    )
}

/// Map skill registry read failures to user-facing dashboard status codes.
fn skill_read_error(err: std::io::Error) -> (StatusCode, Json<Value>) {
    match err.kind() {
        std::io::ErrorKind::NotFound => {
            log::debug!(target: "mentisdb::dashboard", "skill not found: {err}");
            not_found("skill not found")
        }
        std::io::ErrorKind::InvalidInput => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
        _ => internal_error(err),
    }
}

/// Map a skill upload failure: content that does not parse or validate is the
/// caller's (400), anything else is handled like a skill read failure.
fn skill_upload_error(err: std::io::Error) -> (StatusCode, Json<Value>) {
    if err.kind() == std::io::ErrorKind::InvalidData {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        );
    }
    skill_read_error(err)
}

/// Return `true` when a cached chain has been deleted on disk and should no
/// longer be served from the dashboard cache.
async fn evict_deleted_cached_chain(
    state: &DashboardState,
    chain_key: &str,
    _arc: &Arc<RwLock<MentisDb>>,
) -> Result<bool, (StatusCode, Json<Value>)> {
    let registry = load_registered_chains(&state.mentisdb_dir).map_err(internal_error)?;
    if !registry.chains.contains_key(chain_key) {
        state.chains.remove(chain_key);
        return Ok(true);
    }
    Ok(false)
}

/// Maximum accepted length of a chain key supplied by dashboard clients.
const MAX_CHAIN_KEY_LEN: usize = 128;
/// Maximum accepted `per_page` for dashboard listing endpoints.
const MAX_PER_PAGE: usize = 500;
/// Maximum accepted 1-based page number for dashboard listing endpoints.
const MAX_PAGE: usize = 1_000;

/// Clamp a client-supplied `per_page` into `1..=MAX_PER_PAGE`.
fn clamp_per_page(per_page: usize) -> usize {
    per_page.clamp(1, MAX_PER_PAGE)
}

/// Clamp a client-supplied 1-based page into `1..=MAX_PAGE`.
fn clamp_page(page: usize) -> usize {
    page.clamp(1, MAX_PAGE)
}

/// Validate a chain key supplied by a client for creating a chain.
///
/// Only `[A-Za-z0-9_-]` up to 128 bytes is accepted so the key used for the
/// live cache always equals the sanitized key used for storage and registry.
fn validate_new_chain_key(key: &str) -> Result<(), (StatusCode, Json<Value>)> {
    let ok = !key.is_empty()
        && key.len() <= MAX_CHAIN_KEY_LEN
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "chain key must match [A-Za-z0-9_-]+ and be at most 128 characters"
            })),
        ))
    }
}

/// Return the registry-recorded chain file only when it is an existing file
/// whose canonical path lies inside the canonical mentisdb directory.
fn trusted_registry_location(mentisdb_dir: &std::path::Path, location: &str) -> Option<PathBuf> {
    if location.is_empty() {
        return None;
    }
    let located = std::fs::canonicalize(location).ok()?;
    let root = std::fs::canonicalize(mentisdb_dir).ok()?;
    (located.is_file() && located.starts_with(&root)).then_some(located)
}

/// The chain's handle in the live cache.
fn live_chain(state: &DashboardState, chain_key: &str) -> Option<Arc<RwLock<MentisDb>>> {
    state.chains.get(chain_key).map(|r| r.value().clone())
}

/// `NotFound` when the chain was deleted while the caller waited for its open
/// lock: opening it then would bring it back empty.
fn ensure_registered(
    state: &DashboardState,
    chain_key: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    let registry = load_registered_chains(&state.mentisdb_dir).map_err(internal_error)?;
    if registry.chains.contains_key(chain_key) {
        return Ok(());
    }
    Err(not_found(format!("chain '{chain_key}' not found")))
}

/// The live handle of a chain that was not found, creating the chain unless
/// another caller has done so meanwhile.
async fn create_chain(
    state: &DashboardState,
    chain_key: &str,
) -> Result<Arc<RwLock<MentisDb>>, (StatusCode, Json<Value>)> {
    let _open = lock_chain_open(&state.open_locks, chain_key).await;
    if let Some(existing) = live_chain(state, chain_key) {
        if !operator_may_view(state, &*existing.read().await) {
            return Err(private_chain_locked());
        }
        return Ok(existing);
    }
    let mut chain = MentisDb::open_with_key_and_storage_kind(
        &state.mentisdb_dir,
        chain_key,
        state.default_storage_adapter,
    )
    .map_err(|e| internal_error(format!("open chain '{chain_key}': {e}")))?;
    state
        .chain_settings
        .apply(&mut chain)
        .map_err(internal_error)?;
    let arc = Arc::new(RwLock::new(chain));
    state.chains.insert(chain_key.to_string(), arc.clone());
    Ok(arc)
}

/// Look up a chain in the live cache; fall back to opening it from disk.
///
/// The opened chain is inserted into `state.chains` so subsequent requests
/// can reuse it without touching the file system.
async fn get_or_open_chain(
    state: &DashboardState,
    chain_key: &str,
) -> Result<Arc<RwLock<MentisDb>>, (StatusCode, Json<Value>)> {
    let arc = open_chain_unchecked(state, chain_key).await?;
    // Every chain-scoped dashboard route goes through here: the dashboard shows
    // a chain with private segments only to an operator who passed the PIN.
    if !operator_may_view(state, &*arc.read().await) {
        return Err(private_chain_locked());
    }
    Ok(arc)
}

/// Whether the dashboard may show the private segments of `chain`: only when a
/// PIN protects it (so the visitor is the operator). With no PIN the dashboard
/// trusts whoever reaches the port, which is not enough for private data.
fn operator_may_view(state: &DashboardState, chain: &MentisDb) -> bool {
    state.dashboard_pin.is_some() || !chain.segments().has_private()
}

/// Whether this daemon holds any chain with private segments: an open chain
/// whose segments say so, or a registry entry flagged `has_private`.
///
/// A chain that is being written right now (its lock is busy) counts as
/// private rather than being guessed at, and an unreadable registry counts as
/// "yes": this answers "may a visitor with no PIN change the daemon?", so
/// every doubt resolves to no.
fn daemon_holds_private_chain(state: &DashboardState) -> bool {
    let open_private = state.chains.iter().any(|entry| {
        entry
            .value()
            .try_read()
            .map_or(true, |chain| chain.segments().has_private())
    });
    open_private
        || load_registered_chains(&state.mentisdb_dir).map_or(true, |registry| {
            registry.chains.values().any(|entry| entry.has_private)
        })
}

/// Gate for the dashboard's administrative routes (daemon settings, bearer
/// tokens, restart): with a PIN the visitor already signed in as the operator;
/// with none, a visitor is anyone who can reach the port, which is not enough
/// to change the security settings of a daemon that holds private chains.
///
/// Mirrors the rule chain routes follow ([`get_or_open_chain`]): a no-PIN
/// dashboard refuses private data and the controls that guard it, and works
/// as before when no chain is private.
fn require_pin_for_admin(state: &DashboardState) -> Result<(), (StatusCode, Json<Value>)> {
    if state.dashboard_pin.is_some() || !daemon_holds_private_chain(state) {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "this daemon holds private chains; set MENTISDB_DASHBOARD_PIN and sign in to change settings, manage bearer tokens or restart the daemon"
        })),
    ))
}

fn private_chain_locked() -> (StatusCode, Json<Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "this chain has private segments; set MENTISDB_DASHBOARD_PIN and sign in to view or administer it"
        })),
    )
}

async fn open_chain_unchecked(
    state: &DashboardState,
    chain_key: &str,
) -> Result<Arc<RwLock<MentisDb>>, (StatusCode, Json<Value>)> {
    // A chain the background migration is rewriting (or has quarantined) must
    // not be opened here: opening would race the migration.
    if let Some(block) = mentisdb::migration::manager_for_dir(&state.mentisdb_dir)
        .and_then(|manager| manager.gate(chain_key))
    {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": block.to_string(),
                "migration": block,
                "retry_after_secs": block.retry_after_secs(),
            })),
        ));
    }
    let registry = load_registered_chains(&state.mentisdb_dir).map_err(internal_error)?;
    // Prefer the registry's recorded storage location when that file exists;
    // otherwise derive the path from the chain key.
    // The registry is data on disk: only follow its `storage_location` when it
    // resolves (symlinks included) to a file inside the mentisdb directory and
    // the recorded adapter kind is the binary one that `BinaryStorageAdapter`
    // reads. Anything else falls back to the derived, in-directory path.
    let registered_storage = registry.chains.get(chain_key).map(|entry| {
        let trusted = if entry.storage_adapter == StorageAdapterKind::Binary {
            trusted_registry_location(&state.mentisdb_dir, &entry.storage_location)
        } else {
            None
        };
        match trusted {
            None => entry
                .storage_adapter
                .for_chain_key(&state.mentisdb_dir, chain_key),
            Some(located) => Box::new(BinaryStorageAdapter::new(located)),
        }
    });

    // Try the live cache first (clone the Arc to avoid holding the DashMap shard lock across an await).
    // Reopen only when the on-disk file has more thoughts than this handle
    // (another process flushed). Matching counts reuse the live Arc so a
    // normal request does not re-deserialize the chain.
    if let Some(arc) = state.chains.get(chain_key).map(|r| r.value().clone()) {
        if evict_deleted_cached_chain(state, chain_key, &arc).await? {
            return Err(not_found(format!("chain '{chain_key}' not found")));
        }
        let disk_ahead = arc.try_read().ok().is_some_and(|chain| {
            let mem = chain.thoughts().len() as u64;
            chain
                .persisted_thought_count()
                .is_some_and(|disk| disk > mem)
        });
        if disk_ahead {
            if let Some(storage) = registered_storage {
                let _open = lock_chain_open(&state.open_locks, chain_key).await;
                // Another request may have reloaded it while this one waited.
                match live_chain(state, chain_key) {
                    Some(current) if !Arc::ptr_eq(&current, &arc) => return Ok(current),
                    Some(_) => {}
                    None => ensure_registered(state, chain_key)?,
                }
                if let Ok(mut refreshed) = MentisDb::open_with_storage(storage) {
                    if state.chain_settings.apply(&mut refreshed).is_ok() {
                        let refreshed = Arc::new(RwLock::new(refreshed));
                        state
                            .chains
                            .insert(chain_key.to_string(), refreshed.clone());
                        return Ok(refreshed);
                    }
                }
            }
        }
        if let Ok(mut chain) = arc.try_write() {
            chain.ensure_implicit_edge_overlay();
        }
        return Ok(arc);
    }

    let Some(storage) = registered_storage else {
        return Err(not_found(format!("chain '{chain_key}' not found")));
    };

    let _open = lock_chain_open(&state.open_locks, chain_key).await;
    if let Some(existing) = live_chain(state, chain_key) {
        return Ok(existing);
    }
    ensure_registered(state, chain_key)?;
    let mut chain = MentisDb::open_with_storage(storage).map_err(|e| {
        log::error!(target: "mentisdb::dashboard", "failed to open chain '{chain_key}': {e}");
        not_found(format!("chain '{chain_key}' could not be opened"))
    })?;
    state
        .chain_settings
        .apply(&mut chain)
        .map_err(internal_error)?;

    let arc = Arc::new(RwLock::new(chain));
    state.chains.insert(chain_key.to_string(), arc.clone());
    Ok(arc)
}

/// Map a string token to a [`ThoughtType`] variant.
///
/// Returns `None` for any unrecognised name.
fn parse_thought_type(s: &str) -> Option<ThoughtType> {
    match s.trim() {
        "PreferenceUpdate" => Some(ThoughtType::PreferenceUpdate),
        "UserTrait" => Some(ThoughtType::UserTrait),
        "RelationshipUpdate" => Some(ThoughtType::RelationshipUpdate),
        "Finding" => Some(ThoughtType::Finding),
        "Insight" => Some(ThoughtType::Insight),
        "FactLearned" => Some(ThoughtType::FactLearned),
        "PatternDetected" => Some(ThoughtType::PatternDetected),
        "Hypothesis" => Some(ThoughtType::Hypothesis),
        "Mistake" => Some(ThoughtType::Mistake),
        "Correction" => Some(ThoughtType::Correction),
        "LessonLearned" => Some(ThoughtType::LessonLearned),
        "AssumptionInvalidated" => Some(ThoughtType::AssumptionInvalidated),
        "Constraint" => Some(ThoughtType::Constraint),
        "Plan" => Some(ThoughtType::Plan),
        "Subgoal" => Some(ThoughtType::Subgoal),
        "Decision" => Some(ThoughtType::Decision),
        "StrategyShift" => Some(ThoughtType::StrategyShift),
        "Wonder" => Some(ThoughtType::Wonder),
        "Question" => Some(ThoughtType::Question),
        "Idea" => Some(ThoughtType::Idea),
        "Experiment" => Some(ThoughtType::Experiment),
        "ActionTaken" => Some(ThoughtType::ActionTaken),
        "TaskComplete" => Some(ThoughtType::TaskComplete),
        "Checkpoint" => Some(ThoughtType::Checkpoint),
        "StateSnapshot" => Some(ThoughtType::StateSnapshot),
        "Handoff" => Some(ThoughtType::Handoff),
        "Summary" => Some(ThoughtType::Summary),
        "Reframe" => Some(ThoughtType::Reframe),
        "Goal" => Some(ThoughtType::Goal),
        "Surprise" => Some(ThoughtType::Surprise),
        _ => None,
    }
}

fn parse_managed_vector_provider_kind(raw: &str) -> Option<ManagedVectorProviderKind> {
    match raw.trim() {
        "local-text-v1" => Some(ManagedVectorProviderKind::LocalTextV1),
        #[cfg(feature = "local-embeddings")]
        "fastembed-minilm" => Some(ManagedVectorProviderKind::FastEmbedMiniLM),
        _ => None,
    }
}

// ── API response shape helpers ────────────────────────────────────────────────

/// Serialise a page of thoughts alongside pagination metadata.
///
/// When `reverse` is `true` the slice is returned newest-first (descending by
/// append index). Pagination is applied in streaming order so the full filtered
/// result set does not need to be reversed or materialized up front.
fn paginated_thoughts<F>(
    thoughts: &[Thought],
    page: usize,
    per_page: usize,
    reverse: bool,
    mut predicate: F,
) -> Value
where
    F: FnMut(&Thought) -> bool,
{
    let page = clamp_page(page);
    let per_page = clamp_per_page(per_page);
    let start = (page.saturating_sub(1)).saturating_mul(per_page);
    let mut total = 0usize;
    let mut slice = Vec::with_capacity(per_page);

    if reverse {
        for thought in thoughts.iter().rev() {
            if !predicate(thought) {
                continue;
            }
            if total >= start && slice.len() < per_page {
                slice.push(thought);
            }
            total += 1;
        }
    } else {
        for thought in thoughts {
            if !predicate(thought) {
                continue;
            }
            if total >= start && slice.len() < per_page {
                slice.push(thought);
            }
            total += 1;
        }
    }

    let pages = total.div_ceil(per_page);

    json!({
        "thoughts": slice,
        "total": total,
        "page": page,
        "per_page": per_page,
        "pages": pages,
    })
}

fn paginated_thought_refs(
    thoughts: &[&Thought],
    page: usize,
    per_page: usize,
    reverse: bool,
) -> Value {
    let page = clamp_page(page);
    let per_page = clamp_per_page(per_page);
    let total = thoughts.len();
    let pages = total.div_ceil(per_page);
    let start = (page.saturating_sub(1)).saturating_mul(per_page);

    let slice: Vec<&Thought> = if reverse {
        thoughts
            .iter()
            .rev()
            .skip(start)
            .take(per_page)
            .copied()
            .collect()
    } else {
        thoughts
            .iter()
            .skip(start)
            .take(per_page)
            .copied()
            .collect()
    };

    json!({
        "thoughts": slice,
        "total": total,
        "page": page,
        "per_page": per_page,
        "pages": pages,
    })
}

fn dashboard_ranked_graph() -> RankedSearchGraph {
    RankedSearchGraph::new()
        .with_mode(crate::search::GraphExpansionMode::IncomingOnly)
        .with_max_depth(2)
        .with_max_visited(128)
}

fn dashboard_search_text(params: &DashboardSearchQuery) -> Option<String> {
    params
        .text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn dashboard_search_filter(params: &DashboardSearchQuery) -> ThoughtQuery {
    let mut query = ThoughtQuery::new();
    if let Some(agent_id) = params
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|agent_id| !agent_id.is_empty())
    {
        query = query.with_agent_ids([agent_id.to_string()]);
    }
    if let Some(types) = parse_type_filter(params.types.as_deref()) {
        query = query.with_types(types);
    }
    if let Some(entity_type) = params
        .entity_type
        .as_deref()
        .map(str::trim)
        .filter(|et| !et.is_empty())
    {
        query = query.with_entity_type(entity_type);
    }
    query
}

fn dashboard_pages(total: usize, per_page: usize) -> usize {
    total.div_ceil(per_page.max(1))
}

fn relation_kind_label(kind: ThoughtRelationKind) -> &'static str {
    match kind {
        ThoughtRelationKind::References => "references",
        ThoughtRelationKind::Summarizes => "summarizes",
        ThoughtRelationKind::Corrects => "corrects",
        ThoughtRelationKind::Invalidates => "invalidates",
        ThoughtRelationKind::CausedBy => "caused_by",
        ThoughtRelationKind::Supports => "supports",
        ThoughtRelationKind::Contradicts => "contradicts",
        ThoughtRelationKind::DerivedFrom => "derived_from",
        ThoughtRelationKind::ContinuesFrom => "continues_from",
        ThoughtRelationKind::BranchesFrom => "branches_from",
        ThoughtRelationKind::RelatedTo => "related_to",
        ThoughtRelationKind::Supersedes => "supersedes",
    }
}

fn thought_json_for_locator(
    chain: &MentisDb,
    locator: &crate::search::ThoughtLocator,
) -> Option<Value> {
    if locator.chain_key.is_some() {
        return None;
    }
    if let Some(index) = locator.thought_index {
        if let Some(thought) = chain.get_thought_by_index(index) {
            if thought.id == locator.thought_id {
                return Some(chain.thought_json(thought));
            }
        }
    }
    chain
        .get_thought_by_id(locator.thought_id)
        .map(|thought| chain.thought_json(thought))
}

fn graph_path_to_json(path: &crate::search::GraphExpansionPath) -> Value {
    json!({
        "seed": path.seed,
        "hops": path.hops.iter().map(|hop| {
            json!({
                "direction": hop.direction,
                "edge": hop.edge,
            })
        }).collect::<Vec<_>>(),
    })
}

fn ranked_hit_response(
    chain: &MentisDb,
    hit: crate::RankedSearchHit<'_>,
) -> DashboardRankedHitResponse {
    DashboardRankedHitResponse {
        thought: chain.hit_json(&hit),
        score: DashboardRankedScoreResponse {
            lexical: hit.score.lexical,
            vector: hit.score.vector,
            graph: hit.score.graph,
            relation: hit.score.relation,
            seed_support: hit.score.seed_support,
            importance: hit.score.importance,
            confidence: hit.score.confidence,
            recency: hit.score.recency,
            session_cohesion: hit.score.session_cohesion,
            total: hit.score.total,
        },
        matched_terms: hit.matched_terms,
        match_sources: hit
            .match_sources
            .into_iter()
            .map(|source| source.as_str().to_string())
            .collect(),
        graph_distance: hit.graph_distance,
        graph_seed_paths: hit.graph_seed_paths,
        graph_relation_kinds: hit
            .graph_relation_kinds
            .into_iter()
            .map(relation_kind_label)
            .map(str::to_string)
            .collect(),
        graph_path: hit.graph_path.as_ref().map(graph_path_to_json),
    }
}

fn thought_counts_by_agent(thoughts: &[Thought]) -> HashMap<&str, u64> {
    let mut counts = HashMap::new();
    for thought in thoughts {
        *counts.entry(thought.agent_id.as_str()).or_insert(0) += 1;
    }
    counts
}

// ── Query parameter structs ───────────────────────────────────────────────────

/// Query parameters for thought-listing endpoints.
#[derive(Deserialize, Default)]
struct ThoughtsQuery {
    /// 1-based page number (defaults to 1).
    page: Option<usize>,
    /// Items per page (defaults to 50).
    per_page: Option<usize>,
    /// Comma-separated list of [`ThoughtType`] names to filter by.
    types: Option<String>,
    /// Sort order: `"asc"` (oldest first) or `"desc"` (newest first, default).
    order: Option<String>,
}

/// Query parameters for chain-scoped dashboard search.
#[derive(Deserialize, Default)]
struct DashboardSearchQuery {
    /// 1-based page number (defaults to 1).
    page: Option<usize>,
    /// Items per page (defaults to 50).
    per_page: Option<usize>,
    /// Comma-separated list of [`ThoughtType`] names to filter by.
    types: Option<String>,
    /// Sort order: `"asc"` (oldest first) or `"desc"` (newest first, default).
    order: Option<String>,
    /// Full-text filter over content, tags, concepts, and registry fields.
    text: Option<String>,
    /// Optional producing agent id.
    agent_id: Option<String>,
    /// Optional entity type label to filter by.
    entity_type: Option<String>,
}

#[derive(Serialize)]
struct DashboardRankedScoreResponse {
    lexical: f32,
    vector: f32,
    graph: f32,
    relation: f32,
    seed_support: f32,
    importance: f32,
    confidence: f32,
    recency: f32,
    session_cohesion: f32,
    total: f32,
}

#[derive(Serialize)]
struct DashboardRankedHitResponse {
    thought: Value,
    score: DashboardRankedScoreResponse,
    matched_terms: Vec<String>,
    match_sources: Vec<String>,
    graph_distance: Option<usize>,
    graph_seed_paths: usize,
    graph_relation_kinds: Vec<String>,
    graph_path: Option<Value>,
}

#[derive(Serialize)]
struct DashboardSearchResponse {
    mode: String,
    backend: Option<String>,
    thoughts: Vec<Value>,
    results: Vec<DashboardRankedHitResponse>,
    bundles: Vec<DashboardContextBundleResponse>,
    total: usize,
    page: usize,
    per_page: usize,
    pages: usize,
}

#[derive(Serialize)]
struct DashboardContextBundleSeedResponse {
    locator: crate::search::ThoughtLocator,
    lexical_score: f32,
    matched_terms: Vec<String>,
    thought: Option<Value>,
}

#[derive(Serialize)]
struct DashboardContextBundleHitResponse {
    locator: crate::search::ThoughtLocator,
    thought: Option<Value>,
    depth: usize,
    seed_path_count: usize,
    relation_kinds: Vec<String>,
    path: Value,
}

#[derive(Serialize)]
struct DashboardContextBundleResponse {
    seed: DashboardContextBundleSeedResponse,
    support: Vec<DashboardContextBundleHitResponse>,
}

#[derive(Serialize)]
struct DashboardContextBundlesResponse {
    total_bundles: usize,
    consumed_hits: usize,
    page: usize,
    per_page: usize,
    pages: usize,
    bundles: Vec<DashboardContextBundleResponse>,
}

/// Query parameters for the skill-diff endpoint.
#[derive(Deserialize)]
struct DiffQuery {
    /// Version UUID to use as the "before" side of the diff.
    from: Option<String>,
    /// Version UUID to use as the "after" side of the diff.
    to: Option<String>,
}

/// Query parameters for reading a skill.
#[derive(Deserialize)]
struct SkillReadQuery {
    /// Optional version UUID. When omitted, the latest version is returned.
    version: Option<String>,
}

// ── API: chain listing ────────────────────────────────────────────────────────

/// Compute the total byte size of every vector sidecar file that belongs to
/// one chain by scanning the chain directory for files matching the stem prefix.
fn vector_sidecars_size(chain_dir: &std::path::Path, stem: &str) -> u64 {
    let prefix = format!("{stem}.vectors.");
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(chain_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&prefix) && name.ends_with(".json") {
                if let Ok(meta) = entry.metadata() {
                    total += meta.len();
                }
            }
        }
    }
    total
}

/// Return the on-disk size of the vector (semantic) index sidecars for a chain.
fn vector_index_size(storage_location: &str) -> (u64, u64) {
    let path = std::path::PathBuf::from(storage_location);
    let chain_dir = path.parent().unwrap_or(std::path::Path::new(""));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");

    let vectors_size = vector_sidecars_size(chain_dir, stem);
    let vector_config_size =
        std::fs::metadata(chain_dir.join(format!("{stem}.vectors.managed.json")))
            .map(|m| m.len())
            .unwrap_or(0);

    (vectors_size, vector_config_size)
}

/// Return the on-disk size of the implicit-edge overlay sidecar (`*.auto_edges.bin`).
fn auto_edges_index_size(storage_location: &str) -> u64 {
    let path = std::path::PathBuf::from(storage_location);
    let chain_dir = path.parent().unwrap_or(std::path::Path::new(""));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    std::fs::metadata(chain_dir.join(format!("{stem}.auto_edges.bin")))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// `GET /dashboard/api/chains`
///
/// Returns a JSON array of chain summaries with live thought and agent counts.
/// Includes both chains registered on disk and any chains currently live in the
/// in-memory DashMap cache (e.g. created mid-session via MCP/REST).
async fn api_chains(
    State(state): State<DashboardState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    // Read the on-disk registry — this is a single fast JSON file read and
    // gives us thought_count / agent_count for every registered chain without
    // opening any chain file.
    let registry = load_registered_chains(&state.mentisdb_dir).map_err(internal_error)?;

    // Start with all registered chains, then overlay live (in-memory) counts
    // for any chains already open in the DashMap cache.
    let locked = state.dashboard_pin.is_none();
    let mut by_key: BTreeMap<String, Value> = registry
        .chains
        .into_iter()
        .map(|(key, reg)| {
            if locked && reg.has_private {
                // No PIN: show only what a public reader could see.
                return (
                    key.clone(),
                    json!({
                        "chain_key": key,
                        "thought_count": reg.public_thought_count,
                        "agent_count": 0,
                        "private": true,
                    }),
                );
            }
            let storage_size = std::fs::metadata(&reg.storage_location)
                .map(|m| m.len())
                .unwrap_or(0);
            let (vectors_size, vector_config_size) = vector_index_size(&reg.storage_location);
            let auto_edges_size = auto_edges_index_size(&reg.storage_location);
            let v = json!({
                "chain_key":                    key.clone(),
                "thought_count":                reg.thought_count,
                "agent_count":                  reg.agent_count,
                "storage_size":                 storage_size,
                "storage_size_formatted":       format_bytes(storage_size),
                "vectors_size":                 vectors_size,
                "vectors_size_formatted":       format_bytes(vectors_size),
                "vector_config_size":           vector_config_size,
                "vector_config_size_formatted": format_bytes(vector_config_size),
                "lexical_size":                 0,
                "lexical_size_formatted":       format_bytes(0),
                "auto_edges_size":              auto_edges_size,
                "auto_edges_size_formatted":    format_bytes(auto_edges_size),
            });
            (key, v)
        })
        .collect();

    // For chains already open in the live cache, upgrade to live counts and
    // add the head hash (not stored in the registry).
    for entry in state.chains.iter() {
        let key = entry.key().clone();
        if let Ok(chain) = entry.value().try_read() {
            if !operator_may_view(&state, &chain) {
                by_key.insert(
                    key.clone(),
                    json!({
                        "chain_key": key,
                        "thought_count": chain.visible_thought_count(crate::audience::Audience::Public),
                        "agent_count": 0,
                        "private": true,
                    }),
                );
                continue;
            }
            let storage_size = std::fs::metadata(chain.storage_location())
                .map(|m| m.len())
                .unwrap_or(0);
            let (vectors_size, vector_config_size) = vector_index_size(&chain.storage_location());
            let lexical_size = chain.estimated_lexical_index_bytes();
            let auto_edges_size = auto_edges_index_size(&chain.storage_location());
            let v = json!({
                "chain_key":                    key.clone(),
                "thought_count":                chain.thoughts().len(),
                "agent_count":                  chain.agent_registry().agents.len(),
                "storage_size":                 storage_size,
                "storage_size_formatted":       format_bytes(storage_size),
                "vectors_size":                 vectors_size,
                "vectors_size_formatted":       format_bytes(vectors_size),
                "vector_config_size":           vector_config_size,
                "vector_config_size_formatted": format_bytes(vector_config_size),
                "lexical_size":                 lexical_size,
                "lexical_size_formatted":       format_bytes(lexical_size),
                "auto_edges_size":              auto_edges_size,
                "auto_edges_size_formatted":    format_bytes(auto_edges_size),
            });
            by_key.insert(key, v);
        }
    }

    // Also include any live chains that aren't in the registry yet (e.g.
    // freshly bootstrapped chains not yet flushed to the registry file).
    for entry in state.chains.iter() {
        let key = entry.key().clone();
        if !by_key.contains_key(&key) {
            if let Ok(chain) = entry.value().try_read() {
                if !operator_may_view(&state, &chain) {
                    by_key.insert(
                        key.clone(),
                        json!({
                            "chain_key": key,
                            "thought_count": chain.visible_thought_count(crate::audience::Audience::Public),
                            "agent_count": 0,
                            "private": true,
                        }),
                    );
                    continue;
                }
                let storage_size = std::fs::metadata(chain.storage_location())
                    .map(|m| m.len())
                    .unwrap_or(0);
                let (vectors_size, vector_config_size) =
                    vector_index_size(&chain.storage_location());
                let lexical_size = chain.estimated_lexical_index_bytes();
                let auto_edges_size = auto_edges_index_size(&chain.storage_location());
                by_key.insert(
                    key.clone(),
                    json!({
                        "chain_key":                    key,
                        "thought_count":                chain.thoughts().len(),
                        "agent_count":                  chain.agent_registry().agents.len(),
                        "storage_size":                 storage_size,
                        "storage_size_formatted":       format_bytes(storage_size),
                        "vectors_size":                 vectors_size,
                        "vectors_size_formatted":       format_bytes(vectors_size),
                        "vector_config_size":           vector_config_size,
                        "vector_config_size_formatted": format_bytes(vector_config_size),
                        "lexical_size":                 lexical_size,
                        "lexical_size_formatted":       format_bytes(lexical_size),
                        "auto_edges_size":              auto_edges_size,
                        "auto_edges_size_formatted":    format_bytes(auto_edges_size),
                    }),
                );
            }
        }
    }

    let chains: Vec<Value> = by_key.into_values().collect();
    Ok(Json(json!(chains)))
}

/// Access administration is the operator's alone, so it needs a PIN: with no
/// PIN the dashboard cannot tell the operator from any other local process.
fn require_pin(state: &DashboardState) -> Result<(), (StatusCode, Json<Value>)> {
    if state.dashboard_pin.is_some() {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "administering chain access needs a dashboard PIN: set MENTISDB_DASHBOARD_PIN, restart, and sign in (or use `mentisdb ... --offline` on the host)"
        })),
    ))
}

/// `GET /dashboard/api/chains/:chain_key/access`
///
/// The chain's access state as the operator sees it: mode, the allowed key
/// set, segments and the operator key. PIN required.
async fn api_chain_access_show(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin(&state)?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let operator = crate::operator::OperatorIdentity::load_or_create(&state.mentisdb_dir)
        .map_err(internal_error)?;
    crate::operator::apply(&mut chain, &operator, &crate::operator::OperatorOp::Show)
        .map(Json)
        .map_err(write_error)
}

/// `POST /dashboard/api/chains/:chain_key/access`
///
/// Apply one [`crate::operator::OperatorOp`] (set mode, allow or deny a key,
/// register or revoke a key, disable or enable an agent). PIN required.
async fn api_chain_access_apply(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Json(op): Json<crate::operator::OperatorOp>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin(&state)?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let operator = crate::operator::OperatorIdentity::load_or_create(&state.mentisdb_dir)
        .map_err(internal_error)?;
    crate::operator::apply(&mut chain, &operator, &op)
        .map(Json)
        .map_err(write_error)
}

/// `GET /dashboard/api/chains/:chain_key`
///
/// Returns one chain summary plus vector sidecar management state.
async fn api_chain_detail(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;
    let vector_sidecars = chain
        .managed_vector_sidecar_statuses()
        .map_err(internal_error)?;
    Ok(Json(json!({
        "chain_key": chain_key,
        "thought_count": chain.thoughts().len(),
        "agent_count": chain.agent_registry().agents.len(),
        "head_hash": chain.head_hash().map(ToString::to_string),
        "vector_sidecars": vector_sidecars,
        "access_policy": chain.access_policy(),
    })))
}

async fn api_enable_vector_sidecar(
    State(state): State<DashboardState>,
    Path((chain_key, provider_key)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let provider_kind = parse_managed_vector_provider_kind(&provider_key).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown vector provider '{provider_key}'") })),
        )
    })?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let status = chain
        .set_managed_vector_sidecar_enabled(provider_kind, true)
        .map_err(internal_error)?;
    Ok(Json(json!({ "status": status })))
}

async fn api_disable_vector_sidecar(
    State(state): State<DashboardState>,
    Path((chain_key, provider_key)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let provider_kind = parse_managed_vector_provider_kind(&provider_key).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown vector provider '{provider_key}'") })),
        )
    })?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let status = chain
        .set_managed_vector_sidecar_enabled(provider_kind, false)
        .map_err(internal_error)?;
    Ok(Json(json!({ "status": status })))
}

async fn api_sync_vector_sidecar(
    State(state): State<DashboardState>,
    Path((chain_key, provider_key)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let provider_kind = parse_managed_vector_provider_kind(&provider_key).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown vector provider '{provider_key}'") })),
        )
    })?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let status = chain
        .sync_managed_vector_sidecar_now(provider_kind)
        .map_err(internal_error)?;
    Ok(Json(json!({ "status": status })))
}

#[derive(Deserialize)]
struct RebuildVectorSidecarBody {
    confirm_delete: bool,
}

async fn api_rebuild_vector_sidecar(
    State(state): State<DashboardState>,
    Path((chain_key, provider_key)): Path<(String, String)>,
    Json(body): Json<RebuildVectorSidecarBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !body.confirm_delete {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "confirm_delete=true is required to rebuild the vector sidecar from scratch"
            })),
        ));
    }
    let provider_kind = parse_managed_vector_provider_kind(&provider_key).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown vector provider '{provider_key}'") })),
        )
    })?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let status = chain
        .rebuild_managed_vector_sidecar_from_scratch(provider_kind)
        .map_err(internal_error)?;
    Ok(Json(json!({ "status": status })))
}

// ── API: bootstrap chain ──────────────────────────────────────────────────────

/// JSON body for `POST /dashboard/api/chains`.
#[derive(Deserialize)]
struct BootstrapChainBody {
    chain_key: String,
    content: String,
    agent_id: Option<String>,
    tags: Option<Vec<String>>,
    concepts: Option<Vec<String>>,
    importance: Option<f32>,
}

/// `POST /dashboard/api/chains`
///
/// Bootstraps a new chain (creates it and appends a bootstrap thought if it
/// is empty). Returns `{"bootstrapped": true/false, "chain_key": "..."}`.
async fn api_bootstrap_chain(
    State(state): State<DashboardState>,
    Json(body): Json<BootstrapChainBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let chain_key = body.chain_key.trim().to_string();
    validate_new_chain_key(&chain_key)?;
    let arc = match get_or_open_chain(&state, &chain_key).await {
        Ok(arc) => arc,
        Err((StatusCode::NOT_FOUND, _)) => {
            ThoughtInput::check_content(&body.content).map_err(write_error)?;
            create_chain(&state, &chain_key).await?
        }
        Err(err) => return Err(err),
    };
    let mut chain = arc.write().await;
    let bootstrapped = if chain.thoughts().is_empty() {
        let agent_id = body.agent_id.as_deref().unwrap_or("system");
        let input = ThoughtInput::new(ThoughtType::Summary, body.content.clone())
            .with_role(ThoughtRole::Checkpoint)
            .with_importance(body.importance.unwrap_or(1.0))
            .with_tags(body.tags.clone().unwrap_or_default())
            .with_concepts(body.concepts.clone().unwrap_or_default());
        chain.append_thought(agent_id, input).map_err(write_error)?;
        true
    } else {
        false
    };
    Ok(Json(
        json!({ "bootstrapped": bootstrapped, "chain_key": chain_key }),
    ))
}

// ── API: delete chain ─────────────────────────────────────────────────────────

/// `DELETE /dashboard/api/chains/:chain_key`
///
/// Permanently deletes a chain: removes its storage file, deregisters it from
/// the registry, and evicts it from the in-memory cache.
///
/// A chain with private segments is deleted only by an operator who signed in
/// with the PIN, like every other chain route: without a PIN the dashboard
/// answers `403` (see [`private_chain_locked`]) and deletes nothing.
async fn api_delete_chain(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if state.dashboard_pin.is_none() {
        // The registry flag is the cheap check; opening the chain is the
        // authoritative one (the flag is absent in registries from before
        // private segments existed). A chain that is unknown or cannot be
        // opened has nothing to protect and is deleted as before.
        let flagged = load_registered_chains(&state.mentisdb_dir)
            .map_err(internal_error)?
            .chains
            .get(&chain_key)
            .is_some_and(|entry| entry.has_private);
        if flagged {
            return Err(private_chain_locked());
        }
        match open_chain_unchecked(&state, &chain_key).await {
            Ok(arc) => {
                if !operator_may_view(&state, &*arc.read().await) {
                    return Err(private_chain_locked());
                }
            }
            Err((StatusCode::NOT_FOUND, _)) => {}
            Err(other) => return Err(other),
        }
    }
    remove_chain(
        &state.chains,
        &state.open_locks,
        &state.mentisdb_dir,
        &chain_key,
    )
    .await
    .map_err(internal_error)?;
    Ok(Json(json!({ "deleted": true, "chain_key": chain_key })))
}

// ── API: thoughts ─────────────────────────────────────────────────────────────

/// `GET /dashboard/api/chains/:chain_key/thoughts?page=1&per_page=50&types=Decision,Insight`
///
/// Returns a paginated list of thoughts from the requested chain, optionally
/// filtered by a comma-separated list of [`ThoughtType`] names.
async fn api_chain_thoughts(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Query(params): Query<ThoughtsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    let type_filter = parse_type_filter(params.types.as_deref());

    let page = clamp_page(params.page.unwrap_or(1));
    let per_page = clamp_per_page(params.per_page.unwrap_or(50));
    let reverse = params.order.as_deref().unwrap_or("desc") != "asc";

    Ok(Json(paginated_thoughts(
        chain.thoughts(),
        page,
        per_page,
        reverse,
        |t| {
            type_filter
                .as_ref()
                .map(|types| types.contains(&t.thought_type))
                .unwrap_or(true)
        },
    )))
}

/// `GET /dashboard/api/chains/:chain_key/search`
///
/// Returns a paginated, chain-scoped dashboard search result.
///
/// When `text` is present this returns a canonical ranked payload with bundled
/// context. Without `text`, it falls back to the explorer's legacy
/// chronological filtering semantics.
async fn api_chain_search(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Query(params): Query<DashboardSearchQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    let page = clamp_page(params.page.unwrap_or(1));
    let per_page = clamp_per_page(params.per_page.unwrap_or(50));
    let reverse = params.order.as_deref().unwrap_or("desc") != "asc";
    let filter = dashboard_search_filter(&params);

    let Some(text) = dashboard_search_text(&params) else {
        let matched = chain.query(&filter);
        return Ok(Json(paginated_thought_refs(
            matched.as_slice(),
            page,
            per_page,
            reverse,
        )));
    };

    let offset = (page.saturating_sub(1)).saturating_mul(per_page);
    let ranked_limit = offset.saturating_add(per_page).max(1);
    let ranked_query = RankedSearchQuery::new()
        .with_filter(filter)
        .with_text(text)
        .with_graph(dashboard_ranked_graph())
        .with_limit(ranked_limit);
    let ranked = chain.query_ranked(&ranked_query);
    let total = ranked.total_candidates;
    let pages = dashboard_pages(total, per_page);
    let results: Vec<DashboardRankedHitResponse> = ranked
        .hits
        .into_iter()
        .skip(offset)
        .take(per_page)
        .map(|hit| ranked_hit_response(&chain, hit))
        .collect();
    let bundles: Vec<DashboardContextBundleResponse> = chain
        .query_context_bundles(&ranked_query)
        .bundles
        .into_iter()
        .skip(offset)
        .take(per_page)
        .map(|bundle| DashboardContextBundleResponse {
            seed: DashboardContextBundleSeedResponse {
                locator: bundle.seed.locator.clone(),
                lexical_score: bundle.seed.lexical_score,
                matched_terms: bundle.seed.matched_terms,
                thought: thought_json_for_locator(&chain, &bundle.seed.locator),
            },
            support: bundle
                .support
                .into_iter()
                .map(|support_hit| DashboardContextBundleHitResponse {
                    locator: support_hit.locator.clone(),
                    thought: thought_json_for_locator(&chain, &support_hit.locator),
                    depth: support_hit.depth,
                    seed_path_count: support_hit.seed_path_count,
                    relation_kinds: support_hit
                        .relation_kinds
                        .into_iter()
                        .map(relation_kind_label)
                        .map(str::to_string)
                        .collect(),
                    path: graph_path_to_json(&support_hit.path),
                })
                .collect(),
        })
        .collect();
    let response = DashboardSearchResponse {
        mode: "ranked".to_string(),
        backend: Some(ranked.backend.as_str().to_string()),
        thoughts: results.iter().map(|hit| hit.thought.clone()).collect(),
        results,
        bundles,
        total,
        page,
        per_page,
        pages,
    };
    Ok(Json(
        serde_json::to_value(response).map_err(internal_error)?,
    ))
}

/// `GET /dashboard/api/chains/:chain_key/search/bundles`
///
/// Returns paginated seed-anchored supporting context bundles for the current
/// dashboard search text query.
async fn api_chain_search_bundles(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Query(params): Query<DashboardSearchQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let Some(text) = dashboard_search_text(&params) else {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "text query is required for context bundles"})),
        ));
    };
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;
    let page = clamp_page(params.page.unwrap_or(1));
    let per_page = clamp_per_page(params.per_page.unwrap_or(50));
    let offset = (page.saturating_sub(1)).saturating_mul(per_page);
    let bundle_limit = offset.saturating_add(per_page).max(1);
    let result = chain.query_context_bundles(
        &RankedSearchQuery::new()
            .with_filter(dashboard_search_filter(&params))
            .with_text(text)
            .with_graph(dashboard_ranked_graph())
            .with_limit(bundle_limit),
    );
    let total_bundles = result.bundles.len();
    let pages = dashboard_pages(total_bundles, per_page);
    let bundles = result
        .bundles
        .into_iter()
        .skip(offset)
        .take(per_page)
        .map(|bundle| DashboardContextBundleResponse {
            seed: DashboardContextBundleSeedResponse {
                locator: bundle.seed.locator.clone(),
                lexical_score: bundle.seed.lexical_score,
                matched_terms: bundle.seed.matched_terms,
                thought: thought_json_for_locator(&chain, &bundle.seed.locator),
            },
            support: bundle
                .support
                .into_iter()
                .map(|support_hit| DashboardContextBundleHitResponse {
                    locator: support_hit.locator.clone(),
                    thought: thought_json_for_locator(&chain, &support_hit.locator),
                    depth: support_hit.depth,
                    seed_path_count: support_hit.seed_path_count,
                    relation_kinds: support_hit
                        .relation_kinds
                        .into_iter()
                        .map(relation_kind_label)
                        .map(str::to_string)
                        .collect(),
                    path: graph_path_to_json(&support_hit.path),
                })
                .collect(),
        })
        .collect();
    let response = DashboardContextBundlesResponse {
        total_bundles,
        consumed_hits: result.consumed_hits,
        page,
        per_page,
        pages,
        bundles,
    };
    Ok(Json(
        serde_json::to_value(response).map_err(internal_error)?,
    ))
}

/// `GET /dashboard/api/chains/:chain_key/search/agents`
///
/// Returns live thought authors for the chain, merged with registry display
/// names when available. Registry-only agents without thoughts are omitted so
/// the explorer search dropdown stays aligned with actual searchable content.
async fn api_chain_search_agents(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    let mut agents: Vec<(String, Option<String>, u64)> = thought_counts_by_agent(chain.thoughts())
        .into_iter()
        .map(|(agent_id, thought_count)| {
            let display_name = chain
                .agent_registry()
                .agents
                .get(agent_id)
                .map(|record| record.display_name.trim().to_string())
                .filter(|value| !value.is_empty());
            (agent_id.to_string(), display_name, thought_count)
        })
        .collect();

    agents.sort_by(|(left_id, left_name, _), (right_id, right_name, _)| {
        let left_key = left_name
            .as_deref()
            .unwrap_or(left_id.as_str())
            .to_ascii_lowercase();
        let right_key = right_name
            .as_deref()
            .unwrap_or(right_id.as_str())
            .to_ascii_lowercase();
        left_key.cmp(&right_key).then_with(|| {
            left_id
                .to_ascii_lowercase()
                .cmp(&right_id.to_ascii_lowercase())
        })
    });

    Ok(Json(json!(agents
        .into_iter()
        .map(|(agent_id, display_name, thought_count)| json!({
            "agent_id": agent_id,
            "display_name": display_name,
            "thought_count": thought_count,
        }))
        .collect::<Vec<_>>())))
}

/// `GET /dashboard/api/thoughts/:chain_key/:thought_id`
///
/// Returns a single thought identified by its UUID.
async fn api_get_thought(
    State(state): State<DashboardState>,
    Path((chain_key, thought_id_str)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let thought_id = thought_id_str.parse::<Uuid>().map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
    })?;

    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    let thought = chain.get_thought_by_id(thought_id).ok_or_else(|| {
        not_found(format!(
            "thought '{thought_id}' not found in chain '{chain_key}'"
        ))
    })?;

    Ok(Json(serde_json::to_value(thought).map_err(internal_error)?))
}

/// `GET /dashboard/api/chains/:chain_key/agents/:agent_id/thoughts?page=1&per_page=50&types=...`
///
/// Returns a paginated list of thoughts authored by the given agent.
async fn api_agent_thoughts(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
    Query(params): Query<ThoughtsQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    let type_filter = parse_type_filter(params.types.as_deref());

    let page = clamp_page(params.page.unwrap_or(1));
    let per_page = clamp_per_page(params.per_page.unwrap_or(50));
    let reverse = params.order.as_deref().unwrap_or("desc") != "asc";

    Ok(Json(paginated_thoughts(
        chain.thoughts(),
        page,
        per_page,
        reverse,
        |t| {
            t.agent_id == agent_id
                && type_filter
                    .as_ref()
                    .map(|types| types.contains(&t.thought_type))
                    .unwrap_or(true)
        },
    )))
}

fn parse_type_filter(raw: Option<&str>) -> Option<Vec<ThoughtType>> {
    raw.map(|raw| raw.split(',').filter_map(parse_thought_type).collect())
}

// ── API: agents ───────────────────────────────────────────────────────────────

/// `GET /dashboard/api/agents`
///
/// Returns all registered agents across all known chains, keyed by chain key.
async fn api_agents_all(
    State(state): State<DashboardState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut chain_keys: BTreeSet<String> = {
        let registry = load_registered_chains(&state.mentisdb_dir).map_err(internal_error)?;
        registry.chains.into_keys().collect()
    };
    for entry in state.chains.iter() {
        chain_keys.insert(entry.key().clone());
    }

    let mut result: BTreeMap<String, Value> = BTreeMap::new();

    for chain_key in &chain_keys {
        match get_or_open_chain(&state, chain_key).await {
            Ok(arc) => {
                let chain = arc.read().await;
                let thoughts = chain.thoughts();
                let thought_counts = thought_counts_by_agent(thoughts);
                let agents: Vec<Value> = chain
                    .agent_registry()
                    .agents
                    .values()
                    .map(|a| {
                        let live_count = thought_counts
                            .get(a.agent_id.as_str())
                            .copied()
                            .unwrap_or(0);
                        let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
                        if let Value::Object(ref mut m) = v {
                            m.insert("thought_count".to_string(), live_count.into());
                        }
                        v
                    })
                    .collect();
                result.insert(
                    chain_key.to_string(),
                    json!({
                        "chain_key": chain_key,
                        "total_agents": chain.agent_registry().agents.len(),
                        "total_thoughts": thoughts.len(),
                        "agents": agents,
                    }),
                );
            }
            Err((StatusCode::NOT_FOUND, _)) => {
                continue;
            }
            Err(_) => {
                result.insert(
                    chain_key.to_string(),
                    json!({
                        "chain_key": chain_key,
                        "total_agents": 0,
                        "total_thoughts": 0,
                        "agents": [],
                    }),
                );
            }
        }
    }

    Ok(Json(serde_json::to_value(result).map_err(internal_error)?))
}

/// JSON body for `POST /dashboard/api/agents`.
#[derive(Debug, Deserialize)]
struct AgentCreateBody {
    /// Target chain key — must already exist or be bootstrappable.
    chain_key: String,
    /// Stable agent identifier (e.g. `"orion"`, `"my-rust-agent"`).
    agent_id: String,
    /// Human-readable display name shown in the dashboard.
    display_name: Option<String>,
    /// Owner or team label (e.g. `"@alice"`).
    agent_owner: Option<String>,
    /// Free-form description of the agent's role and capabilities.
    description: Option<String>,
}

/// `POST /dashboard/api/agents`
///
/// Creates or updates an agent registry entry on the specified chain.
/// This is the dashboard counterpart to `mentisdb_upsert_agent`.
///
/// The agent is registered with [`AgentStatus::Active`] by default.  If the
/// `agent_id` already exists the mutable fields (`display_name`,
/// `agent_owner`, `description`) are updated in-place and the status is left
/// unchanged.
async fn api_create_agent(
    State(state): State<DashboardState>,
    Json(body): Json<AgentCreateBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &body.chain_key).await?;
    let mut chain = arc.write().await;
    let agent = chain
        .upsert_agent(
            &body.agent_id,
            body.display_name.as_deref(),
            body.agent_owner.as_deref(),
            body.description.as_deref(),
            None, // preserve existing status; newly registered agents default to Active
        )
        .map_err(write_error)?;
    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

/// `GET /dashboard/api/agents/:chain_key`
///
/// Returns all registered agents for the given chain.
async fn api_agents_by_chain(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;
    let thoughts = chain.thoughts();
    let thought_counts = thought_counts_by_agent(thoughts);
    let agents: Vec<Value> = chain
        .agent_registry()
        .agents
        .values()
        .map(|a| {
            let live_count = thought_counts
                .get(a.agent_id.as_str())
                .copied()
                .unwrap_or(0);
            let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
            if let Value::Object(ref mut m) = v {
                m.insert("thought_count".to_string(), live_count.into());
            }
            v
        })
        .collect();
    Ok(Json(serde_json::to_value(agents).map_err(internal_error)?))
}

/// `GET /dashboard/api/agents/:chain_key/:agent_id`
///
/// Returns a single agent record from the given chain.
async fn api_get_agent(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;
    let agent = chain
        .agent_registry()
        .agents
        .get(&agent_id)
        .ok_or_else(|| {
            not_found(format!(
                "agent '{agent_id}' not found in chain '{chain_key}'"
            ))
        })?;
    let thought_counts = thought_counts_by_agent(chain.thoughts());
    let live_count = thought_counts.get(agent_id.as_str()).copied().unwrap_or(0);
    let mut v = serde_json::to_value(agent).map_err(internal_error)?;
    if let Value::Object(ref mut m) = v {
        m.insert("thought_count".to_string(), live_count.into());
    }
    Ok(Json(v))
}

// ── Agent mutation helpers ────────────────────────────────────────────────────

/// Refuse to mutate an agent the chain does not know: `upsert_agent` would
/// create it, so a mistyped id would leave a phantom (possibly revoked) record.
fn require_agent(
    chain: &MentisDb,
    chain_key: &str,
    agent_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if chain.agent_registry().agents.contains_key(agent_id) {
        return Ok(());
    }
    Err(not_found(format!(
        "agent '{agent_id}' not found in chain '{chain_key}'"
    )))
}

/// JSON body for `PATCH /dashboard/api/agents/:chain_key/:agent_id`.
#[derive(Deserialize)]
struct AgentPatchBody {
    display_name: Option<String>,
    description: Option<String>,
    agent_owner: Option<String>,
}

/// `PATCH /dashboard/api/agents/:chain_key/:agent_id`
///
/// Updates one or more mutable fields on an agent record and persists the
/// registry to disk.
async fn api_patch_agent(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
    Json(body): Json<AgentPatchBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    require_agent(&chain, &chain_key, &agent_id)?;

    let agent = chain
        .upsert_agent(
            &agent_id,
            body.display_name.as_deref(),
            body.agent_owner.as_deref(),
            body.description.as_deref(),
            None, // status not changed via PATCH
        )
        .map_err(internal_error)?;

    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

/// `POST /dashboard/api/agents/:chain_key/:agent_id/revoke`
///
/// Marks the agent as [`AgentStatus::Revoked`] and persists the registry.
async fn api_revoke_agent(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    require_agent(&chain, &chain_key, &agent_id)?;

    let agent = chain
        .upsert_agent(&agent_id, None, None, None, Some(AgentStatus::Revoked))
        .map_err(internal_error)?;

    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

/// `POST /dashboard/api/agents/:chain_key/:agent_id/activate`
///
/// Marks the agent as [`AgentStatus::Active`] and persists the registry.
async fn api_activate_agent(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    require_agent(&chain, &chain_key, &agent_id)?;

    let agent = chain
        .upsert_agent(&agent_id, None, None, None, Some(AgentStatus::Active))
        .map_err(internal_error)?;

    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

/// JSON body for `POST /dashboard/api/agents/:chain_key/:agent_id/keys`.
#[derive(Deserialize)]
struct AddKeyBody {
    key_id: String,
    algorithm: String,
    public_key_bytes: Option<Vec<u8>>,
    public_key_hex: Option<String>,
    registered_at_unix_secs: i64,
    registration_signature: Option<Vec<u8>>,
    registration_signature_hex: Option<String>,
}

/// `POST /dashboard/api/agents/:chain_key/:agent_id/keys`
///
/// Registers a new public verification key on the agent record. PIN required,
/// like every change to who may sign: with no PIN the dashboard cannot tell the
/// operator from any other local process.
async fn api_add_agent_key(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
    Json(body): Json<AddKeyBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin(&state)?;
    let algorithm = body
        .algorithm
        .parse::<PublicKeyAlgorithm>()
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))))?;

    let bad_request = |e: String| (StatusCode::BAD_REQUEST, Json(json!({ "error": e })));
    let public_key = crate::access::bytes_from_array_or_hex(
        body.public_key_bytes,
        body.public_key_hex.as_deref(),
        "public_key",
    )
    .map_err(bad_request)?;
    let signature = crate::access::bytes_from_array_or_hex(
        body.registration_signature,
        body.registration_signature_hex.as_deref(),
        "registration_signature",
    )
    .map_err(bad_request)?;
    let proof = crate::access::KeyRegistrationProof {
        registered_at_unix_secs: body.registered_at_unix_secs,
        signature,
    };

    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;

    let agent = chain
        .add_agent_key(&agent_id, &body.key_id, algorithm, public_key, &proof)
        .map_err(write_error)?;

    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

/// `DELETE /dashboard/api/agents/:chain_key/:agent_id/keys/:key_id`
///
/// Revokes the specified public key on the agent record. PIN required.
async fn api_delete_agent_key(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id, key_id)): Path<(String, String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin(&state)?;
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;

    let agent = chain
        .revoke_agent_key(&agent_id, &key_id)
        .map_err(write_error)?;

    Ok(Json(serde_json::to_value(agent).map_err(internal_error)?))
}

// ── API: skills ───────────────────────────────────────────────────────────────

/// Whether this dashboard may show the skill `skill_id`: a skill private to a
/// chain (`<chain>/<name>`) needs a PIN, like a private chain. Global skills
/// can be read either way; changing any skill needs a PIN, see
/// [`require_pin_for_skill_change`].
fn operator_may_use_skill(state: &DashboardState, skill_id: &str) -> bool {
    state.dashboard_pin.is_some() || mentisdb::skill_chain_scope(skill_id).is_none()
}

/// Gate for the routes that change skills: agents load global skills as
/// instructions, so uploading, deprecating, revoking or deleting one needs a
/// PIN. It runs before the skill is looked up, so the refusal says nothing
/// about which skills exist.
fn require_pin_for_skill_change(state: &DashboardState) -> Result<(), (StatusCode, Json<Value>)> {
    if state.dashboard_pin.is_some() {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "changing skills needs a dashboard PIN: set MENTISDB_DASHBOARD_PIN, restart, and sign in (or use the `mentisdb skill` commands)"
        })),
    ))
}

/// Gate for the routes that read one skill: a hidden skill answers exactly like
/// one that does not exist.
fn require_usable_skill(
    state: &DashboardState,
    skill_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if operator_may_use_skill(state, skill_id) {
        return Ok(());
    }
    Err(skill_read_error(std::io::ErrorKind::NotFound.into()))
}

async fn refresh_skill_registry(state: &DashboardState) -> Result<(), (StatusCode, Json<Value>)> {
    let mut registry = state.skills.write().await;
    registry
        .refresh_from_disk_if_stale()
        .map_err(internal_error)?;
    Ok(())
}

/// `GET /dashboard/api/skills`
///
/// Returns a summary list of all registered skills. Without a PIN, skills
/// private to a chain are left out, and every route reading one answers `404`.
async fn api_skills(
    State(state): State<DashboardState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    refresh_skill_registry(&state).await?;
    let skills = state.skills.read().await;
    let list: Vec<_> = skills
        .list_skills()
        .into_iter()
        .filter(|skill| operator_may_use_skill(&state, &skill.skill_id))
        .collect();
    Ok(Json(serde_json::to_value(list).map_err(internal_error)?))
}

/// `GET /dashboard/api/skills/:skill_id`
///
/// Returns the summary and latest Markdown content for a skill.
async fn api_get_skill(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
    Query(params): Query<SkillReadQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    refresh_skill_registry(&state).await?;
    let skills = state.skills.read().await;

    let summary = skills
        .list_skills()
        .into_iter()
        .find(|s| s.skill_id == skill_id && operator_may_use_skill(&state, &skill_id))
        .ok_or_else(|| not_found(format!("skill '{skill_id}' not found")))?;

    let version_id = match params.version.as_deref() {
        Some(raw) => Some(raw.parse::<Uuid>().map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
        })?),
        None => None,
    };

    let output = skills
        .read_skill(&skill_id, version_id, SkillFormat::Markdown)
        .map_err(skill_read_error)?;

    Ok(Json(
        json!({ "summary": summary, "markdown": output.content, "warnings": output.warnings, "status": output.status }),
    ))
}

/// `GET /dashboard/api/skills/:skill_id/versions`
///
/// Returns the full version history for a skill.
async fn api_skill_versions(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    refresh_skill_registry(&state).await?;
    let skills = state.skills.read().await;
    require_usable_skill(&state, &skill_id)?;
    let versions = skills.skill_versions(&skill_id).map_err(skill_read_error)?;
    Ok(Json(
        serde_json::to_value(versions).map_err(internal_error)?,
    ))
}

/// `GET /dashboard/api/skills/:skill_id/diff?from=<version_id>&to=<version_id>`
///
/// Produces a unified diff between two versions of a skill.
/// When `from` or `to` are omitted the latest version is used for the
/// respective side.
async fn api_skill_diff(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
    Query(params): Query<DiffQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    refresh_skill_registry(&state).await?;
    let skills = state.skills.read().await;

    let parse_version_id = |raw: Option<&str>| -> Result<Option<Uuid>, (StatusCode, Json<Value>)> {
        match raw {
            Some(s) => s.parse::<Uuid>().map(Some).map_err(|e| {
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": e.to_string() })),
                )
            }),
            None => Ok(None),
        }
    };

    let from_id = parse_version_id(params.from.as_deref())?;
    let to_id = parse_version_id(params.to.as_deref())?;

    require_usable_skill(&state, &skill_id)?;

    let old_content = skills
        .read_skill(&skill_id, from_id, SkillFormat::Markdown)
        .map_err(skill_read_error)?;

    let new_content = skills
        .read_skill(&skill_id, to_id, SkillFormat::Markdown)
        .map_err(skill_read_error)?;

    let patch = diffy::create_patch(&old_content.content, &new_content.content);
    Ok(Json(json!({ "diff": patch.to_string() })))
}

#[derive(Deserialize)]
struct SkillStatusBody {
    reason: Option<String>,
}

/// `POST /dashboard/api/skills/:skill_id/revoke`
///
/// Marks the skill as revoked. The skill's content and version history are
/// preserved for auditability. PIN required.
async fn api_revoke_skill(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
    Json(body): Json<SkillStatusBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin_for_skill_change(&state)?;
    refresh_skill_registry(&state).await?;
    let mut skills = state.skills.write().await;
    let summary = skills
        .revoke_skill(&skill_id, body.reason.as_deref())
        .map_err(skill_read_error)?;
    Ok(Json(serde_json::to_value(summary).map_err(internal_error)?))
}

/// `POST /dashboard/api/skills/:skill_id/deprecate`
///
/// Marks the skill as deprecated. PIN required.
async fn api_deprecate_skill(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
    Json(body): Json<SkillStatusBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin_for_skill_change(&state)?;
    refresh_skill_registry(&state).await?;
    let mut skills = state.skills.write().await;
    let summary = skills
        .deprecate_skill(&skill_id, body.reason.as_deref())
        .map_err(skill_read_error)?;
    Ok(Json(serde_json::to_value(summary).map_err(internal_error)?))
}

/// `DELETE /dashboard/api/skills/:skill_id`
///
/// Permanently removes the skill and all of its versions from the registry.
/// Use revoke when an audit row should remain. PIN required.
async fn api_delete_skill(
    State(state): State<DashboardState>,
    Path(skill_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin_for_skill_change(&state)?;
    refresh_skill_registry(&state).await?;
    let mut skills = state.skills.write().await;
    let summary = skills.delete_skill(&skill_id).map_err(skill_read_error)?;
    Ok(Json(serde_json::to_value(summary).map_err(internal_error)?))
}

/// Request body for `POST /dashboard/api/skills`.
///
/// All fields map directly to the [`SkillUpload`] builder.  `skill_id` is
/// optional; when omitted MentisDB derives a stable id from the skill name
/// found in the content.  `format` defaults to `"markdown"` when absent.
#[derive(Debug, Deserialize)]
struct DashboardUploadSkillBody {
    /// The agent that is uploading the skill.  Must already be registered.
    agent_id: String,
    /// Raw skill content — Markdown or JSON depending on `format`.
    content: String,
    /// Optional stable skill id.  Auto-derived from name when omitted.
    skill_id: Option<String>,
    /// Content format: `"markdown"` (default) or `"json"`.
    format: Option<String>,
}

/// `POST /dashboard/api/skills`
///
/// Uploads a new skill version from the dashboard form.
/// The uploading agent must already be registered in the agent registry.
///
/// # Errors
///
/// `403 Forbidden` when the dashboard has no PIN;
/// `400 Bad Request` when the content is empty, malformed or invalid;
/// `500 Internal Server Error` on a storage failure.
async fn api_upload_skill(
    State(state): State<DashboardState>,
    Json(body): Json<DashboardUploadSkillBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    require_pin_for_skill_change(&state)?;
    refresh_skill_registry(&state).await?;
    let fmt = match body
        .format
        .as_deref()
        .unwrap_or("markdown")
        .to_lowercase()
        .as_str()
    {
        "json" => SkillFormat::Json,
        _ => SkillFormat::Markdown,
    };

    let mut upload = SkillUpload::new(&body.agent_id, fmt, &body.content);
    if let Some(ref id) = body.skill_id {
        if !id.is_empty() {
            // A new version of a stored skill, as from the Edit button.
            upload = upload.with_skill_id(id);
        }
    }

    let mut skills = state.skills.write().await;
    let summary = skills.upload_skill(upload).map_err(skill_upload_error)?;
    Ok(Json(serde_json::to_value(summary).map_err(internal_error)?))
}

/// `GET /dashboard/api/version`
///
/// Returns the crate version baked in at compile time.
/// `GET /dashboard/api/migrations`
///
/// Migration state of every chain in this storage directory that has, or had,
/// background migration work. The dashboard polls it to show the banner.
async fn api_migrations(State(state): State<DashboardState>) -> Json<Value> {
    let (active, chains) = mentisdb::migration::manager_for_dir(&state.mentisdb_dir)
        .map(|manager| (manager.is_active(), manager.statuses()))
        .unwrap_or_default();
    Json(json!({ "active": active, "chains": chains }))
}

/// `GET /dashboard/api/version`: the daemon version.
///
/// Besides the version it carries `warnings`: the [`exposure_warnings`] that
/// apply to this daemon right now (empty on a loopback-only daemon), which the
/// dashboard shows as a banner, and `pin_set`, so the page can disable what a
/// dashboard without a PIN refuses.
async fn api_version(State(state): State<DashboardState>) -> Json<Value> {
    // The dashboard is being served, so a request reaching this handler means
    // its own listener is up; whether that listener is exposed is the
    // daemon-wide `DASHBOARD_EXPOSED` flag.
    let warnings = exposure_warnings(
        API_EXPOSED.load(Ordering::Relaxed),
        DASHBOARD_EXPOSED.load(Ordering::Relaxed),
        state.bearer_token_access.load(Ordering::Relaxed),
        state.dashboard_pin.is_some(),
    );
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "warnings": warnings,
        "pin_set": state.dashboard_pin.is_some(),
    }))
}

/// `GET /dashboard/api/agents/{chain_key}/{agent_id}/memory-markdown`
///
/// Exports all thoughts attributed to `agent_id` on `chain_key` as a
/// `MEMORY.md`-style Markdown document. The response includes the rendered
/// markdown and a suggested filename for "Save As" download.
async fn api_agent_memory_markdown(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let chain = arc.read().await;

    // Filter all thoughts to only this agent's contributions.
    let query = ThoughtQuery::new().with_agent_ids([agent_id.as_str()]);
    let markdown = chain.to_memory_markdown(Some(&query));

    // Build a filesystem-safe suggested filename:
    //   <agent_id>_<chain_key>_AGENT.md  (spaces → underscores, lowercased)
    let safe = |s: &str| {
        s.chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let filename = format!("{}_{}_AGENT.md", safe(&agent_id), safe(&chain_key));

    Ok(Json(json!({ "markdown": markdown, "filename": filename })))
}

/// Request body for `POST /dashboard/api/chains/{chain_key}/import-markdown`.
#[derive(Debug, Deserialize)]
struct ImportMarkdownBody {
    /// MEMORY.md formatted markdown content to import.
    markdown: String,
    /// Agent ID to use when a parsed line contains no `agent` token.
    /// Defaults to `"default"` when absent.
    default_agent_id: Option<String>,
}

/// `POST /dashboard/api/chains/{chain_key}/import-markdown`
///
/// Import a MEMORY.md-formatted markdown string into the specified chain,
/// appending each successfully-parsed thought.  Lines that do not match the
/// expected bullet format are silently skipped.
///
/// # Request body
///
/// ```json
/// { "markdown": "...", "default_agent_id": "agent-123" }
/// ```
///
/// # Response
///
/// ```json
/// { "imported": [0, 1, 2], "count": 3 }
/// ```
async fn api_import_markdown(
    State(state): State<DashboardState>,
    Path(chain_key): Path<String>,
    Json(body): Json<ImportMarkdownBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let arc = get_or_open_chain(&state, &chain_key).await?;
    let mut chain = arc.write().await;
    let default_agent_id = body.default_agent_id.as_deref().unwrap_or("default");
    let imported = chain
        .import_from_memory_markdown(&body.markdown, default_agent_id)
        .map_err(write_error)?;
    let count = imported.len();
    Ok(Json(json!({ "imported": imported, "count": count })))
}

/// `POST /dashboard/api/agents/{chain_key}/{agent_id}/copy-to/{target_chain_key}`
///
/// Copies every thought attributed to `agent_id` on the source chain
/// (`chain_key`) to `target_chain_key` as new append-only entries, preserving
/// all semantic fields (type, role, content, tags, concepts, confidence,
/// importance).
///
/// # Constraints
///
/// - If `agent_id` already has at least one thought on the target chain the
///   request is rejected with `409 Conflict`. This avoids the complexity of
///   syncing diverged histories whose hashes will never match.
/// - Cross-chain positional `refs` and typed `relations` are intentionally
///   dropped: they reference thought indices / UUIDs that belong to the
///   source chain and are meaningless on the target chain.
/// - The agent's display name and owner are propagated via the first appended
///   thought so the agent registry on the target chain is populated correctly.
/// - The agent's description is copied directly into the target chain's agent
///   registry so the Agent detail page continues to show the same metadata
///   after a cross-chain copy.
///
/// # Response
///
/// ```json
/// { "copied": 42 }
/// ```
async fn api_copy_agent_to_chain(
    State(state): State<DashboardState>,
    Path((chain_key, agent_id, target_chain_key)): Path<(String, String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if chain_key == target_chain_key {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "source and target chain must differ" })),
        ));
    }

    validate_new_chain_key(&target_chain_key)?;

    // Open source chain (read-only snapshot).
    let src_arc = get_or_open_chain(&state, &chain_key).await?;
    let src_chain = src_arc.read().await;
    if let Some(reason) = src_chain.thoughts_merge_blocker(
        src_chain
            .thoughts()
            .iter()
            .filter(|t| t.agent_id == agent_id && t.thought_type != ThoughtType::AccessPolicy),
    ) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("cannot copy: {reason}") })),
        ));
    }

    // Collect thoughts belonging to this agent (oldest first).
    let (agent_thoughts, agent_name, agent_owner, agent_description): (
        Vec<ThoughtInput>,
        String,
        Option<String>,
        Option<String>,
    ) = {
        // Retrieve agent metadata for name/owner propagation.
        let (agent_name, agent_owner, agent_description): (String, Option<String>, Option<String>) =
            src_chain
                .get_agent(&agent_id)
                .map(|a| {
                    (
                        a.display_name.clone(),
                        a.owner.clone(),
                        a.description.clone(),
                    )
                })
                .unwrap_or_else(|| (String::new(), None, None));

        let inputs = src_chain
            .thoughts()
            .iter()
            .filter(|t| t.agent_id == agent_id && t.thought_type != ThoughtType::AccessPolicy)
            .enumerate()
            .map(|(i, t)| {
                let mut input = ThoughtInput::new(t.thought_type, t.content.clone());
                input.role = t.role;
                input.importance = t.importance;
                input.confidence = t.confidence;
                input.tags = t.tags.clone();
                input.concepts = t.concepts.clone();
                // Propagate agent metadata on the first thought so the target
                // chain's agent registry entry is populated with the correct
                // display name and owner.
                if i == 0 {
                    if !agent_name.is_empty() {
                        input.agent_name = Some(agent_name.clone());
                    }
                    if let Some(ref owner) = agent_owner {
                        if !owner.is_empty() {
                            input.agent_owner = Some(owner.clone());
                        }
                    }
                }
                // refs and relations are positional/UUID references into the
                // source chain; they cannot be meaningfully carried over.
                input
            })
            .collect::<Vec<_>>();
        (inputs, agent_name, agent_owner, agent_description)
    };
    drop(src_chain);

    if agent_thoughts.is_empty() {
        return Ok(Json(json!({ "copied": 0 })));
    }

    // Open (or create) the target chain.
    // Reuse the live cached chain when present; only create on NotFound so a
    // live handle is never replaced by a second one.
    let dst_arc = match get_or_open_chain(&state, &target_chain_key).await {
        Ok(arc) => arc,
        Err((StatusCode::NOT_FOUND, _)) => create_chain(&state, &target_chain_key).await?,
        Err(err) => return Err(err),
    };

    let mut dst_chain = dst_arc.write().await;

    // Guard: reject if the agent already has thoughts on the target chain.
    let already_exists = dst_chain.thoughts().iter().any(|t| t.agent_id == agent_id);
    if already_exists {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "error": format!(
                    "agent '{agent_id}' already has thoughts on chain '{target_chain_key}'; \
                     copying would create a diverged history"
                )
            })),
        ));
    }

    // Copied thoughts are re-appended unsigned; a signed or allowlist target
    // would refuse them one by one after the agent record was already written.
    if dst_chain.access_policy().mode != crate::access::AccessMode::Open {
        return Err(write_error(
            crate::access::AccessError::SignatureRequired.into_io(),
        ));
    }

    if !agent_name.is_empty() || agent_owner.is_some() || agent_description.is_some() {
        dst_chain
            .upsert_agent(
                &agent_id,
                (!agent_name.is_empty()).then_some(agent_name.as_str()),
                agent_owner.as_deref(),
                agent_description.as_deref(),
                None,
            )
            .map_err(|e| internal_error(format!("upsert target agent metadata: {e}")))?;
    }

    let mut copied = 0usize;
    for input in agent_thoughts {
        dst_chain
            .append_copied_thought(&agent_id, input)
            .map_err(write_error)?;
        copied += 1;
    }

    Ok(Json(json!({ "copied": copied })))
}

// ── API: merge chains ─────────────────────────────────────────────────────────

/// Request body for `POST /dashboard/api/chains/merge`.
#[derive(Deserialize)]
struct MergeChainsRequest {
    /// Chain key of the source chain whose thoughts will be moved to the target.
    source_chain_key: String,
    /// Chain key of the target chain that receives the merged thoughts.
    target_chain_key: String,
}

/// Success response for `POST /dashboard/api/chains/merge`.
#[derive(Serialize)]
struct MergeChainsResponse {
    /// Total number of thoughts successfully appended to the target chain.
    thoughts_copied: usize,
    /// Number of distinct source agents that were remapped to target agents.
    agents_remapped: usize,
    /// Always `true` when the response is 200 — the source chain has been deleted.
    source_deleted: bool,
}

/// `POST /dashboard/api/chains/merge`
///
/// Merges all thoughts from `source_chain_key` into `target_chain_key`, then
/// permanently deletes the source chain.
///
/// Agent identity remapping is autonomous: for each agent that wrote thoughts on
/// the source chain the handler finds the closest-matching agent already present
/// on the target chain (scored by character-set similarity between agent IDs).
/// No new agent identities are created on the target chain.
///
/// # Error conditions
///
/// - `400` when `source_chain_key == target_chain_key`.
/// - `400` when the target chain does not exist.
/// - `500` when any individual `append_thought` fails.  In that case the source
///   chain is **not** deleted so no data is lost.
async fn api_merge_chains(
    State(state): State<DashboardState>,
    Json(body): Json<MergeChainsRequest>,
) -> Result<Json<MergeChainsResponse>, (StatusCode, Json<Value>)> {
    let source_key = &body.source_chain_key;
    let target_key = &body.target_chain_key;

    // The target chain must already exist: it is never created here.
    get_or_open_chain(&state, target_key).await.map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("target chain '{target_key}' does not exist") })),
        )
    })?;
    get_or_open_chain(&state, source_key).await?;

    let merged = merge_chain(
        &state.chains,
        &state.open_locks,
        &state.mentisdb_dir,
        source_key,
        target_key,
    )
    .await
    .map_err(write_error)?;

    Ok(Json(MergeChainsResponse {
        thoughts_copied: merged.thoughts_copied,
        agents_remapped: merged.agents_remapped,
        source_deleted: true,
    }))
}

/// Request body for `POST /dashboard/api/chains/branch`.
#[derive(Debug, Deserialize)]
struct BranchChainDashboardRequest {
    source_chain_key: String,
    branch_thought_id: String,
    branch_chain_key: String,
}

/// Success response for `POST /dashboard/api/chains/branch`.
#[derive(Debug, Serialize)]
struct BranchChainDashboardResponse {
    branch_chain_key: String,
    genesis_thought_id: String,
    source_chain_key: String,
    branch_thought_id: String,
}

/// `POST /dashboard/api/chains/branch`
///
/// Creates a new chain that diverges from a specific thought on an existing
/// chain. The new chain receives a genesis `StateSnapshot` thought with a
/// `BranchesFrom` relation pointing back to the branch-point thought.
async fn api_branch_chain(
    State(state): State<DashboardState>,
    Json(body): Json<BranchChainDashboardRequest>,
) -> Result<Json<BranchChainDashboardResponse>, (StatusCode, Json<Value>)> {
    let branch_thought_id = match uuid::Uuid::parse_str(&body.branch_thought_id) {
        Ok(id) => id,
        Err(e) => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("Invalid branch_thought_id: {e}")})),
            ))
        }
    };

    validate_new_chain_key(&body.branch_chain_key)?;

    let taken = || {
        (
            StatusCode::CONFLICT,
            Json(json!({"error": format!("chain '{}' already exists", body.branch_chain_key)})),
        )
    };
    if state.chains.contains_key(&body.branch_chain_key) {
        return Err(taken());
    }

    let source_arc = get_or_open_chain(&state, &body.source_chain_key).await.map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("source chain '{}' does not exist", body.source_chain_key)})),
        )
    })?;

    {
        let source = source_arc.read().await;
        if source.get_thought_by_id(branch_thought_id).is_none() {
            return Err((
                StatusCode::NOT_FOUND,
                Json(
                    json!({"error": format!("Thought {branch_thought_id} not found in chain '{}'", body.source_chain_key)}),
                ),
            ));
        }
    }

    let branch_key = body.branch_chain_key.clone();

    let _open = lock_chain_open(&state.open_locks, &body.branch_chain_key).await;
    // Another caller may have made it while this one waited.
    if state.chains.contains_key(&body.branch_chain_key) {
        return Err(taken());
    }
    // The source may have been deleted meanwhile; opening it would bring it back.
    let is_live = state
        .chains
        .get(&body.source_chain_key)
        .is_some_and(|live| Arc::ptr_eq(&live, &source_arc));
    if !is_live {
        return Err((
            StatusCode::NOT_FOUND,
            Json(
                json!({"error": format!("source chain '{}' was removed or reloaded; try again", body.source_chain_key)}),
            ),
        ));
    }

    let settings = state.chain_settings.clone();
    let (branch, genesis_id): (MentisDb, uuid::Uuid) = tokio::task::spawn_blocking(move || {
        let mut branch = source_arc
            .blocking_read()
            .branch_into(branch_thought_id, &branch_key)?;
        settings.apply(&mut branch)?;
        let gid = branch.thoughts()[0].id;
        Ok((branch, gid))
    })
    .await
    .map_err(|e: tokio::task::JoinError| internal_error(format!("branch task failed: {e}")))?
    .map_err(|e: std::io::Error| internal_error(e.to_string()))?;

    state
        .chains
        .insert(body.branch_chain_key.clone(), Arc::new(RwLock::new(branch)));

    Ok(Json(BranchChainDashboardResponse {
        branch_chain_key: body.branch_chain_key,
        genesis_thought_id: genesis_id.to_string(),
        source_chain_key: body.source_chain_key,
        branch_thought_id: branch_thought_id.to_string(),
    }))
}

// ── Settings API ──────────────────────────────────────────────────────────────

/// Dashboard view of one bearer-token registry record.
#[derive(Serialize)]
struct DashboardBearerToken {
    alias: String,
    scope: String,
    status: String,
    created_at: String,
    last_used_at: Option<String>,
    revoked_at: Option<String>,
}

impl From<BearerTokenRecord> for DashboardBearerToken {
    fn from(record: BearerTokenRecord) -> Self {
        let status = if record.is_active() {
            "active"
        } else {
            "revoked"
        };
        Self {
            alias: record.alias,
            scope: record.scope.to_string(),
            status: status.to_string(),
            created_at: record.created_at.to_rfc3339(),
            last_used_at: record.last_used_at.map(|timestamp| timestamp.to_rfc3339()),
            revoked_at: record.revoked_at.map(|timestamp| timestamp.to_rfc3339()),
        }
    }
}

/// Request body for creating a bearer token from the dashboard.
#[derive(Deserialize)]
struct CreateBearerTokenRequest {
    alias: String,
    scope: String,
    chain_key: Option<String>,
    #[serde(default)]
    chain_keys: Vec<String>,
    /// Chains the token may read but not write to.
    #[serde(default)]
    read_only_chain_keys: Vec<String>,
}

/// Response body for a newly created bearer token.
#[derive(Serialize)]
struct CreateBearerTokenResponse {
    alias: String,
    scope: String,
    token: String,
}

/// `GET /dashboard/api/bearer-tokens`
///
/// Returns bearer-token metadata. Raw token values are never persisted and are
/// therefore not available after creation.
async fn api_bearer_tokens(
    State(state): State<DashboardState>,
) -> Result<Json<Vec<DashboardBearerToken>>, (StatusCode, Json<Value>)> {
    let store = BearerTokenStore::new(&state.mentisdb_dir);
    let records = store
        .list()
        .map_err(map_bearer_token_error)?
        .into_iter()
        .map(DashboardBearerToken::from)
        .collect();
    Ok(Json(records))
}

/// `POST /dashboard/api/bearer-tokens`
///
/// Creates an active bearer token and returns its raw secret exactly once.
async fn api_create_bearer_token(
    State(state): State<DashboardState>,
    Json(body): Json<CreateBearerTokenRequest>,
) -> Result<Json<CreateBearerTokenResponse>, (StatusCode, Json<Value>)> {
    require_pin_for_admin(&state)?;
    let store = BearerTokenStore::new(&state.mentisdb_dir);
    let scope = dashboard_bearer_token_scope(&body)?;
    let created = store
        .create(body.alias.trim(), scope)
        .map_err(map_bearer_token_error)?;
    Ok(Json(CreateBearerTokenResponse {
        alias: created.record.alias,
        scope: created.record.scope.to_string(),
        token: created.token,
    }))
}

/// `POST /dashboard/api/bearer-tokens/{alias}/revoke`
///
/// Revokes a bearer token by alias. The record stays in the registry for audit
/// visibility, but it can no longer authorize MCP requests. Use
/// [`api_delete_bearer_token`] to remove the row from the list entirely.
async fn api_revoke_bearer_token(
    State(state): State<DashboardState>,
    Path(alias): Path<String>,
) -> Result<Json<DashboardBearerToken>, (StatusCode, Json<Value>)> {
    require_pin_for_admin(&state)?;
    let store = BearerTokenStore::new(&state.mentisdb_dir);
    let record = store.revoke(&alias).map_err(map_bearer_token_error)?;
    Ok(Json(DashboardBearerToken::from(record)))
}

/// `DELETE /dashboard/api/bearer-tokens/{alias}`
///
/// Permanently deletes a bearer token record (active or revoked) from the
/// registry so it no longer appears in the dashboard list.
async fn api_delete_bearer_token(
    State(state): State<DashboardState>,
    Path(alias): Path<String>,
) -> Result<Json<DashboardBearerToken>, (StatusCode, Json<Value>)> {
    require_pin_for_admin(&state)?;
    let store = BearerTokenStore::new(&state.mentisdb_dir);
    let record = store.delete(&alias).map_err(map_bearer_token_error)?;
    Ok(Json(DashboardBearerToken::from(record)))
}

fn map_bearer_token_error(error: BearerTokenError) -> (StatusCode, Json<Value>) {
    match error {
        BearerTokenError::InvalidAlias(_)
        | BearerTokenError::InvalidChainKey(_)
        | BearerTokenError::InvalidScope(_)
        | BearerTokenError::AliasExists(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": error.to_string() })),
        ),
        BearerTokenError::AliasNotFound(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": error.to_string() })),
        ),
        BearerTokenError::Io(_) | BearerTokenError::Json(_) => internal_error(error),
    }
}

fn dashboard_bearer_token_scope(
    body: &CreateBearerTokenRequest,
) -> Result<BearerTokenScope, (StatusCode, Json<Value>)> {
    match body.scope.trim() {
        "global" => Ok(BearerTokenScope::Global),
        "chain" => {
            let chain_keys = body
                .chain_key
                .iter()
                .chain(body.chain_keys.iter())
                .map(String::as_str)
                .collect::<Vec<_>>();
            BearerTokenScope::with_read_only(chain_keys, &body.read_only_chain_keys)
                .map_err(map_bearer_token_error)
        }
        other => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown bearer token scope '{other}'") })),
        )),
    }
}

/// Metadata for one dashboard-exposed setting.
#[derive(Serialize)]
pub(crate) struct DashboardSetting {
    name: String,
    pub(crate) value: String,
    default_value: String,
    description: String,
    kind: String,
    hot_reload: bool,
    /// True when a secret value is configured but withheld from the response.
    set: bool,
    /// True when this dashboard will refuse to change the setting because it
    /// is security-sensitive and no PIN protects the dashboard. The Settings
    /// screen shows such a field disabled, with the way to unlock it.
    locked: bool,
}

/// The setting that holds the dashboard PIN.
const DASHBOARD_PIN_SETTING: &str = "MENTISDB_DASHBOARD_PIN";

/// A per-setting value check: `fn(name, value)`, `Err` carrying the reason.
pub(crate) type ValueCheck = fn(&str, &str) -> Result<(), String>;

/// How a value of a [`SettingSpec`] is edited on the Settings screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingKind {
    /// Free text (paths, hosts, enum names, comma-separated lists).
    Text,
    /// A number, integer or decimal (the input accepts any step).
    Number,
    /// `true`/`false`; the daemon also accepts `1`, `0`, `yes`, `on`.
    Boolean,
}

impl SettingKind {
    /// The wire name the dashboard page switches on (`string`, `number`, `boolean`).
    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
        }
    }
}

/// One daemon environment variable as the Settings screen shows and edits it.
///
/// [`DAEMON_SETTINGS`] holds one of these per `MENTISDB_*` variable the daemon
/// reads. It is the single list behind `GET /dashboard/api/settings` (what the
/// screen shows), `POST /dashboard/api/settings` (which names it accepts, and
/// whether a change needs a restart), so the three cannot drift apart. The
/// `settings_catalog_covers_every_env_var_the_crate_reads` test fails when code
/// starts reading a `MENTISDB_*` variable that is neither listed here nor in
/// [`CLIENT_ONLY_ENV_VARS`].
#[derive(Debug)]
pub(crate) struct SettingSpec {
    /// Environment variable name, always `MENTISDB_*`.
    pub(crate) name: &'static str,
    /// Older names the daemon still reads when `name` is unset, in order.
    pub(crate) aliases: &'static [&'static str],
    /// The value the daemon uses when the variable is unset, as the operator
    /// would type it. Empty when "unset" itself is the default (a feature off,
    /// or a value derived from another setting, as the description says).
    pub(crate) default_value: &'static str,
    /// What the setting controls, written for an operator.
    pub(crate) description: &'static str,
    pub(crate) kind: SettingKind,
    /// `true` only when the running daemon picks up a new value without a
    /// restart: the variable is read again on each use (or applied by
    /// `api_update_settings`). Anything read once at startup, when a chain is
    /// opened, or cached for the life of the process is `false`.
    pub(crate) hot_reload: bool,
    /// The value is a secret: it is never sent to the browser, only whether
    /// one is set.
    pub(crate) secret: bool,
    /// Changing this setting widens what the daemon exposes or loosens how it
    /// authenticates (who may reach the dashboard, which hosts it answers to,
    /// where webhooks may connect, which keys and files it trusts). A
    /// dashboard with no PIN refuses to change it, because with no PIN every
    /// visitor is anonymous: see [`locked_security_settings`]. The PIN itself
    /// is not marked: a PIN-less dashboard can still save the first one, but
    /// only for a [`LocalVisitor`].
    pub(crate) security_sensitive: bool,
    /// Extra check, `fn(name, value)`, run on a non-empty proposed value after the kind check,
    /// for settings whose startup code refuses or misreads some values (a
    /// port, a body limit, a CIDR list). It reuses the startup parser, so the
    /// screen cannot save what the next start would reject. `Err` carries the
    /// reason, shown to the operator.
    pub(crate) validate: Option<ValueCheck>,
}

impl SettingSpec {
    /// A setting with no aliases that is not a secret.
    const fn new(
        name: &'static str,
        default_value: &'static str,
        kind: SettingKind,
        hot_reload: bool,
        description: &'static str,
    ) -> Self {
        Self {
            name,
            aliases: &[],
            default_value,
            description,
            kind,
            hot_reload,
            secret: false,
            security_sensitive: false,
            validate: None,
        }
    }

    /// The value the daemon would read now: `name`, then each alias.
    fn current_value(&self) -> Option<String> {
        std::iter::once(self.name)
            .chain(self.aliases.iter().copied())
            .find_map(|key| std::env::var(key).ok())
    }

    /// The row sent to the Settings screen. A secret's value is withheld and
    /// only `set` says whether one is configured. `pin_configured` says
    /// whether the dashboard has a PIN; without one, a security-sensitive
    /// setting is reported `locked`.
    ///
    /// `pin_configured` says whether the dashboard has a PIN, `local_visitor`
    /// whether the request comes from the daemon's own machine; together they
    /// decide `locked`.
    pub(crate) fn to_dashboard_setting(
        &self,
        pin_configured: bool,
        local_visitor: bool,
    ) -> DashboardSetting {
        let current = self.current_value();
        let set = self.secret && current.as_deref().is_some_and(|v| !v.is_empty());
        DashboardSetting {
            name: self.name.to_string(),
            value: if self.secret {
                String::new()
            } else {
                current.unwrap_or_default()
            },
            default_value: self.default_value.to_string(),
            description: self.description.to_string(),
            kind: self.kind.as_str().to_string(),
            hot_reload: self.hot_reload,
            set,
            locked: !pin_configured
                && (self.security_sensitive
                    || (self.name == DASHBOARD_PIN_SETTING && !local_visitor)),
        }
    }
}

use SettingKind::{Boolean, Number, Text};

/// Every `MENTISDB_*` variable the daemon reads, in the order the Settings
/// screen lists them. See [`SettingSpec`] for what each field means and how
/// the list is kept complete.
pub(crate) const DAEMON_SETTINGS: &[SettingSpec] = &[
    // ── Storage ────────────────────────────────────────────────────────────
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_DIR", "~/.cloudllm/mentisdb", Text, false,
        "Directory where chain files and registry are stored.")
    },
    SettingSpec {
        aliases: &["MENTISDB_DEFAULT_KEY"],
        ..SettingSpec::new("MENTISDB_DEFAULT_CHAIN_KEY", "borganism-brain", Text, false,
            "Default chain key when none is specified. The older name MENTISDB_DEFAULT_KEY is still read when this is unset.")
    },
    SettingSpec {
        validate: Some(validate_storage_adapter),
        ..SettingSpec::new("MENTISDB_STORAGE_ADAPTER", "binary", Text, false,
            "Storage adapter: binary or jsonl.")
    },
    SettingSpec::new("MENTISDB_AUTO_FLUSH", "true", Boolean, true,
        "Flush immediately on each append (true) or use buffered writes (false)."),
    SettingSpec {
        validate: Some(validate_u64),
        ..SettingSpec::new("MENTISDB_GROUP_COMMIT_MS", "2", Number, false,
            "Group-commit window in milliseconds for the binary writer. A lone append never waits; 0 disables batching.")
    },
    SettingSpec::new("MENTISDB_FSYNC", "false", Boolean, false,
        "fsync the chain file after every group commit, for power-loss durability. Off by default because it slows appends several times over."),
    SettingSpec {
        validate: Some(validate_u64),
        ..SettingSpec::new("MENTISDB_MIGRATION_CONCURRENCY", "2", Number, false,
            "How many chains the background migration manager rewrites at once.")
    },
    SettingSpec {
        validate: Some(validate_u64),
        ..SettingSpec::new("MENTISDB_MIGRATION_BACKUP_RETENTION_DAYS", "14", Number, false,
            "Days to keep the original of a migrated chain under migrations/backup/. 0 keeps backups forever.")
    },
    // ── Logging ────────────────────────────────────────────────────────────
    SettingSpec::new("MENTISDB_VERBOSE", "true", Boolean, false,
        "Enable verbose logging."),
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_LOG_FILE", "", Text, false,
        "Path to log file (optional).")
    },
    // ── Network ────────────────────────────────────────────────────────────
    SettingSpec {
        security_sensitive: true,
        validate: Some(validate_bind_host),
        ..SettingSpec::new("MENTISDB_BIND_HOST", "127.0.0.1", Text, false,
            "Host address to bind servers to.")
    },
    SettingSpec {
        validate: Some(validate_port),
        ..SettingSpec::new("MENTISDB_MCP_PORT", "9471", Number, false,
            "Port for the MCP server.")
    },
    SettingSpec {
        validate: Some(validate_port),
        ..SettingSpec::new("MENTISDB_REST_PORT", "9472", Number, false,
            "Port for the REST server.")
    },
    SettingSpec {
        validate: Some(validate_port),
        ..SettingSpec::new("MENTISDB_HTTPS_MCP_PORT", "9473", Number, false,
            "Port for the HTTPS MCP server (0 to disable).")
    },
    SettingSpec {
        validate: Some(validate_port),
        ..SettingSpec::new("MENTISDB_HTTPS_REST_PORT", "9474", Number, false,
            "Port for the HTTPS REST server (0 to disable).")
    },
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_TLS_CERT", "~/.cloudllm/mentisdb/tls/cert.pem", Text, false,
        "Path to TLS certificate.")
    },
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_TLS_KEY", "~/.cloudllm/mentisdb/tls/key.pem", Text, false,
        "Path to TLS private key.")
    },
    SettingSpec {
        validate: Some(validate_body_limit),
        ..SettingSpec::new("MENTISDB_MAX_BODY_BYTES", "67108864", Number, false,
            "Largest request body accepted, in bytes (64 MiB). Allowed range 1 MiB to 1 GiB.")
    },
    SettingSpec {
        validate: Some(validate_body_limit),
        ..SettingSpec::new("MENTISDB_MAX_INFLIGHT_BODY_BYTES", "", Number, false,
            "Body bytes all large (import) requests in flight may hold together. Unset means four times MENTISDB_MAX_BODY_BYTES; over it a request gets 503 with Retry-After.")
    },
    SettingSpec {
        validate: Some(validate_body_limit),
        ..SettingSpec::new("MENTISDB_BODY_IDLE_TIMEOUT_SECS", "30", Number, false,
            "Seconds a request body may stall without sending a byte before the request is dropped (1 to 3600).")
    },
    SettingSpec {
        validate: Some(validate_body_limit),
        ..SettingSpec::new("MENTISDB_MIN_BODY_BYTES_PER_SEC", "65536", Number, false,
            "Slowest average upload rate allowed for a request body, in bytes per second; 0 switches the rule off.")
    },
    SettingSpec {
        validate: Some(validate_body_limit),
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_MAX_CONNECTIONS_PER_PEER", "256", Number, false,
            "Connections one remote address (IPv6 /64) may hold open across all listeners; 0 switches the cap off. Loopback, and so a reverse proxy on this host, is never capped.")
    },
    // ── Dashboard and access ───────────────────────────────────────────────
    SettingSpec {
        validate: Some(validate_port),
        ..SettingSpec::new("MENTISDB_DASHBOARD_PORT", "9475", Number, false,
            "Port for the web dashboard (0 to disable).")
    },
    SettingSpec {
        secret: true,
        validate: Some(validate_pin),
        ..SettingSpec::new("MENTISDB_DASHBOARD_PIN", "", Text, false,
            "Optional PIN to protect dashboard access. Leave blank to keep the current value.")
    },
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_DASHBOARD_ALLOWED_HOSTS", "", Text, false,
        "Extra comma-separated hostnames or IPs accepted in the Host header (e.g. a reverse proxy or public DNS name). localhost and the bind address are always accepted.")
    },
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new(MENTISDB_BEARER_TOKEN_ACCESS_ENV, "false", Boolean, true,
        "Require bearer tokens for MCP HTTP and HTTPS access.")
    },
    SettingSpec {
        security_sensitive: true,
        validate: Some(validate_webhook_cidrs),
        ..SettingSpec::new("MENTISDB_WEBHOOK_ALLOWED_CIDRS", "", Text, false,
            "Comma-separated CIDR ranges webhooks may target even though they are internal (private, loopback, link-local). Unset blocks them all. Nothing broader than /8 is accepted.")
    },
    // ── Memory quality ─────────────────────────────────────────────────────
    SettingSpec {
        validate: Some(validate_unit_interval),
        ..SettingSpec::new("MENTISDB_DEDUP_THRESHOLD", "", Number, false,
            "Auto-dedup on append: a new thought whose word overlap (Jaccard) with a recent one reaches this value (0.0 to 1.0) automatically Supersedes it. Unset means off; 0.85 is recommended for long-lived chains.")
    },
    SettingSpec {
        validate: Some(validate_usize),
        ..SettingSpec::new("MENTISDB_DEDUP_SCAN_WINDOW", "64", Number, false,
            "How many recent thoughts auto-dedup compares a new thought against.")
    },
    SettingSpec {
        validate: Some(validate_unit_interval),
        ..SettingSpec::new("MENTISDB_AUTO_EDGE_THRESHOLD", "0.85", Number, false,
            "Vector similarity (0.0 to 1.0) at or above which an appended thought is linked to an earlier one by an implicit edge. Applies to chains opened after a restart.")
    },
    SettingSpec {
        validate: Some(validate_usize),
        ..SettingSpec::new("MENTISDB_AUTO_EDGE_K", "5", Number, false,
            "Most implicit edges added per appended thought.")
    },
    // ── Search ─────────────────────────────────────────────────────────────
    SettingSpec {
        validate: Some(validate_embeddings),
        ..SettingSpec::new("MENTISDB_EMBEDDINGS", "", Text, false,
            "Embeddings for managed vector sidecars: off (lexical and graph only), local-text (built-in, never loads ONNX) or fastembed. Unset means fastembed when compiled in, local-text otherwise.")
    },
    SettingSpec {
        validate: Some(validate_vector_fusion),
        ..SettingSpec::new("MENTISDB_VECTOR_FUSION", "relative", Text, true,
            "How vector similarity is blended with the lexical score: relative (keeps the vector channel for paraphrased questions) or absolute (the older raw-BM25 decay).")
    },
    SettingSpec {
        validate: Some(validate_collapse_duplicates),
        ..SettingSpec::new("MENTISDB_COLLAPSE_DUPLICATES", "0.9", Text, true,
            "Collapse exact and near-duplicate search hits at this Jaccard threshold (0 to 1), or off. Requests can override it.")
    },
    SettingSpec {
        validate: Some(validate_df_scope),
        ..SettingSpec::new("MENTISDB_DF_SCOPE", "global", Text, false,
            "How the lexical stop-word gate counts a term's document frequency: global (any field) or field (each field's own count). Experimental.")
    },
    SettingSpec {
        validate: Some(validate_positive_usize),
        ..SettingSpec::new("MENTISDB_HNSW_THRESHOLD", "50000", Number, true,
            "Minimum number of vectors before the HNSW approximate backend is selected.")
    },
    SettingSpec {
        validate: Some(validate_positive_usize),
        ..SettingSpec::new("MENTISDB_HNSW_EF_CONSTRUCTION", "400", Number, true,
            "Search width during HNSW graph construction (higher = better recall, slower build).")
    },
    SettingSpec {
        validate: Some(validate_positive_usize),
        ..SettingSpec::new("MENTISDB_HNSW_EF_SEARCH", "128", Number, false,
            "Search width during HNSW queries (higher = better recall, slower search). Read once, on the first HNSW query after a start.")
    },
    SettingSpec::new("MENTISDB_HNSW_BACKGROUND_BUILD", "true", Boolean, true,
        "Build large HNSW graphs in a background thread so the daemon stays responsive."),
    // ── Updates and sounds ─────────────────────────────────────────────────
    SettingSpec::new("MENTISDB_UPDATE_CHECK", "true", Boolean, false,
        "Enable background GitHub release checks."),
    SettingSpec {
        security_sensitive: true,
        ..SettingSpec::new("MENTISDB_UPDATE_REPO", "MentisWare/mentisdb", Text, false,
        "GitHub repository for update checks.")
    },
    SettingSpec::new("MENTISDB_STARTUP_SOUND", "true", Boolean, false,
        "Play a sound on daemon startup."),
    SettingSpec::new("MENTISDB_THOUGHT_SOUNDS", "false", Boolean, false,
        "Play sounds on thought append and read."),
];

/// `MENTISDB_*` variables the crate reads that are not daemon settings, with
/// why each stays off the Settings screen. They belong to the `mentisdb` CLI
/// acting as a client of some daemon, or are an alias listed on a
/// [`SettingSpec`].
// Only the library's parity tests read this list; it also documents why
// these variables are not on the Settings screen.
#[allow(dead_code)]
pub(crate) const CLIENT_ONLY_ENV_VARS: &[(&str, &str)] = &[
    (
        "MENTISDB_BEARER_TOKEN",
        "the token the CLI sends to a daemon, not one the daemon checks",
    ),
    ("MENTISDB_KEY_DIR", "where the CLI keeps agent signing keys"),
    (
        "MENTISDB_READ_KEY_FILE",
        "seed file a client signs read requests with",
    ),
    (
        "MENTISDB_READ_AGENT_ID",
        "agent a client signs read requests as",
    ),
    (
        "MENTISDB_READ_KEY_ID",
        "key id a client signs read requests with",
    ),
    (
        "MENTISDB_DEFAULT_KEY",
        "older alias of MENTISDB_DEFAULT_CHAIN_KEY",
    ),
];

/// The catalog entry for `name`, if the Settings screen manages it.
pub(crate) fn setting_spec(name: &str) -> Option<&'static SettingSpec> {
    DAEMON_SETTINGS.iter().find(|spec| spec.name == name)
}

/// `GET /dashboard/api/settings`
///
/// Returns every daemon setting in [`DAEMON_SETTINGS`] with its current
/// value, default, kind, description and whether a change applies without a
/// restart. Secret values are withheld.
async fn api_settings(
    State(state): State<DashboardState>,
    LocalVisitor(local): LocalVisitor,
) -> Result<Json<Vec<DashboardSetting>>, (StatusCode, Json<Value>)> {
    let pin_configured = state.dashboard_pin.is_some();
    Ok(Json(
        DAEMON_SETTINGS
            .iter()
            .map(|spec| spec.to_dashboard_setting(pin_configured, local))
            .collect(),
    ))
}

/// Request body for updating settings.
#[derive(Deserialize)]
struct SettingsUpdateRequest {
    settings: HashMap<String, String>,
}

/// Response body for updating settings.
#[derive(Serialize)]
struct SettingsUpdateResponse {
    success: bool,
    message: String,
    restart_required: bool,
}

/// Response body for restarting the daemon from the dashboard.
#[derive(Serialize)]
struct RestartDaemonResponse {
    success: bool,
    message: String,
}

/// A TCP port as the daemon parses it (`u16`; `0` switches the HTTPS and
/// dashboard listeners off).
fn validate_port(_name: &str, value: &str) -> Result<(), String> {
    value
        .parse::<u16>()
        .map(|_| ())
        .map_err(|_| format!("{value:?} is not a port number (0 to 65535)"))
}

/// A dashboard PIN the daemon reads back exactly as typed.
///
/// Startup trims `MENTISDB_DASHBOARD_PIN` and treats an empty result as "no
/// PIN", so a blank PIN would restart as an open dashboard and one with
/// leading or trailing whitespace would load as a different PIN than the
/// operator typed. Both are refused (inner spaces are fine), and so is a PIN
/// shorter than [`pin_guard::MIN_PIN_CHARS`]. A shorter one that is already
/// configured keeps working. An empty value never reaches this check: it means
/// "unchanged".
fn validate_pin(_name: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err("a PIN made only of whitespace would leave the dashboard open after a restart".into())
    } else if value.trim() != value {
        Err(
            "a PIN must not start or end with whitespace: the daemon trims it when it starts"
                .into(),
        )
    } else if value.chars().count() < pin_guard::MIN_PIN_CHARS {
        Err(format!(
            "a PIN needs at least {} characters ({} or more is much safer)",
            pin_guard::MIN_PIN_CHARS,
            pin_guard::STRONG_PIN_CHARS
        ))
    } else {
        Ok(())
    }
}

/// A body limit, checked by the parser the daemon runs at startup.
fn validate_body_limit(name: &str, value: &str) -> Result<(), String> {
    mentisdb::server::validate_body_limit_value(name, value)
}

/// A whole number that fits `T`, the way the daemon's `str::parse::<T>()`
/// reads it: no sign on an unsigned type, no fraction, no exponent, no blanks.
fn parse_whole<T: std::str::FromStr>(value: &str) -> Result<T, String> {
    value
        .parse::<T>()
        .map_err(|_| format!("{value:?} is not a whole number (no fraction, sign or exponent)"))
}

/// A whole number of at least 0 that startup reads as `usize` (the auto-dedup
/// scan window, the auto-edge fan-out). Anything else falls back to the
/// default there, silently.
fn validate_usize(_name: &str, value: &str) -> Result<(), String> {
    parse_whole::<usize>(value).map(|_| ())
}

/// A whole number of at least 0 that startup reads as `u64` (the group-commit
/// window, the migration concurrency and retention).
fn validate_u64(_name: &str, value: &str) -> Result<(), String> {
    parse_whole::<u64>(value).map(|_| ())
}

/// A whole number of at least 1: the HNSW tuning variables are read as
/// `usize` and a `0` is discarded for the default.
fn validate_positive_usize(_name: &str, value: &str) -> Result<(), String> {
    match parse_whole::<usize>(value)? {
        0 => Err("must be at least 1 (0 is ignored and the default used)".to_string()),
        _ => Ok(()),
    }
}

/// A similarity threshold: a finite number from 0.0 to 1.0 inclusive. Startup
/// reads it as `f32`; the auto-dedup reader discards a value outside the
/// range and the implicit-edge reader would accept one that never (or
/// always) matches, which the Settings screen documents as 0.0 to 1.0.
fn validate_unit_interval(_name: &str, value: &str) -> Result<(), String> {
    match value.parse::<f32>() {
        Ok(t) if (0.0..=1.0).contains(&t) => Ok(()),
        _ => Err(format!("{value:?} is not a number from 0.0 to 1.0")),
    }
}

/// An IP address, as `MENTISDB_BIND_HOST` is parsed when the listeners are
/// built. A DNS name or `host:port` does not parse there and the daemon binds
/// loopback instead, so it is refused here.
fn validate_bind_host(_name: &str, value: &str) -> Result<(), String> {
    value.parse::<std::net::IpAddr>().map(|_| ()).map_err(|_| {
        format!("{value:?} is not an IP address (a DNS name is not accepted; use 0.0.0.0 for every interface)")
    })
}

/// `MENTISDB_STORAGE_ADAPTER`: `binary` or `jsonl`.
fn validate_storage_adapter(_name: &str, value: &str) -> Result<(), String> {
    value
        .parse::<mentisdb::StorageAdapterKind>()
        .map(|_| ())
        .map_err(|_| format!("{value:?} is not a storage adapter (binary or jsonl)"))
}

/// `MENTISDB_VECTOR_FUSION`: `relative` or `absolute`.
fn validate_vector_fusion(_name: &str, value: &str) -> Result<(), String> {
    value
        .parse::<mentisdb::VectorFusion>()
        .map(|_| ())
        .map_err(|_| format!("{value:?} is not a fusion mode (relative or absolute)"))
}

/// `MENTISDB_DF_SCOPE`: `global` or `field`.
fn validate_df_scope(_name: &str, value: &str) -> Result<(), String> {
    value
        .parse::<mentisdb::search::lexical::DfScope>()
        .map(|_| ())
        .map_err(|_| format!("{value:?} is not a document-frequency scope (global or field)"))
}

/// `MENTISDB_EMBEDDINGS`: the modes [`mentisdb::EmbeddingsMode`] parses.
fn validate_embeddings(_name: &str, value: &str) -> Result<(), String> {
    value
        .parse::<mentisdb::EmbeddingsMode>()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// `MENTISDB_COLLAPSE_DUPLICATES`: `off` (also `false`, `none`, `0`) or a
/// threshold above 0.0 and up to 1.0; the reader replaces anything else with
/// its default.
fn validate_collapse_duplicates(_name: &str, value: &str) -> Result<(), String> {
    if matches!(value.trim(), "off" | "false" | "0" | "none") {
        return Ok(());
    }
    match value.trim().parse::<f32>() {
        Ok(t) if t > 0.0 && t <= 1.0 => Ok(()),
        _ => Err(format!(
            "{value:?} is not off or a number above 0 and up to 1"
        )),
    }
}

/// A webhook CIDR allow-list, checked by the parser the daemon runs at startup.
fn validate_webhook_cidrs(_name: &str, value: &str) -> Result<(), String> {
    mentisdb::webhooks::WebhookUrlPolicy::from_allowed_cidrs(value)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Check `value` against the setting's kind: a number must parse as a finite
/// number, a boolean must be one of the spellings the daemon reads.
fn validate_kind(kind: SettingKind, value: &str) -> Result<(), String> {
    match kind {
        SettingKind::Text => Ok(()),
        SettingKind::Number => value
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|_| ())
            .ok_or_else(|| format!("{value:?} is not a number")),
        SettingKind::Boolean => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "true" | "false" | "1" | "0" | "yes" | "no" | "on" | "off"
        )
        .then_some(())
        .ok_or_else(|| format!("{value:?} is not true or false")),
    }
}

/// Validate one proposed setting without changing anything: the name is in
/// [`DAEMON_SETTINGS`], the value holds no newline (which would allow `.env`
/// injection) and no NUL byte (which panics `std::env::set_var`), and a
/// non-empty value fits the setting's kind and its own check. An empty value
/// is always acceptable: it means "unset".
///
/// # Errors
///
/// A message naming the setting and what is wrong.
pub(crate) fn validate_setting(name: &str, value: &str) -> Result<(), String> {
    let Some(spec) = setting_spec(name) else {
        return Err(format!(
            "Unknown setting '{name}'. Allowed settings are limited to MENTISDB_* variables."
        ));
    };
    if value.contains('\n') || value.contains('\r') {
        return Err(format!(
            "Setting value for '{name}' contains a newline, which is not allowed."
        ));
    }
    if value.contains('\0') {
        return Err(format!(
            "Setting value for '{name}' contains a NUL byte, which is not allowed."
        ));
    }
    if value.is_empty() {
        return Ok(());
    }
    let checks = validate_kind(spec.kind, value).and_then(|()| match spec.validate {
        Some(check) => check(name, value),
        None => Ok(()),
    });
    checks.map_err(|reason| format!("Invalid value for '{name}': {reason}."))
}

/// Map a failed `.env` update to an HTTP error: a name or value the file
/// cannot hold is the caller's (400), an existing file that does not parse needs
/// the operator's hand (422), anything else is the server's (500).
fn env_file_error(error: mentisdb::paths::EnvFileError) -> (StatusCode, Json<Value>) {
    use mentisdb::paths::EnvFileError;
    let status = match error {
        EnvFileError::InvalidName(_) | EnvFileError::InvalidValue { .. } => StatusCode::BAD_REQUEST,
        EnvFileError::Parse { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(json!({ "error": "Settings not saved", "message": error.to_string() })),
    )
}

/// What the TUI environment table may show for `name` when it is set to `value`:
/// the value itself, except for a secret (see [`SettingSpec::secret`]), which
/// is replaced by `<hidden>` so a PIN saved from the dashboard never lands on
/// the operator's terminal, in a screen share or in a scrollback.
// Called only from the `cfg(not(test))` TUI push in `api_update_settings`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn tui_display_value<'a>(name: &str, value: &'a str) -> &'a str {
    if setting_spec(name).is_some_and(|spec| spec.secret) {
        "<hidden>"
    } else if value.is_empty() {
        "<unset>"
    } else {
        value
    }
}

/// What the TUI environment table holds for `name` after it was saved as
/// `value`: `None`, unset, for an empty value, and otherwise
/// [`tui_display_value`].
// Called only from the `cfg(not(test))` TUI push in `api_update_settings`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn tui_env_value(name: &str, value: &str) -> Option<String> {
    (!value.is_empty()).then(|| tui_display_value(name, value).to_string())
}

/// The security-sensitive settings among `names`, sorted and without
/// duplicates (see [`SettingSpec::security_sensitive`]). Unknown names are
/// ignored here: validation reports them.
pub(crate) fn locked_security_settings<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Vec<&'static str> {
    names
        .into_iter()
        .filter_map(setting_spec)
        .filter(|spec| spec.security_sensitive)
        .map(|spec| spec.name)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Gate for changing security-sensitive settings: refuses the whole request
/// with 403 when it names any of them and the dashboard has no PIN.
///
/// With a PIN configured, [`pin_auth_middleware`] has already admitted only a
/// signed-in operator (session cookie or PIN bearer) before any handler runs,
/// so `dashboard_pin.is_some()` here means "this caller is that operator".
/// With none, every visitor is anonymous, and rewriting the webhook allow-list
/// or the Host allow-list (the DNS-rebinding guard) would hand the daemon to
/// whoever can reach the port. Settings that are not security-sensitive are
/// never refused here; the first PIN has its own gate,
/// [`require_local_visitor_for_first_pin`].
fn require_pin_for_security_settings<'a>(
    state: &DashboardState,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<(), (StatusCode, Json<Value>)> {
    if state.dashboard_pin.is_some() {
        return Ok(());
    }
    let locked = locked_security_settings(names);
    if locked.is_empty() {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "Security settings locked",
            "message": format!(
                "{} can only be changed on a dashboard protected by a PIN. Set MENTISDB_DASHBOARD_PIN (it can be saved here, from the daemon's own machine) and restart, then sign in, or edit {} by hand. Nothing was saved.",
                locked.join(", "),
                state.mentisdb_dir.join(".env").display()
            ),
            "locked": locked,
        })),
    ))
}

/// Gate for the first PIN: with none configured, whoever chooses it becomes
/// the operator after the next restart, so only a visitor on the daemon's own
/// machine may. An empty value means "unchanged" and passes.
fn require_local_visitor_for_first_pin(
    state: &DashboardState,
    settings: &HashMap<String, String>,
    local_visitor: bool,
) -> Result<(), (StatusCode, Json<Value>)> {
    let sets_pin = settings
        .get(DASHBOARD_PIN_SETTING)
        .is_some_and(|value| !value.is_empty());
    if state.dashboard_pin.is_some() || local_visitor || !sets_pin {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "First PIN locked",
            "message": format!(
                "The first dashboard PIN can only be set from the machine the daemon runs on. Open the dashboard there at localhost, or set {DASHBOARD_PIN_SETTING} in the daemon's environment or its .env file, and restart. Nothing was saved."
            ),
            "locked": [DASHBOARD_PIN_SETTING],
        })),
    ))
}

/// `POST /dashboard/api/settings`
///
/// Without a PIN, saving the first one is refused with 403 unless the request
/// comes from the daemon's own machine ([`LocalVisitor`]). Settings marked [`SettingSpec::security_sensitive`] are refused with 403
/// (the whole request, nothing saved) unless the dashboard has a PIN.
///
/// Accepts changed setting values, updates the environment, hot-reloads
/// applicable fields in DashboardState, and persists the changes to a
/// `.env` file in the mentisdb directory.
async fn api_update_settings(
    State(state): State<DashboardState>,
    LocalVisitor(local): LocalVisitor,
    Json(body): Json<SettingsUpdateRequest>,
) -> Result<Json<SettingsUpdateResponse>, (StatusCode, Json<Value>)> {
    require_pin_for_admin(&state)?;
    require_pin_for_security_settings(&state, body.settings.keys().map(String::as_str))?;
    require_local_visitor_for_first_pin(&state, &body.settings, local)?;

    // Validate every entry before touching the file or the process, and report
    // all problems at once, in name order.
    let problems: Vec<String> = body
        .settings
        .iter()
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .filter_map(|(name, value)| validate_setting(name, value).err())
        .collect();
    if !problems.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid setting", "message": problems.join(" ") })),
        ));
    }

    // The PIN is never returned by GET /settings, so a blank value means
    // "unchanged" and must not wipe the configured PIN. For every other
    // setting a blank value means "unset": the variable and its `.env` line
    // go. A blank is always sent to the file, even when the variable is
    // already unset, so a stray `NAME=` line an older release wrote is
    // cleaned up too.
    let requested: Vec<(&String, &String)> = body
        .settings
        .iter()
        .filter(|(name, value)| !(*name == "MENTISDB_DASHBOARD_PIN" && value.is_empty()))
        .collect();
    let changed: Vec<(&String, &String)> = requested
        .iter()
        .copied()
        .filter(|(name, value)| std::env::var(name).unwrap_or_default() != **value)
        .collect();

    // Persist first: when the file cannot be updated the request fails and
    // the running daemon still matches what is on disk.
    let edits: Vec<(&str, Option<&str>)> = requested
        .iter()
        .filter(|(name, value)| value.is_empty() || changed.iter().any(|(n, _)| n == name))
        .map(|(name, value)| {
            (
                name.as_str(),
                Some(value.as_str()).filter(|v| !v.is_empty()),
            )
        })
        .collect();
    if !edits.is_empty() {
        mentisdb::paths::update_env_file(&state.mentisdb_dir.join(".env"), &edits)
            .map_err(env_file_error)?;
    }

    let mut restart_required = false;
    let mut updated = Vec::new();
    for (name, value) in changed {
        if value.is_empty() {
            std::env::remove_var(name);
        } else {
            std::env::set_var(name, value);
        }
        updated.push(name.clone());

        // What the daemon now uses: the value, or the default once unset.
        let spec = setting_spec(name);
        let effective = if value.is_empty() {
            spec.map_or("", |spec| spec.default_value)
        } else {
            value.as_str()
        };

        // Hot-reload applicable fields in DashboardState
        match name.as_str() {
            "MENTISDB_AUTO_FLUSH" => {
                let new_bool = matches!(
                    effective.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                );
                state
                    .chain_settings
                    .auto_flush
                    .store(new_bool, Ordering::Relaxed);
            }
            MENTISDB_BEARER_TOKEN_ACCESS_ENV => {
                state
                    .bearer_token_access
                    .store(parse_bearer_token_access(effective), Ordering::Relaxed);
            }
            // Every other hot-reload setting is read from the environment on
            // each use, so the environment change above is all it needs.
            _ if spec.is_some_and(|spec| spec.hot_reload) => {}
            _ => {
                restart_required = true;
            }
        }
    }

    // Push updated values back to the TUI environment table if it is active
    #[cfg(not(test))]
    {
        if !updated.is_empty() {
            if let Some(ref tui) = state.tui_state {
                if let Ok(mut tui_guard) = tui.lock() {
                    for name in &updated {
                        let value = body.settings.get(name).map_or("", String::as_str);
                        tui_guard.set_env(name, tui_env_value(name, value));
                    }
                }
            }
        }
    }

    let message = if restart_required {
        "Some changes require a daemon restart to take effect.".to_string()
    } else {
        "Settings saved.".to_string()
    };

    Ok(Json(SettingsUpdateResponse {
        success: true,
        message,
        restart_required,
    }))
}

/// `POST /dashboard/api/restart`
///
/// Schedules a process restart after the HTTP response has been sent. The
/// restarted process uses the same executable and command-line arguments; any
/// `.env` changes saved by the settings API are picked up during the next
/// startup path just like a manual daemon restart.
async fn api_restart_daemon(
    State(state): State<DashboardState>,
) -> Result<Json<RestartDaemonResponse>, (StatusCode, Json<Value>)> {
    require_pin_for_admin(&state)?;
    schedule_daemon_restart();
    Ok(Json(RestartDaemonResponse {
        success: true,
        message: "Restart scheduled. The dashboard will reconnect after the daemon comes back."
            .to_string(),
    }))
}

#[cfg(test)]
fn schedule_daemon_restart() {
    // Integration tests assert that the route is wired without replacing the
    // test runner process.
}

#[cfg(not(test))]
fn schedule_daemon_restart() {
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        let exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                eprintln!("dashboard restart failed: cannot resolve current executable: {error}");
                return;
            }
        };
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let error = std::process::Command::new(&exe).args(&args).exec();
            eprintln!("dashboard restart failed: exec {:?} returned: {error}", exe);
        }

        #[cfg(not(unix))]
        {
            match std::process::Command::new(&exe).args(&args).spawn() {
                Ok(_) => std::process::exit(0),
                Err(error) => {
                    eprintln!(
                        "dashboard restart failed: spawn {:?} returned: {error}",
                        exe
                    );
                }
            }
        }
    });
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Format a byte count as human-readable units (B, KB, MB, GB, TB, PB).
fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    match unit_idx {
        0 => format!("{:.0} {}", size, UNITS[unit_idx]),
        1 => format!("{:.0} {}", size.ceil(), UNITS[unit_idx]),
        _ => format!("{:.1} {}", size, UNITS[unit_idx]),
    }
}

/// Compute Jaccard similarity between a pre-built character set for the source
/// string and the character set derived from `target`.
///
/// Returns a value in `[0.0, 1.0]` where `1.0` means identical character sets
/// and `0.0` means disjoint sets.
fn jaccard_char_similarity(src_chars: &std::collections::HashSet<char>, target: &str) -> f64 {
    let tgt_chars: std::collections::HashSet<char> = target.chars().collect();
    let intersection = src_chars.intersection(&tgt_chars).count();
    let union = src_chars.union(&tgt_chars).count();
    if union == 0 {
        1.0
    } else {
        intersection as f64 / union as f64
    }
}

#![cfg(feature = "server")]
//! A short dashboard PIN cannot be guessed by patience: strangers get a fixed
//! number of wrong guesses, kept across restarts, while a browser that has
//! signed in before can always try the PIN.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use dashmap::DashMap;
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
use tokio::sync::RwLock;
use tower::util::ServiceExt;

#[path = "../src/dashboard.rs"]
mod dashboard_impl;

use dashboard_impl::pin_guard::{
    DEVICE_COOKIE, DEVICE_MAX_FAILURES, GUARD_FILE, MAX_DEVICES, STRANGER_BUDGET,
};
use dashboard_impl::RATE_LIMIT_MAX_ATTEMPTS;

/// The limiter is one per process, so the tests must not run side by side.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn new_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mentisdb_pin_guard_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn router(dir: &std::path::Path, pin: &str) -> axum::Router {
    dashboard_impl::dashboard_router(dashboard_impl::DashboardState {
        chains: Arc::new(DashMap::<String, Arc<RwLock<MentisDb>>>::new()),
        open_locks: Default::default(),
        skills: Arc::new(RwLock::new(SkillRegistry::open(dir).unwrap())),
        mentisdb_dir: dir.to_path_buf(),
        default_chain_key: "source".to_string(),
        dashboard_pin: Some(pin.to_string()),
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        default_storage_adapter: StorageAdapterKind::Binary,
        auto_flush: Arc::new(AtomicBool::new(true)),
        bearer_token_access: Arc::new(AtomicBool::new(false)),
    })
}

struct Reply {
    status: StatusCode,
    location: String,
    cookies: Vec<String>,
    body: String,
}

impl Reply {
    fn signed_in(&self) -> bool {
        self.status == StatusCode::SEE_OTHER && self.location == "/dashboard"
    }

    /// The device cookie as a browser would send it back.
    fn device(&self) -> String {
        let cookie = self
            .cookies
            .iter()
            .find(|c| c.starts_with(DEVICE_COOKIE))
            .expect("a device cookie");
        cookie.split(';').next().unwrap().to_string()
    }
}

async fn send(app: &axum::Router, mut req: Request<Body>, ip: [u8; 4]) -> Reply {
    let peer = std::net::SocketAddr::from((ip, 40000));
    req.extensions_mut().insert(ConnectInfo(peer));
    req.extensions_mut()
        .insert(dashboard_impl::ListenerTls(true));
    let response = app.clone().oneshot(req).await.unwrap();
    let text = |v: &axum::http::HeaderValue| v.to_str().unwrap().to_string();
    let headers = response.headers();
    let location = headers.get("location").map(text).unwrap_or_default();
    let cookies = headers.get_all("set-cookie").iter().map(text).collect();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    Reply {
        status,
        location,
        cookies,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

async fn login(app: &axum::Router, ip: [u8; 4], cookie: &str, pin: &str) -> Reply {
    let req = Request::builder()
        .method("POST")
        .uri("/dashboard/login")
        .header("host", "localhost:9475")
        .header("x-mentisdb-dashboard", "1")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("cookie", cookie)
        .body(Body::from(format!("pin={pin}")))
        .unwrap();
    send(app, req, ip).await
}

async fn bearer(app: &axum::Router, ip: [u8; 4], pin: &str) -> Reply {
    let req = Request::builder()
        .uri("/dashboard")
        .header("host", "localhost:9475")
        .header("authorization", format!("Bearer {pin}"))
        .body(Body::empty())
        .unwrap();
    send(app, req, ip).await
}

fn guard(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join(GUARD_FILE)).unwrap()).unwrap()
}

/// As if strangers had already failed `failures` times before a restart. Only
/// works before the first request, which is when the daemon reads the file.
fn earlier_failures(dir: &std::path::Path, failures: u32) {
    let state = format!("{{\"stranger_failures\":{failures},\"devices\":[]}}");
    std::fs::write(dir.join(GUARD_FILE), state).unwrap();
}

/// The heart of it: once strangers have spent the budget not even the right
/// PIN gets them in, on either path, while the owner's browser signs in from
/// any address with a four-digit PIN.
#[tokio::test]
async fn strangers_run_out_of_guesses_and_the_owner_does_not() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    earlier_failures(&dir, STRANGER_BUDGET - 1);
    let app = router(&dir, "4711");
    let first = login(&app, [10, 1, 0, 1], "", "4711").await;
    assert!(first.signed_in(), "a new device may sign in before that");
    let owner = first.device();

    let last = login(&app, [10, 1, 0, 2], "", "0000").await;
    assert_eq!(last.location, "/dashboard/login?error=1");
    assert_eq!(guard(&dir)["stranger_failures"], STRANGER_BUDGET);

    let refused = login(&app, [10, 1, 0, 3], "", "4711").await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.body.contains(GUARD_FILE), "{}", refused.body);
    assert!(refused.cookies.is_empty());
    let refused = bearer(&app, [10, 1, 0, 4], "4711").await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    let forged = format!("{DEVICE_COOKIE}=made-up");
    let refused = login(&app, [10, 1, 0, 5], &forged, "4711").await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);

    let again = login(&app, [10, 1, 0, 6], &owner, "4711").await;
    assert!(again.signed_in(), "the owner's browser still signs in");
    assert_eq!(again.device(), owner, "and keeps its cookie");
    let _ = std::fs::remove_dir_all(dir);
}

/// The budget is for short PINs only: with a long one strangers must not be
/// able to shut new devices out.
#[tokio::test]
async fn a_long_pin_has_no_lifetime_budget() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    earlier_failures(&dir, STRANGER_BUDGET);
    let app = router(&dir, "twelve-chars");
    assert!(login(&app, [10, 2, 0, 1], "", "twelve-chars")
        .await
        .signed_in());
    let _ = std::fs::remove_dir_all(dir);
}

/// Typing errors of somebody who then signs in are given back.
#[tokio::test]
async fn typing_errors_before_a_login_do_not_use_up_the_budget() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    let app = router(&dir, "4711");
    login(&app, [10, 3, 0, 9], "", "9999").await;
    for _ in 0..2 {
        login(&app, [10, 3, 0, 1], "", "4712").await;
    }
    assert_eq!(guard(&dir)["stranger_failures"], 3);
    assert!(login(&app, [10, 3, 0, 1], "", "4711").await.signed_in());
    assert_eq!(guard(&dir)["stranger_failures"], 1, "the stranger's stays");
    let _ = std::fs::remove_dir_all(dir);
}

/// A device has a rate limit of its own, and its cookie stops counting after
/// too many wrong PINs in a row, so a stolen one is no way around the budget.
#[tokio::test]
async fn a_device_is_limited_and_finally_forgotten() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    let app = router(&dir, "4711");
    let device = login(&app, [10, 4, 0, 1], "", "4711").await.device();
    for _ in 0..RATE_LIMIT_MAX_ATTEMPTS {
        login(&app, [10, 4, 0, 2], &device, "0000").await;
    }
    let waiting = login(&app, [10, 4, 0, 3], &device, "4711").await;
    assert_eq!(waiting.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(guard(&dir)["stranger_failures"], 0);
    assert_eq!(
        guard(&dir)["devices"][0]["failures"],
        RATE_LIMIT_MAX_ATTEMPTS
    );

    // The same device after a restart, one failure short of being forgotten.
    let restarted = new_dir();
    let mut state = guard(&dir);
    state["devices"][0]["token_sha256"] = {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(b"other-token");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        hex.into()
    };
    state["devices"][0]["failures"] = (DEVICE_MAX_FAILURES - 1).into();
    std::fs::write(restarted.join(GUARD_FILE), state.to_string()).unwrap();
    let app = router(&restarted, "4711");
    let other = format!("{DEVICE_COOKIE}=other-token");
    login(&app, [10, 4, 0, 4], &other, "0000").await;
    assert_eq!(guard(&restarted)["devices"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(restarted);
}

/// The file holds no cookie value and no PIN, only the owner can read it, and
/// the number of devices is bounded.
#[tokio::test]
async fn the_guard_file_is_private_and_bounded() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    let app = router(&dir, "4711");
    let mut device = String::new();
    for n in 0..=MAX_DEVICES {
        device = login(&app, [10, 5, 0, n as u8], "", "4711").await.device();
    }
    let text = std::fs::read_to_string(dir.join(GUARD_FILE)).unwrap();
    assert!(!text.contains(device.split_once('=').unwrap().1));
    assert!(!text.contains("\"4711\""));
    assert_eq!(
        guard(&dir)["devices"].as_array().unwrap().len(),
        MAX_DEVICES
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(GUARD_FILE)).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// New PINs need six characters.
#[test]
fn the_settings_screen_refuses_a_new_short_pin() {
    let check = |pin| dashboard_impl::validate_setting("MENTISDB_DASHBOARD_PIN", pin);
    assert!(check("4711").unwrap_err().contains("at least 6"));
    assert!(check("471147").is_ok());
}

/// A new PIN starts over: who knew the old one is a stranger again, with none
/// of a known device's extra guesses.
#[tokio::test]
async fn changing_the_pin_forgets_devices_and_guesses() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    let before = router(&dir, "4711");
    let old = login(&before, [10, 6, 0, 1], "", "4711").await.device();
    login(&before, [10, 6, 0, 2], "", "0000").await;
    assert_eq!(guard(&dir)["stranger_failures"], 1);

    let after = router(&dir, "8152");
    login(&after, [10, 6, 0, 3], &old, "4711").await;
    let state = guard(&dir);
    assert_eq!(state["devices"].as_array().unwrap().len(), 0);
    assert_eq!(state["stranger_failures"], 1, "that guess, not the old one");
    assert!(!state.to_string().contains("8152"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A damaged file must not hand out a new budget.
#[tokio::test]
async fn a_damaged_guard_file_keeps_strangers_out() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    std::fs::write(dir.join(GUARD_FILE), "").unwrap();
    let app = router(&dir, "4711");
    let refused = login(&app, [10, 7, 0, 1], "", "4711").await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(refused.body.contains(GUARD_FILE), "{}", refused.body);
    let _ = std::fs::remove_dir_all(dir);
}

/// The session cookie, as a browser would send it back.
fn session_cookie(reply: &Reply) -> String {
    reply
        .cookies
        .iter()
        .find(|c| c.starts_with("mentisdb_session="))
        .expect("a session cookie")
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Over HTTP/2 a browser may send each cookie in its own `Cookie` header, the
/// longer path first: `mentisdb_device` (Path=/dashboard) comes before
/// `mentisdb_session` (Path=/), and a cookie of another dashboard on the same
/// host (cookies ignore the port) can come first too. Every header counts, or a
/// correct PIN signs in and then bounces back to the login page.
#[tokio::test]
async fn a_session_in_a_later_cookie_header_still_signs_in() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let dir = new_dir();
    let app = router(&dir, "444444");
    let ip = [198, 51, 100, 7];
    let signed = login(&app, ip, "", "444444").await;
    assert!(signed.signed_in(), "the right PIN signs in");
    let session = session_cookie(&signed);
    let device = signed.device();

    for first in [device.as_str(), "mentischat_session=0123456789abcdef"] {
        let req = Request::builder()
            .uri("/dashboard")
            .header("host", "localhost:9475")
            .header("cookie", first)
            .header("cookie", session.as_str())
            .body(Body::empty())
            .unwrap();
        let page = send(&app, req, ip).await;
        assert_eq!(
            page.status,
            StatusCode::OK,
            "with {first:?} in the first Cookie header the session must still count, got {} -> {}",
            page.status,
            page.location
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

//! Whoever chooses a dashboard's first PIN controls it after the next restart,
//! so a dashboard without one takes it only from its own machine.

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

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use dashboard_cov_common::{open_with, protected_with, send, Fixture, PIN};
use serde_json::{json, Value};
use std::net::SocketAddr;

const SETTINGS: &str = "/dashboard/api/settings";
const PIN_SETTING: &str = "MENTISDB_DASHBOARD_PIN";

/// Tests of one binary share the process environment, which a saved setting
/// changes and the `Host` check reads.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Where a request comes from: peer address, `Host`, and one extra header.
#[derive(Clone, Copy, Debug)]
struct From {
    peer: Option<&'static str>,
    host: Option<&'static str>,
    extra: Option<(&'static str, &'static str)>,
}

const fn from(peer: &'static str, host: &'static str) -> From {
    From {
        peer: Some(peer),
        host: Some(host),
        extra: None,
    }
}

const LOCAL: From = from("127.0.0.1:40000", "localhost:9475");
const REMOTE: From = from("203.0.113.9:40000", "localhost:9475");

async fn call(fx: &Fixture, origin: From, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(SETTINGS)
        .header("content-type", "application/json")
        .header("x-mentisdb-dashboard", "1");
    if let Some(host) = origin.host {
        builder = builder.header("host", host);
    }
    if let Some((name, value)) = origin.extra {
        builder = builder.header(name, value);
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let mut request = builder.body(body).unwrap();
    if let Some(peer) = origin.peer {
        let peer: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    send(&fx.app, request).await
}

fn new_pin(pin: &str) -> Option<Value> {
    Some(json!({ "settings": { PIN_SETTING: pin } }))
}

async fn pin_locked(fx: &Fixture, origin: From) -> bool {
    let (status, list) = call(fx, origin, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let rows = list.as_array().unwrap();
    let row = rows.iter().find(|row| row["name"] == PIN_SETTING).unwrap();
    row["locked"].as_bool().unwrap()
}

#[tokio::test]
async fn the_machine_itself_can_set_the_first_pin() {
    let _env = ENV.lock().await;
    for origin in [
        LOCAL,
        from("127.0.0.1:40000", "127.0.0.1:9475"),
        from("[::1]:40000", "[::1]:9475"),
        from("[::ffff:127.0.0.1]:40000", "localhost:9475"),
    ] {
        std::env::remove_var(PIN_SETTING);
        let fx = open_with(|_| {});
        assert!(!pin_locked(&fx, origin).await, "{origin:?}");
        let (status, out) = call(&fx, origin, new_pin("bootstrap-9731")).await;
        std::env::remove_var(PIN_SETTING);
        assert_eq!(status, StatusCode::OK, "{origin:?}: {out}");
        let saved = std::fs::read_to_string(fx.path().join(".env")).unwrap();
        assert!(saved.contains("bootstrap-9731"), "{origin:?}");
    }
}

#[tokio::test]
async fn nobody_else_can_set_the_first_pin() {
    let _env = ENV.lock().await;
    std::env::remove_var(PIN_SETTING);
    let relayed = |name, value| From {
        extra: Some((name, value)),
        ..LOCAL
    };
    for origin in [
        REMOTE,
        from("192.168.1.20:40000", "localhost:9475"),
        from("[2001:db8::1]:40000", "localhost:9475"),
        // The client's address is unknown, or it names no host.
        From {
            peer: None,
            ..LOCAL
        },
        From {
            host: None,
            ..LOCAL
        },
        // A reverse proxy on the same machine connects from loopback.
        relayed("x-forwarded-for", "203.0.113.9"),
        relayed("x-forwarded-host", "db.example.test"),
        relayed("x-real-ip", "203.0.113.9"),
        relayed("forwarded", "for=203.0.113.9"),
        relayed("via", "1.1 proxy"),
        relayed("x-forwarded-proto", "https"),
        relayed("x-forwarded-port", "443"),
        // A visitor cannot claim to be local.
        From {
            extra: Some(("x-forwarded-for", "127.0.0.1")),
            ..REMOTE
        },
    ] {
        let fx = open_with(|_| {});
        assert!(pin_locked(&fx, origin).await, "{origin:?}");
        // Not alone, and not hidden among ordinary settings.
        for body in [
            json!({ "settings": { PIN_SETTING: "attacker-9731" } }),
            json!({ "settings": { PIN_SETTING: "attacker-9731", "MENTISDB_DEDUP_SCAN_WINDOW": "48" } }),
        ] {
            let (status, out) = call(&fx, origin, Some(body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{origin:?}: {out}");
            let message = out["message"].as_str().unwrap();
            assert!(message.contains(PIN_SETTING), "{out}");
            assert_eq!(out["locked"], json!([PIN_SETTING]));
        }
        assert!(std::env::var(PIN_SETTING).is_err(), "{origin:?}");
        assert!(!fx.path().join(".env").exists(), "{origin:?}");
    }
}

/// A proxy on the same machine that keeps the public name in `Host`.
#[tokio::test]
async fn a_public_host_name_is_not_local() {
    let _env = ENV.lock().await;
    std::env::set_var("MENTISDB_DASHBOARD_ALLOWED_HOSTS", "db.example.test");
    let fx = open_with(|_| {});
    let proxied = from("127.0.0.1:40000", "db.example.test");
    let locked = pin_locked(&fx, proxied).await;
    let (status, out) = call(&fx, proxied, new_pin("attacker-9731")).await;
    std::env::remove_var("MENTISDB_DASHBOARD_ALLOWED_HOSTS");
    std::env::remove_var(PIN_SETTING);
    assert!(locked);
    assert_eq!(status, StatusCode::FORBIDDEN, "{out}");
    assert_eq!(out["error"], "First PIN locked", "{out}");
}

/// A blank PIN means "unchanged", so it does not block a visitor's other changes.
#[tokio::test]
async fn a_blank_pin_is_not_a_change() {
    let _env = ENV.lock().await;
    let fx = open_with(|_| {});
    let (status, out) = call(&fx, REMOTE, new_pin("")).await;
    assert_eq!(status, StatusCode::OK, "{out}");
}

/// Once there is a PIN, a signed-in operator changes it from anywhere.
#[tokio::test]
async fn a_signed_in_operator_can_change_the_pin_remotely() {
    let _env = ENV.lock().await;
    std::env::remove_var(PIN_SETTING);
    let fx = protected_with(|_| {});
    let bearer: &'static str = Box::leak(format!("Bearer {PIN}").into_boxed_str());
    let operator = From {
        extra: Some(("authorization", bearer)),
        ..REMOTE
    };
    let locked = pin_locked(&fx, operator).await;
    let (status, out) = call(&fx, operator, new_pin("replacement-9731")).await;
    std::env::remove_var(PIN_SETTING);
    assert!(!locked);
    assert_eq!(status, StatusCode::OK, "{out}");
}

/// The page asks `version` whether to disable what a PIN-less dashboard refuses.
#[tokio::test]
async fn version_says_whether_a_pin_is_set() {
    let uri = "/dashboard/api/version";
    let (_, open) = open_with(|_| {}).get(uri).await;
    assert_eq!(open["pin_set"], false);
    let fx = protected_with(|_| {});
    let (_, protected) = fx.call_as("GET", uri, None, Some(PIN)).await;
    assert_eq!(protected["pin_set"], true);
}

//! The per-peer connection cap, over real sockets on ephemeral ports.
//!
//! Every client here is on loopback, which is exempt by default, so the tests
//! that need a refusal opt in with `ConnectionCap::including_loopback`.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use mentisdb::server::{
    start_servers, validate_body_limit_value, validate_body_limits_env, ConnectionCap,
    MentisDbServerConfig, MentisDbServerHandles, MentisDbServiceConfig,
    DEFAULT_MAX_CONNECTIONS_PER_PEER,
};
use mentisdb::StorageAdapterKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};

/// How long anything here may take before the test gives up on it.
const PATIENCE: Duration = Duration::from_secs(10);

fn config(dir: &Path, cap: ConnectionCap) -> MentisDbServerConfig {
    let service =
        MentisDbServiceConfig::new(dir.join("data"), "default", StorageAdapterKind::Binary)
            .with_connection_cap(cap);
    service.bearer_token_access.store(false, Ordering::SeqCst);
    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    MentisDbServerConfig {
        service,
        mcp_addr: any_port,
        rest_addr: any_port,
        https_mcp_addr: Some(any_port),
        https_rest_addr: Some(any_port),
        tls_cert_path: dir.join("cert.pem"),
        tls_key_path: dir.join("key.pem"),
        dashboard_addr: Some(any_port),
        dashboard_pin: None,
    }
}

async fn serve(cap: ConnectionCap) -> (MentisDbServerHandles, tempfile::TempDir) {
    // The daemon does this in `main`; a library user has to as well.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let handles = start_servers(config(dir.path(), cap), None).await.unwrap();
    (handles, dir)
}

/// Loopback counted, `max` connections each.
fn strict(max: usize) -> ConnectionCap {
    ConnectionCap::per_peer(max).including_loopback()
}

/// Send `GET /health` on an open connection and return what arrives first, or
/// everything up to the close when the server hangs up.
async fn health_on(stream: &mut TcpStream) -> String {
    let request = b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n";
    // A refused connection may already be closing; the read tells.
    let _ = stream.write_all(request).await;
    let mut answer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = timeout(PATIENCE, stream.read(&mut chunk))
            .await
            .expect("no answer");
        match read {
            Ok(0) | Err(_) => break,
            Ok(n) => answer.extend_from_slice(&chunk[..n]),
        }
        let text = String::from_utf8_lossy(&answer);
        if text.starts_with("HTTP/1.1 200") && text.ends_with('}') {
            break;
        }
    }
    String::from_utf8_lossy(&answer).into_owned()
}

/// A connection that has been answered and is kept alive.
async fn keep_alive(addr: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let answer = health_on(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    stream
}

/// Retry until the server has noticed that a slot came free.
async fn admitted_eventually(addr: SocketAddr) -> TcpStream {
    timeout(PATIENCE, async {
        loop {
            let mut stream = TcpStream::connect(addr).await.unwrap();
            if health_on(&mut stream).await.starts_with("HTTP/1.1 200") {
                return stream;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the slot never came back")
}

async fn assert_refused(addr: SocketAddr) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let answer = health_on(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer:?}");
    assert!(answer.contains("Retry-After: 1\r\n"), "{answer}");
    assert!(
        answer.contains("MENTISDB_MAX_CONNECTIONS_PER_PEER"),
        "{answer}"
    );
}

/// A TLS request to `/health` on a fresh connection; the status, or the error.
async fn https_health(addr: SocketAddr) -> Result<u16, reqwest::Error> {
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .pool_max_idle_per_host(0)
        .timeout(PATIENCE)
        .build()
        .unwrap();
    client
        .get(format!("https://localhost:{}/health", addr.port()))
        .send()
        .await
        .map(|response| response.status().as_u16())
}

/// True when the server closes `stream` without sending anything.
async fn hung_up(stream: &mut TcpStream) -> bool {
    let mut byte = [0u8; 1];
    matches!(
        timeout(Duration::from_secs(3), stream.read(&mut byte)).await,
        Ok(Ok(0) | Err(_))
    )
}

#[tokio::test]
async fn a_peer_over_the_cap_gets_503_and_the_slot_returns_on_close() {
    let (handles, _dir) = serve(strict(2)).await;
    let rest = handles.rest.local_addr();
    let first = keep_alive(rest).await;
    let _second = keep_alive(rest).await;
    assert_refused(rest).await;
    drop(first);
    let _third = admitted_eventually(rest).await;
    assert_refused(rest).await;
}

/// A connection that never sends a request costs a slot like any other: this is
/// the flood a cap on requests in flight would not see.
#[tokio::test]
async fn idle_and_half_sent_connections_count() {
    let (handles, _dir) = serve(strict(2)).await;
    let rest = handles.rest.local_addr();
    let _silent = TcpStream::connect(rest).await.unwrap();
    let mut partial = TcpStream::connect(rest).await.unwrap();
    partial.write_all(b"GET /health HT").await.unwrap();
    assert_refused(rest).await;
}

#[tokio::test]
async fn one_budget_covers_every_listener() {
    let (handles, _dir) = serve(strict(1)).await;
    let rest = handles.rest.local_addr();
    let held = keep_alive(rest).await;
    assert_refused(handles.mcp.local_addr()).await;
    assert_refused(rest).await;
    for tls in [&handles.https_mcp, &handles.https_rest, &handles.dashboard] {
        let addr = tls.as_ref().unwrap().local_addr();
        let mut stream = TcpStream::connect(addr).await.unwrap();
        assert!(hung_up(&mut stream).await, "{addr} admitted a full peer");
    }
    drop(held);
    let _mcp = admitted_eventually(handles.mcp.local_addr()).await;
}

/// A TLS connection holds its slot from before the handshake, and gives it back
/// whether the handshake is abandoned, fails or completes.
#[tokio::test]
async fn tls_handshakes_hold_a_slot_and_release_it() {
    let (handles, _dir) = serve(strict(1)).await;
    let tls = handles.https_rest.as_ref().unwrap().local_addr();

    let half_open = TcpStream::connect(tls).await.unwrap();
    assert!(https_health(tls).await.is_err(), "the peer is full");
    drop(half_open);

    let mut garbage = admitted_tls_slot(tls).await;
    garbage.write_all(b"not a client hello\r\n").await.unwrap();
    let mut rest_of_it = Vec::new();
    let _ = timeout(PATIENCE, garbage.read_to_end(&mut rest_of_it)).await;

    for _ in 0..3 {
        timeout(PATIENCE, async {
            while https_health(tls).await.ok() != Some(200) {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a finished connection kept its slot");
    }
}

/// An open TCP connection to the TLS listener that the server has kept.
async fn admitted_tls_slot(addr: SocketAddr) -> TcpStream {
    timeout(PATIENCE, async {
        loop {
            let mut stream = TcpStream::connect(addr).await.unwrap();
            let mut byte = [0u8; 1];
            if timeout(Duration::from_millis(200), stream.read(&mut byte))
                .await
                .is_err()
            {
                return stream;
            }
        }
    })
    .await
    .expect("the slot never came back")
}

/// Local agents all share the loopback address, so by default it is not counted.
#[tokio::test]
async fn loopback_is_exempt_by_default() {
    let (handles, _dir) = serve(ConnectionCap::per_peer(1)).await;
    let rest = handles.rest.local_addr();
    let mut held = Vec::new();
    for _ in 0..5 {
        held.push(keep_alive(rest).await);
    }
    let tls = handles.https_rest.as_ref().unwrap().local_addr();
    assert_eq!(https_health(tls).await.unwrap(), 200);
}

#[tokio::test]
async fn zero_switches_the_cap_off() {
    let (handles, _dir) = serve(strict(0)).await;
    let rest = handles.rest.local_addr();
    let mut held = Vec::new();
    for _ in 0..20 {
        held.push(keep_alive(rest).await);
    }
}

/// The MCP event stream never ends by itself: it holds one slot for as long as
/// the client listens and gives it back when the client goes.
#[tokio::test]
async fn a_long_lived_event_stream_holds_one_slot_until_it_closes() {
    let (handles, _dir) = serve(strict(1)).await;
    let mcp = handles.mcp.local_addr();
    let mut events = TcpStream::connect(mcp).await.unwrap();
    events
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n")
        .await
        .unwrap();
    let mut chunk = [0u8; 1024];
    let n = timeout(PATIENCE, events.read(&mut chunk))
        .await
        .expect("no stream")
        .unwrap();
    let head = String::from_utf8_lossy(&chunk[..n]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains("text/event-stream"), "{head}");
    assert_refused(mcp).await;
    drop(events);
    let _next = admitted_eventually(mcp).await;
}

#[tokio::test]
async fn a_server_with_held_connections_still_shuts_down() {
    let (mut handles, _dir) = serve(strict(1)).await;
    let rest = handles.rest.local_addr();
    let mut held = keep_alive(rest).await;
    handles.rest.shutdown().unwrap();
    assert!(hung_up(&mut held).await, "the idle connection stayed open");
}

#[test]
fn peers_are_ipv4_addresses_and_ipv6_slash_64s() {
    let cap = ConnectionCap::default();
    let ip = |text: &str| text.parse::<IpAddr>().unwrap();
    let together = |a: &str, b: &str| cap.counts_together(ip(a), ip(b));
    assert!(together("192.0.2.1", "192.0.2.1"));
    assert!(!together("192.0.2.1", "192.0.2.2"));
    assert!(together(
        "2001:db8:1:2::1",
        "2001:db8:1:2:ffff:ffff:ffff:ffff"
    ));
    assert!(!together("2001:db8:1:2::1", "2001:db8:1:3::1"));
    // A dual-stack listener reports IPv4 peers as mapped addresses.
    assert!(together("::ffff:192.0.2.1", "192.0.2.1"));
    assert!(!together("::ffff:192.0.2.1", "::ffff:192.0.2.2"));
    for loopback in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        assert!(!together(loopback, loopback), "{loopback} is exempt");
    }
    let all = ConnectionCap::default().including_loopback();
    assert!(all.counts_together(ip("::1"), ip("::1")));
    assert!(!all.counts_together(ip("::1"), ip("::2")));
    assert!(!ConnectionCap::per_peer(0).counts_together(ip("192.0.2.1"), ip("192.0.2.1")));
}

#[test]
fn the_environment_setting_is_validated_and_applied() {
    const NAME: &str = "MENTISDB_MAX_CONNECTIONS_PER_PEER";
    for bad in ["", "many", "-1", "1000001", "2.5"] {
        let error = validate_body_limit_value(NAME, bad).expect_err(bad);
        assert!(error.contains(NAME), "{error}");
    }
    let applied = || MentisDbServerConfig::from_env().service.connection_cap;
    // The only test in this binary that touches the environment.
    assert_eq!(
        applied(),
        ConnectionCap::per_peer(DEFAULT_MAX_CONNECTIONS_PER_PEER)
    );
    for (value, expected) in [("0", 0), ("12", 12), ("1000000", 1_000_000)] {
        std::env::set_var(NAME, value);
        assert!(validate_body_limits_env().is_ok(), "{value}");
        assert_eq!(applied(), ConnectionCap::per_peer(expected));
    }
    std::env::set_var(NAME, "lots");
    let error = validate_body_limits_env().expect_err("lots");
    std::env::remove_var(NAME);
    assert!(error.contains(NAME), "{error}");
}

/// The daemon itself exits at startup, naming the variable, on a bad value.
#[test]
fn the_daemon_refuses_to_start_on_a_bad_connection_cap() {
    let dir = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_mentisdb"))
        .arg("--headless")
        .current_dir(dir.path())
        .env("MENTISDB_DIR", dir.path())
        .env("MENTISDB_MAX_CONNECTIONS_PER_PEER", "lots")
        .env("MENTISDB_MCP_PORT", "0")
        .env("MENTISDB_REST_PORT", "0")
        .env("MENTISDB_HTTPS_MCP_PORT", "0")
        .env("MENTISDB_HTTPS_REST_PORT", "0")
        .env("MENTISDB_DASHBOARD_PORT", "0")
        .env("MENTISDB_UPDATE_CHECK", "false")
        .env("MENTISDB_STARTUP_SOUND", "false")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("MENTISDB_MAX_CONNECTIONS_PER_PEER"), "{text}");
}

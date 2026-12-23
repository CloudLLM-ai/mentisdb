//! Per-peer connection cap shared by every listener of one service.
//!
//! The body budgets of [`server_body`](crate::server_body) bound the bytes a peer
//! can make the daemon hold, but an idle or half-open connection sends no bytes
//! and still costs a socket, a task and buffers (and, before TLS completes, a
//! handshake slot). Only a cap on *connections* sees those, so the cap is applied
//! as each connection is accepted, before TLS and before any HTTP parsing. A cap
//! on requests in flight would not: it never hears of a connection that has not
//! sent a request.
//!
//! One connection occupies one slot until it closes, whatever it carries: a
//! keep-alive connection, a long-lived SSE stream, or an HTTP/2 connection with
//! many streams (the byte budgets still bound what those streams upload).
//!
//! The slot is owned by the accepted socket, so it comes back on every way out:
//! a normal close, a failed or timed-out TLS handshake, a panicking handler, and
//! server shutdown.
//!
//! A peer is an IPv4 address, or the `/64` of an IPv6 address (one host holds a
//! whole `/64`, so single addresses would be no limit). Loopback is exempt unless
//! [`ConnectionCap::including_loopback`] is used: local agents and a reverse
//! proxy on the same host all arrive from it.
//!
//! So a reverse proxy on the same host gets **no cap** from the daemon: limit
//! connections in the proxy. A proxy (or NAT, such as a container network) that
//! reaches the daemon from a non-loopback address is one peer however many
//! clients are behind it: raise the cap, or set it to `0`.
//!
//! The cap is per peer, not global: a flood from many addresses is bounded only
//! by the operating system's descriptor limit.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::Instant;

/// Default of `MENTISDB_MAX_CONNECTIONS_PER_PEER`: 256 connections.
pub const DEFAULT_MAX_CONNECTIONS_PER_PEER: usize = 256;

/// Largest accepted `MENTISDB_MAX_CONNECTIONS_PER_PEER`.
pub const MAX_MAX_CONNECTIONS_PER_PEER: usize = 1_000_000;

/// Refused plain-HTTP connections being answered at once. Beyond this a refused
/// connection is closed without an answer, so refusing costs a bounded amount.
const MAX_PENDING_REFUSALS: usize = 32;

/// How long a refused connection may take to receive the `503` and hang up.
const REFUSAL_LINGER: Duration = Duration::from_secs(1);

/// Shortest gap between two warnings about refused connections.
const WARNING_INTERVAL: Duration = Duration::from_secs(10);

const REFUSAL_BODY: &str =
    "{\"error\":\"too many connections from this address (MENTISDB_MAX_CONNECTIONS_PER_PEER)\"}";

/// How many connections one peer may hold open across every listener of a service.
///
/// A peer is an IPv4 address or the `/64` of an IPv6 address. A connection holds
/// its slot until it closes, whatever it carries. Loopback is exempt unless
/// [`ConnectionCap::including_loopback`] is used, so a reverse proxy on the same
/// host is not capped here: limit connections in the proxy. The cap is per peer,
/// not a limit on all connections together.
///
/// # Examples
///
/// ```
/// use mentisdb::server::{ConnectionCap, DEFAULT_MAX_CONNECTIONS_PER_PEER};
///
/// assert_eq!(ConnectionCap::default().max_per_peer(), DEFAULT_MAX_CONNECTIONS_PER_PEER);
/// // `0` switches the cap off.
/// assert_eq!(ConnectionCap::per_peer(0).max_per_peer(), 0);
/// // A daemon whose only clients are on the same host can cap them too.
/// let strict = ConnectionCap::per_peer(64).including_loopback();
/// assert_eq!(strict.max_per_peer(), 64);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionCap {
    max_per_peer: usize,
    loopback: LoopbackPeers,
}

/// Whether loopback peers count against the cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackPeers {
    Exempt,
    Capped,
}

impl ConnectionCap {
    /// At most `max` open connections for each peer that is not loopback; `0`
    /// switches the cap off.
    pub fn per_peer(max: usize) -> Self {
        Self {
            max_per_peer: max.min(MAX_MAX_CONNECTIONS_PER_PEER),
            loopback: LoopbackPeers::Exempt,
        }
    }

    /// Count loopback connections too. All of `127.0.0.0/8` counts as separate
    /// addresses, `::1` as one.
    pub fn including_loopback(self) -> Self {
        Self {
            loopback: LoopbackPeers::Capped,
            ..self
        }
    }

    /// The connections one peer may hold open; `0` means no limit.
    pub fn max_per_peer(&self) -> usize {
        self.max_per_peer
    }

    /// Whether connections from `a` and `b` draw on the same limit. `false` when
    /// either address is not counted at all.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::server::ConnectionCap;
    ///
    /// let cap = ConnectionCap::default();
    /// let ip = |text: &str| text.parse().unwrap();
    /// assert!(cap.counts_together(ip("2001:db8::1"), ip("2001:db8::ffff:2")));
    /// assert!(!cap.counts_together(ip("192.0.2.1"), ip("192.0.2.2")));
    /// ```
    pub fn counts_together(&self, a: IpAddr, b: IpAddr) -> bool {
        PeerKey::of(a, *self).is_some_and(|key| PeerKey::of(b, *self) == Some(key))
    }
}

impl Default for ConnectionCap {
    fn default() -> Self {
        Self::per_peer(DEFAULT_MAX_CONNECTIONS_PER_PEER)
    }
}

/// What connections are counted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PeerKey {
    V4(Ipv4Addr),
    /// The first 64 bits of an IPv6 address.
    V6Prefix(u64),
    /// `::1`, which must not share the zero `/64` with other addresses.
    V6Loopback,
}

impl PeerKey {
    /// The key of `ip`, or `None` when `cap` does not count it. An IPv4-mapped
    /// IPv6 address (a dual-stack listener) is the IPv4 peer it stands for.
    fn of(ip: IpAddr, cap: ConnectionCap) -> Option<Self> {
        let ip = ip.to_canonical();
        if cap.max_per_peer == 0 || (ip.is_loopback() && cap.loopback == LoopbackPeers::Exempt) {
            return None;
        }
        Some(match ip {
            IpAddr::V4(v4) => Self::V4(v4),
            IpAddr::V6(v6) if v6.is_loopback() => Self::V6Loopback,
            IpAddr::V6(v6) => Self::V6Prefix((u128::from(v6) >> 64) as u64),
        })
    }
}

#[derive(Debug, Default)]
struct Table {
    /// Open connections per peer. An entry exists only while the count is above
    /// zero, so the map is never larger than the number of open sockets.
    open: HashMap<PeerKey, usize>,
    last_warning: Option<Instant>,
}

/// The open-connection counts every listener of one service shares.
#[derive(Debug)]
pub(crate) struct PeerConnections {
    cap: ConnectionCap,
    table: Mutex<Table>,
    refusals: Arc<Semaphore>,
}

/// One held connection slot, returned when dropped.
#[derive(Debug)]
pub(crate) struct Slot {
    held: Option<(Arc<PeerConnections>, PeerKey)>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let Some((peers, key)) = self.held.take() else {
            return;
        };
        let mut table = peers.table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(open) = table.open.get_mut(&key) {
            *open = open.saturating_sub(1);
            if *open == 0 {
                table.open.remove(&key);
            }
        }
    }
}

impl PeerConnections {
    pub(crate) fn new(cap: ConnectionCap) -> Arc<Self> {
        Arc::new(Self {
            cap,
            table: Mutex::new(Table::default()),
            refusals: Arc::new(Semaphore::new(MAX_PENDING_REFUSALS)),
        })
    }

    /// Take a slot for a connection from `ip`; `None` when that peer is full.
    fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let Some(key) = PeerKey::of(ip, self.cap) else {
            return Some(Slot { held: None });
        };
        let mut table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        let open = table.open.get(&key).copied().unwrap_or(0);
        if open >= self.cap.max_per_peer {
            let now = Instant::now();
            if table
                .last_warning
                .is_none_or(|last| now.duration_since(last) >= WARNING_INTERVAL)
            {
                table.last_warning = Some(now);
                log::warn!(
                    "refusing connections from {ip}: it already has {open} open \
                     (MENTISDB_MAX_CONNECTIONS_PER_PEER)"
                );
            }
            return None;
        }
        table.open.insert(key, open + 1);
        Some(Slot {
            held: Some((Arc::clone(self), key)),
        })
    }

    /// Answer a refused plain-HTTP connection with `503` and close it, without
    /// holding up the accept loop.
    fn refuse(&self, mut stream: TcpStream) {
        let Ok(permit) = Arc::clone(&self.refusals).try_acquire_owned() else {
            return;
        };
        tokio::spawn(async move {
            let _permit = permit;
            let answer = async {
                let response = format!(
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nRetry-After: 1\r\nConnection: close\r\n\r\n{REFUSAL_BODY}",
                    REFUSAL_BODY.len()
                );
                stream.write_all(response.as_bytes()).await?;
                stream.shutdown().await?;
                // Closing with the request still unread would reset the
                // connection and could lose the answer.
                let mut discarded = [0u8; 1024];
                while stream.read(&mut discarded).await? > 0 {}
                io::Result::Ok(())
            };
            let _ = tokio::time::timeout(REFUSAL_LINGER, answer).await;
        });
    }
}

/// An accepted socket holding its connection slot.
#[derive(Debug)]
pub(crate) struct CappedStream {
    stream: TcpStream,
    _slot: Slot,
}

impl AsyncRead for CappedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for CappedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The listener of the plain HTTP servers: hands `axum::serve` only the
/// connections the cap admits.
pub(crate) struct CappedListener {
    listener: TcpListener,
    peers: Arc<PeerConnections>,
}

impl CappedListener {
    pub(crate) fn new(listener: TcpListener, peers: Arc<PeerConnections>) -> Self {
        Self { listener, peers }
    }
}

impl axum::serve::Listener for CappedListener {
    type Io = CappedStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            // axum's own accept, which logs and retries accept errors.
            let (stream, addr) = axum::serve::Listener::accept(&mut self.listener).await;
            match self.peers.admit(addr.ip()) {
                Some(slot) => {
                    let stream = CappedStream {
                        stream,
                        _slot: slot,
                    };
                    return (stream, addr);
                }
                None => self.peers.refuse(stream),
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

/// The cap as the first stage of a TLS listener's acceptor chain: a peer over its
/// cap is hung up on before the handshake, which would cost more than the
/// refusal saves.
#[derive(Debug, Clone)]
pub(crate) struct CappedAcceptor {
    peers: Arc<PeerConnections>,
}

impl CappedAcceptor {
    pub(crate) fn new(peers: Arc<PeerConnections>) -> Self {
        Self { peers }
    }
}

impl<S: Send + 'static> axum_server::accept::Accept<TcpStream, S> for CappedAcceptor {
    type Stream = CappedStream;
    type Service = S;
    type Future = Pin<Box<dyn Future<Output = io::Result<(CappedStream, S)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let admitted = stream.peer_addr().and_then(|addr| {
            self.peers
                .admit(addr.ip())
                .ok_or_else(|| io::Error::from(io::ErrorKind::ConnectionRefused))
        });
        Box::pin(async move {
            let slot = admitted?;
            Ok((
                CappedStream {
                    stream,
                    _slot: slot,
                },
                service,
            ))
        })
    }
}

//! TUN (tunnel) mode engine — Linux, beta.
//!
//! While enabled this process owns the default route: a TUN device
//! (`haio0`, 10.231.231.0/30) captures every IPv4 packet, and this engine
//! terminates TCP/UDP in userspace (via `ipstack`) and re-originates each
//! flow itself:
//!
//! - allowlisted host (same [`crate::proxy::router::DomainRouter`] the HTTP
//!   proxy uses) → HaioGate tunnel, dialed **by hostname** over TCP, or via
//!   gate UDP frames to the resolved real address;
//! - everything else → a direct socket from this process, marked fwmark 1
//!   so policy routing (table 100, see `routes`) sends it out the original
//!   interface instead of looping back into the TUN.
//!
//! DNS is answered here: allowlisted A queries get a fake IP from the
//! 198.18.0.0/15 pool (the engine maps it back to the hostname when the app
//! connects); everything else is forwarded upstream byte-for-byte and the
//! answer's real IPs are learned for pinned/DoH/IP-literal connections.
//!
//! IPv6 is untouched in v1 (allowlisted AAAA gets an empty NOERROR so apps
//! fall back to IPv4). The gate server's own sockets are unmarked, so
//! `routes::apply` installs a /32 exception for the gate IP. That route is
//! refreshed when the host resolves to a different address (and periodically
//! while live), so a DNS rotation cannot strand gate dials inside the TUN.

pub mod controller;
pub mod dns;
pub mod fakeip;
pub mod helper;
pub mod readiness;
pub mod routes;

/// Command-line switch that turns this executable into the privileged TUN
/// helper (spawned via pkexec by `tun::controller`). Checked before Tauri
/// starts so the helper never touches the GUI or the single-instance plugin.
pub const HELPER_ARG: &str = "--tun-helper";

/// Entry point for `--tun-helper <socket-or-addr> <config-dir> [token]`.
/// Never returns.
pub fn run_helper_cli(socket_path: String, config_dir: String, token: Option<String>) -> ! {
    helper::run_cli(socket_path, config_dir, token)
}

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::gate::client::{self, GateStream};
use crate::gate::manager::SharedGateConfig;
use crate::proxy::router::DomainRouter;
use crate::proxy::udp::{self, MAX_DATAGRAM};

use dns::Question;
use fakeip::{is_fake_ip, FakeIpPool};

/// One inbound datagram buffer. ipstack truncates an oversized datagram to
/// the read buffer (dropping the tail), so this must comfortably exceed the
/// MTU; 64 KiB covers jumbo DNS responses too.
const UDP_BUF: usize = 65535;
const STREAM_BUF: usize = 32 * 1024;
/// Idle (no bytes in either direction) means a closed dead peer or a long
/// silent model/SSE call. Keep this well above minutes-long time-to-first-token
/// so a live request is not FIN'd mid-stream; dead peers are still reaped once
/// the remote closes, and the stack timeout below stays above this teardown.
const IDLE_TIMEOUT: Duration = Duration::from_secs(1800);
const GAMING_IDLE_TIMEOUT: Duration = Duration::from_secs(3600);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const GATE_DNS_TIMEOUT: Duration = Duration::from_secs(2);
const GATE_ROUTE_POLL_INTERVAL: Duration = Duration::from_secs(60);
const GATE_ROUTE_REFRESH_COOLDOWN: Duration = Duration::from_secs(2);
/// A gate dial attempt may otherwise sit in TCP/TLS timeouts for up to 20 s.
/// Keep each TUN attempt and the whole retry sequence bounded so long outages
/// do not pin inbound connections open indefinitely — but long enough to ride
/// out bursts: when an app opens many connections at once the gate refuses
/// part of the burst at the SYN stage for a few seconds, and giving up after
/// ~2 s (the old 4-attempt / 10 s budget) reset those flows with ECONNRESET
/// even though the gate recovered moments later. Backoff now stretches to
/// 30 s total, still well inside the inbound stack's patience.
const GATE_DIAL_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(6);
const GATE_DIAL_TOTAL_BUDGET: Duration = Duration::from_secs(30);
const GATE_DIAL_BACKOFF_MS: [u64; 6] = [250, 500, 1000, 2000, 4000, 6000];
const GATE_DIAL_MAX_ATTEMPTS: usize = GATE_DIAL_BACKOFF_MS.len() + 1;

fn idle_timeout() -> Duration {
    if crate::proxy::socks5::is_gaming_mode() {
        GAMING_IDLE_TIMEOUT
    } else {
        IDLE_TIMEOUT
    }
}

/// DNS/gateway address on the TUN subnet (see routes::TUN_ADDR). Defined
/// here too so non-Linux builds/tests share the upstream-selection logic.
#[cfg(target_os = "linux")]
const TUN_DNS_ADDR: Ipv4Addr = routes::TUN_ADDR;
#[cfg(not(target_os = "linux"))]
const TUN_DNS_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 1);

/// Synchronised platform routing state plus the refresh bookkeeping needed by
/// the live engine. The same instance is held by `TunService` so teardown
/// restores the most recently updated `gate_ip`.
#[derive(Clone)]
struct GateRoute {
    inner: Arc<GateRouteInner>,
}

struct GateRouteInner {
    saved: tokio::sync::Mutex<routes::SavedRoutes>,
    host_hint: Option<String>,
    last_refresh_ms: AtomicU64,
    active: AtomicBool,
}

impl GateRoute {
    fn new(saved: routes::SavedRoutes, host_hint: Option<String>) -> Self {
        Self {
            inner: Arc::new(GateRouteInner {
                saved: tokio::sync::Mutex::new(saved),
                host_hint,
                last_refresh_ms: AtomicU64::new(0),
                active: AtomicBool::new(true),
            }),
        }
    }

    async fn restore(&self) -> Result<(), String> {
        // Stop any in-flight refresh before taking the lock, and keep refresh
        // from re-adding the route after teardown if it was waiting here.
        self.inner.active.store(false, Ordering::Release);
        let saved = self.inner.saved.lock().await;
        routes::restore(&saved)
    }
}

#[derive(Clone)]
struct Ctx {
    router: Arc<DomainRouter>,
    gate: SharedGateConfig,
    pool: Arc<FakeIpPool>,
    /// First nameserver from /etc/resolv.conf (usually the 127.0.0.53 stub),
    /// captured before routes changed. Used when a DNS query is addressed to
    /// the TUN gateway itself or to a fake IP.
    upstream_dns: Option<Ipv4Addr>,
    /// Present in the real TUN service; `None` in unit tests that only run the
    /// engine over a duplex device.
    gate_route: Option<GateRoute>,
}

/// Where an inbound TUN flow goes. Pure decision, unit-tested below.
#[derive(Debug, PartialEq, Eq)]
enum Dest {
    /// Dial the gate by hostname.
    Tunnel(String),
    /// Dial this exact (real) address directly.
    DirectAddr(SocketAddr),
    /// Resolve the hostname to its real address, then dial directly.
    /// (Fake-IP host that the router says must NOT be tunnelled.)
    DirectDomain(String),
}

/// Decide the fate of a flow to `peer`. `None` drops the flow: a fake IP
/// whose hostname mapping expired can never be dialed for real (198.18/15
/// is unrouteable) and silently dialing it would hang the app.
fn resolve_dest(peer: SocketAddr, pool: &FakeIpPool, router: &DomainRouter) -> Option<Dest> {
    let ip = match peer.ip() {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(_) => return None, // IPv6 is not handled by the TUN in v1
    };
    if let Some(host) = pool.lookup_host(ip) {
        return Some(if router.should_proxy(&host) {
            Dest::Tunnel(host)
        } else {
            Dest::DirectDomain(host)
        });
    }
    if is_fake_ip(ip) {
        return None;
    }
    // Real IP captured by the default route (app connected to a literal or
    // pinned address). Tunnel it only if we learned it belongs to an
    // allowlisted name from an earlier forwarded DNS answer.
    if let Some(host) = pool.real_reverse(ip) {
        if router.should_proxy(&host) {
            return Some(Dest::Tunnel(host));
        }
    }
    Some(Dest::DirectAddr(peer))
}

/// Upstream resolver for a forwarded DNS query addressed to `peer_ip`.
/// Queries sent to the TUN gateway (TUN_DNS_ADDR) or into the fake range have
/// no real server behind them, so they go to the captured resolv.conf
/// server (or a public fallback). Everything else — including the
/// 127.0.0.53 stub — is forwarded to as addressed: our marked socket
/// reaches it without entering the TUN again.
fn upstream_for(peer_ip: IpAddr, fallback: Option<Ipv4Addr>) -> Ipv4Addr {
    let unusable = |ip: Ipv4Addr| is_fake_ip(ip) || ip == TUN_DNS_ADDR || ip.is_unspecified();
    match peer_ip {
        IpAddr::V4(ip) if !unusable(ip) => ip,
        _ => fallback
            .filter(|ip| !unusable(*ip))
            .unwrap_or(Ipv4Addr::new(1, 1, 1, 1)),
    }
}

// ---------------------------------------------------------------------------
// Outbound sockets owned by the engine. They must not re-enter the TUN:
// on Linux they carry SO_MARK=1 and policy routing sends them out the
// original interface (table 100). The gate client is the exception — its
// sockets are unmarked and rely on the /32 gate exception route.
// ---------------------------------------------------------------------------

/// Create a connected UDP socket to `addr`, marked (Linux) so replies and
/// requests bypass the TUN default route.
fn marked_udp_socket(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let bind: SocketAddr = match addr {
        SocketAddr::V6(_) => "[::]:0".parse().unwrap(),
        SocketAddr::V4(_) => "0.0.0.0:0".parse().unwrap(),
    };
    let sock = std::net::UdpSocket::bind(bind)?;
    // Pin the socket to the physical uplink before connect. Linux uses
    // SO_MARK + policy routing; macOS uses IP_BOUND_IF; Windows uses
    // IP_UNICAST_IF. Without it this socket loops back into the TUN.
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        routes::pin_socket(sock.as_raw_fd())?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        routes::pin_socket(sock.as_raw_socket())?;
    }
    sock.connect(addr)?;
    // Every caller hands this to tokio's UdpSocket::from_std, which refuses
    // blocking-mode sockets.
    sock.set_nonblocking(true)?;
    Ok(sock)
}

#[cfg(unix)]
fn marked_tcp_connect_blocking(addr: SocketAddr) -> std::io::Result<std::net::TcpStream> {
    use std::os::unix::io::FromRawFd;
    let ip = match addr.ip() {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "marked TCP connect is IPv4-only",
            ))
        }
    };
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // On any failure below the fd is closed by the error return path.
    let close_on_err = |e: std::io::Error| {
        unsafe { libc::close(fd) };
        e
    };
    // SOCK_NONBLOCK is Linux-only; set O_NONBLOCK with fcntl so the same
    // non-blocking connect flow works on macOS too.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(close_on_err(std::io::Error::last_os_error()));
    }
    routes::pin_socket(fd).map_err(close_on_err)?;
    let mut sockaddr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
    sockaddr.sin_port = addr.port().to_be();
    sockaddr.sin_addr = libc::in_addr {
        s_addr: u32::from(ip).to_be(),
    };
    let rc = unsafe {
        libc::connect(
            fd,
            &sockaddr as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::WouldBlock
            && err.raw_os_error() != Some(libc::EINPROGRESS)
        {
            return Err(close_on_err(err));
        }
        // Wait for the connect to complete (or time out).
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        let prc = unsafe { libc::poll(&mut pfd, 1, 10_000) };
        if prc == 0 {
            return Err(close_on_err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connect timed out",
            )));
        }
        if prc < 0 {
            return Err(close_on_err(std::io::Error::last_os_error()));
        }
        let mut so_error: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        let grc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                &mut so_error as *mut libc::c_int as *mut libc::c_void,
                &mut len,
            )
        };
        if grc != 0 {
            return Err(close_on_err(std::io::Error::last_os_error()));
        }
        if so_error != 0 {
            return Err(close_on_err(std::io::Error::from_raw_os_error(so_error)));
        }
    }
    let stream = unsafe { std::net::TcpStream::from_raw_fd(fd) };
    stream.set_nodelay(true)?;
    Ok(stream)
}

#[cfg(windows)]
fn last_wsa_error() -> std::io::Error {
    use windows_sys::Win32::Networking::WinSock::WSAGetLastError;
    std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

/// Windows raw connect: create the socket, bind it to the physical uplink
/// with IP_UNICAST_IF, then non-blocking connect with a 10 s wait.
#[cfg(windows)]
fn marked_tcp_connect_blocking(addr: SocketAddr) -> std::io::Result<std::net::TcpStream> {
    use std::os::windows::io::{FromRawSocket, RawSocket};
    use windows_sys::Win32::Networking::WinSock::{
        closesocket, connect, getsockopt, ioctlsocket, socket, WSAPoll, WSAStartup, ADDRESS_FAMILY,
        AF_INET, FIONBIO, IN_ADDR, IN_ADDR_0, IPPROTO_TCP, POLLWRNORM, SOCKADDR, SOCKADDR_IN,
        SOCKET, SOCK_STREAM, SOL_SOCKET, SO_ERROR, WSADATA, WSAEINPROGRESS, WSAEWOULDBLOCK,
        WSAPOLLFD,
    };
    let IpAddr::V4(ip) = addr.ip() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "marked TCP connect is IPv4-only",
        ));
    };
    let mut wsa: WSADATA = unsafe { std::mem::zeroed() };
    if unsafe { WSAStartup(0x0202, &mut wsa) } != 0 {
        return Err(last_wsa_error());
    }
    let s: SOCKET = unsafe { socket(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP) };
    if s == usize::MAX {
        return Err(last_wsa_error());
    }
    let close_err = |e: std::io::Error| {
        unsafe { closesocket(s) };
        e
    };
    routes::pin_socket(s as _).map_err(close_err)?;
    let one: u32 = 1;
    if unsafe { ioctlsocket(s, FIONBIO, &one as *const u32 as *mut u32) } != 0 {
        return Err(close_err(last_wsa_error()));
    }
    let mut sa: SOCKADDR_IN = unsafe { std::mem::zeroed() };
    sa.sin_family = AF_INET as ADDRESS_FAMILY;
    sa.sin_port = addr.port().to_be();
    sa.sin_addr = IN_ADDR {
        S_un: IN_ADDR_0 {
            S_addr: u32::from(ip).to_be(),
        },
    };
    let rc = unsafe {
        connect(
            s,
            &sa as *const SOCKADDR_IN as *const SOCKADDR,
            std::mem::size_of::<SOCKADDR_IN>() as i32,
        )
    };
    if rc != 0 {
        let err = last_wsa_error();
        let code = err.raw_os_error();
        if code != Some(WSAEWOULDBLOCK as i32) && code != Some(WSAEINPROGRESS as i32) {
            return Err(close_err(err));
        }
        let mut pfd = WSAPOLLFD {
            fd: s,
            events: POLLWRNORM,
            revents: 0,
        };
        let prc = unsafe { WSAPoll(&mut pfd, 1, 10_000) };
        if prc == 0 {
            return Err(close_err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "connect timed out",
            )));
        }
        if prc < 0 {
            return Err(close_err(last_wsa_error()));
        }
        let mut so_error: i32 = 0;
        let mut len = std::mem::size_of::<i32>() as i32;
        if unsafe {
            getsockopt(
                s,
                SOL_SOCKET,
                SO_ERROR,
                &mut so_error as *mut i32 as *mut u8,
                &mut len,
            )
        } != 0
        {
            return Err(close_err(last_wsa_error()));
        }
        if so_error != 0 {
            return Err(close_err(std::io::Error::from_raw_os_error(so_error)));
        }
    }
    let stream = unsafe { std::net::TcpStream::from_raw_socket(s as RawSocket) };
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn marked_tcp_connect(addr: SocketAddr) -> std::io::Result<TcpStream> {
    #[cfg(any(unix, windows))]
    {
        let joined = tokio::task::spawn_blocking(move || marked_tcp_connect_blocking(addr)).await;
        let std_stream = joined.map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("connect task failed: {e}"),
            )
        })??;
        TcpStream::from_std(std_stream)
    }
    #[cfg(not(any(unix, windows)))]
    {
        TcpStream::connect(addr).await
    }
}

// ---------------------------------------------------------------------------
// Gate dialing (same one-retry semantics as the HTTP proxy / SOCKS5 paths).
// ---------------------------------------------------------------------------

/// Log a per-flow failure at most once a second. A blocked app retries in a
/// tight loop (one flow per retry), so one debug line per flow can flood the
/// log with thousands of identical entries in seconds and burn CPU.
fn throttled_debug(msg: std::fmt::Arguments<'_>) {
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) >= 1000
        && LAST_MS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        tracing::debug!("{msg}");
    }
}

fn throttled_warn(msg: std::fmt::Arguments<'_>) {
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_MS.load(Ordering::Relaxed);
    if now.saturating_sub(last) >= 1000
        && LAST_MS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        tracing::warn!("{msg}");
    }
}

async fn current_gate_config(gate: &SharedGateConfig) -> Result<crate::config::GateConfig, String> {
    gate.read()
        .await
        .clone()
        .ok_or_else(|| "Tunnel is not connected — no server credentials are set".to_string())
}

/// Run a gate dial with bounded retries and exponential-ish backoff. On each
/// failure we re-check the gate host's DNS answers so a rotated/stale `/32`
/// exception route can be updated before the next attempt. A real outage stays
/// bounded by `GATE_DIAL_TOTAL_BUDGET` instead of hanging forever.
async fn retry_gate_dial<F, Fut>(
    gate: &SharedGateConfig,
    ctx: Option<&Ctx>,
    what: &str,
    mut dial: F,
) -> Result<GateStream, String>
where
    F: FnMut(crate::config::GateConfig) -> Fut,
    Fut: std::future::Future<Output = Result<GateStream, crate::error::HaioError>>,
{
    let deadline = tokio::time::Instant::now() + GATE_DIAL_TOTAL_BUDGET;
    let mut last_error = String::from("gate dial failed");
    for attempt in 0..GATE_DIAL_MAX_ATTEMPTS {
        let config = current_gate_config(gate).await?;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let attempt_timeout = remaining.min(GATE_DIAL_ATTEMPT_TIMEOUT);
        match tokio::time::timeout(attempt_timeout, dial(config)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last_error = e.to_string(),
            Err(_) => {
                last_error = format!("gate dial timed out after {:?}", attempt_timeout);
            }
        }
        if attempt + 1 == GATE_DIAL_MAX_ATTEMPTS {
            break;
        }
        tracing::debug!(
            "TUN gate {} failed (attempt {}/{}), retrying: {}",
            what,
            attempt + 1,
            GATE_DIAL_MAX_ATTEMPTS,
            last_error
        );
        if let Some(ctx) = ctx {
            let _ = refresh_gate_route(ctx).await;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let delay = Duration::from_millis(GATE_DIAL_BACKOFF_MS[attempt]);
        tokio::time::sleep(delay.min(remaining)).await;
    }
    Err(last_error)
}

async fn dial_gate_retry(ctx: &Ctx, host: &str, port: u16) -> Result<GateStream, String> {
    let what = format!("TCP {}:{}", host, port);
    retry_gate_dial(&ctx.gate, Some(ctx), &what, |config| async move {
        client::dial(&config, host, port).await
    })
    .await
}

async fn dial_udp_retry(ctx: &Ctx) -> Result<GateStream, String> {
    retry_gate_dial(&ctx.gate, Some(ctx), "UDP associate", |config| async move {
        client::dial_udp(&config).await
    })
    .await
}

// ---------------------------------------------------------------------------
// DNS
// ---------------------------------------------------------------------------

fn build_dns_query(host: &str, id: u16) -> Vec<u8> {
    let mut q = Vec::with_capacity(host.len() + 18);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&0x0100u16.to_be_bytes()); // RD=1
    q.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT
    q.extend_from_slice(&0u16.to_be_bytes());
    q.extend_from_slice(&0u16.to_be_bytes());
    q.extend_from_slice(&0u16.to_be_bytes());
    for label in host.trim_end_matches('.').split('.') {
        if label.len() > 63 {
            break;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&dns::QTYPE_A.to_be_bytes());
    q.extend_from_slice(&1u16.to_be_bytes());
    q
}

fn dns_query_id() -> u16 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed) as u32;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0xBEEF);
    nanos
        .wrapping_add(seq.wrapping_mul(0x9E37_79B9))
        .rotate_left(16) as u16
}

/// Resolve `host` to its REAL IPv4 address. The system resolver cannot be
/// trusted here: with routes up it answers through our own DNS handler and
/// hands back a fake IP for allowlisted names. So: accept a non-fake answer
/// from the system resolver if one comes, otherwise ask the upstream
/// resolver directly over a marked socket (which bypasses the TUN and gets
/// the real answer from the stub or the network).
async fn resolve_real_ipv4(host: &str, port: u16, ctx: &Ctx) -> Option<SocketAddr> {
    if let Ok(addrs) = tokio::net::lookup_host((host, port)).await {
        for addr in addrs {
            if let IpAddr::V4(v4) = addr.ip() {
                if !is_fake_ip(v4) {
                    ctx.pool.learn_real(host, v4);
                    return Some(SocketAddr::new(IpAddr::V4(v4), port));
                }
            }
        }
    }
    let upstream = upstream_for(IpAddr::V4(TUN_DNS_ADDR), ctx.upstream_dns);
    let sock = marked_udp_socket(SocketAddr::new(IpAddr::V4(upstream), 53)).ok()?;
    let sock = tokio::net::UdpSocket::from_std(sock).ok()?;
    let query = build_dns_query(host, dns_query_id());
    sock.send(&query).await.ok()?;
    let mut buf = vec![0u8; UDP_BUF];
    let n = tokio::time::timeout(DNS_TIMEOUT, sock.recv(&mut buf))
        .await
        .ok()?
        .ok()?;
    for ip in dns::parse_a_records(&buf[..n]) {
        ctx.pool.learn_real(host, ip);
        return Some(SocketAddr::new(IpAddr::V4(ip), port));
    }
    None
}

/// Resolve all real IPv4 A records for the gate host. Uses a marked DNS socket
/// to the upstream resolver so the query bypasses the TUN and cannot receive a
/// fake IP; falls back to the system resolver if the upstream query fails.
async fn resolve_gate_candidates(host: &str, ctx: &Ctx) -> Vec<Ipv4Addr> {
    let host = host.trim();
    if host.is_empty() {
        return Vec::new();
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => vec![v4],
            IpAddr::V6(_) => Vec::new(),
        };
    }
    let mut out: Vec<Ipv4Addr> = Vec::new();
    let upstream = upstream_for(IpAddr::V4(TUN_DNS_ADDR), ctx.upstream_dns);
    if let Ok(sock) = marked_udp_socket(SocketAddr::new(IpAddr::V4(upstream), 53))
        .and_then(|s| tokio::net::UdpSocket::from_std(s).map_err(|e| e))
    {
        let query = build_dns_query(host, dns_query_id());
        if sock.send(&query).await.is_ok() {
            let mut buf = vec![0u8; UDP_BUF];
            if let Ok(Ok(n)) = tokio::time::timeout(GATE_DNS_TIMEOUT, sock.recv(&mut buf)).await {
                for ip in dns::parse_a_records(&buf[..n]) {
                    if !is_fake_ip(ip) && !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
        }
    }
    if out.is_empty() {
        if let Ok(Ok(addrs)) =
            tokio::time::timeout(GATE_DNS_TIMEOUT, tokio::net::lookup_host((host, 443))).await
        {
            for addr in addrs {
                if let IpAddr::V4(v4) = addr.ip() {
                    if !is_fake_ip(v4) && !out.contains(&v4) {
                        out.push(v4);
                    }
                }
            }
        }
    }
    out
}

/// Keep the current pinned gate IP while DNS still returns it; move to the
/// first current A record only when the old IP disappeared (DNS rotation).
fn choose_gate_ip(current: Option<Ipv4Addr>, resolved: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    if let Some(current) = current {
        if resolved.contains(&current) {
            return Some(current);
        }
    }
    resolved.first().copied()
}

fn epoch_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Re-resolve the active gate server and update the `/32` exception route if
/// the pinned IP no longer matches DNS. Throttled so concurrent flow failures
/// do not stampede `ip`/`route` commands. Returns whether the route changed.
async fn refresh_gate_route(ctx: &Ctx) -> bool {
    let Some(route) = &ctx.gate_route else {
        return false;
    };
    if !route.inner.active.load(Ordering::Acquire) {
        return false;
    }
    let now = epoch_millis();
    let last = route.inner.last_refresh_ms.load(Ordering::Relaxed);
    if now.saturating_sub(last) < GATE_ROUTE_REFRESH_COOLDOWN.as_millis() as u64 {
        return false;
    }
    if route
        .inner
        .last_refresh_ms
        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return false;
    }
    let host = match current_gate_config(&ctx.gate).await {
        Ok(config) if !config.server.trim().is_empty() => config.server,
        _ => match route.inner.host_hint.as_deref() {
            Some(host) if !host.trim().is_empty() => host.to_string(),
            _ => return false,
        },
    };
    let resolved = resolve_gate_candidates(&host, ctx).await;
    if resolved.is_empty() {
        tracing::debug!(
            "TUN: gate host {} did not resolve while refreshing exception route",
            host
        );
        return false;
    }
    let mut saved = route.inner.saved.lock().await;
    if !route.inner.active.load(Ordering::Acquire) {
        return false;
    }
    let current = saved.gate_ip;
    let Some(chosen) = choose_gate_ip(current, &resolved) else {
        return false;
    };
    if current == Some(chosen) {
        return false;
    }
    match routes::refresh_gate_ip(&mut saved, chosen) {
        Ok(()) => {
            tracing::info!(
                "TUN: gate exception route updated {} -> {}",
                current
                    .map(|ip| ip.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                chosen
            );
            true
        }
        Err(e) => {
            tracing::warn!(
                "TUN: failed to update gate exception route to {}: {}",
                chosen,
                e
            );
            false
        }
    }
}

fn spawn_gate_route_refresh(ctx: Ctx) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(GATE_ROUTE_POLL_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await; // first tick fires immediately; wait one full period
        loop {
            tick.tick().await;
            let _ = refresh_gate_route(&ctx).await;
        }
    })
}

/// Answer (or forward) one DNS query. `None` drops the datagram.
async fn handle_dns_query(query: &[u8], peer_ip: IpAddr, ctx: &Ctx) -> Option<Vec<u8>> {
    let q: Question = dns::parse_question(query)?;
    if !q.qname.is_empty() && ctx.router.should_proxy(&q.qname) {
        match q.qtype {
            dns::QTYPE_A => {
                let fake = ctx.pool.alloc(&q.qname);
                tracing::debug!(
                    "TUN DNS {} A -> fake {} (client {})",
                    q.qname,
                    fake,
                    peer_ip
                );
                return Some(dns::build_a_response(query, &q, &[fake]));
            }
            dns::QTYPE_AAAA => {
                // IPv4-only TUN: empty NOERROR forces the v4 fallback.
                tracing::debug!("TUN DNS {} AAAA -> empty (client {})", q.qname, peer_ip);
                return Some(dns::build_empty_response(query, &q));
            }
            _ => {}
        }
    }
    // Forward byte-for-byte so EDNS/DNSSEC/exotic types survive untouched.
    let upstream = upstream_for(peer_ip, ctx.upstream_dns);
    let sock = marked_udp_socket(SocketAddr::new(IpAddr::V4(upstream), 53)).ok()?;
    let sock = tokio::net::UdpSocket::from_std(sock).ok()?;
    if let Err(e) = sock.send(query).await {
        throttled_warn(format_args!(
            "TUN DNS {} -> upstream {}: send failed: {}",
            q.qname, upstream, e
        ));
        return Some(dns::build_servfail(query, &q));
    }
    let mut buf = vec![0u8; UDP_BUF];
    match tokio::time::timeout(DNS_TIMEOUT, sock.recv(&mut buf)).await {
        Ok(Ok(n)) => {
            let resp = buf[..n].to_vec();
            let ips = dns::parse_a_records(&resp);
            for ip in &ips {
                ctx.pool.learn_real(&q.qname, *ip);
            }
            tracing::debug!(
                "TUN DNS {} type {} -> upstream {} answered ({} bytes, A {:?})",
                q.qname,
                q.qtype,
                upstream,
                n,
                ips
            );
            Some(resp)
        }
        Ok(Err(e)) => {
            throttled_warn(format_args!(
                "TUN DNS {} -> upstream {}: recv failed: {}",
                q.qname, upstream, e
            ));
            Some(dns::build_servfail(query, &q))
        }
        Err(_) => {
            throttled_warn(format_args!(
                "TUN DNS {} -> upstream {}: timed out after {:?}",
                q.qname, upstream, DNS_TIMEOUT
            ));
            Some(dns::build_servfail(query, &q))
        }
    }
}

// ---------------------------------------------------------------------------
// Relays
// ---------------------------------------------------------------------------

/// Outcome of one relay direction. A failed write only closes that
/// direction; the opposite direction may still be delivering a response.
enum PumpEnd {
    Eof,
    Source(std::io::Error),
    Sink(std::io::Error),
}

/// Bidirectional TCP relay with an idle timeout (last activity wins), the
/// same shape as the SOCKS5 relay. Both directions pump concurrently: the
/// previous single `select!` loop awaited `write_all` inline in each arm, so
/// a blocked upload stalled downloads (and vice versa) until the peer
/// drained, which capped full-duplex throughput badly.
///
/// EOF and a failed upload write are half-closes, not teardowns: when one
/// direction ends, its pump shuts down the peer's write half or drains the
/// upload until EOF, and the reverse direction keeps pumping until it ends,
/// errors, or the idle watch fires. Cancelling both directions truncated
/// in-flight responses and surfaced at apps as ECONNRESET.
#[cfg(test)]
async fn relay_tcp<A, B>(a: A, b: B) -> std::io::Result<()>
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    relay_tcp_labeled(a, b, "").await
}

/// `relay_tcp` with a diagnostic label. Logs how the session ended, how much
/// moved in each direction and how long it lived — a flow that dies
/// mid-request then shows which side closed first and whether any response
/// bytes ever arrived (empty `label` = silent, used by unit tests).
async fn relay_tcp_labeled<A, B>(mut a: A, mut b: B, label: &str) -> std::io::Result<()>
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    let started = tokio::time::Instant::now();
    let (a_read, a_write) = tokio::io::split(&mut a);
    let (b_read, b_write) = tokio::io::split(&mut b);
    let idle = idle_timeout();
    let activity = tokio::sync::Notify::new();
    let up_bytes = Arc::new(AtomicU64::new(0));
    let down_bytes = Arc::new(AtomicU64::new(0));

    enum End {
        Done(std::io::Result<()>),
        Idle,
    }
    let end = {
        let up = pump(a_read, b_write, true, &activity, up_bytes.clone());
        let down = pump(b_read, a_write, false, &activity, down_bytes.clone());
        let watch = idle_watch(&activity, idle);
        tokio::pin!(up, down, watch);
        let mut up_done = false;
        let mut down_done = false;
        let mut outcome = Ok(());
        let mut idle_hit = false;
        while !up_done || !down_done {
            tokio::select! {
                res = &mut up, if !up_done => {
                    match res {
                        PumpEnd::Eof => up_done = true,
                        // The remote write half is gone, but the response
                        // direction can still be live. After pump() drains
                        // the local upload, keep relaying the response.
                        PumpEnd::Sink(e) => {
                            if outcome.is_ok() {
                                outcome = Err(e);
                            }
                            up_done = true;
                        }
                        PumpEnd::Source(e) => {
                            outcome = Err(e);
                            break;
                        }
                    }
                }
                res = &mut down, if !down_done => {
                    match res {
                        PumpEnd::Eof => down_done = true,
                        PumpEnd::Source(e) | PumpEnd::Sink(e) => {
                            outcome = Err(e);
                            break;
                        }
                    }
                }
                _ = &mut watch => {
                    idle_hit = true;
                    break;
                }
            }
        }
        if idle_hit {
            End::Idle
        } else {
            End::Done(outcome)
        }
    };
    if !label.is_empty() {
        let (ended_by, detail) = match &end {
            End::Done(Ok(())) => ("eof", "both directions closed".to_string()),
            End::Done(Err(e)) => ("error", format!("{e}")),
            End::Idle => ("idle", format!("no data for {idle:?}")),
        };
        tracing::debug!(
            "TUN relay [{label}] {ended_by} after {:?}: up {} B, down {} B ({})",
            started.elapsed(),
            up_bytes.load(Ordering::Relaxed),
            down_bytes.load(Ordering::Relaxed),
            detail
        );
    }
    // The pump futures (and their borrows) are gone now; FIN both sides.
    let _ = a.shutdown().await;
    let _ = b.shutdown().await;
    match end {
        End::Done(res) => res,
        End::Idle => Ok(()),
    }
}

/// Copy one direction until EOF or error. On EOF the peer's write half is
/// shut down so the opposite direction can finish; a failed write drains the
/// rest of this direction so an in-flight response keeps flowing. Every
/// completed chunk posts an activity permit so the shared idle timer restarts.
async fn pump<R, W>(
    mut reader: R,
    mut writer: W,
    sent: bool,
    activity: &tokio::sync::Notify,
    counter: Arc<AtomicU64>,
) -> PumpEnd
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; STREAM_BUF];
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => {
                // Half-close: no more data this way, but the reverse direction
                // may still be active — tell the peer, don't tear the relay down.
                let _ = writer.shutdown().await;
                return PumpEnd::Eof;
            }
            Ok(n) => n,
            Err(e) => return PumpEnd::Source(e),
        };
        // The gate stream is a TLS stream: tokio-rustls buffers plaintext
        // internally and may leave ciphertext pending when the socket is
        // briefly full. Without an explicit flush the remaining request sits
        // in memory until another write (or shutdown), which stalls large
        // uploads on the peer's read timeout. Flush every chunk.
        let written = match writer.write_all(&buf[..n]).await {
            Ok(()) => writer.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            let _ = writer.shutdown().await;
            // The write half is gone (for example the remote reset its read
            // side while a response is still streaming). Discard the rest of
            // this direction until EOF/error so the app can finish uploading
            // and the reverse pump can deliver the response, instead of
            // tearing both sockets down. Drained bytes still count as
            // activity so the idle watch doesn't fire during a drain.
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) | Err(_) => return PumpEnd::Sink(e),
                    Ok(_) => activity.notify_one(),
                }
            }
        }
        counter.fetch_add(n as u64, Ordering::Relaxed);
        if sent {
            crate::traffic::add_sent(n as u64);
        } else {
            crate::traffic::add_recv(n as u64);
        }
        activity.notify_one();
    }
}

/// Resolve after `idle` without any activity notification.
async fn idle_watch(activity: &tokio::sync::Notify, idle: Duration) {
    loop {
        let sleep = tokio::time::sleep(idle);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => return,
            _ = activity.notified() => {}
        }
    }
}

/// Result of inspecting the first bytes of a TCP flow.
enum ClientHelloProbe {
    NeedMore,
    NotTls,
    Complete(Option<String>),
}

fn be16_at(buf: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*buf.get(at)?, *buf.get(at + 1)?]) as usize)
}

fn parse_sni_extension(data: &[u8]) -> Option<String> {
    let list_len = be16_at(data, 0)?;
    let end = (2 + list_len).min(data.len());
    let mut pos = 2usize;
    while pos + 3 <= end {
        let name_type = data[pos];
        let name_len = be16_at(data, pos + 1)?;
        let name_start = pos + 3;
        let name_end = name_start.checked_add(name_len)?;
        if name_end > end {
            return None;
        }
        if name_type == 0 {
            let name = std::str::from_utf8(&data[name_start..name_end]).ok()?;
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            if !name.is_empty() {
                return Some(name);
            }
        }
        pos = name_end;
    }
    None
}

fn parse_client_hello_sni(handshake: &[u8]) -> Option<String> {
    // handshake starts at the handshake type byte (0x01)
    if handshake.first().copied() != Some(0x01) || handshake.len() < 4 {
        return None;
    }
    let body_len =
        ((handshake[1] as usize) << 16) | ((handshake[2] as usize) << 8) | handshake[3] as usize;
    let body = handshake.get(4..4 + body_len)?;
    let mut pos = 0usize;
    // legacy_version (2) + random (32)
    pos = pos.checked_add(34)?;
    if pos > body.len() {
        return None;
    }
    // session_id
    let sid_len = *body.get(pos)? as usize;
    pos = pos.checked_add(1 + sid_len)?;
    if pos > body.len() {
        return None;
    }
    // cipher_suites
    let cs_len = be16_at(body, pos)?;
    pos = pos.checked_add(2 + cs_len)?;
    if pos > body.len() {
        return None;
    }
    // compression_methods
    let comp_len = *body.get(pos)? as usize;
    pos = pos.checked_add(1 + comp_len)?;
    if pos > body.len() {
        return None;
    }
    if pos == body.len() {
        return None; // no extensions
    }
    let ext_len = be16_at(body, pos)?;
    pos += 2;
    let end = (pos + ext_len).min(body.len());
    while pos + 4 <= end {
        let ext_type = be16_at(body, pos)?;
        let ext_size = be16_at(body, pos + 2)?;
        let data_start = pos + 4;
        let data_end = data_start.checked_add(ext_size)?;
        if data_end > end {
            return None;
        }
        if ext_type == 0x0000 {
            return parse_sni_extension(&body[data_start..data_end]);
        }
        pos = data_end;
    }
    None
}

fn probe_client_hello(buf: &[u8]) -> ClientHelloProbe {
    if buf.is_empty() {
        return ClientHelloProbe::NeedMore;
    }
    // TLS handshake record (content type 22).
    if buf[0] != 0x16 {
        return ClientHelloProbe::NotTls;
    }
    if buf.len() < 5 {
        return ClientHelloProbe::NeedMore;
    }
    if buf[1] != 3 {
        return ClientHelloProbe::NotTls;
    }
    let record_len = u16::from_be_bytes([buf[3], buf[4]]) as usize;
    if record_len == 0 || record_len > 16384 {
        return ClientHelloProbe::NotTls;
    }
    if buf.len() < 5 + record_len {
        return ClientHelloProbe::NeedMore;
    }
    let record = &buf[5..5 + record_len];
    if record.first().copied() != Some(0x01) {
        return ClientHelloProbe::NotTls;
    }
    ClientHelloProbe::Complete(parse_client_hello_sni(record))
}

/// Read enough of the first bytes of a flow to recognise a TLS ClientHello
/// and extract its SNI. Returns the consumed prefix so it can be replayed to
/// whichever upstream we dial. Bounded so non-TLS / stalled flows are never
/// held up for long.
async fn read_initial_for_sni(
    stream: &mut ipstack::IpStackTcpStream,
    wait: Duration,
) -> (Vec<u8>, Option<String>) {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match probe_client_hello(&buf) {
            ClientHelloProbe::NeedMore => {}
            ClientHelloProbe::NotTls => return (buf, None),
            ClientHelloProbe::Complete(sni) => return (buf, sni),
        }
        if buf.len() >= 5 + 16384 {
            return (buf, None);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return (buf, None);
        }
        match tokio::time::timeout(remaining, stream.read(&mut tmp)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return (buf, None),
            Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
        }
    }
}

async fn relay_direct_prefixed(
    mut stream: ipstack::IpStackTcpStream,
    addr: SocketAddr,
    prefix: &[u8],
    label: &str,
) -> std::io::Result<()> {
    let mut remote = marked_tcp_connect(addr).await?;
    if !prefix.is_empty() {
        remote.write_all(prefix).await?;
        remote.flush().await?;
        crate::traffic::add_sent(prefix.len() as u64);
    }
    relay_tcp_labeled(&mut stream, remote, label).await
}

async fn handle_tcp(mut stream: ipstack::IpStackTcpStream, ctx: Ctx) {
    let peer = stream.peer_addr();
    let port = peer.port();
    let Some(dest) = resolve_dest(peer, &ctx.pool, &ctx.router) else {
        tracing::debug!("TUN TCP {}: fake IP expired, dropping", peer);
        return;
    };
    tracing::debug!("TUN TCP {} -> {:?}", peer, dest);
    let result = match dest {
        Dest::Tunnel(host) => match dial_gate_retry(&ctx, &host, port).await {
            Ok(remote) => {
                tracing::debug!("TUN TCP {} -> gate {}:{} connected", peer, host, port);
                relay_tcp_labeled(
                    &mut stream,
                    remote,
                    &format!("{} -> gate {}:{}", peer, host, port),
                )
                .await
            }
            Err(e) => {
                throttled_debug(format_args!(
                    "TUN TCP {} -> gate {}:{}: {}",
                    peer, host, port, e
                ));
                return;
            }
        },
        Dest::DirectAddr(addr) => {
            // A real-IP flow may still belong to an allowlisted hostname when
            // the app used cached DNS / DoH instead of our fake-IP resolver
            // (macOS mDNSResponder and app-level caches are common sources).
            // For HTTPS, peek at the ClientHello SNI before choosing a path so
            // allowlisted sites never get dialed directly by mistake.
            let (prefix, sni) = if port == 443 {
                let (prefix, sni) =
                    read_initial_for_sni(&mut stream, Duration::from_millis(1500)).await;
                if let Some(host) = &sni {
                    tracing::debug!(
                        "TUN TCP {} -> {}:443 TLS SNI {} (allowlisted={})",
                        peer,
                        addr,
                        host,
                        ctx.router.should_proxy(host)
                    );
                }
                (prefix, sni)
            } else {
                (Vec::new(), None)
            };
            if let Some(host) = sni {
                if ctx.router.should_proxy(&host) {
                    match dial_gate_retry(&ctx, &host, port).await {
                        Ok(mut remote) => {
                            let write_res = if prefix.is_empty() {
                                Ok(())
                            } else {
                                let flushed = match remote.write_all(&prefix).await {
                                    Ok(()) => remote.flush().await,
                                    Err(e) => Err(e),
                                };
                                flushed.map(|_| {
                                    crate::traffic::add_sent(prefix.len() as u64);
                                })
                            };
                            match write_res {
                                Ok(()) => {
                                    relay_tcp_labeled(
                                        &mut stream,
                                        remote,
                                        &format!("{} -> gate {}:{} (SNI)", peer, host, port),
                                    )
                                    .await
                                }
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => {
                            throttled_debug(format_args!(
                                "TUN TCP {} -> gate {}:{} (SNI): {}",
                                peer, host, port, e
                            ));
                            return;
                        }
                    }
                } else {
                    let label = format!("{} -> direct {} ({})", peer, addr, host);
                    match relay_direct_prefixed(stream, addr, &prefix, &label).await {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            tracing::debug!("TUN TCP {}: {}", label, e);
                            return;
                        }
                    }
                }
            } else {
                let label = format!("{} -> direct {}", peer, addr);
                match relay_direct_prefixed(stream, addr, &prefix, &label).await {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        tracing::debug!("TUN TCP {}: {}", label, e);
                        return;
                    }
                }
            }
        }
        Dest::DirectDomain(host) => {
            let Some(addr) = resolve_real_ipv4(&host, port, &ctx).await else {
                tracing::debug!("TUN TCP {} -> {}: resolution failed", peer, host);
                return;
            };
            let label = format!("{} -> direct {} ({})", peer, addr, host);
            match relay_direct_prefixed(stream, addr, &[], &label).await {
                Ok(()) => Ok(()),
                Err(e) => {
                    tracing::debug!("TUN TCP {}: {}", label, e);
                    return;
                }
            }
        }
    };
    if let Err(e) = result {
        tracing::debug!("TUN TCP {} session ended: {}", peer, e);
    }
}

/// One DNS session (client → one resolver). ipstack keys the session by the
/// 4-tuple, so every datagram here goes to the same resolver:53. Queries are
/// answered/forwarded concurrently: systemd-resolved multiplexes concurrent
/// lookups over one socket, and handling them serially made every query wait
/// behind the previous upstream RTT (up to the full 5 s timeout on a lost
/// datagram).
async fn dns_session(stream: ipstack::IpStackUdpStream, peer_ip: IpAddr, ctx: Ctx) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let write_task = tokio::spawn(async move {
        while let Some(resp) = rx.recv().await {
            // Single write = single packet. write_all would split an oversized
            // response into extra packets (ipstack truncates per packet).
            if writer.write(&resp).await.is_err() {
                break;
            }
        }
    });
    // Bound the number of in-flight upstream lookups per client session.
    let permits = Arc::new(tokio::sync::Semaphore::new(32));
    let mut buf = vec![0u8; UDP_BUF];
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let query = buf[..n].to_vec();
        let ctx = ctx.clone();
        let tx = tx.clone();
        let permits = permits.clone();
        let Ok(permit) = permits.clone().acquire_owned().await else {
            break;
        };
        tokio::spawn(async move {
            let _permit = permit;
            if let Some(resp) = handle_dns_query(&query, peer_ip, &ctx).await {
                let _ = tx.send(resp).await;
            }
        });
    }
    drop(tx);
    let _ = write_task.await;
}

/// UDP relay through an open gate UDP session. Destination frames carry the
/// resolved real address (the gate frame format is IP-only).
async fn relay_udp_tunnel(
    mut stream: ipstack::IpStackUdpStream,
    tunnel: GateStream,
    frame_addr: SocketAddr,
    peer: SocketAddr,
) {
    let (mut tunnel_read, mut tunnel_write) = tokio::io::split(tunnel);
    let idle_for = idle_timeout();
    let idle = tokio::time::sleep(idle_for);
    tokio::pin!(idle);
    let mut buf = vec![0u8; UDP_BUF];
    let mut chunk = vec![0u8; STREAM_BUF];
    let mut pending: Vec<u8> = Vec::with_capacity(MAX_DATAGRAM * 2);
    loop {
        tokio::select! {
            _ = &mut idle => {
                tracing::debug!("TUN UDP {} idle for {:?}, closing", peer, idle_for);
                break;
            }
            result = stream.read(&mut buf) => {
                let n = match result { Ok(n) => n, Err(_) => break };
                if n == 0 { break; }
                if n > MAX_DATAGRAM { continue; }
                let frame = udp::encode_frame(frame_addr, &buf[..n]);
                let written = match tunnel_write.write_all(&frame).await {
                    Ok(()) => tunnel_write.flush().await,
                    Err(e) => Err(e),
                };
                if written.is_err() { break; }
                crate::traffic::add_sent(n as u64);
            }
            result = tunnel_read.read(&mut chunk) => {
                let n = match result { Ok(n) => n, Err(_) => break };
                if n == 0 { break; }
                pending.extend_from_slice(&chunk[..n]);
                if pending.len() > 4 * MAX_DATAGRAM {
                    tracing::debug!("TUN UDP {} frame buffer overflow", peer);
                    break;
                }
                let mut consumed_total = 0usize;
                while let Some((frame, consumed)) = udp::decode_frame(&pending[consumed_total..]) {
                    // Single write per datagram (see dns_session).
                    let _ = stream.write(&frame.payload).await;
                    crate::traffic::add_recv(frame.payload.len() as u64);
                    consumed_total += consumed;
                }
                if consumed_total > 0 {
                    pending.drain(..consumed_total);
                }
            }
        }
        idle.as_mut().reset(tokio::time::Instant::now() + idle_for);
    }
}

/// Direct UDP relay over one marked socket connected to `addr`.
async fn relay_udp_direct(
    mut stream: ipstack::IpStackUdpStream,
    sock: tokio::net::UdpSocket,
    peer: SocketAddr,
) {
    let idle_for = idle_timeout();
    let idle = tokio::time::sleep(idle_for);
    tokio::pin!(idle);
    let mut buf = vec![0u8; UDP_BUF];
    let mut reply = vec![0u8; UDP_BUF];
    loop {
        tokio::select! {
            _ = &mut idle => {
                tracing::debug!("TUN UDP {} idle for {:?}, closing", peer, idle_for);
                break;
            }
            result = stream.read(&mut buf) => {
                let n = match result { Ok(n) => n, Err(_) => break };
                if n == 0 { break; }
                if sock.send(&buf[..n]).await.is_err() { break; }
                crate::traffic::add_sent(n as u64);
            }
            result = sock.recv(&mut reply) => {
                let n = match result { Ok(n) => n, Err(_) => break };
                if n == 0 { continue; }
                // Single write per datagram (see dns_session).
                let _ = stream.write(&reply[..n]).await;
                crate::traffic::add_recv(n as u64);
            }
        }
        idle.as_mut().reset(tokio::time::Instant::now() + idle_for);
    }
}

async fn handle_udp(stream: ipstack::IpStackUdpStream, ctx: Ctx) {
    let peer = stream.peer_addr();
    if peer.port() == 53 {
        dns_session(stream, peer.ip(), ctx).await;
        return;
    }
    let port = peer.port();
    let Some(dest) = resolve_dest(peer, &ctx.pool, &ctx.router) else {
        tracing::debug!("TUN UDP {}: fake IP expired, dropping", peer);
        return;
    };
    match dest {
        Dest::Tunnel(host) => {
            let Some(frame_addr) = resolve_real_ipv4(&host, port, &ctx).await else {
                tracing::debug!("TUN UDP {} -> {}: resolution failed", peer, host);
                return;
            };
            match dial_udp_retry(&ctx).await {
                Ok(tunnel) => relay_udp_tunnel(stream, tunnel, frame_addr, peer).await,
                Err(e) => throttled_debug(format_args!("TUN UDP {} -> gate {}: {}", peer, host, e)),
            }
        }
        Dest::DirectAddr(addr) => match marked_udp_socket(addr)
            .and_then(|s| tokio::net::UdpSocket::from_std(s).map_err(|e| e))
        {
            Ok(sock) => relay_udp_direct(stream, sock, peer).await,
            Err(e) => tracing::debug!("TUN UDP {} -> direct {}: {}", peer, addr, e),
        },
        Dest::DirectDomain(host) => {
            let Some(addr) = resolve_real_ipv4(&host, port, &ctx).await else {
                tracing::debug!("TUN UDP {} -> {}: resolution failed", peer, host);
                return;
            };
            match marked_udp_socket(addr).and_then(|s| tokio::net::UdpSocket::from_std(s)) {
                Ok(sock) => relay_udp_direct(stream, sock, peer).await,
                Err(e) => tracing::debug!("TUN UDP {} -> direct {} ({}): {}", peer, addr, host, e),
            }
        }
    }
}

/// Answer one ICMP echo request; drop everything else. The ipstack
/// `send` swaps src/dst and stamps the protocol, so only the ICMP header
/// (type 0 + fresh checksum) needs building here.
fn handle_unknown(u: &ipstack::IpStackUnknownTransport) {
    if !u.src_addr().is_ipv4() || u.ip_protocol() != ipstack::IpNumber::ICMP {
        return;
    }
    let payload = u.payload();
    if payload.len() < 8 || payload[0] != 8 {
        return; // echo request only (type 8)
    }
    let mut reply = payload.to_vec();
    reply[0] = 0; // echo reply
    reply[2] = 0;
    reply[3] = 0;
    let checksum = icmp_checksum(&reply);
    reply[2..4].copy_from_slice(&checksum.to_be_bytes());
    let _ = u.send(reply);
}

fn icmp_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut chunks = data.chunks_exact(2);
    for c in &mut chunks {
        sum += u16::from_be_bytes([c[0], c[1]]) as u32;
    }
    if let Some(last) = chunks.remainder().first() {
        sum += (*last as u32) << 8;
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

fn ipstack_config() -> ipstack::IpStackConfig {
    let mut config = ipstack::IpStackConfig::default();
    config.mtu(1500).expect("1500 is a valid MTU");
    // Keep ipstack on raw IP packets. The macOS utun's 4-byte address-family
    // header is already stripped/prepended by the tun crate's posix reader
    // and writer when PlatformConfig::packet_information is enabled, so
    // asking ipstack for packet_information too double-encodes every packet
    // (macOS TUN saw packets with an extra 4 bytes -> health probes and DNS
    // failed -> "Tunnel server unreachable").
    config.packet_information = false;
    let mut tcp_config = ipstack::TcpConfig::default();
    tcp_config.options = Some(vec![ipstack::TcpOptions::MaximumSegmentSize(1460)]);
    // ipstack defaults to a 16 KiB receive buffer and 16 KiB unacked limit.
    // The stack terminates the app's TCP connection locally, but the receive
    // buffer also bounds the advertised window (16 KiB → window scale 0) and
    // the data channel holds only two 8 KiB chunks: with the relay feeding
    // real network latency the window closes constantly and every refill
    // costs a local ACK/window-update round trip. Larger buffers advertise a
    // scaled window and keep a full pipe.
    tcp_config.read_buffer_size = 256 * 1024;
    tcp_config.max_unacked_bytes = 512 * 1024;
    // Default is 60 s and fires a TCP RST even when the connection is
    // healthy: a request whose response takes longer than a minute to start
    // (long model/API calls, SSE) was reset under the app, which surfaces as
    // "ECONNRESET: The socket connection was closed unexpectedly". Keep the
    // stack's timeout above relay_tcp's idle teardown so idle connections
    // get a graceful FIN from the relay instead of a RST from here.
    tcp_config.timeout = idle_timeout() + Duration::from_secs(120);
    config.with_tcp_config(tcp_config);
    config.udp_timeout(Duration::from_secs(120));
    config
}

/// Run the accept loop over any AsyncRead+AsyncWrite device — the real TUN
/// device in production, a tokio duplex pair in tests.
fn spawn_engine<D>(
    device: D,
    ctx: Ctx,
    stop_flag: Arc<AtomicBool>,
    stop: Arc<Notify>,
) -> JoinHandle<()>
where
    D: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut stack = ipstack::IpStack::new(ipstack_config(), device);
        loop {
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            let accepted = tokio::select! {
                _ = stop.notified() => break,
                a = stack.accept() => a,
            };
            let stream = match accepted {
                Ok(s) => s,
                Err(e) => {
                    tracing::debug!("TUN accept ended: {}", e);
                    break;
                }
            };
            match stream {
                ipstack::IpStackStream::Tcp(tcp) => {
                    let c = ctx.clone();
                    tokio::spawn(async move { handle_tcp(tcp, c).await });
                }
                ipstack::IpStackStream::Udp(udp) => {
                    let c = ctx.clone();
                    tokio::spawn(async move { handle_udp(udp, c).await });
                }
                ipstack::IpStackStream::UnknownTransport(u) => handle_unknown(&u),
                ipstack::IpStackStream::UnknownNetwork(_) => {}
            }
        }
    })
}

async fn resolve_gate_ip(gate_server_hint: Option<&str>) -> Option<Ipv4Addr> {
    let hint = gate_server_hint?.trim().to_string();
    if hint.is_empty() {
        return None;
    }
    if let Ok(ip) = hint.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        };
    }
    let resolved = tokio::net::lookup_host((hint.as_str(), 443))
        .await
        .map(|addrs| addrs.collect::<Vec<_>>());
    match resolved {
        Ok(addrs) => addrs.iter().find_map(|a| match a.ip() {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        }),
        Err(e) => {
            tracing::warn!("TUN: cannot resolve gate server {} ({})", hint, e);
            None
        }
    }
}

/// Live TUN service: the engine task plus the routing state to undo on stop.
pub struct TunService {
    handle: Option<JoinHandle<()>>,
    stop_flag: Arc<AtomicBool>,
    stop: Arc<Notify>,
    gate_route: Option<GateRoute>,
    refresh_handle: Option<JoinHandle<()>>,
}

impl TunService {
    /// Start the TUN device, routing and engine. `gate_server_hint` is the
    /// gate server host/IP from the live gate config; it is resolved to an
    /// IP *before* routes change so the /32 exception can be installed.
    /// Errors are plain strings; the caller wraps them with the
    /// `tun_not_applied:` failure code the frontend understands.
    pub async fn start(
        router: Arc<DomainRouter>,
        gate: SharedGateConfig,
        gate_server_hint: Option<String>,
    ) -> Result<Self, String> {
        let gate_ip = resolve_gate_ip(gate_server_hint.as_deref()).await;
        let upstream_dns = routes::resolv_conf_server();

        #[cfg(target_os = "linux")]
        {
            let mut tun_config = tun::Configuration::default();
            tun_config
                .tun_name(routes::TUN_NAME)
                .address(routes::TUN_DEVICE_ADDR)
                .netmask(routes::TUN_NETMASK)
                .mtu(1500)
                .up();
            tun_config.platform_config(|p| {
                // Never exit the process on missing privileges: let creation
                // fail with an error the UI can show instead.
                p.ensure_root_privileges(false);
            });
            let device = tun::create_as_async(&tun_config).map_err(|e| {
                format!(
                    "cannot create TUN device {} ({}) — tunnel mode needs administrator/root privileges",
                    routes::TUN_NAME, e
                )
            })?;
            let saved = routes::apply(routes::TUN_NAME, gate_ip)?;
            let gate_route = GateRoute::new(saved, gate_server_hint.clone());
            tracing::info!(
                "TUN mode up: {} ({}/30), gate exception {:?}, upstream DNS {:?}",
                routes::TUN_NAME,
                routes::TUN_ADDR,
                gate_ip,
                upstream_dns
            );
            let ctx = Ctx {
                router,
                gate,
                pool: Arc::new(FakeIpPool::default()),
                upstream_dns,
                gate_route: Some(gate_route.clone()),
            };
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(Notify::new());
            let refresh_handle = spawn_gate_route_refresh(ctx.clone());
            let handle = spawn_engine(device, ctx, stop_flag.clone(), stop.clone());
            return Ok(Self {
                handle: Some(handle),
                stop_flag,
                stop,
                gate_route: Some(gate_route),
                refresh_handle: Some(refresh_handle),
            });
        }

        #[cfg(target_os = "macos")]
        {
            let mut tun_config = tun::Configuration::default();
            // Do NOT set tun_name here. macOS utun devices are kernel-assigned
            // (utunN). tun 0.8 parses the numeric suffix; passing "utun" with no
            // number fails with "cannot parse integer from empty string". Leaving
            // it unset makes the crate request a free unit from the kernel, and we
            // read the real name back below.
            tun_config.mtu(1500);
            tun_config.platform_config(|p| {
                // utun always carries the 4-byte address-family header; the
                // tun crate's posix reader/writer strips and prepends it, so
                // ipstack sees raw IP packets (packet_information false).
                p.packet_information(true);
                p.enable_routing(false);
            });
            let device = tun::create_as_async(&tun_config).map_err(|e| {
                let msg = e.to_string();
                let lower = msg.to_lowercase();
                if lower.contains("permission denied")
                    || lower.contains("operation not permitted")
                    || lower.contains("not permitted")
                    || lower.contains("eacces")
                    || lower.contains("eperm")
                {
                    format!(
                        "cannot create utun device ({msg}) — tunnel mode needs administrator privileges"
                    )
                } else {
                    format!("cannot create utun device ({msg})")
                }
            })?;
            let tun_name = {
                use tun::AbstractDevice;
                device
                    .tun_name()
                    .map_err(|e| format!("cannot read utun interface name: {e}"))?
            };
            let saved = routes::apply(&tun_name, gate_ip)?;
            tracing::info!("TUN route snapshot: {}", routes::route_snapshot(&saved));
            let gate_route = GateRoute::new(saved, gate_server_hint.clone());
            tracing::info!(
                "TUN mode up: {} ({}/30), gate exception {:?}, upstream DNS {:?}",
                tun_name,
                routes::TUN_ADDR,
                gate_ip,
                upstream_dns
            );
            let ctx = Ctx {
                router,
                gate,
                pool: Arc::new(FakeIpPool::default()),
                upstream_dns,
                gate_route: Some(gate_route.clone()),
            };
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(Notify::new());
            let refresh_handle = spawn_gate_route_refresh(ctx.clone());
            let handle = spawn_engine(device, ctx, stop_flag.clone(), stop.clone());
            return Ok(Self {
                handle: Some(handle),
                stop_flag,
                stop,
                gate_route: Some(gate_route),
                refresh_handle: Some(refresh_handle),
            });
        }

        #[cfg(target_os = "windows")]
        {
            let dll = routes::wintun_path()?;
            let mut tun_config = tun::Configuration::default();
            tun_config.tun_name(routes::TUN_NAME).mtu(1500).metric(1);
            tun_config.platform_config(|p| {
                p.wintun_file(dll.as_os_str().to_os_string());
                // Address/routes/DNS are configured by routes::apply, so the
                // adapter may not have an IPv4 interface yet.
                p.wait_for_interfaces(false, false, Duration::from_secs(5));
            });
            let device = tun::create_as_async(&tun_config).map_err(|e| {
                format!(
                    "cannot create Wintun adapter {} ({}) — tunnel mode needs administrator privileges",
                    routes::TUN_NAME, e
                )
            })?;
            let saved = routes::apply(routes::TUN_NAME, gate_ip)?;
            let gate_route = GateRoute::new(saved, gate_server_hint.clone());
            tracing::info!(
                "TUN mode up: {} ({}/30), gate exception {:?}, upstream DNS {:?}",
                routes::TUN_NAME,
                routes::TUN_ADDR,
                gate_ip,
                upstream_dns
            );
            let ctx = Ctx {
                router,
                gate,
                pool: Arc::new(FakeIpPool::default()),
                upstream_dns,
                gate_route: Some(gate_route.clone()),
            };
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(Notify::new());
            let refresh_handle = spawn_gate_route_refresh(ctx.clone());
            let handle = spawn_engine(device, ctx, stop_flag.clone(), stop.clone());
            return Ok(Self {
                handle: Some(handle),
                stop_flag,
                stop,
                gate_route: Some(gate_route),
                refresh_handle: Some(refresh_handle),
            });
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (router, gate, upstream_dns, gate_ip);
            Err("tunnel mode is not available on this platform".to_string())
        }
    }

    /// Stop the engine task, then restore the original routing layout.
    /// Best-effort by design: a restore failure is logged by the caller but
    /// must never block connection teardown.
    pub async fn stop(&mut self) -> Result<(), String> {
        if let Some(refresh) = self.refresh_handle.take() {
            refresh.abort();
            let _ = refresh.await;
        }
        self.stop_flag.store(true, Ordering::Relaxed);
        self.stop.notify_waiters();
        self.stop.notify_one();
        if let Some(handle) = self.handle.take() {
            handle.abort();
            let _ = handle.await;
        }
        if let Some(route) = self.gate_route.take() {
            route.restore().await?;
        }
        Ok(())
    }
}

/// Best-effort cleanup of routing left behind by a crashed run. Called from
/// the crash-sentinel paths in `lib.rs`; synchronous on purpose.
pub fn cleanup_stale_routes() -> Result<(), String> {
    routes::cleanup_stale()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn router() -> Arc<DomainRouter> {
        Arc::new(DomainRouter::new(vec!["google.com".to_string()], vec![]))
    }

    #[test]
    fn idle_timeouts_allow_long_streaming_calls() {
        assert_eq!(IDLE_TIMEOUT, Duration::from_secs(1800));
        assert_eq!(GAMING_IDLE_TIMEOUT, Duration::from_secs(3600));
    }

    /// Models tokio-rustls: poll_write accepts plaintext into an internal
    /// buffer and returns Ready, while only poll_flush drains it to the wire.
    struct FlushOnlyWriter<S> {
        inner: S,
        pending: Vec<u8>,
    }

    impl<S: AsyncRead + Unpin> AsyncRead for FlushOnlyWriter<S> {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
        }
    }

    impl<S: AsyncWrite + Unpin> AsyncWrite for FlushOnlyWriter<S> {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            self.pending.extend_from_slice(buf);
            std::task::Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let this = self.get_mut();
            while !this.pending.is_empty() {
                match std::pin::Pin::new(&mut this.inner).poll_write(cx, &this.pending) {
                    std::task::Poll::Ready(Ok(0)) => {
                        return std::task::Poll::Ready(Err(std::io::ErrorKind::WriteZero.into()));
                    }
                    std::task::Poll::Ready(Ok(n)) => {
                        this.pending.drain(..n);
                    }
                    std::task::Poll::Ready(Err(e)) => return std::task::Poll::Ready(Err(e)),
                    std::task::Poll::Pending => return std::task::Poll::Pending,
                }
            }
            std::pin::Pin::new(&mut this.inner).poll_flush(cx)
        }

        fn poll_shutdown(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn relay_tcp_flushes_buffered_writes_without_waiting_for_more_data() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(relay_tcp(
            relay_a,
            FlushOnlyWriter {
                inner: relay_b,
                pending: Vec::new(),
            },
        ));

        app.write_all(b"request").await.unwrap();
        let mut buf = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_secs(2), peer.read(&mut buf))
            .await
            .expect("relay must flush after each write; data was left buffered")
            .unwrap();
        assert_eq!(&buf[..n], b"request");

        app.shutdown().await.unwrap();
        peer.shutdown().await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), relay).await;
    }

    struct BrokenWrite<S>(S);

    impl<S: AsyncRead + Unpin> AsyncRead for BrokenWrite<S> {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.0).poll_read(cx, buf)
        }
    }

    impl<S: Unpin> AsyncWrite for BrokenWrite<S> {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "write side closed",
            )))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }

        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn relay_tcp_drains_upload_when_remote_write_side_closes() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(relay_tcp(relay_a, BrokenWrite(relay_b)));

        // The upload write side fails as soon as the relay forwards the
        // request, while the peer still streams a response back.
        app.write_all(b"request").await.unwrap();
        peer.write_all(b"response").await.unwrap();
        peer.shutdown().await.unwrap();

        let mut buf = [0u8; 64];
        let mut resp = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let n = app.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                resp.extend_from_slice(&buf[..n]);
            }
        })
        .await
        .expect("response must survive an upload write failure");
        assert_eq!(resp, b"response");

        app.shutdown().await.unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(2), relay)
            .await
            .expect("relay should end once the upload half closes")
            .unwrap();
        assert!(outcome.is_err(), "the failed upload is still reported");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn relay_tcp_propagates_half_close_and_keeps_reverse_open() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(relay_tcp(relay_a, relay_b));

        // App sends its request, then half-closes (like an HTTP client that
        // is done writing). The peer reads to EOF, then responds.
        app.write_all(b"request").await.unwrap();
        app.shutdown().await.unwrap();

        let mut buf = [0u8; 64];
        let mut got = Vec::new();
        loop {
            let n = peer.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        assert_eq!(got, b"request");

        peer.write_all(b"response").await.unwrap();
        peer.shutdown().await.unwrap();

        // The app still receives the full response, then a clean EOF. With
        // first-EOF-kills-both semantics this read got shutdown/reset, and
        // apps reported it as ECONNRESET mid-response.
        let mut resp = Vec::new();
        loop {
            let n = app.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            resp.extend_from_slice(&buf[..n]);
        }
        assert_eq!(resp, b"response");
        relay.await.unwrap().unwrap();
    }

    #[test]
    fn dest_prefers_tunnel_for_allowlisted_fake_ip() {
        let pool = FakeIpPool::default();
        let fake = pool.alloc("www.google.com");
        let peer: SocketAddr = (fake, 443).into();
        assert_eq!(
            resolve_dest(peer, &pool, &router()),
            Some(Dest::Tunnel("www.google.com".to_string()))
        );
    }

    #[test]
    fn dest_direct_domain_for_bypassed_fake_ip() {
        let pool = FakeIpPool::default();
        let fake = pool.alloc("example.com");
        let peer: SocketAddr = (fake, 80).into();
        assert_eq!(
            resolve_dest(peer, &pool, &router()),
            Some(Dest::DirectDomain("example.com".to_string()))
        );
    }

    #[test]
    fn dest_expired_fake_ip_is_dropped() {
        let pool = FakeIpPool::default();
        let peer: SocketAddr = (Ipv4Addr::new(198, 18, 9, 9), 443).into();
        assert_eq!(resolve_dest(peer, &pool, &router()), None);
    }

    #[test]
    fn dest_learned_real_ip_tunnels_when_allowlisted() {
        let pool = FakeIpPool::default();
        pool.learn_real("www.google.com", Ipv4Addr::new(142, 250, 1, 1));
        let peer: SocketAddr = (Ipv4Addr::new(142, 250, 1, 1), 443).into();
        assert_eq!(
            resolve_dest(peer, &pool, &router()),
            Some(Dest::Tunnel("www.google.com".to_string()))
        );
        let plain: SocketAddr = (Ipv4Addr::new(93, 184, 216, 34), 80).into();
        assert_eq!(
            resolve_dest(plain, &pool, &router()),
            Some(Dest::DirectAddr(plain))
        );
    }

    #[test]
    fn upstream_selection_skips_gateway_and_fake_range() {
        let fallback = Some(Ipv4Addr::new(127, 0, 0, 53));
        assert_eq!(
            upstream_for(IpAddr::V4(TUN_DNS_ADDR), fallback),
            Ipv4Addr::new(127, 0, 0, 53)
        );
        assert_eq!(
            upstream_for(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 5)), fallback),
            Ipv4Addr::new(127, 0, 0, 53)
        );
        assert_eq!(
            upstream_for(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 53)), fallback),
            Ipv4Addr::new(127, 0, 0, 53)
        );
        assert_eq!(
            upstream_for(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), fallback),
            Ipv4Addr::new(8, 8, 8, 8)
        );
        assert_eq!(
            upstream_for(IpAddr::V4(TUN_DNS_ADDR), None),
            Ipv4Addr::new(1, 1, 1, 1)
        );
    }

    #[test]
    fn gate_ip_stays_pinned_while_dns_still_returns_it() {
        let pinned = Ipv4Addr::new(172, 86, 107, 142);
        let other = Ipv4Addr::new(172, 86, 107, 143);
        assert_eq!(choose_gate_ip(Some(pinned), &[other, pinned]), Some(pinned));
    }

    #[test]
    fn gate_ip_moves_when_dns_rotation_drops_old_address() {
        let old = Ipv4Addr::new(172, 86, 107, 142);
        let new = Ipv4Addr::new(172, 86, 107, 200);
        let other = Ipv4Addr::new(172, 86, 107, 201);
        assert_eq!(choose_gate_ip(Some(old), &[new, other]), Some(new));
        assert_eq!(choose_gate_ip(None, &[new, other]), Some(new));
        assert_eq!(choose_gate_ip(Some(old), &[]), None);
    }

    #[tokio::test]
    async fn gate_dial_retries_transient_failures() {
        use crate::config::GateConfig;
        use crate::gate::manager::SharedGateConfig;
        use std::sync::atomic::AtomicUsize;

        let gate: SharedGateConfig = Arc::new(tokio::sync::RwLock::new(Some(GateConfig {
            password: "pw".to_string(),
            server: "127.0.0.1".to_string(),
            port: 443,
            sni: "localhost".to_string(),
            device_identity_id: None,
        })));
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_for_dial = attempts.clone();
        let result = retry_gate_dial(&gate, None, "test", move |_config| {
            let attempts = attempts_for_dial.clone();
            async move {
                let attempt = attempts.fetch_add(1, Ordering::Relaxed);
                if attempt < 2 {
                    Err(crate::error::HaioError::Tunnel(format!(
                        "transient {attempt}"
                    )))
                } else {
                    let (stream, _peer) = tokio::io::duplex(64);
                    Ok(Box::new(stream) as GateStream)
                }
            }
        })
        .await;

        assert!(result.is_ok(), "third attempt should succeed");
        assert_eq!(attempts.load(Ordering::Relaxed), 3);
    }

    fn client_hello_record(host: &str) -> Vec<u8> {
        let mut ext_payload = Vec::new();
        let name_len = host.len();
        let list_len = (1 + 2 + name_len) as u16;
        ext_payload.extend_from_slice(&list_len.to_be_bytes());
        ext_payload.push(0); // host_name
        ext_payload.extend_from_slice(&(name_len as u16).to_be_bytes());
        ext_payload.extend_from_slice(host.as_bytes());

        let mut extensions = Vec::new();
        extensions.extend_from_slice(&0u16.to_be_bytes()); // server_name
        extensions.extend_from_slice(&(ext_payload.len() as u16).to_be_bytes());
        extensions.extend_from_slice(&ext_payload);

        let mut body = Vec::new();
        body.extend_from_slice(&[0x03, 0x03]); // legacy_version
        body.extend_from_slice(&[0u8; 32]); // random
        body.push(0); // session_id len
        body.extend_from_slice(&2u16.to_be_bytes()); // cipher_suites len
        body.extend_from_slice(&[0x13, 0x01]);
        body.push(1); // compression_methods len
        body.push(0);
        body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
        body.extend_from_slice(&extensions);

        let mut handshake = Vec::new();
        handshake.push(0x01); // ClientHello
        let len = body.len();
        handshake.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8]);
        handshake.extend_from_slice(&body);

        let mut record = Vec::new();
        record.extend_from_slice(&[0x16, 0x03, 0x01]);
        record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
        record.extend_from_slice(&handshake);
        record
    }

    #[test]
    fn parses_tls_client_hello_sni() {
        let record = client_hello_record("API.OpenAI.com");
        match probe_client_hello(&record) {
            ClientHelloProbe::Complete(sni) => assert_eq!(sni.as_deref(), Some("api.openai.com")),
            _ => panic!("expected complete ClientHello probe"),
        }
        assert!(matches!(
            probe_client_hello(&record[..6]),
            ClientHelloProbe::NeedMore
        ));
        assert!(matches!(
            probe_client_hello(b"GET / HTTP/1.1\r\n"),
            ClientHelloProbe::NotTls
        ));
    }

    #[test]
    fn icmp_checksum_matches_known_echo() {
        // id=1 seq=1, zero checksum field; RFC 1071 sample-style check.
        let mut msg = vec![8, 0, 0, 0, 0, 1, 0, 1];
        let c = icmp_checksum(&msg);
        msg[2..4].copy_from_slice(&c.to_be_bytes());
        assert_eq!(icmp_checksum(&msg), 0);
    }

    fn dns_query(name: &str, qtype: u16) -> Vec<u8> {
        let mut q = Vec::new();
        q.extend_from_slice(&0x1234u16.to_be_bytes());
        q.extend_from_slice(&0x0100u16.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q.extend_from_slice(&0u16.to_be_bytes());
        q.extend_from_slice(&0u16.to_be_bytes());
        q.extend_from_slice(&0u16.to_be_bytes());
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q
    }

    fn udp_packet(src_port: u16, payload: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        etherparse::PacketBuilder::ipv4([172, 19, 0, 2], [172, 19, 0, 1], 64)
            .udp(src_port, 53)
            .write(&mut raw, payload)
            .expect("packet build");
        raw
    }

    /// Read one UDP payload from the duplex device, tolerating the packet
    /// arriving in several reads.
    async fn read_udp_payload(
        peer: &mut (impl AsyncRead + Unpin),
        timeout: Duration,
    ) -> Option<Vec<u8>> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut acc: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 65535];
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline - tokio::time::Instant::now();
            match tokio::time::timeout(remaining, peer.read(&mut buf)).await {
                Ok(Ok(0)) => return None,
                Ok(Ok(n)) => {
                    acc.extend_from_slice(&buf[..n]);
                    if let Ok(sliced) = etherparse::SlicedPacket::from_ip(&acc) {
                        if let Some(etherparse::TransportSlice::Udp(u)) = sliced.transport {
                            return Some(u.payload().to_vec());
                        }
                    }
                }
                _ => return None,
            }
        }
        None
    }

    #[tokio::test]
    async fn engine_answers_dns_over_duplex_device() {
        let (mut app_side, device_side) = tokio::io::duplex(65536);
        let ctx = Ctx {
            router: router(),
            gate: Arc::new(tokio::sync::RwLock::new(None)),
            pool: Arc::new(FakeIpPool::default()),
            upstream_dns: None,
            gate_route: None,
        };
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(Notify::new());
        let handle = spawn_engine(device_side, ctx, stop_flag.clone(), stop.clone());

        // A query for an allowlisted name → one fake-IP answer.
        let query = dns_query("www.google.com", dns::QTYPE_A);
        app_side
            .write_all(&udp_packet(53000, &query))
            .await
            .expect("write query");
        let resp = read_udp_payload(&mut app_side, Duration::from_secs(3))
            .await
            .expect("dns response");
        assert_eq!(u16::from_be_bytes([resp[6], resp[7]]), 1, "ANCOUNT");
        let answers = dns::parse_a_records(&resp);
        assert_eq!(answers.len(), 1);
        assert!(
            is_fake_ip(answers[0]),
            "answer must be a fake IP: {:?}",
            answers[0]
        );

        // AAAA for the same name → empty NOERROR (forces IPv4 fallback).
        let query6 = dns_query("www.google.com", dns::QTYPE_AAAA);
        app_side
            .write_all(&udp_packet(53001, &query6))
            .await
            .expect("write query6");
        let resp6 = read_udp_payload(&mut app_side, Duration::from_secs(3))
            .await
            .expect("dns response6");
        assert_eq!(
            u16::from_be_bytes([resp6[6], resp6[7]]),
            0,
            "ANCOUNT must be 0"
        );

        stop_flag.store(true, Ordering::Relaxed);
        stop.notify_waiters();
        handle.abort();
    }

    /// Full-duplex relay: both directions must make progress at once.
    /// (The old serialized select stalled one side while the other's
    /// write_all was blocked.)
    #[tokio::test]
    async fn relay_tcp_moves_both_directions_concurrently() {
        let (c, a) = tokio::io::duplex(8 * 1024);
        let (b, s) = tokio::io::duplex(8 * 1024);
        let (mut cr, mut cw) = tokio::io::split(c);
        let (mut sr, mut sw) = tokio::io::split(s);
        let relay = tokio::spawn(relay_tcp(a, b));

        let up = vec![0xA5u8; 96 * 1024];
        let down = vec![0x5Au8; 96 * 1024];
        let mut got_up = vec![0u8; up.len()];
        let mut got_down = vec![0u8; down.len()];

        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::try_join!(
                async {
                    cw.write_all(&up).await?;
                    cw.flush().await
                },
                async {
                    sw.write_all(&down).await?;
                    sw.flush().await
                },
                sr.read_exact(&mut got_up),
                cr.read_exact(&mut got_down),
            )
        })
        .await
        .expect("full-duplex relay stalled")
        .expect("relay I/O failed");

        assert_eq!(got_up, up);
        assert_eq!(got_down, down);
        relay.abort();
    }
}

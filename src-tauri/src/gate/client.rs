//! In-process HaioGate tunnel protocol client.
//!
//! Replaces the bundled legacy child process: no binary is written to disk,
//! no process is spawned, no SOCKS5 hop exists. One TLS connection carries
//! exactly one tunnelled session (the protocol cannot be multiplexed), so a
//! new `dial` per outbound connection is the intended usage. TLS sessions are
//! resumed across connections via a shared session cache to keep handshake
//! cost down (see AV-HARDENING-PLAN.md §5.3).
//!
//! Wire format (client → server, immediately after the TLS handshake):
//!
//! ```text
//! hex(SHA224(password))   56 bytes, lowercase ASCII hex
//! CRLF
//! CMD                     0x01 = CONNECT
//! SOCKS5.ADDR             ATYP + ADDR + PORT(2, big-endian), no separator
//! CRLF
//! <payload>
//! ```
//!
//! Note there is no CRLF between CMD and the address — an extra one there
//! makes upstream gate servers reject the request as a malformed gate request and
//! fall back to their web server (verified against production).
//!
//! The server sends **no reply** — the tunnelled payload starts flowing in
//! both directions immediately after the request (verified against the
//! production gate server). Reading a "status byte" here would
//! consume the first payload byte of every stream.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

use crate::config::GateConfig;
use crate::error::HaioError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Max gate handshakes in flight at once. When an app opens many connections
/// at the same moment (parallel OpenCode sessions, browser tabs), a burst of
/// simultaneous dials makes the gate refuse part of the burst at the SYN
/// stage — wire captures showed clusters of refusals while the gate was
/// otherwise healthy. Smoothing new dials through a small limiter keeps the
/// burst rate the gate accepts; established streams are unaffected (the
/// permit is dropped as soon as the handshake returns).
const MAX_CONCURRENT_GATE_DIALS: usize = 8;
/// How long a dial may wait for a limiter slot before failing (the TUN
/// retry wrapper then backs off and tries again).
const DIAL_QUEUE_TIMEOUT: Duration = Duration::from_secs(15);

static DIAL_LIMITER: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn dial_limiter() -> Arc<Semaphore> {
    DIAL_LIMITER
        .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_GATE_DIALS)))
        .clone()
}

/// Successful tunnelled connections since process start. A non-zero value is
/// the difference between "connected" and "actually carrying traffic" — the
/// distinction support tickets kept missing.
pub static DIAL_COUNT: AtomicU64 = AtomicU64::new(0);
/// Unix timestamp (seconds) of the last successful tunnelled connection.
pub static LAST_ACTIVITY_EPOCH: AtomicI64 = AtomicI64::new(0);

/// Dials and last activity reported by the privileged TUN helper. In TUN mode
/// the real gate connections are made by the helper process, so its statics
/// — like its traffic counters — must be folded in for the GUI to tell an
/// idle tunnel from a working one.
static HELPER_DIAL_COUNT: AtomicU64 = AtomicU64::new(0);
static HELPER_LAST_ACTIVITY_EPOCH: AtomicI64 = AtomicI64::new(0);

/// Replace the helper-process dial totals (zero them when the helper exits).
pub fn set_helper_activity(dials: u64, last_activity_epoch: i64) {
    HELPER_DIAL_COUNT.store(dials, std::sync::atomic::Ordering::Relaxed);
    HELPER_LAST_ACTIVITY_EPOCH.store(last_activity_epoch, std::sync::atomic::Ordering::Relaxed);
}

/// Successful tunnelled connections in this process and the TUN helper.
pub fn total_dial_count() -> u64 {
    DIAL_COUNT.load(std::sync::atomic::Ordering::Relaxed)
        + HELPER_DIAL_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Latest successful dial timestamp from either process (epoch seconds).
pub fn latest_activity_epoch() -> i64 {
    LAST_ACTIVITY_EPOCH
        .load(std::sync::atomic::Ordering::Relaxed)
        .max(HELPER_LAST_ACTIVITY_EPOCH.load(std::sync::atomic::Ordering::Relaxed))
}

/// Gate request command: CONNECT (tunnel a TCP stream).
const CMD_CONNECT: u8 = 0x01;
/// Gate request command: UDP_ASSOCIATE (relay datagrams in framed packets).
const CMD_UDP_ASSOCIATE: u8 = 0x03;
/// SOCKS5 address type: 4-byte IPv4.
const ATYP_IPV4: u8 = 0x01;
/// SOCKS5 address type: 1-byte length + domain name.
const ATYP_DOMAIN: u8 = 0x03;
/// SOCKS5 address type: 16-byte IPv6.
const ATYP_IPV6: u8 = 0x04;

/// The tunnelled stream: a TLS stream boxed for use with `copy_bidirectional`.
pub trait GateStreamImpl: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> GateStreamImpl for T {}
pub type GateStream = Box<dyn GateStreamImpl>;

/// Build the rustls client config, matching the contract the upstream gate expects
/// configured for the upstream gate:
/// - certificate verification on, against `sni` (not `remote_addr`)
/// - ALPN `["h2", "http/1.1"]`
/// - TLS session resumption enabled for password-only credentials
/// - client certificate + key for device-lock credentials
///
/// Native cert stores (Windows: system store) provide the roots.
fn build_tls_config(identity: Option<&str>) -> crate::error::Result<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    let loaded = rustls_native_certs::load_native_certs();
    for cert in loaded.certs {
        if let Err(e) = roots.add(cert) {
            tracing::warn!("Skipping unparseable root certificate: {}", e);
        }
    }
    if roots.is_empty() {
        for err in &loaded.errors {
            tracing::error!("Native certificate store error: {}", err);
        }
        return Err(HaioError::Tunnel(
            "No trusted root certificates available on this system".into(),
        ));
    }

    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    let mut config = match identity {
        Some(identity_id) => {
            let material = crate::device::identity::material(identity_id).ok_or_else(|| {
                HaioError::Tunnel(
                    "The enrolled device certificate is not loaded; re-enroll this device".into(),
                )
            })?;
            builder
                .with_client_auth_cert(
                    material.cert_chain.clone(),
                    material.key.clone_key(),
                )
                .map_err(|e| HaioError::Tunnel(format!("Invalid device certificate: {}", e)))?
        }
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    // Session resumption is safe and useful for password-only credentials.
    // With a client certificate it is a possession-check bypass: a resumed
    // TLS 1.3 session does not re-authenticate the certificate (plan §22.1),
    // so device identities always perform a full handshake.
    config.resumption = if resumption_enabled(identity) {
        // Shared in-memory session cache: every connection skips full
        // certificate chain validation whenever the server allows resumption.
        rustls::client::Resumption::in_memory_sessions(256)
    } else {
        rustls::client::Resumption::disabled()
    };
    Ok(config)
}

fn resumption_enabled(identity: Option<&str>) -> bool {
    identity.is_none()
}

/// TLS config cache key. The device-identity generation is part of the key, so
/// a re-enrollment can never reuse a config built with the previous
/// certificate. Password-only entries (`identity == None`) share one config per
/// SNI.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TlsCacheKey {
    sni: String,
    identity: Option<String>,
    generation: u64,
}

fn tls_cache_key(sni: &str, identity: Option<&str>, generation: u64) -> TlsCacheKey {
    TlsCacheKey {
        sni: sni.to_string(),
        identity: identity.map(str::to_string),
        generation,
    }
}

fn tls_cache() -> &'static Mutex<HashMap<TlsCacheKey, Arc<rustls::ClientConfig>>> {
    static CACHE: OnceLock<Mutex<HashMap<TlsCacheKey, Arc<rustls::ClientConfig>>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_cache() -> std::sync::MutexGuard<'static, HashMap<TlsCacheKey, Arc<rustls::ClientConfig>>>
{
    tls_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The client config is cached per `(sni, device identity, generation)`: the
/// system trust store load is not free, and this is what keeps the session
/// cache effective across connections.
fn tls_config(
    sni: &str,
    identity: Option<&str>,
) -> crate::error::Result<Arc<rustls::ClientConfig>> {
    let generation = crate::device::identity::generation();
    let key = tls_cache_key(sni, identity, generation);

    {
        let mut cache = lock_cache();
        // Entries from an older identity generation can never be valid again.
        if cache.keys().any(|entry| entry.generation != generation) {
            cache.clear();
        }
        if let Some(config) = cache.get(&key) {
            return Ok(config.clone());
        }
    }

    let config = Arc::new(build_tls_config(identity)?);
    lock_cache().insert(key, config.clone());
    Ok(config)
}

/// Lowercase hex of SHA224(password) — the Gate auth token.
fn password_hex(password: &str) -> String {
    use sha2::{Digest, Sha224};
    let digest = Sha224::digest(password.as_bytes());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Append the SOCKS5 address encoding of `host:port` (ATYP + ADDR + PORT).
fn push_address(out: &mut Vec<u8>, host: &str, port: u16) {
    // CONNECT targets arrive as `[::1]`; the wire encoding carries the raw
    // address, so strip URL-style brackets before parsing. Without this the
    // parse failed and an IPv6 literal was sent as a 10-byte domain name.
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(v4) = host.parse::<std::net::Ipv4Addr>() {
        out.push(ATYP_IPV4);
        out.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = host.parse::<std::net::Ipv6Addr>() {
        out.push(ATYP_IPV6);
        out.extend_from_slice(&v6.octets());
    } else {
        out.push(ATYP_DOMAIN);
        out.push(host.len() as u8);
        out.extend_from_slice(host.as_bytes());
    }
    out.extend_from_slice(&port.to_be_bytes());
}

/// Open a tunnelled connection to `host:port` through the gate server.
///
/// Performs: TCP connect to the server → TLS handshake (SNI = `config.sni`,
/// verified) → gate request. On success the returned stream is a raw pipe to
/// `host:port`.
pub async fn dial(config: &GateConfig, host: &str, port: u16) -> crate::error::Result<GateStream> {
    open(config, CMD_CONNECT, host, port, true).await
}

/// Open a UDP relay session (`UDP_ASSOCIATE`).
///
/// The returned stream is not a pipe to a host: each direction carries
/// length-prefixed, address-tagged datagrams (see `proxy::udp`). The server
/// ignores the associate address, so `0.0.0.0:0` is used and the first frame
/// names the real destination.
pub async fn dial_udp(config: &GateConfig) -> crate::error::Result<GateStream> {
    open(config, CMD_UDP_ASSOCIATE, "0.0.0.0", 0, true).await
}

async fn open(
    config: &GateConfig,
    command: u8,
    host: &str,
    port: u16,
    track_activity: bool,
) -> crate::error::Result<GateStream> {
    // Smooth bursts of new dials (see MAX_CONCURRENT_GATE_DIALS): queue for a
    // slot instead of stampeding the gate's accept queue. The permit is held
    // only for the connect+handshake below and dropped on return.
    let limiter = dial_limiter();
    let _permit = tokio::time::timeout(DIAL_QUEUE_TIMEOUT, limiter.acquire_owned())
        .await
        .map_err(|_| HaioError::Tunnel("Timed out waiting for a gate dial slot".into()))?
        .map_err(|_| HaioError::Tunnel("Gate dial limiter closed".into()))?;

    let addr = format!("{}:{}", config.server, config.port);
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| {
            HaioError::Tunnel(format!(
                "Connect to {} timed out after {:?}",
                addr, CONNECT_TIMEOUT
            ))
        })?
        .map_err(|e| HaioError::Tunnel(format!("Connect to {} failed: {}", addr, e)))?;
    tcp.set_nodelay(true)?;

    // SNI is distinct from the dial address: it may name a CDN front. The
    // certificate is validated against this name — that is the whole point
    // of the `sni` field.
    let sni = if config.sni.is_empty() {
        &config.server
    } else {
        &config.sni
    };
    let server_name = rustls::pki_types::ServerName::try_from(sni.to_string())
        .map_err(|e| HaioError::Tunnel(format!("Invalid SNI '{}': {}", sni, e)))?;

    let connector = tokio_rustls::TlsConnector::from(tls_config(
        sni,
        config.device_identity_id.as_deref(),
    )?);
    let mut tls = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        connector.connect(server_name, tcp),
    )
    .await
    .map_err(|_| {
        HaioError::Tunnel(format!(
            "TLS handshake with {} timed out after {:?}",
            addr, HANDSHAKE_TIMEOUT
        ))
    })?
    .map_err(|e| HaioError::Tunnel(format!("TLS handshake with {} failed: {}", addr, e)))?;

    let mut request = Vec::with_capacity(56 + 2 + 1 + 1 + 1 + 256 + 2 + 2);
    request.extend_from_slice(password_hex(&config.password).as_bytes());
    request.extend_from_slice(b"\r\n");
    request.push(command);
    push_address(&mut request, host, port);
    request.extend_from_slice(b"\r\n");

    tls.write_all(&request).await?;
    tls.flush().await?;

    // No server reply: the stream is a raw pipe from here. Do not read
    // anything — the next byte belongs to the tunnelled session.

    // Health probes must not masquerade as user traffic: the UI shows these
    // counters as "your traffic moved", so only real sessions count.
    if track_activity {
        DIAL_COUNT.fetch_add(1, Ordering::Relaxed);
        LAST_ACTIVITY_EPOCH.store(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
            Ordering::Relaxed,
        );
    }

    tracing::debug!("Gate tunnel established to {}:{} (cmd {})", host, port, command);
    Ok(Box::new(tls))
}

/// Result of an *authenticated* tunnel probe.
///
/// The gate protocol sends no status byte, so a TLS handshake alone proves
/// nothing about the account: a removed/expired key falls back to the server's
/// camouflage web server and still completes TLS. This probe opens a real
/// tunnelled HTTP request and inspects the response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthProbe {
    /// The tunnelled request completed with a normal HTTP response.
    Ok,
    /// The server answered like its camouflage site: the key was refused
    /// (expired, removed, or over quota).
    Rejected,
    /// TCP/TLS could not be established.
    Unreachable,
}

/// End-to-end check: authenticate, open a tunnelled request to a tiny,
/// whitelisted endpoint, and read the status line.
///
/// `www.gstatic.com/generate_204` is used because it is already in the domain
/// list, returns no body (204) and is cheap enough to run on a user action and
/// on a slow background cadence. The 400/403 camouflage response is how a
/// refused key is distinguished from a working tunnel.
pub async fn probe_auth(config: &GateConfig) -> AuthProbe {
    const PROBE_HOST: &str = "www.gstatic.com";
    const PROBE_PATH: &str = "/generate_204";
    const READ_TIMEOUT: Duration = Duration::from_secs(6);

    let mut stream = match open(config, CMD_CONNECT, PROBE_HOST, 80, false).await {
        Ok(stream) => stream,
        Err(e) => {
            tracing::debug!("Tunnel probe could not connect: {}", e);
            return AuthProbe::Unreachable;
        }
    };

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: HaioBypass/health\r\nConnection: close\r\n\r\n",
        PROBE_PATH, PROBE_HOST
    );
    if stream.write_all(request.as_bytes()).await.is_err() || stream.flush().await.is_err() {
        return AuthProbe::Unreachable;
    }

    let mut buf = [0u8; 512];
    let read = match tokio::time::timeout(READ_TIMEOUT, stream.read(&mut buf)).await {
        Ok(Ok(0)) => {
            // TLS completed and the request was written, but the server hung
            // up without a single byte. A valid key always gets an answer from
            // the target; this is the server refusing the key and dropping us.
            return AuthProbe::Rejected;
        }
        Ok(Ok(n)) => n,
        _ => return AuthProbe::Unreachable,
    };
    let head = String::from_utf8_lossy(&buf[..read]);
    classify_probe_response(&head)
}

/// Decide what a probe response means. Split out so the mapping is unit-tested
/// without a live tunnel.
fn classify_probe_response(head: &str) -> AuthProbe {
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok());

    match status {
        // The probe asks for Google's generate_204: only a real 204 proves the
        // request reached the target through the tunnel. The camouflage site
        // answers 200/301/409/521 for a refused key, so nothing else is a pass.
        Some(204) => AuthProbe::Ok,
        Some(_) => AuthProbe::Rejected,
        None => AuthProbe::Unreachable,
    }
}

/// Cheap liveness probe for the health monitor: TCP connect + TLS handshake
/// against the configured server, then drop the connection. Validates
/// reachability and certificate validity without opening a tunnelled session.
pub async fn probe(config: &GateConfig) -> bool {
    let addr = format!("{}:{}", config.server, config.port);
    let tcp = match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr)).await {
        Ok(Ok(tcp)) => tcp,
        _ => return false,
    };
    let sni = if config.sni.is_empty() {
        &config.server
    } else {
        &config.sni
    };
    let Ok(server_name) = rustls::pki_types::ServerName::try_from(sni.to_string()) else {
        return false;
    };
    let Ok(connector) = tls_config(sni, config.device_identity_id.as_deref())
        .map(tokio_rustls::TlsConnector::from)
    else {
        return false;
    };
    tokio::time::timeout(HANDSHAKE_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .is_ok_and(|r| r.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_classifies_only_204_as_ok() {
        assert_eq!(
            classify_probe_response("HTTP/1.1 204 No Content\r\n\r\n"),
            AuthProbe::Ok
        );
        for refused in [
            "HTTP/1.1 200 OK\r\n\r\n",
            "HTTP/1.1 301 Moved Permanently\r\n\r\n",
            "HTTP/1.1 409 Conflict\r\n\r\n",
            "HTTP/1.1 521 <none>\r\n\r\n",
        ] {
            assert_eq!(classify_probe_response(refused), AuthProbe::Rejected, "{refused}");
        }
        assert_eq!(classify_probe_response("garbage"), AuthProbe::Unreachable);
    }

    #[test]
    fn password_hex_is_56_lowercase_hex_chars() {
        let hex = password_hex("test");
        assert_eq!(hex.len(), 56);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn known_sha224_vector() {
        // SHA224("abc") = 23097d223405d8228642a477bda255b32a7ce3d249090bb2...
        assert_eq!(&password_hex("abc")[..16], "23097d223405d822");
    }

    #[test]
    fn address_encoding_domain() {
        let mut out = Vec::new();
        push_address(&mut out, "example.com", 443);
        assert_eq!(out, [0x03, 11, b'e', b'x', b'a', b'm', b'p', b'l', b'e', b'.', b'c', b'o', b'm', 0x01, 0xbb]);
    }

    #[test]
    fn address_encoding_ipv4() {
        let mut out = Vec::new();
        push_address(&mut out, "1.2.3.4", 80);
        assert_eq!(out, [0x01, 1, 2, 3, 4, 0x00, 0x50]);
    }

    #[test]
    fn address_encoding_ipv6() {
        let mut out = Vec::new();
        push_address(&mut out, "::1", 443);
        let mut expect = vec![ATYP_IPV6];
        expect.extend_from_slice(&[0u8; 15]);
        expect.push(1);
        expect.extend_from_slice(&443u16.to_be_bytes());
        assert_eq!(out, expect);
    }

    #[test]
    fn address_encoding_ipv6_bracketed_connect_target() {
        let mut out = Vec::new();
        push_address(&mut out, "[::1]", 443);
        let mut expect = vec![ATYP_IPV6];
        expect.extend_from_slice(&[0u8; 15]);
        expect.push(1);
        expect.extend_from_slice(&443u16.to_be_bytes());
        assert_eq!(out, expect);
    }

    #[test]
    fn request_header_shape() {
        let config = GateConfig {
            password: "pw".into(),
            server: "example.com".into(),
            port: 443,
            sni: "example.com".into(),
            device_identity_id: None,
        };
        let mut header = Vec::new();
        header.extend_from_slice(password_hex(&config.password).as_bytes());
        header.extend_from_slice(b"\r\n");
        header.push(CMD_CONNECT);
        push_address(&mut header, "example.org", 8080);
        header.extend_from_slice(b"\r\n");
        // hex(56) + CRLF + CMD + ATYP + len + "example.org"(11) + port(2) + CRLF
        assert_eq!(header.len(), 56 + 2 + 1 + 1 + 1 + 11 + 2 + 2);
        assert_eq!(&header[56..58], b"\r\n");
        assert_eq!(header[58], CMD_CONNECT);
        assert_eq!(&header[59..61], &[ATYP_DOMAIN, 11]);
        assert_eq!(&header[header.len() - 2..], b"\r\n");
    }

    #[test]
    fn tls_cache_key_separates_sni_identity_and_generation() {
        let legacy = tls_cache_key("tahrim.haiocloud.com", None, 7);
        let legacy_same = tls_cache_key("tahrim.haiocloud.com", None, 7);
        assert_eq!(legacy, legacy_same);

        let other_sni = tls_cache_key("cdn.example.com", None, 7);
        assert_ne!(legacy, other_sni);

        let device = tls_cache_key("tahrim.haiocloud.com", Some("p_acc"), 7);
        assert_ne!(legacy, device);
        let other_device = tls_cache_key("tahrim.haiocloud.com", Some("m_mem"), 7);
        assert_ne!(device, other_device);

        // A re-enrollment bumps the generation: the old certificate config
        // must never be reused.
        let renewed = tls_cache_key("tahrim.haiocloud.com", Some("p_acc"), 8);
        assert_ne!(device, renewed);
    }

    #[test]
    fn device_identities_disable_session_resumption() {
        // A resumed TLS 1.3 session skips the client-certificate possession
        // check, so resumption is only allowed for password-only configs.
        assert!(resumption_enabled(None));
        assert!(!resumption_enabled(Some("p_acc")));
    }
}

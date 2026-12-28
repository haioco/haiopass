use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Notify, RwLock};

use super::pac;
use super::router::DomainRouter;
use super::socks;
use crate::config::GateConfig;
use crate::gate::manager::SharedGateConfig;

/// Idle (no bytes in either direction), not total session duration: long
/// model/SSE calls can stay silent for minutes before the first token, and
/// wrapping the whole relay in a 300 s timeout reset them (ECONNRESET).
const IDLE_TIMEOUT: Duration = Duration::from_secs(1800);
const GAMING_IDLE_TIMEOUT: Duration = Duration::from_secs(3600);

fn idle_timeout() -> Duration {
    if crate::proxy::socks5::is_gaming_mode() {
        GAMING_IDLE_TIMEOUT
    } else {
        IDLE_TIMEOUT
    }
}
/// Larger than tokio's 8 KiB default: the tunnel carries TLS records and
/// media, where a bigger buffer cuts syscalls and wake-ups noticeably.
const STREAM_BUFFER_SIZE: usize = 32 * 1024;
/// How many failed destinations to keep for the support bundle. A failure is
/// traffic the proxy could not deliver — either a whitelist gap (direct dial
/// from Iran) or a dead gate path. Support used to have no evidence at all.
const RECENT_FAILURE_LIMIT: usize = 50;

type FailureRecord = (String, &'static str, i64);

pub struct ProxyServer {
    handle: Option<tokio::task::JoinHandle<()>>,
    port: u16,
    /// Listener address. The GUI always uses loopback; the headless server can
    /// opt into `0.0.0.0` (or a specific interface IP) via `set_bind`.
    bind: String,
    router: Arc<DomainRouter>,
    gate_config: SharedGateConfig,
    running: Arc<RwLock<bool>>,
    notify: Arc<Notify>,
    pac_cache: Arc<RwLock<Option<String>>>,
    recent_failures: Arc<Mutex<VecDeque<FailureRecord>>>,
}

impl ProxyServer {
    pub fn new(port: u16, router: DomainRouter, gate_config: SharedGateConfig) -> Self {
        Self {
            handle: None,
            port,
            bind: "127.0.0.1".to_string(),
            router: Arc::new(router),
            gate_config,
            running: Arc::new(RwLock::new(false)),
            notify: Arc::new(Notify::new()),
            pac_cache: Arc::new(RwLock::new(None)),
            recent_failures: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// Override the bind address before `start()`. Loopback by default, so the
    /// desktop app is unchanged; headless servers can expose the proxy to a LAN.
    pub fn set_bind(&mut self, bind: impl Into<String>) {
        self.bind = bind.into();
    }

    /// The live domain router. TUN mode shares this exact instance so
    /// whitelist/bypass edits apply to tunnelled traffic immediately.
    pub fn router(&self) -> Arc<DomainRouter> {
        self.router.clone()
    }

    pub async fn set_domains(&self, domains: Vec<String>) {
        self.router.set_domains(domains);
        self.invalidate_pac().await;
    }

    pub async fn set_bypass_domains(&self, domains: Vec<String>) {
        self.router.set_bypass_domains(domains);
        self.invalidate_pac().await;
    }

    async fn invalidate_pac(&self) {
        *self.pac_cache.write().await = None;
    }

    /// Failed destinations, newest first. Exposed in the support bundle so a
    /// "site does not open" report includes the host the proxy actually tried.
    pub fn recent_failures(&self) -> Vec<serde_json::Value> {
        let list = self
            .recent_failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        list.iter()
            .map(|(host, route, at)| {
                serde_json::json!({
                    "host": host,
                    "route": route,
                    "atEpoch": at,
                })
            })
            .collect()
    }

    pub async fn start(&mut self) -> crate::error::Result<()> {
        if *self.running.read().await {
            return Ok(());
        }

        let addr = format!("{}:{}", self.bind, self.port);
        let listener = TcpListener::bind(&addr).await.map_err(|e| {
            crate::error::HaioError::Proxy(format!("Failed to bind {}: {}", addr, e))
        })?;

        *self.running.write().await = true;

        let router = self.router.clone();
        let gate_config = self.gate_config.clone();
        let running = self.running.clone();
        let port = self.port;
        let notify = self.notify.clone();
        let pac_cache = self.pac_cache.clone();
        let recent_failures = self.recent_failures.clone();

        let handle = tokio::spawn(async move {
            tracing::info!("HTTP proxy listening on {}", addr);
            loop {
                tokio::select! {
                    _ = notify.notified() => {
                        break;
                    }
                    result = listener.accept() => {
                        match result {
                            Ok((stream, _)) => {
                                let _ = stream.set_nodelay(true);
                                let router = router.clone();
                                let gate_config = gate_config.clone();
                                let pac_cache = pac_cache.clone();
                                let recent_failures = recent_failures.clone();
                                tokio::spawn(handle_connection(
                                    stream,
                                    router,
                                    gate_config,
                                    port,
                                    pac_cache,
                                    recent_failures,
                                ));
                            }
                            Err(e) => {
                                if !*running.read().await {
                                    break;
                                }
                                tracing::error!("Accept error: {}", e);
                            }
                        }
                    }
                }
            }
        });

        self.handle = Some(handle);
        Ok(())
    }

    pub async fn stop(&mut self) -> crate::error::Result<()> {
        *self.running.write().await = false;
        self.notify.notify_one();
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
        Ok(())
    }
}

/// Read the live tunnel configuration and open a tunnelled connection.
/// Preserves the one-retry semantics the old SOCKS5 dialer had.
async fn dial_gate(
    gate_config: &SharedGateConfig,
    host: &str,
    port: u16,
) -> crate::error::Result<crate::gate::client::GateStream> {
    let config: GateConfig = gate_config.read().await.clone().ok_or_else(|| {
        crate::error::HaioError::Proxy(
            "Tunnel is not connected — no server credentials are set".into(),
        )
    })?;

    match crate::gate::client::dial(&config, host, port).await {
        Ok(stream) => Ok(stream),
        Err(e) => {
            tracing::warn!(
                "Tunnel dial to {}:{} failed once, retrying: {}",
                host,
                port,
                e
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
            let config: GateConfig = gate_config.read().await.clone().ok_or_else(|| {
                crate::error::HaioError::Proxy(
                    "Tunnel is not connected — no server credentials are set".into(),
                )
            })?;
            crate::gate::client::dial(&config, host, port).await
        }
    }
}

fn record_failure(recent: &Mutex<VecDeque<FailureRecord>>, host: &str, route: &'static str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    let mut list = recent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|(h, r, _)| !(h == &host && *r == route));
    list.push_front((host, route, now));
    list.truncate(RECENT_FAILURE_LIMIT);
}

async fn handle_connection(
    stream: tokio::net::TcpStream,
    router: Arc<DomainRouter>,
    gate_config: SharedGateConfig,
    pac_port: u16,
    pac_cache: Arc<RwLock<Option<String>>>,
    recent_failures: Arc<Mutex<VecDeque<FailureRecord>>>,
) {
    // Read the request line and all headers with a timeout.
    let (head, stream) =
        match tokio::time::timeout(Duration::from_secs(10), read_http_head(stream)).await {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
                tracing::debug!("Failed to read request: {}", e);
                return;
            }
            Err(_) => {
                tracing::debug!("Timed out reading request headers");
                return;
            }
        };

    let Some((method, target, _version)) = split_request_line(&head.request_line) else {
        let mut stream = stream;
        let _ = stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return;
    };

    // Handle PAC request
    if method == "GET" && (target == "/pac.js" || target.starts_with("/pac.js?")) {
        // Building the PAC embeds every routed domain, so cache it until the
        // lists change. The OS may fetch this file repeatedly.
        let pac_script = {
            let mut cache = pac_cache.write().await;
            match cache.as_ref() {
                Some(script) => script.clone(),
                None => {
                    let domains = router.get_domains();
                    let bypass = router.get_bypass_domains();
                    let script = pac::build_pac_script(&domains, &bypass, pac_port);
                    *cache = Some(script.clone());
                    script
                }
            }
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{}",
            pac_script.len(),
            pac_script
        );
        let mut stream = stream;
        let _ = stream.write_all(response.as_bytes()).await;
        return;
    }

    // Handle CONNECT
    if method == "CONNECT" {
        let Some((host, port)) = parse_host_port(target, 443) else {
            let mut stream = stream;
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                .await;
            return;
        };

        let mut stream = stream;

        if router.should_proxy(&host) {
            match dial_gate(&gate_config, &host, port).await {
                Ok(remote) => {
                    relay_connect(
                        stream,
                        remote,
                        &head.leftover,
                        &host,
                        port,
                        "CONNECT tunnel",
                    )
                    .await;
                }
                Err(e) => {
                    tracing::error!("Tunnel connect to {}:{} failed: {}", host, port, e);
                    record_failure(&recent_failures, &host, "tunnel");
                    let _ = stream
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                }
            }
        } else {
            match socks::dial_direct(&host, port).await {
                Ok(remote) => {
                    relay_connect(
                        stream,
                        remote,
                        &head.leftover,
                        &host,
                        port,
                        "CONNECT direct",
                    )
                    .await;
                }
                Err(e) => {
                    tracing::error!("Direct connect to {}:{} failed: {}", host, port, e);
                    record_failure(&recent_failures, &host, "direct");
                    let _ = stream
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                }
            }
        }
        return;
    }

    // Handle plain HTTP proxy request (absolute-URI: GET http://host/path)
    let Some(request) = rewrite_plain_http(&head) else {
        let mut stream = stream;
        let _ = stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return;
    };

    let host = request.host.clone();
    let port = request.port;
    let label = format!("HTTP {}:{}", host, port);
    let mut stream = stream;

    if router.should_proxy(&host) {
        match dial_gate(&gate_config, &host, port).await {
            Ok(mut remote) => {
                let written = match remote.write_all(&request.payload).await {
                    Ok(()) => remote.flush().await,
                    Err(e) => Err(e),
                };
                if let Err(e) = written {
                    tracing::warn!("Tunnel write {}:{} failed: {}", host, port, e);
                    let _ = stream
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }
                copy_streams(stream, remote, &label).await;
            }
            Err(e) => {
                tracing::error!("Tunnel connect to {}:{} failed: {}", host, port, e);
                record_failure(&recent_failures, &host, "tunnel");
                let _ = stream
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                    .await;
            }
        }
    } else {
        match socks::dial_direct(&host, port).await {
            Ok(mut remote) => {
                if let Err(e) = remote.write_all(&request.payload).await {
                    tracing::warn!("Direct write {}:{} failed: {}", host, port, e);
                    let _ = stream
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }
                copy_streams(stream, remote, &label).await;
            }
            Err(e) => {
                tracing::error!("Direct connect to {}:{} failed: {}", host, port, e);
                record_failure(&recent_failures, &host, "direct");
                let _ = stream
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                    .await;
            }
        }
    }
}

async fn relay_connect<U>(
    mut stream: tokio::net::TcpStream,
    mut remote: U,
    leftover: &[u8],
    host: &str,
    port: u16,
    label: &str,
) where
    U: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let _ = stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await;

    // Bytes read past the CONNECT headers belong to the tunnelled protocol
    // (usually the TLS ClientHello), so replay them before piping.
    if !leftover.is_empty() {
        let written = match remote.write_all(leftover).await {
            Ok(()) => remote.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            tracing::warn!("{} {}:{} replay failed: {}", label, host, port, e);
            return;
        }
    }

    copy_streams(stream, remote, &format!("{} {}:{}", label, host, port)).await;
}

async fn copy_streams<U>(stream: tokio::net::TcpStream, remote: U, label: &str)
where
    U: AsyncRead + AsyncWrite + Unpin,
{
    copy_streams_with_idle(stream, remote, label, idle_timeout()).await;
}

/// Outcome of one copied direction. A failed upload write only closes that
/// direction; the response direction can keep streaming.
enum PumpEnd {
    Eof,
    Source(std::io::Error),
    Sink(std::io::Error),
}

async fn copy_streams_with_idle<S, U>(mut stream: S, mut remote: U, label: &str, idle: Duration)
where
    S: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let activity = Notify::new();
    let outcome: std::io::Result<()> = {
        let (mut stream_read, mut stream_write) = tokio::io::split(&mut stream);
        let (mut remote_read, mut remote_write) = tokio::io::split(&mut remote);
        let up = pump_copy(&mut stream_read, &mut remote_write, true, &activity);
        let down = pump_copy(&mut remote_read, &mut stream_write, false, &activity);
        let watch = idle_watch_copy(&activity, idle);
        tokio::pin!(up, down, watch);
        let mut up_done = false;
        let mut down_done = false;
        let mut outcome = Ok(());
        while !up_done || !down_done {
            tokio::select! {
                res = &mut up, if !up_done => {
                    match res {
                        PumpEnd::Eof => up_done = true,
                        // Remote write side closed. pump_copy already drained
                        // the local upload; let the response finish streaming.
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
                    tracing::warn!("{} timed out after {:?} idle", label, idle);
                    break;
                }
            }
        }
        outcome
    };
    let _ = stream.shutdown().await;
    let _ = remote.shutdown().await;
    if let Err(e) = outcome {
        tracing::warn!("{} stream error: {}", label, e);
    }
}

async fn pump_copy<R, W>(
    mut reader: R,
    mut writer: W,
    sent: bool,
    activity: &Notify,
) -> PumpEnd
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; STREAM_BUFFER_SIZE];
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) => {
                // Half-close: EOF this way shuts down the peer's write half
                // only; the reverse pump keeps running until its own EOF.
                let _ = writer.shutdown().await;
                return PumpEnd::Eof;
            }
            Ok(n) => n,
            Err(e) => return PumpEnd::Source(e),
        };
        // The gate stream is a TLS stream: tokio-rustls may accept plaintext
        // into its internal buffer while the socket is briefly full and leave
        // the ciphertext pending until the next write. Flush every chunk so a
        // large upload cannot sit in memory waiting for the peer to time out.
        let written = match writer.write_all(&buf[..n]).await {
            Ok(()) => writer.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            let _ = writer.shutdown().await;
            // Upload write failed while the response direction may still be
            // live. Drain this direction to EOF/error and keep the reverse
            // pump active so in-flight responses aren't cancelled.
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) | Err(_) => return PumpEnd::Sink(e),
                    Ok(_) => activity.notify_one(),
                }
            }
        }
        if sent {
            crate::traffic::add_sent(n as u64);
        } else {
            crate::traffic::add_recv(n as u64);
        }
        activity.notify_one();
    }
}

async fn idle_watch_copy(activity: &Notify, idle: Duration) {
    loop {
        let sleep = tokio::time::sleep(idle);
        tokio::pin!(sleep);
        tokio::select! {
            _ = &mut sleep => return,
            _ = activity.notified() => {}
        }
    }
}

const MAX_HEADER_BYTES: usize = 64 * 1024;

struct HttpHead {
    request_line: String,
    headers: Vec<String>,
    /// Bytes read past the end of the headers. For CONNECT this can be the
    /// start of the TLS handshake; for plain HTTP it can be the request body.
    leftover: Vec<u8>,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn parse_head(buf: &[u8], end: usize) -> crate::error::Result<HttpHead> {
    let text = std::str::from_utf8(&buf[..end]).map_err(|_| {
        crate::error::HaioError::Proxy("Request headers are not valid UTF-8".into())
    })?;

    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("").trim_end().to_string();
    if request_line.is_empty() {
        return Err(crate::error::HaioError::Proxy("Empty request line".into()));
    }

    let headers = lines
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();

    Ok(HttpHead {
        request_line,
        headers,
        leftover: buf[end..].to_vec(),
    })
}

async fn read_http_head(
    mut stream: tokio::net::TcpStream,
) -> crate::error::Result<(HttpHead, tokio::net::TcpStream)> {
    use tokio::io::AsyncReadExt;

    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];

    loop {
        if let Some(end) = find_header_end(&buf) {
            return Ok((parse_head(&buf, end)?, stream));
        }

        if buf.len() >= MAX_HEADER_BYTES {
            // A browser with a large cookie jar can exceed the cap. The old
            // code closed the socket with no response, which Chromium showed
            // as ERR_EMPTY_RESPONSE; answer with a proper 431 instead.
            let _ = stream
                .write_all(
                    b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            return Err(crate::error::HaioError::Proxy("Headers too large".into()));
        }

        let n = stream.read(&mut chunk).await.map_err(|e| {
            crate::error::HaioError::Proxy(format!("Failed to read request: {}", e))
        })?;
        if n == 0 {
            return Err(crate::error::HaioError::Proxy(
                "Connection closed before headers".into(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn header_name(line: &str) -> &str {
    line.split(':').next().unwrap_or("").trim()
}

fn split_request_line(line: &str) -> Option<(&str, &str, &str)> {
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next().unwrap_or("HTTP/1.1");
    Some((method, target, version))
}

fn parse_host_port(target: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(rest) = target.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = format!("[{}]", &rest[..end]);
        let port = match rest[end + 1..].strip_prefix(':') {
            Some(port) => port.parse().ok()?,
            None => default_port,
        };
        return Some((host, port));
    }

    match target.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => Some((host.to_string(), port.parse().ok()?)),
        _ if !target.is_empty() => Some((target.to_string(), default_port)),
        _ => None,
    }
}

struct PlainHttpRequest {
    host: String,
    port: u16,
    payload: Vec<u8>,
}

/// Rewrite an absolute-URI proxy request into an origin-form request and keep
/// every end-to-end header. Only proxy-specific headers are dropped.
fn rewrite_plain_http(head: &HttpHead) -> Option<PlainHttpRequest> {
    let (method, target, version) = split_request_line(&head.request_line)?;
    let url = url::Url::parse(target).ok()?;
    if url.scheme() != "http" {
        return None;
    }

    let host = url.host_str()?.to_string();
    let port = url.port().unwrap_or(80);
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let query = url
        .query()
        .map(|query| format!("?{}", query))
        .unwrap_or_default();

    let mut payload = Vec::with_capacity(512);
    payload.extend_from_slice(format!("{} {}{} {}\r\n", method, path, query, version).as_bytes());

    let mut has_host = false;
    for line in &head.headers {
        let name = header_name(line);
        if name.eq_ignore_ascii_case("proxy-connection")
            || name.eq_ignore_ascii_case("proxy-authorization")
        {
            continue;
        }
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        payload.extend_from_slice(line.as_bytes());
        payload.extend_from_slice(b"\r\n");
    }

    if !has_host {
        let host_header = if port == 80 {
            host.clone()
        } else {
            format!("{}:{}", host, port)
        };
        payload.extend_from_slice(format!("Host: {}\r\n", host_header).as_bytes());
    }

    payload.extend_from_slice(b"\r\n");
    // Body bytes that arrived together with the headers.
    payload.extend_from_slice(&head.leftover);

    Some(PlainHttpRequest {
        host,
        port,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> HttpHead {
        let bytes = raw.as_bytes();
        let end = find_header_end(bytes).expect("complete headers");
        parse_head(bytes, end).expect("valid head")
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
    async fn copy_streams_flushes_buffered_writes_without_waiting_for_more_data() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(copy_streams_with_idle(
            relay_a,
            FlushOnlyWriter {
                inner: relay_b,
                pending: Vec::new(),
            },
            "test",
            Duration::from_secs(30),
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn copy_streams_drains_upload_when_remote_write_side_closes() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(copy_streams_with_idle(
            relay_a,
            BrokenWrite(relay_b),
            "test",
            Duration::from_secs(30),
        ));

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
        tokio::time::timeout(Duration::from_secs(2), relay)
            .await
            .expect("relay should end once the upload half closes")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn copy_streams_propagates_half_close_and_keeps_reverse_open() {
        let (mut app, relay_a) = tokio::io::duplex(64);
        let (relay_b, mut peer) = tokio::io::duplex(64);
        let relay = tokio::spawn(copy_streams_with_idle(
            relay_a,
            relay_b,
            "test",
            Duration::from_secs(30),
        ));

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

        let mut resp = Vec::new();
        loop {
            let n = app.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            resp.extend_from_slice(&buf[..n]);
        }
        assert_eq!(resp, b"response");
        relay.await.unwrap();
    }

    #[test]
    fn header_end_is_found_at_crlfcrlf() {
        assert_eq!(find_header_end(b"GET / HTTP/1.1\r\n\r\nbody"), Some(18));
        assert_eq!(find_header_end(b"GET / HTTP/1.1\r\n"), None);
    }

    #[test]
    fn plain_http_keeps_end_to_end_headers() {
        let head = parse(
            "GET http://example.com/path?q=1 HTTP/1.1\r\n\
             Host: example.com\r\n\
             User-Agent: test-agent\r\n\
             Cookie: session=abc\r\n\
             Proxy-Connection: keep-alive\r\n\
             Proxy-Authorization: Basic secret\r\n\
             \r\n",
        );
        let request = rewrite_plain_http(&head).expect("absolute URI");
        let payload = String::from_utf8(request.payload).expect("ascii");

        assert_eq!(request.host, "example.com");
        assert_eq!(request.port, 80);
        assert!(payload.starts_with("GET /path?q=1 HTTP/1.1\r\n"));
        assert!(payload.contains("User-Agent: test-agent\r\n"));
        assert!(payload.contains("Cookie: session=abc\r\n"));
        assert!(payload.contains("Host: example.com\r\n"));
        assert!(!payload.to_ascii_lowercase().contains("proxy-connection"));
        assert!(!payload.to_ascii_lowercase().contains("proxy-authorization"));
    }

    #[test]
    fn plain_http_adds_host_when_missing() {
        let head = parse(
            "POST http://example.com:8080/upload HTTP/1.1\r\n\
             Content-Length: 5\r\n\
             \r\nhello",
        );
        let request = rewrite_plain_http(&head).expect("absolute URI");
        let payload = String::from_utf8(request.payload).expect("ascii");

        assert_eq!(request.port, 8080);
        assert!(payload.contains("Host: example.com:8080\r\n"));
        assert!(payload.ends_with("\r\n\r\nhello"));
    }

    #[test]
    fn connect_target_parsing_handles_ipv6_and_defaults() {
        assert_eq!(
            parse_host_port("example.com:8443", 443),
            Some(("example.com".to_string(), 8443))
        );
        assert_eq!(
            parse_host_port("example.com", 443),
            Some(("example.com".to_string(), 443))
        );
        assert_eq!(
            parse_host_port("[::1]:443", 443),
            Some(("[::1]".to_string(), 443))
        );
        assert_eq!(
            parse_host_port("[::1]", 443),
            Some(("[::1]".to_string(), 443))
        );
    }

    fn free_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.local_addr().expect("addr").port()
    }

    #[tokio::test]
    async fn plain_http_proxy_forwards_headers_to_origin() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let origin = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("origin bind");
        let origin_port = origin.local_addr().expect("origin addr").port();
        let (request_tx, request_rx) = tokio::sync::oneshot::channel();

        tokio::spawn(async move {
            let (mut socket, _) = origin.accept().await.expect("origin accept");
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.expect("origin read");
            let _ = request_tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await;
        });

        let proxy_port = free_port();
        let router = DomainRouter::new(Vec::new(), Vec::new());
        let mut proxy = ProxyServer::new(proxy_port, router, Arc::new(RwLock::new(None)));
        proxy.start().await.expect("proxy start");

        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", proxy_port))
            .await
            .expect("client connect");
        let request = format!(
            "GET http://127.0.0.1:{}/hello?x=1 HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Cookie: session=abc\r\n\
             User-Agent: haio-test\r\n\
             Proxy-Connection: keep-alive\r\n\
             \r\n",
            origin_port, origin_port
        );
        client
            .write_all(request.as_bytes())
            .await
            .expect("client write");

        let mut response = Vec::new();
        client
            .read_to_end(&mut response)
            .await
            .expect("client read");
        let response = String::from_utf8_lossy(&response);
        assert!(response.starts_with("HTTP/1.1 200 OK"));

        let forwarded = request_rx.await.expect("origin request");
        assert!(forwarded.starts_with("GET /hello?x=1 HTTP/1.1\r\n"));
        assert!(forwarded.contains("Cookie: session=abc\r\n"));
        assert!(forwarded.contains("User-Agent: haio-test\r\n"));
        assert!(!forwarded.to_ascii_lowercase().contains("proxy-connection"));

        proxy.stop().await.expect("proxy stop");
    }

    #[tokio::test]
    async fn relay_keeps_active_stream_past_idle_and_closes_when_idle() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (mut app_side, stream_end) = tokio::io::duplex(64 * 1024);
        let (mut remote_app, remote_end) = tokio::io::duplex(64 * 1024);
        let idle = Duration::from_millis(150);
        let task = tokio::spawn(copy_streams_with_idle(
            stream_end,
            remote_end,
            "test",
            idle,
        ));

        // Total activity lasts longer than `idle`, but no single gap reaches
        // it: proves the timer resets instead of capping total duration.
        for i in 0..6u8 {
            app_side.write_all(&[i]).await.expect("app write");
            let mut got = [0u8; 1];
            tokio::time::timeout(Duration::from_secs(1), remote_app.read_exact(&mut got))
                .await
                .expect("remote read timed out")
                .expect("remote read");
            assert_eq!(got[0], i);

            remote_app.write_all(&[i + 10]).await.expect("remote write");
            app_side
                .read_exact(&mut got)
                .await
                .expect("app read");
            assert_eq!(got[0], i + 10);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }

        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("relay did not close after idle")
            .expect("relay task panicked");
    }

    #[test]
    fn idle_timeouts_allow_long_streaming_calls() {
        assert_eq!(IDLE_TIMEOUT, Duration::from_secs(1800));
        assert_eq!(GAMING_IDLE_TIMEOUT, Duration::from_secs(3600));
    }
}

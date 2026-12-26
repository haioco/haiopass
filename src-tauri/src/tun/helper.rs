//! Privileged TUN helper process.
//!
//! The GUI runs as a normal user. Only this process is elevated, on demand:
//! on Linux via pkexec, on macOS via osascript "with administrator
//! privileges", and on Windows via a UAC (`runas`) ShellExecute. It is
//! spawned with `--tun-helper <endpoint> <config-dir> [token]`, connects
//! back to the GUI (a private Unix socket on Linux/macOS, a loopback TCP
//! listener with a random token on Windows), and then speaks
//! newline-delimited JSON:
//!
//! - GUI → helper: `start` (gate config + domain policy), `update` (live
//!   policy refresh), `stop` (tear the tunnel down and restore the OS),
//!   `shutdown` (stop + exit).
//! - helper → GUI: `hello`, `started`, `stopped`, `traffic`, `error`.
//!
//! The helper owns everything privileged: the TUN device, routing, DNS
//! capture and the userspace IP stack. It restores all OS changes on
//! `stop`, `shutdown`, a termination signal, or when the GUI disappears
//! (socket EOF) — so closing/crashing the GUI can never leave routes or DNS
//! behind. On startup it also cleans up after a previous helper that
//! crashed (via `tun-routes.json`).

use super::TunService;
use crate::config::GateConfig;
use crate::gate::manager::SharedGateConfig;
use crate::proxy::router::DomainRouter;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum HelperRequest {
    Start {
        /// Correlation id echoed back in the response event. It lets the GUI
        /// ignore a late response from a request that already timed out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        gate: Option<GateConfig>,
        #[serde(default)]
        server_hint: Option<String>,
        domains: Vec<String>,
        bypass_domains: Vec<String>,
        #[serde(default)]
        gaming_mode: bool,
    },
    Update {
        domains: Vec<String>,
        bypass_domains: Vec<String>,
        #[serde(default)]
        gaming_mode: bool,
        #[serde(default)]
        gate: Option<GateConfig>,
    },
    Stop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
    Shutdown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
}

impl HelperRequest {
    pub fn id(&self) -> Option<u64> {
        match self {
            Self::Start { id, .. } | Self::Stop { id } | Self::Shutdown { id } => *id,
            Self::Update { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HelperEvent {
    Hello {
        version: String,
        /// Random per-session token sent by the Windows helper; verified by
        /// the controller before the connection is trusted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    Started {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
    Stopped {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
    /// Periodic traffic totals from this (privileged) process, which owns
    /// the TUN engine: the GUI process cannot read these atomics itself.
    Traffic {
        sent: u64,
        recv: u64,
        #[serde(default)]
        dials: u64,
        #[serde(default)]
        last_activity_epoch: i64,
    },
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
}

pub fn run_cli(socket_path: String, config_dir: String, token: Option<String>) -> ! {
    // pkexec/osascript sanitise the environment, so the GUI passes its config
    // dir as an argument; set it before anything reads Store::config_dir()
    // (the persisted routes file lives there).
    if !config_dir.is_empty() {
        std::env::set_var("HAIO_CONFIG_DIR", &config_dir);
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("tun-helper: cannot start runtime: {e}");
            std::process::exit(2);
        }
    };
    let code = rt.block_on(async move { run_helper(socket_path, token).await });
    std::process::exit(code);
}

async fn send_event<W: AsyncWrite + Unpin>(writer: &mut W, event: &HelperEvent) -> bool {
    let mut line = match serde_json::to_string(event) {
        Ok(s) => s,
        Err(_) => return false,
    };
    line.push('\n');
    writer.write_all(line.as_bytes()).await.is_ok()
}

#[cfg(unix)]
async fn wait_shutdown() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) else {
        std::future::pending::<()>().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => tracing::info!("tun-helper: SIGTERM"),
        _ = int.recv() => tracing::info!("tun-helper: SIGINT"),
        _ = hup.recv() => tracing::info!("tun-helper: SIGHUP"),
    }
}

/// Windows helpers have no console and are torn down by the GUI closing the
/// control socket (or by an explicit `shutdown` request).
#[cfg(not(unix))]
async fn wait_shutdown() {
    std::future::pending::<()>().await
}

#[cfg(unix)]
async fn run_transport(socket_path: String, token: Option<String>) -> i32 {
    match tokio::net::UnixStream::connect(&socket_path).await {
        Ok(stream) => {
            tracing::info!("tun-helper: connected to GUI socket {socket_path}");
            serve(stream, token).await
        }
        Err(e) => {
            tracing::error!("tun-helper: cannot connect to {socket_path}: {e}");
            2
        }
    }
}

#[cfg(windows)]
async fn run_transport(socket_path: String, token: Option<String>) -> i32 {
    match tokio::net::TcpStream::connect(&socket_path).await {
        Ok(stream) => {
            tracing::info!("tun-helper: connected to GUI listener {socket_path}");
            serve(stream, token).await
        }
        Err(e) => {
            tracing::error!("tun-helper: cannot connect to {socket_path}: {e}");
            2
        }
    }
}

#[cfg(not(any(unix, windows)))]
async fn run_transport(_socket_path: String, _token: Option<String>) -> i32 {
    tracing::error!("tun-helper: tunnel mode is not supported on this platform");
    2
}

async fn run_helper(socket_path: String, token: Option<String>) -> i32 {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
                .add_directive(
                    "haio_bypass_lib::tun=debug"
                        .parse()
                        .unwrap_or_else(|_| "debug".parse().unwrap()),
                )
                .add_directive(
                    "haio_bypass_lib::gate=debug"
                        .parse()
                        .unwrap_or_else(|_| "debug".parse().unwrap()),
                ),
        )
        .try_init();

    tracing::info!(
        "tun-helper: starting version {} pid {}",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    tracing::debug!("tun-helper: debug logging enabled for tun/gate");

    // Recover from a previous helper crash before touching the network.
    if let Err(e) = super::cleanup_stale_routes() {
        tracing::warn!("tun-helper: stale route cleanup incomplete: {e}");
    }

    run_transport(socket_path, token).await
}

async fn serve<S>(stream: S, token: Option<String>) -> i32
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read_half, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(read_half).lines();

    if !send_event(
        &mut writer,
        &HelperEvent::Hello {
            version: env!("CARGO_PKG_VERSION").to_string(),
            token,
        },
    )
    .await
    {
        return 1;
    }

    let shutdown = wait_shutdown();
    tokio::pin!(shutdown);

    let mut service: Option<TunService> = None;
    let mut router: Option<Arc<DomainRouter>> = None;
    let mut shared_gate: Option<SharedGateConfig> = None;
    let mut exit_code = 0;

    // Report traffic totals once a second while a tunnel is running.
    let mut traffic_tick = tokio::time::interval(std::time::Duration::from_secs(1));
    traffic_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut shutdown => { break; }
            _ = traffic_tick.tick(), if service.is_some() => {
                let (sent, recv) = crate::traffic::snapshot();
                use std::sync::atomic::Ordering::Relaxed;
                let dials = crate::gate::client::DIAL_COUNT.load(Relaxed);
                let last_activity_epoch = crate::gate::client::LAST_ACTIVITY_EPOCH.load(Relaxed);
                if !send_event(
                    &mut writer,
                    &HelperEvent::Traffic {
                        sent,
                        recv,
                        dials,
                        last_activity_epoch,
                    },
                )
                .await
                {
                    break;
                }
            }
            line = lines.next_line() => {
                let line = match line {
                    Ok(Some(line)) => line,
                    Ok(None) => {
                        tracing::info!("tun-helper: GUI disconnected");
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("tun-helper: read failed: {e}");
                        break;
                    }
                };
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let request: HelperRequest = match serde_json::from_str(line) {
                    Ok(req) => req,
                    Err(e) => {
                        let _ = send_event(
                            &mut writer,
                            &HelperEvent::Error {
                                message: format!("invalid helper request: {e}"),
                                id: None,
                            },
                        )
                        .await;
                        continue;
                    }
                };
                match request {
                    HelperRequest::Start {
                        id,
                        gate,
                        server_hint,
                        domains,
                        bypass_domains,
                        gaming_mode,
                    } => {
                        if let Some(mut old) = service.take() {
                            if let Err(e) = old.stop().await {
                                tracing::warn!("tun-helper: stopping previous tunnel: {e}");
                            }
                        }
                        router = None;
                        shared_gate = None;
                        crate::proxy::socks5::set_gaming_mode(gaming_mode);
                        let shared = Arc::new(tokio::sync::RwLock::new(gate));
                        let dom_router = Arc::new(DomainRouter::new(domains, bypass_domains));
                        match TunService::start(dom_router.clone(), shared.clone(), server_hint).await
                        {
                            Ok(svc) => {
                                tracing::info!("tun-helper: TUN mode started");
                                service = Some(svc);
                                router = Some(dom_router);
                                shared_gate = Some(shared);
                                if !send_event(&mut writer, &HelperEvent::Started { id }).await {
                                    break;
                                }
                            }
                            Err(e) => {
                                tracing::error!("tun-helper: failed to start TUN: {e}");
                                if !send_event(
                                    &mut writer,
                                    &HelperEvent::Error { message: e, id },
                                )
                                .await
                                {
                                    break;
                                }
                            }
                        }
                    }
                    HelperRequest::Update {
                        domains,
                        bypass_domains,
                        gaming_mode,
                        gate,
                    } => {
                        if let Some(r) = &router {
                            r.set_domains(domains);
                            r.set_bypass_domains(bypass_domains);
                        }
                        crate::proxy::socks5::set_gaming_mode(gaming_mode);
                        if let (Some(g), Some(shared)) = (gate, &shared_gate) {
                            *shared.write().await = Some(g);
                        }
                    }
                    HelperRequest::Stop { id } => {
                        if let Some(mut svc) = service.take() {
                            if let Err(e) = svc.stop().await {
                                tracing::warn!("tun-helper: stop tunnel: {e}");
                            }
                        }
                        router = None;
                        shared_gate = None;
                        tracing::info!("tun-helper: TUN mode stopped");
                        if !send_event(&mut writer, &HelperEvent::Stopped { id }).await {
                            break;
                        }
                    }
                    HelperRequest::Shutdown { id } => {
                        if let Some(mut svc) = service.take() {
                            if let Err(e) = svc.stop().await {
                                tracing::warn!("tun-helper: stop tunnel: {e}");
                            }
                        }
                        let _ = send_event(&mut writer, &HelperEvent::Stopped { id }).await;
                        break;
                    }
                }
            }
        }
    }

    if let Some(mut svc) = service.take() {
        if let Err(e) = svc.stop().await {
            tracing::warn!("tun-helper: stop tunnel on exit: {e}");
            exit_code = 1;
        }
    }
    tracing::info!("tun-helper: exiting (code {exit_code})");
    exit_code
}

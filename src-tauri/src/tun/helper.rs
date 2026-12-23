//! Privileged TUN helper process (Linux).
//!
//! The GUI runs as a normal user. Only this process is elevated, on demand,
//! via pkexec (or directly when the app already runs as root). It is spawned
//! with `--tun-helper <socket-path>`, connects back to the GUI's private
//! Unix socket ($XDG_RUNTIME_DIR/haiobypass/tun-helper.sock, mode 0700 dir),
//! and then speaks newline-delimited JSON:
//!
//! - GUI → helper: `start` (gate config + domain policy), `update` (live
//!   policy refresh), `stop` (tear the tunnel down and restore the OS),
//!   `shutdown` (stop + exit).
//! - helper → GUI: `hello`, `started`, `stopped`, `error`.
//!
//! The helper owns everything privileged: the TUN device, policy routing,
//! systemd-resolved link DNS, SO_MARK sockets and the userspace IP stack.
//! It restores all OS changes on `stop`, `shutdown`, SIGTERM/SIGINT/SIGHUP,
//! or when the GUI disappears (socket EOF) — so closing/crashing the GUI can
//! never leave routes or DNS behind. On startup it also cleans up after a
//! previous helper that crashed (via `tun-routes.json`).

use super::TunService;
use crate::config::GateConfig;
use crate::gate::manager::SharedGateConfig;
use crate::proxy::router::DomainRouter;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::signal::unix::{signal, SignalKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum HelperRequest {
    Start {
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
    Stop,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HelperEvent {
    Hello { version: String },
    Started,
    Stopped,
    /// Periodic traffic totals from this (privileged) process, which owns
    /// the TUN engine: the GUI process cannot read these atomics itself.
    /// `dials` / `last_activity_epoch` let the GUI's zero-traffic warning
    /// see real tunnel dials made by this process too.
    Traffic {
        sent: u64,
        recv: u64,
        #[serde(default)]
        dials: u64,
        #[serde(default)]
        last_activity_epoch: i64,
    },
    Error { message: String },
}

pub fn run_cli(socket_path: String, config_dir: String) -> ! {
    // pkexec scrubs the environment, so the GUI passes its config dir as an
    // argument; set it before anything reads Store::config_dir() (the
    // persisted routes file lives there).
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
    let code = rt.block_on(async move { run_helper(socket_path).await });
    std::process::exit(code);
}

async fn send_event(
    writer: &mut tokio::net::unix::OwnedWriteHalf,
    event: &HelperEvent,
) -> bool {
    let mut line = match serde_json::to_string(event) {
        Ok(s) => s,
        Err(_) => return false,
    };
    line.push('\n');
    writer.write_all(line.as_bytes()).await.is_ok()
}

async fn run_helper(socket_path: String) -> i32 {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
                .add_directive("haio_bypass_lib::tun=debug".parse().unwrap_or_else(|_| "debug".parse().unwrap())),
        )
        .try_init();

    // Recover from a previous helper crash before touching the network.
    if let Err(e) = super::cleanup_stale_routes() {
        tracing::warn!("tun-helper: stale route cleanup incomplete: {e}");
    }

    let stream = match UnixStream::connect(&socket_path).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("tun-helper: cannot connect to {socket_path}: {e}");
            return 2;
        }
    };
    tracing::info!("tun-helper: connected to GUI socket {socket_path}");
    let (read_half, mut writer) = stream.into_split();
    let mut lines = BufReader::new(read_half).lines();

    if !send_event(
        &mut writer,
        &HelperEvent::Hello {
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    )
    .await
    {
        return 1;
    }

    let mut term = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let mut int = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let mut hup = match signal(SignalKind::hangup()) {
        Ok(s) => s,
        Err(_) => return 1,
    };

    let mut service: Option<TunService> = None;
    let mut router: Option<Arc<DomainRouter>> = None;
    let mut shared_gate: Option<SharedGateConfig> = None;
    let mut exit_code = 0;
    // Report traffic totals once a second while a tunnel is running.
    let mut traffic_tick = tokio::time::interval(std::time::Duration::from_secs(1));
    traffic_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = term.recv() => { tracing::info!("tun-helper: SIGTERM"); break; }
            _ = int.recv() => { tracing::info!("tun-helper: SIGINT"); break; }
            _ = hup.recv() => { tracing::info!("tun-helper: SIGHUP"); break; }
            _ = traffic_tick.tick(), if service.is_some() => {
                use std::sync::atomic::Ordering::Relaxed;
                let (sent, recv) = crate::traffic::snapshot();
                let dials = crate::gate::client::DIAL_COUNT.load(Relaxed);
                let last_activity_epoch =
                    crate::gate::client::LAST_ACTIVITY_EPOCH.load(Relaxed);
                if !send_event(
                    &mut writer,
                    &HelperEvent::Traffic { sent, recv, dials, last_activity_epoch },
                )
                .await
                {
                    break;
                }
            }
            line = lines.next_line() => {
                let line = match line {
                    Ok(Some(l)) => l,
                    Ok(None) => { tracing::info!("tun-helper: GUI disconnected"); break; }
                    Err(e) => { tracing::warn!("tun-helper: socket read failed: {e}"); break; }
                };
                if line.trim().is_empty() {
                    continue;
                }
                let request: HelperRequest = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = send_event(&mut writer, &HelperEvent::Error {
                            message: format!("invalid helper request: {e}"),
                        }).await;
                        continue;
                    }
                };
                match request {
                    HelperRequest::Start { gate, server_hint, domains, bypass_domains, gaming_mode } => {
                        if let Some(mut old) = service.take() {
                            if let Err(e) = old.stop().await {
                                tracing::warn!("tun-helper: stop before restart failed: {e}");
                            }
                        }
                        router = None;
                        shared_gate = None;
                        crate::proxy::socks5::set_gaming_mode(gaming_mode);
                        let shared = Arc::new(tokio::sync::RwLock::new(gate));
                        let dom_router = Arc::new(DomainRouter::new(domains, bypass_domains));
                        match TunService::start(dom_router.clone(), shared.clone(), server_hint).await {
                            Ok(svc) => {
                                tracing::info!("tun-helper: TUN started");
                                service = Some(svc);
                                router = Some(dom_router);
                                shared_gate = Some(shared);
                                if !send_event(&mut writer, &HelperEvent::Started).await {
                                    break;
                                }
                            }
                            Err(e) => {
                                tracing::error!("tun-helper: TUN start failed: {e}");
                                if !send_event(&mut writer, &HelperEvent::Error { message: e }).await {
                                    break;
                                }
                            }
                        }
                    }
                    HelperRequest::Update { domains, bypass_domains, gaming_mode, gate } => {
                        if let Some(r) = &router {
                            r.set_domains(domains);
                            r.set_bypass_domains(bypass_domains);
                        }
                        crate::proxy::socks5::set_gaming_mode(gaming_mode);
                        if let (Some(g), Some(shared)) = (gate, shared_gate.as_ref()) {
                            *shared.write().await = Some(g);
                        }
                    }
                    HelperRequest::Stop => {
                        if let Some(mut svc) = service.take() {
                            if let Err(e) = svc.stop().await {
                                tracing::warn!("tun-helper: stop failed: {e}");
                            }
                        }
                        router = None;
                        shared_gate = None;
                        if !send_event(&mut writer, &HelperEvent::Stopped).await {
                            break;
                        }
                    }
                    HelperRequest::Shutdown => {
                        if let Some(mut svc) = service.take() {
                            if let Err(e) = svc.stop().await {
                                tracing::warn!("tun-helper: stop failed: {e}");
                            }
                        }
                        let _ = send_event(&mut writer, &HelperEvent::Stopped).await;
                        break;
                    }
                }
            }
        }
    }

    if let Some(mut svc) = service.take() {
        if let Err(e) = svc.stop().await {
            tracing::warn!("tun-helper: final stop failed: {e}");
            exit_code = 1;
        }
    }
    tracing::info!("tun-helper: exiting (code {exit_code})");
    exit_code
}

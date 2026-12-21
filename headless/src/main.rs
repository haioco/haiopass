//! HaioBypass Headless — the GUI-less Linux server build.
//!
//! Same in-process HaioGate tunnel, HTTP proxy and SOCKS5 (TCP+UDP) endpoints
//! as the desktop app, compiled without Tauri / WebView / GTK / keyring. The
//! proxy, tunnel, domain and config modules are pulled straight from
//! `src-tauri/src`, so there is one source of truth for the actual networking.
//!
//! Run `haiobypass-headless --help` for the command reference.

// Included desktop modules carry GUI-oriented helpers (`set_gaming_mode`,
// PAC generation, proxy consent, ...) that the server never calls.
#![allow(dead_code)]
#![allow(unused_imports)]
#![allow(clippy::needless_borrow)]

pub mod device;

#[path = "../../src-tauri/src/error.rs"]
pub mod error;
#[path = "../../src-tauri/src/config/mod.rs"]
pub mod config;
#[path = "../../src-tauri/src/gate/mod.rs"]
pub mod gate;
#[path = "../../src-tauri/src/proxy/mod.rs"]
pub mod proxy;
#[path = "../../src-tauri/src/domains/mod.rs"]
pub mod domains;
#[path = "../../src-tauri/src/netfix.rs"]
pub mod netfix;
// Byte counters incremented by the proxy/SOCKS5 relays (see traffic.rs).
#[path = "../../src-tauri/src/traffic.rs"]
pub mod traffic;

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;
use tracing::{info, warn};

const HELP: &str = "\
HaioBypass Headless 3.0 — GUI-less HaioGate proxy for Linux servers

USAGE:
  haiobypass-headless [COMMAND] [OPTIONS]

COMMANDS:
  run            Run the proxy in the foreground (default when no command)
  start          Start as a background daemon and write a PID file
  stop           Stop the daemon named by the PID file
  status         Show daemon state and a config summary
  set-key <URL>  Save a haio:// access key, then exit
  show-config    Print the effective configuration
  help           Show this help

OPTIONS:
  -c, --config <DIR>      Config directory (default $HOME/.haiobypass)
      --access-url <URL>  Access key (haio://...); also HAIO_ACCESS_URL
      --http-port <PORT>  HTTP proxy port (default 11032)
      --socks-port <PORT> SOCKS5 TCP+UDP port (default 11031)
      --bind <ADDR>       Listen address (default 127.0.0.1; use 0.0.0.0 for LAN)
      --bypass <A,B>      Extra domains that always go DIRECT (comma-separated)
      --pid-file <PATH>   PID file (default <config>/headless.pid)
      --log-level <LVL>   trace|debug|info|warn|error (default info)
      --device-cert <PEM> Leaf certificate for a device-locked key
      --device-key <PEM>  Matching private key (PKCS#8 PEM) for that key
      --device-id <ID>    Identity id for the PEM pair (default p_headless)
      --no-fetch          Skip the remote domain fetch, use cache/fallback
  -h, --help              Show this help

ENVIRONMENT (all CLI options have an env equivalent, useful for systemd):
  HAIO_CONFIG_DIR, HAIO_ACCESS_URL, HAIO_HTTP_PORT, HAIO_SOCKS_PORT,
  HAIO_BIND, HAIO_BYPASS, HAIO_PID_FILE, HAIO_LOG_LEVEL, HAIO_NO_FETCH=1,
  HAIO_DEVICE_CERT, HAIO_DEVICE_KEY, HAIO_DEVICE_ID, RUST_LOG

EXAMPLES:
  haiobypass-headless set-key 'haio://pass@example.com:443?sni=example.com'
  haiobypass-headless run --bind 0.0.0.0
  curl -x http://127.0.0.1:11032 https://example.com
  curl --socks5-hostname 127.0.0.1:11031 https://example.com

WARNING: binding to 0.0.0.0 exposes an unauthenticated open proxy. Restrict it
with a firewall to trusted networks. Loopback is the default.
";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct CliError(String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CliError {}

impl From<String> for CliError {
    fn from(s: String) -> Self { Self(s) }
}
impl From<&str> for CliError {
    fn from(s: &str) -> Self { Self(s.to_string()) }
}
impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self { Self(e.to_string()) }
}
impl From<crate::error::HaioError> for CliError {
    fn from(e: crate::error::HaioError) -> Self { Self(e.to_string()) }
}
impl From<device::DeviceError> for CliError {
    fn from(e: device::DeviceError) -> Self { Self(e.to_string()) }
}

type Result<T> = std::result::Result<T, CliError>;

// ---------------------------------------------------------------------------
// Options / CLI
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Options {
    config_dir: PathBuf,
    access_url: Option<String>,
    http_port: u16,
    socks_port: u16,
    bind: String,
    bypass: Vec<String>,
    pid_file: PathBuf,
    log_level: String,
    no_fetch: bool,
    /// Optional device-lock PEM pair. HaioGate account keys carry a
    /// `device_identity_id`; the private key normally lives in the desktop
    /// OS keyring, which a server does not have. Supplying both PEM files here
    /// loads the identity into the shared in-memory TLS registry.
    device_cert: Option<PathBuf>,
    device_key: Option<PathBuf>,
    device_id: String,
}

fn env_or(default: &str, key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_port(key: &str, default: u16) -> u16 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

impl Options {
    fn from_env() -> Self {
        let config_dir = PathBuf::from(env_or(
            config::Store::config_dir().to_string_lossy().as_ref(),
            "HAIO_CONFIG_DIR",
        ));
        let pid_file = PathBuf::from(env_or(
            config_dir.join("headless.pid").to_string_lossy().as_ref(),
            "HAIO_PID_FILE",
        ));
        let bypass = std::env::var("HAIO_BYPASS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Self {
            config_dir,
            access_url: std::env::var("HAIO_ACCESS_URL").ok(),
            http_port: env_port("HAIO_HTTP_PORT", 11032),
            socks_port: env_port("HAIO_SOCKS_PORT", 11031),
            bind: env_or("127.0.0.1", "HAIO_BIND"),
            bypass,
            pid_file,
            log_level: env_or("info", "RUST_LOG"),
            no_fetch: std::env::var("HAIO_NO_FETCH").map(|v| v == "1").unwrap_or(false),
            device_cert: std::env::var("HAIO_DEVICE_CERT").ok().map(PathBuf::from),
            device_key: std::env::var("HAIO_DEVICE_KEY").ok().map(PathBuf::from),
            device_id: env_or("p_headless", "HAIO_DEVICE_ID"),
        }
    }
}

fn next_value(args: &[String], i: &mut usize, flag: &str) -> Result<String> {
    *i += 1;
    if *i >= args.len() {
        return Err(CliError(format!("{} requires a value", flag)));
    }
    Ok(args[*i].clone())
}

/// Parse argv. Flags may appear before or after the command. Leftover
/// positional tokens are available to commands such as `set-key`.
fn parse_args() -> Result<(String, Vec<String>, Options)> {
    let mut opts = Options::from_env();
    // HAIO_LOG_LEVEL takes precedence over RUST_LOG for our own log level.
    if let Ok(level) = std::env::var("HAIO_LOG_LEVEL") {
        opts.log_level = level;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-h" | "--help" | "help" => return Ok(("help".into(), positional, opts)),
            "-c" | "--config" => {
                let v = next_value(&args, &mut i, a)?;
                opts.config_dir = PathBuf::from(v.clone());
                if std::env::var("HAIO_PID_FILE").is_err() {
                    opts.pid_file = opts.config_dir.join("headless.pid");
                }
            }
            "--access-url" => opts.access_url = Some(next_value(&args, &mut i, a)?),
            "--http-port" => {
                let v = next_value(&args, &mut i, a)?;
                opts.http_port = v.parse().map_err(|_| CliError(format!("invalid port: {}", v)))?;
            }
            "--socks-port" => {
                let v = next_value(&args, &mut i, a)?;
                opts.socks_port = v.parse().map_err(|_| CliError(format!("invalid port: {}", v)))?;
            }
            "--bind" => opts.bind = next_value(&args, &mut i, a)?,
            "--bypass" => {
                let v = next_value(&args, &mut i, a)?;
                opts.bypass.extend(
                    v.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                );
            }
            "--pid-file" => opts.pid_file = PathBuf::from(next_value(&args, &mut i, a)?),
            "--log-level" => opts.log_level = next_value(&args, &mut i, a)?,
            "--device-cert" => opts.device_cert = Some(PathBuf::from(next_value(&args, &mut i, a)?)),
            "--device-key" => opts.device_key = Some(PathBuf::from(next_value(&args, &mut i, a)?)),
            "--device-id" => opts.device_id = next_value(&args, &mut i, a)?,
            "--no-fetch" => opts.no_fetch = true,
            _ if a.starts_with('-') => return Err(CliError(format!("unknown option: {}", a))),
            _ => positional.push(a.to_string()),
        }
        i += 1;
    }

    let command = if positional.is_empty() {
        "run".to_string()
    } else {
        positional.remove(0)
    };
    Ok((command, positional, opts))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn mask_url(url: &str) -> String {
    if let Some(idx) = url.find("://") {
        let prefix_end = idx + 3;
        if let Some(at) = url[prefix_end..].find('@') {
            return format!("{}***{}", &url[..prefix_end], &url[prefix_end + at..]);
        }
    }
    url.to_string()
}

fn summary(store: &config::Store, opts: &Options) -> String {
    let s = store.get();
    let server = s
        .gate_config
        .as_ref()
        .map(|g| format!("{}:{} (sni {})", g.server, g.port, g.sni))
        .unwrap_or_else(|| "<no access key>".into());
    let source = match s.config_source {
        config::ConfigSource::Haiogate => "haiogate",
        config::ConfigSource::Manual => "manual",
    };
    format!(
        "access key : {}\n\
         key source : {}\n\
         http proxy : {}:{} (HTTP)\n\
         socks5     : {}:{} (TCP+UDP)\n\
         domains    : {} cached, {} bypass, {} presets\n\
         config dir : {}\n\
         pid file   : {}",
        server,
        source,
        opts.bind,
        s.http_proxy_port,
        opts.bind,
        s.proxy_port,
        s.cached_domains.len(),
        s.bypass_domains.len(),
        s.enabled_presets.len(),
        opts.config_dir.display(),
        opts.pid_file.display(),
    )
}

fn pid_from_file(path: &Path) -> Result<Option<i32>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s.trim().parse::<i32>().ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn process_alive(pid: i32) -> bool {
    // kill(pid, 0) only checks permissions/existence, it sends no signal.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_new(level)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn load_store(opts: &Options) -> Result<config::Store> {
    fs::create_dir_all(&opts.config_dir)?;
    // The desktop Store::config_dir() honours HAIO_CONFIG_DIR; make sure the
    // CLI --config value wins over an inherited env var.
    std::env::set_var("HAIO_CONFIG_DIR", &opts.config_dir);
    Ok(config::Store::load().unwrap_or_else(|e| {
        warn!("Could not load state ({}) — starting with defaults", e);
        config::Store::new()
    }))
}

/// Read an access key from stdin with terminal echo disabled, so the password
/// never lands in shell history or on screen. Falls back to a plain read when
/// stdin is not a TTY (piped input from a provisioning script).
fn prompt_access_url() -> Result<String> {
    use std::io::BufRead;
    eprint!("Access key (haio://password@server:port?sni=...): ");
    let _ = std::io::stderr().flush();

    #[cfg(unix)]
    let mut termios = {
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::isatty(libc::STDIN_FILENO) == 1
                && libc::tcgetattr(libc::STDIN_FILENO, &mut t) == 0
            {
                let mut no_echo = t;
                no_echo.c_lflag &= !libc::ECHO;
                let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &no_echo);
                Some(t)
            } else {
                None
            }
        }
    };

    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);

    #[cfg(unix)]
    if let Some(t) = termios.take() {
        unsafe {
            let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &t);
        }
    }

    read.map_err(|e| CliError(format!("read access key: {}", e)))?;
    eprintln!();
    let url = line.trim().to_string();
    if url.is_empty() {
        return Err("No access key entered".into());
    }
    Ok(url)
}

async fn cmd_set_key(opts: &Options, positional: &[String]) -> Result<()> {
    let url = match opts
        .access_url
        .clone()
        .or_else(|| positional.first().cloned())
    {
        Some(url) => url,
        None => prompt_access_url()?,
    };
    let gate = config::access_url::parse_access_url(&url)
        .ok_or("Invalid access key — expected haio://password@server:port?sni=...")?;
    let mut store = load_store(opts)?;
    store.get_mut().gate_config = Some(gate);
    store.get_mut().config_source = config::ConfigSource::Manual;
    store.save()?;
    println!("Saved access key: {}", mask_url(&url));
    println!("{}", summary(&store, opts));
    Ok(())
}

fn cmd_show_config(opts: &Options) -> Result<()> {
    let store = load_store(opts)?;
    println!("{}", summary(&store, opts));
    Ok(())
}

fn cmd_status(opts: &Options) -> Result<()> {
    match pid_from_file(&opts.pid_file)? {
        Some(pid) if process_alive(pid) => println!("running (pid {})", pid),
        _ => println!("stopped"),
    }
    let store = load_store(opts)?;
    println!("{}", summary(&store, opts));
    Ok(())
}

async fn cmd_stop(opts: &Options) -> Result<()> {
    let pid = pid_from_file(&opts.pid_file)?
        .ok_or("No PID file — daemon does not appear to be running")?;
    if !process_alive(pid) {
        let _ = fs::remove_file(&opts.pid_file);
        return Err(CliError(format!("Daemon pid {} is not running", pid)));
    }
    unsafe { libc::kill(pid, libc::SIGTERM) };
    // Give it a moment to shut down cleanly (stop listeners, drop PID file).
    for _ in 0..50 {
        if !process_alive(pid) {
            println!("stopped (pid {})", pid);
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let _ = fs::remove_file(&opts.pid_file);
    println!("force-stopped (pid {})", pid);
    Ok(())
}

/// Spawn `run` with all settings passed through the environment, so the
/// access-key password never appears in `ps` output.
async fn cmd_start(opts: &Options) -> Result<()> {
    if let Some(pid) = pid_from_file(&opts.pid_file)? {
        if process_alive(pid) {
            return Err(CliError(format!("Daemon already running (pid {})", pid)));
        }
    }
    fs::create_dir_all(&opts.config_dir)?;
    let log_path = opts.config_dir.join("headless.log");
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_err = log.try_clone()?;

    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg("run")
        .env("HAIO_CONFIG_DIR", &opts.config_dir)
        .env("HAIO_PID_FILE", &opts.pid_file)
        .env("HAIO_HTTP_PORT", opts.http_port.to_string())
        .env("HAIO_SOCKS_PORT", opts.socks_port.to_string())
        .env("HAIO_BIND", &opts.bind)
        .env("HAIO_LOG_LEVEL", &opts.log_level)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    if let Some(url) = &opts.access_url {
        cmd.env("HAIO_ACCESS_URL", url);
    }
    if !opts.bypass.is_empty() {
        cmd.env("HAIO_BYPASS", opts.bypass.join(","));
    }
    if opts.no_fetch {
        cmd.env("HAIO_NO_FETCH", "1");
    }
    // CLI device PEM flags must survive the detach too (env values are
    // inherited automatically, but explicit CLI arguments were being lost).
    if let Some(cert) = &opts.device_cert {
        cmd.env("HAIO_DEVICE_CERT", cert);
    }
    if let Some(key) = &opts.device_key {
        cmd.env("HAIO_DEVICE_KEY", key);
    }
    cmd.env("HAIO_DEVICE_ID", &opts.device_id);
    // Put the daemon in its own process group so a terminal hangup does not
    // take it down with the shell that started it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let child = cmd.spawn()?;
    fs::write(&opts.pid_file, child.id().to_string())?;
    println!("started (pid {}) — log: {}", child.id(), log_path.display());
    Ok(())
}

/// Resolve the domain set: persisted cache first, then a live fetch, then the
/// built-in fallback list. Any bypass domains (config + CLI) are layered on by
/// the router itself, which always checks them first.
async fn resolve_domains(store: &mut config::Store, opts: &Options) -> Vec<String> {
    let cached = store.get().cached_domains.clone();
    if !cached.is_empty() {
        info!("Using {} cached domains", cached.len());
        return cached;
    }
    if !opts.no_fetch {
        match domains::fetcher::fetch_domains().await {
            Ok(list) if !list.is_empty() => {
                info!("Fetched {} domains", list.len());
                store.get_mut().cached_domains = list.clone();
                store.get_mut().last_fetch = Some(chrono::Utc::now().timestamp());
                let _ = store.save();
                return list;
            }
            Ok(_) => warn!("Domain fetch returned an empty list"),
            Err(e) => warn!("Domain fetch failed ({}), using fallback", e),
        }
    }
    let fallback = domains::fallback::FALLBACK_DOMAINS
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    info!("Using {} built-in fallback domains", fallback.len());
    fallback
}

async fn cmd_run(opts: &Options) -> Result<()> {
    init_tracing(&opts.log_level);
    info!("HaioBypass Headless starting");

    let mut store = load_store(opts)?;
    if let Some(url) = &opts.access_url {
        let gate = config::access_url::parse_access_url(url)
            .ok_or("Invalid access key — expected haio://password@server:port?sni=...")?;
        store.get_mut().gate_config = Some(gate);
    }
    // CLI/config ports and bypass list are the authoritative runtime values.
    store.get_mut().http_proxy_port = opts.http_port;
    store.get_mut().proxy_port = opts.socks_port;
    for d in &opts.bypass {
        if !store.get().bypass_domains.contains(d) {
            store.get_mut().bypass_domains.push(d.clone());
        }
    }
    store.get_mut().enabled = true;
    store.save()?;

    let mut gate = store
        .get()
        .gate_config
        .clone()
        .ok_or("No access key saved. Run `set-key <URL>` or pass --access-url first.")?;

    // A device-locked key normally keeps its private key in the desktop OS
    // keyring. On a server, load an explicitly supplied PEM pair into the
    // shared in-memory TLS registry instead. Never persist the key here.
    if opts.device_cert.is_some() || opts.device_key.is_some() {
        let (cert, key) = match (&opts.device_cert, &opts.device_key) {
            (Some(c), Some(k)) => (c, k),
            _ => return Err("--device-cert and --device-key must be given together".into()),
        };
        let meta = device::DeviceCertificate {
            identity_id: opts.device_id.clone(),
            certificate_pem: std::fs::read_to_string(cert)
                .map_err(|e| CliError(format!("read device cert: {}", e)))?,
            ..Default::default()
        };
        let key_pem = std::fs::read_to_string(key)
            .map_err(|e| CliError(format!("read device key: {}", e)))?;
        device::identity::register_material(&meta, &key_pem)?;
        gate.device_identity_id = Some(meta.identity_id.clone());
        info!("loaded device identity '{}' from PEM files", meta.identity_id);
    }
    let server_label = format!("{}:{}", gate.server, gate.port);

    let tunnel = gate::manager::TunnelManager::new();
    tunnel.set(gate).await;
    let shared = tunnel.shared_config();

    let domains_list = resolve_domains(&mut store, opts).await;
    let bypass = store.get().bypass_domains.clone();

    // HTTP proxy. Bound to loopback unless --bind was given.
    let router = proxy::router::DomainRouter::new(domains_list.clone(), bypass.clone());
    let mut http = proxy::server::ProxyServer::new(opts.http_port, router, shared.clone());
    http.set_bind(&opts.bind);
    http.start().await?;

    // SOCKS5 (TCP + UDP). Uses the same live tunnel config; gaming mode keeps
    // idle UDP associations alive longer (useful for game servers).
    proxy::socks5::set_gaming_mode(store.get().gaming_mode);
    let mut socks = proxy::socks5::Socks5Server::new(opts.socks_port, shared.clone());
    socks.set_bind(&opts.bind);
    socks.start().await?;

    fs::write(&opts.pid_file, std::process::id().to_string())?;

    info!(
        "Ready — tunnel {}, HTTP proxy {}:{}, SOCKS5 {}:{}, {} domains",
        server_label,
        opts.bind,
        opts.http_port,
        opts.bind,
        opts.socks_port,
        domains_list.len()
    );
    if opts.bind == "0.0.0.0" || opts.bind == "::" {
        warn!("Listening on all interfaces with NO authentication — restrict with a firewall");
    }

    // Refresh the domain list every 60 minutes without interrupting traffic.
    let http_shared = Arc::new(RwLock::new(http));
    let refresh_handle = {
        let http_ref = http_shared.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60 * 60)).await;
                match domains::fetcher::fetch_domains().await {
                    Ok(list) if !list.is_empty() => {
                        info!("Refreshed domain list ({} entries)", list.len());
                        http_ref.read().await.set_domains(list).await;
                    }
                    Ok(_) => warn!("Domain refresh returned an empty list"),
                    Err(e) => warn!("Domain refresh failed: {}", e),
                }
            }
        })
    };

    // Wait for a termination signal, then shut down cleanly.
    #[cfg(unix)]
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = async {
            #[cfg(unix)]
            {
                sigterm.recv().await;
            }
            #[cfg(not(unix))]
            {
                std::future::pending::<()>().await;
            }
        } => {}
        _ = tokio::signal::ctrl_c() => {}
    }

    refresh_handle.abort();
    http_shared.write().await.stop().await?;
    socks.stop().await?;
    tunnel.clear().await;
    let _ = fs::remove_file(&opts.pid_file);
    info!("HaioBypass Headless stopped");
    Ok(())
}

#[tokio::main]
async fn main() {
    let (command, positional, opts) = match parse_args() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("haiobypass-headless: {}", e);
            std::process::exit(2);
        }
    };

    let result = match command.as_str() {
        "help" => {
            print!("{}", HELP);
            Ok(())
        }
        "set-key" => cmd_set_key(&opts, &positional).await,
        "show-config" => cmd_show_config(&opts),
        "status" => cmd_status(&opts),
        "stop" => cmd_stop(&opts).await,
        "start" => cmd_start(&opts).await,
        "run" => cmd_run(&opts).await,
        other => Err(CliError(format!(
            "unknown command: {}\n\nRun `haiobypass-headless --help`.",
            other
        ))),
    };

    if let Err(e) = result {
        eprintln!("haiobypass-headless: {}", e);
        std::process::exit(1);
    }
}

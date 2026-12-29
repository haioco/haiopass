//! GUI-side controller for the privileged TUN helper.
//!
//! The app process stays unprivileged. [`TunController::ensure_helper`]
//! launches the same executable with `--tun-helper` through the OS elevation
//! path (pkexec on Linux, osascript's administrator prompt on macOS, UAC
//! `runas` on Windows), waits for it to connect back, and then exchanges
//! line-delimited JSON requests/responses. Unix helpers connect to a private
//! 0700 Unix socket and must be uid 0; the Windows helper connects to a
//! loopback TCP listener and authenticates with a random per-launch token.
//! See `helper.rs` for the protocol and the privileged work.

use super::helper::{HelperEvent, HelperRequest};
use crate::config::GateConfig;

#[derive(Clone, Debug, Default)]
pub struct TunStatus {
    pub connected: bool,
    pub active: bool,
    pub last_error: Option<String>,
}

/// Everything the helper needs to bring the tunnel up.
#[derive(Clone, Debug)]
pub struct TunStartParams {
    pub gate: Option<GateConfig>,
    pub server_hint: Option<String>,
    pub domains: Vec<String>,
    pub bypass_domains: Vec<String>,
    pub gaming_mode: bool,
}

pub const TUN_UNSUPPORTED: &str = "tunnel mode is only available on Linux in this release";

#[cfg(unix)]
mod imp {
    use super::*;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::sync::mpsc;

    const HELPER_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);

    enum Incoming {
        Event(HelperEvent),
        Closed(String),
    }

    struct Conn {
        writer: tokio::net::unix::OwnedWriteHalf,
        rx: mpsc::UnboundedReceiver<Incoming>,
    }

    struct Inner {
        conn: Option<Conn>,
        socket_path: Option<PathBuf>,
        next_id: u64,
    }

    impl Inner {
        fn next_request_id(&mut self) -> u64 {
            self.next_id = self.next_id.wrapping_add(1).max(1);
            self.next_id
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            if let Some(path) = self.socket_path.take() {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub struct TunController {
        inner: tokio::sync::Mutex<Inner>,
        status: Arc<Mutex<TunStatus>>,
    }

    fn helper_socket_dir() -> PathBuf {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            if !runtime.is_empty() {
                return PathBuf::from(runtime).join("haiobypass");
            }
        }
        let uid = unsafe { libc::getuid() };
        std::env::temp_dir().join(format!("haiobypass-{uid}"))
    }

    #[cfg(target_os = "linux")]
    fn peer_is_root(stream: &tokio::net::UnixStream) -> Result<(), String> {
        match stream.peer_cred() {
            Ok(cred) if cred.uid() == 0 => Ok(()),
            Ok(cred) => Err(format!("helper socket peer is not root (uid {})", cred.uid())),
            Err(e) => Err(format!("cannot verify helper identity: {e}")),
        }
    }

    #[cfg(target_os = "macos")]
    fn peer_is_root(stream: &tokio::net::UnixStream) -> Result<(), String> {
        use std::os::unix::io::AsRawFd;
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
        if rc != 0 {
            return Err(format!(
                "cannot verify helper identity: {}",
                std::io::Error::last_os_error()
            ));
        }
        if uid == 0 {
            Ok(())
        } else {
            Err(format!("helper socket peer is not root (uid {uid})"))
        }
    }

    impl TunController {
        pub fn new() -> Self {
            Self {
                inner: tokio::sync::Mutex::new(Inner {
                    conn: None,
                    socket_path: None,
                    next_id: 0,
                }),
                status: Arc::new(Mutex::new(TunStatus::default())),
            }
        }

        pub fn status(&self) -> TunStatus {
            self.status
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default()
        }

        pub fn is_active(&self) -> bool {
            self.status.lock().map(|s| s.active).unwrap_or(false)
        }

        pub fn is_connected(&self) -> bool {
            self.status.lock().map(|s| s.connected).unwrap_or(false)
        }

        fn set_status<F: FnOnce(&mut TunStatus)>(&self, f: F) {
            if let Ok(mut st) = self.status.lock() {
                f(&mut st);
            }
        }

        /// Ensure the helper process is running and connected. Spawns it via
        /// pkexec (showing the system administrator prompt) when needed.
        pub async fn ensure_helper(&self) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            self.ensure_helper_locked(&mut inner, true).await
        }

        async fn ensure_helper_locked(
            &self,
            inner: &mut Inner,
            allow_pkexec: bool,
        ) -> Result<(), String> {
            if inner.conn.is_some() {
                return Ok(());
            }
            let elevated = super::super::readiness::is_elevated();
            if !allow_pkexec && !elevated {
                return Err(
                    "administrator authorization is required to start the tunnel helper".into(),
                );
            }

            let dir = helper_socket_dir();
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("cannot create helper socket directory {}: {e}", dir.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            let socket_path = dir.join("tun-helper.sock");
            let _ = std::fs::remove_file(&socket_path);
            let listener = tokio::net::UnixListener::bind(&socket_path)
                .map_err(|e| format!("cannot bind helper socket {}: {e}", socket_path.display()))?;

            let config_dir = crate::config::Store::config_dir();
            let _ = std::fs::create_dir_all(&config_dir);
            let log_file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(config_dir.join("tun-helper.log"))
                .ok();

            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot locate the application binary: {e}"))?;
            let sock_str = socket_path.to_string_lossy().to_string();

            let config_dir_str = config_dir.to_string_lossy().to_string();
            let mut cmd = if elevated {
                let mut c = Command::new(&exe);
                c.arg(super::super::HELPER_ARG)
                    .arg(&sock_str)
                    .arg(&config_dir_str)
                    .env("HAIO_CONFIG_DIR", &config_dir);
                c
            } else if cfg!(target_os = "macos") {
                // osascript blocks until the privileged helper exits, like
                // pkexec; the wait thread below also reports a cancelled
                // password prompt immediately.
                fn sh_quote(s: &str) -> String {
                    format!("'{}'", s.replace('\'', "'\"'\"'"))
                }
                // `do shell script` captures the command's stdout/stderr into
                // its result/error instead of passing our stderr fd through,
                // so helper logs would otherwise never reach tun-helper.log.
                let log_path = config_dir.join("tun-helper.log");
                let shell = format!(
                    "{} {} {} {} >>{} 2>&1",
                    sh_quote(&exe.to_string_lossy()),
                    super::super::HELPER_ARG,
                    sh_quote(&sock_str),
                    sh_quote(&config_dir_str),
                    sh_quote(&log_path.to_string_lossy())
                );
                let esc = shell.replace('\\', "\\\\").replace('"', "\\\"");
                let mut c = Command::new("osascript");
                c.arg("-e")
                    .arg(format!("do shell script \"{esc}\" with administrator privileges"));
                c
            } else {
                // pkexec scrubs the environment; the helper receives the
                // config dir as an argument instead. pkexec authorizes the
                // app binary itself (not an env wrapper), so the prompt
                // names HaioBypass and only a root-owned binary is run.
                let mut c = Command::new("pkexec");
                c.arg(&exe)
                    .arg(super::super::HELPER_ARG)
                    .arg(&sock_str)
                    .arg(&config_dir_str);
                c
            };
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            match log_file {
                Some(file) => cmd.stderr(Stdio::from(file)),
                None => cmd.stderr(Stdio::null()),
            };
            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(e) => {
                    let _ = std::fs::remove_file(&socket_path);
                    return Err(format!(
                        "could not launch the administrator prompt: {e} (tunnel mode needs administrator privileges)"
                    ));
                }
            };
            let pid = child.id();

            // Watch the pkexec/helper process so a cancelled prompt ("Not
            // authorized", wrong password, no polkit agent) is reported at
            // once instead of waiting for the accept timeout.
            let (exit_tx, mut exit_rx) =
                tokio::sync::oneshot::channel::<Result<std::process::ExitStatus, std::io::Error>>();
            let _ = std::thread::Builder::new()
                .name("tun-helper-wait".into())
                .spawn(move || {
                    let res = child.wait();
                    let _ = exit_tx.send(res);
                });

            let accepted = tokio::select! {
                _ = tokio::time::sleep(HELPER_CONNECT_TIMEOUT) => {
                    Err("timed out waiting for administrator authorization".to_string())
                }
                res = &mut exit_rx => {
                    match res {
                        Ok(Ok(st)) => Err(format!("administrator authorization was cancelled or pkexec exited ({st})")),
                        Ok(Err(e)) => Err(format!("administrator helper failed to start: {e}")),
                        Err(_) => Err("administrator helper exited before connecting".into()),
                    }
                }
                acc = listener.accept() => {
                    match acc {
                        Ok((stream, _)) => match peer_is_root(&stream) {
                            Ok(()) => Ok(stream),
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(format!("helper socket accept failed: {e}")),
                    }
                }
            };

            let stream = match accepted {
                Ok(stream) => stream,
                Err(e) => {
                    if pid != 0 {
                        unsafe {
                            libc::kill(pid as libc::pid_t, libc::SIGTERM);
                        }
                    }
                    let _ = std::fs::remove_file(&socket_path);
                    return Err(e);
                }
            };

            let (read_half, write_half) = stream.into_split();
            let (tx, rx) = mpsc::unbounded_channel::<Incoming>();
            let status = self.status.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(read_half).lines();
                loop {
                    match lines.next_line().await {
                        Ok(Some(line)) => {
                            let line = line.trim();
                            if line.is_empty() {
                                continue;
                            }
                            match serde_json::from_str::<HelperEvent>(line) {
                                Ok(ev) => {
                                    // Traffic totals belong to the GUI's
                                    // counters, not to the request/response
                                    // channel (a stray event there would be
                                    // read as "unexpected helper response").
                                    if let HelperEvent::Traffic {
                                        sent,
                                        recv,
                                        dials,
                                        last_activity_epoch,
                                    } = &ev
                                    {
                                        crate::traffic::set_remote(*sent, *recv);
                                        crate::gate::client::set_helper_activity(
                                            *dials,
                                            *last_activity_epoch,
                                        );
                                        continue;
                                    }
                                    if tx.send(Incoming::Event(ev)).is_err() {
                                        break;
                                    }
                                }
                                Err(e) => tracing::debug!("tun-helper: invalid event line: {e}"),
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                // The helper owns the engine counters/dials: they are gone with it.
                crate::traffic::set_remote(0, 0);
                crate::gate::client::set_helper_activity(0, 0);
                if let Ok(mut st) = status.lock() {
                    if st.active {
                        st.last_error = Some("tunnel helper disconnected".into());
                    }
                    st.connected = false;
                    st.active = false;
                }
                let _ = tx.send(Incoming::Closed("tunnel helper disconnected".into()));
            });

            inner.conn = Some(Conn {
                writer: write_half,
                rx,
            });
            inner.socket_path = Some(socket_path);
            self.set_status(|st| {
                st.connected = true;
                st.last_error = None;
            });
            tracing::info!("tun-helper connected");
            Ok(())
        }

        async fn request_locked(
            &self,
            inner: &mut Inner,
            req: &HelperRequest,
            timeout: Duration,
        ) -> Result<HelperEvent, String> {
            let Some(conn) = inner.conn.as_mut() else {
                return Err("tunnel helper is not running".into());
            };
            let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
            line.push('\n');
            if let Err(e) = conn.writer.write_all(line.as_bytes()).await {
                let msg = format!("tunnel helper write failed: {e}");
                inner.conn = None;
                self.set_status(|st| {
                    st.connected = false;
                    st.active = false;
                    st.last_error = Some(msg.clone());
                });
                return Err(msg);
            }
            let req_id = req.id();
            let deadline = tokio::time::Instant::now() + timeout;
            loop {
                let next = {
                    let Some(conn) = inner.conn.as_mut() else {
                        return Err("tunnel helper is not running".into());
                    };
                    match tokio::time::timeout_at(deadline, conn.rx.recv()).await {
                        Ok(Some(ev)) => Ok(ev),
                        Ok(None) => Err(None),
                        Err(_) => Err(Some("tunnel helper did not respond in time".to_string())),
                    }
                };
                match next {
                    Ok(Incoming::Event(HelperEvent::Hello { .. })) => continue,
                    Ok(Incoming::Event(ev)) => {
                        let matches = match &ev {
                            HelperEvent::Started { id } | HelperEvent::Stopped { id } => {
                                req_id.is_some() && *id == req_id
                            }
                            HelperEvent::Error { id, .. } => id.is_none() || *id == req_id,
                            _ => false,
                        };
                        if matches {
                            return Ok(ev);
                        }
                        // A response to an earlier request that timed out can
                        // still arrive (the helper handles requests serially).
                        // Never let it satisfy the current request.
                        tracing::debug!(
                            "tun-helper: ignoring late/unrelated event {ev:?} (waiting for request {req_id:?})"
                        );
                        continue;
                    }
                    Ok(Incoming::Closed(reason)) => {
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error = Some(reason.clone());
                        });
                        return Err(reason);
                    }
                    Err(Some(msg)) => return Err(msg),
                    Err(None) => {
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error = Some("tunnel helper closed the connection".into());
                        });
                        return Err("tunnel helper closed the connection".into());
                    }
                }
            }
        }

        /// Bring the TUN up through the helper. Does not raise the pkexec
        /// prompt itself: the frontend calls `launch_tun_helper` after its
        /// confirmation modal. When the app is already root the helper is
        /// spawned directly.
        pub async fn start(&self, params: TunStartParams) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            self.ensure_helper_locked(&mut inner, false).await?;
            let id = inner.next_request_id();
            let req = HelperRequest::Start {
                id: Some(id),
                gate: params.gate,
                server_hint: params.server_hint,
                domains: params.domains,
                bypass_domains: params.bypass_domains,
                gaming_mode: params.gaming_mode,
            };
            match self
                .request_locked(&mut inner, &req, Duration::from_secs(30))
                .await?
            {
                HelperEvent::Started { .. } => {
                    self.set_status(|st| {
                        st.active = true;
                        st.last_error = None;
                    });
                    Ok(())
                }
                HelperEvent::Error { message, .. } => {
                    self.set_status(|st| {
                        st.active = false;
                        st.last_error = Some(message.clone());
                    });
                    Err(message)
                }
                other => Err(format!("unexpected helper response: {other:?}")),
            }
        }

        /// Stop the tunnel and restore the OS (routes + DNS). The helper
        /// stays connected so re-enabling does not ask for the password again.
        pub async fn stop(&self) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            if inner.conn.is_none() {
                self.set_status(|st| st.active = false);
                return Ok(());
            }
            let id = inner.next_request_id();
            let req = HelperRequest::Stop { id: Some(id) };
            let result = self
                .request_locked(&mut inner, &req, Duration::from_secs(20))
                .await;
            self.set_status(|st| st.active = false);
            match result {
                Ok(HelperEvent::Stopped { .. }) => Ok(()),
                Ok(HelperEvent::Error { message, .. }) => {
                    self.set_status(|st| st.last_error = Some(message.clone()));
                    Err(message)
                }
                Ok(other) => Err(format!("unexpected helper response: {other:?}")),
                Err(e) => Err(e),
            }
        }

        /// Propagate a live domain/bypass/gaming/gate policy update to the
        /// running helper. Fire-and-forget (no-op when no helper is running).
        pub async fn update_policy(
            &self,
            domains: Vec<String>,
            bypass_domains: Vec<String>,
            gaming_mode: bool,
            gate: Option<GateConfig>,
        ) {
            let mut inner = self.inner.lock().await;
            let Some(conn) = inner.conn.as_mut() else {
                return;
            };
            let req = HelperRequest::Update {
                domains,
                bypass_domains,
                gaming_mode,
                gate,
            };
            match serde_json::to_string(&req) {
                Ok(mut line) => {
                    line.push('\n');
                    if let Err(e) = conn.writer.write_all(line.as_bytes()).await {
                        tracing::warn!("tun-helper: policy update failed: {e}");
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error = Some("tunnel helper disconnected".into());
                        });
                    }
                }
                Err(e) => tracing::warn!("tun-helper: cannot encode policy update: {e}"),
            }
        }

        /// Stop the tunnel and terminate the helper (app shutdown).
        pub async fn shutdown(&self) {
            let mut inner = self.inner.lock().await;
            if inner.conn.is_some() {
                let id = inner.next_request_id();
                let req = HelperRequest::Shutdown { id: Some(id) };
                let _ = self
                    .request_locked(&mut inner, &req, Duration::from_secs(10))
                    .await;
            }
            inner.conn = None;
            if let Some(path) = inner.socket_path.take() {
                let _ = std::fs::remove_file(path);
            }
            self.set_status(|st| {
                st.connected = false;
                st.active = false;
            });
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const HELPER_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    enum Incoming {
        Event(HelperEvent),
        Closed(String),
    }

    struct Conn {
        writer: tokio::net::tcp::OwnedWriteHalf,
        rx: mpsc::UnboundedReceiver<Incoming>,
    }

    struct Inner {
        conn: Option<Conn>,
        next_id: u64,
    }

    impl Inner {
        fn next_request_id(&mut self) -> u64 {
            self.next_id = self.next_id.wrapping_add(1).max(1);
            self.next_id
        }
    }

    pub struct TunController {
        inner: tokio::sync::Mutex<Inner>,
        status: Arc<Mutex<TunStatus>>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn launch_elevated(exe: &Path, args: &str) -> Result<(), String> {
        let verb = wide("runas");
        let file = wide(&exe.to_string_lossy());
        let params = wide(args);
        let h = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                std::ptr::null(),
                SW_HIDE,
            )
        };
        if (h as usize) <= 32 {
            Err(format!(
                "could not launch the administrator prompt (ShellExecuteW error {})",
                h as usize
            ))
        } else {
            Ok(())
        }
    }

    impl TunController {
        pub fn new() -> Self {
            Self {
                inner: tokio::sync::Mutex::new(Inner {
                    conn: None,
                    next_id: 0,
                }),
                status: Arc::new(Mutex::new(TunStatus::default())),
            }
        }

        pub fn status(&self) -> TunStatus {
            self.status
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default()
        }

        pub fn is_active(&self) -> bool {
            self.status.lock().map(|s| s.active).unwrap_or(false)
        }

        pub fn is_connected(&self) -> bool {
            self.status.lock().map(|s| s.connected).unwrap_or(false)
        }

        fn set_status<F: FnOnce(&mut TunStatus)>(&self, f: F) {
            if let Ok(mut st) = self.status.lock() {
                f(&mut st);
            }
        }

        /// Launch the elevated helper (UAC prompt) unless the app already
        /// runs elevated, then wait for its authenticated loopback connect.
        pub async fn ensure_helper(&self) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            self.ensure_helper_locked(&mut inner, true).await
        }

        async fn ensure_helper_locked(
            &self,
            inner: &mut Inner,
            allow_uac: bool,
        ) -> Result<(), String> {
            if inner.conn.is_some() {
                return Ok(());
            }
            let elevated = super::super::readiness::is_elevated();
            if !allow_uac && !elevated {
                return Err(
                    "administrator authorization is required to start the tunnel helper".into(),
                );
            }

            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(|e| format!("cannot bind helper loopback socket: {e}"))?;
            let addr = listener
                .local_addr()
                .map_err(|e| format!("cannot read helper loopback address: {e}"))?;
            let token = uuid::Uuid::new_v4().simple().to_string();
            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot locate the application binary: {e}"))?;
            let config_dir = crate::config::Store::config_dir();
            let _ = std::fs::create_dir_all(&config_dir);
            let config_dir_str = config_dir.to_string_lossy().to_string();

            let mut child_pid: Option<u32> = None;
            let mut exit_rx = None;
            if elevated {
                let mut child = Command::new(&exe)
                    .arg(super::super::HELPER_ARG)
                    .arg(addr.to_string())
                    .arg(&config_dir_str)
                    .arg(&token)
                    .env("HAIO_CONFIG_DIR", &config_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("cannot spawn tunnel helper: {e}"))?;
                child_pid = Some(child.id());
                let (tx, rx) =
                    tokio::sync::oneshot::channel::<Result<std::process::ExitStatus, std::io::Error>>();
                let _ = std::thread::Builder::new()
                    .name("tun-helper-wait".into())
                    .spawn(move || {
                        let res = child.wait();
                        let _ = tx.send(res);
                    });
                exit_rx = Some(rx);
            } else {
                // UAC prompt. ShellExecuteW("runas") returns immediately; the
                // elevated helper connects back to our loopback port with the
                // per-launch token below.
                let params = format!(
                    "{} {} \"{}\" {}",
                    super::super::HELPER_ARG,
                    addr,
                    config_dir_str.replace('"', "\\\""),
                    token
                );
                launch_elevated(&exe, &params)?;
            }

            let exit_fut = async {
                match exit_rx {
                    Some(rx) => match rx.await {
                        Ok(Ok(st)) => Err(format!(
                            "administrator authorization was cancelled or the helper exited ({st})"
                        )),
                        Ok(Err(e)) => Err(format!("administrator helper failed to start: {e}")),
                        Err(_) => Err("administrator helper exited before connecting".into()),
                    },
                    None => std::future::pending::<Result<TcpStream, String>>().await,
                }
            };
            tokio::pin!(exit_fut);

            let accepted: Result<TcpStream, String> = tokio::select! {
                _ = tokio::time::sleep(HELPER_CONNECT_TIMEOUT) => {
                    Err("timed out waiting for administrator authorization".to_string())
                }
                res = &mut exit_fut => res,
                acc = listener.accept() => {
                    acc.map(|(stream, _)| stream)
                        .map_err(|e| format!("helper socket accept failed: {e}"))
                }
            };

            let stream = match accepted {
                Ok(stream) => stream,
                Err(e) => {
                    if let Some(pid) = child_pid {
                        let _ = Command::new("taskkill")
                            .args(["/PID", &pid.to_string(), "/F"])
                            .creation_flags(CREATE_NO_WINDOW)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                    return Err(e);
                }
            };

            let (read_half, write_half) = stream.into_split();
            let mut lines = BufReader::new(read_half).lines();
            let first = match tokio::time::timeout(Duration::from_secs(15), lines.next_line()).await
            {
                Ok(Ok(Some(line))) => line,
                Ok(Ok(None)) => return Err("tunnel helper disconnected before handshake".into()),
                Ok(Err(e)) => return Err(format!("tunnel helper handshake read failed: {e}")),
                Err(_) => return Err("tunnel helper handshake timed out".into()),
            };
            match serde_json::from_str::<HelperEvent>(first.trim()) {
                Ok(HelperEvent::Hello { token: Some(ref got), .. }) if got == &token => {}
                Ok(HelperEvent::Hello { .. }) => {
                    return Err("tunnel helper handshake token mismatch".into())
                }
                _ => return Err("unexpected tunnel helper handshake".into()),
            }

            let (tx, rx) = mpsc::unbounded_channel::<Incoming>();
            let status = self.status.clone();
            tokio::spawn(async move {
                loop {
                    match lines.next_line().await {
                        Ok(Some(line)) => {
                            let line = line.trim();
                            if line.is_empty() {
                                continue;
                            }
                            match serde_json::from_str::<HelperEvent>(line) {
                                Ok(ev) => {
                                    if let HelperEvent::Traffic {
                                        sent,
                                        recv,
                                        dials,
                                        last_activity_epoch,
                                    } = &ev
                                    {
                                        crate::traffic::set_remote(*sent, *recv);
                                        crate::gate::client::set_helper_activity(
                                            *dials,
                                            *last_activity_epoch,
                                        );
                                        continue;
                                    }
                                    if tx.send(Incoming::Event(ev)).is_err() {
                                        break;
                                    }
                                }
                                Err(e) => tracing::debug!("tun-helper: invalid event line: {e}"),
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                crate::traffic::set_remote(0, 0);
                crate::gate::client::set_helper_activity(0, 0);
                if let Ok(mut st) = status.lock() {
                    if st.active {
                        st.last_error = Some("tunnel helper disconnected".into());
                    }
                    st.connected = false;
                    st.active = false;
                }
                let _ = tx.send(Incoming::Closed("tunnel helper disconnected".into()));
            });

            inner.conn = Some(Conn {
                writer: write_half,
                rx,
            });
            self.set_status(|st| {
                st.connected = true;
                st.last_error = None;
            });
            tracing::info!("tun-helper connected");
            Ok(())
        }

        async fn request_locked(
            &self,
            inner: &mut Inner,
            req: &HelperRequest,
            timeout: Duration,
        ) -> Result<HelperEvent, String> {
            let Some(conn) = inner.conn.as_mut() else {
                return Err("tunnel helper is not running".into());
            };
            let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
            line.push('\n');
            if let Err(e) = conn.writer.write_all(line.as_bytes()).await {
                let msg = format!("tunnel helper write failed: {e}");
                inner.conn = None;
                self.set_status(|st| {
                    st.connected = false;
                    st.active = false;
                    st.last_error = Some(msg.clone());
                });
                return Err(msg);
            }
            let req_id = req.id();
            let deadline = tokio::time::Instant::now() + timeout;
            loop {
                let next = {
                    let Some(conn) = inner.conn.as_mut() else {
                        return Err("tunnel helper is not running".into());
                    };
                    match tokio::time::timeout_at(deadline, conn.rx.recv()).await {
                        Ok(Some(ev)) => Ok(ev),
                        Ok(None) => Err(None),
                        Err(_) => Err(Some("tunnel helper did not respond in time".to_string())),
                    }
                };
                match next {
                    Ok(Incoming::Event(HelperEvent::Hello { .. })) => continue,
                    Ok(Incoming::Event(ev)) => {
                        let matches = match &ev {
                            HelperEvent::Started { id } | HelperEvent::Stopped { id } => {
                                req_id.is_some() && *id == req_id
                            }
                            HelperEvent::Error { id, .. } => id.is_none() || *id == req_id,
                            _ => false,
                        };
                        if matches {
                            return Ok(ev);
                        }
                        // A response to an earlier request that timed out can
                        // still arrive (the helper handles requests serially).
                        // Never let it satisfy the current request.
                        tracing::debug!(
                            "tun-helper: ignoring late/unrelated event {ev:?} (waiting for request {req_id:?})"
                        );
                        continue;
                    }
                    Ok(Incoming::Closed(reason)) => {
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error = Some(reason.clone());
                        });
                        return Err(reason);
                    }
                    Err(Some(msg)) => return Err(msg),
                    Err(None) => {
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error =
                                Some("tunnel helper closed the connection".into());
                        });
                        return Err("tunnel helper closed the connection".into());
                    }
                }
            }
        }

        pub async fn start(&self, params: TunStartParams) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            self.ensure_helper_locked(&mut inner, false).await?;
            let id = inner.next_request_id();
            let req = HelperRequest::Start {
                id: Some(id),
                gate: params.gate,
                server_hint: params.server_hint,
                domains: params.domains,
                bypass_domains: params.bypass_domains,
                gaming_mode: params.gaming_mode,
            };
            match self
                .request_locked(&mut inner, &req, Duration::from_secs(30))
                .await?
            {
                HelperEvent::Started { .. } => {
                    self.set_status(|st| {
                        st.active = true;
                        st.last_error = None;
                    });
                    Ok(())
                }
                HelperEvent::Error { message, .. } => {
                    self.set_status(|st| {
                        st.active = false;
                        st.last_error = Some(message.clone());
                    });
                    Err(message)
                }
                other => Err(format!("unexpected helper response: {other:?}")),
            }
        }

        pub async fn stop(&self) -> Result<(), String> {
            let mut inner = self.inner.lock().await;
            if inner.conn.is_none() {
                self.set_status(|st| st.active = false);
                return Ok(());
            }
            let id = inner.next_request_id();
            let req = HelperRequest::Stop { id: Some(id) };
            let result = self
                .request_locked(&mut inner, &req, Duration::from_secs(20))
                .await;
            self.set_status(|st| st.active = false);
            match result {
                Ok(HelperEvent::Stopped { .. }) => Ok(()),
                Ok(HelperEvent::Error { message, .. }) => {
                    self.set_status(|st| st.last_error = Some(message.clone()));
                    Err(message)
                }
                Ok(other) => Err(format!("unexpected helper response: {other:?}")),
                Err(e) => Err(e),
            }
        }

        pub async fn update_policy(
            &self,
            domains: Vec<String>,
            bypass_domains: Vec<String>,
            gaming_mode: bool,
            gate: Option<GateConfig>,
        ) {
            let mut inner = self.inner.lock().await;
            let Some(conn) = inner.conn.as_mut() else {
                return;
            };
            let req = HelperRequest::Update {
                domains,
                bypass_domains,
                gaming_mode,
                gate,
            };
            match serde_json::to_string(&req) {
                Ok(mut line) => {
                    line.push('\n');
                    if let Err(e) = conn.writer.write_all(line.as_bytes()).await {
                        tracing::warn!("tun-helper: policy update failed: {e}");
                        inner.conn = None;
                        self.set_status(|st| {
                            st.connected = false;
                            st.active = false;
                            st.last_error = Some("tunnel helper disconnected".into());
                        });
                    }
                }
                Err(e) => tracing::warn!("tun-helper: cannot encode policy update: {e}"),
            }
        }

        pub async fn shutdown(&self) {
            let mut inner = self.inner.lock().await;
            if inner.conn.is_some() {
                let id = inner.next_request_id();
                let req = HelperRequest::Shutdown { id: Some(id) };
                let _ = self
                    .request_locked(&mut inner, &req, Duration::from_secs(10))
                    .await;
            }
            inner.conn = None;
            self.set_status(|st| {
                st.connected = false;
                st.active = false;
            });
        }
    }
}

pub use imp::TunController;

pub mod app;
pub mod config;
pub mod gate;
pub mod domains;
pub mod proxy;
pub mod osproxy;
pub mod appproxy;
pub mod autostart;
pub mod health;
pub mod tray;
pub mod updater;
pub mod error;
pub mod webview_check;
pub mod portal;
pub mod device;
pub mod netfix;
pub mod traffic;
pub mod tun;

use std::sync::Arc;
use tokio::sync::RwLock;
use tauri::Manager;
use tauri::Emitter;

pub struct AppState {
    pub config: Arc<RwLock<config::Store>>,
    pub proxy: Arc<RwLock<Option<proxy::server::ProxyServer>>>,
    /// Loopback SOCKS5 listener used for UDP-capable applications.
    pub socks5: Arc<RwLock<Option<proxy::socks5::Socks5Server>>>,
    /// Controller for the privileged TUN helper (Linux beta). The GUI stays
    /// unprivileged; the helper process owns the TUN device, routing and DNS
    /// while connection mode is `tun` and the connection is enabled. The
    /// loopback listeners above still run in tun mode for per-app launches.
    pub tun: Arc<tun::controller::TunController>,
    pub tunnel: Arc<RwLock<gate::manager::TunnelManager>>,
    pub domains: Arc<RwLock<domains::store::DomainStore>>,
    pub os_proxy: Arc<RwLock<osproxy::OsProxy>>,
    pub app_proxy: Arc<RwLock<appproxy::AppProxyRegistry>>,
    pub interval_handle: Arc<RwLock<Option<tauri::async_runtime::JoinHandle<()>>>>,
    pub health_handle: Arc<RwLock<Option<tauri::async_runtime::JoinHandle<()>>>>,
    /// Portal (OTP / HaioGate / billing) client. Additive: if initialization
    /// fails the VPN keeps working and the HaioGate tab shows a retry state.
    pub portal: Arc<portal::PortalService>,
    /// Device identity: OS-keyring private key + enrolled certificate. Additive:
    /// legacy password configs never touch it.
    pub device: Arc<device::DeviceService>,
}

/// Round the native macOS window itself (not just the web content): clip the
/// content view's layer with the same corner radius as `.app-shell` in CSS
/// (28px), so the AppKit window frame/shadow follow the rounded shape.
/// The window is frameless + transparent (tauri.conf.json), so without this
/// the OS window stays square while only the inner content looks rounded.
#[cfg(target_os = "macos")]
fn apply_macos_corner_radius(window: &tauri::WebviewWindow, radius: f64) {
    use std::ffi::{c_char, c_void, CString};

    type Obj = *mut c_void;
    type Sel = *mut c_void;
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend(obj: Obj, sel: Sel, ...) -> Obj;
    }

    unsafe {
        let Ok(ns_window) = window.ns_window() else {
            return;
        };
        if ns_window.is_null() {
            return;
        }
        let sel = |name: &str| {
            let c = CString::new(name).unwrap_or_default();
            unsafe { sel_registerName(c.as_ptr()) }
        };
        let recv_obj: unsafe extern "C" fn(Obj, Sel) -> Obj =
            std::mem::transmute(objc_msgSend as *const ());
        let send_bool: unsafe extern "C" fn(Obj, Sel, bool) -> () =
            std::mem::transmute(objc_msgSend as *const ());
        let send_f64: unsafe extern "C" fn(Obj, Sel, f64) -> () =
            std::mem::transmute(objc_msgSend as *const ());

        let content_view = recv_obj(ns_window.cast(), sel("contentView"));
        if content_view.is_null() {
            return;
        }
        send_bool(content_view, sel("setWantsLayer:"), true);
        let layer = recv_obj(content_view, sel("layer"));
        if layer.is_null() {
            return;
        }
        send_f64(layer, sel("setCornerRadius:"), radius);
        send_bool(layer, sel("setMasksToBounds:"), true);

        // Make the native window/theme frame itself transparent + clipped so the
        // corners show the desktop (no square dark backing) and the window shadow
        // is recomputed from the rounded shape.
        let send_void: unsafe extern "C" fn(Obj, Sel) =
            std::mem::transmute(objc_msgSend as *const ());
        send_bool(ns_window.cast(), sel("setOpaque:"), false);
        send_bool(ns_window.cast(), sel("setHasShadow:"), true);
        let superview = recv_obj(content_view, sel("superview"));
        if !superview.is_null() {
            send_bool(superview, sel("setWantsLayer:"), true);
            let slayer = recv_obj(superview, sel("layer"));
            if !slayer.is_null() {
                send_f64(slayer, sel("setCornerRadius:"), radius);
                send_bool(slayer, sel("setMasksToBounds:"), true);
            }
        }
        send_void(ns_window.cast(), sel("invalidateShadow"));
    }
}

pub fn run() {
    // Privileged TUN helper mode: same executable, spawned by the GUI via
    // pkexec. Must run before Tauri/tracing/single-instance are initialised.
    if std::env::args().nth(1).as_deref() == Some(tun::HELPER_ARG) {
        let socket = std::env::args().nth(2).unwrap_or_default();
        let config_dir = std::env::args().nth(3).unwrap_or_default();
        let token = std::env::args().nth(4).filter(|t| !t.is_empty());
        tun::run_helper_cli(socket, config_dir, token);
    }
    eprintln!("[HaioBypass] Starting application...");
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    // Must run before any window exists: a missing WebView2 runtime (typically
    // after an auto-update, or when it was installed for another Windows
    // account) makes the webview fail with an opaque error box.
    webview_check::preflight();

    // Register panic hook for crash sentinel
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Restore proxy on crash if sentinel exists
        let sentinel = config::Store::config_dir().join("proxy.sentinel");
        if sentinel.exists() {
            let _ = std::fs::remove_file(&sentinel);
            // Attempt to clear OS proxy
            let _ = std::process::Command::new("gsettings")
                .args(["set", "org.gnome.system.proxy", "mode", "'none'"])
                .output();
            // Remove stale QUIC block rule from previous session
            let _ = osproxy::quic::unblock();
            // Restore routing if a TUN-mode session died with the process.
            // Only possible when this process is privileged; otherwise the
            // next privileged helper start cleans up after the crashed one.
            if tun::readiness::is_elevated() {
                let _ = tun::cleanup_stale_routes();
            }
        }
        prev_hook(info);
    }));

    let mut config = config::Store::load().unwrap_or_else(|e| {
        tracing::warn!("Failed to load config, using defaults: {}", e);
        config::Store::new()
    });

    // One-time cleanup: revision 1 of the Google "direct" preset added the
    // identity endpoints to the bypass list. Google then saw the Iranian IP
    // during sign-in and Gemini/Flow answered 403. Remove exactly those two
    // entries once; the user can still add them back manually.
    // Revision 3: the preset also carried www.google.com (region check) and
    // the googleusercontent/gstatic/font hosts Gemini/Flow load images
    // through — same 403 symptom. Strip all six from existing installs.
    if config.get().preset_revision < 3 {
        const GOOGLE_AI_TUNNEL_ONLY: [&str; 6] = [
            "accounts.google.com",
            "apis.google.com",
            "www.google.com",
            "googleusercontent.com",
            "gstatic.com",
            "fonts.googleapis.com",
        ];
        let before = config.get().bypass_domains.len();
        config.get_mut().bypass_domains.retain(|domain| {
            !GOOGLE_AI_TUNNEL_ONLY.contains(&domain.as_str())
        });
        config.get_mut().preset_revision = 3;
        if before != config.get().bypass_domains.len() {
            tracing::info!("Removed Google AI tunnel-only domains from the direct list");
        }
        let _ = config.save();
    }

    // Remove dropped payloads from versions ≤ 2.0.3. The in-process client
    // extracts nothing; a stale haio-proxy.exe left in the config dir is
    // itself an antivirus flag.
    for legacy in ["haio-proxy", "haio-proxy.exe", "haio-proxy.log", "config.json"] {
        let path = config::Store::config_dir().join(legacy);
        if path.exists() {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!("Removed legacy artifact {}", path.display()),
                Err(e) => tracing::warn!(
                    "Could not remove legacy artifact {}: {}",
                    path.display(),
                    e
                ),
            }
        }
    }

    // Crash sentinel check — if sentinel exists from previous crash, restore proxy
    if config::Store::config_dir().join("proxy.sentinel").exists() {
        tracing::warn!("Crash sentinel found — restoring OS proxy and clearing presets");
        let _ = std::fs::remove_file(config::Store::config_dir().join("proxy.sentinel"));
        // Clear OS proxy (Linux gsettings, the most common desktop)
        let _ = std::process::Command::new("gsettings")
            .args(["set", "org.gnome.system.proxy", "mode", "'none'"])
            .output();
        // Remove stale QUIC block rule left by the crashed session
        let _ = osproxy::quic::unblock();
        // Restore routing if a TUN-mode session died with the process
        // (requires privileges; the helper also cleans up on its next start)
        if tun::readiness::is_elevated() {
            let _ = tun::cleanup_stale_routes();
        }
    }

    let state = Arc::new(AppState {
        config: Arc::new(RwLock::new(config)),
        proxy: Arc::new(RwLock::new(None)),
        socks5: Arc::new(RwLock::new(None)),
        tun: Arc::new(tun::controller::TunController::new()),
        tunnel: Arc::new(RwLock::new(gate::manager::TunnelManager::new())),
        domains: Arc::new(RwLock::new(domains::store::DomainStore::new())),
        os_proxy: Arc::new(RwLock::new(osproxy::OsProxy::new())),
        app_proxy: Arc::new(RwLock::new(appproxy::AppProxyRegistry::new())),
        interval_handle: Arc::new(RwLock::new(None)),
        health_handle: Arc::new(RwLock::new(None)),
        portal: Arc::new(portal::PortalService::new()),
        device: Arc::new(device::DeviceService::new()),
    });

    let app_state = state.clone();
    let window_state = state.clone();

    let started = tauri::Builder::default()
        // Registered before every other plugin: a second launch must surface
        // the running window, never start a competing local proxy.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            app::commands::enable_proxy,
            app::commands::disable_proxy,
            app::commands::get_status,
            app::commands::test_connection,
            app::commands::network_diagnostics,
            app::commands::check_domain,
            app::commands::repair_winnat,
            app::commands::collect_diagnostics,
            app::commands::save_config,
            app::commands::delete_config,
            app::commands::get_state,
            app::commands::get_bypass_domains,
            app::commands::add_bypass_domain,
            app::commands::remove_bypass_domain,
            app::commands::set_bypass_domains,
            app::commands::connect_gate,
            app::commands::get_presets,
            app::commands::toggle_preset,
            app::commands::refresh_domains,
            app::commands::set_port,
            app::commands::set_autostart,
            app::commands::set_minimize_to_tray,
            app::commands::set_proxy_consent,
            app::commands::set_quic_block,
            app::commands::set_gaming_mode,
            app::commands::set_connection_mode,
            app::commands::launch_tun_helper,
            app::commands::get_traffic_stats,
            app::commands::launch_app,
            app::commands::list_per_app,
            app::commands::add_per_app,
            app::commands::remove_per_app,
            app::commands::launch_per_app,
            app::commands::list_running_apps,
            app::commands::pick_app_path,
            app::commands::set_proxy_port,
            app::commands::check_for_updates,
            app::commands::install_update,
            app::commands::quit_and_restore,
            portal::commands::portal_session,
            portal::commands::portal_request_otp,
            portal::commands::portal_login_otp,
            portal::commands::portal_logout,
            portal::commands::portal_me,
            portal::commands::portal_shahkar_verify,
            portal::commands::portal_list_packages,
            portal::commands::portal_list_accounts,
            portal::commands::portal_account_detail,
            portal::commands::portal_sync_quota,
            portal::commands::portal_start_buy,
            portal::commands::portal_start_renew,
            portal::commands::portal_buy_plan,
            portal::commands::portal_invoice,
            portal::commands::portal_invoice_pay,
            portal::commands::portal_list_orgs,
            portal::commands::portal_open_payment,
            portal::commands::portal_reconcile_pending,
            portal::commands::portal_pending_purchase,
            portal::commands::portal_cancel_pending,
            portal::commands::portal_apply_config,
            portal::commands::portal_add_member,
            portal::commands::portal_rotate_member,
            portal::commands::portal_revoke_member,
            portal::commands::portal_preview_invite,
            portal::commands::portal_enroll_invite,
            portal::commands::portal_primary_invite,
            portal::commands::portal_member_invite,
            portal::commands::portal_primary_enroll,
            portal::commands::portal_primary_reset_device,
            portal::commands::portal_member_reset_device,
            portal::commands::portal_list_invites,
            portal::commands::portal_cancel_invite,
            portal::commands::portal_device_identity,
            portal::commands::portal_forget_device_identity,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let state = state.clone();

            #[cfg(target_os = "macos")]
            if let Some(main_window) = app.get_webview_window("main") {
                apply_macos_corner_radius(&main_window, 28.0);
            }

            let tray_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                tray::setup_tray(&tray_handle).await;
            });

            let enable_handle = app_handle.clone();
            let portal_state = state.clone();
            let enable_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let (enabled, mode) = {
                    let config = enable_state.config.read().await;
                    (config.get().enabled, config.get().connection_mode)
                };
                if enabled {
                    if matches!(mode, config::ConnectionMode::Tun)
                        && !crate::tun::readiness::is_elevated()
                    {
                        // Tunnel was active when the app last quit, but the
                        // GUI is unprivileged now: the privileged helper must
                        // be authorized by the user from the UI. Mark the
                        // connection off so the home screen offers Connect
                        // (and its admin prompt) instead of a false ON.
                        let mut config = enable_state.config.write().await;
                        config.get_mut().enabled = false;
                        let _ = config.save();
                    } else {
                        let _ = crate::app::commands::enable_proxy(enable_handle).await;
                    }
                }
            });

            // Background update check on startup — emits update:available
            let update_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                match crate::updater::check(&update_handle).await {
                    Ok(Some(update)) => {
                        tracing::info!("Update available: v{}", update.version);
                        let _ = update_handle.emit(
                            "update:available",
                            serde_json::json!({
                                "version": update.version,
                                "notes": update.notes,
                            }),
                        );
                    }
                    Ok(None) => tracing::info!("App is up to date"),
                    Err(e) => tracing::warn!("Startup update check failed: {}", e),
                }
            });

            // Load enrolled device material into the TLS registry before any
            // dial. Failure is logged (a missing keyring entry after a reinstall
            // is expected); the health probe then reports the tunnel down and
            // the UI offers re-enrollment.
            let device_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let meta = {
                    let config = device_state.config.read().await;
                    config.get().device_certificate.clone()
                };
                if let Some(meta) = meta {
                    if let Err(err) = device_state.device.commit(&meta) {
                        tracing::warn!(
                            "device identity {} could not be loaded: {}",
                            meta.identity_id,
                            err.code
                        );
                    }
                }
            });

            // Restore the portal session in the background: read the keyring,
            // validate /auth/me/, refresh once if needed, then tell the UI.
            // Never blocks launch, the proxy, or the updater.
            let portal_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                let view = portal_state.portal.restore().await;
                let _ = portal_handle.emit("portal:session", view);
            });

            Ok(())
        })
        .on_window_event(move |window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app_handle = window.app_handle().clone();
                let window = window.clone();
                let state = window_state.clone();
                tauri::async_runtime::spawn(async move {
                    let hide_to_tray = state.config.read().await.get().minimize_to_tray;
                    if hide_to_tray {
                        // Keep running in the tray — the bypass stays active;
                        // restoring the window is one tray click away. Drop
                        // the Dock/taskbar entry too so only the tray icon
                        // remains until the window is opened again.
                        tray::hide_main_window(&app_handle, &window);
                    } else {
                        let _ = crate::app::commands::quit_and_cleanup(state).await;
                        app_handle.exit(0);
                    }
                });
            }
        })
        .run(tauri::generate_context!());

    // When window creation fails — the usual cause on Windows being a WebView2
    // runtime the loader cannot use — `.expect()` aborted into an opaque state:
    // the process lingered behind the loader's own English message box with no
    // window and no way forward, which users reported as "the app won't run".
    // Explain it in Persian and exit cleanly instead of hanging.
    if let Err(e) = started {
        tracing::error!("HaioBypass could not create its window: {}", e);
        webview_check::show_native_dialog(
            "HaioBypass — WebView2",
            "برنامه نتوانست پنجره را نمایش دهد. لطفاً WebView2 Runtime را نصب کنید:\n\n\
             https://go.microsoft.com/fwlink/p/?LinkId=2124703\n\n\
             سپس برنامه را دوباره اجرا کنید.\n\n\
             HaioBypass could not create its window. Please install the WebView2\n\
             Runtime from the link above and start the app again.",
        );
        std::process::exit(1);
    }
}

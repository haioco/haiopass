use std::sync::OnceLock;
use tauri::{
    tray::{TrayIconBuilder, TrayIconEvent, MouseButton, MouseButtonState},
    menu::{Menu, MenuItem},
    AppHandle, Manager, Runtime, Window,
};

pub const TRAY_ID: &str = "haio-tray";

static STATUS_ITEM: OnceLock<MenuItem<tauri::Wry>> = OnceLock::new();

/// Show the main window and restore its Dock (macOS) or taskbar entry
/// (Windows/Linux). The window close button hides both together, so any
/// path that brings the window back (tray click, tray menu, second launch)
/// has to restore the Dock/taskbar presence too.
pub fn show_main_window<R: Runtime>(app_handle: &AppHandle<R>) {
    #[cfg(target_os = "macos")]
    let _ = app_handle.set_dock_visibility(true);
    if let Some(window) = app_handle.get_webview_window("main") {
        #[cfg(not(target_os = "macos"))]
        let _ = window.set_skip_taskbar(false);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Hide the main window to the tray and drop its Dock / taskbar entry so the
/// running app is reachable only through the tray icon. The bypass and its
/// local proxy listeners stay alive.
pub fn hide_main_window<R: Runtime>(app_handle: &AppHandle<R>, window: &Window<R>) {
    #[cfg(not(target_os = "macos"))]
    let _ = window.set_skip_taskbar(true);
    let _ = window.hide();
    #[cfg(target_os = "macos")]
    let _ = app_handle.set_dock_visibility(false);
    #[cfg(not(target_os = "macos"))]
    let _ = app_handle;
}

/// Reflect proxy state in the tray: a visible indicator of "the system
/// proxy is currently modified" while the bypass is active.
pub fn update_status(app_handle: &tauri::AppHandle, enabled: bool) {
    let tooltip = if enabled {
        "HaioBypass — Proxy: ON (system proxy redirected)"
    } else {
        "HaioBypass — Proxy: OFF"
    };
    if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tooltip));
    }
    if let Some(item) = STATUS_ITEM.get() {
        let _ = item.set_text(if enabled { "Status: ON" } else { "Status: OFF" });
    }
}

pub async fn setup_tray(app_handle: &tauri::AppHandle) {
    let toggle = MenuItem::with_id(app_handle, "toggle", "Toggle Proxy", true, None::<&str>).unwrap();
    let status = MenuItem::with_id(app_handle, "status", "Status: OFF", false, None::<&str>).unwrap();
    let open = MenuItem::with_id(app_handle, "open", "Open Window", true, None::<&str>).unwrap();
    let quit = MenuItem::with_id(app_handle, "quit", "Quit", true, None::<&str>).unwrap();

    let _ = STATUS_ITEM.set(status.clone());

    let menu = Menu::with_items(app_handle, &[&toggle, &status, &open, &quit]).unwrap();

    // Dedicated transparent tray icon (macOS menu bar / Windows taskbar):
    // the dark app icon is illegible at tray size, so embed tray.png
    // (transparent background) instead of the default window icon.
    let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
        .unwrap_or_else(|_| app_handle.default_window_icon().unwrap().clone());

    let _tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon)
        .menu(&menu)
        .tooltip("HaioBypass — Proxy: OFF")
        .on_menu_event(move |app, event| {
            match event.id.as_ref() {
                "toggle" => {
                    let app_handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app_handle.state::<std::sync::Arc<crate::AppState>>();
                        let enabled = state.config.read().await.get().enabled;
                        if enabled {
                            let _ = crate::app::commands::disable_proxy(app_handle.clone()).await;
                        } else {
                            let _ = crate::app::commands::enable_proxy(app_handle.clone()).await;
                        }
                    });
                }
                "open" => show_main_window(app),
                "quit" => {
                    let app_handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app_handle.state::<std::sync::Arc<crate::AppState>>();
                        let _ = crate::app::commands::quit_and_restore(state).await;
                        app_handle.exit(0);
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main_window(tray.app_handle());
            }
        })
        .build(app_handle)
        .unwrap();
}

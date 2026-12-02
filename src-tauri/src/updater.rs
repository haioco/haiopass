use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

pub struct PendingUpdate {
    pub version: String,
    pub notes: Option<String>,
}

fn updater(app: &AppHandle) -> crate::error::Result<tauri_plugin_updater::Updater> {
    app.updater()
        .map_err(|e| crate::error::HaioError::Other(format!("Updater unavailable: {}", e)))
}

/// Windows 7/8 cannot run the modern build (Rust and WebView2 dropped them).
/// They must stay on the frozen Win7 artifact, so never offer them an update.
#[cfg(windows)]
fn legacy_windows() -> bool {
    use std::sync::OnceLock;
    static LEGACY: OnceLock<bool> = OnceLock::new();
    *LEGACY.get_or_init(|| {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("cmd")
            .args(["/c", "ver"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        match output {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                text.split("Version ")
                    .nth(1)
                    .and_then(|rest| rest.split('.').next())
                    .and_then(|major| major.trim().parse::<u32>().ok())
                    .map(|major| major < 10)
                    .unwrap_or(false)
            }
            Err(_) => false,
        }
    })
}

#[cfg(not(windows))]
fn legacy_windows() -> bool {
    false
}

/// Check the updater endpoint for a newer release.
pub async fn check(app: &AppHandle) -> crate::error::Result<Option<PendingUpdate>> {
    if legacy_windows() {
        return Ok(None);
    }
    let update = updater(app)?
        .check()
        .await
        .map_err(|e| crate::error::HaioError::Other(format!("Update check failed: {}", e)))?;

    Ok(update.map(|u| PendingUpdate {
        version: u.version.clone(),
        notes: u.body.clone(),
    }))
}

/// Download and install the pending update. The caller must restart the
/// app afterwards (`AppHandle::restart()`).
pub async fn download_and_install(app: &AppHandle) -> crate::error::Result<()> {
    if legacy_windows() {
        return Err(crate::error::HaioError::Other(
            "Automatic updates are disabled on this Windows version".into(),
        ));
    }
    let update = updater(app)?
        .check()
        .await
        .map_err(|e| crate::error::HaioError::Other(format!("Update check failed: {}", e)))?
        .ok_or_else(|| {
            crate::error::HaioError::Other("No update available to install".into())
        })?;

    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| crate::error::HaioError::Other(format!("Update install failed: {}", e)))
}

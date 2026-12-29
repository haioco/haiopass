use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

/// Where a user who cannot auto-update (read-only install location) can
/// download the new release manually.
pub const DOWNLOAD_URL: &str = "https://github.com/haioco/haiopass/releases/latest";

pub struct PendingUpdate {
    pub version: String,
    pub notes: Option<String>,
    /// True when the install location is not writable by this user, so the
    /// in-place updater cannot replace the binary. The UI should offer a
    /// manual download instead of an install button that will fail.
    pub manual: bool,
    pub download_url: String,
}

/// The file the updater must replace.
///
/// `tauri::current_exe()` inside a Linux AppImage resolves to the binary on
/// the read-only FUSE mount (`/tmp/.mount*/usr/bin/...`), so the plugin's
/// AppImage install (rename the running binary aside, write the new one)
/// fails there with `Permission denied (os error 13)`. The real, writable
/// AppImage file is published in `$APPIMAGE` by the AppImage runtime — the
/// same value the autostart entry already uses.
fn install_target() -> std::io::Result<PathBuf> {
    let appimage = std::env::var_os("APPIMAGE");
    Ok(pick_install_target(
        appimage.as_deref(),
        std::env::current_exe()?,
        cfg!(target_os = "linux"),
    ))
}

/// Pure helper so the `$APPIMAGE` selection is unit-testable without a
/// running AppImage.
fn pick_install_target(
    appimage: Option<&std::ffi::OsStr>,
    current_exe: PathBuf,
    is_linux: bool,
) -> PathBuf {
    if is_linux {
        if let Some(p) = appimage.filter(|p| Path::new(p).is_absolute()) {
            return PathBuf::from(p);
        }
    }
    current_exe
}

/// Can this process create/write files in the install target's directory?
/// A temp-file probe is the only reliable answer across .deb installs
/// (/usr/bin is root-owned), portable executables in Program Files, and
/// AppImages the user downloaded (writable). Metadata permission bits lie
/// for root-owned dirs when running as root/sudo, ACLs, and FUSE mounts.
fn target_dir_writable(target: &Path) -> bool {
    let Some(dir) = target.parent() else {
        return false;
    };
    let probe = dir.join(format!(".haiobypass-update-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn manual_error() -> crate::error::HaioError {
    crate::error::HaioError::Other(format!(
        "This install location is not writable, so automatic update cannot replace the app. \
         Download the latest version from {DOWNLOAD_URL}"
    ))
}

fn updater(app: &AppHandle) -> crate::error::Result<tauri_plugin_updater::Updater> {
    let target = install_target()
        .map_err(|e| crate::error::HaioError::Other(format!("Cannot locate app binary: {}", e)))?;
    app.updater_builder()
        .executable_path(target)
        .build()
        .map_err(|e| crate::error::HaioError::Other(format!("Updater unavailable: {}", e)))
}

fn is_permission_error(message: &str) -> bool {
    message.contains("Permission denied")
        || message.contains("os error 13")
        || message.contains("Access is denied")
        || message.contains("os error 5")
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

    Ok(update.map(|u| {
        let manual = install_target()
            .map(|t| !target_dir_writable(&t))
            .unwrap_or(true);
        PendingUpdate {
            version: u.version.clone(),
            notes: u.body.clone(),
            manual,
            download_url: DOWNLOAD_URL.to_string(),
        }
    }))
}

/// Download and install the pending update. The caller must restart the
/// app afterwards (`AppHandle::restart()`), except on Linux/AppImage where
/// the caller relaunches `$APPIMAGE` (see `install_update` command).
pub async fn download_and_install(app: &AppHandle) -> crate::error::Result<()> {
    if legacy_windows() {
        return Err(crate::error::HaioError::Other(
            "Automatic updates are disabled on this Windows version".into(),
        ));
    }
    // Preflight: fail with an actionable message instead of letting the
    // plugin die mid-install with a raw `Permission denied (os error 13)`.
    if let Ok(target) = install_target() {
        if !target_dir_writable(&target) {
            return Err(manual_error());
        }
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
        .map_err(|e| {
            let msg = e.to_string();
            if is_permission_error(&msg) {
                manual_error()
            } else {
                crate::error::HaioError::Other(format!("Update install failed: {}", msg))
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_target_prefers_absolute_appimage_on_linux() {
        // temp_dir() is absolute on every platform; a hard-coded "/home/..."
        // path is NOT absolute on Windows (no drive letter) and fails there.
        let exe = std::env::temp_dir().join(".mountHaio/usr/bin/HaioBypass");
        let appimage = std::env::temp_dir().join("HaioBypass.AppImage");
        let picked = pick_install_target(Some(appimage.as_os_str()), exe.clone(), true);
        assert_eq!(picked, appimage);
    }

    #[test]
    fn pick_target_ignores_relative_appimage_and_non_linux() {
        let exe = PathBuf::from("/usr/bin/haiopass");
        assert_eq!(
            pick_install_target(Some(std::ffi::OsStr::new("relative.AppImage")), exe.clone(), true),
            exe
        );
        let appimage = std::env::temp_dir().join("HaioBypass.AppImage");
        assert_eq!(
            pick_install_target(Some(appimage.as_os_str()), exe.clone(), false),
            exe
        );
    }

    #[test]
    fn writable_probe_true_for_tempdir_false_for_missing_dir() {
        let dir = std::env::temp_dir().join(format!("haio-probe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("app.bin");
        assert!(target_dir_writable(&target));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!target_dir_writable(&dir.join("app.bin")));
    }

    #[test]
    fn permission_errors_are_detected() {
        assert!(is_permission_error("Permission denied (os error 13)"));
        assert!(is_permission_error("Access is denied (os error 5)"));
        assert!(!is_permission_error("network unreachable"));
    }
}

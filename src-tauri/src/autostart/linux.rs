use std::fs;
use std::path::PathBuf;

fn desktop_file_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("autostart")
        .join("haio-bypass.desktop")
}

pub fn enable() -> crate::error::Result<()> {
    // An AppImage runs from a temporary mount (/tmp/.mount_*): that path is
    // gone after exit, so an autostart entry pointing at it never works
    // again. The real AppImage path is in $APPIMAGE.
    let exe = match std::env::var_os("APPIMAGE").filter(|p| std::path::Path::new(p).is_absolute()) {
        Some(appimage) => PathBuf::from(appimage),
        None => std::env::current_exe()?,
    };
    let content = format!(
        r#"[Desktop Entry]
Type=Application
Name=HaioBypass
Exec="{}" --minimized
Hidden=false
NoDisplay=false
X-GNOME-Autostart-enabled=true
"#,
        exe.to_string_lossy()
    );
    let path = desktop_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, content)?;
    Ok(())
}

pub fn disable() -> crate::error::Result<()> {
    let path = desktop_file_path();
    if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn is_enabled() -> bool {
    desktop_file_path().exists()
}

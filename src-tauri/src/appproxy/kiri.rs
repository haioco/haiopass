use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROXY_FILENAME: &str = "proxy.json";
const NO_PROXY: &str = "localhost,127.0.0.1";

/// Kiri's daemon reads `proxy.json` from its state directory:
/// `~/.kiri/proxy.json` on macOS/user-run daemons, and
/// `/var/lib/kiri-daemon/.kiri/proxy.json` under Linux `kiri.service` and
/// Windows WSL 2. The CLI (`kiri proxy`) talks to whichever daemon is live;
/// the file fallback below covers macOS/user daemons when the CLI is not on
/// the GUI's PATH or the daemon is stopped.
fn user_proxy_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".kiri").join(PROXY_FILENAME))
}

fn system_proxy_path() -> PathBuf {
    PathBuf::from("/var/lib/kiri-daemon/.kiri").join(PROXY_FILENAME)
}

pub fn config_exists() -> bool {
    if let Some(path) = user_proxy_path() {
        if path.exists() || path.parent().map(|dir| dir.exists()).unwrap_or(false) {
            return true;
        }
    }
    system_proxy_path().exists()
}

fn direct_proxy_path() -> crate::error::Result<PathBuf> {
    let user = user_proxy_path().ok_or_else(|| {
        crate::error::HaioError::AppProxy("Kiri: home directory is not available".into())
    })?;
    #[cfg(target_os = "linux")]
    {
        let system = system_proxy_path();
        if system.exists() && !user.exists() {
            return Ok(system);
        }
    }
    Ok(user)
}

fn default_settings() -> Value {
    serde_json::json!({
        "mode": "system",
        "http": "",
        "https": "",
        "no_proxy": "",
        "containers": false,
    })
}

fn desired_settings(addr: &str) -> Value {
    let proxy = format!("http://{}", addr);
    let mut map = Map::new();
    map.insert("mode".into(), Value::String("custom".into()));
    map.insert("http".into(), Value::String(proxy.clone()));
    map.insert("https".into(), Value::String(proxy));
    map.insert("no_proxy".into(), Value::String(NO_PROXY.into()));
    map.insert("containers".into(), Value::Bool(true));
    Value::Object(map)
}

fn pretty_json(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text
}

fn cli_status_settings() -> Option<Value> {
    let output = Command::new("kiri")
        .args(["proxy", "status", "--json"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let report: Value = serde_json::from_slice(&output.stdout).ok()?;
    let settings = report.get("settings")?.clone();
    settings.is_object().then_some(settings)
}

fn cli_set_custom(addr: &str) -> bool {
    let proxy = format!("http://{}", addr);
    Command::new("kiri")
        .args([
            "proxy",
            "set",
            "--mode",
            "custom",
            "--http",
            &proxy,
            "--https",
            &proxy,
            "--no-proxy",
            NO_PROXY,
            "--containers",
            "on",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn cli_import(settings: &str) -> bool {
    let Ok(mut child) = Command::new("kiri")
        .args(["proxy", "import", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(settings.as_bytes()).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    child.wait().map(|status| status.success()).unwrap_or(false)
}

pub fn get_current() -> crate::error::Result<String> {
    // Prefer the daemon's own view: on Linux services and Windows WSL the
    // file is outside the user's home, and the CLI returns the exact stored
    // settings to restore later.
    if let Some(settings) = cli_status_settings() {
        return Ok(pretty_json(&settings));
    }
    let path = direct_proxy_path()?;
    if path.exists() {
        Ok(fs::read_to_string(&path)?)
    } else {
        Ok(String::new())
    }
}

pub fn apply(addr: &str) -> crate::error::Result<()> {
    if cli_set_custom(addr) {
        return Ok(());
    }
    let path = direct_proxy_path()?;
    apply_at(&path, addr)
}

pub fn clear() -> crate::error::Result<()> {
    if cli_import(&pretty_json(&default_settings())) {
        return Ok(());
    }
    let path = direct_proxy_path()?;
    clear_at(&path)
}

pub fn restore(backup: &str) -> crate::error::Result<()> {
    if backup.is_empty() {
        if cli_import(&pretty_json(&default_settings())) {
            return Ok(());
        }
        let path = direct_proxy_path()?;
        return restore_at(&path, backup);
    }
    if cli_import(backup) {
        return Ok(());
    }
    let path = direct_proxy_path()?;
    restore_at(&path, backup)
}

fn read_settings(path: &Path) -> crate::error::Result<Value> {
    if !path.exists() {
        return Ok(Value::Object(Map::new()));
    }
    let content = fs::read_to_string(path)?;
    let content = content.trim_start_matches('\u{feff}');
    if content.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let parsed: Value = serde_json::from_str(content)?;
    if parsed.is_object() {
        Ok(parsed)
    } else {
        Err(crate::error::HaioError::AppProxy(
            "Kiri proxy.json must contain a JSON object".into(),
        ))
    }
}

fn write_settings(path: &Path, settings: &Value) -> crate::error::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, pretty_json(settings))?;
    Ok(())
}

fn apply_at(path: &Path, addr: &str) -> crate::error::Result<()> {
    let mut settings = read_settings(path)?;
    let object = settings.as_object_mut().ok_or_else(|| {
        crate::error::HaioError::AppProxy("Kiri proxy.json must contain a JSON object".into())
    })?;
    let desired = desired_settings(addr);
    if let Some(fields) = desired.as_object() {
        for (key, value) in fields {
            object.insert(key.clone(), value.clone());
        }
    }
    write_settings(path, &settings)
}

fn clear_at(path: &Path) -> crate::error::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut settings = read_settings(path)?;
    let Some(object) = settings.as_object_mut() else {
        return Ok(());
    };
    if let Some(defaults) = default_settings().as_object() {
        for (key, value) in defaults {
            object.insert(key.clone(), value.clone());
        }
    }
    write_settings(path, &settings)
}

fn restore_at(path: &Path, backup: &str) -> crate::error::Result<()> {
    if backup.is_empty() {
        if path.exists() {
            fs::remove_file(path)?;
        }
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, backup)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_proxy_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("haio-kiri-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(".kiri").join("proxy.json")
    }

    #[test]
    fn apply_writes_kiri_custom_proxy_settings() {
        let path = temp_proxy_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{\n  \"mode\": \"system\",\n  \"containers\": false\n}\n").unwrap();

        apply_at(&path, "127.0.0.1:11032").unwrap();
        let applied: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(applied["mode"], "custom");
        assert_eq!(applied["http"], "http://127.0.0.1:11032");
        assert_eq!(applied["https"], "http://127.0.0.1:11032");
        assert_eq!(applied["no_proxy"], "localhost,127.0.0.1");
        assert_eq!(applied["containers"], true);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn clear_resets_kiri_proxy_settings() {
        let path = temp_proxy_path();
        apply_at(&path, "127.0.0.1:11032").unwrap();
        clear_at(&path).unwrap();
        let cleared: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(cleared["mode"], "system");
        assert_eq!(cleared["http"], "");
        assert_eq!(cleared["https"], "");
        assert_eq!(cleared["no_proxy"], "");
        assert_eq!(cleared["containers"], false);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn restore_removes_created_file_and_preserves_existing_bytes() {
        let path = temp_proxy_path();
        apply_at(&path, "127.0.0.1:11032").unwrap();
        restore_at(&path, "").unwrap();
        assert!(!path.exists());

        let backup = "{\n  \"mode\": \"system\"\n}\n";
        std::fs::write(&path, backup).unwrap();
        restore_at(&path, backup).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), backup);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}

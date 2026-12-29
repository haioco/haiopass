use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

const PROXY_KEY: &str = "http.proxy";

/// Kiro IDE stores its VS Code-style user settings in the OS config folder:
/// `%APPDATA%\Kiro\User\settings.json` (Windows),
/// `~/Library/Application Support/Kiro/User/settings.json` (macOS),
/// `$XDG_CONFIG_HOME/Kiro/User/settings.json` (Linux).
fn kiro_config_dir() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")))
        .unwrap_or_default()
        .join("Kiro")
}

fn kiro_settings_path() -> PathBuf {
    kiro_config_dir().join("User").join("settings.json")
}

pub fn config_dir_exists() -> bool {
    kiro_config_dir().exists()
}

pub fn get_current() -> crate::error::Result<String> {
    let path = kiro_settings_path();
    if path.exists() {
        Ok(fs::read_to_string(&path)?)
    } else {
        Ok(String::new())
    }
}

pub fn apply(addr: &str) -> crate::error::Result<()> {
    apply_at(&kiro_settings_path(), addr)
}

pub fn clear() -> crate::error::Result<()> {
    clear_at(&kiro_settings_path())
}

pub fn restore(backup: &str) -> crate::error::Result<()> {
    restore_at(&kiro_settings_path(), backup)
}

fn apply_at(path: &Path, addr: &str) -> crate::error::Result<()> {
    let mut config = read_settings(path)?;
    let object = config.as_object_mut().ok_or_else(|| {
        crate::error::HaioError::AppProxy("Kiro settings.json must contain a JSON object".into())
    })?;
    object.insert(PROXY_KEY.into(), Value::String(format!("http://{}", addr)));
    write_settings(path, &config)
}

fn clear_at(path: &Path) -> crate::error::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(());
    }
    let mut config = parse_settings(&content)?;
    let Some(object) = config.as_object_mut() else {
        return Err(crate::error::HaioError::AppProxy(
            "Kiro settings.json must contain a JSON object".into(),
        ));
    };
    if object.remove(PROXY_KEY).is_some() {
        write_settings(path, &config)?;
    }
    Ok(())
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

fn read_settings(path: &Path) -> crate::error::Result<Value> {
    if !path.exists() {
        return Ok(Value::Object(Map::new()));
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    parse_settings(&content)
}

fn write_settings(path: &Path, config: &Value) -> crate::error::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(config)?;
    text.push('\n');
    fs::write(path, text)?;
    Ok(())
}

/// VS Code-style `settings.json` is JSONC (comments and trailing commas are
/// accepted by Kiro). Try plain JSON first, then strip comments/trailing
/// commas before parsing. On restore the original text is written back
/// byte-for-byte from the backup.
fn parse_settings(content: &str) -> crate::error::Result<Value> {
    let content = content.trim_start_matches('\u{feff}');
    let parsed = serde_json::from_str::<Value>(content).or_else(|first| {
        let cleaned = remove_trailing_commas(&strip_json_comments(content));
        serde_json::from_str::<Value>(&cleaned).map_err(|_| first)
    })?;
    if parsed.is_object() {
        Ok(parsed)
    } else {
        Err(crate::error::HaioError::AppProxy(
            "Kiro settings.json must contain a JSON object".into(),
        ))
    }
}

fn strip_json_comments(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() {
            if chars[i + 1] == '/' {
                i += 2;
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if chars[i + 1] == '*' {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(chars.len());
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn remove_trailing_commas(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
            continue;
        }
        if c == ',' {
            let mut next = i + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if next < chars.len() && (chars[next] == '}' || chars[next] == ']') {
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("haio-kiro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("User").join("settings.json")
    }

    #[test]
    fn applies_and_clears_proxy_preserving_other_settings() {
        let path = temp_settings_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{\n  \"editor.fontSize\": 14\n}\n").unwrap();

        apply_at(&path, "127.0.0.1:11032").unwrap();
        let applied: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(applied["http.proxy"], "http://127.0.0.1:11032");
        assert_eq!(applied["editor.fontSize"], 14);

        clear_at(&path).unwrap();
        let cleared: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(cleared.get("http.proxy").is_none());
        assert_eq!(cleared["editor.fontSize"], 14);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn parses_jsonc_comments_and_trailing_commas() {
        let path = temp_settings_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "{\n  // keep my theme\n  \"workbench.colorTheme\": \"Kiro Dark\",\n  /* block */\n  \"editor.fontSize\": 13,\n}\n",
        )
        .unwrap();

        apply_at(&path, "127.0.0.1:11032").unwrap();
        let applied: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(applied["http.proxy"], "http://127.0.0.1:11032");
        assert_eq!(applied["workbench.colorTheme"], "Kiro Dark");
        assert_eq!(applied["editor.fontSize"], 13);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn restore_removes_created_file_and_restores_backup() {
        let path = temp_settings_path();
        assert_eq!(read_settings(&path).unwrap(), Value::Object(Map::new()));
        apply_at(&path, "127.0.0.1:11032").unwrap();
        assert!(path.exists());
        restore_at(&path, "").unwrap();
        assert!(!path.exists());

        let backup = "{\"editor.fontSize\": 15}\n";
        std::fs::write(&path, backup).unwrap();
        restore_at(&path, backup).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), backup);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}

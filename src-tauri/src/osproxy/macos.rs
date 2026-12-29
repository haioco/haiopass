use std::process::Command;

use crate::error::{HaioError, Result};

/// Run `networksetup` and fail on nonzero exit, surfacing stderr.
/// `networksetup` prints errors like `** Error: ...` to stderr and exits
/// nonzero — previously these were silently swallowed, which made the app
/// report "Connected" while no system proxy had been applied at all
/// (e.g. macOS 15 Sequoia requires root for proxy changes).
fn run(args: &[&str]) -> Result<String> {
    let out = Command::new("networksetup").args(args).output().map_err(|e| {
        HaioError::OsProxy(format!("failed to run networksetup {:?}: {}", args, e))
    })?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(HaioError::OsProxy(format!(
            "networksetup {:?} failed: {}{}",
            args,
            stdout.trim(),
            stderr.trim()
        )));
    }
    Ok(stdout)
}

/// Shell-quote a single argument for a `/bin/sh` command line.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quote a string as an AppleScript string literal. AppleScript only accepts
/// double-quoted strings — passing a single-quoted shell string to
/// `do shell script` makes osascript fail with
/// `syntax error: ... but found unknown token. (-2741)`.
fn applescript_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Run a shell snippet with administrator privileges, prompting the user
/// once via the standard macOS password dialog. Returns Err if the user
/// cancels or the command fails.
fn run_elevated(snippet: &str) -> Result<String> {
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(snippet)
    );
    let out = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| HaioError::OsProxy(format!("failed to run osascript: {}", e)))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(HaioError::OsProxy(explain_elevation_failure(&stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Turn an `osascript` failure into an actionable sentence. The remedy
/// differs per cause, and these are exactly the errors macOS 14/15/26 users
/// hit when the admin prompt never reaches them:
///   -128 user cancelled, -1743 Automation permission, -600 no login session.
pub fn explain_elevation_failure(stderr: &str) -> String {
    let s = stderr.trim();
    let lower = s.to_lowercase();
    if s.contains("-128") || lower.contains("user canceled") || lower.contains("user cancelled") {
        return "the macOS administrator prompt was cancelled — the system proxy stays off until you accept it".into();
    }
    if s.contains("-1743") || lower.contains("not authorized") || lower.contains("automation") {
        return "macOS blocked the administrator prompt (Automation permission) — allow HaioBypass in System Settings > Privacy & Security > Automation, then enable the proxy again".into();
    }
    if s.contains("-600") || lower.contains("not running") {
        return "the macOS security agent was not reachable — log in at the desktop (not over SSH) and retry".into();
    }
    format!("the macOS administrator prompt failed: {}", s)
}

fn get_active_services() -> Result<Vec<String>> {
    let out = run(&["-listallnetworkservices"])?;
    Ok(out
        .lines()
        .skip(1) // skip header line ("An asterisk (*) denotes ...")
        .filter(|s| !s.trim().is_empty() && !s.starts_with('*'))
        .map(|s| s.trim().to_string())
        .collect())
}

pub fn get_current_proxy() -> crate::error::Result<String> {
    let services = get_active_services().unwrap_or_default();
    for service in &services {
        // Read-only query; a per-service failure just means that service
        // has no (or no readable) proxy config — skip it.
        if let Ok(out) = run(&["-getautoproxyurl", service]) {
            if out.contains("Enabled: Yes") {
                if let Some(url_line) = out.lines().find(|l| l.starts_with("URL:")) {
                    let url = url_line.trim_start_matches("URL:").trim();
                    if !url.is_empty() {
                        return Ok(url.to_string());
                    }
                }
            }
        }
    }
    Ok(String::new())
}

pub fn set_proxy(addr: &str) -> crate::error::Result<()> {
    // `apply()` passes "127.0.0.1:<port>"; `restore()` passes a previously
    // backed-up PAC url — accept both.
    let is_url = addr.starts_with("http://") || addr.starts_with("https://");
    let mut manual: Option<(String, String)> = None;
    let pac_url = if is_url {
        addr.to_string()
    } else {
        let parts: Vec<&str> = addr.split(':').collect();
        let port: u16 = parts.get(1).and_then(|p| p.parse().ok()).unwrap_or(11032);
        // Android Studio / Gradle / JVM tools ignore PAC and only read the
        // manual HTTP/HTTPS proxy, so set that alongside the PAC url.
        manual = Some((
            parts.first().copied().unwrap_or("127.0.0.1").to_string(),
            port.to_string(),
        ));
        format!("http://127.0.0.1:{}/pac.js", port)
    };
    let services = get_active_services()?;
    if services.is_empty() {
        return Err(HaioError::OsProxy(
            "no active network services found to apply the proxy to".into(),
        ));
    }

    // Try without elevation first (works on older macOS for admin users).
    let mut failed = Vec::new();
    for service in &services {
        let args: Vec<&str> = vec!["-setautoproxyurl", service, &pac_url];
        let mut ok = run(&args).is_ok();
        if ok {
            if let Some((host, port_str)) = &manual {
                ok = run(&["-setwebproxy", service, host, port_str, "off"]).is_ok()
                    && run(&["-setsecurewebproxy", service, host, port_str, "off"]).is_ok();
            }
        }
        if !ok {
            failed.push(service.clone());
        }
    }

    // macOS 15+ (Sequoia) requires root for proxy changes: fall back to a
    // single admin-privilege prompt covering every remaining service.
    if !failed.is_empty() {
        let mut snippet = String::new();
        for service in &failed {
            snippet.push_str(&format!(
                "networksetup -setautoproxyurl {} {}; networksetup -setautoproxystate {} on; ",
                sh_quote(service),
                sh_quote(&pac_url),
                sh_quote(service),
            ));
            if let Some((host, port_str)) = &manual {
                snippet.push_str(&format!(
                    "networksetup -setwebproxy {} {} {}; networksetup -setsecurewebproxy {} {} {}; ",
                    sh_quote(service),
                    sh_quote(host),
                    sh_quote(port_str),
                    sh_quote(service),
                    sh_quote(host),
                    sh_quote(port_str),
                ));
            }
        }
        run_elevated(snippet.trim_end())?;
    }

    // Verify the PAC actually landed on at least one service. Reading back
    // does not require elevation.
    for service in &services {
        if let Ok(out) = run(&["-getautoproxyurl", service]) {
            if out.contains("Enabled: Yes") && out.contains(&pac_url) {
                tracing::info!("PAC applied to network service {:?}", service);
                return Ok(());
            }
        }
    }
    Err(HaioError::OsProxy(format!(
        "PAC url {} was not applied to any network service — system proxy takeover failed",
        pac_url
    )))
}

pub fn clear_proxy() -> crate::error::Result<()> {
    let services = get_active_services().unwrap_or_default();
    let mut failed = Vec::new();
    for service in &services {
        let ok = run(&["-setautoproxystate", service, "off"]).is_ok()
            && run(&["-setwebproxystate", service, "off"]).is_ok()
            && run(&["-setsecurewebproxystate", service, "off"]).is_ok();
        if !ok {
            failed.push(service.clone());
        }
    }
    if !failed.is_empty() {
        let mut snippet = String::new();
        for service in &failed {
            snippet.push_str(&format!(
                "networksetup -setautoproxystate {} off; networksetup -setwebproxystate {} off; networksetup -setsecurewebproxystate {} off; ",
                sh_quote(service),
                sh_quote(service),
                sh_quote(service)
            ));
        }
        // Best-effort: never block disconnect on a cancelled/denied prompt —
        // a leftover PAC to a dead local port is annoying but recoverable on
        // next connect, whereas a stuck "disconnecting" state is worse.
        if let Err(e) = run_elevated(snippet.trim_end()) {
            tracing::warn!("could not disable auto-proxy on {:?}: {}", failed, e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_script_uses_double_quoted_applescript_string() {
        let snippet = "networksetup -setautoproxyurl 'Wi-Fi' 'http://127.0.0.1:11032/pac.js'";
        let script = format!(
            "do shell script {} with administrator privileges",
            applescript_quote(snippet)
        );
        assert_eq!(
            script,
            "do shell script \"networksetup -setautoproxyurl 'Wi-Fi' 'http://127.0.0.1:11032/pac.js'\" with administrator privileges"
        );
        // Single-quoted AppleScript strings are a syntax error (-2741).
        assert!(!script.contains("do shell script '"));
    }

    #[test]
    fn applescript_quote_escapes_backslash_and_quote() {
        assert_eq!(applescript_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn cancelled_admin_prompt_explains_the_consequence() {
        let msg = explain_elevation_failure("execution error: User canceled. (-128)");
        assert!(msg.contains("cancelled"), "{msg}");
        assert!(msg.contains("system proxy stays off"), "{msg}");
    }

    #[test]
    fn automation_permission_failure_names_the_settings_pane() {
        let msg = explain_elevation_failure(
            "execution error: Not authorized to send Apple events to System Events. (-1743)",
        );
        assert!(msg.contains("Privacy & Security"), "{msg}");
        assert!(msg.contains("Automation"), "{msg}");
    }

    #[test]
    fn unknown_osascript_failure_keeps_the_raw_reason() {
        let msg = explain_elevation_failure("execution error: something else (-2700)");
        assert!(msg.contains("-2700"), "{msg}");
        assert!(msg.contains("administrator prompt failed"), "{msg}");
    }
}

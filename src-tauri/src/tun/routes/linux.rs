//! Linux policy routing for TUN mode, via the `ip` command (no netlink
//! dependency; `iproute2` is present on every desktop install that can run
//! a TUN-based VPN at all).
//!
//! Layout while the tunnel is up:
//! - default → `dev haio0` (everything enters the TUN device; point-to-point,
//!   so no gateway — `via <TUN_ADDR>` is rejected because that is the
//!   device's own subnet gateway)
//! - DNS is captured without persistent OS edits: when /etc/resolv.conf
//!   points at the systemd-resolved stub (127.0.0.53) the helper registers
//!   `TUN_ADDR` as the `haio0` "~." DNS server through `resolvectl` (runtime
//!   only — systemd-resolved forgets it when the link disappears or the
//!   machine reboots). Only on systems without that stub resolver does it
//!   fall back to replacing /etc/resolv.conf (original kept in the saved
//!   state for exact restoration).
//! - table 100 holds the *original* default, reached by the engine's own
//!   outbound sockets, which carry fwmark 1 (`ip rule fwmark 1 → table 100`)
//! - a /32 exception for the gate server IP via the original gateway keeps
//!   the (unmarked) tunnel client sockets off the TUN device
//!
//! The saved original route is persisted to `tun-routes.json` next to
//! `state.json` so a crash cleanup can put the machine back the way it was.

#![cfg(target_os = "linux")]

use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::Command;

pub const TUN_NAME: &str = "haio0";
/// DNS / gateway address apps send to. It must NOT be the device's own
/// address — packets to a local address are delivered locally and never
/// enter the TUN — so it is the peer address on the /30.
pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 1);
/// The device's own address on the /30. The subnet is deliberately outside
/// 172.16.0.0/12-adjacent Docker bridge pools and the fake-IP range, so the
/// gateway address is never a local address of some other interface.
pub const TUN_DEVICE_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 2);
pub const TUN_NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);
pub const TABLE: u32 = 100;
pub const MARK: u32 = 1;

/// Pin an engine-owned socket to the original routing table via SO_MARK=1
/// so its traffic bypasses the TUN default route (ip rule → table 100).
pub fn pin_socket(fd: std::os::unix::io::RawFd) -> std::io::Result<()> {
    let mark: u32 = MARK;
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_MARK,
            &mark as *const u32 as *const libc::c_void,
            std::mem::size_of::<u32>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

const STATE_FILE: &str = "tun-routes.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedRoutes {
    pub gateway: Option<Ipv4Addr>,
    pub device: Option<String>,
    pub gate_ip: Option<Ipv4Addr>,
    /// Whether we replaced /etc/resolv.conf, and what to put back.
    #[serde(default)]
    pub resolv_replaced: bool,
    #[serde(default)]
    pub resolv_symlink_target: Option<PathBuf>,
    #[serde(default)]
    pub resolv_backup: Option<String>,
    /// Name of the interface configured in systemd-resolved (runtime only)
    /// when the resolved path was used instead of editing /etc/resolv.conf.
    #[serde(default)]
    pub resolved_link: Option<String>,
}

const RESOLV_CONF: &str = "/etc/resolv.conf";

fn state_path() -> PathBuf {
    crate::config::Store::config_dir().join(STATE_FILE)
}

fn run_ip(args: &[&str]) -> Result<String, String> {
    let output = Command::new("ip")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run `ip`: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`ip {}` failed ({})", args.join(" "), output.status)
        } else {
            format!("`ip {}`: {}", args.join(" "), stderr)
        })
    }
}

/// Best-effort variant: many restore steps are expected to fail when the
/// route is already gone, and that is not an error.
fn run_ip_quiet(args: &[&str]) {
    let _ = Command::new("ip").args(args).output();
}

/// Parse `default via <gw> dev <dev> ...` from `ip route show default`.
pub fn parse_default(output: &str) -> (Option<Ipv4Addr>, Option<String>) {
    let Some(line) = output.lines().find(|l| l.starts_with("default")) else {
        return (None, None);
    };
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let after = |key: &str| {
        tokens
            .windows(2)
            .find(|w| w[0] == key)
            .map(|w| w[1].to_string())
    };
    let gw = after("via").and_then(|s| s.parse().ok());
    (gw, after("dev"))
}

pub fn current_default() -> (Option<Ipv4Addr>, Option<String>) {
    match run_ip(&["route", "show", "default"]) {
        Ok(out) => parse_default(&out),
        Err(_) => (None, None),
    }
}

fn first_nameserver(path: &str, skip_stub: bool) -> Option<Ipv4Addr> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("nameserver") {
            if let Ok(ip) =
                rest.trim().split_whitespace().next().unwrap_or("").parse::<Ipv4Addr>()
            {
                if skip_stub && ip == Ipv4Addr::new(127, 0, 0, 53) {
                    continue;
                }
                // Never forward to our own TUN gateway: systemd-resolved lists
                // per-link DNS (haio0's TUN_ADDR) in its resolv.conf and a
                // marked socket to it would loop every forwarded query.
                if ip == TUN_ADDR || ip.is_unspecified() {
                    continue;
                }
                return Some(ip);
            }
        }
    }
    None
}

/// Upstream resolver for forwarded queries. Prefers the real upstream list
/// systemd-resolved writes to /run/systemd/resolve/resolv.conf (immune to
/// our /etc/resolv.conf takeover; the 127.0.0.53 stub there is skipped),
/// falling back to the first entry in /etc/resolv.conf read *before* the
/// takeover. `None` when unreadable.
pub fn resolv_conf_server() -> Option<Ipv4Addr> {
    // Skip the systemd-resolved stub in both files: forwarding a query to
    // 127.0.0.53 makes resolved ask our TUN gateway again — an endless DNS
    // loop that shows up as every lookup timing out.
    first_nameserver("/run/systemd/resolve/resolv.conf", true)
        .or_else(|| first_nameserver(RESOLV_CONF, true))
}

/// True when the contents of /etc/resolv.conf point at systemd-resolved's
/// local stub (127.0.0.53). In that setup every app query goes through
/// systemd-resolved, so registering our DNS on `haio0` there captures it
/// without touching the file at all.
pub fn has_stub_nameserver(text: &str) -> bool {
    text.lines().any(|line| {
        line.trim()
            .strip_prefix("nameserver")
            .map(|rest| rest.trim().split_whitespace().next() == Some("127.0.0.53"))
            .unwrap_or(false)
    })
}

fn resolv_conf_uses_stub() -> bool {
    std::fs::read_to_string(RESOLV_CONF)
        .map(|text| has_stub_nameserver(&text))
        .unwrap_or(false)
}

fn run_resolvectl(args: &[&str]) -> Result<String, String> {
    let output = Command::new("resolvectl")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run `resolvectl`: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`resolvectl {}` failed ({})", args.join(" "), output.status)
        } else {
            format!("`resolvectl {}`: {}", args.join(" "), stderr)
        })
    }
}

/// Register our DNS server on the TUN link in systemd-resolved (runtime
/// state). Returns false (leaving the caller to use the resolv.conf
/// fallback) when the stub is not in use or resolvectl did not take.
fn takeover_resolved(saved: &mut SavedRoutes) -> bool {
    if !resolv_conf_uses_stub() {
        return false;
    }
    let dns = TUN_ADDR.to_string();
    for attempt in 0..5 {
        let ok = run_resolvectl(&["dns", TUN_NAME, &dns]).is_ok()
            && run_resolvectl(&["domain", TUN_NAME, "~."]).is_ok()
            && run_resolvectl(&["default-route", TUN_NAME, "yes"]).is_ok();
        if ok {
            let _ = run_resolvectl(&["flush-caches"]);
            saved.resolved_link = Some(TUN_NAME.to_string());
            return true;
        }
        let _ = run_resolvectl(&["revert", TUN_NAME]);
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
    false
}

fn restore_resolved(saved: &SavedRoutes) {
    if let Some(link) = &saved.resolved_link {
        if let Err(e) = run_resolvectl(&["revert", link]) {
            tracing::warn!("TUN: resolvectl revert {} failed: {}", link, e);
        }
        let _ = run_resolvectl(&["flush-caches"]);
    }
}

fn restore_dns(saved: &SavedRoutes) {
    if saved.resolved_link.is_some() {
        restore_resolved(saved);
    } else if let Err(e) = restore_resolv(saved) {
        tracing::warn!("TUN: failed to restore {RESOLV_CONF}: {e}");
    }
}

/// Point /etc/resolv.conf at the TUN gateway so app DNS enters the engine.
/// Records the original (symlink target or file contents) in `saved` for
/// exact restoration; read-before-touch, so a failure changes nothing.
fn takeover_resolv(saved: &mut SavedRoutes) -> Result<(), String> {
    let path = PathBuf::from(RESOLV_CONF);
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|e| format!("cannot stat {RESOLV_CONF}: {e}"))?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(&path)
            .map_err(|e| format!("cannot readlink {RESOLV_CONF}: {e}"))?;
        saved.resolv_symlink_target = Some(target);
    } else {
        let backup = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {RESOLV_CONF}: {e}"))?;
        if backup.len() > 64 * 1024 {
            return Err(format!("{RESOLV_CONF} unexpectedly large; refusing"));
        }
        saved.resolv_backup = Some(backup);
    }
    if meta.file_type().is_symlink() {
        std::fs::remove_file(&path)
            .map_err(|e| format!("cannot remove {RESOLV_CONF} symlink: {e}"))?;
    }
    let contents = format!("nameserver {TUN_ADDR}\n");
    if let Err(e) = std::fs::write(&path, contents) {
        let _ = restore_resolv(saved);
        return Err(format!("cannot write {RESOLV_CONF}: {e}"));
    }
    saved.resolv_replaced = true;
    Ok(())
}

fn restore_resolv(saved: &SavedRoutes) -> Result<(), String> {
    if !saved.resolv_replaced {
        return Ok(());
    }
    let path = PathBuf::from(RESOLV_CONF);
    let _ = std::fs::remove_file(&path);
    if let Some(target) = &saved.resolv_symlink_target {
        std::os::unix::fs::symlink(target, &path)
            .map_err(|e| format!("cannot restore {RESOLV_CONF} symlink: {e}"))?;
    } else if let Some(backup) = &saved.resolv_backup {
        std::fs::write(&path, backup)
            .map_err(|e| format!("cannot restore {RESOLV_CONF}: {e}"))?;
    }
    Ok(())
}

/// Apply the TUN routing layout. On failure every step already applied is
/// rolled back before the error is returned.
pub fn apply(_tun_name: &str, gate_ip: Option<Ipv4Addr>) -> Result<SavedRoutes, String> {
    let shown = run_ip(&["route", "show", "default"])?;
    let (gateway, device) = parse_default(&shown);
    let (Some(gateway), Some(device)) = (gateway, device) else {
        return Err("no default route found (`ip route show default` is empty)".into());
    };
    let mut saved = SavedRoutes {
        gateway: Some(gateway),
        device: Some(device.clone()),
        gate_ip,
        resolv_replaced: false,
        resolv_symlink_target: None,
        resolv_backup: None,
        resolved_link: None,
    };

    let attempt = apply_inner(&mut saved, gateway, &device, gate_ip);
    match attempt {
        Ok(()) => {
            // Persist for crash cleanup; a failed write must not kill the
            // tunnel (cleanup then falls back to "delete the haio0 rule").
            persist(&saved);
            Ok(saved)
        }
        Err(e) => {
            restore_inner(&saved);
            Err(e)
        }
    }
}

fn persist(saved: &SavedRoutes) {
    if let Some(dir) = state_path().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(data) = serde_json::to_string(saved) {
        let _ = std::fs::write(state_path(), data);
    }
}

/// Replace the gate `/32` exception route while the tunnel is live. The new
/// route is installed before the old one is removed so gate dials never fall
/// back into the TUN default between the two commands. Updates and persists
/// `saved.gate_ip` so `restore` removes the currently pinned address.
pub fn refresh_gate_ip(saved: &mut SavedRoutes, gate_ip: Ipv4Addr) -> Result<(), String> {
    if saved.gate_ip == Some(gate_ip) {
        return Ok(());
    }
    let gateway = saved
        .gateway
        .ok_or_else(|| "cannot refresh gate route: original gateway is unknown".to_string())?;
    let device = saved
        .device
        .clone()
        .ok_or_else(|| "cannot refresh gate route: original interface is unknown".to_string())?;
    run_ip(&[
        "route",
        "replace",
        &format!("{gate_ip}/32"),
        "via",
        &gateway.to_string(),
        "dev",
        &device,
    ])?;
    let old = saved.gate_ip.replace(gate_ip);
    if let Some(old) = old {
        if old != gate_ip {
            run_ip_quiet(&["route", "del", &format!("{old}/32")]);
        }
    }
    persist(saved);
    Ok(())
}

fn apply_inner(
    saved: &mut SavedRoutes,
    gateway: Ipv4Addr,
    device: &str,
    gate_ip: Option<Ipv4Addr>,
) -> Result<(), String> {
    // 0a. Configure the device. The tun crate only applies its
    // Configuration (address/netmask/up/mtu) when ensure_root_privileges
    // is true — we set it false to avoid its process exit when unprivileged
    // — so do it with `ip` here. The device vanishes when its fd closes,
    // so restore needs no address teardown.
    run_ip(&["addr", "replace", &format!("{TUN_DEVICE_ADDR}/30"), "dev", TUN_NAME])?;
    run_ip(&["link", "set", "dev", TUN_NAME, "mtu", "1500"])?;
    run_ip(&["link", "set", "dev", TUN_NAME, "up"])?;

    // 0b. DNS takeover (see module docs): app queries must reach the engine
    // instead of the loopback stub. Prefer systemd-resolved's runtime link
    // config; fall back to the /etc/resolv.conf file only when the stub is
    // not in use. Runs after the link is up so resolved already knows haio0.
    if !takeover_resolved(saved) {
        takeover_resolv(saved)?;
    }
    // 1. Gate exception first: tunnel sockets must never enter the TUN.
    if let Some(gate_ip) = gate_ip {
        run_ip(&[
            "route", "replace",
            &format!("{gate_ip}/32"),
            "via", &gateway.to_string(),
            "dev", device,
        ])?;
    }
    // 2. Original default into table 100 for marked (engine-owned) sockets.
    run_ip_quiet(&["route", "flush", "table", &TABLE.to_string()]);
    run_ip(&[
        "route", "add", "table", &TABLE.to_string(),
        "default", "via", &gateway.to_string(),
        "dev", device,
    ])?;
    run_ip_quiet(&[
        "rule", "add", "fwmark", &MARK.to_string(),
        "lookup", &TABLE.to_string(),
        "priority", "100",
    ]);
    // 3. New default into the TUN device (point-to-point: no gateway).
    run_ip(&["route", "replace", "default", "dev", TUN_NAME])?;
    Ok(())
}

fn default_matches(gateway: Ipv4Addr, device: &str) -> bool {
    let gw = gateway.to_string();
    match run_ip(&["route", "show", "default"]) {
        Ok(out) => out.lines().any(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.first().copied() != Some("default") {
                return false;
            }
            let via = tokens.windows(2).find(|w| w[0] == "via").map(|w| w[1]);
            let dev = tokens.windows(2).find(|w| w[0] == "dev").map(|w| w[1]);
            via == Some(gw.as_str()) && dev == Some(device)
        }),
        Err(_) => false,
    }
}

fn restore_inner(saved: &SavedRoutes) {
    // DNS first: stop pointing apps at the TUN gateway before the routes go
    // away, so no query is sent into a dead default route.
    restore_dns(saved);
    run_ip_quiet(&["rule", "del", "fwmark", &MARK.to_string(), "lookup", &TABLE.to_string()]);
    run_ip_quiet(&["route", "flush", "table", &TABLE.to_string()]);
    // Remove the point-to-point default we installed into the TUN.
    run_ip_quiet(&["route", "del", "default", "dev", TUN_NAME]);
    if let (Some(gateway), Some(device)) = (saved.gateway, saved.device.as_deref()) {
        // NetworkManager-style defaults usually carry a metric, so our
        // `route replace default dev haio0` added a second default instead
        // of replacing the original one; only re-add when it is really gone.
        if !default_matches(gateway, device) {
            run_ip_quiet(&[
                "route", "replace", "default",
                "via", &gateway.to_string(),
                "dev", device,
            ]);
        }
    }
    if let Some(gate_ip) = saved.gate_ip {
        run_ip_quiet(&["route", "del", &format!("{gate_ip}/32")]);
    }
}

/// Restore the routing layout saved by `apply`.
pub fn restore(saved: &SavedRoutes) -> Result<(), String> {
    restore_inner(saved);
    let _ = std::fs::remove_file(state_path());
    Ok(())
}

/// True when our fwmark rule is still installed.
fn rule_present() -> bool {
    match run_ip(&["rule", "show"]) {
        Ok(out) => out.lines().any(|l| {
            l.contains(&format!("lookup {TABLE}"))
                && (l.contains(&format!("fwmark 0x{MARK:x} "))
                    || l.contains(&format!("fwmark {MARK} ")))
        }),
        Err(_) => false,
    }
}

/// Best-effort cleanup after a crash (called by the helper on startup and by
/// the crash sentinel when the app runs privileged). Uses the persisted
/// saved-routes file when present; otherwise just removes our rule/table and
/// any default pointing into `haio0` (leaving the machine without a default
/// route is recoverable by the network manager, a default into a dead TUN
/// device is not). The state file is kept when restoration could not be
/// confirmed (e.g. called without privileges) so a privileged helper can
/// finish the job later.
pub fn cleanup_stale() -> Result<(), String> {
    // A live helper is still holding the TUN device (the kernel removes a
    // TUN interface as soon as its owning fd closes, so its presence means
    // the saved routes belong to an active session, not a crash). Never
    // clobber another running tunnel's routes/DNS.
    if std::path::Path::new(&format!("/sys/class/net/{TUN_NAME}")).exists() {
        return Ok(());
    }
    let path = state_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(saved) = serde_json::from_str::<SavedRoutes>(&text) {
            restore_inner(&saved);
            if rule_present() || current_default().1.as_deref() == Some(TUN_NAME) {
                return Err(
                    "stale TUN routes remain (administrator privileges are required)".into(),
                );
            }
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
    }
    run_ip_quiet(&["rule", "del", "fwmark", &MARK.to_string(), "lookup", &TABLE.to_string()]);
    run_ip_quiet(&["route", "flush", "table", &TABLE.to_string()]);
    let (_, dev) = current_default();
    if dev.as_deref() == Some(TUN_NAME) {
        run_ip_quiet(&["route", "del", "default", "dev", TUN_NAME]);
    }
    run_ip_quiet(&["link", "del", TUN_NAME]);
    let _ = std::fs::remove_file(path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_via_and_dev() {
        let (gw, dev) = parse_default("default via 192.168.1.1 dev wlp0s20f3 proto dhcp metric 600\n");
        assert_eq!(gw, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(dev.as_deref(), Some("wlp0s20f3"));
    }

    #[test]
    fn parses_directly_connected_default() {
        let (gw, dev) = parse_default("default dev eth0 proto static metric 100\n");
        assert_eq!(gw, None);
        assert_eq!(dev.as_deref(), Some("eth0"));
    }

    #[test]
    fn detects_stub_nameserver() {
        assert!(has_stub_nameserver("nameserver 127.0.0.53\noptions edns0\n"));
        assert!(has_stub_nameserver("# c\n  nameserver   127.0.0.53  \n"));
        assert!(!has_stub_nameserver("nameserver 8.8.8.8\n"));
        assert!(!has_stub_nameserver("nameserver 127.0.0.54\n"));
    }

    #[test]
    fn empty_output_has_no_default() {
        let (gw, dev) = parse_default("\n");
        assert_eq!(gw, None);
        assert_eq!(dev, None);
    }
}

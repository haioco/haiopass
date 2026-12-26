//! macOS routing backend for TUN mode.
//!
//! The utun device itself comes from the `tun` crate (kernel utun control),
//! kept with `enable_routing(false)` so its automatic route helper stays out
//! of the way; this module owns everything else:
//! - address: `ifconfig <utunN> inet 10.231.231.2 10.231.231.1 netmask ...`
//! - default takeover: two more-specific /1 routes (`0.0.0.0/1`, `128.0.0.0/1`)
//!   via the utun interface beat the original default without replacing it,
//!   so stopping simply deletes them and the physical default is intact
//! - gate exception: a /32 host route to the gate server via the original
//!   gateway/interface keeps the (unpinned) gate client sockets off the TUN
//! - DNS: a runtime scutil dynamic-store key (`SupplementalMatchDomains * "")
//!   sends every resolver lookup to the TUN gateway; removed on stop and
//!   cleared by a reboot (never edits a file)
//! - engine sockets: IP_BOUND_IF pins them to the physical interface index
//!   captured before the routes change (macOS has no SO_MARK)
//! Saved state is persisted to `tun-routes.json` so a crashed helper's
//! routes/DNS can be restored on the next start.

#![cfg(target_os = "macos")]

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

pub const TUN_NAME: &str = "utun";
pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 1);
pub const TUN_DEVICE_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 2);
pub const TUN_NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);

const STATE_FILE: &str = "tun-routes.json";
const DNS_KEY: &str = "State:/Network/Service/haiobypass/DNS";

static PIN_IF_INDEX: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedRoutes {
    pub tun_name: String,
    pub orig_gateway: Option<Ipv4Addr>,
    pub orig_device: String,
    pub orig_if_index: u32,
    pub gate_ip: Option<Ipv4Addr>,
    #[serde(default)]
    pub dns_added: bool,
}

fn state_path() -> PathBuf {
    crate::config::Store::config_dir().join(STATE_FILE)
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run `{program}`: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`{program} {}` failed ({})", args.join(" "), output.status)
        } else {
            format!("`{program} {}`: {}", args.join(" "), stderr)
        })
    }
}

/// Best-effort restore steps: a route that is already gone is not an error.
fn run_best(program: &str, args: &[&str]) {
    let _ = Command::new(program).args(args).output();
}

/// Feed a script to an interactive tool's stdin (scutil).
fn run_script(program: &str, script: &str) -> Result<String, String> {
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run `{program}`: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .map_err(|e| format!("failed to write to `{program}`: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait for `{program}`: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`{program}` failed ({})", out.status)
        } else {
            format!("`{program}`: {stderr}")
        })
    }
}

/// Parse `route -n get default` (`gateway: …`, `interface: …`).
pub fn parse_default(output: &str) -> (Option<Ipv4Addr>, Option<String>) {
    let mut gateway = None;
    let mut device = None;
    for line in output.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "gateway" => {
                gateway = value
                    .parse::<Ipv4Addr>()
                    .ok()
                    .filter(|ip| !ip.is_unspecified());
            }
            "interface" if !value.is_empty() => device = Some(value.to_string()),
            _ => {}
        }
    }
    (gateway, device)
}

fn current_default() -> Result<(Option<Ipv4Addr>, String), String> {
    let out = run("route", &["-n", "get", "default"])?;
    let (gateway, device) = parse_default(&out);
    let device = device.ok_or_else(|| "no default route interface found".to_string())?;
    Ok((gateway, device))
}

fn iface_index(name: &str) -> Result<u32, String> {
    let c = std::ffi::CString::new(name).map_err(|_| "invalid interface name".to_string())?;
    let idx = unsafe { libc::if_nametoindex(c.as_ptr()) };
    if idx == 0 {
        Err(format!("cannot find interface index for {name}"))
    } else {
        Ok(idx)
    }
}

/// Upstream resolver captured before DNS takeover: first IPv4 nameserver
/// from `scutil --dns` that is not our own TUN gateway / the resolved stub /
/// the fake-IP range.
pub fn parse_scutil_dns(output: &str) -> Option<Ipv4Addr> {
    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("nameserver[") else {
            continue;
        };
        let Some((_, value)) = rest.split_once(": ") else {
            continue;
        };
        let Ok(ip) = value.trim().parse::<Ipv4Addr>() else {
            continue;
        };
        if ip.is_unspecified()
            || ip == Ipv4Addr::new(127, 0, 0, 53)
            || ip == TUN_ADDR
            || crate::tun::fakeip::is_fake_ip(ip)
        {
            continue;
        }
        return Some(ip);
    }
    None
}

pub fn resolv_conf_server() -> Option<Ipv4Addr> {
    run("scutil", &["--dns"]).ok().and_then(|o| parse_scutil_dns(&o))
}

fn set_dns() -> Result<(), String> {
    let script = format!(
        "d.init\nd.add SupplementalMatchDomains * \"\"\nd.add ServerAddresses * {TUN_ADDR}\nset {DNS_KEY}\nquit\n"
    );
    run_script("scutil", &script).map(|_| ())
}

fn clear_dns() {
    let _ = run_script("scutil", &format!("remove {DNS_KEY}\nquit\n"));
}

/// Drop the macOS resolver cache after changing the scutil DNS layout.
/// Without this mDNSResponder keeps serving the real A/AAAA answers it
/// cached before the tunnel existed, so apps skip the fake-IP path and
/// connect directly to addresses that should be tunneled.
fn flush_dns_cache() {
    run_best("dscacheutil", &["-flushcache"]);
    run_best("killall", &["-HUP", "mDNSResponder"]);
}

/// True for the loopback PAC URL this app installs in proxy mode. A leftover
/// local PAC from an earlier proxy-mode session would keep apps pointed at
/// 127.0.0.1:<port> instead of letting the TUN routes carry their traffic.
fn is_local_pac_url(url: &str) -> bool {
    let url = url.trim();
    (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
        && url.ends_with("/pac.js")
}

/// Disable our own leftover PAC proxy (best effort, root helper only). Never
/// touches a PAC that is not ours.
fn clear_stale_local_pac() {
    let Ok(out) = run("networksetup", &["-listallnetworkservices"]) else {
        return;
    };
    let services: Vec<String> = out
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('*'))
        .map(str::to_string)
        .collect();
    for service in services {
        let Ok(info) = run("networksetup", &["-getautoproxyurl", &service]) else {
            continue;
        };
        if !info.contains("Enabled: Yes") {
            continue;
        }
        let is_ours = info
            .lines()
            .find_map(|line| line.strip_prefix("URL:"))
            .map(|url| is_local_pac_url(url))
            .unwrap_or(false);
        if is_ours {
            match run("networksetup", &["-setautoproxystate", &service, "off"]) {
                Ok(_) => tracing::info!("TUN: disabled stale local PAC on {service:?}"),
                Err(e) => tracing::warn!("TUN: could not disable local PAC on {service:?}: {e}"),
            }
        }
    }
}

fn add_route(args: &[&str]) -> Result<(), String> {
    if let Err(e) = run("route", args) {
        return Err(e);
    }
    Ok(())
}

/// Apply the routing/DNS layout. Captures the original default route before
/// touching anything; rolls back on failure.
pub fn apply(tun_name: &str, gate_ip: Option<Ipv4Addr>) -> Result<SavedRoutes, String> {
    let (orig_gateway, orig_device) = current_default()?;
    let orig_if_index = iface_index(&orig_device)?;
    let mut saved = SavedRoutes {
        tun_name: tun_name.to_string(),
        orig_gateway,
        orig_device,
        orig_if_index,
        gate_ip,
        dns_added: false,
    };
    match apply_inner(&mut saved) {
        Ok(()) => {
            persist(&saved);
            PIN_IF_INDEX.store(saved.orig_if_index, Ordering::Relaxed);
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

/// Replace the gate host exception route while the tunnel is live, deleting
/// the old host route only after the new one is installed. Persists the new
/// `gate_ip` so crash cleanup/`restore` removes the current address.
pub fn refresh_gate_ip(saved: &mut SavedRoutes, gate_ip: Ipv4Addr) -> Result<(), String> {
    if saved.gate_ip == Some(gate_ip) {
        return Ok(());
    }
    let host = gate_ip.to_string();
    let add = match saved.orig_gateway {
        Some(gw) => add_route(&["add", "-host", &host, &gw.to_string()]),
        None => add_route(&["add", "-host", &host, "-interface", &saved.orig_device]),
    };
    if let Err(add_err) = add {
        let changed = match saved.orig_gateway {
            Some(gw) => run("route", &["change", "-host", &host, &gw.to_string()]),
            None => run(
                "route",
                &["change", "-host", &host, "-interface", &saved.orig_device],
            ),
        };
        changed.map_err(|e| format!("{add_err}; route change failed: {e}"))?;
    }
    let old = saved.gate_ip.replace(gate_ip);
    if let Some(old) = old {
        if old != gate_ip {
            run_best("route", &["delete", "-host", &old.to_string()]);
        }
    }
    persist(saved);
    Ok(())
}

fn add_scoped_bypass_routes(saved: &SavedRoutes) -> Result<(), String> {
    let dev = saved.orig_device.as_str();
    let gw = saved.orig_gateway.map(|g| g.to_string());
    let gw_ref = gw.as_deref();
    for net in ["0.0.0.0/1", "128.0.0.0/1"] {
        // Remove stale duplicate before adding (best effort).
        match gw_ref {
            Some(gw) => run_best("route", &["delete", "-net", "-ifscope", dev, net, gw]),
            None => run_best("route", &["delete", "-net", "-ifscope", dev, net, "-interface", dev]),
        }
        let res = match gw_ref {
            Some(gw) => add_route(&["add", "-net", "-ifscope", dev, net, gw]),
            None => add_route(&["add", "-net", "-ifscope", dev, net, "-interface", dev]),
        };
        if let Err(e) = res {
            delete_scoped_bypass_routes(saved);
            return Err(format!("scoped bypass route {net} on {dev}: {e}"));
        }
    }
    Ok(())
}

fn delete_scoped_bypass_routes(saved: &SavedRoutes) {
    let dev = saved.orig_device.as_str();
    let gw = saved.orig_gateway.map(|g| g.to_string());
    let gw_ref = gw.as_deref();
    for net in ["0.0.0.0/1", "128.0.0.0/1"] {
        match gw_ref {
            Some(gw) => run_best("route", &["delete", "-net", "-ifscope", dev, net, gw]),
            None => run_best("route", &["delete", "-net", "-ifscope", dev, net, "-interface", dev]),
        }
    }
}

fn apply_inner(saved: &mut SavedRoutes) -> Result<(), String> {
    let tun = saved.tun_name.as_str();
    // 0. Give the utun its address. Creating the utun alone does not
    // configure it (enable_routing is disabled on the tun Configuration).
    run(
        "ifconfig",
        &[
            tun,
            "inet",
            &TUN_DEVICE_ADDR.to_string(),
            &TUN_ADDR.to_string(),
            "netmask",
            &TUN_NETMASK.to_string(),
            "up",
        ],
    )?;
    run_best("ifconfig", &[tun, "mtu", "1500"]);

    // 1. Gate server exception before the /1 routes so the (unpinned) gate
    // client sockets never enter the TUN.
    if let Some(gate_ip) = saved.gate_ip {
        let host = gate_ip.to_string();
        match saved.orig_gateway {
            Some(gw) => add_route(&["add", "-host", &host, &gw.to_string()])?,
            None => add_route(&["add", "-host", &host, "-interface", &saved.orig_device])?,
        }
    }

    // 2. Scoped /1 bypass routes on the physical interface. Engine sockets
    // are pinned with IP_BOUND_IF to orig_device; without an interface-scoped
    // route they hit the unscoped utun /1 routes and fail with ENETUNREACH.
    add_scoped_bypass_routes(saved)?;

    // 3. Two /1 routes: more specific than the physical default, so all
    // ordinary traffic enters the TUN without replacing the default.
    add_route(&["add", "-net", "0.0.0.0/1", "-interface", tun]).map_err(|e| {
        delete_scoped_bypass_routes(saved);
        e
    })?;
    if let Err(e) = add_route(&["add", "-net", "128.0.0.0/1", "-interface", tun]) {
        run_best("route", &["delete", "-net", "0.0.0.0/1", "-interface", tun]);
        delete_scoped_bypass_routes(saved);
        return Err(e);
    }

    // 4. DNS capture via scutil dynamic store (runtime; no file edits).
    if let Err(e) = set_dns() {
        run_best("route", &["delete", "-net", "0.0.0.0/1", "-interface", tun]);
        run_best("route", &["delete", "-net", "128.0.0.0/1", "-interface", tun]);
        delete_scoped_bypass_routes(saved);
        return Err(format!("scutil DNS takeover failed: {e}"));
    }
    saved.dns_added = true;
    // Drop cached real-IP answers and stale loopback PAC so new lookups take
    // the fake-IP path and traffic actually enters the TUN.
    flush_dns_cache();
    clear_stale_local_pac();
    Ok(())
}

fn restore_inner(saved: &SavedRoutes) {
    clear_dns();
    flush_dns_cache();
    let tun = saved.tun_name.as_str();
    run_best("route", &["delete", "-net", "0.0.0.0/1", "-interface", tun]);
    run_best("route", &["delete", "-net", "128.0.0.0/1", "-interface", tun]);
    delete_scoped_bypass_routes(saved);
    if let Some(gate_ip) = saved.gate_ip {
        let host = gate_ip.to_string();
        run_best("route", &["delete", "-host", &host]);
    }
    PIN_IF_INDEX.store(0, Ordering::Relaxed);
}

pub fn restore(saved: &SavedRoutes) -> Result<(), String> {
    restore_inner(saved);
    let _ = std::fs::remove_file(state_path());
    Ok(())
}

fn interface_exists(name: &str) -> bool {
    run("ifconfig", &[name]).is_ok()
}

/// Best-effort cleanup after a crash. A live utun owns its routes/DNS and
/// must not be clobbered; otherwise restore from the persisted state.
pub fn cleanup_stale() -> Result<(), String> {
    let path = state_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(saved) = serde_json::from_str::<SavedRoutes>(&text) {
            if interface_exists(&saved.tun_name) {
                return Ok(());
            }
            restore_inner(&saved);
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
    }
    clear_dns();
    flush_dns_cache();
    let _ = std::fs::remove_file(path);
    Ok(())
}

/// Short routing/DNS snapshot for the helper log: verifies where an ordinary
/// destination and the gate server actually resolve after `apply`.
pub fn route_snapshot(saved: &SavedRoutes) -> String {
    let default = run("route", &["-n", "get", "1.1.1.1"]).unwrap_or_else(|e| e);
    let gate = saved
        .gate_ip
        .map(|ip| {
            let out = run("route", &["-n", "get", &ip.to_string()]).unwrap_or_else(|e| e);
            out
        })
        .unwrap_or_default();
    format!(
        "orig gw={:?} dev={} ifindex={} tun={} -> route 1.1.1.1: {} | route gate: {}",
        saved.orig_gateway,
        saved.orig_device,
        saved.orig_if_index,
        saved.tun_name,
        default.trim().replace('\n', " ; "),
        gate.trim().replace('\n', " ; ")
    )
}

/// Pin an engine-owned socket to the physical uplink (IP_BOUND_IF) so its
/// traffic bypasses the /1 routes installed for the TUN. Must be called
/// before connect().
pub fn pin_socket(fd: std::os::unix::io::RawFd) -> std::io::Result<()> {
    let idx = PIN_IF_INDEX.load(Ordering::Relaxed);
    if idx == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotConnected,
            "no physical interface recorded for TUN pinning",
        ));
    }
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            libc::IP_BOUND_IF,
            &idx as *const u32 as *const libc::c_void,
            std::mem::size_of::<u32>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_route_get_default() {
        let out = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>\n";
        let (gw, dev) = parse_default(out);
        assert_eq!(gw, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(dev.as_deref(), Some("en0"));
    }

    #[test]
    fn missing_gateway_keeps_interface() {
        let out = "destination: default\n    gateway: 0.0.0.0\n  interface: utun4\n";
        let (gw, dev) = parse_default(out);
        assert_eq!(gw, None);
        assert_eq!(dev.as_deref(), Some("utun4"));
    }

    #[test]
    fn skips_tun_and_stub_nameservers() {
        let out = "resolver #1\n  nameserver[0] : 127.0.0.53\n  nameserver[1] : 10.231.231.1\n  nameserver[2] : 8.8.8.8\n";
        assert_eq!(parse_scutil_dns(out), Some(Ipv4Addr::new(8, 8, 8, 8)));
    }

    #[test]
    fn detects_only_own_loopback_pac_url() {
        assert!(is_local_pac_url("http://127.0.0.1:11032/pac.js"));
        assert!(is_local_pac_url("http://localhost:11032/pac.js"));
        assert!(!is_local_pac_url("http://127.0.0.1:11032/other.js"));
        assert!(!is_local_pac_url("http://proxy.example.com/pac.js"));
        assert!(!is_local_pac_url("https://127.0.0.1:11032/pac.js"));
    }
}

//! Windows TUN routing backend: WinTun adapter (created by the `tun` crate)
//! plus PowerShell / netsh for address, policy-free split routes and DNS.
//!
//! Layout while the tunnel is up:
//! - two /1 routes (`0.0.0.0/1`, `128.0.0.0/1`) on the WinTun adapter so the
//!   original default route is left untouched and restored by simply removing
//!   the two /1 routes (no gateway rewrite to get wrong);
//! - a /32 exception for the gate server IP via the original gateway and
//!   interface (the gate client's sockets are unmarked);
//! - DNS on the WinTun adapter plus a Name Resolution Policy Table rule for
//!   "." pointing at the TUN gateway (otherwise multi-homed Windows resolves
//!   against every adapter's DNS servers and leaks/bypasses fake-IP);
//! - the engine's own outbound sockets are pinned to the original physical
//!   interface with `IP_UNICAST_IF` (Windows has no SO_MARK);
//! - everything is persisted to `tun-routes.json` so a crashed helper's
//!   next start can undo leftovers, and the WinTun adapter disappears with
//!   its handle (stale adapters are removed during cleanup).
//!
//! The WinTun driver DLL (wintun.dll) is embedded in the executable at
//! compile time (see build.rs) and written next to config on first use.

use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

pub const TUN_NAME: &str = "haio0";
pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 1);
pub const TUN_DEVICE_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 2);
pub const TUN_NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);

const STATE_FILE: &str = "tun-routes.json";
const NRPT_COMMENT: &str = "haiobypass-tun";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Interface index of the physical uplink captured at `apply`; marked
/// sockets are pinned here with IP_UNICAST_IF.
static PIN_IF_INDEX: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedRoutes {
    pub tun_name: String,
    pub orig_gateway: Option<Ipv4Addr>,
    pub orig_if_index: u32,
    pub orig_alias: String,
    pub tun_if_index: u32,
    pub gate_ip: Option<Ipv4Addr>,
    #[serde(default)]
    pub nrpt_added: bool,
}

fn state_path() -> PathBuf {
    crate::config::Store::config_dir().join(STATE_FILE)
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("failed to run `{program}`: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`{program} {}` failed ({})", args.join(" "), output.status)
        } else {
            format!("`{program} {}`: {}", args.join(" "), stderr)
        })
    }
}

fn run_best(program: &str, args: &[&str]) {
    let _ = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

fn ps(script: &str) -> Result<String, String> {
    run(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ],
    )
}

/// Parse `NextHop|InterfaceIndex|InterfaceAlias` from Get-NetRoute.
pub fn parse_default(output: &str) -> Option<(Option<Ipv4Addr>, u32, String)> {
    let line = output.lines().rev().find(|l| l.matches('|').count() >= 2)?;
    let mut parts = line.splitn(3, '|');
    let next = parts.next()?.trim();
    let index = parts.next()?.trim().parse::<u32>().ok()?;
    let alias = parts.next()?.trim().to_string();
    if index == 0 || alias.is_empty() {
        return None;
    }
    let gateway = next.parse::<Ipv4Addr>().ok().filter(|ip| !ip.is_unspecified());
    Some((gateway, index, alias))
}

fn capture_default() -> Result<(Option<Ipv4Addr>, u32, String), String> {
    let out = ps(
        "$r = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -AddressFamily IPv4 -ErrorAction SilentlyContinue \
         | Sort-Object { $_.RouteMetric + $_.InterfaceMetric } | Select-Object -First 1; \
         if ($r) { Write-Output (\"{0}|{1}|{2}\" -f $r.NextHop, $r.InterfaceIndex, $r.InterfaceAlias) }",
    )?;
    parse_default(&out).ok_or_else(|| "no IPv4 default route found (Get-NetRoute 0.0.0.0/0 is empty)".into())
}

/// Upstream DNS servers from all active adapters (read before we point the
/// WinTun adapter at our gateway). Prefers a real IPv4 server.
pub fn resolv_conf_server() -> Option<Ipv4Addr> {
    let out = ps(
        "Get-DnsClientServerAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue \
         | Where-Object { $_.ServerAddresses } | ForEach-Object { $_.ServerAddresses }",
    )
    .ok()?;
    for line in out.lines() {
        if let Ok(ip) = line.trim().parse::<Ipv4Addr>() {
            if !ip.is_unspecified() && !ip.is_loopback() && ip != TUN_ADDR {
                return Some(ip);
            }
        }
    }
    None
}

fn tun_if_index(tun_name: &str) -> Result<u32, String> {
    let script = format!(
        "(Get-NetAdapter -Name '{}' -ErrorAction Stop | Select-Object -First 1).ifIndex",
        ps_quote(tun_name)
    );
    for attempt in 0..10 {
        if let Ok(out) = ps(&script) {
            if let Ok(idx) = out.trim().parse::<u32>() {
                if idx != 0 {
                    return Ok(idx);
                }
            }
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    Err(format!("cannot find interface index of WinTun adapter '{tun_name}'"))
}

fn adapter_present(tun_name: &str) -> bool {
    let script = format!(
        "if (Get-NetAdapter -Name '{}' -ErrorAction SilentlyContinue) {{ 'yes' }} else {{ 'no' }}",
        ps_quote(tun_name)
    );
    ps(&script).map(|s| s.trim() == "yes").unwrap_or(false)
}

fn remove_route(prefix: &str, if_index: u32) {
    let script = format!(
        "Remove-NetRoute -DestinationPrefix '{prefix}' -InterfaceIndex {if_index} -Confirm:$false -ErrorAction SilentlyContinue | Out-Null"
    );
    let _ = ps(&script);
}

fn add_route(prefix: &str, if_index: u32, next_hop: Ipv4Addr, metric: u32) -> Result<(), String> {
    let script = format!(
        "Remove-NetRoute -DestinationPrefix '{prefix}' -InterfaceIndex {if_index} -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; \
         New-NetRoute -DestinationPrefix '{prefix}' -InterfaceIndex {if_index} -NextHop '{next}' -RouteMetric {metric} -Confirm:$false -ErrorAction Stop | Out-Null",
        next = next_hop
    );
    ps(&script).map(|_| ())
}

fn remove_nrpt() {
    let _ = ps(&format!(
        "Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} \
         | ForEach-Object {{ Remove-DnsClientNrptRule -Name $_.Name -Force -ErrorAction SilentlyContinue }}"
    ));
}

fn add_nrpt() -> Result<(), String> {
    remove_nrpt();
    let script = format!(
        "Add-DnsClientNrptRule -Namespace '.' -NameServers '{TUN_ADDR}' -Comment '{NRPT_COMMENT}' -ErrorAction Stop | Out-Null"
    );
    ps(&script).map(|_| ())
}

fn set_tun_dns(tun_name: &str) -> Result<(), String> {
    run(
        "netsh",
        &[
            "interface",
            "ipv4",
            "set",
            "dnsservers",
            &format!("name={tun_name}"),
            "static",
            &TUN_ADDR.to_string(),
            "primary",
        ],
    )
    .map(|_| ())
}

fn clear_tun_dns(tun_name: &str) {
    run_best(
        "netsh",
        &[
            "interface",
            "ipv4",
            "set",
            "dnsservers",
            &format!("name={tun_name}"),
            "static",
            "none",
        ],
    );
}

/// Set the WinTun adapter address and a low interface metric. The `tun`
/// crate configuration for Windows deliberately carries no address/route so
/// the original default route is still intact when `apply` captures it.
fn configure_adapter(tun_name: &str) -> Result<(), String> {
    run(
        "netsh",
        &[
            "interface",
            "ipv4",
            "set",
            "address",
            &format!("name={tun_name}"),
            "static",
            &TUN_DEVICE_ADDR.to_string(),
            &TUN_NETMASK.to_string(),
        ],
    )?;
    let script = format!(
        "Set-NetIPInterface -InterfaceAlias '{}' -AddressFamily IPv4 -InterfaceMetric 1 -ErrorAction Stop",
        ps_quote(tun_name)
    );
    ps(&script)?;
    Ok(())
}

/// Apply the TUN routing layout. Roll back anything applied on failure.
pub fn apply(tun_name: &str, gate_ip: Option<Ipv4Addr>) -> Result<SavedRoutes, String> {
    // Capture the original default before adding any TUN routes.
    let (orig_gateway, orig_if_index, orig_alias) = capture_default()?;
    let tun_if_index = tun_if_index(tun_name)?;
    let mut saved = SavedRoutes {
        tun_name: tun_name.to_string(),
        orig_gateway,
        orig_if_index,
        orig_alias,
        tun_if_index,
        gate_ip,
        nrpt_added: false,
    };
    let attempt = apply_inner(&mut saved);
    match attempt {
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

/// Replace the gate /32 exception route while the tunnel is live. `add_route`
/// removes any existing prefix before creating it; install the new route first
/// and only then drop the old one so gate dials never enter the TUN. Persists
/// the updated `gate_ip` for restore/crash cleanup.
pub fn refresh_gate_ip(saved: &mut SavedRoutes, gate_ip: Ipv4Addr) -> Result<(), String> {
    if saved.gate_ip == Some(gate_ip) {
        return Ok(());
    }
    let next = saved.orig_gateway.unwrap_or(Ipv4Addr::UNSPECIFIED);
    add_route(&format!("{gate_ip}/32"), saved.orig_if_index, next, 1)?;
    let old = saved.gate_ip.replace(gate_ip);
    if let Some(old) = old {
        if old != gate_ip {
            remove_route(&format!("{old}/32"), saved.orig_if_index);
        }
    }
    persist(saved);
    Ok(())
}

fn apply_inner(saved: &mut SavedRoutes) -> Result<(), String> {
    configure_adapter(&saved.tun_name)?;

    // 1. Gate exception first: tunnel client sockets must not enter the TUN.
    if let Some(gate_ip) = saved.gate_ip {
        let next = saved.orig_gateway.unwrap_or(Ipv4Addr::UNSPECIFIED);
        add_route(
            &format!("{gate_ip}/32"),
            saved.orig_if_index,
            next,
            1,
        )?;
    }

    // 2. Split default into two /1 routes on the TUN (original default stays).
    add_route("0.0.0.0/1", saved.tun_if_index, Ipv4Addr::UNSPECIFIED, 1)?;
    add_route("128.0.0.0/1", saved.tun_if_index, Ipv4Addr::UNSPECIFIED, 1)?;

    // 3. DNS capture: adapter DNS + NRPT rule for all names.
    if let Err(e) = set_tun_dns(&saved.tun_name) {
        tracing::warn!("TUN: setting adapter DNS failed ({e}); relying on NRPT");
    }
    add_nrpt()?;
    saved.nrpt_added = true;
    Ok(())
}

fn restore_inner(saved: &SavedRoutes) {
    // DNS first: stop pointing apps at a gateway that is going away.
    if saved.nrpt_added {
        remove_nrpt();
    }
    clear_tun_dns(&saved.tun_name);
    remove_route("0.0.0.0/1", saved.tun_if_index);
    remove_route("128.0.0.0/1", saved.tun_if_index);
    if let Some(gate_ip) = saved.gate_ip {
        remove_route(&format!("{gate_ip}/32"), saved.orig_if_index);
    }
    PIN_IF_INDEX.store(0, Ordering::Relaxed);
}

pub fn restore(saved: &SavedRoutes) -> Result<(), String> {
    restore_inner(saved);
    let _ = std::fs::remove_file(state_path());
    Ok(())
}

/// Path to the embedded wintun.dll, extracted into the config directory on
/// first use (the helper runs elevated so it can write there).
pub fn wintun_path() -> Result<PathBuf, String> {
    static DLL: &[u8] = include_bytes!(env!("HAIO_WINTUN_DLL"));
    let dir = crate::config::Store::config_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create config dir {}: {e}", dir.display()))?;
    let path = dir.join("wintun.dll");
    let up_to_date = std::fs::metadata(&path)
        .map(|m| m.len() == DLL.len() as u64)
        .unwrap_or(false);
    if !up_to_date {
        let tmp = dir.join("wintun.dll.tmp");
        std::fs::write(&tmp, DLL)
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if !std::fs::metadata(&path)
                .map(|m| m.len() == DLL.len() as u64)
                .unwrap_or(false)
            {
                return Err(format!("cannot install {}", path.display()));
            }
        }
    }
    Ok(path)
}

/// Pin an outbound socket to the physical interface captured by `apply`.
/// Windows has no SO_MARK; IP_UNICAST_IF takes the interface index in
/// network byte order.
pub fn pin_socket(socket: std::os::windows::io::RawSocket) -> std::io::Result<()> {
    use windows_sys::Win32::Networking::WinSock::{
        setsockopt, IPPROTO_IP, IP_UNICAST_IF, SOCKET,
    };
    let idx = PIN_IF_INDEX.load(Ordering::Relaxed);
    if idx == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotConnected,
            "no physical interface recorded for TUN pinning",
        ));
    }
    let value = idx.to_be();
    let rc = unsafe {
        setsockopt(
            socket as SOCKET,
            IPPROTO_IP,
            IP_UNICAST_IF,
            &value as *const u32 as *const u8,
            std::mem::size_of::<u32>() as i32,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Best-effort cleanup after a crash. Never touches a live helper's tunnel.
pub fn cleanup_stale() -> Result<(), String> {
    if adapter_present(TUN_NAME) {
        return Ok(());
    }
    let path = state_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(saved) = serde_json::from_str::<SavedRoutes>(&text) {
            restore_inner(&saved);
        }
    }
    // Remove a leftover WinTun adapter so a future Adapter::open starts clean.
    let _ = ps(&format!(
        "Remove-NetAdapter -Name '{}' -Confirm:$false -ErrorAction SilentlyContinue | Out-Null",
        ps_quote(TUN_NAME)
    ));
    let _ = std::fs::remove_file(&path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_route_line() {
        let (gw, idx, alias) =
            parse_default("192.168.1.1|12|Wi-Fi\r\n").expect("parse default");
        assert_eq!(gw, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(idx, 12);
        assert_eq!(alias, "Wi-Fi");
    }

    #[test]
    fn treats_zero_next_hop_as_on_link() {
        let (gw, idx, alias) = parse_default("0.0.0.0|7|Ethernet 2\n").expect("parse");
        assert_eq!(gw, None);
        assert_eq!(idx, 7);
        assert_eq!(alias, "Ethernet 2");
    }
}

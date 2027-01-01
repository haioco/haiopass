//! Windows TUN routing backend: WinTun adapter (created by the `tun` crate,
//! which also sets its address and metric through WinAPI) plus fast
//! netsh/route.exe setup and a single PowerShell call for the NRPT DNS rule.
//!
//! PowerShell cmdlets (Get-NetRoute/New-NetRoute/Set-NetIPInterface) cost
//! several seconds per invocation on Windows; the helper's start budget is
//! tight, so interface/route inspection uses `netsh` and route changes use
//! `route.exe`. Only the Name Resolution Policy Table rule needs PowerShell.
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
use std::time::{Duration, Instant};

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

#[derive(Debug, Clone)]
struct IfaceRow {
    idx: u32,
    metric: u32,
    name: String,
}

#[derive(Debug, Clone)]
struct DefaultRoute {
    gateway: Option<Ipv4Addr>,
    idx: u32,
    metric: u32,
}

struct EnvInfo {
    orig_gateway: Option<Ipv4Addr>,
    orig_if_index: u32,
    orig_alias: String,
    tun_if_index: u32,
    upstream_dns: Option<Ipv4Addr>,
}

fn state_path() -> PathBuf {
    crate::config::Store::config_dir().join(STATE_FILE)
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

/// Best-effort command: a route/server that is already gone is fine.
fn run_quiet(program: &str, args: &[&str]) {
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

/// Parse `netsh interface ipv4 show interfaces`:
/// `Idx  Met  MTU  State  Name` (name may contain spaces).
fn parse_interfaces(output: &str) -> Vec<IfaceRow> {
    let mut rows = Vec::new();
    for raw in output.lines() {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.len() < 5 {
            continue;
        }
        let (Ok(idx), Ok(metric)) = (tokens[0].parse::<u32>(), tokens[1].parse::<u32>()) else {
            continue;
        };
        rows.push(IfaceRow {
            idx,
            metric,
            name: tokens[4..].join(" "),
        });
    }
    rows
}

/// Parse `netsh interface ipv4 show route` rows for 0.0.0.0/0:
/// `Publish  Type  Met  Prefix  Idx  Gateway/Interface Name`.
fn parse_default_routes(output: &str) -> Vec<DefaultRoute> {
    let mut routes = Vec::new();
    for raw in output.lines() {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.len() < 5 || tokens[3] != "0.0.0.0/0" {
            continue;
        }
        let (Ok(metric), Ok(idx)) = (tokens[2].parse::<u32>(), tokens[4].parse::<u32>()) else {
            continue;
        };
        let gateway = if tokens.len() >= 6 {
            tokens[5..]
                .join(" ")
                .parse::<Ipv4Addr>()
                .ok()
                .filter(|ip| !ip.is_unspecified())
        } else {
            None
        };
        routes.push(DefaultRoute {
            gateway,
            idx,
            metric,
        });
    }
    routes
}

/// Choose the IPv4 default route with the lowest effective metric
/// (`RouteMetric + InterfaceMetric`), the same order Windows uses.
fn select_default(
    interfaces: &[IfaceRow],
    routes: &[DefaultRoute],
) -> Option<(Option<Ipv4Addr>, u32, String)> {
    let mut best: Option<(u32, &DefaultRoute)> = None;
    for route in routes {
        let iface_metric = interfaces
            .iter()
            .find(|i| i.idx == route.idx)
            .map(|i| i.metric)
            .unwrap_or(0);
        let combined = route.metric.saturating_add(iface_metric);
        if best.map_or(true, |(m, _)| combined < m) {
            best = Some((combined, route));
        }
    }
    let (_, route) = best?;
    let alias = interfaces
        .iter()
        .find(|i| i.idx == route.idx)
        .map(|i| i.name.clone())
        .filter(|name| !name.is_empty())?;
    Some((route.gateway, route.idx, alias))
}

/// Parse the first usable IPv4 server from `netsh interface ipv4 show
/// dnsservers`. The output includes prose and possibly several addresses.
fn parse_dns_servers(output: &str) -> Option<Ipv4Addr> {
    for raw in output.lines() {
        for token in raw.split_whitespace() {
            let token = token.trim_matches(|c: char| {
                matches!(c, ',' | ';' | ':' | '(' | ')' | '"' | '\'')
            });
            if let Ok(ip) = token.parse::<Ipv4Addr>() {
                if !ip.is_unspecified() && !ip.is_loopback() && ip != TUN_ADDR {
                    return Some(ip);
                }
            }
        }
    }
    None
}

fn show_interfaces() -> Result<Vec<IfaceRow>, String> {
    let out = run("netsh", &["interface", "ipv4", "show", "interfaces"])?;
    Ok(parse_interfaces(&out))
}

fn capture_environment(tun_name: &str) -> Result<EnvInfo, String> {
    let mut interfaces = Vec::new();
    let mut tun_idx = None;
    for attempt in 0..15 {
        if let Ok(rows) = show_interfaces() {
            if let Some(row) = rows
                .iter()
                .find(|row| row.name.eq_ignore_ascii_case(tun_name))
            {
                tun_idx = Some(row.idx);
                interfaces = rows;
                break;
            }
            interfaces = rows;
        }
        if attempt < 14 {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    let tun_if_index =
        tun_idx.ok_or_else(|| format!("cannot find interface index of WinTun adapter '{tun_name}'"))?;

    let route_out = run("netsh", &["interface", "ipv4", "show", "route"])?;
    let routes = parse_default_routes(&route_out);
    let (orig_gateway, orig_if_index, orig_alias) = select_default(&interfaces, &routes)
        .ok_or_else(|| "no IPv4 default route found (netsh show route is empty)".to_string())?;

    let dns_arg = format!("name={orig_alias}");
    let upstream_dns = run(
        "netsh",
        &["interface", "ipv4", "show", "dnsservers", dns_arg.as_str()],
    )
    .ok()
    .and_then(|out| parse_dns_servers(&out));

    Ok(EnvInfo {
        orig_gateway,
        orig_if_index,
        orig_alias,
        tun_if_index,
        upstream_dns,
    })
}

fn delete_route(if_index: u32, dest: Ipv4Addr, mask: Ipv4Addr) {
    let dest = dest.to_string();
    let mask = mask.to_string();
    let if_index = if_index.to_string();
    run_quiet(
        "route.exe",
        &[
            "DELETE",
            dest.as_str(),
            "MASK",
            mask.as_str(),
            "IF",
            if_index.as_str(),
        ],
    );
}

fn add_route(
    if_index: u32,
    dest: Ipv4Addr,
    mask: Ipv4Addr,
    next_hop: Ipv4Addr,
    metric: u32,
) -> Result<(), String> {
    delete_route(if_index, dest, mask);
    let dest = dest.to_string();
    let mask = mask.to_string();
    let next_hop = next_hop.to_string();
    let metric = metric.to_string();
    let if_index = if_index.to_string();
    run(
        "route.exe",
        &[
            "ADD",
            dest.as_str(),
            "MASK",
            mask.as_str(),
            next_hop.as_str(),
            "METRIC",
            metric.as_str(),
            "IF",
            if_index.as_str(),
        ],
    )
    .map(|_| ())
}

fn nrpt_add_script() -> String {
    format!(
        "Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} \
         | ForEach-Object {{ Remove-DnsClientNrptRule -Name $_.Name -Force -ErrorAction SilentlyContinue }}\n\
         Add-DnsClientNrptRule -Namespace '.' -NameServers '{TUN_ADDR}' -Comment '{NRPT_COMMENT}' -ErrorAction Stop | Out-Null\n"
    )
}

fn nrpt_remove_script() -> String {
    format!(
        "Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} \
         | ForEach-Object {{ Remove-DnsClientNrptRule -Name $_.Name -Force -ErrorAction SilentlyContinue }} | Out-Null\n\
         $left = @(Get-DnsClientNrptRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }}).Count\n\
         if ($left -eq 0) {{ Write-Output 'NRPT_OK' }} else {{ Write-Output ('NRPT_LEFT=' + $left); exit 1 }}\n"
    )
}

fn add_nrpt() -> Result<(), String> {
    ps(&nrpt_add_script()).map(|_| ())
}

/// Remove every NRPT rule we own and verify none remain.
fn remove_nrpt() -> bool {
    match ps(&nrpt_remove_script()) {
        Ok(out) if out.contains("NRPT_OK") => true,
        Ok(out) => {
            tracing::warn!("TUN: NRPT rule still present after removal ({})", out.trim());
            false
        }
        Err(e) => {
            tracing::warn!("TUN: failed to remove NRPT rule: {e}");
            false
        }
    }
}

fn apply_inner(saved: &mut SavedRoutes) -> Result<(), String> {
    // 1. Gate exception first: tunnel client sockets must not enter the TUN.
    let t = std::time::Instant::now();
    if let Some(gate_ip) = saved.gate_ip {
        add_route(
            saved.orig_if_index,
            gate_ip,
            Ipv4Addr::new(255, 255, 255, 255),
            saved.orig_gateway.unwrap_or(Ipv4Addr::UNSPECIFIED),
            1,
        )?;
    }
    tracing::info!("TUN routes: gate route in {:?}", t.elapsed());
    // 2. Split default into two /1 routes on the TUN (original default stays).
    let t = std::time::Instant::now();
    add_route(
        saved.tun_if_index,
        Ipv4Addr::new(0, 0, 0, 0),
        Ipv4Addr::new(128, 0, 0, 0),
        Ipv4Addr::UNSPECIFIED,
        1,
    )?;
    add_route(
        saved.tun_if_index,
        Ipv4Addr::new(128, 0, 0, 0),
        Ipv4Addr::new(128, 0, 0, 0),
        Ipv4Addr::UNSPECIFIED,
        1,
    )?;
    tracing::info!("TUN routes: split routes in {:?}", t.elapsed());
    // 3. DNS capture: the tun crate configured the adapter DNS address at
    // creation; the NRPT rule sends every lookup there regardless of adapter
    // metric/multi-homing.
    let t = std::time::Instant::now();
    add_nrpt()?;
    tracing::info!("TUN routes: NRPT in {:?}", t.elapsed());
    saved.nrpt_added = true;
    Ok(())
}

/// Undo routes/DNS fast; NRPT removal costs one PowerShell call.
fn restore_inner(saved: &SavedRoutes) -> bool {
    let nrpt_ok = if saved.nrpt_added {
        remove_nrpt()
    } else {
        true
    };
    delete_route(saved.tun_if_index, Ipv4Addr::new(0, 0, 0, 0), Ipv4Addr::new(128, 0, 0, 0));
    delete_route(saved.tun_if_index, Ipv4Addr::new(128, 0, 0, 0), Ipv4Addr::new(128, 0, 0, 0));
    if let Some(gate_ip) = saved.gate_ip {
        delete_route(saved.orig_if_index, gate_ip, Ipv4Addr::new(255, 255, 255, 255));
    }
    PIN_IF_INDEX.store(0, Ordering::Relaxed);
    nrpt_ok
}

pub fn apply(tun_name: &str, gate_ip: Option<Ipv4Addr>) -> Result<SavedRoutes, String> {
    apply_with_dns(tun_name, gate_ip).map(|(saved, _)| saved)
}

/// Same as `apply`, also returning the upstream DNS server captured before
/// the DNS takeover (used by the engine's marked DNS sockets).
pub fn apply_with_dns(
    tun_name: &str,
    gate_ip: Option<Ipv4Addr>,
) -> Result<(SavedRoutes, Option<Ipv4Addr>), String> {
    let t_capture = Instant::now();
    let env = capture_environment(tun_name)?;
    tracing::info!(
        "TUN routes: environment captured in {:?}",
        t_capture.elapsed()
    );
    let mut saved = SavedRoutes {
        tun_name: tun_name.to_string(),
        orig_gateway: env.orig_gateway,
        orig_if_index: env.orig_if_index,
        orig_alias: env.orig_alias,
        tun_if_index: env.tun_if_index,
        gate_ip,
        nrpt_added: false,
    };
    let upstream = env.upstream_dns;
    let t_apply = Instant::now();
    match apply_inner(&mut saved) {
        Ok(()) => {
            tracing::info!(
                "TUN routes: apply script finished in {:?}",
                t_apply.elapsed()
            );
            persist(&saved);
            PIN_IF_INDEX.store(saved.orig_if_index, Ordering::Relaxed);
            Ok((saved, upstream))
        }
        Err(e) => {
            let _ = restore_inner(&saved);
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

/// Replace the gate /32 exception route while the tunnel is live. Install the
/// new route first and only then drop the old one so gate dials never enter
/// the TUN. Persists the updated `gate_ip` for restore/crash cleanup.
pub fn refresh_gate_ip(saved: &mut SavedRoutes, gate_ip: Ipv4Addr) -> Result<(), String> {
    if saved.gate_ip == Some(gate_ip) {
        return Ok(());
    }
    add_route(
        saved.orig_if_index,
        gate_ip,
        Ipv4Addr::new(255, 255, 255, 255),
        saved.orig_gateway.unwrap_or(Ipv4Addr::UNSPECIFIED),
        1,
    )?;
    let old = saved.gate_ip.replace(gate_ip);
    if let Some(old) = old {
        if old != gate_ip {
            delete_route(
                saved.orig_if_index,
                old,
                Ipv4Addr::new(255, 255, 255, 255),
            );
        }
    }
    persist(saved);
    Ok(())
}

pub fn restore(saved: &SavedRoutes) -> Result<(), String> {
    if restore_inner(saved) {
        let _ = std::fs::remove_file(state_path());
        Ok(())
    } else {
        Err("NRPT rule removal could not be verified; keeping state for cleanup retry".to_string())
    }
}

/// True when the WinTun adapter still exists (a live helper or a crashed
/// one whose handle/reboot hasn't torn it down).
fn adapter_present() -> Result<bool, String> {
    let out = run("netsh", &["interface", "show", "interface"])?;
    Ok(out.lines().any(|line| {
        line.split_whitespace()
            .last()
            .map(|name| name.eq_ignore_ascii_case(TUN_NAME))
            .unwrap_or(false)
    }))
}

/// Best-effort cleanup after a crash. Never touches a live helper's tunnel.
pub fn cleanup_stale() -> Result<(), String> {
    if adapter_present()? {
        return Ok(());
    }
    let saved = std::fs::read_to_string(state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<SavedRoutes>(&text).ok());
    if let Some(saved) = saved {
        if !restore_inner(&saved) {
            return Err("stale NRPT rule could not be removed; keeping state for retry".to_string());
        }
    }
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
            "no physical interface pinned yet",
        ));
    }
    let value: u32 = idx.to_be();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_netsh_interfaces() {
        let out = "Idx     Met         MTU          State                Name\r\n\
---  ----------  ----------  ------------  ---------------------------\r\n\
  1          75  4294967295  connected     Loopback Pseudo-Interface 1\r\n\
  4          15        1500  connected     Ethernet\r\n\
 10           1        1500  connected     haio0\r\n";
        let rows = parse_interfaces(out);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].idx, 4);
        assert_eq!(rows[1].metric, 15);
        assert_eq!(rows[1].name, "Ethernet");
        assert_eq!(rows[2].name, "haio0");
    }

    #[test]
    fn picks_default_route_by_combined_metric() {
        let ifaces = parse_interfaces(
            "Idx Met MTU State Name\n\
             4 15 1500 connected Ethernet\n\
             10 1 1500 connected haio0\n",
        );
        let routes = parse_default_routes(
            "Publish Type Met Prefix Idx Gateway/Interface Name\n\
             No Manual 0 0.0.0.0/0 4 172.30.128.1\n\
             No Manual 5 0.0.0.0/0 10 On-link\n",
        );
        // row 4 effective metric 15; row 10 effective metric 6 -> wins.
        let (gw, idx, alias) = select_default(&ifaces, &routes).expect("default");
        assert_eq!(gw, None);
        assert_eq!(idx, 10);
        assert_eq!(alias, "haio0");
    }

    #[test]
    fn parses_dns_servers_from_netsh() {
        let out = "Interface \"Ethernet\" DNS servers configured through DHCP:\n\
                   172.30.128.1\n\
                   10.231.231.1\n";
        assert_eq!(
            parse_dns_servers(out),
            Some(Ipv4Addr::new(172, 30, 128, 1))
        );
        assert_eq!(
            parse_dns_servers("DNS servers: 10.231.231.1, 8.8.8.8"),
            Some(Ipv4Addr::new(8, 8, 8, 8))
        );
        assert_eq!(parse_dns_servers("N/A"), None);
    }
}

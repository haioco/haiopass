//! Local port and Windows networking recovery helpers.
//!
//! Two long-standing support classes live here:
//!
//! 1. `Failed to bind 127.0.0.1:11032` (WSAEADDRINUSE 10048 / WSAEACCES 10013).
//!    A killed-but-lingering instance, or a Hyper-V/WSL/Docker reservation,
//!    makes the default port permanently unusable. The app must move to the
//!    next free port instead of dying.
//! 2. `winnat` excluded ranges. Windows may reserve a block that contains our
//!    port; the bind fails with 10013 and no amount of "run as administrator"
//!    helps until the reservation is released. We can detect and (with
//!    elevation) repair it.
//!
//! Everything is best-effort: on non-Windows the OS-specific functions return
//! empty/`None` and the caller keeps working with plain port selection.

use std::net::TcpListener;

/// How many consecutive ports we are willing to try before giving up.
///
/// Windows `winnat` commonly reserves a contiguous block of ~100 ports that
/// can contain 11032, so the scan window must be wider than that block or the
/// app gives up just before the first usable port.
const PORT_SCAN_SPAN: u16 = 200;

/// True when a loopback TCP listener can be bound on `port` right now.
pub fn port_available(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// First bindable port starting at `preferred`, skipping anything in `avoid`.
///
/// Only loopback is probed. Returns `preferred` when nothing in the scanned
/// window is free, so the caller still gets the original (and useful) bind
/// error instead of silently listening somewhere unexpected.
pub fn pick_port(preferred: u16, avoid: &[u16]) -> u16 {
    if !avoid.contains(&preferred) && port_available(preferred) {
        return preferred;
    }

    let start = preferred.saturating_add(1);
    for offset in 0..PORT_SCAN_SPAN {
        let Some(port) = start.checked_add(offset) else {
            break;
        };
        if avoid.contains(&port) {
            continue;
        }
        if port_available(port) {
            return port;
        }
    }

    preferred
}

/// A TCP port block Windows reserved for itself (Hyper-V, WSL, Docker, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortRange {
    pub start: u16,
    pub end: u16,
}

impl PortRange {
    pub fn contains(&self, port: u16) -> bool {
        port >= self.start && port <= self.end
    }
}

/// Parse `netsh int ipv4 show excludedportrange protocol=tcp` output.
///
/// Example rows: `  11025        11025` / `  11030        11129`. Anything
/// that is not a pair of numbers is ignored, so the parser also tolerates the
/// localized column headers.
pub fn parse_excluded_ranges(output: &str) -> Vec<PortRange> {
    let mut ranges = Vec::new();
    for line in output.lines() {
        let numbers: Vec<u16> = line
            .split_whitespace()
            .filter_map(|token| token.parse::<u16>().ok())
            .collect();
        if numbers.len() == 2 && numbers[0] <= numbers[1] {
            ranges.push(PortRange {
                start: numbers[0],
                end: numbers[1],
            });
        }
    }
    ranges
}

#[cfg(windows)]
fn hidden_command(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Excluded TCP ranges reported by Windows. Empty on other platforms or when
/// `netsh` is unavailable.
pub fn excluded_tcp_ranges() -> Vec<PortRange> {
    #[cfg(windows)]
    {
        // `netsh` lives in System32; resolve it explicitly so a stripped PATH
        // in a GUI launch still finds it.
        let netsh = std::env::var("SystemRoot")
            .map(|root| format!("{}\\System32\\netsh.exe", root))
            .unwrap_or_else(|_| "netsh".to_string());
        let output = hidden_command(&netsh)
            .args([
                "int",
                "ipv4",
                "show",
                "excludedportrange",
                "protocol=tcp",
            ])
            .output();
        match output {
            Ok(out) => parse_excluded_ranges(&String::from_utf8_lossy(&out.stdout)),
            Err(_) => Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Ports currently in use by our own processes, and whether the OS reserved
/// them. Used by the diagnostics bundle and by `enable_proxy` when explaining
/// a moved port to the user.
///
/// `listening_by_app` matters: when the bypass is on, *we* hold 11032, so a
/// plain bind probe says "unavailable". Support read that as a broken port for
/// months. `available` now means "usable by the app" (we own it, or it is
/// free), while `bindable` keeps the raw bind result for diagnostics.
pub fn port_report(port: u16, listening_by_app: bool) -> serde_json::Value {
    let ranges = excluded_tcp_ranges();
    let reserved = ranges.iter().find(|range| range.contains(port)).copied();
    let bindable = port_available(port);
    serde_json::json!({
        "port": port,
        "available": listening_by_app || bindable,
        "bindable": bindable,
        "listeningByApp": listening_by_app,
        "excluded": reserved.is_some(),
        "excludedRange": reserved.map(|r| serde_json::json!({ "start": r.start, "end": r.end })),
        "excludedRanges": ranges.iter().map(|r| serde_json::json!({ "start": r.start, "end": r.end })).collect::<Vec<_>>(),
    })
}

/// Release Hyper-V/WSL port reservations by restarting the `winnat` service.
///
/// Requires elevation; the caller surfaces the error verbatim so the UI can
/// tell the user to run the app as administrator once. On success Windows
/// re-creates the reservations later, so this is a repair action, not a
/// permanent setting.
pub fn repair_winnat() -> Result<String, String> {
    #[cfg(windows)]
    {
        let mut log = String::new();
        for args in [["stop", "winnat"], ["start", "winnat"]] {
            let output = hidden_command("net")
                .args(args)
                .output()
                .map_err(|e| format!("net {} failed to start: {}", args[0], e))?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            log.push_str(stdout.trim());
            log.push('\n');
            if !output.status.success() {
                log.push_str(stderr.trim());
                return Err(format!(
                    "Windows refused to {} the winnat service (elevation required). {}",
                    args[0],
                    log.trim()
                ));
            }
        }
        Ok(log.trim().to_string())
    }
    #[cfg(not(windows))]
    {
        Err("winnat repair is only required on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_netsh_style_rows() {
        let output = "\nProtocol tcp Port Exclusion Ranges\n\nStart Port    End Port\n----------    --------\n     11025       11025\n     11030       11129\n";
        let ranges = parse_excluded_ranges(output);
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0], PortRange { start: 11025, end: 11025 });
        assert!(ranges[1].contains(11032));
        assert!(!ranges[1].contains(12000));
    }

    #[test]
    fn ignores_header_and_garbage() {
        let output = "Start Port    End Port\n----------    --------\nnot a range\n42\n";
        assert!(parse_excluded_ranges(output).is_empty());
    }

    #[test]
    fn picks_a_free_port_when_preferred_is_taken() {
        // Hold a port open for the duration of the test.
        let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let picked = pick_port(port, &[]);
        assert_ne!(picked, port);
        assert!(port_available(picked));
    }

    #[test]
    fn respects_the_avoid_list() {
        let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let picked = pick_port(port, &[port.saturating_add(1)]);
        assert!(picked > port + 1);
    }

    #[test]
    fn skips_a_whole_reserved_block() {
        // Simulate the ~100-port winnat reservation that contains 11032.
        let base = 61000u16;
        let avoid: Vec<u16> = (0..100).map(|i| base + i).collect();
        let picked = pick_port(base, &avoid);
        assert!(!avoid.contains(&picked), "picked a reserved port: {picked}");
        assert!(picked >= base + 100);
    }
}

//! Privilege posture of the current process. The GUI stays unprivileged;
//! these helpers drive the "Tunnel needs admin" affordance and let the
//! controller decide whether a helper can be spawned directly (app already
//! running as root) or needs the system administrator prompt (pkexec).

/// Linux capability bit for CAP_NET_ADMIN (create TUN, change routes, SO_MARK).
pub const CAP_NET_ADMIN_BIT: u32 = 1 << 12;

/// Parse the effective capability mask from `/proc/self/status` text.
pub fn parse_cap_eff(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|rest| u64::from_str_radix(rest.trim(), 16).ok())
}

/// Effective UID from the `Uid:` line (real, effective, saved, fs uid).
pub fn parse_euid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u32>().ok())
}

#[cfg(target_os = "linux")]
fn proc_status() -> Option<String> {
    std::fs::read_to_string("/proc/self/status").ok()
}

#[cfg(not(target_os = "linux"))]
fn proc_status() -> Option<String> {
    None
}

pub fn is_elevated() -> bool {
    match proc_status().and_then(|s| parse_euid(&s)) {
        Some(uid) => uid == 0,
        None => false,
    }
}

pub fn cap_net_admin() -> bool {
    match proc_status().and_then(|s| parse_cap_eff(&s)) {
        Some(caps) => caps & (CAP_NET_ADMIN_BIT as u64) != 0,
        None => false,
    }
}

pub fn tun_supported() -> bool {
    cfg!(target_os = "linux")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cap_eff_and_euid() {
        let status = "Name:\thaiobypass\nUid:\t1000\t1000\t1000\t1000\nCapEff:\t0000000000001000\n";
        assert_eq!(parse_euid(status), Some(1000));
        assert_eq!(parse_cap_eff(status), Some(0x1000));
    }

    #[test]
    fn missing_lines_yield_none() {
        assert_eq!(parse_cap_eff("Name: x\n"), None);
        assert_eq!(parse_euid("Name: x\n"), None);
        assert_eq!(parse_cap_eff("CapEff:\tnothex\n"), None);
    }
}

//! Platform routing backends for TUN mode.
//!
//! Each backend owns the platform-specific pieces of a TUN session: the
//! device address, the default-route takeover, the exception route for the
//! gate server, DNS capture and the saved state needed to undo all of it.
//! The engine in `tun::mod` and the helper/controller are platform neutral
//! apart from the pieces they gate on `target_os`.
//!
//! See `docs/TUN-PLATFORMS.md` for the per-OS mapping and the staged plan.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
pub use windows::*;

/// Targets outside the three supported desktop OSes keep compiling with a
/// backend that refuses to start, so the crate still builds on exotic hosts.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported {
    use std::net::Ipv4Addr;

    pub const TUN_NAME: &str = "haio0";
    pub const TUN_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 1);
    pub const TUN_DEVICE_ADDR: Ipv4Addr = Ipv4Addr::new(10, 231, 231, 2);
    pub const TUN_NETMASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 252);

    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    pub struct SavedRoutes;

    pub fn resolv_conf_server() -> Option<Ipv4Addr> {
        None
    }
    pub fn apply(_tun_name: &str, _gate_ip: Option<Ipv4Addr>) -> Result<SavedRoutes, String> {
        Err("tunnel mode is not supported on this platform".into())
    }
    pub fn refresh_gate_ip(_saved: &mut SavedRoutes, _gate_ip: Ipv4Addr) -> Result<(), String> {
        Err("tunnel mode is not supported on this platform".into())
    }
    pub fn restore(_saved: &SavedRoutes) -> Result<(), String> {
        Ok(())
    }
    pub fn cleanup_stale() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub use unsupported::*;

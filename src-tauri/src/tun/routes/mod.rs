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

#[cfg(target_os = "linux")]
pub use linux::*;

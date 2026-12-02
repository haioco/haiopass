//! Minimal device module for the headless build.
//!
//! The desktop `device` module also owns OS-keyring enrollment. A server does
//! not enroll interactively — it uses a pasted access key — so only the
//! in-memory TLS identity registry is needed here. `identity.rs` is compiled
//! directly from the desktop source so both builds share the same material
//! handling. No keyring, no Secret Service / DBus dependency.

#[path = "../../src-tauri/src/device/identity.rs"]
pub mod identity;

pub use identity::{DeviceCertificate, DeviceMaterial};

/// Redacted, stable error type expected by `identity.rs`. No enrollment
/// constructors are needed in the headless build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceError {
    pub code: &'static str,
    pub message: String,
}

impl DeviceError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn identity_missing() -> Self {
        Self::new(
            "device_identity_missing",
            "شناسه دستگاه معتبر نیست. دستگاه را دوباره ثبت کنید.",
        )
    }

    pub fn certificate_invalid() -> Self {
        Self::new(
            "device_certificate_invalid",
            "گواهی دستگاه معتبر نیست.",
        )
    }
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DeviceError {}

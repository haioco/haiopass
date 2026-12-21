pub mod access_url;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::fs;

const CONFIG_DIR: &str = ".haiobypass";
const CONFIG_FILE: &str = "state.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateConfig {
    pub password: String,
    pub server: String,
    pub port: u16,
    pub sni: String,
    /// Device identity whose certificate/key must be presented during the TLS
    /// handshake (HaioGate device-lock credentials). The key material itself
    /// never lives here or in `state.json`; only this opaque id does.
    #[serde(default)]
    pub device_identity_id: Option<String>,
}

/// Where the currently applied VPN config came from.
///
/// `Manual` covers a pasted `haio://` / `trojan://` access key (including the
/// guest path). `Haiogate` means the config was applied from a HaioGate account
/// and `haiogate_account_id` identifies it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConfigSource {
    #[default]
    Manual,
    Haiogate,
}

/// How a saved app is started. `Path` is an executable (including a
/// `.AppImage`); `Flatpak`/`Snap` store the sandboxed app id/name because the
/// inner executable cannot be launched from the host.
/// How traffic reaches the tunnel. `Proxy` is the classic loopback
/// HTTP/SOCKS listeners plus the (consented) OS-proxy takeover. `Tun` puts a
/// TUN device in front of the whole system — every app is routed without
/// per-app proxy settings — at the cost of elevated privileges and, for now,
/// Linux-only support (see `tun` module).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionMode {
    #[default]
    Proxy,
    Tun,
}

impl ConnectionMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "proxy" => Some(Self::Proxy),
            "tun" | "tunnel" => Some(Self::Tun),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Proxy => "proxy",
            Self::Tun => "tun",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, Hash)]
#[serde(rename_all = "lowercase")]
pub enum PerAppKind {
    #[default]
    Path,
    Flatpak,
    Snap,
}

/// A user-saved application that can be launched through the tunnel with one
/// click. Phase 1 is driver-free: the child process gets proxy env vars and,
/// for Chromium/Electron apps, Chromium's `--proxy-server` flags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PerAppEntry {
    pub id: String,
    pub name: String,
    /// Executable path for `path`, Flatpak app id for `flatpak`, snap name for
    /// `snap`.
    pub path: String,
    #[serde(default)]
    pub kind: PerAppKind,
    /// `None` = auto-detect; `Some(false)`/`Some(true)` force the decision.
    #[serde(default)]
    pub chromium: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_socks_port")]
    pub proxy_port: u16,
    #[serde(default = "default_http_port")]
    pub http_proxy_port: u16,
    // Legacy on-disk keys are accepted so an upgrade never loses a user's key.
    #[serde(default, alias = "trojanUrl")]
    pub access_url: String,
    #[serde(default, alias = "trojanConfig")]
    pub gate_config: Option<GateConfig>,
    #[serde(default)]
    pub cached_domains: Vec<String>,
    /// User-managed exclusions. These always route DIRECT, even when the
    /// host also appears in `cached_domains`.
    #[serde(default)]
    pub bypass_domains: Vec<String>,
    #[serde(default)]
    pub last_fetch: Option<i64>,
    #[serde(default)]
    pub using_fallback: bool,
    #[serde(default)]
    pub using_cache: bool,
    #[serde(default)]
    pub last_fetch_error: Option<String>,
    #[serde(default)]
    pub enabled_presets: Vec<String>,
    #[serde(default)]
    pub block_quic: bool,
    /// Gaming/UDP mode: longer SOCKS5 UDP association lifetime and a larger
    /// association pool. Games keep a UDP flow idle between rounds, and the
    /// default 5-minute close looks like a random disconnect.
    #[serde(default)]
    pub gaming_mode: bool,
    #[serde(default)]
    pub proxy_consent: bool,
    #[serde(default = "default_autostart")]
    pub autostart: bool,
    #[serde(default = "default_minimize_to_tray")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub last_update_at: Option<i64>,
    /// Manual paste vs HaioGate-applied config. Defaults preserve existing
    /// `state.json` files.
    #[serde(default)]
    pub config_source: ConfigSource,
    /// HaioGate account id when `config_source == haiogate`.
    #[serde(default)]
    pub haiogate_account_id: Option<String>,
    /// Public half of the enrolled device identity: certificate PEM, CA chain,
    /// fingerprint, ids and expiry. The private key is in the OS keyring; it is
    /// never serialized into this file.
    #[serde(default)]
    pub device_certificate: Option<crate::device::DeviceCertificate>,
    /// One-time migrations applied to the direct list. `2` removed the Google
    /// identity domains that broke Gemini/Flow sign-in.
    #[serde(default)]
    pub preset_revision: u32,
    /// Saved apps for the per-app routing card. Missing on old `state.json`
    /// files, hence `serde(default)`.
    #[serde(default)]
    pub per_app_apps: Vec<PerAppEntry>,
    /// Proxy listeners (default) vs TUN device. Missing on old
    /// `state.json` files, hence `serde(default)` (`proxy`).
    #[serde(default)]
    pub connection_mode: ConnectionMode,
}

fn default_enabled() -> bool { false }
fn default_socks_port() -> u16 { 11031 }
fn default_http_port() -> u16 { 11032 }
fn default_autostart() -> bool { false }
fn default_minimize_to_tray() -> bool { true }

impl Default for State {
    fn default() -> Self {
        Self {
            enabled: false,
            proxy_port: 11031,
            http_proxy_port: 11032,
            access_url: String::new(),
            gate_config: None,
            cached_domains: Vec::new(),
            bypass_domains: Vec::new(),
            last_fetch: None,
            using_fallback: false,
            using_cache: false,
            last_fetch_error: None,
            enabled_presets: Vec::new(),
            block_quic: false,
            gaming_mode: false,
            proxy_consent: false,
            autostart: false,
            minimize_to_tray: true,
            last_update_at: None,
            config_source: ConfigSource::Manual,
            haiogate_account_id: None,
            device_certificate: None,
            preset_revision: 0,
            per_app_apps: Vec::new(),
            connection_mode: ConnectionMode::Proxy,
        }
    }
}

pub struct Store {
    state: State,
    path: PathBuf,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    pub fn new() -> Self {
        Self {
            state: State::default(),
            path: Self::config_dir().join(CONFIG_FILE),
        }
    }

    pub fn config_dir() -> PathBuf {
        // Headless/systemd deployments keep state outside a user's home. The
        // desktop app never sets this env var, so its behaviour is unchanged.
        if let Ok(dir) = std::env::var("HAIO_CONFIG_DIR") {
            return PathBuf::from(dir);
        }
        let base = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join(CONFIG_DIR)
    }

    pub fn load() -> crate::error::Result<Self> {
        let path = Self::config_dir().join(CONFIG_FILE);
        if path.exists() {
            let data = fs::read_to_string(&path)?;
            let mut state: State = serde_json::from_str(&data)?;
            if state.proxy_port == 10808 {
                state.proxy_port = 11031;
            }
            if state.http_proxy_port == 10809 {
                state.http_proxy_port = 11032;
            }
            Ok(Self { state, path })
        } else {
            Ok(Self {
                state: State::default(),
                path,
            })
        }
    }

    pub fn save(&mut self) -> crate::error::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_string_pretty(&self.state)?;
        fs::write(&self.path, data)?;
        // The file holds the VPN access key (and parsing metadata). Keep it
        // owner-only; portal tokens never live here.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn get(&self) -> &State {
        &self.state
    }

    pub fn get_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_app_apps_default_to_empty_and_round_trip() {
        let state: State = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(state.per_app_apps.is_empty());

        let state = State {
            per_app_apps: vec![PerAppEntry {
                id: "a".into(),
                name: "Cursor".into(),
                path: "/tmp/Cursor".into(),
                kind: PerAppKind::Path,
                chromium: None,
            }],
            ..Default::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"perAppApps\""));
        let back: State = serde_json::from_str(&json).unwrap();
        assert_eq!(back.per_app_apps, state.per_app_apps);
    }

    #[test]
    fn legacy_state_defaults_to_manual_source() {
        let state: State = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert_eq!(state.config_source, ConfigSource::Manual);
        assert!(state.haiogate_account_id.is_none());
    }

    #[test]
    fn source_round_trips_as_lowercase_camel_case() {
        let state = State {
            config_source: ConfigSource::Haiogate,
            haiogate_account_id: Some("acc-1".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"configSource\":\"haiogate\""));
        assert!(json.contains("\"haiogateAccountId\":\"acc-1\""));
        let back: State = serde_json::from_str(&json).unwrap();
        assert_eq!(back.config_source, ConfigSource::Haiogate);
    }

    #[test]
    fn default_source_is_manual() {
        assert_eq!(ConfigSource::default(), ConfigSource::Manual);
    }

    #[test]
    fn legacy_state_defaults_to_proxy_mode() {
        let state: State = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert_eq!(state.connection_mode, ConnectionMode::Proxy);
    }

    #[test]
    fn connection_mode_round_trips_as_lowercase() {
        let state = State {
            connection_mode: ConnectionMode::Tun,
            ..Default::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"connectionMode\":\"tun\""));
        let back: State = serde_json::from_str(&json).unwrap();
        assert_eq!(back.connection_mode, ConnectionMode::Tun);
        assert_eq!(ConnectionMode::parse("TUN"), Some(ConnectionMode::Tun));
        assert_eq!(ConnectionMode::parse("nope"), None);
    }

    #[test]
    fn legacy_gate_config_has_no_device_identity() {
        let config: GateConfig = serde_json::from_str(
            r#"{"password":"pw","server":"h","port":443,"sni":"h"}"#,
        )
        .unwrap();
        assert!(config.device_identity_id.is_none());
    }

    #[test]
    fn device_certificate_defaults_to_none_for_old_state_files() {
        let state: State = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(state.device_certificate.is_none());
    }

    #[test]
    fn device_certificate_serializes_public_material_only() {
        let state = State {
            device_certificate: Some(crate::device::DeviceCertificate {
                identity_id: "p_acc".into(),
                certificate_pem: "-----BEGIN CERTIFICATE-----\nleaf\n-----END CERTIFICATE-----\n".into(),
                ca_chain_pem: "-----BEGIN CERTIFICATE-----\nca\n-----END CERTIFICATE-----\n".into(),
                fingerprint: "a".repeat(64),
                ..Default::default()
            }),
            ..Default::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"deviceCertificate\""));
        assert!(json.contains("\"certificatePem\""));
        // The private key must never appear in state.json, not even as a field.
        assert!(!json.contains("privateKey"));
        assert!(!json.contains("PRIVATE KEY"));
    }
}

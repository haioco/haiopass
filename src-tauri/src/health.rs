use std::time::Duration;

use serde::Serialize;
use tokio::net::TcpStream;

use crate::config::GateConfig;
use crate::gate::client::AuthProbe;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// A single, honest answer to "is the bypass working?".
///
/// The old UI reduced everything to `tunnelOk`, which was true whenever a TLS
/// handshake succeeded — including for an expired or removed key, because the
/// server falls back to its camouflage site. Tickets described this as
/// «متصل است ولی هیچ سایتی باز نمی‌شود». Every state below names the actual
/// fault so the UI and the support bundle can say it out loud.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    /// Local proxy up, tunnelled request authenticated and completed.
    Connected,
    /// Local proxy up, TLS up, but the server refused the key (expired,
    /// removed, quota exhausted) and answered as its camouflage site.
    AuthRejected,
    /// Local proxy and TLS are up, but this (cheap) cycle did not
    /// authenticate the account. The UI keeps the last known verdict instead
    /// of turning a refused key green between deep checks.
    Verifying,
    /// Server unreachable: DNS, TCP, TLS or the tunnelled request failed.
    ServerUnreachable,
    /// The local listener is not running (crashed port, second instance, ...).
    ProxyDown,
    /// No access key configured.
    NoConfig,
}

pub async fn check_proxy_health(
    http_proxy_port: u16,
    _cached_domains: &[String],
) -> (bool, u16) {
    let addr = format!("127.0.0.1:{}", http_proxy_port);

    let ok = tokio::time::timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect(&addr),
    )
    .await
    .ok()
    .and_then(|r| r.ok())
    .is_some();

    (ok, http_proxy_port)
}

/// Cheap reachability check: TCP + TLS only. Kept for callers that must not
/// spend quota (the 30-second monitor), and for a fast "server is down" hint.
pub async fn check_tunnel_health(config: &GateConfig) -> bool {
    crate::gate::client::probe(config).await
}

/// Shallow health: local listener + TLS reachability. Used by the 30-second
/// monitor; the deep authenticated probe runs on a slower cadence.
pub async fn check_gate_health(
    http_proxy_port: u16,
    gate_config: Option<&GateConfig>,
) -> GateHealthResult {
    let http_probe = check_proxy_health(http_proxy_port, &[]);
    let tunnel_probe = async {
        match gate_config {
            Some(cfg) => check_tunnel_health(cfg).await,
            None => false,
        }
    };
    let ((http_ok, _), tunnel_ok) = tokio::join!(http_probe, tunnel_probe);

    let state = match (http_ok, tunnel_ok, gate_config.is_some()) {
        (_, _, false) => ConnectionState::NoConfig,
        (false, _, _) => ConnectionState::ProxyDown,
        (true, false, _) => ConnectionState::ServerUnreachable,
        // A handshake success is not proof of authentication. Never report
        // `Connected` here: the deep probe is the only authority on that.
        (true, true, _) => ConnectionState::Verifying,
    };

    GateHealthResult {
        http_proxy_ok: http_ok,
        tunnel_ok,
        authenticated: None,
        state,
        all_healthy: state == ConnectionState::Connected,
    }
}

/// Deep health: proves the account can actually pass traffic end to end.
/// Costs one tiny tunnelled request, so call it on user action, on enable and
/// every few minutes — never on the 30-second monitor.
pub async fn check_gate_health_deep(
    http_proxy_port: u16,
    gate_config: Option<&GateConfig>,
) -> GateHealthResult {
    let (http_ok, _) = check_proxy_health(http_proxy_port, &[]).await;

    let Some(cfg) = gate_config else {
        return GateHealthResult {
            http_proxy_ok: http_ok,
            tunnel_ok: false,
            authenticated: None,
            state: ConnectionState::NoConfig,
            all_healthy: false,
        };
    };

    let mut probe = crate::gate::client::probe_auth(cfg).await;
    // A single dropped probe used to mark the whole session unreachable while
    // real traffic was flowing (ticket 18629201: alarm at 1.14 GB of usage).
    // One transport-level failure is not a verdict; retry once before
    // reporting ServerUnreachable. A refusal is a definitive answer, no retry.
    if probe == AuthProbe::Unreachable {
        tokio::time::sleep(Duration::from_millis(700)).await;
        probe = crate::gate::client::probe_auth(cfg).await;
    }
    let (tunnel_ok, authenticated, state) = match probe {
        AuthProbe::Ok => (true, Some(true), ConnectionState::Connected),
        AuthProbe::Rejected => (true, Some(false), ConnectionState::AuthRejected),
        AuthProbe::Unreachable => (false, None, ConnectionState::ServerUnreachable),
    };
    let state = if !http_ok { ConnectionState::ProxyDown } else { state };

    GateHealthResult {
        http_proxy_ok: http_ok,
        tunnel_ok,
        authenticated,
        state,
        all_healthy: state == ConnectionState::Connected,
    }
}

pub struct GateHealthResult {
    pub http_proxy_ok: bool,
    pub tunnel_ok: bool,
    /// `Some(false)` means the server refused the key; `None` means the probe
    /// could not reach that decision.
    pub authenticated: Option<bool>,
    pub state: ConnectionState,
    pub all_healthy: bool,
}

impl GateHealthResult {
    /// True only for states that are proven broken. `Verifying` is unknown,
    /// not a failure — otherwise the 30-second monitor would raise alarms
    /// (and reset the failure counter) between deep probes.
    pub fn is_failure(&self) -> bool {
        !matches!(
            self.state,
            ConnectionState::Connected | ConnectionState::Verifying
        )
    }

    /// Human-readable Persian explanation for the UI and support bundles.
    pub fn message(&self) -> &'static str {
        match self.state {
            ConnectionState::Connected => "اتصال از تونل عبور می‌کند",
            ConnectionState::Verifying => "در حال بررسی وضعیت حساب…",
            ConnectionState::AuthRejected => {
                "کلید پذیرفته نشد: منقضی شده، حذف شده یا حجم تمام شده است"
            }
            ConnectionState::ServerUnreachable => {
                "به سرور تونل نمی‌رسیم؛ اتصال اینترنت یا مسیر بین‌الملل را بررسی کنید"
            }
            ConnectionState::ProxyDown => "پروکسی محلی بالا نیست؛ پورت اشغال شده است",
            ConnectionState::NoConfig => "کلید اتصال تنظیم نشده است",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(state: ConnectionState) -> GateHealthResult {
        GateHealthResult {
            http_proxy_ok: true,
            tunnel_ok: true,
            authenticated: None,
            state,
            all_healthy: state == ConnectionState::Connected,
        }
    }

    #[test]
    fn verifying_is_unknown_not_broken() {
        assert!(!result(ConnectionState::Verifying).is_failure());
        assert!(!result(ConnectionState::Connected).is_failure());
        assert!(result(ConnectionState::AuthRejected).is_failure());
        assert!(result(ConnectionState::ProxyDown).is_failure());
        assert!(result(ConnectionState::ServerUnreachable).is_failure());
        assert!(result(ConnectionState::NoConfig).is_failure());
    }
}

use crate::config;
use crate::domains;
use crate::proxy;
use crate::AppState;
use tauri::Emitter;
use tauri::Manager;

#[tauri::command]
pub async fn enable_proxy(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let state = app_handle.state::<std::sync::Arc<AppState>>();
    let (configured_http_port, configured_socks_port) = {
        let config = state.config.read().await;
        (config.get().http_proxy_port, config.get().proxy_port)
    };
    let presets = {
        let config = state.config.read().await;
        config.get().enabled_presets.clone()
    };
    let (cached, bypass_domains, proxy_consent, block_quic, last_fetch, connection_mode) = {
        let config = state.config.read().await;
        let s = config.get();
        (
            s.cached_domains.clone(),
            s.bypass_domains.clone(),
            s.proxy_consent,
            s.block_quic,
            s.last_fetch,
            s.connection_mode,
        )
    };
    let tun_mode = matches!(connection_mode, config::ConnectionMode::Tun);

    // Port self-healing: a lingering instance, Hyper-V/WSL reservation or a
    // third-party tool holding 11032 must not kill the session. Only pick a
    // new port when *we* are not already listening on the configured one.
    let mut http_port = configured_http_port;
    let mut socks_port = configured_socks_port;
    if state.proxy.read().await.is_none() {
        let picked_http = crate::netfix::pick_port(configured_http_port, &[]);
        let picked_socks = crate::netfix::pick_port(configured_socks_port, &[picked_http]);
        if picked_http != configured_http_port || picked_socks != configured_socks_port {
            http_port = picked_http;
            socks_port = picked_socks;
            {
                let mut config = state.config.write().await;
                config.get_mut().http_proxy_port = http_port;
                config.get_mut().proxy_port = socks_port;
                let _ = config.save();
            }
            tracing::warn!(
                "Local ports moved: HTTP {} -> {}, SOCKS {} -> {}",
                configured_http_port,
                http_port,
                configured_socks_port,
                socks_port
            );
            let report = crate::netfix::port_report(http_port, false);
            let _ = app_handle.emit(
                "port:changed",
                serde_json::json!({
                    "previousHttpPort": configured_http_port,
                    "httpPort": http_port,
                    "previousSocksPort": configured_socks_port,
                    "socksPort": socks_port,
                    "diagnostics": report,
                }),
            );
        }
    }

    // 1. Determine domains: fresh fetch → cache → hardcoded fallback.
    //
    // Fresh installs used to start the proxy with only the ~60 hardcoded
    // domains and fetch the real list in the background *after* the user
    // toggled on. For the first minute most sites fell through as DIRECT and
    // failed — the classic «وصل است ولی هیچ سایتی باز نمی‌شود» report. Wait
    // briefly for the real list instead, and fall back only if that fails.
    let now_ts = chrono::Utc::now().timestamp();
    let list_stale = last_fetch.is_none_or(|ts| now_ts.saturating_sub(ts) > 24 * 60 * 60);
    let mut domains = cached;
    let mut fetched_now = false;
    let mut prefetch_error: Option<String> = None;
    if domains.is_empty() || list_stale {
        match tokio::time::timeout(
            std::time::Duration::from_secs(6),
            domains::fetcher::fetch_domains(),
        )
        .await
        {
            Ok(Ok(list)) if !list.is_empty() => {
                tracing::info!("Domain prefetch on enable: {} entries", list.len());
                domains = list;
                fetched_now = true;
            }
            Ok(Ok(_)) => prefetch_error = Some("empty domain list".into()),
            Ok(Err(e)) => {
                tracing::warn!("Domain prefetch failed: {}", e);
                prefetch_error = Some(e);
            }
            Err(_) => {
                tracing::warn!("Domain prefetch timed out; using cache/fallback");
                prefetch_error = Some("prefetch timed out".into());
            }
        }
    }
    let using_fallback = domains.is_empty();
    if using_fallback {
        domains = domains::fallback::FALLBACK_DOMAINS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
    }

    // 2. Activate the in-process tunnel — no binary to extract, no port to
    //    wait for. New proxied connections read this config as they dial.
    {
        let tc = {
            let config = state.config.read().await;
            config.get().gate_config.clone()
        };
        if let Some(tc) = tc {
            let gate = state.tunnel.read().await;
            gate.set(tc).await;
        }
    }

    // Emit tunnel status
    {
        let gate = state.tunnel.read().await;
        let running = gate.is_connected().await;
        crate::app::events::emit_tunnel_status(&app_handle, running).await;
    }

    // 3. Start the local HTTP proxy
    {
        let mut proxy = state.proxy.write().await;
        if proxy.is_none() {
            let router = proxy::router::DomainRouter::new(domains.clone(), bypass_domains.clone());
            let shared_config = state.tunnel.read().await.shared_config();
            let server = proxy::server::ProxyServer::new(http_port, router, shared_config);
            *proxy = Some(server);
        }
        if let Some(s) = proxy.as_mut() {
            s.set_domains(domains.clone()).await;
            s.set_bypass_domains(bypass_domains.clone()).await;
            s.start().await.map_err(|e| e.to_string())?;
        }
    }

    // 3b. Start the loopback SOCKS5 listener. Browsers use the PAC above, but
    // PAC/system proxy settings cannot carry UDP; applications that speak
    // SOCKS5 use this endpoint for both TCP and UDP.
    let gaming_mode = { state.config.read().await.get().gaming_mode };
    {
        proxy::socks5::set_gaming_mode(gaming_mode);
        let mut socks5 = state.socks5.write().await;
        if socks5.is_none() {
            let shared_config = state.tunnel.read().await.shared_config();
            *socks5 = Some(proxy::socks5::Socks5Server::new(socks_port, shared_config));
        }
        if let Some(s) = socks5.as_mut() {
            s.start().await.map_err(|e| e.to_string())?;
        }
    }

    // 3c. TUN mode: routes enter the TUN device instead of the OS proxy.
    //     The loopback listeners above still run (per-app launches use them),
    //     but no OS proxy takeover and no app-preset env files — the whole
    //     system is already routed. On failure roll everything down loudly,
    //     exactly like an OS-proxy takeover failure.
    if tun_mode && !state.tun.is_active() {
        let (gate_config, gate_hint) = {
            let config = state.config.read().await;
            let s = config.get();
            (
                s.gate_config.clone(),
                s.gate_config.as_ref().map(|g| g.server.clone()),
            )
        };
        // A TUN with no server credentials routes the whole machine into a
        // tunnel that cannot dial anything: every app flow fails and the app
        // retries in a tight loop (seen in the field as a flood of "Tunnel is
        // not connected" lines). Refuse up front instead. Proxy mode may stay
        // up without credentials because it only fails per request.
        if gate_config.is_none() {
            let _ = disable_inner(&app_handle, state.inner()).await;
            return Err(tun_failure(
                "Tunnel server credentials are not set — connect to a server first",
            ));
        }
        let params = crate::tun::controller::TunStartParams {
            gate: gate_config,
            server_hint: gate_hint,
            domains: domains.clone(),
            bypass_domains: bypass_domains.clone(),
            gaming_mode,
        };
        if let Err(e) = state.tun.start(params).await {
            tracing::error!("TUN mode start failed, rolling back: {}", e);
            let _ = disable_inner(&app_handle, state.inner()).await;
            return Err(tun_failure(e));
        }
    }

    // 4. Apply OS proxy — only with the user's explicit one-time consent.
    //    The PAC/registry takeover is the system-intrusive part of the
    //    feature; without consent we stay a plain local proxy and ask the
    //    UI to explain what enabling the takeover would do.
    if proxy_consent && !tun_mode {
        let applied = {
            let mut os_proxy = state.os_proxy.write().await;
            match os_proxy.backup().await {
                Ok(()) => os_proxy.apply(format!("127.0.0.1:{}", http_port)).await,
                Err(e) => Err(e),
            }
        };
        if let Err(e) = applied {
            // The tunnel and both local listeners are already up at this
            // point. Leaving them running while the system proxy is not in
            // place is what produced the «وصل است ولی هیچ سایتی باز
            // نمی‌شود» tickets on macOS: the badge said connected, the
            // traffic never left. Tear everything down and fail loudly.
            tracing::error!("OS proxy takeover failed, rolling back: {}", e);
            let _ = disable_inner(&app_handle, state.inner()).await;
            return Err(os_proxy_failure(&e));
        }
    } else if !tun_mode {
        let _ = app_handle.emit(
            "consent:os-proxy",
            serde_json::json!({
                "httpPort": http_port,
            }),
        );
    }

    // QUIC (UDP 443) block: an elevated firewall change, applied only when
    // the user explicitly opted in via settings — never implicitly.
    if block_quic {
        let mut os_proxy = state.os_proxy.write().await;
        os_proxy.block_quic();
    }

    // 5. Apply app proxy presets (skipped in TUN mode: env files would
    //    double-proxy traffic the TUN already routes)
    if !tun_mode {
        let mut app_proxy = state.app_proxy.write().await;
        let proxy_addr = format!("127.0.0.1:{}", http_port);
        app_proxy
            .apply_all(&presets, &proxy_addr)
            .await
            .map_err(|e| e.to_string())?;
    }

    // 6. Write sentinel file
    write_sentinel().map_err(|e| e.to_string())?;

    // 7. Update state
    {
        let mut config = state.config.write().await;
        config.get_mut().enabled = true;
        config.get_mut().cached_domains = domains.clone();
        if fetched_now {
            config.get_mut().last_fetch = Some(chrono::Utc::now().timestamp());
            config.get_mut().using_fallback = false;
            config.get_mut().using_cache = false;
            config.get_mut().last_fetch_error = None;
        } else if let Some(err) = prefetch_error {
            config.get_mut().last_fetch_error = Some(err);
            config.get_mut().using_fallback = using_fallback;
            config.get_mut().using_cache = !using_fallback;
        }
        config.save().map_err(|e| e.to_string())?;
    }

    // 8. Start 60-min refresh interval. Re-enabling without a full disable
    //    (double toggle) must not detach the previous task: dropping a
    //    JoinHandle does not stop it, so abort explicitly before replacing.
    let arc_state: std::sync::Arc<AppState> = state.inner().clone();
    {
        let mut interval_handle = state.interval_handle.write().await;
        if let Some(handle) = interval_handle.take() {
            handle.abort();
        }
        *interval_handle = Some(start_refresh_interval(
            arc_state.clone(),
            app_handle.clone(),
        ));
    }

    // 9. Start health monitor (every 30s), same single-owner rule.
    {
        let mut health_handle = state.health_handle.write().await;
        if let Some(handle) = health_handle.take() {
            handle.abort();
        }
        *health_handle = Some(start_health_monitor(arc_state.clone(), app_handle.clone()));
    }

    // 10. Refresh the remote domain list in the background, unless we just
    //     fetched a fresh one during enable.
    if !fetched_now {
        tauri::async_runtime::spawn(refresh_domains_inner(
            state.inner().clone(),
            app_handle.clone(),
        ));
    }

    // 11. Emit status
    let _ = app_handle.emit("status:update", serde_json::json!({"enabled": true}));
    crate::tray::update_status(&app_handle, true);

    Ok(serde_json::json!({ "success": true }))
}

/// Machine-readable prefix for "the system proxy could not be applied".
/// The UI keys off it to show a localized, actionable message instead of
/// the raw OS error.
pub const OS_PROXY_FAILURE_CODE: &str = "os_proxy_not_applied";

fn os_proxy_failure(e: impl std::fmt::Display) -> String {
    format!("{}: {}", OS_PROXY_FAILURE_CODE, e)
}

/// Machine-readable prefix for "TUN mode could not be applied" — same
/// contract as `OS_PROXY_FAILURE_CODE`: the UI shows a localized message
/// (with an admin/root hint when the detail mentions privileges).
pub const TUN_FAILURE_CODE: &str = "tun_not_applied";

fn tun_failure(e: impl std::fmt::Display) -> String {
    format!("{}: {}", TUN_FAILURE_CODE, e)
}

#[tauri::command]
pub async fn disable_proxy(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let state = app_handle.state::<std::sync::Arc<AppState>>().inner().clone();
    disable_inner(&app_handle, &state).await
}

/// The body of `disable_proxy`, also used by `enable_proxy` as a rollback when
/// the OS proxy takeover fails after the tunnel and listeners already started.
async fn disable_inner(
    app_handle: &tauri::AppHandle,
    state: &std::sync::Arc<AppState>,
) -> Result<serde_json::Value, String> {
    // Mark disabled FIRST so health-monitor / watchdog see enabled==false
    // and do not restart the VPN right after we stop it.
    {
        let mut config = state.config.write().await;
        config.get_mut().enabled = false;
        let _ = config.save();
    }
    let _ = app_handle.emit("status:update", serde_json::json!({"enabled": false}));

    // Stop the background interval
    {
        let mut interval_handle = state.interval_handle.write().await;
        if let Some(handle) = interval_handle.take() {
            handle.abort();
        }
    }

    // Stop the health monitor
    {
        let mut health_handle = state.health_handle.write().await;
        if let Some(handle) = health_handle.take() {
            handle.abort();
        }
    }

    // Stop TUN mode FIRST: restoring the original routes must happen while
    // the gate config is still live (engine-owned sockets may still be
    // draining) and before anything else takes the machine's networking
    // down. Best-effort — a restore hiccup must not block teardown.
    if let Err(e) = state.tun.stop().await {
        tracing::warn!("TUN stop/restore failed (continuing teardown): {}", e);
    }

    // Stop the local proxy
    {
        let mut proxy = state.proxy.write().await;
        if let Some(s) = proxy.as_mut() {
            s.stop().await.map_err(|e| e.to_string())?;
        }
        *proxy = None;
    }

    // Stop the SOCKS5 (TCP+UDP) listener
    {
        let mut socks5 = state.socks5.write().await;
        if let Some(s) = socks5.as_mut() {
            s.stop().await.map_err(|e| e.to_string())?;
        }
        *socks5 = None;
    }

    // Clear OS proxy
    {
        let mut os_proxy = state.os_proxy.write().await;
        os_proxy.clear().await.map_err(|e| e.to_string())?;
    }

    // Clear app proxy presets
    {
        let mut app_proxy = state.app_proxy.write().await;
        app_proxy.clear_all().await.map_err(|e| e.to_string())?;
    }

    // Deactivate the in-process tunnel
    {
        let gate = state.tunnel.read().await;
        gate.clear().await;
    }
    crate::app::events::emit_tunnel_status(app_handle, false).await;

    // Remove sentinel
    remove_sentinel();

    // Update state
    {
        let mut config = state.config.write().await;
        config.get_mut().enabled = false;
        config.save().map_err(|e| e.to_string())?;
    }

    let _ = app_handle.emit("status:update", serde_json::json!({"enabled": false}));
    crate::tray::update_status(app_handle, false);

    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn get_status(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    // Whether the PAC/registry/gsettings takeover is actually in place. The UI
    // must not report «Connected» when this is false while the user is enabled.
    let os_proxy_applied = state.os_proxy.read().await.is_applied();
    let tun_status = state.tun.status();
    let is_elevated = crate::tun::readiness::is_elevated();
    let cap_net_admin = crate::tun::readiness::cap_net_admin();
    let tun_supported = crate::tun::readiness::tun_supported();
    let tun_ready = tun_supported && (tun_status.connected || is_elevated);
    let config = state.config.read().await;
    let s = config.get();
    Ok(serde_json::json!({
        "enabled": s.enabled,
        "osProxyApplied": os_proxy_applied,
        "connectionMode": s.connection_mode.as_str(),
        "tunActive": tun_status.active,
        "tunHelper": tun_status.connected,
        "tunReady": tun_ready,
        "tunSupported": tun_supported,
        "isElevated": is_elevated,
        "capNetAdmin": cap_net_admin,
        "tunError": tun_status.last_error,
        "domainCount": s.cached_domains.len(),
        "bypassCount": s.bypass_domains.len(),
        "proxyPort": s.proxy_port,
        "httpProxyPort": s.http_proxy_port,
        "lastFetch": s.last_fetch,
        "usingFallback": s.using_fallback,
        "usingCache": s.using_cache,
        "lastFetchError": s.last_fetch_error,
        "enabledPresets": s.enabled_presets,
        "blockQuic": s.block_quic,
        "gamingMode": s.gaming_mode,
        "proxyConsent": s.proxy_consent,
        "autostart": s.autostart,
        "domainSourceUrl": crate::domains::fallback::DOMAINS_URLS[0],
        "version": app_handle.package_info().version.to_string(),
        "lastUpdateAt": s.last_update_at,
        "configSource": s.config_source,
        "haiogateAccountId": s.haiogate_account_id,
        "deviceIdentity": s.device_certificate.as_ref().map(|cert| serde_json::json!({
            "identityId": cert.identity_id,
            "accountId": cert.account_id,
            "memberId": cert.member_id,
            "fingerprintPrefix": cert.fingerprint_prefix(),
            "certExpiresAt": cert.cert_expires_at,
            "deviceName": cert.device_name,
            "platform": cert.platform,
            "keyringPersistent": state.device.is_persistent(),
        })),
    }))
}

/// Traffic carried by this session (bytes sent to / received from the
/// destination), summed across the HTTP proxy, SOCKS5 and TUN relays. The UI
/// polls it once a second and derives the current bandwidth from the deltas.
#[tauri::command]
pub async fn get_traffic_stats(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let (sent, recv) = crate::traffic::snapshot();
    let enabled = state.config.read().await.get().enabled;
    Ok(serde_json::json!({
        "sentBytes": sent,
        "recvBytes": recv,
        "enabled": enabled,
    }))
}

#[tauri::command]
pub async fn test_connection(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let (http_port, gate_config) = {
        let config = state.config.read().await;
        let state = config.get();
        (state.http_proxy_port, state.gate_config.clone())
    };

    // Check the tunnel end to end as well as the local port. Checking only the
    // local port reported "connected" even when the remote server was
    // unreachable; a TLS-only probe reported "connected" for an expired key.
    let health = crate::health::check_gate_health_deep(http_port, gate_config.as_ref()).await;

    Ok(serde_json::json!({
        "ok": health.all_healthy,
        "port": http_port,
        "httpPort": http_port,
        "httpProxyOk": health.http_proxy_ok,
        "tunnelOk": health.tunnel_ok,
        "authenticated": health.authenticated,
        "state": health.state,
        "message": health.message(),
        "tunneledConnections": crate::gate::client::total_dial_count(),
        "lastActivityEpoch": crate::gate::client::latest_activity_epoch(),
    }))
}

#[tauri::command]
pub async fn network_diagnostics(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let (http_port, socks_port) = {
        let config = state.config.read().await;
        (config.get().http_proxy_port, config.get().proxy_port)
    };
    let http_listening = state.proxy.read().await.is_some();
    let socks_listening = state.socks5.read().await.is_some();
    let recent_failures = {
        let proxy = state.proxy.read().await;
        proxy
            .as_ref()
            .map(|p| p.recent_failures())
            .unwrap_or_default()
    };
    Ok(serde_json::json!({
        "platform": std::env::consts::OS,
        "http": crate::netfix::port_report(http_port, http_listening),
        "socks": crate::netfix::port_report(socks_port, socks_listening),
        "recentFailures": recent_failures,
        "updaterEndpoint": "https://my.haio.ir/downloads/haiopass/latest.json",
    }))
}

/// Explain whether a hostname is routed through the tunnel. Works while the
/// bypass is off (uses the cached list), so support can answer "does this site
/// go through Haio?" without asking the user to toggle anything.
#[tauri::command]
pub async fn check_domain(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    domain: String,
) -> Result<serde_json::Value, String> {
    let input = domain.trim();
    if input.is_empty() {
        return Err("دامنه را وارد کنید".into());
    }
    // Accept `example.com`, `https://example.com/path` and `host:port`.
    let candidate = if input.contains("://") {
        input.to_string()
    } else {
        format!("http://{}", input)
    };
    let parsed = url::Url::parse(&candidate).map_err(|_| "دامنه معتبر نیست".to_string())?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "دامنه معتبر نیست".to_string())?
        .to_ascii_lowercase();

    let (cached, bypass, using_fallback, last_fetch, enabled) = {
        let config = state.config.read().await;
        let s = config.get();
        (
            s.cached_domains.clone(),
            s.bypass_domains.clone(),
            s.using_fallback,
            s.last_fetch,
            s.enabled,
        )
    };
    let domains = if cached.is_empty() {
        domains::fallback::FALLBACK_DOMAINS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    } else {
        cached
    };

    let router = proxy::router::DomainRouter::new(domains.clone(), bypass);
    let explanation = router.explain(&host);
    let proxied = explanation.route == proxy::router::Route::Tunnel;
    let bypassed = !proxied && explanation.matched.is_some();
    let reason = if proxied {
        "matched"
    } else if bypassed {
        "bypassed"
    } else {
        "not_listed"
    };

    Ok(serde_json::json!({
        "domain": host,
        "proxied": proxied,
        "bypassed": bypassed,
        "matchedRule": explanation.matched,
        "reason": reason,
        "totalDomains": domains.len(),
        "usingFallback": using_fallback,
        "lastFetch": last_fetch,
        "enabled": enabled,
    }))
}

/// Release Windows Hyper-V/WSL TCP reservations (10013 class). Requires
/// elevation; the error text is shown verbatim in the UI.
#[tauri::command]
pub async fn repair_winnat() -> Result<serde_json::Value, String> {
    let log = crate::netfix::repair_winnat()?;
    Ok(serde_json::json!({ "success": true, "log": log }))
}

/// One-click support bundle. Contains everything support used to ask for over
/// six messages: versions, ports (including Windows reservations), config
/// shape, domain-list freshness, quota-independent tunnel state and counters.
/// Never contains the access key, tokens, or device private material.
#[tauri::command]
pub async fn collect_diagnostics(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let (
        http_port,
        socks_port,
        enabled,
        gate_config,
        config_source,
        domain_count,
        bypass_count,
        presets,
        preset_revision,
        last_fetch,
        using_fallback,
        haiogate_account_id,
    ) = {
        let config = state.config.read().await;
        let s = config.get();
        (
            s.http_proxy_port,
            s.proxy_port,
            s.enabled,
            s.gate_config.clone(),
            format!("{:?}", s.config_source),
            s.cached_domains.len(),
            s.bypass_domains.len(),
            s.enabled_presets.clone(),
            s.preset_revision,
            s.last_fetch,
            s.using_fallback,
            s.haiogate_account_id.clone(),
        )
    };

    let health = crate::health::check_gate_health_deep(http_port, gate_config.as_ref()).await;

    let http_listening = state.proxy.read().await.is_some();
    let socks_listening = state.socks5.read().await.is_some();
    let recent_failures = {
        let proxy = state.proxy.read().await;
        proxy
            .as_ref()
            .map(|p| p.recent_failures())
            .unwrap_or_default()
    };

    let now = chrono::Local::now();
    let report = serde_json::json!({
        "generatedAt": now.to_rfc3339(),
        "appVersion": app_handle.package_info().version.to_string(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "enabled": enabled,
        // Whether the system-level takeover (PAC/registry/gsettings) is really
        // in place — the macOS "connected but no site opens" reports fail here.
        "osProxyApplied": state.os_proxy.read().await.is_applied(),
        "configSource": config_source,
        "haiogateAccountId": haiogate_account_id,
        "ports": {
            "http": crate::netfix::port_report(http_port, http_listening),
            "socks": crate::netfix::port_report(socks_port, socks_listening),
        },
        "domains": {
            "count": domain_count,
            "bypassCount": bypass_count,
            "usingFallback": using_fallback,
            "lastFetch": last_fetch,
            "presets": presets,
            "presetRevision": preset_revision,
        },
        "connection": {
            "state": health.state,
            "message": health.message(),
            "httpProxyOk": health.http_proxy_ok,
            "tunnelOk": health.tunnel_ok,
            "authenticated": health.authenticated,
            "tunneledConnections": crate::gate::client::total_dial_count(),
            "lastActivityEpoch": crate::gate::client::latest_activity_epoch(),
        },
        // Destinations the proxy could not deliver, newest first. A `direct`
        // entry means the host is not in the tunnel list (or bypassed);
        // `tunnel` means the gate dial failed. This is the evidence support
        // needs to add a missing domain instead of guessing.
        "recentFailures": recent_failures,
        // Server name/port only: the password stays out of the bundle.
        "gate": gate_config.map(|cfg| serde_json::json!({
            "server": cfg.server,
            "port": cfg.port,
            "sni": cfg.sni,
            "deviceIdentity": cfg.device_identity_id.is_some(),
        })),
    });

    let dir = config::Store::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("diagnostics-{}.json", now.format("%Y%m%d-%H%M%S")));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&path, &text).map_err(|e| e.to_string())?;

    Ok(serde_json::json!({
        "path": path.to_string_lossy(),
        "report": text,
    }))
}

#[tauri::command]
pub async fn save_config(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    access_url: String,
) -> Result<serde_json::Value, String> {
    let parsed =
        crate::config::access_url::parse_access_url(&access_url).ok_or("Invalid access key")?;

    // A manually pasted key is never certificate-bound: delete any enrolled
    // device key and its public metadata before installing it.
    crate::portal::commands::clear_local_device_identity(
        &app_handle,
        state.inner(),
        None,
        None,
        false,
    )
    .await;

    let mut config = state.config.write().await;
    config.get_mut().access_url = access_url;
    config.get_mut().gate_config = Some(config::GateConfig {
        password: parsed.password,
        server: parsed.server,
        port: parsed.port,
        sni: parsed.sni,
        device_identity_id: None,
    });
    config.get_mut().device_certificate = None;
    // A manually pasted key always wins over a HaioGate-applied config.
    config.get_mut().config_source = config::ConfigSource::Manual;
    config.get_mut().haiogate_account_id = None;
    config.save().map_err(|e| e.to_string())?;

    // If the tunnel is running, swap in the new credentials immediately.
    let enabled = config.get().enabled;
    let saved = config.get().gate_config.clone();
    drop(config);
    if enabled {
        if let Some(tc) = saved {
            let gate = state.tunnel.read().await;
            gate.set(tc).await;
        }
    }

    Ok(serde_json::json!({
        "success": true,
        "server": state.config.read().await.get().gate_config.as_ref().map(|c| c.server.clone()),
        "port": state.config.read().await.get().gate_config.as_ref().map(|c| c.port),
    }))
}

#[tauri::command]
pub async fn delete_config(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    // Disconnect first so the saved config is not in use by a running proxy
    let enabled = { state.config.read().await.get().enabled };
    if enabled {
        disable_proxy(app_handle.clone()).await?;
    }

    // Deleting the config also deletes the device key + certificate metadata.
    crate::portal::commands::clear_local_device_identity(
        &app_handle,
        state.inner(),
        None,
        None,
        false,
    )
    .await;

    let mut config = state.config.write().await;
    config.get_mut().access_url = String::new();
    config.get_mut().gate_config = None;
    config.get_mut().config_source = config::ConfigSource::Manual;
    config.get_mut().haiogate_account_id = None;
    config.get_mut().device_certificate = None;
    config.save().map_err(|e| e.to_string())?;

    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn get_state(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let config = state.config.read().await;
    serde_json::to_value(config.get()).map_err(|e| e.to_string())
}

// --- Bypass (exclusion) list -------------------------------------------------

#[tauri::command]
pub async fn get_bypass_domains(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let config = state.config.read().await;
    let domains = config.get().bypass_domains.clone();
    Ok(serde_json::json!({
        "domains": domains,
        "count": domains.len(),
    }))
}

#[tauri::command]
pub async fn add_bypass_domain(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    domain: String,
) -> Result<serde_json::Value, String> {
    let normalized = domains::normalize::normalize_domain(&domain)
        .ok_or_else(|| format!("Invalid domain: {}", domain.trim()))?;

    let (list, already_present) = {
        let mut config = state.config.write().await;
        let already_present = {
            let list = &mut config.get_mut().bypass_domains;
            let already_present = list.iter().any(|d| d == &normalized);
            if !already_present {
                list.push(normalized.clone());
                list.sort();
            }
            already_present
        };
        config.save().map_err(|e| e.to_string())?;
        (config.get().bypass_domains.clone(), already_present)
    };

    sync_bypass_routes(state.inner(), &list).await;

    Ok(serde_json::json!({
        "success": true,
        "domain": normalized,
        "alreadyPresent": already_present,
        "domains": list,
    }))
}

#[tauri::command]
pub async fn remove_bypass_domain(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    domain: String,
) -> Result<serde_json::Value, String> {
    let normalized = domains::normalize::normalize_domain(&domain)
        .ok_or_else(|| format!("Invalid domain: {}", domain.trim()))?;

    let list = {
        let mut config = state.config.write().await;
        {
            let list = &mut config.get_mut().bypass_domains;
            list.retain(|d| d != &normalized);
        }
        config.save().map_err(|e| e.to_string())?;
        config.get().bypass_domains.clone()
    };

    sync_bypass_routes(state.inner(), &list).await;

    Ok(serde_json::json!({
        "success": true,
        "domain": normalized,
        "domains": list,
    }))
}

#[tauri::command]
pub async fn set_bypass_domains(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    domains: Vec<String>,
) -> Result<serde_json::Value, String> {
    let mut normalized = Vec::with_capacity(domains.len());
    for entry in domains {
        let entry = domains::normalize::normalize_domain(&entry)
            .ok_or_else(|| format!("Invalid domain: {}", entry.trim()))?;
        if !normalized.contains(&entry) {
            normalized.push(entry);
        }
    }
    normalized.sort();

    {
        let mut config = state.config.write().await;
        config.get_mut().bypass_domains = normalized.clone();
        config.save().map_err(|e| e.to_string())?;
    }

    sync_bypass_routes(state.inner(), &normalized).await;

    Ok(serde_json::json!({
        "success": true,
        "domains": normalized,
        "count": normalized.len(),
    }))
}

/// Activate the in-process tunnel with the saved credentials. Kept as a
/// distinct command (previously installed a child proxy) so the UI's
/// "connect" affordance keeps working; there is nothing to install any more.
#[tauri::command]
pub async fn connect_gate(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let tc = {
        let config = state.config.read().await;
        config.get().gate_config.clone()
    };
    let tc = tc.ok_or("No access key saved. Save a key first.")?;

    {
        let gate = state.tunnel.read().await;
        gate.set(tc).await;
    }
    sync_tun_helper_policy(state.inner()).await;

    let running = {
        let gate = state.tunnel.read().await;
        gate.is_connected().await
    };
    crate::app::events::emit_tunnel_status(&app_handle, running).await;

    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn get_presets(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let config = state.config.read().await;
    let enabled = config.get().enabled_presets.clone();
    drop(config);

    let app_proxy = state.app_proxy.read().await;
    let available = app_proxy.detect_available().await;

    Ok(serde_json::json!({
        "enabled": enabled,
        "available": available,
    }))
}

#[tauri::command]
pub async fn toggle_preset(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    name: String,
    on: bool,
) -> Result<serde_json::Value, String> {
    let mut config = state.config.write().await;
    if on {
        if !config.get().enabled_presets.contains(&name) {
            config.get_mut().enabled_presets.push(name);
        }
    } else {
        config.get_mut().enabled_presets.retain(|p| p != &name);
    }
    config.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

/// One-time consent for the OS-level proxy takeover (PAC URL / registry /
/// gsettings / networksetup). Granting it while the bypass is active
/// applies the takeover immediately, so the user sees the effect at once.
#[tauri::command]
pub async fn set_proxy_consent(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    consent: bool,
) -> Result<serde_json::Value, String> {
    let (enabled, tun_mode) = {
        let mut config = state.config.write().await;
        config.get_mut().proxy_consent = consent;
        let _ = config.save();
        (
            config.get().enabled,
            matches!(config.get().connection_mode, config::ConnectionMode::Tun),
        )
    };

    // TUN mode needs no OS proxy takeover; granting consent there is a
    // no-op (persisted only) rather than a registry/gsettings change.
    if consent && enabled && !tun_mode {
        let http_port = {
            let config = state.config.read().await;
            config.get().http_proxy_port
        };
        let mut os_proxy = state.os_proxy.write().await;
        os_proxy.backup().await.map_err(|e| e.to_string())?;
        os_proxy
            .apply(format!("127.0.0.1:{}", http_port))
            .await
            .map_err(os_proxy_failure)?;
    } else if !consent {
        // Revoking consent also undoes a live takeover.
        let mut os_proxy = state.os_proxy.write().await;
        os_proxy.clear().await.map_err(|e| e.to_string())?;
    }

    let _ = app_handle.emit(
        "status:update",
        serde_json::json!({
            "enabled": enabled,
        }),
    );

    Ok(serde_json::json!({ "success": true }))
}

/// Whether the window close (X) button hides to the tray instead of
/// quitting. Quitting (with full state restore) remains available from the
/// tray menu.
#[tauri::command]
pub async fn set_minimize_to_tray(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    let mut config = state.config.write().await;
    config.get_mut().minimize_to_tray = enabled;
    config.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

/// Explicit opt-in for the QUIC (UDP 443) firewall block. This is the only
/// code path that creates the firewall rule — it needs elevated privileges
/// and is labelled as such in the UI.
#[tauri::command]
pub async fn set_quic_block(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    {
        let mut config = state.config.write().await;
        config.get_mut().block_quic = enabled;
        config.save().map_err(|e| e.to_string())?;
    }

    let bypass_active = { state.config.read().await.get().enabled };

    {
        let mut os_proxy = state.os_proxy.write().await;
        if enabled && bypass_active {
            os_proxy.block_quic();
        } else {
            os_proxy.force_unblock_quic();
        }
    }

    Ok(serde_json::json!({ "success": true }))
}

/// Gaming mode keeps UDP associations alive longer and raises the pool size.
/// It is applied live, so a running SOCKS5 listener picks it up immediately.
#[tauri::command]
pub async fn set_gaming_mode(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    {
        let mut config = state.config.write().await;
        config.get_mut().gaming_mode = enabled;
        config.save().map_err(|e| e.to_string())?;
    }
    proxy::socks5::set_gaming_mode(enabled);
    sync_tun_helper_policy(state.inner()).await;
    Ok(serde_json::json!({ "success": true, "gamingMode": enabled }))
}

/// Switch between proxy mode (system proxy / PAC) and TUN mode (whole-system
/// routing through a TUN device — Linux beta). Persisted first; when the
/// connection is currently enabled it is restarted in the new mode. If the
/// restart fails (e.g. TUN needs root), the error propagates with the
/// `tun_not_applied:` prefix, the connection stays off, and the new mode
/// remains selected so the user can fix privileges and reconnect — or flip
/// back to proxy mode here.
#[tauri::command]
pub async fn set_connection_mode(
    app_handle: tauri::AppHandle,
    mode: String,
) -> Result<serde_json::Value, String> {
    let Some(parsed) = config::ConnectionMode::parse(&mode) else {
        return Err(format!("unknown connection mode: {}", mode));
    };
    let state = app_handle.state::<std::sync::Arc<AppState>>().inner().clone();
    let current = {
        let mut config = state.config.write().await;
        let prev = config.get().connection_mode;
        config.get_mut().connection_mode = parsed;
        config.save().map_err(|e| e.to_string())?;
        prev
    };
    let enabled = state.config.read().await.get().enabled;

    if enabled && current != parsed {
        disable_inner(&app_handle, &state).await?;
        // Propagates tun_not_applied / os_proxy_not_applied unchanged.
        enable_proxy(app_handle.clone()).await?;
    }

    Ok(serde_json::json!({
        "success": true,
        "connectionMode": parsed.as_str(),
    }))
}

/// Expand `%VAR%` (Windows) and `$VAR` (Unix) so the UI can ship portable
/// preset paths such as `%LOCALAPPDATA%\Programs\Cursor\Cursor.exe`.
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' || chars[i] == '$' {
            let dollar = chars[i] == '$';
            let braced = dollar && chars.get(i + 1) == Some(&'{');
            let start = if braced { i + 2 } else { i + 1 };
            let end = if braced {
                chars
                    .iter()
                    .skip(start)
                    .position(|&x| x == '}')
                    .map(|p| start + p)
            } else if dollar {
                chars
                    .iter()
                    .skip(start)
                    .position(|&x| !(x.is_ascii_alphanumeric() || x == '_'))
                    .map(|p| start + p)
                    .or(Some(chars.len()))
            } else {
                chars
                    .iter()
                    .skip(start)
                    .position(|&x| x == '%')
                    .map(|p| start + p)
            };
            if let Some(end) = end {
                let name: String = chars[start..end].iter().collect();
                if let Ok(value) = std::env::var(&name) {
                    out.push_str(&value);
                    i = if dollar && !braced { end } else { end + 1 };
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
/// Chromium and Electron apps ignore the system proxy *and* mostly ignore
/// `HTTP_PROXY`; their network stack only honours Chromium's own
/// `--proxy-server` switch. Detecting them lets `launch_app` add that switch
/// without asking the user technical questions.
/// Executable stems that are always a Chromium/Electron runtime.
const CHROMIUM_STEMS: &[&str] = &[
    "chrome",
    "chromium",
    "google-chrome",
    "google-chrome-stable",
    "msedge",
    "electron",
    "code",
    "code-insiders",
    "codium",
    "cursor",
    "antigravity",
    "brave",
    "vivaldi",
    "opera",
];

/// Substrings that identify a Chromium/Electron app even when the executable
/// name is not an exact match (AppImage names, Flatpak ids, Snap names).
const CHROMIUM_HINTS: &[&str] = &[
    "chrome",
    "chromium",
    "electron",
    "antigravity",
    "cursor",
    "vivaldi",
    "brave-browser",
];

fn is_chromium_hint(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    if CHROMIUM_STEMS.contains(&text.as_str()) || text.ends_with(".code") {
        return true;
    }
    CHROMIUM_HINTS.iter().any(|needle| text.contains(needle))
}

fn is_chromium_app(program: &std::path::Path) -> bool {
    let stem = program
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    const STEMS: &[&str] = CHROMIUM_STEMS;
    const HINTS: &[&str] = &["electron", "antigravity"];
    if STEMS.contains(&stem.as_str()) || HINTS.iter().any(|hint| stem.contains(hint)) {
        return true;
    }

    // Unpacked Electron apps keep their app bundle next to the executable.
    if let Some(dir) = program.parent() {
        if dir.join("resources/app.asar").exists()
            || dir.join("resources/default_app.asar").exists()
        {
            return true;
        }
        // macOS: Foo.app/Contents/MacOS/Foo
        if let Some(contents) = dir.parent() {
            if contents
                .join("Frameworks/Electron Framework.framework")
                .exists()
            {
                return true;
            }
        }
    }
    false
}

/// `Some` on a saved entry is an explicit user decision; otherwise fall back to
/// inspecting the executable, or to a name hint for sandboxed apps whose inner
/// executable is not visible from the host.
fn is_chromium_target(entry: &config::PerAppEntry) -> bool {
    if let Some(forced) = entry.chromium {
        return forced;
    }
    match entry.kind {
        config::PerAppKind::Path => is_chromium_app(std::path::Path::new(&entry.path)),
        config::PerAppKind::Flatpak | config::PerAppKind::Snap => is_chromium_hint(&entry.path),
    }
}

#[cfg(target_os = "linux")]
fn chromium_hint_flag(text: &str) -> Option<bool> {
    if is_chromium_hint(text) {
        Some(true)
    } else {
        None
    }
}

/// Program and arguments used to start a saved app. Flatpak/Snap apps are
/// started through their CLI because their real executable lives inside a
/// mount namespace the host cannot exec directly.
fn launch_command(entry: &config::PerAppEntry) -> Result<(std::path::PathBuf, Vec<String>), String> {
    match entry.kind {
        config::PerAppKind::Path => {
            let program = std::path::PathBuf::from(&entry.path);
            if !program.is_absolute() || !program.is_file() {
                return Err("مسیر برنامه معتبر نیست".into());
            }
            Ok((program, Vec::new()))
        }
        config::PerAppKind::Flatpak => {
            if entry.path.trim().is_empty() {
                return Err("شناسهٔ برنامهٔ Flatpak معتبر نیست".into());
            }
            Ok((
                std::path::PathBuf::from("flatpak"),
                vec!["run".to_string(), entry.path.clone()],
            ))
        }
        config::PerAppKind::Snap => {
            if entry.path.trim().is_empty() {
                return Err("نام برنامهٔ Snap معتبر نیست".into());
            }
            Ok((
                std::path::PathBuf::from("snap"),
                vec!["run".to_string(), entry.path.clone()],
            ))
        }
    }
}

/// Spawn `program` with this connection's proxy settings pre-configured.
/// `chromium` decides whether Chromium's `--proxy-server` flag is prepended.
fn spawn_proxied(
    program: &std::path::Path,
    args: &[String],
    chromium: bool,
    http_port: u16,
    socks_port: u16,
) -> Result<u32, String> {
    let http_proxy = format!("http://127.0.0.1:{http_port}");
    let socks_proxy = format!("socks5h://127.0.0.1:{socks_port}");
    let no_proxy = "localhost,127.0.0.1,::1";

    let mut command = std::process::Command::new(program);
    if chromium {
        command.arg(format!("--proxy-server={http_proxy}"));
        // Keep localhost/local services direct; Chromium bypasses loopback
        // implicitly, so no explicit bypass list is needed here.
    }
    command.args(args);
    command
        .env("HTTP_PROXY", &http_proxy)
        .env("HTTPS_PROXY", &http_proxy)
        .env("ALL_PROXY", &socks_proxy)
        .env("NO_PROXY", no_proxy)
        // Many CLI tools and Go/Node clients only read the lowercase names.
        .env("http_proxy", &http_proxy)
        .env("https_proxy", &http_proxy)
        .env("all_proxy", &socks_proxy)
        .env("no_proxy", no_proxy);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS: the app keeps running if HaioBypass closes.
        command.creation_flags(0x0000_0008);
    }

    let child = command
        .spawn()
        .map_err(|e| format!("اجرای برنامه ممکن نشد: {e}"))?;
    Ok(child.id())
}

/// Start an application with the local proxy pre-configured. This is the
/// no-driver answer to per-app routing: the child process inherits proxy
/// environment variables, so its own HTTP clients use the tunnel while the
/// rest of the system is untouched. Chromium/Electron apps additionally get
/// `--proxy-server`, which their network stack does honour.
#[tauri::command]
pub async fn launch_app(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    path: String,
    args: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    let (enabled, http_port, socks_port) = {
        let config = state.config.read().await;
        let s = config.get();
        (s.enabled, s.http_proxy_port, s.proxy_port)
    };
    if !enabled {
        return Err("اول اتصال را روشن کنید".into());
    }

    let expanded = expand_env_vars(path.trim());
    let program = std::path::PathBuf::from(&expanded);
    if !program.is_absolute() || !program.is_file() {
        return Err("مسیر برنامه معتبر نیست".into());
    }

    let chromium = is_chromium_app(&program);
    let pid = spawn_proxied(
        &program,
        args.as_deref().unwrap_or(&[]),
        chromium,
        http_port,
        socks_port,
    )?;

    Ok(serde_json::json!({
        "success": true,
        "pid": pid,
        "httpProxy": format!("http://127.0.0.1:{}", http_port),
        "socksProxy": format!("socks5h://127.0.0.1:{}", socks_port),
        "chromium": chromium,
    }))
}

#[tauri::command]
pub async fn list_per_app(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<Vec<config::PerAppEntry>, String> {
    let config = state.config.read().await;
    Ok(config.get().per_app_apps.clone())
}

fn valid_sandbox_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Add (or rename, when the same app already exists) a saved app.
#[tauri::command]
pub async fn add_per_app(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    name: String,
    path: String,
    kind: Option<String>,
    chromium: Option<bool>,
) -> Result<config::PerAppEntry, String> {
    let kind = match kind.as_deref().unwrap_or("path") {
        "flatpak" => config::PerAppKind::Flatpak,
        "snap" => config::PerAppKind::Snap,
        _ => config::PerAppKind::Path,
    };

    let raw = path.trim();
    let (path, default_name) = match kind {
        config::PerAppKind::Path => {
            let expanded = expand_env_vars(raw);
            let program = std::path::PathBuf::from(&expanded);
            if !program.is_absolute() || !program.is_file() {
                return Err("مسیر برنامه معتبر نیست".into());
            }
            let default_name = program
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("App")
                .to_string();
            (expanded, default_name)
        }
        config::PerAppKind::Flatpak => {
            if !valid_sandbox_id(raw) {
                return Err("شناسهٔ برنامهٔ Flatpak معتبر نیست".into());
            }
            let default_name = raw
                .rsplit('.')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(raw)
                .to_string();
            (raw.to_string(), default_name)
        }
        config::PerAppKind::Snap => {
            if !valid_sandbox_id(raw) {
                return Err("نام برنامهٔ Snap معتبر نیست".into());
            }
            (raw.to_string(), raw.to_string())
        }
    };

    let name = name.trim();
    let name = if name.is_empty() {
        default_name
    } else {
        name.to_string()
    };

    let mut store = state.config.write().await;
    let apps = &mut store.get_mut().per_app_apps;
    if let Some(existing) = apps
        .iter_mut()
        .find(|entry| entry.path == path && entry.kind == kind)
    {
        existing.name = name;
        if chromium.is_some() {
            existing.chromium = chromium;
        }
        let updated = existing.clone();
        store.save().map_err(|e| e.to_string())?;
        return Ok(updated);
    }

    let entry = config::PerAppEntry {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        path,
        kind,
        chromium,
    };
    apps.push(entry.clone());
    store.save().map_err(|e| e.to_string())?;
    Ok(entry)
}

#[tauri::command]
pub async fn remove_per_app(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    id: String,
) -> Result<serde_json::Value, String> {
    let mut store = state.config.write().await;
    store.get_mut().per_app_apps.retain(|entry| entry.id != id);
    store.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

/// Launch a saved app. When the app is already running, a plain launch is a
/// silent no-op (Electron only focuses the existing window and the new proxy
/// flags are ignored), so the frontend gets `APP_RUNNING:<name>` and can ask
/// the user before calling again with `restart: true`.
#[tauri::command]
pub async fn launch_per_app(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    id: String,
    restart: Option<bool>,
) -> Result<serde_json::Value, String> {
    let (enabled, http_port, socks_port, entry) = {
        let config = state.config.read().await;
        let s = config.get();
        let entry = s
            .per_app_apps
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
            .ok_or_else(|| "برنامه پیدا نشد".to_string())?;
        (s.enabled, s.http_proxy_port, s.proxy_port, entry)
    };
    if !enabled {
        return Err("اول اتصال را روشن کنید".into());
    }

    let (program, args) = launch_command(&entry)?;

    if !running_pids_for(&entry).is_empty() {
        if !restart.unwrap_or(false) {
            return Err(format!("APP_RUNNING:{}", entry.name));
        }
        stop_entry(&entry)?;
    }

    let chromium = is_chromium_target(&entry);
    let pid = spawn_proxied(&program, &args, chromium, http_port, socks_port)?;
    Ok(serde_json::json!({
        "success": true,
        "pid": pid,
        "name": entry.name,
        "chromium": chromium,
        "restarted": restart.unwrap_or(false),
        "httpProxy": format!("http://127.0.0.1:{}", http_port),
        "socksProxy": format!("socks5h://127.0.0.1:{}", socks_port),
    }))
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningApp {
    pub name: String,
    pub path: String,
    pub kind: config::PerAppKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chromium: Option<bool>,
}

fn sort_running_apps(apps: Vec<RunningApp>) -> Vec<RunningApp> {
    let mut apps = apps;
    // Dedupe first (several processes share one executable/app id), then
    // present a stable name-sorted list.
    apps.sort_by(|a, b| a.path.cmp(&b.path));
    apps.dedup_by(|a, b| a.path == b.path && a.kind == b.kind);
    apps.sort_by_key(|app| app.name.to_ascii_lowercase());
    apps
}

/// PIDs currently running a saved app. Detects the single-instance trap:
/// launching an already-running Electron app only focuses the old window and
/// silently ignores the new proxy flags.
#[cfg(target_os = "linux")]
fn running_pids_for(entry: &config::PerAppEntry) -> Vec<u32> {
    let mut pids = Vec::new();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return pids;
    };
    for process in dir.flatten() {
        let file_name = process.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = file_name.parse::<u32>() else {
            continue;
        };
        let base = process.path();
        let matches = match entry.kind {
            config::PerAppKind::Path => {
                let exe_matches = std::fs::read_link(base.join("exe"))
                    .map(|exe| exe.to_string_lossy() == entry.path)
                    .unwrap_or(false);
                // AppImages execute from a temporary mount, so match the file
                // the user launched instead of the mounted inner executable.
                exe_matches
                    || proc_env_value(&base, b"APPIMAGE").as_deref() == Some(entry.path.as_str())
            }
            config::PerAppKind::Flatpak => {
                proc_env_value(&base, b"FLATPAK_ID").as_deref() == Some(entry.path.as_str())
            }
            config::PerAppKind::Snap => {
                let instance = proc_env_value(&base, b"SNAP_INSTANCE_NAME");
                let snap = proc_env_value(&base, b"SNAP_NAME");
                instance.as_deref() == Some(entry.path.as_str())
                    || snap.as_deref() == Some(entry.path.as_str())
            }
        };
        if matches {
            pids.push(pid);
        }
    }
    pids
}

#[cfg(target_os = "linux")]
fn proc_env_value(proc_dir: &std::path::Path, key: &[u8]) -> Option<String> {
    let data = std::fs::read(proc_dir.join("environ")).ok()?;
    for item in data.split(|byte| *byte == 0) {
        if let Some(rest) = item.strip_prefix(key) {
            if rest.first() == Some(&b'=') {
                return Some(String::from_utf8_lossy(&rest[1..]).to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn running_pids_for(entry: &config::PerAppEntry) -> Vec<u32> {
    use std::collections::HashSet;
    if entry.kind != config::PerAppKind::Path {
        return Vec::new();
    }
    let Ok(output) = std::process::Command::new("ps")
        .args(["-axo", "pid=,comm="])
        .output()
    else {
        return Vec::new();
    };
    let mut pids = Vec::new();
    let mut seen = HashSet::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let line = line.trim();
        let Some((pid, path)) = line.split_once(' ') else {
            continue;
        };
        let Ok(pid) = pid.trim().parse::<u32>() else {
            continue;
        };
        if path.trim() == entry.path && seen.insert(pid) {
            pids.push(pid);
        }
    }
    pids
}

#[cfg(windows)]
fn running_pids_for(entry: &config::PerAppEntry) -> Vec<u32> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if entry.kind != config::PerAppKind::Path {
        return Vec::new();
    }
    // PowerShell string literals escape a single quote by doubling it.
    let escaped = entry.path.replace('\'', "''");
    let script = format!(
        "Get-Process | Where-Object {{ $_.Path -eq '{}' }} | ForEach-Object {{ $_.Id }}",
        escaped
    );
    let Ok(output) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script.as_str()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn running_pids_for(_entry: &config::PerAppEntry) -> Vec<u32> {
    Vec::new()
}

/// The given PIDs plus their descendants (leaves first). Electron's helper
/// processes and language servers do not share the app's executable name, so
/// matching the executable alone would leave them behind.
#[cfg(target_os = "linux")]
fn with_descendants(pids: Vec<u32>) -> Vec<u32> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for process in dir.flatten() {
            let file_name = process.file_name();
            let file_name = file_name.to_string_lossy();
            if !file_name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let Ok(pid) = file_name.parse::<u32>() else {
                continue;
            };
            let Ok(status) = std::fs::read_to_string(process.path().join("status")) else {
                continue;
            };
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("PPid:") {
                    if let Ok(ppid) = rest.trim().parse::<u32>() {
                        children.entry(ppid).or_default().push(pid);
                    }
                    break;
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue: VecDeque<u32> = pids.into_iter().collect();
    while let Some(pid) = queue.pop_front() {
        if !seen.insert(pid) {
            continue;
        }
        out.push(pid);
        if let Some(kids) = children.get(&pid) {
            for kid in kids {
                if !seen.contains(kid) {
                    queue.push_back(*kid);
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn with_descendants(pids: Vec<u32>) -> Vec<u32> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let Ok(output) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
    else {
        return pids;
    };
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(ppid)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) else {
            continue;
        };
        children.entry(ppid).or_default().push(pid);
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue: VecDeque<u32> = pids.into_iter().collect();
    while let Some(pid) = queue.pop_front() {
        if !seen.insert(pid) {
            continue;
        }
        out.push(pid);
        if let Some(kids) = children.get(&pid) {
            for kid in kids {
                if !seen.contains(kid) {
                    queue.push_back(*kid);
                }
            }
        }
    }
    out
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn with_descendants(pids: Vec<u32>) -> Vec<u32> {
    pids
}

#[cfg(unix)]
fn terminate(pids: &[u32], force: bool) {
    if pids.is_empty() {
        return;
    }
    let signal = if force { "-KILL" } else { "-TERM" };
    let mut command = std::process::Command::new("kill");
    command.arg(signal);
    for pid in pids {
        command.arg(pid.to_string());
    }
    let _ = command.status();
}

#[cfg(windows)]
fn terminate(pids: &[u32], _force: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    for pid in pids {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

#[cfg(not(any(unix, windows)))]
fn terminate(_pids: &[u32], _force: bool) {}

/// Close every process belonging to a saved app and wait for it to exit.
#[cfg(windows)]
fn stop_entry(entry: &config::PerAppEntry) -> Result<(), String> {
    let pids = running_pids_for(entry);
    if pids.is_empty() {
        return Ok(());
    }
    // `taskkill /F /T` terminates the whole tree synchronously; a graceful
    // close is unreliable for Electron's multi-process apps. One probe after
    // it is enough (each probe spawns PowerShell).
    terminate(&pids, true);
    std::thread::sleep(std::time::Duration::from_millis(800));
    if running_pids_for(entry).is_empty() {
        Ok(())
    } else {
        Err("بستن برنامه ممکن نشد".into())
    }
}

#[cfg(not(windows))]
fn stop_entry(entry: &config::PerAppEntry) -> Result<(), String> {
    let pids = running_pids_for(entry);
    if pids.is_empty() {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    if entry.kind == config::PerAppKind::Flatpak {
        // Lets Flatpak tear down its sandbox helpers in the right order.
        let _ = std::process::Command::new("flatpak")
            .args(["kill", entry.path.as_str()])
            .status();
    }

    let mut tree = with_descendants(pids);
    tree.reverse();
    terminate(&tree, false);
    for _ in 0..20 {
        if running_pids_for(entry).is_empty() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let remaining = running_pids_for(entry);
    if !remaining.is_empty() {
        let mut tree = with_descendants(remaining);
        tree.reverse();
        terminate(&tree, true);
        std::thread::sleep(std::time::Duration::from_millis(300));
    }

    if running_pids_for(entry).is_empty() {
        Ok(())
    } else {
        Err("بستن برنامه ممکن نشد".into())
    }
}

#[cfg(target_os = "linux")]
fn collect_running_apps() -> Result<Vec<RunningApp>, String> {
    use std::collections::HashMap;
    let mut seen: HashMap<(config::PerAppKind, String), RunningApp> = HashMap::new();
    let dir = std::fs::read_dir("/proc").map_err(|e| e.to_string())?;
    for entry in dir.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let base = entry.path();
        let exe = std::fs::read_link(base.join("exe")).ok();
        let env = std::fs::read(base.join("environ")).ok();
        let env_value = |key: &[u8]| -> Option<String> {
            let data = env.as_ref()?;
            for item in data.split(|byte| *byte == 0) {
                if let Some(rest) = item.strip_prefix(key) {
                    if rest.first() == Some(&b'=') {
                        return Some(String::from_utf8_lossy(&rest[1..]).to_string());
                    }
                }
            }
            None
        };

        // Flatpak/Snap apps run in a sandbox whose inner executable the host
        // cannot launch; keep the sandbox id/name as the target instead.
        if let Some(id) = env_value(b"FLATPAK_ID") {
            let name = id.rsplit('.').next().unwrap_or(&id).to_string();
            let chromium = chromium_hint_flag(&id);
            seen.entry((config::PerAppKind::Flatpak, id.clone()))
                .or_insert(RunningApp {
                    name,
                    path: id,
                    kind: config::PerAppKind::Flatpak,
                    chromium,
                });
            continue;
        }
        if let Some(snap) = env_value(b"SNAP_INSTANCE_NAME").or_else(|| env_value(b"SNAP_NAME")) {
            let chromium = chromium_hint_flag(&snap);
            seen.entry((config::PerAppKind::Snap, snap.clone()))
                .or_insert(RunningApp {
                    name: snap.clone(),
                    path: snap,
                    kind: config::PerAppKind::Snap,
                    chromium,
                });
            continue;
        }

        let Some(exe) = exe else {
            continue;
        };
        let exe_path = exe.to_string_lossy().to_string();
        if !exe_path.starts_with('/') || exe_path.contains(" (deleted)") {
            continue;
        }

        // An AppImage runs from a temporary mount; `APPIMAGE` points at the
        // file the user actually launched, which is the durable path to save.
        let appimage = env_value(b"APPIMAGE").filter(|path| path.starts_with('/'));
        let path = appimage.clone().unwrap_or_else(|| exe_path.clone());
        let name = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&path)
            .to_string();
        let chromium = if appimage.is_some() {
            chromium_hint_flag(&name)
        } else if is_chromium_app(&exe) {
            Some(true)
        } else {
            None
        };
        seen.entry((config::PerAppKind::Path, path.clone()))
            .or_insert(RunningApp {
                name,
                path,
                kind: config::PerAppKind::Path,
                chromium,
            });
    }
    Ok(sort_running_apps(seen.into_values().collect()))
}

#[cfg(target_os = "macos")]
fn collect_running_apps() -> Result<Vec<RunningApp>, String> {
    use std::collections::HashMap;
    let out = std::process::Command::new("ps")
        .args(["-axo", "comm="])
        .output()
        .map_err(|e| e.to_string())?;
    let mut seen: HashMap<String, RunningApp> = HashMap::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let path = line.trim();
        if !path.starts_with('/') {
            continue;
        }
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path)
            .to_string();
        let chromium = if is_chromium_app(std::path::Path::new(path)) {
            Some(true)
        } else {
            None
        };
        seen.entry(path.to_string()).or_insert(RunningApp {
            name,
            path: path.to_string(),
            kind: config::PerAppKind::Path,
            chromium,
        });
    }
    Ok(sort_running_apps(seen.into_values().collect()))
}

#[cfg(windows)]
fn collect_running_apps() -> Result<Vec<RunningApp>, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = "Get-Process | Where-Object { $_.Path } | Select-Object ProcessName, Path | ConvertTo-Json -Compress";

    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("فهرست برنامه‌های در حال اجرا خوانده نشد: {e}"))?;
    if !output.status.success() {
        return Err("فهرست برنامه‌های در حال اجرا خوانده نشد".into());
    }

    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
    let rows = match value {
        serde_json::Value::Array(rows) => rows,
        serde_json::Value::Object(_) => vec![value],
        _ => Vec::new(),
    };

    let apps = rows
        .into_iter()
        .filter_map(|row| {
            let path = row.get("Path")?.as_str()?.to_string();
            let name = row
                .get("ProcessName")
                .and_then(|n| n.as_str())
                .map(|n| n.to_string())
                .unwrap_or_else(|| {
                    std::path::Path::new(&path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&path)
                        .to_string()
                });
            let chromium = if is_chromium_app(std::path::Path::new(&path)) {
                Some(true)
            } else {
                None
            };
            Some(RunningApp {
                name,
                path,
                kind: config::PerAppKind::Path,
                chromium,
            })
        })
        .collect();
    Ok(sort_running_apps(apps))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn collect_running_apps() -> Result<Vec<RunningApp>, String> {
    Ok(Vec::new())
}

#[tauri::command]
pub async fn list_running_apps() -> Result<Vec<RunningApp>, String> {
    tauri::async_runtime::spawn_blocking(collect_running_apps)
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(windows)]
fn open_file_picker() -> Result<Option<String>, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = r#"Add-Type -AssemblyName System.Windows.Forms | Out-Null; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = 'HaioBypass - choose an app'; $d.Filter = 'Applications (*.exe)|*.exe|All files (*.*)|*.*'; $d.CheckFileExists = $true; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.FileName) }"#;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", SCRIPT])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("انتخاب فایل ممکن نشد: {e}"))?;
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(if path.is_empty() { None } else { Some(path) })
}

#[cfg(target_os = "macos")]
fn open_file_picker() -> Result<Option<String>, String> {
    let output = std::process::Command::new("osascript")
        .args([
            "-e",
            r#"POSIX path of (choose file with prompt "Choose an app")"#,
        ])
        .output()
        .map_err(|e| format!("انتخاب فایل ممکن نشد: {e}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(if path.is_empty() { None } else { Some(path) })
}

#[cfg(target_os = "linux")]
fn open_file_picker() -> Result<Option<String>, String> {
    use std::io::ErrorKind;
    match std::process::Command::new("zenity")
        .args(["--file-selection", "--title=Choose an app"])
        .output()
    {
        Ok(output) if output.status.success() => {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            return Ok(if path.is_empty() { None } else { Some(path) });
        }
        Ok(_) => return Ok(None),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(format!("انتخاب فایل ممکن نشد: {err}")),
    }

    match std::process::Command::new("kdialog")
        .args(["--getopenfilename", ".", "*"])
        .output()
    {
        Ok(output) if output.status.success() => {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Ok(if path.is_empty() { None } else { Some(path) })
        }
        Ok(_) => Ok(None),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("انتخاب فایل ممکن نشد: {err}")),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn open_file_picker() -> Result<Option<String>, String> {
    Ok(None)
}

#[tauri::command]
pub async fn pick_app_path() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(open_file_picker)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn refresh_domains(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let state = app_handle.state::<std::sync::Arc<AppState>>();
    refresh_domains_inner(state.inner().clone(), app_handle).await;
    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn set_port(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    http_port: u16,
) -> Result<serde_json::Value, String> {
    if http_port < 1024 {
        return Err("Port must be between 1024 and 65535".into());
    }
    let mut config = state.config.write().await;
    config.get_mut().http_proxy_port = http_port;
    config.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn set_autostart(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    if enabled {
        crate::autostart::AutoStart::enable().map_err(|e| e.to_string())?;
    } else {
        crate::autostart::AutoStart::disable().map_err(|e| e.to_string())?;
    }
    let mut config = state.config.write().await;
    config.get_mut().autostart = enabled;
    config.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn set_proxy_port(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
    proxy_port: u16,
) -> Result<serde_json::Value, String> {
    if proxy_port < 1024 {
        return Err("Port must be between 1024 and 65535".into());
    }
    let mut config = state.config.write().await;
    config.get_mut().proxy_port = proxy_port;
    config.save().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn check_for_updates(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let current = app_handle.package_info().version.to_string();
    match crate::updater::check(&app_handle).await {
        Ok(Some(update)) => Ok(serde_json::json!({
            "available": true,
            "version": update.version,
            "notes": update.notes,
            "currentVersion": current,
            "manual": update.manual,
            "downloadUrl": update.download_url,
        })),
        Ok(None) => Ok(serde_json::json!({
            "available": false,
            "currentVersion": current,
        })),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub async fn install_update(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    // Record when the update is installed before the app restarts itself
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    {
        let mut config = state.config.write().await;
        config.get_mut().last_update_at = Some(now);
        let _ = config.save();
    }

    crate::updater::download_and_install(&app_handle)
        .await
        .map_err(|e| e.to_string())?;

    // Restart into the new version. Inside an AppImage, `restart()` would
    // re-exec the binary on the old (now stale) FUSE mount, so relaunch the
    // replaced $APPIMAGE file instead — after a short delay so this process
    // (and its single-instance lock) is gone first.
    #[cfg(target_os = "linux")]
    if let Some(appimage) =
        std::env::var_os("APPIMAGE").filter(|p| std::path::Path::new(p).is_absolute())
    {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        let spawned = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 1; exec \"$0\" \"$@\"")
            .arg(&appimage)
            .args(&args)
            .spawn();
        if spawned.is_ok() {
            app_handle.exit(0);
            #[allow(unreachable_code)]
            return Ok(serde_json::json!({ "success": true }));
        }
    }

    app_handle.restart();
    #[allow(unreachable_code)]
    Ok(serde_json::json!({ "success": true }))
}

#[tauri::command]
pub async fn quit_and_restore(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    quit_and_cleanup(state.inner().clone()).await?;
    Ok(serde_json::json!({ "success": true }))
}

pub async fn quit_and_cleanup(state: std::sync::Arc<AppState>) -> Result<(), String> {
    // Tear the tunnel down (and restore routes/DNS) before anything else so
    // the helper can never outlive the GUI with the OS rerouted.
    state.tun.shutdown().await;

    let mut os_proxy = state.os_proxy.write().await;
    os_proxy.restore().await.map_err(|e| e.to_string())?;

    let mut app_proxy = state.app_proxy.write().await;
    app_proxy.clear_all().await.map_err(|e| e.to_string())?;

    let gate = state.tunnel.read().await;
    gate.clear().await;

    remove_sentinel();

    Ok(())
}

// --- Helper functions ---

/// Push the latest bypass list into the live router. No-op when the proxy is
/// off — the list is read from state when it next starts.
async fn sync_bypass_routes(state: &std::sync::Arc<AppState>, domains: &[String]) {
    let proxy = state.proxy.read().await;
    if let Some(server) = proxy.as_ref() {
        server.set_bypass_domains(domains.to_vec()).await;
    }
    drop(proxy);
    sync_tun_helper_policy(state).await;
}

/// Push the live policy (domains, bypass list, gaming mode, gate credentials)
/// to the privileged TUN helper so refreshes and config changes apply while
/// the tunnel is up. A no-op when no helper is running.
pub async fn sync_tun_helper_policy(state: &AppState) {
    if !state.tun.is_connected() {
        return;
    }
    let (domains, bypass_domains, gaming_mode, gate) = {
        let config = state.config.read().await;
        let s = config.get();
        (
            s.cached_domains.clone(),
            s.bypass_domains.clone(),
            s.gaming_mode,
            s.gate_config.clone(),
        )
    };
    state
        .tun
        .update_policy(domains, bypass_domains, gaming_mode, gate)
        .await;
}

/// Start (or reuse) the privileged TUN helper process. On Linux without
/// administrator privileges this raises the system pkexec prompt; the UI
/// calls it only after its own confirmation modal so the user knows why.
/// The GUI itself never gains privileges, and the helper is only needed
/// when tunnel mode is used.
#[tauri::command]
pub async fn launch_tun_helper(
    state: tauri::State<'_, std::sync::Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    state.tun.ensure_helper().await.map_err(tun_failure)?;
    Ok(serde_json::json!({ "success": true }))
}

fn write_sentinel() -> std::io::Result<()> {
    let path = config::Store::config_dir().join("proxy.sentinel");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, "1")
}

fn remove_sentinel() {
    let path = config::Store::config_dir().join("proxy.sentinel");
    let _ = std::fs::remove_file(path);
}

fn start_refresh_interval(
    state: std::sync::Arc<AppState>,
    app_handle: tauri::AppHandle,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        interval.tick().await; // consume immediate first tick
        loop {
            interval.tick().await;
            let _ = refresh_domains_inner(state.clone(), app_handle.clone()).await;
        }
    })
}

fn start_health_monitor(
    state: std::sync::Arc<AppState>,
    app_handle: tauri::AppHandle,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        interval.tick().await; // consume immediate first tick

        let mut consecutive_failures: u32 = 0;
        let mut ticks: u32 = 0;

        loop {
            interval.tick().await;
            ticks = ticks.wrapping_add(1);

            // Get current configuration
            let (http_port, enabled, gate_config) = {
                let config = state.config.read().await;
                (
                    config.get().http_proxy_port,
                    config.get().enabled,
                    config.get().gate_config.clone(),
                )
            };

            if !enabled {
                break;
            }

            // Deep (authenticated) probe every 5 minutes; the 30-second tick
            // stays cheap so an idle session does not burn quota. The deep
            // result is what distinguishes a refused key from a working
            // tunnel, and it is also refreshed on every manual test.
            let deep = ticks.is_multiple_of(10);
            let mut health = if deep {
                crate::health::check_gate_health_deep(http_port, gate_config.as_ref()).await
            } else {
                crate::health::check_gate_health(http_port, gate_config.as_ref()).await
            };
            // One dropped TLS probe is not an outage. Confirm a
            // ServerUnreachable verdict with a second attempt before counting
            // it; local-listener and auth-refusal verdicts are definitive.
            if matches!(
                health.state,
                crate::health::ConnectionState::ServerUnreachable
            ) {
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                health = if deep {
                    crate::health::check_gate_health_deep(http_port, gate_config.as_ref()).await
                } else {
                    crate::health::check_gate_health(http_port, gate_config.as_ref()).await
                };
            }
            let payload = serde_json::json!({
                "ok": health.all_healthy,
                "httpPort": http_port,
                "httpProxyOk": health.http_proxy_ok,
                "tunnelOk": health.tunnel_ok,
                "authenticated": health.authenticated,
                "state": health.state,
                "message": health.message(),
                "tunneledConnections": crate::gate::client::total_dial_count(),
                "lastActivityEpoch": crate::gate::client::latest_activity_epoch(),
            });

            if !health.is_failure() {
                if consecutive_failures > 0 {
                    tracing::info!(
                        "Health check recovered after {} failures",
                        consecutive_failures
                    );
                }
                consecutive_failures = 0;
                let _ = app_handle.emit("health:check", payload);
            } else {
                consecutive_failures += 1;
                tracing::warn!(
                    "Health check failed (state={:?}, http={}, tunnel={}, failures={})",
                    health.state,
                    health.http_proxy_ok,
                    health.tunnel_ok,
                    consecutive_failures
                );

                let mut payload = payload;
                payload["consecutiveFailures"] = serde_json::json!(consecutive_failures);
                let _ = app_handle.emit("health:check", payload);

                // No silent auto-restart: with an in-process client there is
                // no process to respawn, and restart-on-failure is itself a
                // backdoor-shaped behaviour. Tell the UI and let the user
                // decide to reconnect.
                // Three consecutive confirmed failures (90 s) before raising
                // the alarm. The old threshold of two turned one flaky probe
                // into a "server unreachable" banner while traffic flowed.
                if consecutive_failures >= 3 {
                    let _ = app_handle.emit(
                        "health:failed",
                        serde_json::json!({
                            "consecutiveFailures": consecutive_failures,
                            "state": health.state,
                            "message": health.message(),
                        }),
                    );
                }
            }
        }
    })
}

pub async fn refresh_domains_inner(state: std::sync::Arc<AppState>, app_handle: tauri::AppHandle) {
    match domains::fetcher::fetch_domains().await {
        Ok(domains) => {
            tracing::info!("Fetched {} domains", domains.len());

            // Update router
            let proxy = state.proxy.read().await;
            if let Some(ref s) = *proxy {
                s.set_domains(domains.clone()).await;
            }
            drop(proxy);

            // Update config, keeping the diff so the user can see what a
            // remote list update actually changed.
            let (previous_len, added, removed) = {
                let mut config = state.config.write().await;
                let previous: std::collections::HashSet<String> =
                    config.get().cached_domains.iter().cloned().collect();
                let next: std::collections::HashSet<&str> =
                    domains.iter().map(String::as_str).collect();
                let added = domains
                    .iter()
                    .filter(|d| !previous.contains(d.as_str()))
                    .count();
                let removed = previous
                    .iter()
                    .filter(|p| !next.contains(p.as_str()))
                    .count();
                config.get_mut().cached_domains = domains;
                config.get_mut().last_fetch = Some(chrono::Utc::now().timestamp());
                config.get_mut().using_fallback = false;
                config.get_mut().using_cache = false;
                config.get_mut().last_fetch_error = None;
                let _ = config.save();
                (previous.len(), added, removed)
            };

            sync_tun_helper_policy(&state).await;

            let _ = app_handle.emit(
                "domains:updated",
                serde_json::json!({
                    "count": state.config.read().await.get().cached_domains.len(),
                    "previousCount": previous_len,
                    "added": added,
                    "removed": removed,
                    "usingFallback": false,
                }),
            );
        }
        Err(e) => {
            tracing::warn!("Domain fetch failed: {}", e);
            let mut config = state.config.write().await;
            config.get_mut().last_fetch_error = Some(e);
            if config.get().cached_domains.is_empty() {
                config.get_mut().using_fallback = true;
            } else {
                config.get_mut().using_cache = true;
            }
            let _ = config.save();
        }
    }
}

#[cfg(test)]
mod expand_tests {
    use super::is_chromium_app;
    use std::path::Path;

    #[test]
    fn detects_chromium_and_electron_binaries() {
        assert!(is_chromium_app(Path::new("/usr/bin/code")));
        assert!(is_chromium_app(Path::new(
            r"C:\Users\me\AppData\Local\Programs\Antigravity\Antigravity.exe"
        )));
        assert!(is_chromium_app(Path::new("/opt/Cursor/Cursor")));
        assert!(!is_chromium_app(Path::new("/usr/bin/bash")));
        assert!(!is_chromium_app(Path::new(
            r"C:\Windows\System32\notepad.exe"
        )));
    }

    #[test]
    fn detects_electron_bundle_marker() {
        let dir = std::env::temp_dir().join(format!("haio-electron-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("resources")).unwrap();
        std::fs::write(dir.join("resources/app.asar"), b"").unwrap();
        let exe = dir.join("MyApp");
        assert!(is_chromium_app(&exe));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaves_plain_paths_alone() {
        assert_eq!(super::expand_env_vars("/tmp/app"), "/tmp/app");
    }

    #[test]
    fn expands_path_variable() {
        let out = super::expand_env_vars("%PATH%");
        assert_ne!(out, "%PATH%");
        assert!(out.len() > 5);
        let out2 = super::expand_env_vars("$PATH");
        assert_ne!(out2, "$PATH");
    }

    #[test]
    fn flatpak_electron_ids_get_chromium_flags() {
        let entry = crate::config::PerAppEntry {
            id: "x".into(),
            name: "Code".into(),
            path: "com.visualstudio.code".into(),
            kind: crate::config::PerAppKind::Flatpak,
            chromium: None,
        };
        assert!(super::is_chromium_target(&entry));

        // An explicit choice always wins over detection.
        let forced = crate::config::PerAppEntry {
            chromium: Some(false),
            ..entry
        };
        assert!(!super::is_chromium_target(&forced));
    }

    #[test]
    fn rejects_unsafe_sandbox_ids() {
        assert!(super::valid_sandbox_id("com.visualstudio.code"));
        assert!(super::valid_sandbox_id("code"));
        assert!(!super::valid_sandbox_id("code; rm -rf /"));
        assert!(!super::valid_sandbox_id(""));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn detects_and_stops_a_running_executable() {
        // Copy a harmless binary to a unique name so the test can only ever
        // match its own process, never another `sleep` on the machine.
        let dir = std::env::temp_dir().join(format!("hb-perapp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("haiobypass-test-sleeper");
        std::fs::copy("/usr/bin/sleep", &bin)
            .or_else(|_| std::fs::copy("/bin/sleep", &bin))
            .unwrap();

        let mut child = std::process::Command::new(&bin).arg("30").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));

        let entry = crate::config::PerAppEntry {
            id: "t".into(),
            name: "sleeper".into(),
            path: bin.to_string_lossy().to_string(),
            kind: crate::config::PerAppKind::Path,
            chromium: None,
        };
        let pids = super::running_pids_for(&entry);
        assert!(pids.contains(&child.id()), "pids={pids:?}");

        super::stop_entry(&entry).unwrap();
        let _ = child.wait();
        assert!(super::running_pids_for(&entry).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

# Changelog

All notable changes to HaioBypass / HaioGate desktop are recorded here.
The public release line continues from 2.0.6 as **3.0.0**.

## 3.5.0-2 (beta)

- **Proxy relay ECONNRESET fix:** the HTTP proxy relay is back on `copy_bidirectional` with an idle-only limit instead of a total session cap, and traffic metering is restored. Includes upstream's 3.4.0-10/3.4.0-11 relay fixes merged into the TUN relay.
- **Close to tray:** closing the window now drops the Dock icon on macOS and the taskbar entry on Windows/Linux; reopening from the tray or a second launch restores it.
- **macOS TUN fixes:** kernel-assigned utun unit, helper request IDs, scoped bypass routes, DNS takeover cleanup, and proxy/TUN relay diagnostics.

## 3.5.0-0 (beta) — Arena UI redesign

- **Frameless macOS window:** decorations removed; the transparent window is clipped with the
  native 28px corner radius and a shadow, and the traffic-light buttons moved into a custom
  50px title row.
- **Arena-template home:** a bigger power orb (+20px on every side), status pill, segmented
  Proxy/Tunnel switch, and a live traffic card (up/down rates, session total) with a
  sparkline drawn like the Arena web template.
- **Contour rings:** wavy closed lines around the orb (ported from the Flutter client's
  `_Contours` painter), tinted and static, behind the switch.
- **New icon set + font:** every app icon replaced with the Hugeicons Rounded/Bulk set;
  the AradFD font is bundled for all UI text.
- **Themed surfaces:** Bypass list rows, Settings cards, fields, switches and the theme
  segmented control now share the preset-card glass language and follow dark/light themes.
- **Default window 440×860** (minimum height 600) so the taller home fits without scrolling.

## 3.5.0-3 (beta)

- **TLS relay upload stall ([#52](https://github.com/haioco/haiopass/issues/52)):** TUN, SOCKS5 and HTTP relay paths now flush
  after writes to the TLS gate stream. `tokio-rustls` can accept plaintext
  into its internal buffer while ciphertext is still pending on a full TCP
  socket; without an explicit flush, large uploads (e.g. a ~155 KB OpenCode
  request) stalled until the peer timed out. Regression tests model a writer
  that only drains on flush.
- **Kiri dev-tool preset ([#54](https://github.com/haioco/haiopass/issues/54)):** Settings → Dev Tool Proxy Presets gains a Kiri
  toggle. It configures Kiri's custom HTTP/HTTPS proxy (and passes it to new
  containers) through `kiri proxy set` when the daemon is reachable, or by
  writing `~/.kiri/proxy.json`, and restores the previous settings on
  disconnect.
- **Connection mode radio pills:** Settings now shows Proxy and Tunnel (TUN) as
  two side-by-side custom radio pills instead of a dropdown.
- **Tunnel mode (Linux beta):** Proxy/Tunnel switch on the home screen (synced with Settings)
  shows the active transport and readiness. While it is on, a TUN interface (`haio0`) with
  fake-IP DNS captures all traffic: allowlisted domains enter the HaioGate tunnel, everything
  else goes direct — apps and games that ignore the system proxy need no per-app launch and no
  manual proxy bridge. Linux only, IPv4 only. Ships in prerelease builds only: the release
  workflow marks tags containing `-` as GitHub prereleases, so a beta never becomes "latest" and
  never auto-updates stable installs.
- **Traffic and bandwidth meter:** the home card now shows live up/down rates and the total bytes
  carried this session (HTTP proxy, SOCKS5 and TUN traffic together), polled once a second while
  connected and hidden when disconnected.
- **No root app for tunnel mode:** the GUI keeps running as the normal user. Selecting Tunnel
  shows a short explanation, then the app raises the system administrator prompt (pkexec) and
  starts only a small `--tun-helper` process that owns the TUN device, routes, SO_MARK sockets
  and IP stack; it is driven over a private Unix socket and exits (restoring everything) when
  the tunnel stops or the app closes. Switching between Proxy and Tunnel while connected
  restarts the connection in the new mode.
- **Long model/SSE connections survive silence:** proxy and TUN relays closed
  idle TCP sessions after 5 minutes, which reset live model/API calls that were
  waiting for a long time-to-first-token (`ECONNRESET`). Default idle timeout is
  now 30 minutes (60 in gaming mode), and the HTTP proxy times out on
  inactivity instead of total connection duration.
- **Tunnel DNS-rotation and blip recovery:** the helper now refreshes the gate `/32`
  exception route whenever the pinned address disappears from DNS (checked periodically and
  after failed gate dials), routing the lookup through the marked upstream resolver so it
  cannot return a fake IP, and persists the new address for stop/crash cleanup. Gate dials
  use bounded retries with short backoff (7 attempts, 30 s total budget) so brief outages
  no longer reset apps with `ECONNRESET` immediately while a long outage still fails fast.
- **Concurrent-connection smoothing:** when an app opens many connections at once (parallel
  OpenCode sessions, browser tabs), the burst of new gate dials is now queued through a
  small limiter (8 handshakes at a time) instead of stampeding the gate, which used to refuse
  part of the burst at the SYN stage and reset those flows. Established streams are
  unaffected.
- **Reboot-safe DNS cleanup:** when the system uses the systemd-resolved stub, tunnel DNS is
  registered at runtime on the `haio0` link via `resolvectl` instead of editing
  `/etc/resolv.conf` — after a reboot or crash nothing points at the tunnel address. Other
  resolvers still use a backed-up `/etc/resolv.conf` that is restored on stop and cleaned up on
  the helper's next start. Routes, the fwmark rule, table 100 and the gate `/32` exception are
  restored on stop, on helper signals, on GUI socket EOF, and by the next helper start after a
  crash.

## 3.3.2 — 2026-12-21

- **Honest zero-traffic warning:** the tunnel can authenticate while
  browser/OS traffic never enters it (stale system proxy, another VPN or
  proxy extension owning the browser) and the app still showed
  "Connected". If the tunnel is authenticated but no real connection has
  passed through since this session started (after a 90-second grace
  period), the status now warns in amber instead of showing Connected.
- **Antigravity launch preset:** Settings → per-app routing gains a
  one-click Antigravity chip (Windows/macOS/Linux default paths). The
  backend already launches it with Chromium proxy flags and
  close-and-relaunch like other Electron apps.

## 3.3.1 — 2026-12-21

- **Google preset no longer breaks Gemini/Flow:** the one-click "Google web
  services" direct preset no longer adds `www.google.com`,
  `googleusercontent.com`, `gstatic.com` or `fonts.googleapis.com` — Google
  region-checked and image-loaded those from the Iranian IP, producing
  403 / "not available in your country" while the tunnel was healthy. The
  "Fix Google AI" card now removes all six tunnel-only hosts, and existing
  installs are cleaned once on startup (preset revision 3).
- **Renewed accounts refresh automatically:** after login, session restore
  or a completed in-app payment, the app re-applies the current portal
  config (fresh credentials swap into a running tunnel) instead of keeping
  the previously saved key. A manually pasted config is never replaced
  silently — the app shows a notice pointing at "Apply to app".

## 3.3.0 — 2026-12-19

- **Per-app routing:** Settings can now save applications and route only those
  apps through the proxy, with Chromium/Electron proxy flags for apps that
  ignore the system proxy. Running apps can be relaunched with the new route.
- Linux per-app routing supports AppImage, Flatpak and Snap installs as well as
  regular desktop entries.
- **Truthful health-failure messages:** the `health:failed` handler now shows
  the actual reason returned by the backend (`key rejected`, `server
  unreachable`, `proxy down`) instead of always saying «Tunnel unreachable —
  check your access key».
- **Portable Windows ZIP in every release:** each Windows build also ships a
  no-install `HaioBypass_<version>_{x64,x86}-portable.zip` (and the Win7-named
  variant) containing the binary and `START-HERE.txt`; the read-me teaches the
  mobile + SMS OTP login flow and the manual config fallback.
- Added `scripts/av-fp-report.sh` for per-release antivirus false-positive
  submissions (hashes + English submission text).
- **macOS never lies about being connected.** When the PAC/registry/gsettings
  takeover fails, `enable_proxy` now rolls back the tunnel and both local
  listeners and returns an `os_proxy_not_applied: …` error instead of leaving
  the UI green while no traffic is routed.
- The macOS elevation failure is classified: cancelled admin prompt (`-128`),
  blocked Automation permission (`-1743`), no login session (`-600`), otherwise
  the raw `osascript` reason. Each renders as an actionable sentence in Persian
  and English.
- `/status` and the support bundle report `osProxyApplied`; the UI treats
  `enabled + not applied` as failed rather than connected.

## 3.2.0 — 2026-12-06

Support-ticket follow-up: fewer «وصل است ولی سایتی باز نمی‌شود» reports, and
diagnostics that point at the real failing host.

- **First-run domain list:** enabling the proxy now waits up to 6 s for the real
  remote list when the cache is empty or older than 24 h, instead of serving
  only the small hardcoded fallback during the user's first test.
- **Fallback list is sanction-only:** AI, developer, cloud and game platforms
  that block Iranian IPs. Censored-but-not-sanctioned sites are deliberately
  excluded; the remote master list remains authoritative.
- **Domain coverage checker:** Settings → Diagnostics can answer whether a host
  is tunneled, bypassed, or not listed, and copies a ready-made support request
  for missing domains.
- **Truthful diagnostics:** `ports.*.available` no longer reports `false` just
  because the app itself holds the port; added `bindable` / `listeningByApp`
  and a `recentFailures` list (host, route, time) to the support bundle.
- **Fewer false alarms:** a failed health probe is retried once, and
  `health:failed` is emitted only after three consecutive confirmed failures
  (90 s) instead of two.
- **Fixed:** IPv6 literals in CONNECT targets (`[::1]`) are encoded correctly.
- **Fixed:** request heads up to 64 KiB are accepted; oversized heads get a
  proper `431 Request Header Fields Too Large` instead of a silent close
  (`ERR_EMPTY_RESPONSE`).
- Removed the dead GitHub domain-list fallback URL (404).
- 165 desktop tests pass; `cargo clippy -D warnings` and the frontend build are
  clean.

## 3.1.0 — 2026-12-02

- New `haiobypass-headless` binary: a GUI-free HTTP/SOCKS5 selective proxy for
  Linux servers. Reuses the desktop gate client, allowlist and failover logic
  with no Tauri/WebKit/GTK/keyring dependency (~9 MB).
- Commands: `run`, `start`, `stop`, `status`, `set-key`, `show-config`; CLI flags
  and `HAIO_*` env vars for ports, bind address, bypass list and config dir.
- Device-locked keys can be provisioned on a server with `--device-cert` /
  `--device-key` PEM files; desktop keys stay in the OS keyring.
- Proxy bind is configurable (loopback by default). LAN use requires an
  explicit `--bind 0.0.0.0`; the proxy has no built-in auth, so keep it private.
- Added `docs/HEADLESS.md`, `deploy/haiobypass-headless.service` and
  `deploy/env.example`. Release workflow now attaches the headless tarball.
- 62 headless tests pass; 163 desktop tests still pass; GUI Windows cross-check clean.

## 3.0.1 — 2026-12-02

- Windows 7/8 builds never receive the modern auto-update (Rust and WebView2
  dropped those systems). Prevents 2.x Win7 installs from being upgraded into
  a build that cannot start.
- No other behaviour changes.

## 3.0.0 — 2026-12-02

This release is the result of reviewing 188 support tickets from the last 30 days
(~70% of them HaioGate/desktop). The five largest failure clusters are fixed.

### Connection that tells the truth
- Added an end-to-end authentication probe: the app now opens a real request
  through the tunnel instead of only checking that a local port is listening.
- New states: **connected / verifying / key rejected / server unreachable /
  proxy down / no config**, each with a Persian explanation in the UI.
- Health probes no longer inflate the user's traffic counters.
- A stale "connected" badge is cleared when the config or port changes.

### Startup and ports (the `11032` ticket class)
- Single-instance guard: opening the app twice focuses the existing window
  instead of starting a second proxy.
- Automatic port fallback when the preferred port is taken (scans up to 200
  ports), persisted to the config and announced in the UI.
- Windows `winnat` excluded-range detection plus a «تعمیر شبکه» repair button.
- Fixed a leak where re-enabling the proxy left the old refresher and health
  monitor running.

### Google presets (Gemini / AI Studio)
- The «گوگل» preset no longer sends `accounts.google.com`, `apis.google.com`
  and `play.google.com` outside the tunnel.
- New «هوش مصنوعی گوگل» preset covers Gemini, AI Studio, Flow, NotebookLM and
  the Generative Language API.
- One-click repair card removes the old broken entries from existing configs,
  plus a one-time migration on first launch.
- Note: Flow keeps Google's own restrictions (personal Gmail account and
  supported country). Tunnelling only fixes the Iranian-IP sign-in path, not
  those account/region rules.

### Quota and subscription
- The home card shows a usage bar (used / total GB, percent) and days left.
- Red state at 100%, warning at 85%, with a **تمدید** button that opens the
  renewal packages.
- Only shown for the account/link that is actually configured.

### Run any app through the tunnel
- New «اجرای برنامه از تونل» section: launch Cursor, VS Code, Docker Desktop,
  a terminal, or any custom executable with the proxy environment set.
- This is proxy-based, not a TUN driver; apps that ignore proxy variables are
  still not covered.

### Gaming / UDP
- «حالت گیمینگ» toggle: up to 512 UDP associations and a 15-minute idle
  timeout (instead of 128 / 5 minutes).

### iPhone setup without a second user
- QR code of the **existing single access link**, with import steps for
  Streisand, Shadowrocket and Happ.
- Falls back to the link currently configured in the app, so manually pasted
  links and guest configs also produce a QR.

### Diagnostics and updates
- One-click diagnostics bundle (ports, probe state, domain list, counters) —
  passwords are never included.
- Updater now prefers `my.haio.ir/downloads/haiopass/latest.json` and falls back
  to GitHub.
- Added `publish-mirror.sh`, `smoke-downloads.sh` and a CI job that fails a
  release when a download link returns 404.

### Under the hood
- Removed the `trojan` naming from product code (`gate` module, `GateConfig`,
  `TunnelManager`, `access_url`). Only the wire scheme and config aliases remain
  for backward compatibility.
- Multi-user / member-management UI is disabled (`MULTI_USER_UI = false`); the
  service is single-link until the product decision changes.
- 163 Rust unit tests passing; clippy clean for new code.

### Known limitations
- Windows installers are **not code-signed yet** (SignPath pending), so
  SmartScreen may warn on first run.
- A real TUN driver is not part of this release.
- Windows 7 uses a separate legacy build; the modern 3.0 build targets
  Windows 10/11 x64.
- The download mirror is prepared but not deployed yet.

## 2.0.6 — 2026-11-04
Previous public release (SOCKS5 + UDP support line).

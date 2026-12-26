# HaioBypass

Selective anti-sanction tunnel for desktop: only the domains that **block Iranian IPs** go
through HaioGate; everything else stays direct. No full-device VPN, no browser extension needed.

[Download the latest release](https://github.com/haioco/haiopass/releases/latest) ·
[Haio panel](https://my.haio.ir) · [Anti-sanction service](https://haio.ir/تحریم-شکن/)

<p align="center">
  <img src="docs/screenshot.png" alt="HaioBypass home screen on macOS (dark theme)" width="440" />
</p>

<p align="center">
  <img src="docs/haio-logo.png" alt="Haio logo" width="120" />
</p>

---

## What it does

Many international services — Google AI (Gemini, AI Studio), GitHub, Docker Hub, npm, PyPI,
Cursor, Claude, cloud consoles and more — refuse requests from Iranian IP addresses. HaioBypass
routes **only those sanctioned destinations** through your HaioGate account and leaves all other
traffic (domestic sites, banking, streaming, and services that already work from Iran) untouched.

It is **not** a tool for Iranian-filtered services: YouTube, X, Instagram and similar are filtered
by Iran, not sanctioned, and are not the target of this product. If a domain is not in the
sanctioned list, it is not tunneled.

The rule is the same single access link you already have. One account = one link; there is no
second user or team seat.

## Features (3.0)

- **Honest connection state** — a real request is sent through the tunnel; the app reports
  connected / verifying / key rejected / server unreachable / proxy off, not just "port is open".
- **Self-healing ports** — one running instance; if `11032` is taken, the next free port is
  chosen automatically, with a one-click network repair for Windows reserved ranges.
- **Correct Google presets** — «Google web» and «Google AI» are separate; legacy configs are
  migrated automatically. (Flow keeps Google's own Gmail/country restrictions.)
- **Quota on the home screen** — used/total, percent, days left, renew button for the logged-in
  account.
- **Per-app routing** — save the apps you use through the tunnel and launch each with one click;
  Chromium/Electron apps get their proxy flags automatically and a running instance can be closed
  and relaunched, no driver required. Linux AppImage, Flatpak and Snap apps are supported.
- **Tunnel mode (beta, Linux)** — Proxy/Tunnel switch on the home screen (and Settings): a virtual
  interface captures all traffic, so even apps and games that ignore the system proxy follow the
  same allowlist — no per-app proxy launch, no manual proxy bridge. The app itself stays
  unprivileged; selecting Tunnel asks for the administrator password once and runs only a small
  tunnel helper with admin rights. IPv4 only. Beta builds ship as GitHub prereleases only and
  never auto-update stable installs.
- **Gaming mode** — more UDP associations and a 15-minute idle timeout for game traffic.
- **iPhone setup** — QR code of the existing single link for Streisand / Shadowrocket / Happ.
- **One-click diagnostics** — ports, probe state, domain list and logs, with the password never
  included.
- **Selective by design** — a domain allowlist decides what enters the tunnel; everything else is
  direct.
- **Dev-tool presets** — Gradle, Maven, npm, pip, git, Docker, Go, curl.
- **Tray, autostart, auto-update** — updates prefer `my.haio.ir` and fall back to GitHub.

## Platforms

| Platform | Status |
|---|---|
| Windows 10 / 11 x64 | Supported — NSIS installer / MSI |
| Windows 10 / 11 x86 (32-bit) | Build available, not yet runtime-verified |
| Windows 7 x64 | Separate `HaioBypassWin7` build; not runtime-verified. Auto-update is disabled on Win7/8 so a 2.x install is never upgraded into an incompatible build |
| macOS 11+ (Apple Silicon / Intel) | DMG, unsigned |
| Linux x86_64 | `.deb`, `.AppImage`, `.rpm` |
| Linux servers (headless) | `haiobypass-headless` — standalone binary, no GUI/GTK/WebKit; see [docs/HEADLESS.md](./docs/HEADLESS.md) |

All Windows/macOS builds are currently **unsigned** — SmartScreen/Gatekeeper may warn. Signing is
tracked in [SIGNPATH.md](./SIGNPATH.md); see [docs/PLATFORMS.md](./docs/PLATFORMS.md) for details.

## How it works

```
App / browser
   │  system proxy or proxy env
   ▼
HaioBypass local proxy (127.0.0.1:11032)
   │  domain allowlist match
   ├── sanctioned domain ──► HaioGate tunnel (TLS 443) ──► internet
   └── anything else ─────► direct
```

- The app configures the OS proxy (Windows registry, Linux gsettings/KDE, macOS `networksetup`),
  so browsers and proxy-aware apps follow the same rule.
- Non-proxy-aware apps can be launched from the app with `HTTP_PROXY` / `ALL_PROXY` set.
- No kernel driver is installed either way: proxy mode stays local listeners, and tunnel mode
  (Linux beta) runs a userspace IP stack over a TUN interface only while it is on. The GUI stays
  unprivileged; a helper process started through the system admin prompt (pkexec) owns the tunnel
  and restores routes and DNS on stop, on app exit, or if either process disappears. DNS is
  registered at runtime with systemd-resolved (`resolvectl`) when the stub resolver is in use, so
  no persistent `/etc/resolv.conf` edit survives a reboot; other setups fall back to a backed-up
  file that is restored. Apps that ignore proxy settings (some games and installers) are covered
  in tunnel mode; in proxy mode, launch them from the app instead.

## Getting started

1. Download the installer for your platform from
   [Releases](https://github.com/haioco/haiopass/releases/latest).
2. Sign in with your Haio account, or paste your existing access link.
3. Turn the tunnel on. The home card shows the real state and your remaining traffic.
4. If an app ignores the system proxy, use **Settings → Run app through tunnel**.

## Headless Linux servers

For servers, use `haiobypass-headless` — the same selective proxy without a GUI,
system tray or WebKit. It exposes an HTTP proxy (`:11032`) and SOCKS5 (`:11031`)
that you point your tools at, and it is shipped as a single ~9 MB binary.

```bash
cargo build --release -p haiobypass-headless
haiobypass-headless set-key          # paste your single access link
haiobypass-headless start            # background daemon (loopback)
haiobypass-headless status
curl -x http://127.0.0.1:11032 https://gemini.google.com
```

A systemd unit and example env file are in `deploy/`. Full CLI, LAN/security
and device-locked-key notes: [docs/HEADLESS.md](./docs/HEADLESS.md).

## Development

Requirements: Rust 1.77+, Node.js 20+, Tauri 2 prerequisites for your OS.

```bash
npm install
npm run tauri dev      # development
npm run tauri build    # installer for the current OS
```

Useful checks:

```bash
npm run build                 # frontend only
cargo test --lib              # Rust unit tests (in src-tauri)
cargo test -p haiobypass-headless   # headless tests
cargo build --release -p haiobypass-headless
cargo clippy --all-targets
bash scripts/smoke-downloads.sh   # release manifest/link check
```

Windows cross-build (QA only, unsigned):

```bash
npx tauri build --target x86_64-pc-windows-gnu --bundles nsis
```

## Project structure

```
src-tauri/src/
├── main.rs / lib.rs     # entry point, Tauri setup, AppState
├── app/                 # commands, events, proxy lifecycle
├── config/              # state storage + access-link parser
├── gate/                # HaioGate client (auth probe, dial, UDP)
├── proxy/               # HTTP CONNECT, SOCKS5, UDP, router, PAC
├── domains/             # allowlist fetch, normalize, fallback
├── osproxy/             # OS proxy configuration
├── appproxy/            # dev-tool presets
├── netfix.rs            # port fallback + Windows reserved ranges
├── health.rs            # connection state machine
├── portal/              # account, quota, device enrollment
├── device/              # device identity
├── updater.rs           # update checks (Win7 guarded)
├── tray.rs / autostart/
└── error.rs

src/
├── index.html
├── styles/style.css
└── scripts/  (main, portal, settings, i18n, theme, invoke)
```

## Docs

- [CHANGELOG.md](./CHANGELOG.md) — what changed in 3.0
- [docs/PLATFORMS.md](./docs/PLATFORMS.md) — support matrix and signing status
- [docs/DOWNLOADS.md](./docs/DOWNLOADS.md) — release mirror layout
- [docs/QA-WINDOWS.md](./docs/QA-WINDOWS.md) — Windows test procedure and results
- [PLAN-HAIOGATE-30D-TICKETS.md](./PLAN-HAIOGATE-30D-TICKETS.md) — the ticket review behind 3.0

## License

MIT — see [LICENSE](./LICENSE). Windows/macOS release signing is planned through the
[SignPath Foundation](https://signpath.org) open-source program; until it is enabled, installers
are unsigned.

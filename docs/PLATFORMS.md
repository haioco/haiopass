# Platform support matrix

Updated: 2026-12-01 · app 5.0.0

| Platform | Status | Artifact | Verification |
|---|---|---|---|
| Windows 10/11 x64 | **Supported** | `HaioBypass_x.y.z_x64-setup.exe` (NSIS) | Installed and exercised on Windows 10 Enterprise LTSC 19044.1288: tunnel 204, single instance, WebView2 present |
| Windows 7 x64 | Best effort | NSIS built with `src-tauri/tauri.win7.conf.json` | CI build only; `kernel32!GetSystemTimePreciseAsFileTime` crash reported on the old line — do not advertise as supported |
| Windows x86 (32-bit) | Build only | CI `i686-pc-windows-msvc` | Not shipped, not tested. Decide before selling: either publish or state "64-bit only" in the panel |
| macOS 11+ Apple Silicon | Supported (unsigned builds only) | `.app` / `.dmg` from CI | Compiles; no notarization yet, so Gatekeeper warns |
| macOS 11+ Intel | Supported (unsigned builds only) | `.app` from CI | Compiles in CI |
| Linux x86_64 | Supported | `.deb` | Built and run on Debian/Ubuntu: 204 through HTTP and SOCKS5 |
| Windows ARM64 | Not built | — | Would need `aarch64-pc-windows-msvc` + WebView2 ARM runtime |

## Signing

Nothing is code-signed today. The release workflow signs only when
`SIGNPATH_ENABLED=true` and the SignPath project is configured. Until then:

- SmartScreen shows "Unknown publisher".
- Some AV engines quarantine the installer. See `AV-FP-SUBMISSIONS.md`.

## What CI does (and does not)

`.github/workflows/platform-matrix.yml` builds, on demand and on tags:

- Windows x64 and x86 NSIS installers
- macOS aarch64 and x86_64 `.app` bundles
- Windows 7 override build (`continue-on-error`)

It does **not** sign, notarize or publish. Artifacts are QA-only.

## TUN / per-app routing

There is no TUN driver in this app. Per-app routing is implemented by launching
the target application with `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` pointing at the
local listener (Settings → «اجرای برنامه از تونل»). Apps that ignore proxy
environment variables (some Electron builds, games) still need a system-wide
TUN, which needs a signed kernel driver and admin rights — out of scope for this
release and not promised in the UI.

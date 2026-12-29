# Platform support matrix

Updated: 2026-12-21 · app 3.3.2

| Platform | Status | Artifact | Verification |
|---|---|---|---|
| Windows 10/11 x64 | **Supported** | `HaioBypass_x.y.z_x64-setup.exe` (NSIS) | Installed and exercised on Windows 10 Enterprise LTSC 19044.1288: tunnel 204, single instance, WebView2 present |
| Windows 7 x64 | **Not working — mislabeled** | `HaioBypassWin7_*_x64-setup.exe` is built with the same Rust stable toolchain as Win10 and imports `kernel32!GetSystemTimePreciseAsFileTime`, `bcryptprimitives.dll` and `api-ms-win-core-synch-l1-2-0.dll`, all Windows 8+; it aborts at load with `GetSystemTimePreciseAsFileTime could not be located in KERNEL32.dll` | A real Win7 build needs Rust ≤1.77 (dropped in 1.78) or a patched std; tracked in issue #30 |
| Windows x86 (32-bit) | **Supported** (Windows 10/11 only) | `HaioBypass_x.y.z_x86-setup.exe` (NSIS) | Published by `release.yml` since the win10-x86 matrix row; no Win7 API compatibility (see below) |
| macOS 11+ Apple Silicon | Supported (unsigned, not notarized) | `HaioBypass_x.y.z_aarch64.dmg` from the release | Compiles; Gatekeeper reports "damaged" until the quarantine flag is removed (see Signing) |
| macOS 11+ Intel | Supported (unsigned, not notarized) | `HaioBypass_x.y.z_x64.dmg` from the release | Compiles; same Gatekeeper quarantine workaround |
| Linux x86_64 | Supported | `.deb` | Built and run on Debian/Ubuntu: 204 through HTTP and SOCKS5 |
| Windows ARM64 | Not built | — | Would need `aarch64-pc-windows-msvc` + WebView2 ARM runtime |

## Signing

Nothing is code-signed today. The release workflow signs only when
`SIGNPATH_ENABLED=true` and the SignPath project is configured. Until then:

- SmartScreen shows "Unknown publisher".
- Some AV engines quarantine the installer. See `AV-FP-SUBMISSIONS.md`.
- **macOS:** the `.app` carries only the linker's ad-hoc signature (no
  `_CodeSignature`, no Developer ID, no notarization), so a downloaded copy hits
  *"HaioBypass is damaged and can't be opened. You should move it to the Trash."*
  The file is fine — the quarantine flag must be cleared once:

  ```bash
  sudo xattr -dr com.apple.quarantine /Applications/HaioBypass.app
  ```

  The panel download center shows this command on the macOS tab
  (`frontend/src/features/haiogate/components/download-center.tsx`). The real fix
  is a Developer ID certificate plus `APPLE_ID`/`APPLE_TEAM_ID` notarization in
  `release.yml`.

## State honesty on macOS 14+

On macOS 15+ `networksetup -setautoproxyurl` needs root, so enabling the proxy
shows a single administrator-password prompt (via `osascript`). Two things can go
wrong, and both used to end as a green «Connected» badge with no traffic:

- **The prompt is cancelled** — `osascript` exits with `-128`.
- **macOS blocks the prompt** (Automation permission) — `osascript` exits with
  `-1743`; the app must be allowed in System Settings → Privacy & Security →
  Automation.

Since 3.2.0 the app verifies the PAC by reading `networksetup
-getautoproxyurl` back. If the takeover did not land, `enable_proxy` now tears
down the tunnel and the local listeners and fails with an
`os_proxy_not_applied: …` error; the UI shows the cause (cancelled prompt,
blocked permission, or the raw reason) instead of a false «Connected». The
support bundle and `/status` also carry `osProxyApplied`.

Builds older than 3.2.0 do not have the `-2741` AppleScript quoting fix, so their
elevation prompt fails silently on macOS 15/26 — never hand out 2.0.6 or 4.0.0
DMGs to Mac users.

## What CI does (and does not)

`.github/workflows/platform-matrix.yml` builds, on demand and on tags:

- Windows x64 and x86 NSIS installers
- macOS aarch64 and x86_64 `.app` bundles
- Windows 7 override build (`continue-on-error`)

It does **not** sign, notarize or publish. Artifacts are QA-only.

## TUN / per-app routing

There is no TUN driver in this app. Per-app routing is implemented by launching
the target application with `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` pointing at the
local listener (Settings → «مسیریابی برنامه‌ها»). Saved apps live in
`state.json` (`perAppApps`) and can be added with the file picker, by pasting a
path, or by picking a running process.

Chromium/Electron targets (`chrome`, `msedge`, `code`, `cursor`, `antigravity`,
`kiro`, a bundled `resources/app.asar`, …) additionally receive
`--proxy-server=http://127.0.0.1:<http port>`, because their network stack
ignores the environment variables.

Already-running apps: Electron is single-instance, so relaunching a running app
only focuses the old window and silently keeps its old network settings. The
launcher detects the running process tree and offers «بستن و اجرای مجدد»;
confirming it stops the app and everything it started (helper processes and
language servers included) before launching it again with the proxy.

Linux packages: a `.AppImage` is saved by its real file path (the `APPIMAGE`
variable) instead of the ephemeral `/tmp/.mount_*` path. Flatpak and Snap apps
are saved by their sandbox id/name and launched with `flatpak run` / `snap run`,
because their inner executable is not runnable from the host. A running-apps
pick fills the kind automatically; typing a path by hand always means an
executable. If auto-detection misses an Electron build (common for AppImages),
the «Force Chromium proxy flag» checkbox passes `--proxy-server` explicitly.

Limits: this is launch-time configuration. Helper processes an app starts on
its own (Node language servers, updater daemons) inherit the environment
variables but not the Chromium flag. Transparent per-process capture of
arbitrary processes needs a signed TUN/WFP driver with admin rights — out of
scope for this release and not promised in the UI.

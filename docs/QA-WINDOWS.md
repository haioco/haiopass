# Windows QA — HaioGate desktop

Purpose: prove a freshly built binary installs, starts, binds a proxy, and moves
real traffic through the HaioGate tunnel on a clean Windows 10 machine.

## 1. Build the artifact

```bash
npm run build
cargo build --release --target x86_64-pc-windows-gnu
# or, for a native MSI/NSIS installer:
npx tauri build --target x86_64-pc-windows-msvc
```

Artifacts:

- `src-tauri/target/<target>/release/haio-bypass.exe` (portable)
- `src-tauri/target/<target>/release/bundle/nsis/*-setup.exe` (installer)

## 2. Clean Windows 10 VM

1. Create a `cloud-desktop` app with the Dockurr Windows image:
   `VERSION=https://nexus.haiocloud.com/repository/isos/windows/win10x64.iso`,
   `KVM=Y`, `USER_PORTS=8006`, 2 CPU / 4 GB / 64 GB.
2. Publish port `8006` (service `windows`) and open the generated URL — that is
   the noVNC console.
3. When Windows finishes installing, open `\\host.lan\Data` and run
   `Install-Agent.bat` (staged with `windows.agent_installer`), then confirm
   `windows.agent_status` reports `online`.

## 3. Install HaioGate

1. Copy the portable exe or the NSIS installer into Windows (shared folder,
   download from the mirror, or `windows.files.write` once the agent is up).
2. Run it **without** disabling Defender. Expected: publisher is Haio, no
   SmartScreen "Unknown publisher" wall (after signing is enabled).
3. Log in / import the existing single access link. Multi-user is out of scope:
   one account, one link.

## 4. Functional checks

| Check | How | Pass |
|---|---|---|
| App starts once | Launch twice | Second launch focuses the existing window, no second proxy |
| Port self-heals | Hold 11032 with a PowerShell `TcpListener` (or another app), start | App picks 11033+, shows a notice, proxy works |
| Honest state | Stop the tunnel server route / use an expired key | UI says «حجم تمام شده» / «کلید نامعتبر» / «مسیر بین‌الملل», not a green Connected |
| Real traffic | `curl -x http://127.0.0.1:<port> https://www.gstatic.com/generate_204 -o NUL -w "%{http_code}"` | `204` |
| Gemini preset | Apply «هوش مصنوعی گوگل», open gemini.google.com | Sign-in works, no 403 |
| Diagnostics | Settings → «کپی گزارش تشخیصی» | JSON written, no password field, ports/state present |
| Repair network | Settings → «تعمیر شبکه» | winnat restarted, port released (needs an elevated app; unelevated must show the clear "elevation required" error, never a silent failure) |
| Updater | Point the manifest at a newer version | Passive download, no dialog, installs on exit |

### Automated probe

`scripts/qa-windows.ps1` collects the machine and app facts in one JSON file and
prints it. Copy it to the VM, then:

```powershell
powershell -ExecutionPolicy Bypass -File C:\qa\qa-windows.ps1
Get-Content C:\qa\qa-report.json
```

It records OS build, WebView2 presence, exe hashes, the state shape (never the
password), listeners, proxy HTTP codes, diagnostics files and Defender
detections for the app.

## 5. Evidence to attach to the task

- `windows.system_info` output (build number proves Windows 10).
- Screenshot of the app in Connected state with a non-zero tunneled count.
- `curl` result and the diagnostics JSON.
- Installer/portable SHA-256.

## Known limits on a cross-built binary

`x86_64-pc-windows-gnu` produces a working exe for smoke testing, but release
artifacts must be built on `windows-latest` with MSVC and signed (SignPath). The
GNU build is for QA, not for the download page.

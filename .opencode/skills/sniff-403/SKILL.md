---
name: sniff-403
description: Use when the user needs to find domains returning HTTP 403 from an app, to discover which domains need adding to the HaioBypass domains.txt. Runs the app through mitmproxy, captures all 403 responses, and lists unique domains.
---

# sniff-403 — Capture 403 domains from any app

Use this skill when the user wants to discover which domains an app contacts that return **HTTP 403**, so they can be added to `tools.haiocloud.com/domains.txt`.

## Prerequisites

```bash
pip install mitmproxy
```

## Tool location

`scripts/sniff-403.py` — cross-platform Python CLI tool + mitmproxy addon.
`scripts/sniff-403.sh` — Linux convenience wrapper.

## Usage

### Quick mode — capture hostnames (no TLS decryption)
```bash
./scripts/sniff-403.sh <command>
# Example:
./scripts/sniff-403.sh firefox
```

### GUI apps (snap/flatpak)
Snap/flatpak apps are auto-detected. Use `--duration` to keep sniffing after the app detaches:
```bash
./scripts/sniff-403.sh --decrypt --proxy direct --duration 30 code
```
This sniffs VSCode's traffic for 30 seconds.

### Full mode — capture actual 403 status codes (with TLS decryption)
First, install the mitmproxy CA cert so it can decrypt HTTPS:
```bash
sudo cp ~/.mitmproxy/mitmproxy-ca-cert.pem /usr/local/share/ca-certificates/
sudo update-ca-certificates
```

Then run:
```bash
./scripts/sniff-403.sh --decrypt <command>
# Example:
./scripts/sniff-403.sh --decrypt firefox
```

### Advanced options
```bash
# Route through a different upstream proxy
./scripts/sniff-403.sh --proxy socks5://127.0.0.1:11031 ./my-app

# Bypass upstream proxy entirely
./scripts/sniff-403.sh --proxy direct ./my-app

# Change local listen port
./scripts/sniff-403.sh --port 9090 "curl https://example.com"

# Keep sniffing after GUI app detaches (snap/flatpak)
./scripts/sniff-403.sh --duration 30 code
```

## How it works

```
[App] → proxychains*/HTTP_PROXY → [mitmdump :8081] → [upstream/Trojan proxy] → internet
                                         ↓
                                  request() + response() hooks
                                  captures all domains + 403 status codes
                                  writes to ~/.haiobypass/403-domains.txt
```

\* Snap/flatpak apps are auto-detected and use HTTP_PROXY env vars instead of proxychains.

1. Starts `mitmdump` on a local port (default 8081)
2. Routes target app through it via `proxychains` (or `HTTP_PROXY` env var for snap/flatpak/Windows)
3. The mitmproxy addon (`sniff-403.py` loaded with `-s`) hooks `request()` and `response()`
4. All request hostnames are logged live; 403 responses are saved to `~/.haiobypass/403-domains.txt`
5. On shutdown, prints the full list with a ready-to-run command to add them via the add-domains skill

## Output

```
[>>>] GET api.github.com
[>>>] POST mobile.events.data.microsoft.com
[403] https://api.github.com/copilot_internal/v2/token
[403] https://api.individual.githubcopilot.com/models
...

=== 403 Domains (2) ===
  api.github.com
  api.individual.githubcopilot.com

=== All domains (13) ===
       169.254.169.254
       ai-gateway.vercel.sh
 [403] api.github.com
 [403] api.individual.githubcopilot.com
       configs.gitkraken.dev
       copilot-telemetry.githubusercontent.com
       ...

---END---

Saved to: /home/devcloud/.haiobypass/403-domains.txt

Run this to add them to tools.haiocloud.com/domains.txt:
  python .opencode/skills/add-domains/add-domains.py api.github.com api.individual.githubcopilot.com
```

## Follow-up

After the 403 domains are captured, switch to the **add-domains** skill to:
1. SSH into `tools.haiocloud.com` and prepend the domains
2. Remove comments and duplicates
3. Sync to `tahrim.haiocloud.com`

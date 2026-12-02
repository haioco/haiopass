# HaioBypass Headless (Linux servers)

A GUI-free HTTP/SOCKS5 selective proxy for Linux servers. It uses the exact same
gate client, allowlist and failover logic as the desktop app, but ships as a
single static-ish Rust binary with **no GTK, WebKit, X11 or keyring dependency**.

```
curl ──HTTP proxy──► haiobypass-headless ──allowlisted?──yes──► HaioGate ──► internet
                                              └──no────────────► direct
```

It does **not** take over the OS network stack: point individual tools at the
proxy with `--proxy`, `HTTP_PROXY`, `ALL_PROXY`, npm/pip/git config, etc. There
is no TUN device and no GUI.

## Build

```bash
cargo build --release -p haiobypass-headless
install -m 755 target/release/haiobypass-headless /usr/local/bin/haiobypass-headless
```

Verified: `ldd` shows only libc/libm/libgcc/libvdso — no desktop libraries.
The release binary is ~9 MB.

## Quick start

```bash
# 1. Save your single access link (never appears in shell history with the password)
haiobypass-headless set-key 'haio://PASSWORD@gate.example.com:443?sni=example.com'
# Enter the key interactively instead — recommended:
haiobypass-headless set-key

# 2. Show what would run (does not start the proxy)
haiobypass-headless show-config

# 3. Start as a background daemon (loopback only by default)
haiobypass-headless start

# 4. Check it
haiobypass-headless status
curl -x http://127.0.0.1:11032 https://gemini.google.com

# 5. Stop
haiobypass-headless stop
```

Default ports: **HTTP 11032**, **SOCKS5 11031** — the same ports as the desktop
app, so an existing link/config carries over. Only domains in the sanctioned
allowlist are tunneled; everything else goes direct.

### Foreground / service mode

For systemd, Docker or a terminal you can run in the foreground:

```bash
haiobypass-headless run
```

`run` writes a PID file, handles `SIGTERM`/`SIGINT`, and shuts the proxies down
cleanly. `start` is just `run` detached, with logs in
`~/.haiobypass/headless.log`.

## Commands

| Command | Description |
|---|---|
| `run` | Run in the foreground (service mode). |
| `start` | Detach and run in the background. Log: `<config>/headless.log`. |
| `stop` | SIGTERM the PID file, then SIGKILL after 5s if needed. |
| `status` | Show whether the daemon is running, its PID and the ports. |
| `set-key [URL]` | Save an access link. With no URL, prompts on stdin so the password is never in `ps`/history. |
| `show-config` | Show config dir, saved ports/bypass list, masked key. |
| `help` | Full option list. |

Options accepted by `run`/`start`:

```
-c, --config <DIR>    Config directory (default ~/.haiobypass)
--access-url <URL>    Access key; overrides the saved one for this run
--http-port <N>       HTTP proxy port (default 11032)
--socks-port <N>      SOCKS5 port (default 11031)
--bind <ADDR>         Listen address (default 127.0.0.1; 0.0.0.0 for LAN)
--bypass <A,B>        Extra direct domains (repeatable / comma separated)
--pid-file <PATH>     PID file location
--log-level <LVL>     trace|debug|info|warn|error (default info)
--device-cert <PEM>   Leaf certificate for a device-locked key
--device-key <PEM>    Matching private key (PKCS#8 PEM)
--device-id <ID>      Identity id for the PEM pair (default p_headless)
--no-fetch            Skip remote domain fetch; use cache/fallback list
```

Environment variables (CLI wins): `HAIO_CONFIG_DIR`, `HAIO_ACCESS_URL`,
`HAIO_HTTP_PORT`, `HAIO_SOCKS_PORT`, `HAIO_BIND`, `HAIO_BYPASS`,
`HAIO_PID_FILE`, `HAIO_LOG_LEVEL`, `HAIO_NO_FETCH=1`, `HAIO_DEVICE_CERT`,
`HAIO_DEVICE_KEY`, `HAIO_DEVICE_ID`, `RUST_LOG`.

### Device-locked keys

HaioGate account links carry a `device_identity_id`; the desktop app keeps the
matching private key in the OS keyring, which a server does not have. Export
the PEM pair from the desktop (or your provisioning system) and pass both:

```bash
HAIO_DEVICE_CERT=/etc/haiobypass/device.crt \
HAIO_DEVICE_KEY=/etc/haiobypass/device.key \
HAIO_DEVICE_ID=p_server1 \
  haiobypass-headless start
```

The key is read into memory at startup and is never written to the config dir.
A plain password link needs none of this.

## Serving a LAN / other machines

By default the proxy listens on `127.0.0.1` only. To let other machines on the
network use it:

```bash
haiobypass-headless start --bind 0.0.0.0
```

**This proxy has no built-in authentication.** Anyone who can reach the port
can use your traffic quota. Keep it behind a firewall/VPN, or restrict it to a
private interface (`--bind 10.0.0.5`), and never expose it to the public
internet without an authenticating reverse proxy in front.

Clients then use `http://SERVER:11032` and `socks5h://SERVER:11031`.

## systemd

See `deploy/haiobypass-headless.service`. Quick install:

```bash
install -m 644 deploy/haiobypass-headless.service /etc/systemd/system/
install -m 600 /etc/haiobypass/env.example /etc/haiobypass/env   # set HAIO_ACCESS_URL
systemctl daemon-reload
systemctl enable --now haiobypass-headless
systemctl status haiobypass-headless
journalctl -u haiobypass-headless -f
```

The unit runs `run` in the foreground with `EnvironmentFile=`, restarts on
failure, and never puts the password in the process command line.

## Troubleshooting

- **`No access key saved`** — run `set-key` first, or pass `--access-url`.
- **`--device-cert and --device-key must be given together`** — supply both,
  or omit both for a password link.
- **`address already in use`** — change `--http-port`/`--socks-port`, or stop the
  desktop app; it uses the same defaults.
- **Domains not tunneling** — check `show-config` and the domain list. A domain
  not in the allowlist is intentionally direct. Use `--no-fetch` only when you
  know the cached list is current.
- **`key rejected` in logs** — the access link is wrong or expired, or (for a
  device-locked key) the PEM pair/id does not match the server.

## Limits

- No GUI, no auto-update, no OS proxy takeover, no QR code, no TUN.
- Single link only — multi-user stays disabled.
- The domain allowlist is shared with the desktop app; it is fetched from the
  same endpoint at startup and refreshed hourly.
- `start`/`stop` manage one instance per config dir.

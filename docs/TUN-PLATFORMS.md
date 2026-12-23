# TUN mode on every desktop platform

Status: plan. The v3.4.0-4 beta ships TUN on Linux only; on Windows and macOS
`TunService::start` refuses with a clear error and proxy mode keeps working.

## Why it is Linux-only today

| Concern | Linux (shipped) | Windows (planned) | macOS (planned) |
|---|---|---|---|
| Device | `/dev/net/tun` via `tun` crate | WinTun driver via `tun` crate (`wintun` feature, `wintun.dll` next to the exe) | `utun*` via `tun` crate (built in) |
| Address | `ip addr replace 10.231.231.2/30 dev haio0` | `netsh interface ip set address name="haio0" static 10.231.231.2 255.255.255.252` | `ifconfig utunN 10.231.231.2 10.231.231.1 netmask 255.255.255.252` |
| Default route | `ip route replace default dev haio0` (point-to-point) | `netsh interface ipv4 add route 0.0.0.0/0 "haio0" 0.0.0.0 metric=1` | `route add -net 0.0.0.0/1 -interface utunN` + `route add -net 128.0.0.0/1 -interface utunN` (two /1 routes beat the default) |
| Original default | table 100 + `ip rule fwmark 1` | remembered via `Get-NetRoute`/`route print`; direct sockets pinned to the physical interface instead of a mark | remembered via `route -n get default` |
| Loop avoidance for the engine's own sockets | `SO_MARK=1` + policy rule | no `SO_MARK`: `IP_UNICAST_IF` (interface index of the physical uplink) on every outbound socket | no `SO_MARK`: `IP_BOUND_IF` with the physical interface index |
| Gate server exception | `/32` via original gateway | same, via the physical gateway | same, via the physical gateway |
| DNS capture | `resolvectl dns haio0 …` (runtime, reboot-safe) else resolv.conf takeover | `netsh interface ipv4 set dnsservers name="haio0" static 10.231.231.1 primary` (interface-scoped, removed with the adapter) | `scutil` with a `State:/Network/Service/haiobypass/DNS` entry, removed on stop |
| Elevation | `pkexec` launches the helper | UAC: relaunch with `ShellExecuteW(..., "runas", ...)` or a scheduled task; helper talks over a named pipe | `osascript -e 'do shell script … with administrator privileges'` or a launchd helper; helper over a Unix socket |
| Helper protocol | newline JSON over a Unix socket, peer uid 0 | same JSON over a named pipe (`\\.\pipe\haiobypass-tun`) or loopback TCP with a random token | same JSON over a Unix socket |

The engine itself (`ipstack`, fake-IP DNS, router decision, gate dialing) is
platform independent and already works on any OS; only the four items in the
table change.

## File layout

```
src-tauri/src/tun/
  mod.rs          # engine (unchanged), cfg per platform
  dns.rs          # unchanged
  fakeip.rs       # unchanged
  helper.rs       # protocol + helper entry (cfg per platform)
  controller.rs   # GUI side (cfg per platform)
  routes/
    mod.rs        # re-exports the platform module
    linux.rs      # today's routes.rs, moved verbatim
    windows.rs    # new
    macos.rs      # new
```

## Stages (each stage is its own commit, pushed to main, CI-verified)

1. **Platform split, no behaviour change** — move `routes.rs` into
   `routes/linux.rs`, add `routes/windows.rs` / `routes/macos.rs` that return
   `Err("tunnel mode is not available on this platform yet")`, and make
   `mod.rs`, `helper.rs`, `controller.rs` gate only the Linux specifics.
   The app still refuses TUN off Linux but every target compiles.
2. **Windows device + routes** — WinTun device (`tun` crate `wintun` feature,
   ship `wintun.dll` as a Tauri resource), address/route/DNS via `netsh`,
   save/restore of the original route, `IP_UNICAST_IF` for direct sockets.
3. **Windows helper + UAC** — named-pipe protocol, `runas` elevation, helper
   restores routes on socket EOF / signal, stale cleanup at start.
4. **macOS device + routes** — `utun`, two /1 routes, `scutil` DNS,
   `IP_BOUND_IF` for direct sockets, restore on stop.
5. **macOS helper** — privileged launch, Unix socket, restore.
6. **Beta release** — bump to the next numeric prerelease (e.g. `3.4.0-3`),
   tag `v3.4.0-3`; `release.yml` already turns `-` tags into prereleases
   (never GitHub latest). Only after all six CI builds and the headless job
   are green.

## Testing

- Unit tests: route parsing per OS (pure functions over command output),
  `IP_UNICAST_IF` / `IP_BOUND_IF` argument building.
- CI: the Platform matrix workflow compiles every target on push; the
  Release workflow builds the bundles on a tag.
- Live: Linux on the dev laptop; Windows can be tested on the Windows VM on
  HaioFlash (the superapp VM, per the user); macOS still needs a real machine
  before the beta is announced as multi-platform.

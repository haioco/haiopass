# TUN mode on every desktop platform

Status: implemented in the v3.4.0-11 beta (Linux, Windows, macOS).

## Why TUN exists

Apps and games that ignore the system proxy / environment variables still
route selectively: allowlisted (sanctioned) domains go through HaioGate,
everything else goes direct. No per-app proxy launch or ProxyBridge needed.

## Per-platform mapping

| Concern | Linux | Windows | macOS |
|---|---|---|---|
| Device | `/dev/net/tun` via `tun` crate | WinTun via `tun` crate (`wintun.dll` embedded by `build.rs`, written to the config dir) | `utun*` via `tun` crate (kernel picks the unit) |
| Address | `ip addr replace 10.231.231.2/30 dev haio0` | `netsh interface ipv4 set address name=haio0 static 10.231.231.2 255.255.255.252` + interface metric 1 | `ifconfig utunN inet 10.231.231.2 10.231.231.1 netmask 255.255.255.252 up` |
| Default takeover | `ip route replace default dev haio0` (point-to-point) | two `/1` routes (`0.0.0.0/1`, `128.0.0.0/1`) on the TUN interface via `New-NetRoute` | two `/1` routes via `route add -net 0.0.0.0/1 -interface utunN` (+ `128.0.0.0/1`) |
| Original default | kept in table 100 (`ip rule fwmark 1`) | captured from `Get-NetRoute 0.0.0.0/0`; original gateway/interface saved | captured from `route -n get default`; original interface index saved |
| Loop avoidance | `SO_MARK=1` + policy rule | `IP_UNICAST_IF` (physical interface index, network byte order) on every engine socket | `IP_BOUND_IF` (physical interface index) on every engine socket |
| Gate exception | `/32` via original gateway | `/32` route via original gateway/interface | `/32` host route via original gateway (`route add -host`) |
| DNS capture | `resolvectl` (systemd-resolved runtime link DNS) else `/etc/resolv.conf` takeover | TUN adapter DNS via `netsh` + NRPT rule (`.` → 10.231.231.1, comment `haiobypass-tun`) | `scutil` DynamicStore `State:/Network/Service/haiobypass/DNS` (SupplementalMatchDomains `*`) |
| Elevation | `pkexec` launches the same executable with `--tun-helper` | UAC via `ShellExecuteW("runas")`; helper reconnects over loopback TCP with a random per-launch token | `osascript` `do shell script ... with administrator privileges` |
| Stale cleanup | persisted `tun-routes.json`, `cleanup_stale()` on helper start | persisted `tun-routes.json`, NRPT + routes removed, adapter removed | persisted `tun-routes.json`, scutil DNS key + routes removed |

The GUI process stays unprivileged on all three platforms; only the helper
executable elevated on demand performs privileged work. Closing or killing the
GUI closes the helper's control socket, and the helper restores routes/DNS on
shutdown, signal, or socket EOF. The helper is launched as the same
binary with `--tun-helper <endpoint> <config-dir> [token]`.

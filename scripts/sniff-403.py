#!/usr/bin/env python3
"""
sniff-403.py — Run an app through mitmproxy and capture all 403-response domains.

Captures domains that return HTTP 403 so they can be added to domains.txt
for the HaioBypass proxy bypass list.

Usage (CLI tool):
    python sniff-403.py [--decrypt] [--proxy URL] [--port PORT] <command>

    --decrypt       Enable TLS decryption (requires mitmproxy CA cert installed)
    --proxy URL     Upstream proxy (default: socks5://127.0.0.1:10808)
                    Use 'direct' to bypass any upstream proxy
    --port PORT     Local mitmproxy listen port (default: 8081)

    Examples:
        python sniff-403.py firefox
        python sniff-403.py --decrypt "curl https://example.com"
        python sniff-403.py --proxy direct ./my-app
        python sniff-403.py --proxy socks5://127.0.0.1:11031 "./my-app --debug"

Usage (mitmproxy addon, loaded with -s):
    mitmdump -q --mode upstream:socks5://127.0.0.1:10808 -s sniff-403.py

    Environment variables:
        SNIFF_403_OUTPUT   Path to save unique 403 domains (one per line)

Requires:
    - mitmproxy (pip install mitmproxy)
    - proxychains (Linux) — optional, falls back to HTTP_PROXY env var
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

# ===================================================================
# MITMPROXY ADDON
# These hooks are auto-detected when loaded with: mitmdump -s sniff-403.py
# ===================================================================

_403_domains: set[str] = set()
_all_domains: set[str] = set()
_out_path: str = ""

# We need to use the mitmproxy type hints only when available
try:
    from mitmproxy import http
except ImportError:
    pass


def request(flow) -> None:
    host = flow.request.pretty_host
    if host and host not in _all_domains:
        _all_domains.add(host)
        print(f"[>>>] {flow.request.method} {host}", flush=True)


def response(flow) -> None:
    host = flow.request.pretty_host
    status = flow.response.status_code
    if host and host not in _all_domains:
        _all_domains.add(host)
    if status == 403:
        url = flow.request.pretty_url
        if host not in _403_domains:
            _403_domains.add(host)
            msg = f"[403] {url}"
            print(msg, flush=True)
            if _out_path:
                try:
                    Path(_out_path).parent.mkdir(parents=True, exist_ok=True)
                    with open(_out_path, "a") as f:
                        f.write(f"{host}\n")
                except OSError:
                    pass


def done() -> None:
    if _403_domains:
        print(f"\n=== 403 Domains ({len(_403_domains)}) ===", flush=True)
        for d in sorted(_403_domains):
            print(f"  {d}", flush=True)
    if _all_domains:
        print(f"\n=== All domains ({len(_all_domains)}) ===", flush=True)
        for d in sorted(_all_domains):
            marker = " [403]" if d in _403_domains else "      "
            print(f"{marker} {d}", flush=True)
    print("\n---END---", flush=True)


# ===================================================================
# CLI TOOL
# ===================================================================


def _read_env() -> None:
    global _out_path
    _out_path = os.environ.get("SNIFF_403_OUTPUT", "")


# Read env at import time so the addon picks it up
_read_env()


def find_mitmdump() -> list[str] | str | None:
    for name in ["mitmdump", "mitmdump.exe"]:
        try:
            subprocess.run([name, "--version"], capture_output=True, check=True)
            return name
        except (FileNotFoundError, subprocess.CalledProcessError):
            continue
    try:
        import mitmproxy  # noqa: F401
        return [sys.executable, "-m", "mitmproxy.tools.main", "dump"]
    except ImportError:
        return None


def find_proxychains() -> str | None:
    for name in ["proxychains4", "proxychains"]:
        if subprocess.run(["which", name], capture_output=True).returncode == 0:
            return name
    return None


def proxychains_supports_f() -> bool:
    return find_proxychains() == "proxychains4"


def is_snap_or_flatpak(cmd: list[str]) -> bool:
    binary = cmd[0] if cmd else ""
    if not binary:
        return False
    try:
        resolved = subprocess.run(["which", binary], capture_output=True, text=True).stdout.strip()
        if "/snap/bin/" in resolved:
            return True
        if "/var/lib/flatpak" in resolved:
            return True
        if binary == "flatpak" or binary.startswith("flatpak "):
            return True
    except Exception:
        pass
    return os.path.exists("/snap/bin/" + binary)


def create_proxychains_config(port: int) -> str:
    content = f"""strict_chain
quiet_mode
tcp_read_time_out 15000
tcp_connect_time_out 8000

[ProxyList]
http 127.0.0.1 {port}
"""
    f = tempfile.NamedTemporaryFile(mode="w", suffix=".conf", delete=False)
    f.write(content)
    f.close()
    return f.name


def _reader_thread(stream, prefix: str = "", stop_event=None):
    """Read lines from a stream and print them with an optional prefix."""
    try:
        for line in iter(stream.readline, ""):
            if stop_event and stop_event.is_set():
                break
            print(f"{prefix}{line}", end="", flush=True)
    except ValueError:
        pass


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Run an app through mitmproxy and capture 403-response domains.",
        epilog="Domains saved to ~/.haiobypass/403-domains.txt",
    )
    parser.add_argument(
        "--decrypt",
        action="store_true",
        help="Enable TLS decryption (requires mitmproxy CA cert installed as system trust)",
    )
    parser.add_argument(
        "--proxy",
        default="socks5://127.0.0.1:10808",
        help='Upstream proxy URL (default: socks5://127.0.0.1:10808). Use "direct" for no upstream.',
    )
    parser.add_argument(
        "--port",
        type=int,
        default=8081,
        help="Local mitmproxy listen port (default: 8081).",
    )
    parser.add_argument(
        "--duration",
        type=int,
        default=0,
        help="Keep sniffing for N seconds after app exits (for apps that detach).",
    )
    parser.add_argument(
        "command",
        nargs=argparse.REMAINDER,
        help="Command to run (prefix with -- if it starts with -)",
    )

    args = parser.parse_args()

    # --- Validate command ---
    if not args.command:
        parser.print_help()
        sys.exit(1)

    cmd = args.command
    if cmd[0] == "--":
        cmd = cmd[1:]
    if not cmd:
        parser.print_help()
        sys.exit(1)

    # --- Check dependencies ---
    mitmdump_exe = find_mitmdump()
    if mitmdump_exe is None:
        print(
            "ERROR: mitmproxy not found. Install it:\n"
            "  pip install mitmproxy\n"
            "  or:  sudo apt install mitmproxy",
            file=sys.stderr,
        )
        sys.exit(1)

    pc_name = find_proxychains()
    if not pc_name and sys.platform != "win32":
        print(
            "WARNING: proxychains not found. Will use HTTP_PROXY env var instead.\n"
            "  Not all apps respect environment variables; install proxychains:\n"
            "  sudo apt install proxychains4  (Linux)",
            file=sys.stderr,
        )

    # --- Prepare output file ---
    out_dir = Path.home() / ".haiobypass"
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / "403-domains.txt"

    # Clear previous captures
    if out_file.exists():
        out_file.unlink()

    # --- Print summary ---
    print(f"[sniff-403] Output:         {out_file}")
    print(f"[sniff-403] Upstream:       {args.proxy}")
    print(f"[sniff-403] Listen port:    {args.port}")
    print(f"[sniff-403] TLS decrypt:    {'yes' if args.decrypt else 'no'}")
    print(f"[sniff-403] Proxy method:   {pc_name if pc_name else 'HTTP_PROXY'}")
    print(f"[sniff-403] Command:        {' '.join(cmd)}")

    if args.decrypt:
        print()
        print(
            "NOTE: TLS decryption enabled. Make sure the mitmproxy CA cert is trusted:\n"
            "  sudo cp ~/.mitmproxy/mitmproxy-ca-cert.pem /usr/local/share/ca-certificates/\n"
            "  sudo update-ca-certificates"
        )

    print()

    # --- Build mitmdump command ---
    proxy_lower = args.proxy.lower()
    if proxy_lower in ("direct", "none", ""):
        mode = "regular"
    elif proxy_lower.startswith("socks"):
        print(f"[sniff-403] SOCKS upstream not supported by mitmproxy, using direct mode.")
        print(f"[sniff-403] (Your app's 403s will be captured from direct connections)")
        mode = "regular"
    else:
        mode = f"upstream:{args.proxy}"
    if isinstance(mitmdump_exe, list):
        mitm_cmd = mitmdump_exe + [
            "-q",
            "--listen-port", str(args.port),
            "--mode", mode,
            "-s", __file__,
        ]
    else:
        mitm_cmd = [
            mitmdump_exe,
            "-q",
            "--listen-port", str(args.port),
            "--mode", mode,
            "-s", __file__,
        ]
    if args.decrypt:
        mitm_cmd.append("--ssl-insecure")

    # --- Environment for addon ---
    env = os.environ.copy()
    env["SNIFF_403_OUTPUT"] = str(out_file)

    # --- Start mitmdump ---
    mitm = subprocess.Popen(
        mitm_cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        universal_newlines=True,
        env=env,
    )

    # Wait for it to start listening
    time.sleep(1.5)

    if mitm.poll() is not None:
        print("ERROR: mitmdump failed to start.", file=sys.stderr)
        out = mitm.stdout.read() if mitm.stdout else ""
        if out:
            print(out, file=sys.stderr)
        sys.exit(1)

    print("[sniff-403] mitmdump running ✓")
    print()

    # --- Prepare app launch ---
    app_proc: subprocess.Popen | None = None
    pc_config: str | None = None
    orig_pc_conf: str | None = None

    snap_app = is_snap_or_flatpak(cmd)
    if snap_app:
        print(f"[sniff-403] Snap/Flatpak app detected — using HTTP_PROXY env instead of proxychains")

    if pc_name and not snap_app:
        pc_config = create_proxychains_config(args.port)
        if proxychains_supports_f():
            app_cmd = [pc_name, "-f", pc_config] + cmd
        else:
            # Old proxychains reads ./proxychains.conf from cwd
            orig_pc_conf = os.path.abspath("proxychains.conf")
            if os.path.exists(orig_pc_conf):
                os.rename(orig_pc_conf, orig_pc_conf + ".bak")
            shutil.copy(pc_config, "proxychains.conf")
            app_cmd = [pc_name] + cmd
    else:
        env["HTTP_PROXY"] = f"http://127.0.0.1:{args.port}"
        env["HTTPS_PROXY"] = f"http://127.0.0.1:{args.port}"
        app_cmd = cmd

    print(f"[sniff-403] Running: {' '.join(app_cmd)}")
    print()

    # --- Launch app ---
    stop = threading.Event()
    try:
        app_proc = subprocess.Popen(
            app_cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            universal_newlines=True,
        )

        # Read mitmdump output in a background thread
        mitm_thread = threading.Thread(
            target=_reader_thread,
            args=(mitm.stdout,),
            kwargs={"stop_event": stop},
            daemon=True,
        )
        mitm_thread.start()

        # Read app output in a background thread
        app_thread = threading.Thread(
            target=_reader_thread,
            args=(app_proc.stdout, ""),
            kwargs={"stop_event": stop},
            daemon=True,
        )
        app_thread.start()

        # Wait for app to finish
        app_proc.wait()

        if args.duration > 0:
            print(f"[sniff-403] App finished. Continuing sniff for {args.duration}s...")
            time.sleep(args.duration)
        elif app_proc.returncode == 0 and args.duration == 0:
            # Quick exit — probably a GUI app that detached. Ask user
            print()
            print("[sniff-403] App exited immediately. If it opened in background,")
            print("[sniff-403] press Ctrl+C when done, or re-run with --duration N")

    except KeyboardInterrupt:
        print("\n[sniff-403] Interrupted. Shutting down...")
    finally:
        # Stop reader threads
        stop.set()

        # Terminate app if still running
        if app_proc and app_proc.poll() is None:
            app_proc.terminate()
            try:
                app_proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app_proc.kill()

        # Terminate mitmdump
        if mitm.poll() is None:
            mitm.terminate()
            try:
                mitm.wait(timeout=5)
            except subprocess.TimeoutExpired:
                mitm.kill()

        # Clean up temp proxychains config
        if pc_config:
            try:
                os.unlink(pc_config)
            except OSError:
                pass
        if orig_pc_conf:
            try:
                os.unlink("proxychains.conf")
            except OSError:
                pass
            try:
                os.rename(orig_pc_conf + ".bak", orig_pc_conf)
            except OSError:
                pass

    # --- Show results ---
    if out_file.exists():
        domains = out_file.read_text().strip().splitlines()
        unique = sorted(set(d.strip() for d in domains if d.strip()))
        if unique:
            print()
            print(f"=== {len(unique)} Unique 403 Domains ===")
            for d in unique:
                print(f"  {d}")
            print()
            print(f"Saved to: {out_file}")
            print()
            print("Run this to add them to tools.haiocloud.com/domains.txt:")
            print(f"  python .opencode/skills/add-domains/add-domains.py {' '.join(unique)}")
        else:
            print("\nNo 403 domains found.")
    else:
        print("\nNo 403 domains found.")


if __name__ == "__main__":
    main()

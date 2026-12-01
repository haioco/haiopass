#!/usr/bin/env bash
# Fail loudly when the download surface lies.
#
# Checks that the public manifest exists, is valid, points at this very mirror,
# and that every declared platform URL answers 200 with a non-trivial size.
# This is the check that would have caught the "2.0.6 does not exist" tickets.
#
# Env:
#   MIRROR_URL   default https://my.haio.ir/downloads/haiopass
#   EXPECTED_VERSION  optional; fail if manifest.version differs
#   MIN_BYTES    default 1000000
#
# Usage: bash scripts/smoke-downloads.sh
set -euo pipefail

MIRROR_URL="${MIRROR_URL:-https://my.haio.ir/downloads/haiopass}"
MIN_BYTES="${MIN_BYTES:-1000000}"
MANIFEST="${MIRROR_URL%/}/latest.json"

fail() { echo "✗ $*" >&2; exit 1; }

echo ">> fetching ${MANIFEST}"
body=$(curl -fsSL --retry 2 --max-time 20 "$MANIFEST") || fail "manifest unreachable (404/timeout): $MANIFEST"
echo "$body" | python3 -c 'import json,sys; json.load(sys.stdin)' || fail "manifest is not valid JSON"

version=$(echo "$body" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("version",""))')
[ -n "$version" ] || fail "manifest has no version"
if [ -n "${EXPECTED_VERSION:-}" ] && [ "$version" != "$EXPECTED_VERSION" ]; then
  fail "manifest version ${version} != expected ${EXPECTED_VERSION}"
fi
echo ">> version ${version}"

mapfile -t urls < <(echo "$body" | python3 -c '
import json,sys
m=json.load(sys.stdin)
for plat,e in m.get("platforms",{}).items():
    print(plat, e.get("url",""), e.get("signature",""))
')
[ "${#urls[@]}" -gt 0 ] || fail "manifest declares no platforms"

status=0
for row in "${urls[@]}"; do
  read -r plat url sig <<<"$row"
  case "$url" in
    "$MIRROR_URL"*) ;;
    *) echo "✗ ${plat}: URL escapes the mirror: ${url}"; status=1; continue ;;
  esac
  [ -n "$sig" ] || { echo "✗ ${plat}: empty signature"; status=1; }
  read -r code size < <(curl -sIL --retry 2 --max-time 30 -o /dev/null \
    -w '%{http_code} %{size_download}\n' "$url" || echo '000 0')
  # size_download is 0 for HEAD; use content-length when available
  len=$(curl -sIL --retry 2 --max-time 30 "$url" | tr -d '\r' | awk 'tolower($1)=="content-length:"{v=$2} END{print v+0}')
  [ "$code" = "200" ] || { echo "✗ ${plat}: HTTP ${code} ${url}"; status=1; continue; }
  [ "$len" -ge "$MIN_BYTES" ] || { echo "✗ ${plat}: only ${len} bytes ${url}"; status=1; continue; }
  echo "✓ ${plat}: ${len} bytes"
done

[ "$status" -eq 0 ] || fail "download surface is broken"
echo ">> OK: every platform URL is live and points at the mirror"

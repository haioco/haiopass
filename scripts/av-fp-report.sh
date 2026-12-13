#!/usr/bin/env bash
# Build a per-release AV false-positive submission pack.
#
# Vendors re-classify every new hash, so one submission never covers the next
# build. Run this after publishing a release, then paste SUBMISSION.txt into
# the portals listed in AV-FP-SUBMISSIONS.md.
#
# Usage:
#   scripts/av-fp-report.sh v3.2.0 [outdir]
#
# Requires: gh (authenticated), sha256sum.
set -euo pipefail

TAG="${1:?usage: $0 <tag> [outdir]}"
VERSION="${TAG#v}"
REPO="${GITHUB_REPOSITORY:-haioco/haiopass}"
OUT="${2:-./av-fp-${VERSION}}"

mkdir -p "$OUT"
echo ">> downloading $TAG assets into $OUT"
gh release download "$TAG" --repo "$REPO" --dir "$OUT" --clobber \
  --pattern 'HaioBypass_*' || true

shopt -s nullglob
cd "$OUT"
FILES=(HaioBypass_*)
if [ ${#FILES[@]} -eq 0 ]; then
  echo "!! no HaioBypass_* assets found for $TAG" >&2
  exit 1
fi

echo ">> hashing"
: > HASHES.txt
{
  echo "HaioBypass ${VERSION} — released assets (${TAG})"
  echo "generated: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo
  for f in "${FILES[@]}"; do
    printf '%s  %s\n' "$(sha256sum "$f" | cut -d' ' -f1)" "$f"
  done
} >> HASHES.txt

cat > SUBMISSION.txt <<EOF
HaioBypass ${VERSION} — false-positive reclassification request

Product: HaioBypass, a desktop client for a user-configured HTTP proxy
(anti-sanction connectivity tool, MIT licensed).
Source: https://github.com/haioco/haiopass (tag ${TAG})
Release: https://github.com/haioco/haiopass/releases/tag/${TAG}
Transparency (every system change the app can make):
https://github.com/haioco/haiopass/blob/main/TRANSPARENCY.md

Files in this release and their SHA-256:
$(sed -n '4,$p' HASHES.txt)

Why this is a false positive:
- The Windows binaries are not code-signed yet. An unsigned NSIS installer
  and an unsigned executable are frequently classified by heuristics alone;
  there is no malicious behaviour behind the label.
- The tunnel runs in-process (Rust + rustls). No payload is dropped to disk,
  no hidden child process is spawned, no scheduled task is created, and no
  process is killed by name.
- Autostart is a single HKCU Run value, and system-proxy / firewall / dev-tool
  changes are opt-in and listed in TRANSPARENCY.md.
- The app only routes traffic the user configured through the proxy server the
  user configured. It does not install a driver, a service, or a kernel
  component.

Digging into a detection: please check the exact build identified by the
SHA-256 above. Detections against older hashes do not apply to this release.

Preferred outcome: reclassify the listed files as clean / not malware.
Contact: mohammadhossein@haio.ir
EOF

echo ">> pack ready in $(pwd)"
echo "   HASHES.txt      — per-file checksums"
echo "   SUBMISSION.txt  — paste into each vendor portal"
echo
echo "Portals + priority order: AV-FP-SUBMISSIONS.md"
echo "Tip: upload the primary installer to https://www.virustotal.com first and"
echo "quote the detection labels that engine actually reports for THIS hash."

#!/usr/bin/env bash
# Build the self-hosted download mirror for a release.
#
# Produces a directory that only needs to be copied to the web root
# (default: https://my.haio.ir/downloads/haiopass/) — no GitHub URLs remain in
# the manifest, so clients and the panel never depend on release-assets.
#
# Required env:
#   TAG                    e.g. v2.1.0   (the published GitHub release)
#   GITHUB_TOKEN           contents:read
# Optional:
#   MIRROR_URL             public base, default https://my.haio.ir/downloads/haiopass
#   OUT_DIR                output dir, default ./dist-downloads
#
# Usage: TAG=v2.1.0 bash scripts/publish-mirror.sh
set -euo pipefail

TAG="${TAG:?TAG env var required (e.g. v2.1.0)}"
VERSION="${TAG#v}"
REPO="${GITHUB_REPOSITORY:-haioco/haiopass}"
MIRROR_URL="${MIRROR_URL:-https://my.haio.ir/downloads/haiopass}"
OUT_DIR="${OUT_DIR:-./dist-downloads}"

mkdir -p "$OUT_DIR"
cd "$OUT_DIR"

echo ">> downloading assets of ${TAG} from ${REPO}"
gh release download "$TAG" --repo "$REPO" --dir . --clobber \
  --pattern 'HaioBypass*' --pattern 'haiobypass-headless-*' --pattern 'latest.json' || true

# GitHub-hosted manifest is the source of signatures; rewrite only the URLs.
if [ -f latest.json ]; then
  cp latest.json latest.github.json
  python3 - "$MIRROR_URL" <<'PY'
import json, sys, pathlib
base = sys.argv[1].rstrip("/")
p = pathlib.Path("latest.json")
m = json.loads(p.read_text())
for plat, entry in m.get("platforms", {}).items():
    name = entry["url"].rsplit("/", 1)[-1]
    entry["url"] = f"{base}/{name}"
p.write_text(json.dumps(m, indent=2, ensure_ascii=False) + "\n")
PY
  echo ">> rewrote manifest URLs to ${MIRROR_URL}"
else
  echo "!! latest.json not found on the release; run generate-updater-json.sh first" >&2
  exit 1
fi

echo "$VERSION" > version.txt
{
  echo "version: $VERSION"
  echo "tag: $TAG"
  echo "published: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
} > release.txt

# Checksums for the panel / support to verify a downloaded file.
: > SHA256SUMS
for f in HaioBypass_*; do
  [ -f "$f" ] || continue
  sha256sum "$f" >> SHA256SUMS
done

echo ">> mirror ready in $(pwd):"
ls -1
echo ">> upload with: rsync -av --delete $(pwd)/ <server>:/var/www/downloads/haiopass/"
echo ">> then verify with: MIRROR_URL=${MIRROR_URL} bash scripts/smoke-downloads.sh"

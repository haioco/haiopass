# Download surface

One truth for every installer URL. The panel, support replies and the app's
updater all read the same manifest; nothing points at GitHub.

## Layout

```
https://my.haio.ir/downloads/haiopass/
  latest.json        # Tauri v2 updater manifest (signed entries)
  version.txt        # plain version, for the panel
  release.txt        # tag + publish timestamp
  SHA256SUMS         # checksums for support
  HaioBypass_<version>_x64-setup.exe
  HaioBypass_<version>_amd64.AppImage
  HaioBypass_<version>_x64.app.tar.gz
  HaioBypass_<version>_aarch64.app.tar.gz
```

## Publish a release

1. Tag and let `.github/workflows/release.yml` build, sign and publish the
   GitHub release (it generates the signed `latest.json`).
2. Build the mirror directory:

   ```bash
   TAG=v2.1.0 bash scripts/publish-mirror.sh
   ```

3. Upload it:

   ```bash
   rsync -av --delete dist-downloads/ <server>:/var/www/downloads/haiopass/
   ```

4. Verify the public surface — this is the check that catches dead links:

   ```bash
   MIRROR_URL=https://my.haio.ir/downloads/haiopass \
   EXPECTED_VERSION=2.1.0 bash scripts/smoke-downloads.sh
   ```

CI runs the same script in the `downloads-smoke` job when the repository
variable `DOWNLOAD_MIRROR_URL` is set. A release whose manifest 404s or points
outside the mirror fails the workflow.

## Portable Windows ZIP — `HaioPass-<version>-windows-x64-portable.zip`

A no-install bundle: the same `haio-bypass.exe` from the release plus one
read-me, `START-HERE.txt`. It is **not** produced by the release workflow; it
is assembled by hand and served from the same directory, so the read-me is the
one part that can silently rot behind the product.

- The canonical text lives in [`deploy/portable/START-HERE.txt`](../deploy/portable/START-HERE.txt).
  Edit that file, then rebuild the bundle — never edit the copy inside the
  published ZIP:

  ```bash
  unzip -q HaioPass-<version>-windows-x64-portable.zip -d /tmp/portable
  cp deploy/portable/START-HERE.txt /tmp/portable/
  ( cd /tmp/portable && zip -9 -X ../HaioPass-<version>-windows-x64-portable.zip START-HERE.txt haio-bypass.exe )
  ```

- `haio-bypass.exe` inside the ZIP must stay byte-identical to the release
  asset, and the SHA-256 printed at the bottom of `START-HERE.txt` must match
  that exact file. Rewriting only the read-me keeps both invariants.
- The read-me teaches the **current** login flow (mobile number + SMS code, the
  app fetches the config itself) with the manual copy/paste path as an
  alternative. If the login flow or the panel URL changes, this file changes in
  the same commit — support answers and this bundle must never disagree.

## Rules

- Never hand-edit `latest.json`; it is generated from the signed artifacts.
- Never publish a version that is not in `version.txt` and on the mirror.
- The app tries the mirror first and GitHub only as a fallback
  (`tauri.conf.json > plugins.updater.endpoints`).
- Support quotes `version.txt`, never a filename they remember.

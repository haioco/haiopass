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

## Rules

- Never hand-edit `latest.json`; it is generated from the signed artifacts.
- Never publish a version that is not in `version.txt` and on the mirror.
- The app tries the mirror first and GitHub only as a fallback
  (`tauri.conf.json > plugins.updater.endpoints`).
- Support quotes `version.txt`, never a filename they remember.

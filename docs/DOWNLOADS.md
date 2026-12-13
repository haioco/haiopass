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
  HaioBypass_<version>_x64-portable.zip
  HaioBypass_<version>_x86-portable.zip
  HaioBypassWin7_<version>_x64-portable.zip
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

## Portable Windows ZIP — `HaioBypass_<version>_x64-portable.zip`

A no-install bundle: the same `haio-bypass.exe` from the release plus one
read-me, `START-HERE.txt`. It exists because an unsigned **NSIS installer** is
its own detection class; a ZIP containing only the exe is what support hands
to a user whose antivirus quarantines `setup.exe`.

- Produced by `.github/workflows/release.yml` (`Assemble portable Windows ZIP`,
  Windows rows only) and attached to the same GitHub release, so the mirror
  picks it up through the existing `HaioBypass_*` pattern. Variants:
  `HaioBypass_<version>_x64-portable.zip`,
  `HaioBypass_<version>_x86-portable.zip`,
  `HaioBypassWin7_<version>_x64-portable.zip`.
- The canonical text lives in [`deploy/portable/START-HERE.txt`](../deploy/portable/START-HERE.txt).
  Edit that file only; the workflow rewrites its first line (version) and the
  64-hex checksum line for each build — never edit the copy inside the
  published ZIP.
- `haio-bypass.exe` inside the ZIP is the exact build output of the release
  job, and the SHA-256 printed at the bottom of `START-HERE.txt` is computed
  from that file in the same step.
- The read-me teaches the **current** login flow (mobile number + SMS code, the
  app fetches the config itself) with the manual copy/paste path as an
  alternative. If the login flow or the panel URL changes, this file changes in
  the same commit — support answers and this bundle must never disagree.
- Signing order matters: when SignPath is enabled the exe must be signed
  **before** the ZIP is assembled, otherwise the portable copy ships unsigned.

## Rules

- Never hand-edit `latest.json`; it is generated from the signed artifacts.
- Never publish a version that is not in `version.txt` and on the mirror.
- The app tries the mirror first and GitHub only as a fallback
  (`tauri.conf.json > plugins.updater.endpoints`).
- Support quotes `version.txt`, never a filename they remember.

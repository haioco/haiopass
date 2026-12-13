# AV False-Positive Submission Guide — HaioBypass v3.2.0 (current)

> Vendors re-classify **per hash**: a submission for the previous release does
> not protect the next one. After publishing, run
> `scripts/av-fp-report.sh v<version>` — it downloads the release assets,
> writes `HASHES.txt` + a pre-filled `SUBMISSION.txt`, then paste that text
> into the portals below and quote the labels **that engine reports for that
> exact hash**.
>
> The portable ZIP (`HaioBypass_<version>_x64-portable.zip`) is part of the
> same pack: support can hand it to users whose AV quarantines `setup.exe`.

File: `HaioBypass_3.2.0_x64-setup.exe`
SHA256: `34d0718195475b0fa4d524914b92c3b59062c4b403cbc99caca87cca97e296e1`
Size: 6,756,242 bytes
Unsigned: yes — PE certificate table is empty (offset=0 size=0)

Also affected (same pipeline, unsigned):
- `HaioBypass_3.2.0_x64_en-US.msi` — SHA256 `8de75d053632db073fe7a50655aa25b8869615b38dd3d35c7b369220b3b3188e`

**Root cause (verified 2026-11):** every published Windows asset is
*unsigned* — the setup.exe PE Certificate Table is empty (offset=0 size=0)
and the MSI has no `MsiDigitalSignature` stream. The release workflow's
SignPath steps are gated on `vars.SIGNPATH_ENABLED == 'true'`, which was
never set, so they silently skipped on every release. Signing is the fix;
the behavioural hardening (in-process tunnel instead of a dropped
trojan-go payload, registry-only autostart, consent-gated side effects,
signed-verified WebView2 repair) already shipped in v2.0.4+.

## Download the file
```bash
curl -sL -o HaioBypass_3.2.0_x64-setup.exe \
  "https://github.com/haioco/haiopass/releases/download/v3.2.0/HaioBypass_3.2.0_x64-setup.exe"
sha256sum HaioBypass_3.2.0_x64-setup.exe
# Should be: 34d0718195475b0fa4d524914b92c3b59062c4b403cbc99caca87cca97e296e1
```

## Submission text (English)
Use this for all portals — adjust the detection labels per vendor:

```
HaioBypass is an open-source anti-sanction circumvention tool (MIT licensed)
that helps users in sanctioned countries access cloud services. The source code
is publicly available at https://github.com/haioco/haiopass.

The v3.2.0 installer (NSIS-based, built with Tauri v2 + Rust) is flagged by
heuristic engines. It is a local HTTP proxy that routes traffic for
user-chosen domains through a user-configured proxy server. Since v2.0.4 the
tunnel runs fully in-process: no payload is dropped to disk, no hidden child
processes, no scheduled-task persistence, no kill-by-name. Every side effect
(system proxy, firewall rule, dev-tool configs) is opt-in and documented at
https://github.com/haioco/haiopass/blob/main/TRANSPARENCY.md

This is legitimate, user-controlled proxy functionality, NOT malware.

The file is the official installer from our GitHub release:
https://github.com/haioco/haiopass/releases/tag/v3.2.0

Code signing is not available to this publisher yet (the free OSS SignPath
programme never responded); a paid OV certificate is being evaluated. Until
then, please whitelist or reclassify this file.
The detection label reported is:
- Microsoft: <fill exact label from your engine, e.g. Trojan:Win32/Wacatac.B!ml>
- ESET: <e.g. WinGo/HackTool.Proxy.A>
- Avast/AVG: <e.g. Win64:Trojan-gen>

Contact: mohammadhossein@haio.ir
```

---

## 1. Microsoft Defender False-Positive Portal
**URL:** https://www.microsoft.com/en-us/wdsi/filesubmission
**Detection:** `Trojan:Win32/Wacatac.B!ml`
**Requirements:** Microsoft account login + CAPTCHA + file upload (max 50 MB)
**Steps:**
1. Sign in with a Microsoft account
2. Select "Software developer" as submission type
3. Company name: `Haio` (or leave blank if personal)
4. Product: `Microsoft Defender Antivirus (Windows 11)`
5. Submission priority: `Medium`
6. Upload: `HaioBypass_1.0.7_x64-setup.exe`
7. Select: `Incorrectly detected as malware/malicious`
8. Detection name: `Trojan:Win32/Wacatac.B!ml`
9. Additional info: paste the submission text above (English)
10. Solve CAPTCHA, submit

**Note:** Microsoft typically responds within 24-48 hours. You'll receive an 
email with the determination (clean / malware / PUA).

---

## 2. ESET False-Positive Submission
**URL:** https://www.eset.com/us/support/false-positive/
**Detection:** `WinGo/HackTool.Proxy.A`
**Steps:**
1. Fill the form with your email
2. Product: ESET NOD32 Antivirus / ESET Internet Security
3. Upload the file (or provide SHA256 hash)
4. Detection name: `WinGo/HackTool.Proxy.A`
5. Additional info: paste submission text
6. Submit
**Response:** Usually within 1-3 business days via email.

---

## 3. Avast/AVG False-Positive Submission
**URL:** https://www.avast.com/false-positive-file-form.php
**Detection:** `Win64:Trojan-gen`
**Steps:**
1. Fill the form
2. Upload the file
3. Detection name: `Win64:Trojan-gen`
4. Description: paste submission text
5. Submit
**Response:** Avast/AVG share the same engine, so one submission covers both.
Usually responds within 2-5 days.

---

## 4. Sophos False-Positive Submission
**URL:** https://www.sophos.com/en-us/support
**Detection:** `Generic ML PUA`
**Steps:**
1. Sign in to Sophos Support (or create account)
2. Create a support case / submit sample
3. Upload the file
4. Detection name: `Generic ML PUA`
5. Description: paste submission text
6. Submit
**Response:** Variable, typically 3-7 days.

---

## 5. TrendMicro False-Positive Submission
**URL:** https://success.trendmicro.com/en-US/solution/SLN1058288
**Detection:** `TROJ_GEN.R002H0ABS25`
**Steps:**
1. Fill the false-positive submission form
2. Provide file hash or upload file
3. Detection: `TROJ_GEN.R002H0ABS25`
4. Description: paste submission text
5. Submit
**Response:** 1-5 business days.

---

## 6. Rising AV (Chinese vendor)
**URL:** http://www.rising.cn/ (no English FP portal)
**Detection:** `Hacktool.Proxy!8.E8FC (CLOUD)`
**Action:** Rising uses cloud-based ML. May auto-reclassify once Microsoft and 
others whitelist. Skip unless escalating.

---

## 7. K7AntiVirus False-Positive
**URL:** https://www.k7computing.com/contact/
**Detection:** `Trojan ( 00594dfd1 )`
**Steps:**
1. Contact form + attach file (or provide hash)
2. Subject: False positive detection
3. Description: paste submission text
**Response:** Variable.

---

## 8. Avira False-Positive
**URL:** https://www.avira.com/en/analysis
**Detection:** `TR/W64.Trojan`
**Steps:**
1. Upload file via Avira's analysis portal
2. Select "Suspicious file" or "False positive"
3. Description: paste submission text
**Response:** 1-5 business days.

---

## 9. Trellix / McAfee False-Positive
**URL:** https://supportm.trellix.com/WebService/Issue.aspx?ContactUs&wf=53
**Detection:** `Artemis!58819F2A6922`
**Steps:**
1. Fill the form as "Existing Customer" or "Not a customer"
2. Upload file or provide hash
3. Detection name: `Artemis!58819F2A6922`
4. Description: paste submission text
**Response:** 3-7 business days.

---

## 10. Varist (VirusAdviser)
**URL:** https://www.varist.com/support/
**Detection:** `W64/ABProxy.BQPZ-5527`
**Action:** Niche vendor. Skip unless escalating.

---

## 11. WithSecure (F-Secure) False-Positive
**URL:** https://www.withsecure.com/support
**Detection:** `Trojan.TR/W64.Trojan`
**Steps:**
1. Sign in to WithSecure Support
2. Submit sample
3. Upload file
4. Detection name: `Trojan.TR/W64.Trojan`
5. Description: paste submission text
**Response:** 1-3 business days.

---

## Priority order
1. **Microsoft** (most important — affects Windows Defender, the default AV on all Windows 10/11)
2. **ESET** (popular in Iran, many users use ESET NOD32)
3. **Avast/AVG** (popular free AV in Iran)
4. **TrendMicro** (common in enterprise)
5. **Sophos** (enterprise)
6. Others as needed

## After SignPath approval
Once code signing is obtained, the signed binary should resolve most AV 
false positives. Re-submit the signed version to VirusTotal and compare:
- Signed file SHA256 will be different
- Most behavioral detections should drop to <5/67
- Microsoft Defender should show "signed by Haio" and not flag it

## How to activate signing (W12 — the actual fix)
The pipeline is fully wired; it is only gated off.
1. Complete `SIGNPATH.md` §One-time manual setup (apply to SignPath
   Foundation, install the GitHub App, create project `haiobypass` +
   policy `release-signing`, add secrets `SIGNPATH_API_TOKEN` /
   `SIGNPATH_ORGANIZATION_ID`).
2. Set the repo variable `SIGNPATH_ENABLED=true`
   (Settings → Secrets and variables → Actions → Variables).
3. The publish job now verifies signatures before publishing
   (release.yml "Verify Windows assets are code-signed"): with
   `SIGNPATH_ENABLED=true` an unsigned asset fails the release loudly
   instead of shipping silently.
4. Submit the first SIGNED build to Microsoft via step 1 above —
   certificate reputation accrues over days-to-weeks.

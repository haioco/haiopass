# HaioGate / HaioBypass — 30-Day Ticket Review & Product Plan

Date: 2026-12-01
Source: staff MCP ticket queue (`admin.tickets.list` / `admin.tickets.get`), all tickets created 2026-11-01 → 2026-12-01
Scope: HaioGate (تحریم‌شکن) product + HaioPass/HaioBypass desktop app
Status: **PLAN ONLY** — nothing implemented in this document.

---

## 0. Hard constraint from product

> «فعلاً multi-user نمی‌خواهیم؛ همان لینکی که الان هست را می‌خواهیم.»

Every item below assumes **one account = one config link**, exactly as today.
No team/member invite flow, no second-user link generation, no seat management.
Anything in the tickets that asks for a second link is recorded as **deferred**, not planned.

---

## 1. What the tickets say (facts, not opinions)

188 tickets were created in the last 30 days (4,918 total in the system).

| Product label | Count |
|---|---|
| `haiogate` | 62 |
| unlabeled (mostly HaioGate/desktop) | 71 |
| `other` | 29 |
| `haioflash` (VPS) | 13 |
| `paas` | 13 |

**≈ 130 of 188 (≈70%) are anti-sanction / desktop-client issues.** HaioGate is the
dominant support load, and almost all of it is install, routing, or "connected but
nothing opens" — not billing.

Resolution mix: 113 closed, 74 answered/awaiting customer, 1 unanswered.

### 1.1 The five real failure clusters

| # | Cluster | Ticket volume (30d) | Root cause | Verified where |
|---|---|---|---|---|
| A | Windows Defender / SmartScreen kills or blocks the app | ~20 | **All Windows assets ship unsigned.** `release.yml` signing steps are gated on `vars.SIGNPATH_ENABLED`, which was never set; CI even prints "UNSIGNED" and exits 0 unless the var is true. | `AV-FP-SUBMISSIONS.md`, `.github/workflows/release.yml:103,116,238` |
| B | Download links 404 / corrupted / "no file" / version confusion | ~18 | Panel links point at non-existent 2.0.6 URLs while support says "latest is 2.0.4"; 3.x/4.x were pulled but are still in the wild; updater and fallback downloads go to `github.com` / `release-assets.githubusercontent.com`, which many Iranian lines cannot reach. | tickets 11-02, 11-21 (مهرزاد زاد), 11-21 (حامد محقق), 11-24 (احمد نظری), 11-28 (محمد حسینی), 11-25 (سعید) |
| C | `Failed to bind 127.0.0.1:11032` (WSAEADDRINUSE 10048 / 10013) | 10 | Port is hardcoded to 11032 (`config/mod.rs:91`), no single-instance guard, no port fallback, no detection of Windows `winnat` excluded ranges. A zombie instance or Hyper-V/WSL reservation reproduces it forever. | tickets 11-12, 11-16/17 (حسین ا), 11-19 (محمد رضائی), 11-23 (زهرا امینی), 11-27 (حسین خسروشاهی, 10013), 11-30 (موسی حمزه ای) |
| D | "متصل" but nothing opens / zero bytes on the server | ~15 | App reports connected from the **local listener**, not from a real end-to-end tunnel check; ISP international route failures (Mokhaberat), stale browser proxy, account missing on tunnel server, or exhausted quota all look identical to the user. | 11-27 (فرهاد دانائی), 11-30 (09120541180), 11-10 (زینب شعبانی), 11-15 (فاطمه بشارت), 11-16 (esmaeil j), 11-20 (بابک سکوتی), 11-25 (وحید حیدرپور, روح اله سالدیده) |
| E | The built-in "Google" preset breaks Gemini/Flow | ~10 | `GOOGLE_PRESET_DOMAINS` in `src/scripts/main.js:67` routes `accounts.google.com`, `www.google.com`, `gstatic.com`, `googleusercontent.com`, `play.google.com` **direct**, so AI sign-in leaves the tunnel and Google answers with the Iranian IP (403 / "not available in your country"). Support's fix is literally "delete these entries from عبور مستقیم" — the opposite of the one-click preset. | tickets 11-23 (علی Reza), 11-24 (Mm Ebr), 11-26 (محمدحسین صدری), 11-27 (aistudio), 11-28 (لیلا درخشان), 11-17 (09379219570) |

### 1.2 Secondary but recurring

- **Quota confusion** (~10): sites *inside* the list stop opening while normal sites work —
  that is exhausted traffic, but the app shows a green "connected". Examples: 11-05
  (56 GB of 50 GB), 11-13 (مجتبی رجبی, ~0.5 GB left), 11-25 (60/50 GB), 11-30
  (24 MB used, user thinks the service is broken).
- **macOS**: 2.0.6 fails to install on Apple Silicon / Tahoe; user says 4.0.0 worked and
  its link disappeared (11-28 محمد حسینی, 11-25 سعید). No notarization story.
- **Legacy OS**: Windows 7 `kernel32!GetSystemTimePreciseAsFileTime` crash (11-23 رسول
  حاجی حسنی, 12-01 حسین خراسانی), missing WebView2 (11-13 zah Imani), **no 32-bit build**
  (11-09, 11-28 علی اکبر بابوالموتی), Android < 8 unsupported (11-21 حامد محقق).
- **Non-proxy-aware apps** (~11): Antigravity 403 (11-14, 11-19), Google CLI, Gemini
  desktop app, Roblox installer, `apt` / `packages.microsoft.com` (11-21), Phone Link
  (11-04), Docker/pip/gradle. Current answer is manual `HTTPS_PROXY` / ProxyBridge.
- **Games / UDP**: PUBG, Standoff2, Delta Force, Albion, Dead by Daylight, Xbox/PS
  (9 tickets). UDP ASSOCIATE exists in v3 but users still hit region/matchmaking errors.
- **Domain whitelist is reactive** (~15 "add this domain" tickets): mixamo, notion.com,
  chatgpt.site, remotedesktop.google, logi, kilo.ai, typesafe.ai, 3dmaker.ai, tripo3d,
  booking/bstatic, manus.im, edenai, duck.ai, skillry.dev, roblox/rbxcdn, asus,
  repo.anaconda. Each one is a support round-trip and a lost day for the customer.

### 1.3 Feature requests explicitly asked for

| Request | Ticket | Decision |
|---|---|---|
| Per-app routing (like DNS Changer: choose which apps go through the tunnel) | 11-29 صلوات بر قائم آل محمد | **Accept — P1** (TUN + per-process rules) |
| Choose exit country (Canada specifically) | 11-13 مهسا مهرو, 11-29 | **Defer** — needs a second DC, not a client feature |
| iOS support | 11-06, 11-15, 11-16, 11-22, 11-27 (5+) | **Accept — P2, link-only** (QR + import guide, no native app) |
| Run on a server / VPS, shell script | 12-01 omid | **Accept — P2** (`haiogateway.sh` hardening + docs) |
| Router / modem setup | 11-09, 11-26 | **Accept — P2 docs** (no L2TP/PPTP; document supported path only) |
| Second user / team link | 11-18 سبا گمنامی | **Rejected for now** (product constraint) |
| Rename ticket threads in panel | 11-28 | Panel backlog, not app |
| Xbox / PlayStation | 11-21 رسول فیروزی | **Defer** — needs UDP/console path first |

---

## 2. Desktop app gap analysis — what "great" requires

Current app (v5.0.0 in `src-tauri`, public 2.0.6) already has: in-process gate client, local
HTTP CONNECT proxy, PAC, OS proxy config, dev-tool injection (Gradle/Maven/pip/Docker/
curl), tray, autostart, auto-update, OTP/portal, SOCKS5 + UDP (v3+).

What is missing to be **great**, ranked by ticket volume:

1. **Trust at install time.** Unsigned binary = "virus" = refund request. Nothing else
   matters until this is fixed.
2. **One version, one download surface, self-hosted.** The user should never see a
   404, a GitHub URL, or two different "latest" answers.
3. **A connection state that cannot lie.** "Connected" must mean *the server saw bytes
   from this account in the last N seconds*, not *a TCP listener bound locally*.
4. **Self-healing networking.** Auto port, per-app mutex, winnat repair, proxy
   re-assert after sleep/VPN changes, IPv6 leak guard, DNS handling.
5. **Coverage of non-proxy apps.** TUN/utun/WinTun mode + per-app split tunnelling is
   the only general answer for Antigravity, CLI tools, installers, games.
6. **Quota & subscription visible in-app.** Traffic bar, days left, "exhausted" state,
   renew deep-link — kills the "is it broken?" class.
7. **Silent, safe updates.** Signed manifest on our domain, delta update, rollback if
   the tunnel fails post-update (this is how 4.0.0 burned users).
8. **Diagnostics in one click.** Export a bundle (port usage, excluded ranges, proxy
   reachability, tunnel probe, domain-list hash, last 200 log lines) that support can
   read without 6 messages.
9. **Domain intelligence.** Report blocked SNI/DNS from the client, aggregate, auto-
   propose whitelist additions; in-app "request a domain" with status.
10. **Legacy parity.** Win7 build that actually starts, 32-bit decision, WebView2
    bootstrap, macOS universal + notarized, Android min-SDK messaging.

---

## 3. Plan

### P0 — Stop the bleeding (1–2 weeks)

**P0.1 Code signing + notarization (owner: release/CI)**
- Set `SIGNPATH_ENABLED=true`, finish SignPath onboarding (`SIGNPATH.md`), sign
  EXE/MSI/portable, notarize macOS DMG, keep the CI gate that fails the release when
  assets are unsigned (it already exists — it just never ran).
- Bundle WebView2 bootstrapper; add `Unblock`/MOTW guidance as a first-run dialog.
- Submit each signed release to Microsoft/ESET/Kaspersky false-positive portals
  (runbook already in `AV-FP-SUBMISSIONS.md`).
- **Done when:** 0 "ویروس/حذف شد" tickets in a 7-day window; SmartScreen shows
  publisher, not "Unknown".

**P0.2 One download surface, one truth**
- Publish all assets on `my.haio.ir/downloads/haiopass/` (CDN-backed, no GitHub
  dependency), keep a `latest.json` + `sha256` beside them, and point
  `tauri.conf.json > plugins.updater.endpoints` at our domain.
- Delete or redirect every dead 2.0.x/3.x/4.x URL; the panel must render from the same
  manifest the CI publishes.
- Add a CI smoke test that HEADs every download URL from the manifest and fails on 404.
- **Done when:** no "Failed – No file"/404 ticket; support has exactly one version
  string to quote.

**P0.3 Single instance + port self-healing**
- Add `tauri-plugin-single-instance` (focus the existing window instead of opening a
  second proxy).
- On bind failure: detect `netsh int ipv4 show excludedportrange protocol=tcp`, then
  auto-increment (11032→11033→…) and persist; show the new port in the UI.
- "Repair network" button: stop `winnat`, release port, restart, re-apply OS proxy.
- **Done when:** the 10048/10013 ticket class disappears; app never dies silently.

**P0.4 Honest connection state**
- Replace "listener bound" with a two-part check: local proxy self-test *and* a tunnel
  probe (fetch a known URL through the tunnel), then confirm the server-side counter
  moved for this account (sidecar `get_user_total_quota`).
- Surface a distinct state machine: `اتصال برقرار` / `متصل ولی بدون ترافیک` /
  `حجم تمام شده` / `کلید نامعتبر` / `خط اینترنت بین‌الملل`.
- **Done when:** no ticket says "متصل است ولی هیچ سایتی باز نمی‌شود" without the app
  naming the actual cause.

### P1 — Make it work everywhere (3–5 weeks)

**P1.1 Fix the Google preset (highest ROI single-line-class fix)**
- Remove `accounts.google.com`, `www.google.com`, `gstatic.com`,
  `googleusercontent.com`, `play.google.com`, `apis.google.com` from the *direct* preset.
- Rename to «گوگل وب (بدون سرویس‌های هوش مصنوعی)» and add a second preset
  «هوش مصنوعی گوگل» that tunnels `gemini.google.com`, `aistudio.google.com`,
  `notebooklm.google.com`, `generativelanguage.googleapis.com`, `labs.google`,
  `flow.google.com` + accounts.
- Regression test in CI: preset applied ⇒ gemini/flow probe returns non-403 from the
  tunnel.
- **Done when:** the "delete these 6 lines" support answer disappears from canned
  replies.

**P1.2 TUN mode + per-app split tunnelling**
- WinTun (Windows), utun (macOS), `/dev/net/tun` (Linux) with the same domain router;
  keep the HTTP proxy as fallback for locked-down machines.
- Per-app include/exclude rules (the DnsChanger-style request, 11-29).
- Keep the existing dev-tool injectors as a no-admin fallback.
- **Done when:** Antigravity, Google CLI, Roblox installer, `apt`, and games work with
  zero manual env vars.

**P1.3 UDP hardening for games**
- Verify UDP ASSOCIATE end-to-end on PUBG/Standoff2/Delta Force paths, expose a
  "gaming mode" (UDP relay + MTU 1400 hint), and document console limits.
- **Done when:** the 9 game tickets stop recurring.

**P1.4 Quota & subscription in-app**
- Traffic bar (used/total), expiry, "تمدید" deep-link, red state at 95%, and a clear
  "این سایت از تونل رد نمی‌شود چون حجم تمام شده" message instead of a silent fail.

**P1.5 One-click diagnostics bundle**
- Collect: app version, OS, port + excluded ranges, OS proxy value, PAC reachability,
  tunnel probe result, domain-list version/hash, quota snapshot, last 200 log lines.
- One button → zip → attach to ticket. Support answers in one message, not six.

**P1.6 Domain auto-learn loop**
- Client records SNI/DNS failures that are *not* in the whitelist and uploads an
  aggregated, privacy-safe list (domain only, no URLs).
- Ops dashboard: top missing domains per day → one-click add to master list.
- In-app «درخواست افزودن دامنه» that creates the ticket with the domain prefilled.
- **Done when:** median time-to-cover for a new AI service drops below 24h.

### P2 — Reach and polish (4–6 weeks)

**P2.1 iOS without a native app (respects the one-link rule)**
- The account link already works in Streisand/Shadowrocket/Happ. Ship:
  QR code of the existing `trojan://` link, per-client import steps, and a validator
  that catches the known Happ bug (imported without TLS → ping timeout, ticket 11-30).
- **Done when:** iOS tickets are answered by a doc + QR, not a "we don't support iOS".

**P2.2 Legacy & platform matrix**
- Win7: ship the `tauri.win7.conf.json` build with a real smoke test on a Win7 VM;
  hide it from Win10/11 users.
- 32-bit: decide explicitly (build x86 or publish "not supported" in the panel);
  today users discover it after paying.
- macOS: universal binary, min-version gate in the download card, notarized DMG.
- WebView2: bundle the bootstrapper, detect and repair silently.

**P2.3 Server/VPS & router path**
- Harden `haiogateway.sh` (idempotent, systemd unit, upgrade path), publish it on
  `tools.haiocloud.com`, document it in the panel; add a router page that states what
  is and isn't supported (no L2TP/PPTP).

**P2.4 Support surface truth**
- Rewrite canned replies that are wrong today ("2.0.6 doesn't exist", "use ProxyBridge"
  as the primary answer). Link them to the same version manifest.
- Add an in-app "چرا وصل نمی‌شود؟" wizard mapping the five failure clusters to fixes.

---

## 4. Metrics

| KPI | Today (30d) | Target (90d) |
|---|---|---|
| Anti-sanction tickets / 1k active accounts | baseline from 188 | −40% |
| Install/AV cluster | ~20/mo | 0 |
| Download/version cluster | ~18/mo | 0 |
| "Connected but broken" cluster | ~15/mo | −70% |
| First-response-to-resolution messages | 3–6 | ≤2 |
| Time to cover a new domain | 1–3 days | < 24h |
| Refund requests citing "app doesn't work" | 3+ | 0 |

---

## 5. Out of scope (explicit)

- Multi-user / team seats / second link / member invites — **product decision**.
- Exit-country selection (needs infrastructure, not code).
- Native iOS app (link-based path only for now).
- Xbox/PlayStation support (blocked on UDP/console path).
- Legacy platform (`api.haio.ir`, `console.haio.ir`) — gone.

## 6. Risks

1. **Signing lead time** (SignPath identity validation) — start day 1, it gates P0.1.
2. **TUN mode needs admin/entitlements** — keep HTTP proxy as the always-works path;
   never make TUN mandatory.
3. **Own-CDN hosting** must survive the same DPI that blocks GitHub; mirror on two
   domains and sign the manifest.
4. **Auto-learn uploads** must be domain-only and opt-in to stay privacy-safe.
5. **Removing the Google preset** changes behavior for existing users — migrate once,
   silently, and log the diff.

## 7. Open questions for product

1. 32-bit Windows: build it or publish an explicit "unsupported" before purchase?
2. Do we keep the portable ZIP as the primary Windows artifact (it avoids installer
   signing/AV friction) or push MSI/EXE after signing?
3. Is a second exit region (Canada/EU) on the roadmap? It closes several tickets but is
   infrastructure, not app work.
4. Should the app show the raw `trojan://` link for third-party clients, or keep it
   panel-only?

---

## 8. Implementation status (2026-12-01)

Task ids are on the Haio board; GitHub issues opened in `haioco/haiopass`.

| Plan item | Task | Status |
|---|---|---|
| Remove `trojan` naming from code | f494a009 | **Done** — module `gate`, types `GateConfig`/`TunnelManager`, `access_url`; only wire-level scheme + serde aliases remain |
| Single instance, port self-healing, winnat repair | 9b83fe55 | **Done** — `netfix.rs`, `tauri-plugin-single-instance`, `pick_port`, `port:changed`, `repair_winnat` |
| Honest connection state | 9b83fe55 | **Done** — `ConnectionState` + `probe_auth` deep probe + Persian messages in UI; probe accepts only `204` and counts 0-byte drops as a refused key, and health probes no longer inflate user traffic counters |
| Google preset fix + migration | 8a1f0ff8 | **Done** — identity domains removed, «هوش مصنوعی گوگل» preset, one-time cleanup revision 2 |
| Diagnostics bundle | b0bc1042 | **Done** — `collect_diagnostics`, settings button, password never included |
| One download surface | b0bc1042 | **Partial** — updater prefers `my.haio.ir/downloads/haiopass`; `publish-mirror.sh` + `smoke-downloads.sh` + CI job added; **mirror not yet deployed** |
| Signing / notarization | — | **Blocked** — needs SignPath account + `SIGNPATH_ENABLED` repository variable; CI gate already fails unsigned releases |
| TUN mode + per-app routing | 92603423 | **Partial** — per-app launch through the tunnel (`launch_app`, proxy env, Cursor/VS Code/Docker presets); a real TUN driver is still out of scope |
| UDP/gaming hardening | 92603423 | **Done (code)** — gaming toggle: 512 UDP associations and 900s idle vs 5 min; live game QA still pending |
| Quota & subscription UI | e820231e | **Done** — used/total bar, percent, days left and renew on the home card for the logged-in account |
| Domain auto-learn loop | — | **Deferred** — needs a backend endpoint + privacy review |
| iOS QR/link path | 20a5f273 | **Done** — QR modal with import steps for the existing single link (no native app) |
| Win7 / 32-bit / macOS matrix | 40f907ee | **Partial** — `platform-matrix.yml` (Win x64/x86 MSVC, macOS arm64/x64, Win7 override) + `docs/PLATFORMS.md`; builds not executed, signing still blocking |

Multi-user/invite UI is hidden behind `MULTI_USER_UI = false` in `portal.js` (Rust APIs stay dormant) per the product decision.

Verification: `cargo check` clean, `cargo test --lib` 163/163, `cargo clippy` clean
for new code, frontend `vite build` passes, Windows x86_64 GNU binary builds.
Windows 10 QA (cloud desktop app 1031, build 10.0.19044.1288): app starts, config
loads, proxy connects through Haio, `curl` via the HTTP proxy returns **204**, and a
single instance is enforced. Port self-healing did not reproduce on that VM
(excluded ranges do not block a loopback bind); it is verified by unit tests and the
Linux run. Signed MSVC builds still pending SignPath.

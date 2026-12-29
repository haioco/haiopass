import { invoke, listen } from './invoke.js';
import { translations } from './i18n.js';
import { initTheme, getThemeMode, getResolvedTheme, setThemeMode, toggleTheme } from './theme.js';
import { initPortal, copyToClipboard } from './portal.js';
import './settings.js';

const $ = (id) => document.getElementById(id);

const configInput = $('configInput');
const configStatus = $('configStatus');
const saveConfigBtn = $('saveConfigBtn');
const pasteConfigBtn = $('pasteConfigBtn');
const guestConfigInput = $('guestConfigInput');
const guestConfigStatus = $('guestConfigStatus');
const guestSaveBtn = $('guestSaveBtn');
const guestPasteBtn = $('guestPasteBtn');
const toggle = $('proxyToggle');
const toggleTitle = $('toggleTitle');
const domainCount = $('domainCount');
const domainMeta = $('domainMeta');
const statusBadge = $('statusBadge');
const statDomains = $('statDomains');
const statBypass = $('statBypass');
const statServer = $('statServer');
const statusOrb = $('statusOrb');
const portInput = $('portInput');
const errorMsg = $('errorMsg');
const errorText = $('errorText');
const errorClose = $('errorClose');
const consentModal = $('consentModal');
const elevateModal = $('elevateModal');
const elevateConfirm = $('elevateConfirm');
const elevateCancel = $('elevateCancel');
const modeProxyBtn = $('modeProxyBtn');
const modeTunBtn = $('modeTunBtn');
const modeHint = $('modeHint');
const connectionModeSelect = $('connectionModeSelect');
const trafficRow = $('trafficRow');
const trafficUp = $('trafficUp');
const trafficDown = $('trafficDown');
const trafficTotal = $('trafficTotal');
const trafficUpItem = $('trafficUpItem');
const trafficDownItem = $('trafficDownItem');
const overlay = $('overlay');
const overlayMsg = $('overlayMsg');
const connStatus = $('connStatus');
const connDot = $('connDot');
const connText = $('connText');
const langToggle = $('langToggle');
const configOnlyCard = $('configOnlyCard');
const dashboard = $('dashboard');
const tabBar = $('tabBar');
const appContent = $('appContent');
const themeToggle = $('themeToggle');
const themeSegmented = $('themeSegmented');
const btnSetup = $('btnSetup');
const gateStatus = $('gateStatus');
const gateStatusText = $('gateStatusText');
const appVersion = $('appVersion');
const updateBanner = $('updateBanner');
const updateText = $('updateText');
const btnInstallUpdate = $('btnInstallUpdate');
const btnDismissUpdate = $('btnDismissUpdate');
const bypassInput = $('bypassInput');
const bypassForm = $('bypassForm');
const bypassSearch = $('bypassSearch');
const bypassList = $('bypassList');
const bypassCount = $('bypassCount');
const quickBypassCount = $('quickBypassCount');
const btnAddBypass = $('btnAddBypass');
const btnRefreshDomains = $('btnRefreshDomains');
const btnCopyConfig = $('btnCopyConfig');
const shareWarnModal = $('shareWarnModal');
const shareWarnCopy = $('shareWarnCopy');
const shareWarnCancel = $('shareWarnCancel');
const btnDeleteConfig = $('btnDeleteConfig');
const googlePreset = $('googlePreset');
const googlePresetAction = $('googlePresetAction');
const googleAiPreset = $('googleAiPreset');
const googleAiPresetAction = $('googleAiPresetAction');
const onboardingReturnBtn = $('onboardingReturnBtn');

const LANG_KEY = 'haiobypass:lang';

// Curated Google web domains that are safe to route directly. Identity
// endpoints (accounts., apis.) and the hosts Gemini/Flow load through the
// tunnel (www.google.com country check, googleusercontent/gstatic images)
// are deliberately NOT here: Google ties the sign-in session and the
// region check to the client IP, so routing them direct made Gemini and
// Flow answer 403 / "not available in your country" while the tunnel
// itself was healthy.
const GOOGLE_PRESET_DOMAINS = Object.freeze([
  'books.google.com',
  'calendar.google.com',
  'docs.google.com',
  'doubleclickbygoogle.com',
  'drive.google.com',
  'earth.google.com',
  'google-analytics.com',
  'googleadservices.com',
  'googlesyndication.com',
  'googletagmanager.com',
  'keep.google.com',
  'mail.google.com',
  'maps.google.com',
  'news.google.com',
  'photos.google.com',
  'scholar.google.com',
  'sheets.google.com',
  'slides.google.com',
  'translate.google.com',
]);
// Domains that must travel through the tunnel for Google AI sign-in to work.
// The "Fix Google AI" action removes them from the direct list (leftovers
// from older presets that added them automatically).
const GOOGLE_AI_CRITICAL_DOMAINS = Object.freeze([
  'accounts.google.com',
  'apis.google.com',
  'aistudio.google.com',
  'flow.google.com',
  'fonts.googleapis.com',
  'gemini.google.com',
  'generativelanguage.googleapis.com',
  'googleusercontent.com',
  'gstatic.com',
  'labs.google',
  'notebooklm.google.com',
  'www.google.com',
]);
const VALID_TABS = ['home', 'haiogate', 'bypass', 'settings'];
const CONN_KEY = {
  off: 'proxyOff',
  checking: 'checking',
  connected: 'connected',
  failed: 'failed',
};

let currentLang = 'en';
let lastRefreshTime = 0;
let refreshTimer = null;
let domainSourceUrl = '';
let pendingUpdate = null;
let bypassDomains = [];
let parsedConfig = null;
let lastStatus = null;
let lastDomainError = '';
let connState = 'off';
let deleteTimer = null;
let forgetArmed = false;
let forgetTimer = null;
let toastTimer = null;
let gateRunning = false;
let needsProxyConsent = false;
let currentTab = 'home';
let configSource = 'manual';
let haiogateAccountId = null;
let deviceIdentity = null;
let copyWarnResolve = null;

/* ------------------------------------------------------------------ */
/* Language                                                            */
/* ------------------------------------------------------------------ */

function readStoredLang() {
  try {
    const stored = localStorage.getItem(LANG_KEY);
    return stored === 'fa' ? 'fa' : 'en';
  } catch (_) {
    return 'en';
  }
}

function storeLang(lang) {
  try {
    localStorage.setItem(LANG_KEY, lang);
  } catch (_) {
    // Non-fatal.
  }
}

function setLanguage(lang) {
  currentLang = translations[lang] ? lang : 'en';
  const t = translations[currentLang];
  const html = document.documentElement;
  html.lang = currentLang;
  html.dir = currentLang === 'fa' ? 'rtl' : 'ltr';
  langToggle.textContent = t.langToggle;

  document.querySelectorAll('[data-i18n]').forEach((el) => {
    const key = el.getAttribute('data-i18n');
    if (t[key]) el.textContent = t[key];
  });
  document.querySelectorAll('[data-i18n-placeholder]').forEach((el) => {
    const key = el.getAttribute('data-i18n-placeholder');
    if (t[key]) el.placeholder = t[key];
  });
  document.querySelectorAll('[data-i18n-title]').forEach((el) => {
    const key = el.getAttribute('data-i18n-title');
    if (t[key]) {
      el.title = t[key];
      el.setAttribute('aria-label', t[key]);
    }
  });

  updateThemeUI(getThemeMode(), getResolvedTheme());
  if (pendingUpdate) renderUpdateBanner();
  renderBypassDomains(bypassDomains);
  renderConfigStatus();
  updateGateUI();
  resetDeleteButton();
  resetForgetButton();

  if (lastStatus) {
    applyStatusLabels(lastStatus);
  } else {
    toggleTitle.textContent = t.proxyDisabled;
    domainCount.textContent = '';
    statDomains.textContent = '\u2014';
  }
  setConn(connState, t[CONN_KEY[connState] || 'proxyOff']);
  updateServerStat();
  refreshHomeCard();
  window.dispatchEvent(new CustomEvent('app:language', { detail: currentLang }));
}

langToggle.addEventListener('click', () => {
  const next = currentLang === 'fa' ? 'en' : 'fa';
  storeLang(next);
  setLanguage(next);
});

/* ------------------------------------------------------------------ */
/* Theme                                                               */
/* ------------------------------------------------------------------ */

function updateThemeUI(mode, resolved) {
  const t = translations[currentLang];
  themeToggle.title = t.themeToggle;
  themeToggle.setAttribute('aria-label', t.themeToggle);

  themeSegmented.querySelectorAll('[data-theme-mode]').forEach((button) => {
    const active = button.dataset.themeMode === mode;
    button.classList.toggle('active', active);
    button.setAttribute('aria-pressed', String(active));
  });

  // Keep the moon/sun glyph in sync for the brief moment before CSS applies.
  themeToggle.dataset.resolved = resolved;
}

themeToggle.addEventListener('click', toggleTheme);

themeSegmented.addEventListener('click', (event) => {
  const button = event.target.closest('[data-theme-mode]');
  if (button) setThemeMode(button.dataset.themeMode);
});

/* ------------------------------------------------------------------ */
/* Tabs & navigation                                                   */
/* ------------------------------------------------------------------ */

function switchTab(name) {
  currentTab = VALID_TABS.includes(name) ? name : 'home';

  document.querySelectorAll('.view-panel').forEach((panel) => {
    panel.classList.toggle('hidden', panel.dataset.view !== currentTab);
  });

  document.querySelectorAll('.tab-btn').forEach((button) => {
    const active = button.dataset.tab === currentTab;
    button.classList.toggle('active', active);
    button.setAttribute('aria-selected', String(active));
    button.tabIndex = active ? 0 : -1;
  });

  appContent.scrollTop = 0;

  if (currentTab === 'settings' && window.settingsModule) {
    window.settingsModule.loadPresets().catch((error) => {
      showError(String(error) || translations[currentLang].settingsLoadFailed);
    });
  }

  if (currentTab === 'haiogate' && window.portalModule) {
    window.portalModule.onTabEnter().catch(() => {
      // The HaioGate panel renders its own retry state.
    });
  }
}

// The portal module navigates to the HaioGate tab from the header chip, the
// onboarding card, and the buy banner.
window.switchAppTab = switchTab;

tabBar.addEventListener('click', (event) => {
  const button = event.target.closest('[data-tab]');
  if (button) switchTab(button.dataset.tab);
});

tabBar.addEventListener('keydown', (event) => {
  if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
  const tabs = [...tabBar.querySelectorAll('.tab-btn')];
  const index = tabs.indexOf(document.activeElement);
  if (index === -1) return;

  const delta = event.key === 'ArrowRight' ? 1 : -1;
  const next = tabs[(index + delta + tabs.length) % tabs.length];
  event.preventDefault();
  next.focus();
  switchTab(next.dataset.tab);
});

document.querySelectorAll('[data-goto]').forEach((button) => {
  button.addEventListener('click', () => switchTab(button.dataset.goto));
});

function showDashboard() {
  configOnlyCard.classList.add('hidden');
  dashboard.classList.remove('hidden');
  tabBar.classList.remove('hidden');
  onboardingReturnBtn?.classList.add('hidden');
  switchTab(currentTab);
}

function showOnboarding() {
  dashboard.classList.add('hidden');
  tabBar.classList.add('hidden');
  configOnlyCard.classList.remove('hidden');
  // Keep a way back when this screen was opened from a configured app (guest
  // invite path); otherwise the user would have to apply a config to leave.
  onboardingReturnBtn?.classList.toggle('hidden', !parsedConfig);
  currentTab = 'home';
  showError(null);
}

onboardingReturnBtn?.addEventListener('click', () => {
  if (parsedConfig) showDashboard();
});

// The HaioGate tab must be reachable before a config exists (new user buys a
// package first, then applies it). This reveals the app shell without
// pretending a config is saved.
function enterPortalTab() {
  configOnlyCard.classList.add('hidden');
  dashboard.classList.remove('hidden');
  tabBar.classList.remove('hidden');
  switchTab('haiogate');
}

window.appEnterPortal = enterPortalTab;

// Guest invite enrollment must stay reachable when a config already exists
// (replacing it requires the confirmation in the invite panel). The onboarding
// screen holds that panel; reveal it without deleting the saved config.
window.appShowOnboarding = showOnboarding;
window.appShowDashboard = showDashboard;

/* ------------------------------------------------------------------ */
/* Shared UI helpers                                                   */
/* ------------------------------------------------------------------ */

function setLoading(on, msg) {
  const t = translations[currentLang];
  overlayMsg.textContent = msg || (on ? t.enabling : '');
  overlay.classList.toggle('visible', on);
  toggle.disabled = on;
  portInput.disabled = on;
}

function showError(msg) {
  if (!msg) {
    errorMsg.classList.add('hidden');
    errorMsg.classList.remove('ok');
    clearTimeout(toastTimer);
    return;
  }

  errorMsg.classList.remove('ok');
  errorText.textContent = msg;
  errorMsg.classList.remove('hidden');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => errorMsg.classList.add('hidden'), 8000);
}

// Success / neutral notices share the toast, with a success accent.
function showNotice(msg) {
  if (!msg) return;
  errorText.textContent = msg;
  errorMsg.classList.add('ok');
  errorMsg.classList.remove('hidden');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    errorMsg.classList.add('hidden');
    errorMsg.classList.remove('ok');
  }, 6000);
}

errorClose.addEventListener('click', () => showError(null));

// Let feature modules (settings, portal) surface errors in the same toast and
// reuse the global overlay.
window.showAppError = showError;
window.showAppNotice = showNotice;
window.appLoading = setLoading;

// The Rust side prefixes a failed PAC/registry/gsettings takeover with this
// code. Show the cause the user can act on instead of raw osascript text —
// on macOS 15+ a cancelled or blocked admin prompt is the whole difference
// between "connected" and "nothing opens".
const OS_PROXY_FAILURE_CODE = 'os_proxy_not_applied';
const TUN_FAILURE_CODE = 'tun_not_applied';

function describeEnableError(error) {
  const raw = String(error || '');
  if (raw.includes(TUN_FAILURE_CODE)) {
    const t = translations[currentLang];
    const detail = raw.split(`${TUN_FAILURE_CODE}:`)[1]?.trim() || '';
    if (/cancel|denied|dismissed|not authorized/i.test(detail)) {
      return t.tunElevationCancelled;
    }
    if (/root|privilege|admin|permission|not permitted|operation not permitted/i.test(detail)) {
      return detail ? `${t.tunNeedsAdmin} (${detail})` : t.tunNeedsAdmin;
    }
    return detail ? `${t.tunNotApplied} (${detail})` : t.tunNotApplied;
  }
  if (!raw.includes(OS_PROXY_FAILURE_CODE)) return raw;
  const t = translations[currentLang];
  const detail = raw.split(`${OS_PROXY_FAILURE_CODE}:`)[1]?.trim() || '';
  if (/cancel|-128/i.test(detail)) return t.osProxyConsentCancelled;
  if (/-1743|not authorized|automation/i.test(detail)) return t.osProxyAutomationBlocked;
  return detail ? `${t.osProxyNotApplied} (${detail})` : t.osProxyNotApplied;
}

window.describeEnableError = describeEnableError;

function setConn(state, text) {
  connState = state;
  connDot.className = `conn-dot ${state}`;
  connText.textContent = text;
  connStatus.className = `conn-status ${state}`;
  statusOrb.dataset.state = state;
}

function formatTimestamp(ts) {
  if (!ts) return '';
  return new Date(ts * 1000).toLocaleString();
}

function setConfigStatus(msg, ok) {
  configStatus.textContent = msg;
  configStatus.className = `config-status ${ok === true ? 'ok' : ok === false ? 'bad' : ''}`;
}

function renderConfigStatus() {
  if (!parsedConfig) {
    setConfigStatus('', null);
    return;
  }
  const t = translations[currentLang];
  const bound = deviceIdentity ? ` · ${t.hgDeviceBound}` : '';
  setConfigStatus(`\u2713 ${parsedConfig.server}:${parsedConfig.port}${bound}`, true);
}

function updateServerStat() {
  statServer.textContent = parsedConfig
    ? `${parsedConfig.server}:${parsedConfig.port}`
    : '\u2014';
}

/* ------------------------------------------------------------------ */
/* Home HaioGate summary & config source                              */
/* ------------------------------------------------------------------ */

function refreshHomeCard() {
  if (window.portalModule?.homeCard) {
    window.portalModule.homeCard(configSource, haiogateAccountId);
  }
}

function fmtDeviceDate(iso) {
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '';
  try {
    return new Intl.DateTimeFormat(
      currentLang === 'fa' ? 'fa-IR-u-ca-persian' : 'en-GB',
      { year: 'numeric', month: 'short', day: 'numeric' }
    ).format(date);
  } catch (_) {
    return date.toLocaleDateString();
  }
}

/// Badge in the hero: which credential is applied right now. A device-bound
/// HaioGate credential is visually distinct from a plain account config.
function renderActiveConfigBadge(data) {
  const node = $('activeConfigBadge');
  if (!node) return;
  const t = translations[currentLang];
  const device = data?.deviceIdentity;
  if (device) {
    node.textContent = t.hgDeviceBadge.replace(
      '{id}',
      device.fingerprintPrefix ? device.fingerprintPrefix.slice(0, 8) : ''
    );
    node.classList.remove('hidden');
  } else if (data?.configSource === 'haiogate') {
    node.textContent = t.hgTab;
    node.classList.remove('hidden');
  } else {
    node.textContent = '';
    node.classList.add('hidden');
  }
}

function renderDeviceSettings(data) {
  const text = $('deviceCardText');
  const btn = $('btnForgetDevice');
  if (!text || !btn) return;
  const t = translations[currentLang];
  const device = data?.deviceIdentity;
  if (device) {
    const parts = [];
    if (device.deviceName) parts.push(device.deviceName);
    if (device.platform) parts.push(device.platform);
    if (device.fingerprintPrefix) {
      parts.push(`#${device.fingerprintPrefix.slice(0, 8)}`);
    }
    const expiry = fmtDeviceDate(device.certExpiresAt);
    if (expiry) parts.push(`${t.hgDeviceCertExpiry}: ${expiry}`);
    text.textContent = parts.join(' · ');
    if (device.keyringPersistent === false) {
      text.textContent = `${text.textContent} — ${t.hgDeviceKeyringUnavailable}`;
    }
    btn.classList.remove('hidden');
    if (!forgetArmed) btn.textContent = t.hgDeviceForget;
  } else {
    text.textContent = t.hgDeviceNone;
    btn.classList.add('hidden');
    btn.textContent = t.hgDeviceForget;
  }
}

function syncPortalActiveConfig() {
  if (window.portalModule?.setActiveConfig) {
    window.portalModule.setActiveConfig(configSource, haiogateAccountId);
  }
}

async function appConfigChanged(detail = {}) {
  configSource = detail.source || 'manual';
  haiogateAccountId = detail.accountId || null;
  await loadConfig();
  await loadStatus({ skipHealth: true });
  refreshHomeCard();
  syncPortalActiveConfig();
}

window.appConfigChanged = appConfigChanged;
window.appRefreshHomeCard = refreshHomeCard;
window.appHasConfig = false;

// Used by the invite success panel after an enrollment.
window.appReloadStatus = async () => {
  await loadStatus();
};

window.appEnableProxy = async () => {
  const res = await invoke('enable_proxy');
  if (!res || !res.success) {
    throw new Error(describeEnableError(res?.error) || translations[currentLang].unknownError);
  }
  await loadStatus();
  return res;
};

function domainCountText(data) {
  const t = translations[currentLang];
  if (!data || !data.domainCount) return '';
  let suffix = t.domainsProxied;  if (data.usingFallback) suffix = t.domainsFallback;
  else if (data.usingCache) suffix = t.domainsCached;
  return `${Number(data.domainCount).toLocaleString()} ${suffix}`;
}

/* ------------------------------------------------------------------ */
/* Connection mode (Proxy <-> Tunnel) + privileged helper elevation    */
/* ------------------------------------------------------------------ */

let elevateResolver = null;
let elevatePreviousFocus = null;

function settleElevation(value) {
  if (!elevateModal) {
    const resolve = elevateResolver;
    elevateResolver = null;
    if (resolve) resolve(value);
    return;
  }
  elevateModal.classList.add('hidden');
  const resolve = elevateResolver;
  elevateResolver = null;
  if (elevatePreviousFocus && typeof elevatePreviousFocus.focus === 'function') {
    elevatePreviousFocus.focus();
  }
  elevatePreviousFocus = null;
  if (resolve) resolve(value);
}

// Resolves true when the user confirms the admin restart prompt. The actual
// password prompt is the OS polkit dialog raised by `launch_tun_helper`.
window.confirmTunElevation = () => new Promise((resolve) => {
  if (!elevateModal) {
    resolve(false);
    return;
  }
  if (elevateResolver) {
    const previous = elevateResolver;
    elevateResolver = null;
    previous(false);
  }
  elevatePreviousFocus = document.activeElement;
  elevateResolver = resolve;
  elevateModal.classList.remove('hidden');
  elevateConfirm?.focus();
});

elevateConfirm?.addEventListener('click', () => settleElevation(true));
elevateCancel?.addEventListener('click', () => settleElevation(false));
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && elevateResolver) {
    event.preventDefault();
    settleElevation(false);
  }
});

/* Live traffic / bandwidth meter: polls the backend byte counters once a
 * second while connected and shows the rate plus the session total. */
let trafficTimer = null;
let trafficPrev = null;
// Last time the live meter saw bytes move; lets the zero-traffic warning
// (which lives on the health-check result) notice TUN traffic that never
// dials the gate from this process (direct destinations, helper dials).
let lastTrafficAt = 0;

function formatBytes(bytes) {
  // Rates are byte deltas divided by a fractional elapsed interval, so they
  // arrive as floats. Never print a raw float like "199.00497512437812 B/s":
  // round the sub-1024 branch to whole bytes (the larger branches already
  // go through toFixed below).
  const n = Math.max(Number(bytes) || 0, 0);
  if (n < 1024) return `${Math.round(n)} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = n / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

function stopTrafficPolling() {
  if (trafficTimer) {
    clearInterval(trafficTimer);
    trafficTimer = null;
  }
  trafficPrev = null;
  lastTrafficAt = 0;
  trafficRow?.classList.add('hidden');
}
function renderTraffic(stats) {
  if (!trafficRow || !stats) return;
  const t = translations[currentLang];
  const now = performance.now();
  const sent = Number(stats.sentBytes) || 0;
  const recv = Number(stats.recvBytes) || 0;
  let upRate = 0;
  let downRate = 0;
  if (trafficPrev) {
    const dt = Math.max((now - trafficPrev.at) / 1000, 0.001);
    // A decrease means the process/counters restarted: re-baseline.
    upRate = Math.max(sent - trafficPrev.sent, 0) / dt;
    downRate = Math.max(recv - trafficPrev.recv, 0) / dt;
  }
  trafficPrev = { sent, recv, at: now };
  if (upRate > 0 || downRate > 0) lastTrafficAt = Date.now();
  if (trafficUp) trafficUp.textContent = `${formatBytes(upRate)}/s`;
  if (trafficDown) trafficDown.textContent = `${formatBytes(downRate)}/s`;
  if (trafficTotal) trafficTotal.textContent = `${t.trafficTotal}: ${formatBytes(sent + recv)}`;
  if (trafficUpItem) trafficUpItem.title = t.trafficSent;
  if (trafficDownItem) trafficDownItem.title = t.trafficRecv;
  trafficRow.classList.remove('hidden');
}

function startTrafficPolling() {
  if (trafficTimer) return;
  const poll = async () => {
    try {
      const stats = await invoke('get_traffic_stats');
      renderTraffic(stats);
    } catch (_) {
      /* connection going down; the next status update stops polling */
    }
  };
  poll();
  trafficTimer = setInterval(poll, 1000);
}

function renderConnectionMode(data) {
  const t = translations[currentLang];
  const mode = data?.connectionMode === 'tun' ? 'tun' : 'proxy';
  const tunSupported = data?.tunSupported !== false;
  const tunReady = Boolean(data?.tunReady);
  const tunActive = Boolean(data?.tunActive);
  const enabled = Boolean(data?.enabled);

  modeProxyBtn?.classList.toggle('active', mode === 'proxy');
  modeTunBtn?.classList.toggle('active', mode === 'tun');
  modeProxyBtn?.setAttribute('aria-pressed', mode === 'proxy' ? 'true' : 'false');
  modeTunBtn?.setAttribute('aria-pressed', mode === 'tun' ? 'true' : 'false');

  if (connectionModeSelect) {
    if (connectionModeSelect.value !== mode) connectionModeSelect.value = mode;
    connectionModeSelect.dataset.current = mode;
  }

  let hint = '';
  if (mode === 'tun') {
    if (!tunSupported) hint = t.tunUnsupported;
    else if (tunActive) hint = t.transportTun;
    else if (enabled) hint = t.tunNotApplied;
    else if (!tunReady) hint = t.tunNeedsAdminShort;
    else hint = t.tunReadyHint;
  } else if (enabled && data?.osProxyApplied !== false) {
    hint = t.transportProxy;
  }
  if (modeHint) {
    modeHint.textContent = hint;
    modeHint.classList.toggle('hidden', !hint);
  }
}

async function selectConnectionMode(nextMode) {
  const t = translations[currentLang];
  const current = lastStatus?.connectionMode === 'tun' ? 'tun' : 'proxy';
  const enabled = Boolean(lastStatus?.enabled);
  const tunActive = Boolean(lastStatus?.tunActive);

  if (nextMode === 'tun' && lastStatus?.tunSupported === false) {
    showError(t.tunUnsupported);
    return;
  }

  showError(null);
  if (nextMode === 'tun' && !lastStatus?.tunReady) {
    if (typeof window.confirmTunElevation !== 'function') return;
    const okay = await window.confirmTunElevation();
    if (!okay) {
      renderConnectionMode(lastStatus);
      return;
    }
    setLoading(true, t.tunElevating);
    try {
      await invoke('launch_tun_helper');
    } catch (error) {
      showError(describeEnableError(error) || t.unknownError);
      setLoading(false);
      renderConnectionMode(lastStatus);
      return;
    }
    setLoading(false);
  }

  if (nextMode === current) {
    // Retry path: tunnel selected but the helper/TUN had gone down.
    if (nextMode === 'tun' && enabled && !tunActive) {
      setLoading(true, t.enabling);
      try {
        const res = await invoke('enable_proxy');
        if (!res || !res.success) {
          showError(describeEnableError(res?.error) || t.unknownError);
        }
      } catch (error) {
        showError(describeEnableError(error) || t.unknownError);
      } finally {
        setLoading(false);
      }
      await loadStatus();
    } else {
      renderConnectionMode(lastStatus);
    }
    return;
  }

  setLoading(true, t.reloading || t.enabling || '');
  try {
    await invoke('set_connection_mode', { mode: nextMode });
  } catch (error) {
    showError(describeEnableError(error) || t.unknownError);
  } finally {
    setLoading(false);
  }
  await loadStatus();
}

modeProxyBtn?.addEventListener('click', () => selectConnectionMode('proxy'));
modeTunBtn?.addEventListener('click', () => selectConnectionMode('tun'));

function applyStatusLabels(data, skipHealth = false) {
  const t = translations[currentLang];
  const enabled = Boolean(data.enabled);
  needsProxyConsent = enabled && data.proxyConsent === false && data.connectionMode !== 'tun';
  toggle.checked = enabled;
  statusBadge.textContent = enabled ? 'ON' : 'OFF';
  statusBadge.classList.toggle('on', enabled);
  toggleTitle.textContent = needsProxyConsent
    ? t.consentNeeded
    : enabled && data.connectionMode === 'tun' && data.tunActive !== false
      ? t.tunActiveTitle
      : enabled
        ? t.proxyActive
        : t.proxyDisabled;
  domainCount.textContent = domainCountText(data);
  statDomains.textContent = data.domainCount
    ? Number(data.domainCount).toLocaleString()
    : '0';
  statBypass.textContent = String(bypassDomains.length);

  updateDomainMeta(data);

  if (data.httpProxyPort) portInput.value = data.httpProxyPort;

  if (data.version) {
    appVersion.textContent = `v${data.version}`;
    appVersion.title = data.lastUpdateAt
      ? `${t.lastFetch}: ${formatTimestamp(data.lastUpdateAt)}`
      : t.updateUpToDate;
  }

  if (typeof data.configSource === 'string') configSource = data.configSource;
  haiogateAccountId = data.haiogateAccountId || null;
  if (data.deviceIdentity !== undefined) deviceIdentity = data.deviceIdentity || null;
  refreshHomeCard();
  syncPortalActiveConfig();
  renderActiveConfigBadge(data);
  renderDeviceSettings(data);
  renderConnectionMode(data);
  if (enabled) startTrafficPolling();
  else stopTrafficPolling();

  if (needsProxyConsent) {
    // The tunnel may be running, but without OS-proxy consent browser
    // traffic never reaches it. Do not report a false "Connected" state.
    setConn('failed', t.consentNeeded);
    consentModal?.classList.remove('hidden');
  } else if (enabled && data.connectionMode === 'tun' && data.tunActive === false) {
    // Enabled on paper, but the TUN device is not up: never show «Connected».
    setConn('failed', t.tunNotApplied);
  } else if (enabled && data.connectionMode !== 'tun' && data.osProxyApplied === false) {
    // Enabled on paper, but no system takeover: never show «Connected».
    setConn('failed', t.osProxyNotApplied);
  } else if (enabled) {
    if (!skipHealth) runHealthCheck();
  } else {
    resetDialBaseline();
    setConn('off', t.proxyOff);
  }
}

function updateDomainMeta(data) {
  const t = translations[currentLang];
  domainMeta.innerHTML = '';

  if (data.domainSourceUrl) {
    domainSourceUrl = data.domainSourceUrl;
    const link = document.createElement('a');
    link.className = 'domain-link';
    link.href = '#';
    link.textContent = t.domainsLink;
    link.addEventListener('click', (event) => {
      event.preventDefault();
      if (window.__TAURI__?.shell?.open) {
        window.__TAURI__.shell.open(domainSourceUrl);
      } else {
        window.open(domainSourceUrl, '_blank', 'noopener');
      }
    });
    domainMeta.appendChild(link);
  }

  if (data.lastFetch) {
    const time = document.createElement('span');
    time.className = 'domain-fetch-time';
    time.textContent = `${t.lastFetch}: ${formatTimestamp(data.lastFetch)}`;
    domainMeta.appendChild(time);
  }
}

async function runHealthCheck() {
  if (!toggle.checked) return;
  const t = translations[currentLang];
  setConn('checking', t.checking);

  try {
    const res = await invoke('test_connection');
    renderConnectionResult(res);
  } catch (_) {
    setConn('failed', t.failed);
  }
}

/* Zero-traffic warning: the deep probe proves the tunnel authenticates, but
 * browser/OS traffic may still never enter it (stale system proxy, a VPN or
 * proxy extension owning the browser, ...) — tickets f4182c72 / 7a422f82
 * showed «Connected» with tunneledConnections stuck at its session-start
 * value while nothing opened. Warn (amber, not failed) when the tunnel is
 * authenticated yet no real connection has been dialled since this session
 * started, after a grace period so a just-connected app doesn't alarm.
 * Traffic that flowed in the 2 minutes before the baseline counts as «this
 * session is in use», so an already-browsing user isn't warned when idle. */
const NO_TRAFFIC_GRACE_MS = 90_000;
const TRAFFIC_RECENT_WINDOW_MS = 120_000;
let dialBaseline = null;
let dialBaselineAt = 0;
let trafficFlowed = false;

function resetDialBaseline() {
  dialBaseline = null;
  dialBaselineAt = 0;
  trafficFlowed = false;
}

function renderConnectionResult(res) {
  const t = translations[currentLang];
  const state = effectiveConnectionState(res);
  if (state !== 'connected') {
    resetDialBaseline();
    setConn(state === 'verifying' ? 'checking' : 'failed', connectionMessage(res));
    return;
  }
  const dials = res && typeof res.tunneledConnections === 'number'
    ? res.tunneledConnections
    : null;
  if (dials === null) {
    setConn('connected', t.connected);
    return;
  }
  if (dialBaseline === null) {
    dialBaseline = dials;
    dialBaselineAt = Date.now();
    const lastActivity = res.lastActivityEpoch || 0;
    trafficFlowed = lastActivity > 0
      && dialBaselineAt - lastActivity * 1000 <= TRAFFIC_RECENT_WINDOW_MS;
  }
  if (dials > dialBaseline) trafficFlowed = true;
  // TUN traffic (including direct destinations that never dial the gate)
  // moves the live byte counters; a recent chunk means the tunnel is in use.
  if (lastTrafficAt && Date.now() - lastTrafficAt <= TRAFFIC_RECENT_WINDOW_MS) {
    trafficFlowed = true;
  }
  if (!trafficFlowed && Date.now() - dialBaselineAt >= NO_TRAFFIC_GRACE_MS) {
    setConn('warn', t.noTrafficYet);
    return;
  }
  setConn('connected', t.connected);
}

// Map the backend's connection state to a human sentence. The state is the
// honest answer: `connected` means an authenticated request actually traversed
// the tunnel, not merely that a local socket is listening. The 30-second
// monitor only runs the cheap reachability probe (`verifying`); keep the last
// authenticated verdict until the deep probe runs again.
let lastVerifiedConnectionState = null;

function effectiveConnectionState(res) {
  const state = res && res.state;
  if (state === 'verifying') {
    return lastVerifiedConnectionState || 'verifying';
  }
  if (state) lastVerifiedConnectionState = state;
  return state;
}

function connectionMessage(res) {
  const t = translations[currentLang];
  switch (effectiveConnectionState(res)) {
    case 'connected':
      return t.connected;
    case 'auth_rejected':
      return t.authRejected;
    case 'server_unreachable':
      return t.serverUnreachable;
    case 'proxy_down':
      return t.proxyDown;
    case 'verifying':
      return t.checking;
    case 'no_config':
      return t.failed;
    default:
      return res && res.ok ? t.connected : t.failed;
  }
}

/* ------------------------------------------------------------------ */
/* Access key                                                          */
/* ------------------------------------------------------------------ */

function parseAccessKey(uri) {
  // Find the link inside whatever was pasted — users frequently paste a
  // whole message/text around the trojan:// or haio:// URL.
  const match = (uri || '').match(
    /(?:trojan|haio):\/\/([^@\s]+)@([^:/?#\s]+):(\d+)(?:\?([^#\s]*))?/i
  );
  if (!match) return null;

  let password;
  try {
    password = decodeURIComponent(match[1]);
  } catch (_) {
    return null;
  }

  const server = match[2];
  const port = Number.parseInt(match[3], 10);
  const query = new URLSearchParams(match[4] || '');
  const sni = query.get('sni') || server;

  if (!password || !server || !port || port < 1 || port > 65535) return null;
  return { password, server, port, sni, raw: match[0] };
}

async function loadConfig() {
  try {
    const state = await invoke('get_state');
    if (state.accessUrl) {
      configInput.value = state.accessUrl;
      if (guestConfigInput) guestConfigInput.value = state.accessUrl;
      if (typeof state.configSource === 'string') configSource = state.configSource;
      haiogateAccountId = state.haiogateAccountId || null;
      deviceIdentity = state.deviceCertificate || null;
      syncPortalActiveConfig();
      const parsed = parseAccessKey(state.accessUrl);
      if (parsed) {
        parsedConfig = parsed;
        window.appHasConfig = true;
        renderConfigStatus();
        updateServerStat();
        btnSetup.disabled = false;
        showDashboard();
        window.portalModule?.refreshSession?.();
        refreshHomeCard();
        return parsed;
      }
      window.appHasConfig = false;
      parsedConfig = null;
      setConfigStatus(translations[currentLang].invalidConfig, false);
    } else if (state.gateConfig && state.gateConfig.server) {
      // Device-lock credential: there is no bearer URL to show or copy, only
      // the structured config installed by enrollment.
      configInput.value = '';
      if (typeof state.configSource === 'string') configSource = state.configSource;
      haiogateAccountId = state.haiogateAccountId || null;
      deviceIdentity = state.deviceCertificate || null;
      syncPortalActiveConfig();
      parsedConfig = {
        password: state.gateConfig.password,
        server: state.gateConfig.server,
        port: Number(state.gateConfig.port) || 443,
        sni: state.gateConfig.sni || state.gateConfig.server,
        raw: '',
      };
      window.appHasConfig = true;
      renderConfigStatus();
      updateServerStat();
      btnSetup.disabled = false;
      showDashboard();
      window.portalModule?.refreshSession?.();
      refreshHomeCard();
      return parsedConfig;
    } else {
      window.appHasConfig = false;
      configInput.value = '';
      parsedConfig = null;
      deviceIdentity = null;
      setConfigStatus('', null);
    }
  } catch (error) {
    parsedConfig = null;
    window.appHasConfig = false;
    deviceIdentity = null;
    setConfigStatus(String(error) || translations[currentLang].invalidConfig, false);
  }

  btnSetup.disabled = true;
  updateServerStat();
  window.portalModule?.refreshSession?.();
  refreshHomeCard();
  showOnboarding();
  return null;
}

function setStatusEl(el, msg, ok) {
  if (!el) return;
  el.textContent = msg;
  el.className = `config-status ${ok === true ? 'ok' : ok === false ? 'bad' : ''}`;
}

// Shared by the onboarding card and the always-visible guest card on Home:
// persists a manually pasted trojan/haio link and flips the app into the
// manual-config state. Returns true on success.
async function applyAccessKey(parsed) {
  const res = await invoke('save_config', { accessUrl: parsed.raw });
  if (!res || !res.success) return false;

  parsedConfig = parsed;
  // Keep both link fields (onboarding + Home guest card) showing the
  // active link; copy-link reads the onboarding field first.
  if (configInput && configInput.value !== parsed.raw) configInput.value = parsed.raw;
  if (guestConfigInput && guestConfigInput.value !== parsed.raw) guestConfigInput.value = parsed.raw;
  lastVerifiedConnectionState = null;
  window.appHasConfig = true;
  configSource = 'manual';
  haiogateAccountId = null;
  deviceIdentity = null;
  syncPortalActiveConfig();
  window.dispatchEvent(new CustomEvent('app:config-cleared'));
  renderConfigStatus();
  updateServerStat();
  btnSetup.disabled = false;
  window.portalModule?.refreshSession?.();
  return true;
}

async function handleSaveAccessKey(inputEl, btn, statusEl, onSaved) {
  const t = translations[currentLang];
  const parsed = parseAccessKey(inputEl.value);

  if (!parsed) {
    inputEl.classList.add('bad');
    setStatusEl(statusEl, t.invalidConfig, false);
    showError(t.invalidConfig);
    return;
  }

  inputEl.classList.remove('bad');
  if (btn) btn.disabled = true;

  try {
    if (!(await applyAccessKey(parsed))) {
      setStatusEl(statusEl, t.saveFailed, false);
      showError(t.saveFailed);
      return;
    }
    setStatusEl(statusEl, `\u2713 ${parsed.server}:${parsed.port}`, true);
    if (btn) {
      const original = btn.dataset.i18n
        ? translations[currentLang][btn.dataset.i18n]
        : btn.textContent;
      btn.textContent = `\u2713 ${t.saved}`;
      setTimeout(() => {
        btn.textContent = translations[currentLang][btn.dataset.i18n] || original;
      }, 1800);
    }
    if (onSaved) await onSaved();
    else await loadStatus();
  } catch (error) {
    setStatusEl(statusEl, String(error) || t.saveFailed, false);
    showError(String(error) || t.saveFailed);
  } finally {
    if (btn) btn.disabled = false;
  }
}

saveConfigBtn.addEventListener('click', () =>
  handleSaveAccessKey(configInput, saveConfigBtn, configStatus, async () => {
    showDashboard();
    await loadStatus();
  })
);

guestSaveBtn?.addEventListener('click', () =>
  handleSaveAccessKey(guestConfigInput, guestSaveBtn, guestConfigStatus, async () => {
    refreshHomeCard();
    await loadStatus();
  })
);

// Live feedback while typing/pasting a link: a valid link shows its
// server:port immediately, so a typo is caught before hitting Save.
function wireLinkValidation(inputEl, statusEl) {
  if (!inputEl || !statusEl) return;
  inputEl.addEventListener('input', () => {
    const t = translations[currentLang];
    if (!inputEl.value.trim()) {
      inputEl.classList.remove('bad');
      setStatusEl(statusEl, '', null);
      return;
    }
    const parsed = parseAccessKey(inputEl.value);
    if (parsed) {
      inputEl.classList.remove('bad');
      setStatusEl(statusEl, `\u2713 ${t.linkLooksValid} — ${parsed.server}:${parsed.port}`, true);
    } else {
      inputEl.classList.add('bad');
      setStatusEl(statusEl, t.linkInvalidHint, false);
    }
  });
}
wireLinkValidation(configInput, configStatus);
wireLinkValidation(guestConfigInput, guestConfigStatus);

async function pasteIntoLinkInput(inputEl, statusEl) {
  try {
    const text = await navigator.clipboard.readText();
    if (text) {
      inputEl.value = text;
      inputEl.dispatchEvent(new Event('input', { bubbles: true }));
      return;
    }
  } catch (_) {
    // Clipboard read needs permission in some webviews — fall through to
    // focusing the field so the user can paste with Ctrl+V.
  }
  inputEl.focus();
}
pasteConfigBtn?.addEventListener('click', () => pasteIntoLinkInput(configInput, configStatus));
guestPasteBtn?.addEventListener('click', () => pasteIntoLinkInput(guestConfigInput, guestConfigStatus));

// Bring the guest-link card into view (HaioGate logged-out screen and the
// Settings shortcut both land here). Without any saved config the
// onboarding field is the guest entry point instead.
function focusGuestLink() {
  if (!parsedConfig) {
    showOnboarding();
    setTimeout(() => configInput?.focus(), 60);
    return;
  }
  showDashboard();
  switchTab('home');
  setTimeout(() => {
    guestConfigInput?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    guestConfigInput?.focus();
  }, 60);
}
window.appFocusGuestLink = focusGuestLink;
$('hgGuestLinkBtn')?.addEventListener('click', focusGuestLink);
$('btnGuestLinkSettings')?.addEventListener('click', focusGuestLink);

/* ------------------------------------------------------------------ */
/* Copy connection link (guest + manual + HaioGate)                   */
/* ------------------------------------------------------------------ */

function resolveCopyWarning(allowed) {
  shareWarnModal?.classList.add('hidden');
  if (copyWarnResolve) {
    const resolve = copyWarnResolve;
    copyWarnResolve = null;
    resolve(allowed);
  }
}

function askShareWarning() {
  return new Promise((resolve) => {
    if (!shareWarnModal) {
      resolve(true);
      return;
    }
    copyWarnResolve = resolve;
    shareWarnModal.classList.remove('hidden');
  });
}

async function currentAccessUrl() {
  const parsed = configInput.value ? parseAccessKey(configInput.value) : null;
  if (parsed) return parsed.raw;
  if (guestConfigInput?.value) {
    const guestParsed = parseAccessKey(guestConfigInput.value);
    if (guestParsed) return guestParsed.raw;
  }
  try {
    const state = await invoke('get_state');
    return typeof state.accessUrl === 'string' ? state.accessUrl : '';
  } catch (_) {
    return '';
  }
}

btnCopyConfig?.addEventListener('click', async () => {
  // A locked credential has no copyable bearer link; only the certificate can
  // connect. Explain that instead of copying a useless password URL.
  if (deviceIdentity) {
    showError(translations[currentLang].hgDeviceNoLink);
    return;
  }
  const link = await currentAccessUrl();
  if (!link) {
    showError(translations[currentLang].hgNoConfig);
    return;
  }
  // The link carries the access key: warn before putting it on the clipboard.
  const allowed = await askShareWarning();
  if (!allowed) return;
  const copied = await copyToClipboard(link, 'hgLinkCopied');
  if (!copied) showError(translations[currentLang].hgCopyFailed);
});

shareWarnCancel?.addEventListener('click', () => resolveCopyWarning(false));
shareWarnCopy?.addEventListener('click', () => resolveCopyWarning(true));

// Delete config — two-click confirm, auto-disconnects if proxy is active.
function resetDeleteButton() {
  clearTimeout(deleteTimer);
  deleteTimer = null;
  btnDeleteConfig.classList.remove('confirming');
  btnDeleteConfig.disabled = false;
  btnDeleteConfig.textContent = translations[currentLang].deleteConfig;
}

btnDeleteConfig.addEventListener('click', async () => {
  const t = translations[currentLang];

  if (!deleteTimer) {
    btnDeleteConfig.classList.add('confirming');
    btnDeleteConfig.textContent = t.deleteConfirm;
    deleteTimer = setTimeout(resetDeleteButton, 3000);
    return;
  }

  resetDeleteButton();
  btnDeleteConfig.disabled = true;

  try {
    const res = await invoke('delete_config');
    if (res && res.success) {
      configInput.value = '';
      parsedConfig = null;
      window.appHasConfig = false;
      configSource = 'manual';
      haiogateAccountId = null;
      deviceIdentity = null;
      syncPortalActiveConfig();
      lastStatus = null;
      toggle.checked = false;
      statusBadge.textContent = 'OFF';
      statusBadge.classList.remove('on');
      toggleTitle.textContent = t.proxyDisabled;
      domainCount.textContent = '';
      domainMeta.innerHTML = '';
      statDomains.textContent = '\u2014';
      statServer.textContent = '\u2014';
      setConn('off', t.proxyOff);
      btnSetup.disabled = true;
      gateRunning = false;
      updateGateUI();
      setConfigStatus('', null);
      renderActiveConfigBadge({});
      renderDeviceSettings({});
      window.dispatchEvent(new CustomEvent('app:config-cleared'));
      showOnboarding();
      window.portalModule?.refreshSession?.();
    } else {
      showError(res?.error || t.deleteFailed);
    }
  } catch (error) {
    showError(String(error) || t.deleteFailed);
  } finally {
    btnDeleteConfig.disabled = false;
  }
});

/* ------------------------------------------------------------------ */
/* Status & connection                                                 */
/* ------------------------------------------------------------------ */

function resetForgetButton() {
  clearTimeout(forgetTimer);
  forgetTimer = null;
  forgetArmed = false;
  const btn = $('btnForgetDevice');
  if (!btn) return;
  btn.classList.remove('confirming');
  btn.textContent = translations[currentLang].hgDeviceForget;
}

$('btnForgetDevice')?.addEventListener('click', async () => {
  const t = translations[currentLang];
  const btn = $('btnForgetDevice');
  if (!btn) return;
  if (!forgetArmed) {
    forgetArmed = true;
    btn.classList.add('confirming');
    btn.textContent = t.hgDeviceForgetConfirm;
    forgetTimer = setTimeout(resetForgetButton, 4000);
    return;
  }

  resetForgetButton();
  btn.disabled = true;
  try {
    await invoke('portal_forget_device_identity');
    deviceIdentity = null;
    window.dispatchEvent(new CustomEvent('app:config-cleared'));
    await loadConfig();
    await loadStatus({ skipHealth: true });
    showNotice(t.hgDeviceForgotten);
  } catch (error) {
    showError(String(error) || t.unknownError);
  } finally {
    btn.disabled = false;
  }
});

async function loadStatus(options = {}) {
  let data;
  try {
    data = await invoke('get_status');
  } catch (error) {
    showError(String(error) || translations[currentLang].statusFailed);
    return;
  }

  lastStatus = data;
  applyStatusLabels(data, Boolean(options.skipHealth));

  if (data.lastFetchError && (data.usingFallback || data.usingCache)) {
    if (data.lastFetchError !== lastDomainError) {
      lastDomainError = data.lastFetchError;
      showError(
        translations[currentLang].domainRefreshFailed.replace('{e}', data.lastFetchError)
      );
    }
  } else {
    lastDomainError = '';
  }
}

toggle.addEventListener('change', async () => {
  const t = translations[currentLang];
  showError(null);
  lastVerifiedConnectionState = null;
  resetDialBaseline();

  if (toggle.checked && lastStatus?.connectionMode === 'tun' && !lastStatus?.tunReady) {
    if (typeof window.confirmTunElevation !== 'function') {
      toggle.checked = false;
      renderConnectionMode(lastStatus);
      return;
    }
    const okay = await window.confirmTunElevation();
    if (!okay) {
      toggle.checked = false;
      renderConnectionMode(lastStatus);
      return;
    }
    setLoading(true, t.tunElevating);
    try {
      await invoke('launch_tun_helper');
    } catch (error) {
      showError(describeEnableError(error) || t.unknownError);
      toggle.checked = false;
      setLoading(false);
      renderConnectionMode(lastStatus);
      return;
    }
  }

  setLoading(true, toggle.checked ? t.enabling : t.disabling);

  const port = Number.parseInt(portInput.value, 10) || 11032;
  let ok = false;

  try {
    await invoke('set_port', { httpPort: port });
    const res = toggle.checked
      ? await invoke('enable_proxy')
      : await invoke('disable_proxy');

    ok = Boolean(res && res.success);
    if (!ok) showError(describeEnableError(res?.error) || t.unknownError);
  } catch (error) {
    showError(describeEnableError(error) || t.unknownError);
  } finally {
    setLoading(false);
  }

  await loadStatus();
});

portInput.addEventListener('change', async () => {
  const t = translations[currentLang];
  const port = Number.parseInt(portInput.value, 10);

  if (!port || port < 1024 || port > 65535) {
    showError(t.invalidPort);
    portInput.value = lastStatus?.httpProxyPort || 11032;
    return;
  }

  try {
    await invoke('set_port', { httpPort: port });
    lastVerifiedConnectionState = null;
    resetDialBaseline();
    const state = await invoke('get_state');
    if (state.enabled) {
      setLoading(true, t.reloading);
      await invoke('enable_proxy');
      setLoading(false);
      await loadStatus();
    }
  } catch (error) {
    setLoading(false);
    showError(String(error) || t.unknownError);
  }
});

function updateGateUI() {
  const t = translations[currentLang];
  if (gateRunning) {
    btnSetup.textContent = t.running;
    btnSetup.disabled = true;
    gateStatus.classList.remove('hidden');
    gateStatusText.textContent = t.engineRunning;
  } else {
    btnSetup.textContent = t.installStart;
    btnSetup.disabled = !parsedConfig;
    gateStatus.classList.add('hidden');
  }
}

btnSetup.addEventListener('click', async () => {
  const t = translations[currentLang];
  setLoading(true, t.connecting);

  try {
    const res = await invoke('connect_gate');
    if (res && res.success) {
      gateRunning = true;
    } else {
      showError(res?.error || t.connectFailed);
    }
  } catch (error) {
    showError(String(error) || t.connectFailed);
  } finally {
    setLoading(false);
    updateGateUI();
  }
});

/* ------------------------------------------------------------------ */
/* Bypass list                                                         */
/* ------------------------------------------------------------------ */

function missingPresetDomains(preset) {
  const current = new Set(bypassDomains);
  return preset.filter((domain) => !current.has(domain));
}

function updateGooglePreset() {
  if (!googlePreset || !googlePresetAction) return;

  const t = translations[currentLang];
  const missing = missingPresetDomains(GOOGLE_PRESET_DOMAINS);
  const allAdded = missing.length === 0;

  googlePreset.disabled = allAdded;
  googlePresetAction.textContent = allAdded
    ? t.bypassPresetAdded
    : t.bypassPresetAdd.replace('{n}', String(missing.length));

  if (googleAiPreset && googleAiPresetAction) {
    const stillDirect = GOOGLE_AI_CRITICAL_DOMAINS.filter((domain) =>
      bypassDomains.includes(domain)
    );
    googleAiPreset.disabled = stillDirect.length === 0;
    googleAiPresetAction.textContent = stillDirect.length
      ? t.bypassPresetFix.replace('{n}', String(stillDirect.length))
      : t.bypassPresetAdded;
  }
}

function bypassEmptyState(message, hint) {
  const empty = document.createElement('div');
  empty.className = 'bypass-empty';

  const icon = document.createElement('span');
  icon.innerHTML =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l7 3v5c0 4.6-3 8.4-7 10-4-1.6-7-5.4-7-10V6l7-3z"/><path d="M8.5 12h7"/></svg>';
  empty.appendChild(icon);

  const text = document.createElement('span');
  text.textContent = message;
  empty.appendChild(text);

  if (hint) {
    const small = document.createElement('small');
    small.textContent = hint;
    empty.appendChild(small);
  }

  return empty;
}

function bypassRow(domain) {
  const t = translations[currentLang];
  const item = document.createElement('div');
  item.className = 'bypass-item';

  const globe = document.createElement('span');
  globe.className = 'globe';
  globe.innerHTML =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a15 15 0 0 1 0 18a15 15 0 0 1 0-18z"/></svg>';
  item.appendChild(globe);

  const label = document.createElement('span');
  label.className = 'bypass-domain';
  label.textContent = domain;
  label.title = domain;
  item.appendChild(label);

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.className = 'bypass-remove';
  remove.innerHTML =
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>';
  remove.title = t.bypassRemove;
  remove.setAttribute('aria-label', `${t.bypassRemove}: ${domain}`);
  remove.addEventListener('click', () => removeBypassDomain(domain, remove));
  item.appendChild(remove);

  return item;
}

function renderBypassDomains(domains) {
  const t = translations[currentLang];
  bypassDomains = Array.isArray(domains) ? domains : [];

  bypassCount.textContent = String(bypassDomains.length);
  statBypass.textContent = String(bypassDomains.length);
  quickBypassCount.textContent = bypassDomains.length
    ? t.bypassCountLabel.replace('{n}', String(bypassDomains.length))
    : t.bypassNone;

  updateGooglePreset();

  const query = (bypassSearch?.value || '').trim().toLowerCase();
  const filtered = query
    ? bypassDomains.filter((domain) => domain.toLowerCase().includes(query))
    : bypassDomains;

  bypassList.innerHTML = '';

  if (bypassDomains.length === 0) {
    bypassList.appendChild(bypassEmptyState(t.bypassEmpty, t.bypassEmptyHint));
    return;
  }

  if (filtered.length === 0) {
    bypassList.appendChild(bypassEmptyState(t.bypassNoResults, t.bypassNoResultsHint));
    return;
  }

  const fragment = document.createDocumentFragment();
  filtered.forEach((domain) => fragment.appendChild(bypassRow(domain)));
  bypassList.appendChild(fragment);
}

async function loadBypassDomains() {
  try {
    const res = await invoke('get_bypass_domains');
    renderBypassDomains(res.domains || []);
  } catch (_) {
    // Non-fatal: the bypass page simply stays empty.
  }
}

async function addBypassDomain() {
  const t = translations[currentLang];
  const value = bypassInput.value.trim();
  if (!value) {
    bypassInput.focus();
    return;
  }

  btnAddBypass.disabled = true;
  try {
    const res = await invoke('add_bypass_domain', { domain: value });
    bypassInput.value = '';
    bypassInput.classList.remove('bad');
    showError(null);
    if (Array.isArray(res?.domains)) {
      renderBypassDomains(res.domains);
    } else {
      await loadBypassDomains();
    }
  } catch (_) {
    bypassInput.classList.add('bad');
    showError(t.bypassInvalid);
    bypassInput.focus();
  } finally {
    btnAddBypass.disabled = false;
  }
}

async function removeBypassDomain(domain, button) {
  const t = translations[currentLang];
  if (button) button.disabled = true;
  try {
    const res = await invoke('remove_bypass_domain', { domain });
    showError(null);
    if (Array.isArray(res?.domains)) {
      renderBypassDomains(res.domains);
    } else {
      await loadBypassDomains();
    }
  } catch (error) {
    showError(String(error) || t.bypassRemoveFailed);
    if (button) button.disabled = false;
  }
}

bypassForm.addEventListener('submit', (event) => {
  event.preventDefault();
  addBypassDomain();
});

bypassSearch.addEventListener('input', () => {
  renderBypassDomains(bypassDomains);
});

googlePreset.addEventListener('click', async () => {
  const t = translations[currentLang];
  const missing = missingPresetDomains(GOOGLE_PRESET_DOMAINS);
  if (missing.length === 0) return;

  googlePreset.disabled = true;
  try {
    const merged = [...new Set([...bypassDomains, ...missing])].sort();
    const res = await invoke('set_bypass_domains', { domains: merged });
    showError(null);
    if (Array.isArray(res?.domains)) {
      renderBypassDomains(res.domains);
    } else {
      await loadBypassDomains();
    }
  } catch (error) {
    showError(String(error) || t.bypassPresetFailed);
  } finally {
    updateGooglePreset();
  }
});

// One click undoes the old preset's damage: the identity and image hosts
// in GOOGLE_AI_CRITICAL_DOMAINS never belong on the direct list when
// Gemini/Flow must work.
if (googleAiPreset) {
  googleAiPreset.addEventListener('click', async () => {
    const t = translations[currentLang];
    const remaining = bypassDomains.filter(
      (domain) => !GOOGLE_AI_CRITICAL_DOMAINS.includes(domain)
    );
    if (remaining.length === bypassDomains.length) return;

    googleAiPreset.disabled = true;
    try {
      const res = await invoke('set_bypass_domains', { domains: remaining });
      showError(null);
      showNotice(t.bypassPresetFixed);
      if (Array.isArray(res?.domains)) {
        renderBypassDomains(res.domains);
      } else {
        await loadBypassDomains();
      }
    } catch (error) {
      showError(String(error) || t.bypassPresetFailed);
    } finally {
      updateGooglePreset();
    }
  });
}

/* ------------------------------------------------------------------ */
/* Domain refresh                                                      */
/* ------------------------------------------------------------------ */

btnRefreshDomains.addEventListener('click', async () => {
  const t = translations[currentLang];
  const now = Date.now();

  if (now - lastRefreshTime < 10000) {
    const remaining = Math.ceil((10000 - (now - lastRefreshTime)) / 1000);
    showError(t.refreshWait.replace('{s}', String(remaining)));
    return;
  }

  lastRefreshTime = now;
  btnRefreshDomains.disabled = true;
  btnRefreshDomains.classList.add('refreshing');

  const tick = () => {
    const remaining = Math.ceil((10000 - (Date.now() - lastRefreshTime)) / 1000);
    btnRefreshDomains.textContent = remaining > 0 ? `${remaining}s` : t.refreshDomains;
  };
  refreshTimer = setInterval(tick, 500);

  try {
    await invoke('refresh_domains');
    await loadStatus();
  } catch (error) {
    showError(String(error) || t.refreshFailed);
  } finally {
    clearInterval(refreshTimer);
    refreshTimer = null;
    btnRefreshDomains.textContent = t.refreshDomains;
    btnRefreshDomains.disabled = false;
    btnRefreshDomains.classList.remove('refreshing');
  }
});

/* ------------------------------------------------------------------ */
/* Updates                                                             */
/* ------------------------------------------------------------------ */

const FALLBACK_DOWNLOAD_URL = 'https://github.com/haioco/haiopass/releases/latest';

function openDownloadPage() {
  const url = pendingUpdate?.downloadUrl || FALLBACK_DOWNLOAD_URL;
  if (window.__TAURI__?.shell?.open) {
    window.__TAURI__.shell.open(url);
  } else {
    window.open(url, '_blank', 'noopener');
  }
}

function renderUpdateBanner() {
  const t = translations[currentLang];
  if (!pendingUpdate) {
    updateBanner.classList.add('hidden');
    return;
  }
  const base = t.updateAvailable.replace('{v}', `v${pendingUpdate.version}`);
  if (pendingUpdate.manual) {
    // Install location is read-only (e.g. a system .deb): offer the manual
    // download instead of an install button that only fails.
    updateText.textContent = `${base} — ${t.updateManualHint}`;
    btnInstallUpdate.textContent = t.downloadUpdate;
  } else {
    updateText.textContent = base;
    btnInstallUpdate.textContent = t.installUpdate;
  }
  updateBanner.classList.remove('hidden');
}

btnDismissUpdate?.addEventListener('click', () => {
  updateBanner.classList.add('hidden');
});

btnInstallUpdate.addEventListener('click', async () => {
  const t = translations[currentLang];

  if (pendingUpdate?.manual) {
    openDownloadPage();
    return;
  }

  btnInstallUpdate.disabled = true;
  setLoading(true, t.updating);

  try {
    await invoke('install_update');
    setLoading(false);
    showError(t.updateRestart);
  } catch (error) {
    setLoading(false);
    const raw = String(error || '');
    if (/not writable|Permission denied|os error 13|Access is denied/i.test(raw)) {
      // Backend already maps this class to a friendly message with the
      // download URL; switch the banner to manual mode as belt-and-braces.
      pendingUpdate = {
        ...(pendingUpdate || {}),
        manual: true,
        downloadUrl: pendingUpdate?.downloadUrl || FALLBACK_DOWNLOAD_URL,
      };
      renderUpdateBanner();
      showNotice(`${t.updateManualHint} ${pendingUpdate.downloadUrl}`);
    } else {
      showError(raw || t.updateFailed);
    }
    btnInstallUpdate.disabled = false;
  }
});

async function checkForUpdates() {
  try {
    const res = await invoke('check_for_updates');
    if (res && res.available) {
      pendingUpdate = {
        version: res.version,
        notes: res.notes,
        manual: Boolean(res.manual),
        downloadUrl: res.downloadUrl || FALLBACK_DOWNLOAD_URL,
      };
      renderUpdateBanner();
    }
  } catch (_) {
    // Non-fatal — updater endpoint may be unreachable.
  }
}

/* ------------------------------------------------------------------ */
/* Backend events                                                      */
/* ------------------------------------------------------------------ */

listen('status:update', () => {
  loadStatus();
});

listen('update:available', (data) => {
  pendingUpdate = {
    version: data.version,
    notes: data.notes,
    manual: Boolean(data.manual),
    downloadUrl: data.downloadUrl || FALLBACK_DOWNLOAD_URL,
  };
  renderUpdateBanner();
});

listen('tunnel:status', (data) => {
  gateRunning = Boolean(data.running);
  updateGateUI();
});

listen('health:check', (data) => {
  if (!toggle.checked || needsProxyConsent) return;
  renderConnectionResult(data);
});

// The backend moved to a free port because the configured one was taken or
// reserved by Windows. Tell the user; their browser/PAC is already updated.
listen('port:changed', (data) => {
  const t = translations[currentLang];
  showNotice(t.portMoved.replace('{port}', String(data.httpPort)));
});

listen('domains:updated', () => {
  if (toggle.checked) loadStatus({ skipHealth: true });
});

listen('health:failed', (data) => {
  if (!toggle.checked || needsProxyConsent) return;
  const text = connectionMessage(data);
  setConn('failed', text);
  showError(text);
});

/* ------------------------------------------------------------------ */
/* Init                                                                */
/* ------------------------------------------------------------------ */

async function init() {
  initTheme(updateThemeUI);
  setLanguage(readStoredLang());
  updateThemeUI(getThemeMode(), getResolvedTheme());
  setConn('off', translations[currentLang].proxyOff);

  // Portal initialisation is additive: if it fails, the VPN UI keeps working.
  await initPortal().catch(() => {});

  const config = await loadConfig();
  if (config) {
    await Promise.all([loadStatus(), loadBypassDomains()]);
  } else {
    await loadBypassDomains();
  }
  refreshHomeCard();
  checkForUpdates();
}

init();

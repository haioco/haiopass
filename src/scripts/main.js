import { invoke, listen } from './invoke.js';
import { translations } from './i18n.js';
import { initTheme, getThemeMode, getResolvedTheme, setThemeMode, toggleTheme } from './theme.js';
import { initPortal, copyToClipboard } from './portal.js';
import './settings.js';

const $ = (id) => document.getElementById(id);

const configInput = $('configInput');
const configStatus = $('configStatus');
const saveConfigBtn = $('saveConfigBtn');
const toggle = $('proxyToggle');
const toggleTitle = $('toggleTitle');
const domainCount = $('domainCount');
const domainMeta = $('domainMeta');
const statusBadge = $('statusBadge');

// Manual window controls for the frameless window (native title bar removed
// in tauri.conf.json). Close still goes through the Rust close handler, so
// the hide-to-tray behaviour is preserved.
for (const [id, action] of [
  ['winClose', 'close'],
  ['winMinimize', 'minimize'],
  ['winMaximize', 'toggleMaximize'],
]) {
  $(id)?.addEventListener('click', async () => {
    try {
      const win = window.__TAURI__?.window?.getCurrentWindow?.();
      if (win?.[action]) await win[action]();
    } catch (_) {
      /* window API unavailable (e.g. plain browser preview) */
    }
  });
}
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
const connectionModeGroup = $('connectionModeGroup');
const connectionModeRadios = Array.from(
  document.querySelectorAll('input[name="connectionMode"]')
);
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
const bypassInput = $('bypassInput');
const bypassForm = $('bypassForm');
const bypassSearch = $('bypassSearch');
const bypassList = $('bypassList');
const bypassCount = $('bypassCount');
const quickBypassCount = $('quickBypassCount');
const btnAddBypass = $('btnAddBypass');
const btnRefreshDomains = $('btnRefreshDomains');
const btnRefreshDomainsLabel = $('btnRefreshDomainsLabel');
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
  connStatus.className = state;
  statusOrb.dataset.state = state;
  const heroCard = $('heroCard');
  if (heroCard) heroCard.dataset.state = state;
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
  const textNode = node.querySelector('[data-badge-text]') || node;
  const device = data?.deviceIdentity;
  if (device) {
    textNode.textContent = t.hgDeviceBadge.replace(
      '{id}',
      device.fingerprintPrefix ? device.fingerprintPrefix.slice(0, 8) : ''
    );
    node.classList.remove('hidden');
  } else if (data?.configSource === 'haiogate') {
    textNode.textContent = t.hgTab;
    node.classList.remove('hidden');
  } else {
    textNode.textContent = '';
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
let trafficHistUp = [];
let trafficHistDown = [];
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
  trafficHistUp = [];
  trafficHistDown = [];
  for (const id of ['trafficDownArea', 'trafficDownLine', 'trafficUpLine']) {
    $(id)?.setAttribute('d', '');
  }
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
  if (trafficTotal) {
    const totalValue = trafficTotal.querySelector('[data-traffic-total-value]');
    if (totalValue) totalValue.textContent = formatBytes(sent + recv);
    else trafficTotal.textContent = `${t.trafficTotal}: ${formatBytes(sent + recv)}`;
  }
  // Sparkline history (last 30 one-second samples), drawn like the template.
  trafficHistUp = [...trafficHistUp, upRate].slice(-30);
  trafficHistDown = [...trafficHistDown, downRate].slice(-30);
  const sparkMax = Math.max(1, ...trafficHistDown, ...trafficHistUp);
  const buildSpark = (vals) => {
    if (vals.length < 2) return { line: '', area: '' };
    const w = 100;
    const h = 32;
    const step = w / (vals.length - 1);
    const pts = vals.map((v, i) => [i * step, h - 2 - (v / sparkMax) * (h - 6)]);
    const line = pts.map(([x, y], i) => `${i ? 'L' : 'M'}${x.toFixed(1)} ${y.toFixed(1)}`).join(' ');
    return { line, area: `${line} L${w} ${h} L0 ${h} Z` };
  };
  const downSpark = buildSpark(trafficHistDown);
  const upSpark = buildSpark(trafficHistUp);
  $('trafficDownArea')?.setAttribute('d', downSpark.area);
  $('trafficDownLine')?.setAttribute('d', downSpark.line);
  $('trafficUpLine')?.setAttribute('d', upSpark.line);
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
  const modeSeg = $('modeSeg');
  if (modeSeg) modeSeg.dataset.i = mode === 'tun' ? '1' : '0';

  if (connectionModeRadios.length) {
    for (const radio of connectionModeRadios) {
      const selected = radio.value === mode;
      if (radio.checked !== selected) radio.checked = selected;
      radio.closest('.connection-mode-pill')?.classList.toggle('selected', selected);
    }
    if (connectionModeGroup) {
      connectionModeGroup.dataset.current = mode;
      connectionModeGroup.setAttribute('aria-label', t.connectionMode);
    }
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
  if (statusBadge) {
    statusBadge.textContent = enabled ? 'ON' : 'OFF';
    statusBadge.classList.toggle('on', enabled);
  }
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
    link.innerHTML = `${t.domainsLink} <svg class="domain-link-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path opacity="0.4" fill-rule="evenodd" clip-rule="evenodd" d="M16.8088 4.19116C15.2206 2.60295 12.6456 2.60295 11.0574 4.19116L8.19116 7.05741C6.60295 8.64563 6.60295 11.2206 8.19116 12.8088C9.73975 14.3574 12.2271 14.3961 13.8219 12.9247C14.2279 12.5503 14.8605 12.5757 15.235 12.9817C15.6095 13.3876 15.584 14.0202 15.1781 14.3947C12.7976 16.5909 9.08752 16.5336 6.77695 14.2231C4.40768 11.8538 4.40768 8.01246 6.77695 5.6432L9.6432 2.77695C12.0125 0.407685 15.8538 0.407685 18.2231 2.77695C20.5923 5.14621 20.5923 8.98754 18.2231 11.3568L17.7587 11.8211C17.3682 12.2117 16.735 12.2117 16.3445 11.8211C15.954 11.4306 15.954 10.7975 16.3445 10.4069L16.8088 9.94258C18.3971 8.35437 18.3971 5.77937 16.8088 4.19116Z" fill="currentColor"/><path fill-rule="evenodd" clip-rule="evenodd" d="M5.68501 12.7371C3.40809 15.1129 3.43874 18.8848 5.77695 21.223C8.14621 23.5923 11.9875 23.5923 14.3568 21.223L17.2231 18.3568C19.5923 15.9875 19.5923 12.1462 17.2231 9.77694C14.9125 7.46636 11.2024 7.40914 8.82193 9.60526C8.416 9.97975 8.39052 10.6124 8.765 11.0183C9.13949 11.4243 9.77214 11.4497 10.1781 11.0753C11.7729 9.60392 14.2602 9.64256 15.8088 11.1912C17.3971 12.7794 17.3971 15.3544 15.8088 16.9426L12.9426 19.8088C11.3544 21.397 8.77937 21.397 7.19116 19.8088C5.70006 18.3177 5.60888 15.9568 6.91764 14.3594C6.87019 14.3148 6.82329 14.2694 6.77695 14.2231C6.32784 13.7739 5.96386 13.2719 5.68501 12.7371Z" fill="currentColor"/></svg>`;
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
  const match = (uri || '').trim().match(
    /^(?:trojan|haio):\/\/([^@]+)@([^:/?#]+):(\d+)(?:\?([^#]*))?/i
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
  return { password, server, port, sni, raw: uri.trim() };
}

async function loadConfig() {
  try {
    const state = await invoke('get_state');
    if (state.accessUrl) {
      configInput.value = state.accessUrl;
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

saveConfigBtn.addEventListener('click', async () => {
  const t = translations[currentLang];
  const parsed = parseAccessKey(configInput.value);

  if (!parsed) {
    configInput.classList.add('bad');
    setConfigStatus(t.invalidConfig, false);
    showError(t.invalidConfig);
    return;
  }

  configInput.classList.remove('bad');
  saveConfigBtn.disabled = true;

  try {
    const res = await invoke('save_config', { accessUrl: parsed.raw });
    if (!res || !res.success) {
      setConfigStatus(t.saveFailed, false);
      showError(t.saveFailed);
      return;
    }

    parsedConfig = parsed;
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
    saveConfigBtn.textContent = `\u2713 ${t.saved}`;
    setTimeout(() => {
      saveConfigBtn.textContent = translations[currentLang].saveConfig;
    }, 1800);

    showDashboard();
    window.portalModule?.refreshSession?.();
    await loadStatus();
  } catch (error) {
    setConfigStatus(String(error) || t.saveFailed, false);
    showError(String(error) || t.saveFailed);
  } finally {
    saveConfigBtn.disabled = false;
  }
});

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
  if (configInput.value && parseAccessKey(configInput.value)) {
    return configInput.value.trim();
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
      if (statusBadge) {
        statusBadge.textContent = 'OFF';
        statusBadge.classList.remove('on');
      }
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
    '<svg viewBox="0 0 24 25" fill="none" aria-hidden="true"><path opacity="0.4" d="M7.75783 2.93555C8.94996 2.31794 10.3168 1.75 11.9981 1.75C13.6794 1.75 15.0467 2.31795 16.2395 2.93554C16.5998 3.12212 16.9346 3.30669 17.2545 3.48308L17.2546 3.48309C18.0376 3.91479 18.7317 4.29744 19.4937 4.54044C19.9409 4.68307 20.3371 4.80941 20.618 4.91946C20.8825 5.02304 21.1967 5.16499 21.4197 5.41278C21.6201 5.63537 21.723 5.88529 21.7912 6.12434C21.8532 6.34133 21.9061 6.63515 21.9569 6.917C23.1952 13.7824 20.4909 20.2869 13.8807 22.8179C13.2309 23.0667 12.7524 23.25 12.0014 23.25C11.2503 23.25 10.7718 23.0667 10.122 22.8179C3.51154 20.287 0.804551 13.7827 2.04249 6.91705C2.09328 6.63523 2.14621 6.34148 2.20814 6.1245C2.27636 5.88547 2.37926 5.63558 2.57954 5.41299C2.8025 5.1652 3.11675 5.02321 3.38117 4.9196C3.66209 4.80951 4.05832 4.6831 4.5056 4.54039C5.26717 4.2974 5.96064 3.91486 6.7431 3.48322L6.74312 3.48321C7.06292 3.3068 7.39758 3.12218 7.75783 2.93555Z" fill="currentColor"/><path d="M17.9426 9.16643C18.127 9.68702 17.8544 10.2585 17.3338 10.4429C16.8002 10.6319 16.1837 11.0388 15.5307 11.6115C14.888 12.1751 14.2628 12.8521 13.7091 13.5159C13.1572 14.1774 12.6885 14.8111 12.3574 15.2801C12.1922 15.5141 11.8441 16.0365 11.8441 16.0365C11.6508 16.3406 11.3087 16.5174 10.9489 16.499C10.5889 16.4805 10.2668 16.2698 10.1056 15.9475C9.66489 15.0661 9.11042 14.5149 8.90638 14.4959C8.39799 14.4487 8 14.021 8 13.5003C8 12.948 8.44772 12.5003 9 12.5003C9.55228 12.5003 9.9053 12.7353 10.1797 12.9182C10.454 13.1011 10.7416 13.3538 11.0304 13.6997C11.3456 13.2689 11.734 12.7613 12.1733 12.2347C12.7666 11.5235 13.465 10.7629 14.212 10.1078C14.9486 9.46179 15.788 8.86865 16.6662 8.55765C17.1868 8.37327 17.7582 8.64583 17.9426 9.16643Z" fill="currentColor"/></svg>';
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
    '<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M14.1219 2.42494L13.4589 1.51013C13.3666 1.38275 13.3205 1.31907 13.2501 1.28619C13.1798 1.25332 13.1052 1.2585 12.956 1.26887C11.2563 1.38696 9.70751 2.05341 8.48518 3.09261C8.42063 3.14749 8.46021 3.24738 8.54479 3.25236C9.52542 3.31009 10.0473 3.85491 10.6189 4.45921C11.5024 5.39328 12.1971 5.31605 12.5228 5.14389C12.6559 5.07354 12.6804 5.02376 12.6888 5.0066L12.6894 5.00536C12.716 4.95167 12.7271 4.89428 12.7667 4.67698C12.7998 4.49538 12.8573 4.18363 13.0565 3.88263C13.2672 3.56432 13.5817 3.33226 13.9964 3.16784C14.1693 3.0993 14.2225 3.00334 14.2417 2.91286C14.2656 2.80011 14.2463 2.62069 14.1219 2.42494Z" fill="currentColor"/><path d="M15.0713 16.3543C15.1862 16.4505 15.2436 16.4987 15.3162 16.5143C15.3888 16.5299 15.4573 16.5107 15.5944 16.4724C18.063 15.7809 20.0337 13.8971 20.8471 11.4808C20.9538 11.1637 21.0072 11.0052 20.9174 10.8802C20.8276 10.7553 20.6511 10.7553 20.2981 10.7553H20.0007C19.5009 10.7553 19.2273 10.9397 18.826 11.216L18.8117 11.2258C18.3967 11.5115 17.7907 11.9288 16.8536 11.7413C15.6187 11.4942 15.0282 11.5599 14.7736 11.6776C14.6787 11.7215 14.6406 11.7678 14.6137 11.822C14.578 11.894 14.5423 12.0255 14.5423 12.2572L14.5424 12.3444C14.5426 12.8556 14.5428 13.2419 14.4551 13.5942C14.3638 13.9608 14.1823 14.2725 13.9589 14.6563L13.9207 14.7218C13.7757 14.9714 13.748 15.1096 13.7509 15.1739C13.7519 15.1956 13.7562 15.2141 13.7712 15.2399C13.7886 15.2696 13.832 15.3277 13.9366 15.4053C13.9486 15.4141 13.9603 15.4233 13.9716 15.4329L15.0713 16.3543Z" fill="currentColor"/><path opacity="0.4" d="M15.5408 1.91473C15.4432 1.70221 15.3944 1.59595 15.4372 1.5472C15.4799 1.49846 15.5824 1.53008 15.7874 1.59334C18.951 2.56974 21.25 5.51843 21.25 9.00437C21.25 9.1438 21.1353 9.25451 20.9959 9.25451H20C19.0266 9.25451 18.4232 9.67059 18.0089 9.95627L17.9751 9.97953C17.5739 10.2557 17.433 10.3269 17.1471 10.2696C15.882 10.0165 14.8684 9.98019 14.1437 10.3153C13.7491 10.4977 13.4538 10.7837 13.2697 11.1541C13.0945 11.5069 13.0416 11.8925 13.0416 12.2573C13.0416 12.895 13.0362 13.0815 12.9989 13.2313C12.9654 13.3659 12.9024 13.4872 12.6234 13.9674C12.4302 14.2997 12.2296 14.7435 12.2517 15.2405C12.2757 15.7833 12.555 16.2426 13.0235 16.5967C13.0846 16.6479 13.0459 16.746 12.9664 16.7406C8.93511 16.4663 5.75 13.1075 5.75 9.00437C5.75 7.62724 6.10879 6.33395 6.73795 5.21299C6.85919 4.99698 6.91981 4.88898 7.03683 4.82046C7.15385 4.75195 7.28854 4.75195 7.55792 4.75195H8.47603C8.79051 4.77416 8.95032 4.87935 9.52878 5.49091C10.7445 6.77617 12.149 7.03858 13.2228 6.47097C13.6112 6.26567 13.8722 5.99578 14.0327 5.67187C14.1602 5.41454 14.2071 5.1445 14.2335 4.99253L14.2417 4.94614C14.2733 4.77267 14.2918 4.73349 14.3065 4.71129C14.3113 4.70385 14.3517 4.6411 14.5482 4.56319C15.1782 4.31343 15.5824 3.81714 15.7082 3.2248C15.8042 2.7728 15.7278 2.32193 15.5408 1.91473Z" fill="currentColor"/><path fill-rule="evenodd" clip-rule="evenodd" d="M7.21699 1.30292C7.60198 1.6989 7.59306 2.33201 7.19708 2.71699C5.53044 4.33735 4.5 6.59051 4.5 9.08251C4.5 13.9997 8.52161 18 13.5 18C15.9559 18 18.1791 17.0267 19.8029 15.448C20.1989 15.063 20.832 15.072 21.217 15.4679C21.602 15.8639 21.5931 16.497 21.1971 16.882C19.2134 18.8106 16.495 20 13.5 20V21H14.5C15.0523 21 15.5 21.4477 15.5 22C15.5 22.5523 15.0523 23 14.5 23H10.5C9.94772 23 9.5 22.5523 9.5 22C9.5 21.4477 9.94772 21 10.5 21H11.5V19.8199C6.38488 18.8869 2.5 14.4404 2.5 9.08251C2.5 6.02589 3.76683 3.26255 5.80292 1.28301C6.1989 0.898021 6.83201 0.906936 7.21699 1.30292Z" fill="currentColor"/></svg>';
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
    '<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path opacity="0.4" fill-rule="evenodd" clip-rule="evenodd" d="M19.8841 4.11612C20.3723 4.60427 20.3723 5.39573 19.8841 5.88388L5.88413 19.8839C5.39597 20.372 4.60452 20.372 4.11636 19.8839C3.62821 19.3957 3.62821 18.6043 4.11636 18.1161L18.1164 4.11612C18.6045 3.62796 19.396 3.62796 19.8841 4.11612Z" fill="currentColor"/><path fill-rule="evenodd" clip-rule="evenodd" d="M4.11636 4.11612C4.60452 3.62796 5.39597 3.62796 5.88413 4.11612L19.8841 18.1161C20.3723 18.6043 20.3723 19.3957 19.8841 19.8839C19.396 20.372 18.6045 20.372 18.1164 19.8839L4.11636 5.88388C3.62821 5.39573 3.62821 4.60427 4.11636 4.11612Z" fill="currentColor"/></svg>';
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
    const label = remaining > 0 ? `${remaining}s` : t.refreshDomains;
    if (btnRefreshDomainsLabel) btnRefreshDomainsLabel.textContent = label;
    else btnRefreshDomains.textContent = label;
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
    if (btnRefreshDomainsLabel) btnRefreshDomainsLabel.textContent = t.refreshDomains;
    else btnRefreshDomains.textContent = t.refreshDomains;
    btnRefreshDomains.disabled = false;
    btnRefreshDomains.classList.remove('refreshing');
  }
});

/* ------------------------------------------------------------------ */
/* Updates                                                             */
/* ------------------------------------------------------------------ */

function renderUpdateBanner() {
  const t = translations[currentLang];
  if (!pendingUpdate) {
    updateBanner.classList.add('hidden');
    return;
  }
  updateText.textContent = t.updateAvailable.replace('{v}', `v${pendingUpdate.version}`);
  btnInstallUpdate.textContent = t.installUpdate;
  updateBanner.classList.remove('hidden');
}

btnInstallUpdate.addEventListener('click', async () => {
  const t = translations[currentLang];
  btnInstallUpdate.disabled = true;
  setLoading(true, t.updating);

  try {
    await invoke('install_update');
    setLoading(false);
    showError(t.updateRestart);
  } catch (error) {
    setLoading(false);
    showError(String(error) || t.updateFailed);
    btnInstallUpdate.disabled = false;
  }
});

async function checkForUpdates() {
  try {
    const res = await invoke('check_for_updates');
    if (res && res.available) {
      pendingUpdate = { version: res.version, notes: res.notes };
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
  pendingUpdate = { version: data.version, notes: data.notes };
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

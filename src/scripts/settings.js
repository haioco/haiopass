import { invoke, listen } from './invoke.js';
import { translations } from './i18n.js';

const presetsList = document.getElementById('presetsList');
const autostartToggle = document.getElementById('autostartToggle');
const closeToTrayToggle = document.getElementById('closeToTrayToggle');
const quicBlockToggle = document.getElementById('quicBlockToggle');
const gamingToggle = document.getElementById('gamingToggle');
const launchPath = document.getElementById('launchPath');
const launchBtn = document.getElementById('launchBtn');
const launchStatus = document.getElementById('launchStatus');
const launchPresets = document.getElementById('launchPresets');

const t = () => translations[document.documentElement.lang] || translations.en;

function reportError(message) {
  if (typeof window.showAppError === 'function') {
    window.showAppError(message);
  } else {
    console.error(message);
  }
}

export const PRESET_LABELS = {
  gradle: 'Gradle (Android Studio)',
  maven: 'Maven',
  pip: 'pip (Python)',
  docker: 'Docker',
  curl: 'curl',
};

// The exact file each preset rewrites while active — shown before the user
// flips a toggle, per the consent requirement.
const PRESET_FILES = {
  gradle: '~/.gradle/gradle.properties',
  maven: '~/.m2/settings.xml',
  pip: 'pip.ini (Windows) / ~/.config/pip/pip.conf',
  docker: '~/.docker/config.json',
  curl: '~/.curlrc',
};

function presetRow(name, label, available, enabled) {
  const text = t();
  const item = document.createElement('div');
  item.className = 'preset-item';

  const copy = document.createElement('div');
  copy.className = 'preset-copy';

  const title = document.createElement('div');
  title.className = 'preset-name';
  title.textContent = label;

  const status = document.createElement('div');
  status.className = `preset-status ${available ? 'available' : ''}`;
  status.textContent = available ? text.detected : text.notInstalled;

  const file = document.createElement('div');
  file.className = 'preset-file';
  file.textContent = `${text.modifies} ${PRESET_FILES[name] || name}`;
  file.title = PRESET_FILES[name] || name;

  copy.append(title, status, file);
  item.appendChild(copy);

  const checkbox = document.createElement('input');
  checkbox.type = 'checkbox';
  checkbox.className = 'native-switch';
  checkbox.checked = enabled;
  checkbox.disabled = !available;
  checkbox.setAttribute('aria-label', `${text.presetToggle}: ${label}`);
  checkbox.addEventListener('change', async () => {
    checkbox.disabled = true;
    try {
      await invoke('toggle_preset', { name, on: checkbox.checked });
    } catch (error) {
      checkbox.checked = !checkbox.checked;
      reportError(String(error) || text.settingsLoadFailed);
    } finally {
      checkbox.disabled = !available;
    }
  });

  item.appendChild(checkbox);
  return item;
}

window.settingsModule = {
  async loadPresets() {
    const [data, state] = await Promise.all([
      invoke('get_presets'),
      invoke('get_state'),
    ]);
    const enabled = data.enabled || [];
    const available = new Set(data.available || []);

    presetsList.innerHTML = '';
    const fragment = document.createDocumentFragment();
    for (const [name, label] of Object.entries(PRESET_LABELS)) {
      fragment.appendChild(
        presetRow(name, label, available.has(name), enabled.includes(name))
      );
    }
    presetsList.appendChild(fragment);

    autostartToggle.checked = Boolean(state.autostart);
    closeToTrayToggle.checked = state.minimizeToTray !== false;
    quicBlockToggle.checked = Boolean(state.blockQuic);
    if (gamingToggle) gamingToggle.checked = Boolean(state.gamingMode);
  },
};

async function saveToggle(checkbox, command, payload) {
  const previous = !checkbox.checked;
  checkbox.disabled = true;
  try {
    await invoke(command, payload);
  } catch (error) {
    checkbox.checked = previous;
    reportError(String(error) || t().settingsLoadFailed);
  } finally {
    checkbox.disabled = false;
  }
}

autostartToggle.addEventListener('change', () => {
  saveToggle(autostartToggle, 'set_autostart', {
    enabled: autostartToggle.checked,
  });
});

closeToTrayToggle.addEventListener('change', () => {
  saveToggle(closeToTrayToggle, 'set_minimize_to_tray', {
    enabled: closeToTrayToggle.checked,
  });
});

quicBlockToggle.addEventListener('change', () => {
  saveToggle(quicBlockToggle, 'set_quic_block', {
    enabled: quicBlockToggle.checked,
  });
});

gamingToggle?.addEventListener('change', () => {
  saveToggle(gamingToggle, 'set_gaming_mode', {
    enabled: gamingToggle.checked,
  });
});

/* Per-app launch: no driver, just proxy environment variables. */
const LAUNCH_PRESETS = navigator.userAgent.includes('Windows')
  ? [
      ['Cursor', '%LOCALAPPDATA%\\Programs\\Cursor\\Cursor.exe'],
      ['VS Code', '%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe'],
      ['Docker', 'C:\\Program Files\\Docker\\Docker\\Docker Desktop.exe'],
      ['Terminal', 'C:\\Windows\\System32\\cmd.exe'],
    ]
  : navigator.userAgent.includes('Mac')
    ? [
        ['Cursor', '/Applications/Cursor.app/Contents/MacOS/Cursor'],
        ['VS Code', '/Applications/Visual Studio Code.app/Contents/MacOS/Electron'],
        ['Terminal', '/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal'],
      ]
    : [
        ['Cursor', '/usr/bin/cursor'],
        ['VS Code', '/usr/bin/code'],
        ['Terminal', '/usr/bin/x-terminal-emulator'],
      ];

function renderLaunchPresets() {
  if (!launchPresets) return;
  launchPresets.textContent = '';
  for (const [label, path] of LAUNCH_PRESETS) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'chip';
    chip.textContent = label;
    chip.addEventListener('click', () => {
      if (launchPath) launchPath.value = path;
    });
    launchPresets.appendChild(chip);
  }
}

renderLaunchPresets();

launchBtn?.addEventListener('click', async () => {
  const path = launchPath?.value.trim();
  if (!path) {
    if (launchStatus) launchStatus.textContent = t().launchNoPath;
    return;
  }
  launchBtn.disabled = true;
  try {
    await invoke('launch_app', { path });
    if (launchStatus) launchStatus.textContent = t().launchOk;
  } catch (error) {
    if (launchStatus) launchStatus.textContent = `${t().launchFailed}: ${error}`;
  } finally {
    launchBtn.disabled = false;
  }
});

// Refresh the preset rows when the UI language changes.
window.addEventListener('app:language', () => {
  if (presetsList.childElementCount > 0) {
    window.settingsModule.loadPresets().catch((error) => {
      reportError(String(error) || t().settingsLoadFailed);
    });
  }
});

/* ------------------------------------------------------------------ */
/* Diagnostics                                                         */
/* ------------------------------------------------------------------ */

const btnCopyDiagnostics = document.getElementById('btnCopyDiagnostics');
const btnRepairNetwork = document.getElementById('btnRepairNetwork');

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch (_) {
    // Tauri webviews without clipboard permission: fall back to a hidden
    // textarea + execCommand, which works everywhere.
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand('copy');
    area.remove();
    return ok;
  }
}

if (btnCopyDiagnostics) {
  btnCopyDiagnostics.addEventListener('click', async () => {
    btnCopyDiagnostics.disabled = true;
    try {
      const result = await invoke('collect_diagnostics');
      const text = result?.report || JSON.stringify(result, null, 2);
      const copied = await copyText(text);
      if (typeof window.showAppNotice === 'function') {
        window.showAppNotice(copied ? t().copyDiagnosticsDone : result?.path || '');
      }
    } catch (error) {
      reportError(String(error) || t().unknownError);
    } finally {
      btnCopyDiagnostics.disabled = false;
    }
  });
}

if (btnRepairNetwork) {
  btnRepairNetwork.addEventListener('click', async () => {
    btnRepairNetwork.disabled = true;
    try {
      await invoke('repair_winnat');
      if (typeof window.showAppNotice === 'function') {
        window.showAppNotice(t().networkRepairDone);
      }
    } catch (error) {
      reportError(String(error) || t().unknownError);
    } finally {
      btnRepairNetwork.disabled = false;
    }
  });
}

// Domain coverage check: tells the user (and support) whether a site is on
// the tunnel list before blaming the tunnel for a site that was never routed.
const domainCheckInput = document.getElementById('domainCheckInput');
const btnCheckDomain = document.getElementById('btnCheckDomain');
const domainCheckResult = document.getElementById('domainCheckResult');
const btnCopyDomainRequest = document.getElementById('btnCopyDomainRequest');
let lastCheckedDomain = '';

async function runDomainCheck() {
  const domain = domainCheckInput?.value.trim();
  if (!domain || !btnCheckDomain || !domainCheckResult) return;
  btnCheckDomain.disabled = true;
  domainCheckResult.classList.remove('hidden', 'ok', 'warn');
  btnCopyDomainRequest?.classList.add('hidden');
  try {
    const result = await invoke('check_domain', { domain });
    lastCheckedDomain = result.domain || domain;
    const text = result.proxied
      ? t().domainProxied
      : result.bypassed
        ? t().domainBypassed
        : t().domainNotListed;
    domainCheckResult.textContent = `${lastCheckedDomain}: ${text}`;
    domainCheckResult.classList.add(result.proxied ? 'ok' : 'warn');
    if (!result.proxied) btnCopyDomainRequest?.classList.remove('hidden');
  } catch (error) {
    domainCheckResult.textContent = String(error) || t().unknownError;
    domainCheckResult.classList.add('warn');
  } finally {
    btnCheckDomain.disabled = false;
  }
}

if (btnCheckDomain) {
  btnCheckDomain.addEventListener('click', runDomainCheck);
  domainCheckInput?.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      runDomainCheck();
    }
  });
}

if (btnCopyDomainRequest) {
  btnCopyDomainRequest.addEventListener('click', async () => {
    if (!lastCheckedDomain) return;
    const request =
      document.documentElement.lang === 'fa'
        ? `سلام، لطفاً دامنه ${lastCheckedDomain} را به فهرست تحریم‌شکن اضافه کنید. برنامه می‌گوید این دامنه در تونل نیست و سایت باز نمی‌شود.`
        : `Please add ${lastCheckedDomain} to the anti-sanction tunnel list. The app says it is not routed through the tunnel and the site does not open.`;
    const copied = await copyText(request);
    if (typeof window.showAppNotice === 'function') {
      window.showAppNotice(copied ? t().domainRequestCopied : request);
    }
  });
}

// OS proxy consent: shown once before the first system proxy takeover.
const consentModal = document.getElementById('consentModal');
if (consentModal) {
  listen('consent:os-proxy', () => {
    consentModal.classList.remove('hidden');
  });

  document.getElementById('consentAllow').addEventListener('click', async () => {
    consentModal.classList.add('hidden');
    try {
      await invoke('set_proxy_consent', { consent: true });
    } catch (error) {
      reportError(String(error) || t().unknownError);
    }
  });

  document.getElementById('consentDeny').addEventListener('click', async () => {
    consentModal.classList.add('hidden');
    try {
      // Without OS-proxy consent the tunnel cannot carry browser traffic;
      // leave the app in a truthful OFF state instead of a false "Connected".
      await invoke('disable_proxy');
    } catch (error) {
      reportError(String(error) || t().unknownError);
    }
  });
}

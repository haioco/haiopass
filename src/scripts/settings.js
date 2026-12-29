import { invoke, listen } from './invoke.js';
import { translations } from './i18n.js';

const presetsList = document.getElementById('presetsList');
const autostartToggle = document.getElementById('autostartToggle');
const closeToTrayToggle = document.getElementById('closeToTrayToggle');
const quicBlockToggle = document.getElementById('quicBlockToggle');
const gamingToggle = document.getElementById('gamingToggle');
const connectionModeGroup = document.getElementById('connectionModeGroup');
const connectionModeRadios = Array.from(
  document.querySelectorAll('input[name="connectionMode"]')
);
const launchStatus = document.getElementById('launchStatus');
const launchPresets = document.getElementById('launchPresets');
const perAppList = document.getElementById('perAppList');
const perAppEmpty = document.getElementById('perAppEmpty');
const perAppPath = document.getElementById('perAppPath');
const perAppName = document.getElementById('perAppName');
const perAppChromium = document.getElementById('perAppChromium');
const perAppBrowse = document.getElementById('perAppBrowse');
const perAppAdd = document.getElementById('perAppAdd');
const perAppRunningToggle = document.getElementById('perAppRunningToggle');
const perAppRunning = document.getElementById('perAppRunning');
const perAppRunningList = document.getElementById('perAppRunningList');
const perAppRunningSearch = document.getElementById('perAppRunningSearch');
const perAppRunningEmpty = document.getElementById('perAppRunningEmpty');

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
  kiri: 'Kiri',
  curl: 'curl',
};

// The exact file each preset rewrites while active — shown before the user
// flips a toggle, per the consent requirement.
const PRESET_FILES = {
  gradle: '~/.gradle/gradle.properties',
  maven: '~/.m2/settings.xml',
  pip: 'pip.ini (Windows) / ~/.config/pip/pip.conf',
  docker: '~/.docker/config.json',
  kiri: '~/.kiri/proxy.json · /var/lib/kiri-daemon/.kiri/proxy.json',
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
    if (connectionModeRadios.length) {
      const mode = state.connectionMode === 'tun' ? 'tun' : 'proxy';
      applyConnectionModeSelection(mode);
    }

    await refreshPerAppList();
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

function applyConnectionModeSelection(mode) {
  const normalized = mode === 'tun' ? 'tun' : 'proxy';
  for (const radio of connectionModeRadios) {
    const selected = radio.value === normalized;
    radio.checked = selected;
    radio.closest('.connection-mode-pill')?.classList.toggle('selected', selected);
  }
  if (connectionModeGroup) {
    connectionModeGroup.dataset.current = normalized;
    connectionModeGroup.setAttribute('aria-label', t().connectionMode);
  }
}

function setConnectionModeDisabled(disabled) {
  for (const radio of connectionModeRadios) radio.disabled = disabled;
}

// Switching mode while connected restarts the connection in the new mode
// (backend-side). Tunnel mode needs the privileged helper: confirm, then
// let the backend raise the system pkexec prompt before switching.
for (const radio of connectionModeRadios) {
  radio.addEventListener('change', async () => {
    if (!radio.checked) return;
    const previous = connectionModeGroup?.dataset.current || 'proxy';
    const next = radio.value === 'tun' ? 'tun' : 'proxy';
    const tr = t();
    setConnectionModeDisabled(true);
    try {
      if (next === 'tun') {
        const status = await invoke('get_status');
        if (status.tunSupported === false) {
          throw new Error(tr.tunUnsupported);
        }
        if (!status.tunReady) {
          if (typeof window.confirmTunElevation !== 'function') {
            throw new Error(tr.tunNeedsAdmin);
          }
          const okay = await window.confirmTunElevation();
          if (!okay) {
            applyConnectionModeSelection(previous);
            return;
          }
          try {
            await invoke('launch_tun_helper');
          } catch (error) {
            const fmt = typeof window.describeEnableError === 'function'
              ? window.describeEnableError(error)
              : '';
            throw new Error(fmt || String(error) || tr.tunNotApplied);
          }
        }
      }
      await invoke('set_connection_mode', { mode: next });
      applyConnectionModeSelection(next);
      if (typeof window.appReloadStatus === 'function') {
        await window.appReloadStatus();
      }
    } catch (error) {
      const fmt = typeof window.describeEnableError === 'function'
        ? window.describeEnableError(error)
        : '';
      reportError(fmt || String(error) || tr.settingsLoadFailed);
      try {
        const status = await invoke('get_status');
        const mode = status.connectionMode || previous;
        applyConnectionModeSelection(mode);
        if (typeof window.appReloadStatus === 'function') {
          await window.appReloadStatus();
        }
      } catch (_) {
        applyConnectionModeSelection(previous);
      }
    } finally {
      setConnectionModeDisabled(false);
    }
  });
}

/* Per-app routing: saved apps and one-click proxied launch. */
const LAUNCH_PRESETS = navigator.userAgent.includes('Windows')
  ? [
      ['Cursor', '%LOCALAPPDATA%\\Programs\\Cursor\\Cursor.exe'],
      ['VS Code', '%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe'],
      ['Antigravity', '%LOCALAPPDATA%\\Programs\\Antigravity\\Antigravity.exe'],
      ['Docker', 'C:\\Program Files\\Docker\\Docker\\Docker Desktop.exe'],
      ['Terminal', 'C:\\Windows\\System32\\cmd.exe'],
    ]
  : navigator.userAgent.includes('Mac')
    ? [
        ['Cursor', '/Applications/Cursor.app/Contents/MacOS/Cursor'],
        ['VS Code', '/Applications/Visual Studio Code.app/Contents/MacOS/Electron'],
        ['Antigravity', '/Applications/Antigravity.app/Contents/MacOS/Antigravity'],
        ['Terminal', '/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal'],
      ]
    : [
        ['Cursor', '/usr/bin/cursor'],
        ['VS Code', '/usr/bin/code'],
        ['Antigravity', '/usr/bin/antigravity'],
        ['Terminal', '/usr/bin/x-terminal-emulator'],
      ];

let runningApps = [];
// 'path' | 'flatpak' | 'snap' — set when an app is picked from the running
// list, because a sandboxed app is launched through its sandbox CLI.
let pendingKind = 'path';

function setPendingKind(kind) {
  pendingKind = kind || 'path';
}

function setLaunchStatus(message) {
  if (launchStatus) launchStatus.textContent = message || '';
}

function renderLaunchPresets() {
  if (!launchPresets) return;
  launchPresets.textContent = '';
  for (const [label, path] of LAUNCH_PRESETS) {
    const chip = document.createElement('button');
    chip.type = 'button';
    chip.className = 'chip';
    chip.textContent = label;
    chip.addEventListener('click', () => {
      if (perAppPath) perAppPath.value = path;
      if (perAppName && !perAppName.value.trim()) perAppName.value = label;
      setPendingKind('path');
      if (perAppChromium) perAppChromium.checked = false;
    });
    launchPresets.appendChild(chip);
  }
}

renderLaunchPresets();

function perAppRow(app) {
  const text = t();
  const row = document.createElement('div');
  row.className = 'per-app-item';

  const copy = document.createElement('div');
  copy.className = 'per-app-copy';

  const name = document.createElement('div');
  name.className = 'per-app-name';
  name.textContent = app.name;

  const path = document.createElement('div');
  path.className = 'per-app-path';
  path.textContent = app.path;
  path.title = app.path;

  copy.append(name, path);

  const actions = document.createElement('div');
  actions.className = 'per-app-actions';

  const launchLabel = text.perAppLaunch || text.launchRun || 'Launch';
  const launch = document.createElement('button');
  launch.type = 'button';
  launch.className = 'btn primary sm';
  launch.textContent = launchLabel;
  // Second click after APP_RUNNING: close the running instance and start it
  // again so it picks up the proxy. Avoids window.confirm(), which some
  // webviews do not implement.
  let restartArmed = false;
  launch.addEventListener('click', async () => {
    launch.disabled = true;
    setLaunchStatus('');
    try {
      const result = await invoke('launch_per_app', {
        id: app.id,
        restart: restartArmed,
      });
      restartArmed = false;
      launch.textContent = launchLabel;
      const note = result && result.chromium ? ` ${text.perAppChromiumNote}` : '';
      setLaunchStatus(`${text.perAppLaunchOk}: ${app.name}.${note}`);
    } catch (error) {
      if (String(error).includes('APP_RUNNING')) {
        restartArmed = true;
        launch.textContent = text.perAppRestartAction || 'Close & relaunch';
        setLaunchStatus(
          (text.perAppRestartConfirm || '{name} is running.').replace('{name}', app.name)
        );
      } else {
        setLaunchStatus(`${text.launchFailed}: ${error}`);
      }
    } finally {
      launch.disabled = false;
    }
  });

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.className = 'btn ghost sm';
  remove.textContent = text.perAppRemove || 'Remove';
  remove.addEventListener('click', async () => {
    remove.disabled = true;
    try {
      await invoke('remove_per_app', { id: app.id });
      await refreshPerAppList();
    } catch (error) {
      setLaunchStatus(`${text.launchFailed}: ${error}`);
      remove.disabled = false;
    }
  });

  actions.append(launch, remove);
  row.append(copy, actions);
  return row;
}

async function refreshPerAppList() {
  if (!perAppList) return;
  try {
    const apps = await invoke('list_per_app');
    perAppList.textContent = '';
    for (const app of apps) perAppList.appendChild(perAppRow(app));
    if (perAppEmpty) perAppEmpty.classList.toggle('hidden', apps.length > 0);
  } catch (error) {
    setLaunchStatus(`${t().settingsLoadFailed}: ${error}`);
  }
}

async function addCurrentApp() {
  const path = perAppPath?.value.trim();
  if (!path) {
    setLaunchStatus(t().launchNoPath);
    return;
  }

  perAppAdd.disabled = true;
  try {
    const entry = await invoke('add_per_app', {
      name: perAppName?.value || '',
      path,
      kind: pendingKind,
      chromium: perAppChromium?.checked ? true : null,
    });
    if (perAppPath) perAppPath.value = '';
    if (perAppName) perAppName.value = '';
    setPendingKind('path');
    if (perAppChromium) perAppChromium.checked = false;
    await refreshPerAppList();
    setLaunchStatus(`${t().perAppAdded}: ${entry.name}`);
  } catch (error) {
    setLaunchStatus(`${t().perAppAddFailed}: ${error}`);
  } finally {
    perAppAdd.disabled = false;
  }
}

perAppAdd?.addEventListener('click', addCurrentApp);
[perAppPath, perAppName].forEach((input) => {
  input?.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') addCurrentApp();
  });
});
// Typing a path by hand always means an executable, not a sandbox id.
perAppPath?.addEventListener('input', () => {
  setPendingKind('path');
  if (perAppChromium) perAppChromium.checked = false;
});

perAppBrowse?.addEventListener('click', async () => {
  perAppBrowse.disabled = true;
  try {
    const path = await invoke('pick_app_path');
    if (path) {
      if (perAppPath) perAppPath.value = path;
      setPendingKind('path');
      if (perAppChromium) perAppChromium.checked = false;
      if (perAppName && !perAppName.value.trim()) {
        const base = path.split(/[\\/]/).pop() || '';
        perAppName.value = base.replace(/\.(exe|app|sh|bin|AppImage)$/i, '');
      }
    }
  } catch (error) {
    setLaunchStatus(`${t().launchFailed}: ${error}`);
  } finally {
    perAppBrowse.disabled = false;
  }
});

function renderRunningApps(filter) {
  if (!perAppRunningList) return;
  const text = t();
  const query = (filter || '').trim().toLowerCase();
  const matches = runningApps.filter(
    (app) =>
      !query ||
      app.name.toLowerCase().includes(query) ||
      app.path.toLowerCase().includes(query)
  );

  perAppRunningList.textContent = '';
  if (perAppRunningEmpty) {
    perAppRunningEmpty.textContent = text.perAppRunningEmpty;
    perAppRunningEmpty.classList.toggle('hidden', matches.length > 0);
  }

  for (const app of matches.slice(0, 200)) {
    const row = document.createElement('button');
    row.type = 'button';
    row.className = 'per-app-run-item';

    const name = document.createElement('span');
    name.className = 'per-app-run-name';
    name.textContent =
      app.kind && app.kind !== 'path' ? `${app.name} (${app.kind})` : app.name;

    const path = document.createElement('span');
    path.className = 'per-app-run-path';
    path.textContent = app.path;
    path.title = app.path;

    row.append(name, path);
    row.addEventListener('click', () => {
      if (perAppPath) perAppPath.value = app.path;
      if (perAppName && !perAppName.value.trim()) perAppName.value = app.name;
      setPendingKind(app.kind || 'path');
      if (perAppChromium) perAppChromium.checked = app.chromium === true;
      perAppRunning?.classList.add('hidden');
      setLaunchStatus('');
    });
    perAppRunningList.appendChild(row);
  }
}

perAppRunningToggle?.addEventListener('click', async () => {
  if (!perAppRunning) return;
  const opening = perAppRunning.classList.contains('hidden');
  perAppRunning.classList.toggle('hidden', !opening);
  if (!opening) return;

  perAppRunningToggle.disabled = true;
  try {
    // Always refresh: apps are started and closed while this window is open.
    runningApps = await invoke('list_running_apps');
  } catch (error) {
    setLaunchStatus(`${t().launchFailed}: ${error}`);
  } finally {
    perAppRunningToggle.disabled = false;
  }
  renderRunningApps(perAppRunningSearch?.value || '');
});

perAppRunningSearch?.addEventListener('input', () => {
  renderRunningApps(perAppRunningSearch.value);
});

// Refresh translated rows when the UI language changes.
window.addEventListener('app:language', () => {
  window.settingsModule.loadPresets().catch((error) => {
    reportError(String(error) || t().settingsLoadFailed);
  });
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

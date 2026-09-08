// Bootstrap: bridge init, settings, language/theme, event wiring, first screen.

// Forward JS errors to the Rust log (command `frontend_log`) so problems inside the
// WebView are visible in the app's stderr/log file. No-op in the browser mock.
function reportToBackend(level, message) {
  try {
    if (window.__TAURI__ && window.__TAURI__.core && !window.__TAURI__.__mock) {
      window.__TAURI__.core.invoke('frontend_log', { level, message: String(message).slice(0, 4000) }).catch(() => {});
    }
  } catch (e) { /* ignore */ }
}
window.addEventListener('error', (e) => reportToBackend('error', `${e.message} @ ${e.filename}:${e.lineno}:${e.colno}`));
window.addEventListener('unhandledrejection', (e) => reportToBackend('error', `unhandled rejection: ${e.reason && (e.reason.stack || e.reason.message || e.reason)}`));
import { api } from './api.js';
import { state, emit, resetRun } from './state.js';
import { t } from './i18n.js';
import { showError, toast } from './ui.js';
import { registerScreen, go, currentScreen } from './router.js';
import { renderSidebar } from './sidebar.js';
import { applyLanguage, applyTheme } from './prefs.js';
import * as setup from './screens/setup.js';
import * as progress from './screens/progress.js';
import * as results from './screens/results.js';
import * as review from './screens/review.js';

const DEFAULT_SETTINGS = {
  language: 'auto', theme: 'auto', file_mode: 'move', strictness: 60, burst_grouping: true, burst_gap_secs: 2.0,
  allow_letters: false, multi_rider: 'copy_to_each', threads: 0, limit_side: 960, escalate: true, escalate_side: 1600,
  include_subfolders: false, output_subfolder: 'Gesorteerd', unknown_folder_name: 'Onbekend',
  last_source: null, last_output: null, start_lists: [],
};

const FINAL_PHASES = new Set(['done', 'cancelled', 'error']);

async function boot() {
  await api.init();
  api.onError(showError);

  registerScreen('setup', setup);
  registerScreen('progress', progress);
  registerScreen('results', results);
  registerScreen('review', review);

  try { state.appInfo = await api.getAppInfo({ silent: true }); } catch (e) { state.appInfo = null; }
  try { state.settings = { ...DEFAULT_SETTINGS, ...(await api.getSettings()) }; } catch (e) { state.settings = { ...DEFAULT_SETTINGS }; }
  applyLanguage(state.settings.language);
  applyTheme(state.settings.theme);
  if (api.isMock) { mockOpenPathToast(); window.__mx = { state, go, api }; }

  // ---- backend events --------------------------------------------------------
  await api.listen('run://progress', (ev) => {
    const p = ev.payload;
    if (!p) return;
    if (state.run.id && p.run_id !== state.run.id) return;
    state.run.id = p.run_id;
    state.run.active = !FINAL_PHASES.has(p.phase);
    state.run.progress = p;
    if (!state.run.startedAt) state.run.startedAt = Date.now();
    emit('progress', p);
  });
  await api.listen('run://finished', (ev) => {
    const r = ev.payload;
    if (!r) return;
    state.run.result = r;
    state.run.id = r.run_id;
    state.run.active = false;
    state.run.cancelling = false;
    state.run.progress = null;
    state.review = { runId: null, items: [], index: 0, lastNumber: null, outcomes: new Map(), loaded: false };
    state.scan = null; // the source folder changed on disk
    emit('finished', r);
    emit('state');
    go('results');
  });
  await api.listen('run://error', (ev) => {
    const p = ev.payload || {};
    state.run.error = p.message || String(p);
    state.run.active = false;
    state.run.cancelling = false;
    showError(new Error(state.run.error));
    emit('run-error', p);
    emit('state');
    if (currentScreen() !== 'progress') go('progress');
  });

  renderSidebar();

  // ---- resume a run that is still going (e.g. after a reload) -----------------
  let status = null;
  try { status = await api.getRunStatus({ silent: true }); } catch (e) { status = null; }
  const params = new URLSearchParams(location.search);
  if (status && !FINAL_PHASES.has(status.phase)) {
    state.run.id = status.run_id;
    state.run.active = true;
    state.run.progress = status;
    state.run.startedAt = Date.now() - ((status.done || 0) / (status.per_sec || 1)) * 1000;
    go('progress');
  } else if (api.isMock && params.has('demo')) {
    const { runDemo } = await import('../mock/demo.js');
    runDemo(params).catch((e) => console.error('[demo]', e));
  } else {
    go('setup');
  }
  document.getElementById('app').setAttribute('aria-busy', 'false');
  reportToBackend('info', `ui ready (${document.documentElement.lang}, ${document.body.innerHTML.length} chars)`);
}

function mockOpenPathToast() {
  const orig = api.openPath;
  api.openPath = async (path) => { await orig(path); toast({ kind: 'info', title: t('toast.openPathMock', { path }), timeout: 3500 }); };
}

window.addEventListener('unhandledrejection', (e) => { console.error('unhandled', e.reason); });
boot().catch((e) => { console.error(e); reportToBackend('error', `boot failed: ${e && (e.stack || e.message || e)}`); showError(e); document.getElementById('app').setAttribute('aria-busy', 'false'); });

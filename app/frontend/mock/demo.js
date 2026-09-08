// Browser-only demo driver (never loaded inside Tauri). Jump straight to a screen for UI work:
//   ?demo=setup | scanned | progress | results | review      (+ &lang=nl|en  &theme=light|dark  &fast=N)
// Loaded by js/app.js only when the mock bridge is active and ?demo= is present.
import { state, emit, on, defaultOutput } from '../js/state.js';
import { api } from '../js/api.js';
import { go } from '../js/router.js';
import { applyLanguage, applyTheme } from '../js/prefs.js';

export async function runDemo(params) {
  const demo = params.get('demo') || 'setup';
  const lang = params.get('lang');
  const theme = params.get('theme');
  if (lang || theme) {
    const s = { ...state.settings };
    if (lang) s.language = lang;
    if (theme) s.theme = theme;
    state.settings = await api.saveSettings(s);
    applyLanguage(s.language);
    applyTheme(s.theme);
  }
  go('setup');
  if (demo === 'setup') return;

  const source = '/Users/anja/Afbeeldingen/Motorcross/2026-09-06 GP Lommel';
  state.source = source;
  state.output = defaultOutput(source, state.settings);
  state.startList = ['18', '24', '101', '7', '212', '45'];
  state.startListText = state.startList.join(' ');
  state.scanning = true;
  go('setup');
  state.scan = await api.scanFolder(source, false);
  state.scanning = false;
  go('setup');
  emit('state');
  if (demo === 'scanned') return;

  const c = state.config;
  const config = {
    source, output: state.output, file_mode: c.file_mode, start_list: state.startList, strictness: c.strictness,
    burst_grouping: c.burst_grouping, burst_gap_secs: c.burst_gap_secs, allow_letters: c.allow_letters, multi_rider: c.multi_rider,
    threads: c.threads, limit_side: c.limit_side, escalate: c.escalate, escalate_side: c.escalate_side, include_subfolders: c.include_subfolders,
    unknown_folder_name: c.unknown_folder_name,
  };
  const finished = new Promise((resolve) => { const off = on('finished', () => { off(); resolve(); }); });
  const res = await api.startRun(config);
  state.run = { id: res.run_id, active: true, progress: null, result: null, error: null, startedAt: Date.now(), undone: false, cancelling: false, config };
  go('progress');
  if (demo === 'progress') return;
  await finished;
  if (demo === 'results') return;
  if (demo === 'review') go('review');
}

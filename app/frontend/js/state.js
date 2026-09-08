// Single in-memory app state + a tiny event bus.
export const bus = new EventTarget();
export function emit(name, detail) { bus.dispatchEvent(new CustomEvent(name, { detail })); }
export function on(name, fn) { bus.addEventListener(name, fn); return () => bus.removeEventListener(name, fn); }

export const state = {
  appInfo: null,      // AppInfo
  settings: null,     // Settings (as saved in the backend)
  lang: 'en',
  screen: null,

  // step 1
  source: null,       // string | null
  scan: null,         // ScanResult | null
  scanning: false,
  output: '',
  startList: [],      // string[]
  config: {           // per-run choices (initialised from settings in setup)
    file_mode: 'move', strictness: 60, burst_grouping: true, burst_gap_secs: 2,
    allow_letters: false, multi_rider: 'copy_to_each', threads: 0, limit_side: 960,
    escalate: true, escalate_side: 1600, include_subfolders: false, unknown_folder_name: 'Onbekend',
  },

  // step 2/3
  run: { id: null, active: false, progress: null, result: null, error: null, startedAt: null, undone: false, cancelling: false },
  runs: [],           // RunSummary[] for the current output

  // step 4
  review: { runId: null, items: [], index: 0, lastNumber: null, outcomes: new Map(), loaded: false },
};

/** Default output folder for a source: <source>/<output_subfolder>. */
export function defaultOutput(source, settings) {
  if (!source) return '';
  const sep = source.includes('\\') && !source.includes('/') ? '\\' : '/';
  const sub = (settings && settings.output_subfolder) || 'Gesorteerd';
  return source.replace(/[\\/]+$/, '') + sep + sub;
}

export function joinPath(base, name) {
  const sep = base.includes('\\') && !base.includes('/') ? '\\' : '/';
  return base.replace(/[\\/]+$/, '') + sep + name;
}

export function resetRun() {
  state.run = { id: null, active: false, progress: null, result: null, error: null, startedAt: null, undone: false, cancelling: false };
  state.review = { runId: null, items: [], index: 0, lastNumber: null, outcomes: new Map(), loaded: false };
}

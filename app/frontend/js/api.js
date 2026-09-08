// Bridge to the Rust backend. In the real app `window.__TAURI__` is injected by Tauri
// (withGlobalTauri). In a plain browser it is missing, so we load mock/tauri-mock.js,
// which installs a fake `window.__TAURI__` with the same command/event surface.
//
// Every command below matches docs/ARCHITECTURE.md exactly (name + snake_case args).
// Rejections are normalised to an Error with a user-readable `.message` and reported
// through `api.onError` (an error toast) unless `{ silent: true }` is passed.

let errorHandler = null;

function normalizeError(err, command) {
  let message;
  if (typeof err === 'string') message = err;
  else if (err && typeof err === 'object') message = String(err.message || err.error || JSON.stringify(err));
  else message = String(err);
  const e = new Error(message);
  e.command = command;
  e.raw = err;
  return e;
}

export const api = {
  isMock: false,

  /** Must be awaited once before any other call. */
  async init() {
    if (!window.__TAURI__ || !window.__TAURI__.core) {
      await import('../mock/tauri-mock.js');
      this.isMock = true;
    }
    return this.isMock;
  },

  onError(fn) { errorHandler = fn; },

  async call(name, args = {}, opts = {}) {
    try {
      return await window.__TAURI__.core.invoke(name, args);
    } catch (err) {
      const e = normalizeError(err, name);
      if (!opts.silent && errorHandler) errorHandler(e);
      throw e;
    }
  },

  /** Returns a promise resolving to an unlisten function (Tauri semantics). */
  listen(name, cb) { return window.__TAURI__.event.listen(name, cb); },

  // ---- typed helpers -----------------------------------------------------
  ping: () => api.call('ping'),
  getAppInfo: (opts) => api.call('get_app_info', {}, opts),
  getSettings: (opts) => api.call('get_settings', {}, opts),
  saveSettings: (settings, opts) => api.call('save_settings', { settings }, opts),
  pickFolder: (kind, start) => api.call('pick_folder', { kind, start: start ?? null }),
  scanFolder: (path, recursive) => api.call('scan_folder', { path, recursive: !!recursive }),
  startRun: (config) => api.call('start_run', { config }),
  cancelRun: () => api.call('cancel_run'),
  getRunStatus: (opts) => api.call('get_run_status', {}, opts),
  getRunResult: (run_id) => api.call('get_run_result', { run_id }),
  listRuns: (output, opts) => api.call('list_runs', { output }, opts),
  listUnknowns: (run_id) => api.call('list_unknowns', { run_id }),
  getUnknownItem: (run_id, file, opts) => api.call('get_unknown_item', { run_id, file }, opts),
  getThumbnail: (path, max_side, opts) => api.call('get_thumbnail', { path, max_side }, opts),
  assignPhoto: (run_id, file, number) => api.call('assign_photo', { run_id, file, number }),
  undoRun: (run_id) => api.call('undo_run', { run_id }),
  openPath: (path) => api.call('open_path', { path }),
};

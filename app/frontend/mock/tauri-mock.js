// Browser-only fake of the Tauri bridge. Loaded by js/api.js ONLY when window.__TAURI__ is
// missing (i.e. the frontend is opened in a normal browser for UI work). Implements every
// command and event from docs/ARCHITECTURE.md with realistic data:
//   - a scan of 8 000 photos (64 GB)
//   - a run that progresses over ~15 s (scanning → recognizing → grouping → moving → done)
//     emitting run://progress with per-number counts and a "recent" feed of placeholder thumbs
//   - a RunResult with ~60 numbers and ~7 % unknowns, a lightweight list_unknowns (candidates +
//     burst neighbours, no images) and get_unknown_item (160 px thumb, candidate crops, burst
//     thumbs), assign_photo, undo_run, settings persisted in localStorage.
// Query flags: ?fast=1 (4x faster run), ?models=0 (models_ok = false).
(function () {
  if (window.__TAURI__ && window.__TAURI__.core) return;

  const LS_SETTINGS = 'mxsorter.mock.settings';
  const LS_RUNS = 'mxsorter.mock.runs';
  const qs = new URLSearchParams(location.search);
  const SPEED = qs.get('fast') ? Math.max(1, Number(qs.get('fast')) || 4) : 1;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  // ---- events ----------------------------------------------------------------
  const listeners = new Map();
  let eventId = 0;
  function emit(name, payload) {
    const set = listeners.get(name);
    if (!set) return;
    for (const cb of [...set]) { try { cb({ event: name, id: ++eventId, payload }); } catch (e) { console.error('[mock] listener error', e); } }
  }

  // ---- deterministic randomness ------------------------------------------------
  function hash(str) { let h = 2166136261; for (let i = 0; i < str.length; i++) { h ^= str.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
  function rng(seed) {
    let a = seed >>> 0;
    return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  }

  // ---- world -----------------------------------------------------------------------
  const SOURCE = '/Users/anja/Afbeeldingen/Motorcross/2026-09-06 GP Lommel';
  const SOURCE_ALT = '/Users/anja/Afbeeldingen/Motorcross/2026-08-30 Kester';
  const OUTPUT_ALT = '/Volumes/FOTOS/Lommel gesorteerd';
  const TOTAL = 8000;
  const BYTES = 64.3e9;
  const BASE_T = Date.parse('2026-09-06T10:12:00');

  const NUMBERS = (() => {
    const r = rng(7); const set = new Set();
    while (set.size < 58) set.add(1 + Math.floor(r() * 420));
    const arr = [...set].sort((a, b) => a - b).map(String);
    arr.push('12A', '7B');
    return arr;
  })();
  const WEIGHTS = NUMBERS.map((_, i) => 0.25 + rng(11 + i)() * 1.75);
  const WSUM = WEIGHTS.reduce((a, b) => a + b, 0);
  function pickNumber(u) { let acc = 0; for (let i = 0; i < NUMBERS.length; i++) { acc += WEIGHTS[i] / WSUM; if (u < acc) return NUMBERS[i]; } return NUMBERS[NUMBERS.length - 1]; }

  // photos[i] = { name, truth, roll, roll2, other, t }
  const photos = new Array(TOTAL);
  for (let i = 0; i < TOTAL; i++) {
    const r = rng(1000 + i);
    const burst = Math.floor(i / 5);
    const rb = rng(50000 + burst);
    const truth = pickNumber(rb());
    let other = pickNumber(r());
    if (other === truth) other = NUMBERS[(NUMBERS.indexOf(truth) + 3) % NUMBERS.length];
    photos[i] = { name: `LOM_${String(1001 + i).padStart(4, '0')}.JPG`, truth, other, roll: r(), roll2: r(), t: BASE_T + burst * 21000 + (i % 5) * 380 + Math.floor(r() * 200) };
  }
  const cur = new Array(TOTAL);
  const paths = new Map();
  function setPath(i, p) { if (cur[i]) paths.delete(cur[i]); cur[i] = p; paths.set(p, i); }
  for (let i = 0; i < TOTAL; i++) setPath(i, SOURCE + '/' + photos[i].name);

  function statusOf(i, strictness) {
    const p = photos[i];
    const unknownRate = 0.03 + (strictness / 100) * 0.075; // 60 -> 7.5 %
    if (p.roll < unknownRate) return { status: 'unknown', numbers: [] };
    if (p.roll2 < 0.05) return { status: 'multi', numbers: [p.truth, p.other] };
    return { status: 'sorted', numbers: [p.truth] };
  }

  // ---- placeholder "photos" (inline SVG data URLs) ---------------------------------
  const FONT = 'Avenir Next Condensed, Bahnschrift, Arial Narrow, Arial, sans-serif';
  function dataUrl(svg) { return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg); }
  function svgPhoto(i, maxSide, opts = {}) {
    const p = photos[i];
    const r = rng(3000 + i);
    const w = Math.max(48, Math.round(maxSide)), hgt = Math.round(w * 2 / 3);
    const pick = (arr) => arr[Math.floor(r() * arr.length)];
    const sky = pick(['#b9cfe0', '#a7c3d8', '#cbd5dc', '#dfd6c6', '#c5d3e2', '#9fb8cf']);
    const dirt = pick(['#7a5a3a', '#8a6540', '#6e5033', '#9a7147', '#5f4630']);
    const jersey = pick(['#d64b2a', '#2b5fb8', '#2d8f4e', '#e0b12b', '#7a3fa0', '#1c1c1c', '#f0f0f0', '#e8471d']);
    const muddy = !!opts.muddy;
    const number = p ? p.truth : String(hash(String(i)) % 999);
    const x = 70 + r() * 90;
    const tilt = muddy ? (r() * 34 - 17) : (r() * 8 - 4);
    const scale = (muddy ? 0.6 : 0.85) + r() * 0.35;
    const mud = muddy
      ? `<ellipse cx="${(18 + r() * 40).toFixed(0)}" cy="${(10 + r() * 26).toFixed(0)}" rx="${(15 + r() * 14).toFixed(0)}" ry="${(9 + r() * 9).toFixed(0)}" fill="#4a3320" opacity="0.93"/><ellipse cx="${(r() * 76).toFixed(0)}" cy="${(r() * 46).toFixed(0)}" rx="10" ry="6" fill="#5d4126" opacity="0.85"/>`
      : '';
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${hgt}" viewBox="0 0 300 200" preserveAspectRatio="xMidYMid slice">` +
      `<rect width="300" height="200" fill="${sky}"/>` +
      `<path d="M0 118C60 100 120 96 180 110S260 104 300 98V200H0Z" fill="#78895a"/>` +
      `<rect y="140" width="300" height="60" fill="${dirt}"/>` +
      `<path d="M0 152Q150 136 300 154V200H0Z" fill="#000" opacity="0.12"/>` +
      `<ellipse cx="${(x + 24).toFixed(0)}" cy="168" rx="72" ry="12" fill="#2a1d10" opacity="0.35"/>` +
      `<circle cx="${(x - 18).toFixed(0)}" cy="150" r="22" fill="#1a1a1a"/><circle cx="${(x - 18).toFixed(0)}" cy="150" r="8" fill="#666"/>` +
      `<circle cx="${(x + 66).toFixed(0)}" cy="150" r="22" fill="#1a1a1a"/><circle cx="${(x + 66).toFixed(0)}" cy="150" r="8" fill="#666"/>` +
      `<path d="M${(x - 18).toFixed(0)} 150L${(x + 18).toFixed(0)} 114L${(x + 66).toFixed(0)} 150L${(x + 36).toFixed(0)} 130Z" fill="${jersey}" opacity="0.92"/>` +
      `<rect x="${(x + 10).toFixed(0)}" y="68" width="32" height="48" rx="11" fill="${jersey}"/>` +
      `<circle cx="${(x + 26).toFixed(0)}" cy="58" r="14" fill="#202020"/><rect x="${(x + 14).toFixed(0)}" y="52" width="24" height="9" rx="3" fill="#8fd4ff" opacity="0.85"/>` +
      `<g transform="translate(${(x + 52).toFixed(0)} 92) rotate(${tilt.toFixed(1)}) scale(${scale.toFixed(2)})">` +
      `<rect x="0" y="0" width="76" height="46" rx="7" fill="#f8f5ee" stroke="#111" stroke-width="3"/>` +
      `<text x="38" y="35" font-family="${FONT}" font-weight="800" font-size="36" text-anchor="middle" fill="#111">${number}</text>${mud}</g>` +
      `<ellipse cx="${(x - 40).toFixed(0)}" cy="162" rx="64" ry="16" fill="#d8c2a0" opacity="0.5"/>` +
      `</svg>`;
    return dataUrl(svg);
  }
  function svgCrop(number, seed) {
    const r = rng(seed);
    const mud = `<ellipse cx="${(20 + r() * 40).toFixed(0)}" cy="${(8 + r() * 30).toFixed(0)}" rx="${(10 + r() * 12).toFixed(0)}" ry="${(7 + r() * 7).toFixed(0)}" fill="#4a3320" opacity="0.9"/>`;
    return dataUrl(`<svg xmlns="http://www.w3.org/2000/svg" width="128" height="80" viewBox="0 0 96 60"><rect width="96" height="60" fill="#8a6540"/><g transform="translate(10 7) rotate(${(r() * 10 - 5).toFixed(1)})"><rect width="76" height="46" rx="7" fill="#f8f5ee" stroke="#111" stroke-width="3"/><text x="38" y="35" font-family="${FONT}" font-weight="800" font-size="36" text-anchor="middle" fill="#111">${number}</text>${r() < 0.7 ? mud : ''}</g></svg>`);
  }

  // ---- settings --------------------------------------------------------------------
  const DEFAULT_SETTINGS = {
    language: 'auto', theme: 'auto', file_mode: 'move', strictness: 60, burst_grouping: true, burst_gap_secs: 2.0,
    allow_letters: true, multi_rider: 'copy_to_each', threads: 0, limit_side: 960, escalate: true, escalate_side: 1600,
    include_subfolders: false, output_subfolder: 'Gesorteerd', unknown_folder_name: 'Onbekend',
    last_source: null, last_output: null,
    start_lists: [{ name: 'Lommel 2026', numbers: NUMBERS.slice(0, 40) }],
  };
  function loadJson(key, fallback) { try { const v = JSON.parse(localStorage.getItem(key)); return v == null ? fallback : v; } catch (e) { return fallback; } }
  function saveJson(key, v) { try { localStorage.setItem(key, JSON.stringify(v)); } catch (e) { /* ignore */ } }
  let settings = { ...DEFAULT_SETTINGS, ...loadJson(LS_SETTINGS, {}) };

  // ---- runs ------------------------------------------------------------------------------
  const results = new Map();       // run_id -> RunResult
  const unknownsByRun = new Map(); // run_id -> number[] (photo indexes)
  const movedByRun = new Map();    // run_id -> [{i, from, to}]
  const undone = new Set();
  const sortedSources = new Set();
  let history = loadJson(LS_RUNS, null);
  if (!Array.isArray(history)) {
    history = [
      { run_id: '20260823-101533-c9d1', started_at: '2026-08-23T10:15:33', total: 7412, sorted: 6890, unknown: 522, output: SOURCE + '/Gesorteerd', undone: true },
      { run_id: '20260830-141201-7f3a', started_at: '2026-08-30T14:12:01', total: 6120, sorted: 5690, unknown: 430, output: SOURCE_ALT + '/Gesorteerd', undone: false },
    ];
  }
  let active = null;
  let pickCount = 0;

  function makeRunId() {
    const d = new Date();
    const p = (n) => String(n).padStart(2, '0');
    return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}-${Math.random().toString(16).slice(2, 6)}`;
  }

  function startSimulation(config) {
    const run_id = makeRunId();
    const strictness = Number(config.strictness ?? 60);
    const sim = {
      run_id, config, running: true, phase: 'scanning', done: 0, total: 0, processed: 0,
      counts: { sorted: 0, unknown: 0, multi: 0 }, recent: [], perNumber: new Map(), unknownIdx: [],
      startedAt: new Date(), t0: performance.now(), cancelRequested: false, currentFile: null,
    };
    const DUR = { scanning: 900 / SPEED, recognizing: 11000 / SPEED, grouping: 900 / SPEED, moving: 2200 / SPEED };
    const PER_SEC = 6.4;

    function classify(i) {
      const s = statusOf(i, strictness);
      if (s.status === 'unknown') { sim.counts.unknown++; sim.unknownIdx.push(i); }
      else {
        sim.counts.sorted++;
        if (s.status === 'multi') sim.counts.multi++;
        for (const n of (config.multi_rider === 'first_only' ? s.numbers.slice(0, 1) : s.numbers)) sim.perNumber.set(n, (sim.perNumber.get(n) || 0) + 1);
      }
      sim.currentFile = cur[i];
      if (i % 3 === 0) {
        sim.recent.unshift({ file: cur[i], numbers: s.numbers, status: s.status, thumb: svgPhoto(i, 160, { muddy: s.status === 'unknown' }) });
        if (sim.recent.length > 12) sim.recent.length = 12;
      }
    }
    sim.progress = () => {
      const remaining = TOTAL - sim.done;
      const per_sec = sim.phase === 'recognizing' ? PER_SEC + Math.sin(performance.now() / 700) * 0.5 : sim.phase === 'moving' ? 180 : 0;
      const eta = sim.phase === 'recognizing' ? remaining / PER_SEC : sim.phase === 'moving' ? remaining / 180 : null;
      return { run_id, phase: sim.phase, done: sim.done, total: sim.total, per_sec: Math.round(per_sec * 10) / 10, eta_secs: eta == null ? null : Math.round(eta),
        current_file: sim.currentFile, counts: { ...sim.counts }, recent: sim.recent.slice() };
    };
    function tick() {
      const el = performance.now() - sim.t0;
      if (sim.cancelRequested && sim.phase !== 'moving') { finish(true); return; }
      if (el < DUR.scanning) { sim.phase = 'scanning'; sim.done = Math.floor(TOTAL * el / DUR.scanning); sim.total = 0; }
      else if (el < DUR.scanning + DUR.recognizing) {
        sim.phase = 'recognizing'; sim.total = TOTAL;
        const target = Math.min(TOTAL, Math.floor(TOTAL * (el - DUR.scanning) / DUR.recognizing));
        while (sim.processed < target) classify(sim.processed++);
        sim.done = sim.processed;
      } else if (el < DUR.scanning + DUR.recognizing + DUR.grouping) {
        sim.phase = 'grouping'; while (sim.processed < TOTAL) classify(sim.processed++); sim.done = TOTAL; sim.total = TOTAL;
      } else if (el < DUR.scanning + DUR.recognizing + DUR.grouping + DUR.moving) {
        sim.phase = 'moving'; sim.total = TOTAL;
        sim.done = Math.min(TOTAL, Math.floor(TOTAL * (el - DUR.scanning - DUR.recognizing - DUR.grouping) / DUR.moving));
      } else { finish(false); return; }
      emit('run://progress', sim.progress());
    }
    function finish(cancelled) {
      clearInterval(sim.timer);
      sim.running = false;
      if (!cancelled) while (sim.processed < TOTAL) classify(sim.processed++);
      const out = config.output;
      const unknownFolder = config.unknown_folder_name || 'Onbekend';
      const moved = [];
      for (let i = 0; i < sim.processed; i++) {
        const s = statusOf(i, strictness);
        const dest = `${out}/${s.status === 'unknown' ? unknownFolder : s.numbers[0]}/${photos[i].name}`;
        moved.push({ i, from: cur[i], to: dest });
        setPath(i, dest);
      }
      movedByRun.set(run_id, moved);
      const finished = new Date();
      const result = {
        run_id, source: config.source, output: out, started_at: sim.startedAt.toISOString(), finished_at: finished.toISOString(),
        duration_secs: Math.round(sim.processed / PER_SEC), total: sim.processed, sorted: sim.counts.sorted, unknown: sim.counts.unknown, multi: sim.counts.multi,
        per_number: [...sim.perNumber].map(([number, count]) => ({ number, count })), unknown_folder: unknownFolder,
        manifest_path: `${out}/.mxsorter/run-${run_id}.json`, cancelled, file_mode: config.file_mode,
      };
      results.set(run_id, result);
      unknownsByRun.set(run_id, sim.unknownIdx.slice());
      sortedSources.add(config.source);
      history.push({ run_id, started_at: result.started_at, total: result.total, sorted: result.sorted, unknown: result.unknown, output: out, undone: false });
      saveJson(LS_RUNS, history);
      sim.phase = cancelled ? 'cancelled' : 'done';
      sim.done = sim.processed; sim.total = TOTAL;
      emit('run://progress', sim.progress());
      emit('run://finished', result);
    }
    sim.timer = setInterval(tick, 250);
    return sim;
  }

  const CONFUSE = { 1: '7', 7: '1', 3: '8', 8: '3', 6: '5', 5: '6', 0: '8', 9: '4', 4: '9', 2: '7' };
  function confuse(num, r) {
    const digits = num.replace(/[A-Z]$/, '');
    const pos = Math.floor(r() * digits.length);
    const d = digits[pos];
    const swapped = digits.slice(0, pos) + (CONFUSE[d] || '1') + digits.slice(pos + 1);
    return swapped.replace(/^0+(?=\d)/, '') || '1';
  }
  // Same candidates with or without crops (the rng is consumed identically either way).
  function makeCandidates(i, withCrops) {
    const r = rng(9000 + i);
    const truth = photos[i].truth;
    if (r() < 0.22) return [];
    const list = [{ number: truth, score: 0.42 + r() * 0.3, crop: withCrops ? svgCrop(truth, 700 + i) : null }];
    if (r() < 0.75) { const hasCrop = r() < 0.5; list.push({ number: confuse(truth, r), score: 0.15 + r() * 0.3, crop: withCrops && hasCrop ? svgCrop(truth, 800 + i) : null }); }
    if (r() < 0.4) list.push({ number: NUMBERS[Math.floor(r() * NUMBERS.length)], score: 0.05 + r() * 0.2, crop: null });
    const seen = new Set();
    return list.filter((c) => (seen.has(c.number) ? false : seen.add(c.number))).map((c) => ({ ...c, score: Math.round(c.score * 100) / 100 })).sort((a, b) => b.score - a.score);
  }

  // ---- unknown items -------------------------------------------------------------------
  const assigned = new Map(); // photo index -> number|null, set by assign_photo (a real backend reads this from the manifest)
  function strictnessOf(run_id) { return active && active.run_id === run_id ? Number(active.config.strictness ?? 60) : 60; }
  function numberOf(j, strictness) {
    if (assigned.has(j)) return assigned.get(j);
    const s = statusOf(j, strictness);
    return s.status === 'unknown' ? null : s.numbers[0];
  }
  // UnknownItem for photo i. Lightweight (list_unknowns): thumb, crops and burst thumbs are null.
  function unknownItem(i, strictness, full) {
    const burst = [];
    for (let j = i - 3; j <= i + 3; j++) {
      if (j < 0 || j >= TOTAL) continue;
      const thumb = full ? svgPhoto(j, 240, { muddy: statusOf(j, strictness).status === 'unknown' }) : null;
      burst.push({ file: cur[j], number: j === i ? null : numberOf(j, strictness), offset: j - i, thumb });
    }
    return {
      file: cur[i], name: photos[i].name, timestamp: new Date(photos[i].t).toISOString(),
      thumb: full ? svgPhoto(i, 160, { muddy: true }) : null,
      candidates: makeCandidates(i, full), burst,
    };
  }

  // ---- commands ------------------------------------------------------------------------
  const commands = {
    ping: async () => 'pong',
    get_app_info: async () => ({
      version: '0.1.0', platform: /Mac/i.test(navigator.platform) ? 'macos' : /Win/i.test(navigator.platform) ? 'windows' : 'linux',
      cpu_threads: navigator.hardwareConcurrency || 8, models_ok: qs.get('models') !== '0',
      models_dir: '/Applications/MX Sorter.app/Contents/Resources/models', app_data_dir: '/Users/anja/Library/Application Support/com.mxsorter.app',
    }),
    get_settings: async () => ({ ...settings }),
    save_settings: async ({ settings: s }) => {
      if (!s || typeof s !== 'object') throw 'Invalid settings';
      settings = { ...DEFAULT_SETTINGS, ...s };
      saveJson(LS_SETTINGS, settings);
      return { ...settings };
    },
    pick_folder: async ({ kind }) => {
      await sleep(500);
      if (kind === 'output') return OUTPUT_ALT;
      pickCount++;
      return pickCount % 2 === 1 ? SOURCE : SOURCE_ALT;
    },
    scan_folder: async ({ path, recursive }) => {
      await sleep(900);
      if (!path) throw 'No folder given';
      if (/leeg|empty/i.test(path)) return { path, photo_count: 0, total_bytes: 0, sample_files: [], subfolder_photo_count: 0, unsupported_count: 2, already_sorted: false };
      const extra = recursive ? 120 : 0;
      return {
        path, photo_count: TOTAL + extra, total_bytes: BYTES + extra * 8.1e6,
        sample_files: photos.slice(0, 5).map((p) => path + '/' + p.name),
        subfolder_photo_count: recursive ? 0 : 120, unsupported_count: 3,
        already_sorted: /gesorteerd|sorted/i.test(path) || sortedSources.has(path),
      };
    },
    start_run: async ({ config }) => {
      if (active && active.running) throw 'A sorting is already running';
      if (!config || !config.source || !config.output) throw 'Missing source or output folder';
      await sleep(300);
      active = startSimulation(config);
      return { run_id: active.run_id };
    },
    cancel_run: async () => { if (active && active.running) active.cancelRequested = true; return null; },
    get_run_status: async () => (active && active.running ? active.progress() : null),
    get_run_result: async ({ run_id }) => { const r = results.get(run_id); if (!r) throw `No manifest found for run ${run_id}`; return r; },
    list_runs: async ({ output }) => { await sleep(200); return history.filter((h) => h.output === output).map((h) => ({ ...h })); },
    list_unknowns: async ({ run_id }) => {
      await sleep(450);
      const idx = unknownsByRun.get(run_id);
      if (!idx) throw `No manifest found for run ${run_id}`;
      const strictness = strictnessOf(run_id);
      return idx.map((i) => unknownItem(i, strictness, false));
    },
    get_unknown_item: async ({ run_id, file }) => {
      await sleep(120 + Math.random() * 200);
      const idx = unknownsByRun.get(run_id);
      if (!idx) throw `No manifest found for run ${run_id}`;
      const i = paths.get(file);
      if (i == null) throw `File not found: ${file}`;
      if (!idx.includes(i)) throw `Not an unknown photo of run ${run_id}: ${file}`;
      return unknownItem(i, strictnessOf(run_id), true);
    },
    get_thumbnail: async ({ path, max_side }) => {
      await sleep(40 + Math.random() * 110);
      const i = paths.get(path);
      if (i == null) throw `File not found: ${path}`;
      const strictness = active ? Number(active.config.strictness ?? 60) : 60;
      return svgPhoto(i, Math.min(Number(max_side) || 480, 1600), { muddy: statusOf(i, strictness).status === 'unknown' });
    },
    assign_photo: async ({ run_id, file, number }) => {
      await sleep(90);
      const r = results.get(run_id);
      if (!r) throw `No manifest found for run ${run_id}`;
      const i = paths.get(file);
      if (i == null) throw `File not found: ${file}`;
      if (number != null && !/^[0-9]{1,3}[A-Z]?$/.test(number)) throw `Invalid number: ${number}`;
      const dest = `${r.output}/${number == null ? r.unknown_folder : number}/${photos[i].name}`;
      setPath(i, dest);
      assigned.set(i, number ?? null);
      return { file, new_path: dest, number: number ?? null };
    },
    undo_run: async ({ run_id }) => {
      await sleep(1500);
      const moved = movedByRun.get(run_id);
      if (!moved) throw `No manifest found for run ${run_id}`;
      if (undone.has(run_id)) throw 'This sorting was already undone';
      for (const m of moved) { setPath(m.i, m.from); assigned.delete(m.i); }
      undone.add(run_id);
      const hEntry = history.find((h) => h.run_id === run_id);
      if (hEntry) hEntry.undone = true;
      saveJson(LS_RUNS, history);
      const r = results.get(run_id);
      return { run_id, restored: moved.length, removed_copies: r ? r.multi : 0, failed: [] };
    },
    open_path: async ({ path }) => { console.info('[mock] open_path', path); return null; },
  };

  window.__TAURI__ = {
    core: {
      invoke: async (name, args) => {
        const fn = commands[name];
        if (!fn) throw `Unknown command: ${name}`;
        return fn(args || {});
      },
    },
    event: {
      listen: async (name, cb) => {
        if (!listeners.has(name)) listeners.set(name, new Set());
        listeners.get(name).add(cb);
        return () => { const s = listeners.get(name); if (s) s.delete(cb); };
      },
    },
    __mock: true,
  };

  const badge = document.createElement('div');
  badge.className = 'mock-badge';
  badge.textContent = 'MOCK';
  badge.title = 'Browser preview: fake data, nothing touches your files';
  (document.body || document.documentElement).appendChild(badge);
  console.info('[mock] Tauri bridge mocked. Flags: ?fast=1 ?models=0');
})();

// Screen 1 — choose photos, output, options. Primary action: start_run.
import { state, emit, defaultOutput } from '../state.js';
import { api } from '../api.js';
import { t, photos, files, fmtBytes, fmtNumber } from '../i18n.js';
import { icon } from '../icons.js';
import { h, btn, plate, pathEl, switchControl, segmented, field, selectEl, callout, spinner, parseStartList, compareNumbers, toast, confirmDialog, promptDialog, clear, append, tFrag } from '../ui.js';
import { go } from '../router.js';

let els = {};
let listTimer = null;

function cfg() { return state.config; }

function initFromSettings() {
  const s = state.settings;
  if (!s || state._setupInit) return;
  state.config = {
    file_mode: s.file_mode, strictness: s.strictness, burst_grouping: s.burst_grouping,
    burst_gap_secs: s.burst_gap_secs, allow_letters: s.allow_letters, multi_rider: s.multi_rider,
    threads: s.threads, limit_side: s.limit_side, escalate: s.escalate, escalate_side: s.escalate_side,
    include_subfolders: s.include_subfolders, unknown_folder_name: s.unknown_folder_name,
  };
  state._setupInit = true;
}

export function render(root) {
  initFromSettings();
  els = {};

  root.append(h('div', { class: 'screen-head' },
    h('div', null, h('h1', null, t('setup.title')), h('p', null, t('setup.intro')))));

  // 1. source folder ---------------------------------------------------------
  els.sourceBody = h('div', { class: 'stack' });
  root.append(h('section', { class: 'card', 'aria-labelledby': 'h-source' },
    h('div', { class: 'card__head' }, h('h2', { class: 'card__title', id: 'h-source' }, icon('camera'), t('setup.source.title'))),
    els.sourceBody));
  renderSource();

  // 2. output folder -----------------------------------------------------------
  els.outputBody = h('div');
  root.append(h('section', { class: 'card', 'aria-labelledby': 'h-output' },
    h('div', { class: 'card__head' }, h('div', null,
      h('h2', { class: 'card__title', id: 'h-output' }, icon('folderOpen'), t('setup.output.title')),
      h('div', { class: 'card__hint' }, t('setup.output.hint', { name: state.settings.output_subfolder })))),
    els.outputBody));
  renderOutput();

  // 3. move / copy ---------------------------------------------------------------
  els.modeBody = h('div');
  root.append(h('section', { class: 'card', 'aria-labelledby': 'h-mode' },
    h('div', { class: 'card__head' }, h('h2', { class: 'card__title', id: 'h-mode' }, icon('move'), t('setup.mode.title'))),
    els.modeBody));
  renderMode();

  // 4. start list ----------------------------------------------------------------
  root.append(renderStartList());

  // 5. strictness ------------------------------------------------------------------
  root.append(h('section', { class: 'card', 'aria-labelledby': 'h-strict' },
    h('div', { class: 'card__head' }, h('div', null,
      h('h2', { class: 'card__title', id: 'h-strict' }, icon('gauge'), t('setup.strict.title')),
      h('div', { class: 'card__hint' }, t('setup.strict.hint')))),
    strictnessControl(cfg().strictness, (v) => { cfg().strictness = v; })));

  // 6. burst grouping ----------------------------------------------------------------
  root.append(h('section', { class: 'card', 'aria-labelledby': 'h-burst' },
    h('div', { class: 'card__head' }, h('h2', { class: 'card__title', id: 'h-burst' }, icon('burst'), t('setup.burst.title'))),
    switchControl({ label: t('setup.burst.label'), hint: t('setup.burst.hint'), checked: cfg().burst_grouping, onChange: (v) => { cfg().burst_grouping = v; } })));

  // 7. advanced ----------------------------------------------------------------------
  root.append(h('section', { class: 'card card--flat' }, renderAdvanced()));

  // start bar ------------------------------------------------------------------------
  els.summary = h('div', { class: 'start-bar__summary' });
  els.startBtn = btn(t('setup.start'), { kind: 'primary', size: 'lg', iconName: 'play', onClick: startRun });
  root.append(h('div', { class: 'start-bar' }, els.summary, els.startBtn));
  updateStart();
}

export function destroy() { clearTimeout(listTimer); els = {}; }

// ---- source ------------------------------------------------------------------------
function renderSource() {
  const box = els.sourceBody;
  if (!box) return;
  clear(box);
  const s = state.settings;

  if (state.scanning) {
    box.append(h('div', { class: 'dropzone', 'aria-busy': 'true' },
      spinner(), h('div', { class: 'dropzone__title' }, t('setup.source.scanning')), pathEl(state.source, 70)));
    return;
  }

  if (!state.source || !state.scan) {
    const dz = h('button', { type: 'button', class: 'dropzone', onClick: pickSource },
      icon('folderOpen', 'dropzone__icon'),
      h('div', { class: 'dropzone__title' }, t('setup.source.dropTitle')),
      h('div', { class: 'dropzone__hint' }, api.isMock ? t('setup.source.dropHintMock') : t('setup.source.dropHint')));
    if (api.isMock) enableDrop(dz);
    box.append(dz);
    if (s.last_source) {
      box.append(h('div', { class: 'row' },
        h('span', { class: 'muted small' }, t('setup.source.useLast')),
        pathEl(s.last_source, 56),
        btn(t('setup.source.useLastBtn'), { size: 'sm', onClick: () => chooseSource(s.last_source) })));
    }
    return;
  }

  const scan = state.scan;
  const none = scan.photo_count === 0;
  box.append(h('div', { class: 'folder-summary' },
    h('div', { class: 'folder-summary__icon' }, icon(none ? 'warning' : 'image')),
    h('div', { class: 'grow' },
      h('div', { class: 'folder-summary__count' },
        none ? t('setup.source.foundNone')
          : tFrag('setup.source.found', { photos: h('span', { class: 'num' }, photos(scan.photo_count)), size: fmtBytes(scan.total_bytes) })),
      h('div', { class: 'folder-summary__meta' }, pathEl(state.source, 80))),
    btn(t('setup.source.change'), { iconName: 'folder', onClick: pickSource })));

  if (none) box.append(callout('danger', t('setup.source.foundNone')));
  if (scan.already_sorted) box.append(callout('warn', t('setup.source.alreadySorted')));
  if (scan.subfolder_photo_count > 0 && !cfg().include_subfolders) box.append(callout('info', t('setup.source.subfolders', { photos: photos(scan.subfolder_photo_count) })));
  if (scan.unsupported_count > 0) box.append(h('div', { class: 'muted small' }, t('setup.source.unsupported', { files: files(scan.unsupported_count) })));
}

function enableDrop(dz) {
  dz.addEventListener('dragover', (e) => { e.preventDefault(); dz.classList.add('is-over'); });
  dz.addEventListener('dragleave', () => dz.classList.remove('is-over'));
  dz.addEventListener('drop', (e) => {
    e.preventDefault();
    dz.classList.remove('is-over');
    let name = null;
    const item = e.dataTransfer.items && e.dataTransfer.items[0];
    const entry = item && item.webkitGetAsEntry ? item.webkitGetAsEntry() : null;
    if (entry) name = entry.name;
    else if (e.dataTransfer.files && e.dataTransfer.files[0]) name = e.dataTransfer.files[0].name.replace(/\.[^.]+$/, '');
    if (name) chooseSource('/Users/anja/Afbeeldingen/Motorcross/' + name);
  });
}

async function pickSource() {
  const start = state.source || state.settings.last_source || null;
  let p = null;
  try { p = await api.pickFolder('source', start); } catch (e) { return; }
  if (p) chooseSource(p);
}

async function chooseSource(path) {
  state.source = path;
  state.scan = null;
  state.scanning = true;
  if (!state.outputCustom) state.output = defaultOutput(path, state.settings);
  renderSource();
  renderOutput();
  updateStart();
  try {
    state.scan = await api.scanFolder(path, cfg().include_subfolders);
  } catch (e) {
    state.source = null;
  } finally {
    state.scanning = false;
  }
  renderSource();
  renderMode();
  updateStart();
  emit('state');
}

// ---- output ------------------------------------------------------------------------
function renderOutput() {
  const box = els.outputBody;
  if (!box) return;
  clear(box);
  box.append(h('div', { class: 'path-row' },
    h('div', { class: 'path-box' }, icon('folder'), state.output ? pathEl(state.output, 90) : h('span', { class: 'muted' }, '—')),
    btn(t('setup.output.pick'), { onClick: async () => {
      let p = null;
      try { p = await api.pickFolder('output', state.output || state.source || null); } catch (e) { return; }
      if (p) { state.output = p; state.outputCustom = true; renderOutput(); updateStart(); }
    } })));
}

// ---- move / copy -------------------------------------------------------------------
function renderMode() {
  const box = els.modeBody;
  if (!box) return;
  clear(box);
  const size = state.scan ? fmtBytes(state.scan.total_bytes) : '…';
  box.append(segmented([
    { value: 'move', label: t('setup.mode.move'), hint: t('setup.mode.moveHint'), iconName: 'move' },
    { value: 'copy', label: t('setup.mode.copy'), hint: t('setup.mode.copyHint', { size }), iconName: 'copy' },
  ], cfg().file_mode, (v) => { cfg().file_mode = v; updateStart(); }, { ariaLabel: t('setup.mode.title') }));
}

// ---- start list --------------------------------------------------------------------
function renderStartList() {
  const textarea = h('textarea', { class: 'textarea', placeholder: t('setup.list.placeholder'), rows: 3, spellcheck: 'false', autocomplete: 'off' });
  textarea.value = state.startListText || state.startList.join(' ');
  const chips = h('div', { class: 'chips' });
  const count = h('span', { class: 'muted small' });
  const select = h('select', { class: 'select input--inline', 'aria-label': t('setup.list.saved') });
  const delBtn = btn(null, { iconName: 'trash', size: 'sm', ariaLabel: t('setup.list.delete'), title: t('setup.list.delete') });

  function fillSelect() {
    clear(select);
    select.append(h('option', { value: '' }, t('setup.list.savedNone')));
    for (const l of state.settings.start_lists || []) select.append(h('option', { value: l.name }, `${l.name} (${l.numbers.length})`));
    delBtn.disabled = !select.value;
  }
  function paintChips() {
    clear(chips);
    const list = [...state.startList].sort(compareNumbers);
    count.textContent = list.length ? t('setup.list.count', { n: list.length }) : '';
    for (const n of list) {
      chips.append(h('span', { class: 'chip' }, plate(n),
        h('button', { type: 'button', 'aria-label': `${t('common.close')} ${n}`, onClick: () => {
          state.startList = state.startList.filter((x) => x !== n);
          state.startListText = state.startList.join(' ');
          textarea.value = state.startListText;
          paintChips();
        } }, icon('close'))));
    }
  }
  function parse() {
    state.startListText = textarea.value;
    state.startList = parseStartList(textarea.value);
    paintChips();
  }
  textarea.addEventListener('input', () => { clearTimeout(listTimer); listTimer = setTimeout(parse, 150); });
  textarea.addEventListener('change', parse);
  select.addEventListener('change', () => {
    const l = (state.settings.start_lists || []).find((x) => x.name === select.value);
    if (l) { textarea.value = l.numbers.join(' '); parse(); }
    delBtn.disabled = !select.value;
  });
  delBtn.addEventListener('click', async () => {
    const name = select.value;
    if (!name) return;
    if (!(await confirmDialog({ title: t('setup.list.deleteTitle'), message: t('setup.list.deleteText', { name }), confirmLabel: t('setup.list.delete'), danger: true }))) return;
    const settings = { ...state.settings, start_lists: (state.settings.start_lists || []).filter((x) => x.name !== name) };
    try { state.settings = await api.saveSettings(settings); } catch (e) { return; }
    fillSelect();
  });
  const saveBtn = btn(t('setup.list.saveBtn'), { iconName: 'save', onClick: async () => {
    parse();
    if (!state.startList.length) { textarea.focus(); return; }
    const name = await promptDialog({ title: t('setup.list.saveTitle'), label: t('setup.list.saveLabel'), placeholder: t('setup.list.savePlaceholder'), value: select.value || '' });
    if (!name) return;
    const lists = (state.settings.start_lists || []).filter((x) => x.name !== name);
    lists.push({ name, numbers: [...state.startList].sort(compareNumbers) });
    try { state.settings = await api.saveSettings({ ...state.settings, start_lists: lists }); } catch (e) { return; }
    fillSelect();
    select.value = name;
    delBtn.disabled = false;
    toast({ kind: 'success', title: t('setup.list.savedToast', { name }) });
  } });
  fillSelect();
  paintChips();

  return h('section', { class: 'card', 'aria-labelledby': 'h-list' },
    h('div', { class: 'card__head' }, h('div', null,
      h('h2', { class: 'card__title', id: 'h-list' }, icon('list'), t('setup.list.title')),
      h('div', { class: 'card__hint' }, t('setup.list.hint')))),
    h('div', { class: 'stack' },
      textarea,
      h('div', { class: 'row' }, chips, count, h('span', { class: 'grow' }),
        btn(t('setup.list.clear'), { kind: 'ghost', size: 'sm', onClick: () => { textarea.value = ''; parse(); } })),
      h('div', { class: 'list-tools' },
        field(t('setup.list.saved'), select),
        h('div', { class: 'row' }, saveBtn, delBtn))));
}

// ---- strictness (shared with settings) ---------------------------------------------
export function strictnessControl(value, onChange) {
  // UI: left = careful (strictness 100), right = relaxed (strictness 0).
  const input = h('input', { type: 'range', min: 0, max: 100, step: 5, value: 100 - value, 'aria-label': t('setup.strict.title') });
  const explain = h('div', { class: 'slider__explain', 'aria-live': 'polite' });
  function paint() {
    const strictness = 100 - Number(input.value);
    const k = strictness >= 70 ? 'low' : strictness >= 40 ? 'mid' : 'high';
    clear(explain);
    explain.append(h('strong', null, t(`setup.strict.${k}Title`)), t(`setup.strict.${k}Text`));
    input.setAttribute('aria-valuetext', t(`setup.strict.${k}Title`));
  }
  input.addEventListener('input', () => { paint(); onChange(100 - Number(input.value)); });
  paint();
  return h('div', { class: 'slider' },
    h('div', { class: 'slider__labels', 'aria-hidden': 'true' }, h('span', null, t('setup.strict.careful')), h('span', null, t('setup.strict.loose'))),
    input, explain);
}

// ---- advanced ----------------------------------------------------------------------
function renderAdvanced() {
  const c = cfg();
  const cores = Math.max(1, (state.appInfo && state.appInfo.cpu_threads) || 4);
  const autoN = Math.max(1, cores - 1);
  const threadOpts = [{ value: 0, label: t('setup.adv.threadsAuto', { n: autoN }) }];
  for (const n of [1, 2, 3, 4, 6, 8, 12, 16]) if (n <= cores) threadOpts.push({ value: n, label: String(n) });
  // Short side of the photo for text detection (the backend scales every photo, up or
  // down, to this). A value that is not a preset (older settings) is shown as is.
  const sideOpts = [
    { value: 736, label: `736 · ${t('setup.adv.limitFast')}` },
    { value: 960, label: `960 · ${t('common.recommended')}` },
    { value: 1280, label: `1280 · ${t('setup.adv.limitPrecise')}` },
  ];
  if (!sideOpts.some((o) => o.value === c.limit_side)) sideOpts.push({ value: c.limit_side, label: String(c.limit_side) });
  const unknownInput = h('input', { class: 'input', type: 'text', value: c.unknown_folder_name, maxlength: 40 });
  unknownInput.addEventListener('change', () => { c.unknown_folder_name = unknownInput.value.trim() || state.settings.unknown_folder_name; unknownInput.value = c.unknown_folder_name; });

  return h('details', { class: 'disclosure' },
    h('summary', null, icon('chevronRight'), t('setup.adv.title')),
    h('div', { class: 'disclosure__body' },
      h('div', { class: 'form-grid' },
        field(t('setup.adv.threads'), selectEl(threadOpts, c.threads, (v) => { c.threads = Number(v); }), t('setup.adv.threadsHint')),
        field(t('setup.adv.limitSide'), selectEl(sideOpts, c.limit_side, (v) => { c.limit_side = Number(v); }), t('setup.adv.limitSideHint'))),
      switchControl({ label: t('setup.adv.escalate'), hint: t('setup.adv.escalateHint', { px: c.escalate_side }), checked: c.escalate, onChange: (v) => { c.escalate = v; } }),
      switchControl({ label: t('setup.adv.subfolders'), hint: t('setup.adv.subfoldersHint'), checked: c.include_subfolders, onChange: (v) => { c.include_subfolders = v; if (state.source) chooseSource(state.source); } }),
      switchControl({ label: t('setup.adv.letters'), hint: t('setup.adv.lettersHint'), checked: c.allow_letters, onChange: (v) => { c.allow_letters = v; } }),
      h('div', { class: 'field' }, h('span', { class: 'field__label' }, t('setup.adv.multi')),
        segmented([
          { value: 'copy_to_each', label: t('setup.adv.multiCopy'), hint: t('setup.adv.multiCopyHint') },
          { value: 'first_only', label: t('setup.adv.multiFirst'), hint: t('setup.adv.multiFirstHint') },
        ], c.multi_rider, (v) => { c.multi_rider = v; }, { ariaLabel: t('setup.adv.multi') })),
      field(t('setup.adv.unknownName'), unknownInput)));
}

// ---- start -------------------------------------------------------------------------
function updateStart() {
  if (!els.startBtn) return;
  const modelsOk = !state.appInfo || state.appInfo.models_ok !== false;
  const ready = !!state.scan && state.scan.photo_count > 0 && !state.scanning && !!state.output && modelsOk && !state.run.active;
  els.startBtn.disabled = !ready;
  clear(els.summary);
  if (!modelsOk) els.summary.append(h('span', { style: { color: 'var(--danger)' } }, t('setup.modelsMissing')));
  else if (!ready) els.summary.append(t('setup.startHint'));
  else {
    els.summary.append(h('strong', null, t('setup.summary', { photos: photos(state.scan.photo_count), mode: t(cfg().file_mode === 'copy' ? 'setup.summaryCopy' : 'setup.summaryMove') })), ' ', pathEl(state.output, 44));
  }
}

async function startRun() {
  if (els.startBtn.disabled) return;
  els.startBtn.disabled = true;
  const c = cfg();
  const config = {
    source: state.source, output: state.output, file_mode: c.file_mode, start_list: [...state.startList],
    strictness: c.strictness, burst_grouping: c.burst_grouping, burst_gap_secs: c.burst_gap_secs,
    allow_letters: c.allow_letters, multi_rider: c.multi_rider, threads: c.threads, limit_side: c.limit_side,
    escalate: c.escalate, escalate_side: c.escalate_side, include_subfolders: c.include_subfolders,
    unknown_folder_name: c.unknown_folder_name,
  };
  try {
    const res = await api.startRun(config);
    state.run = { id: res.run_id, active: true, progress: null, result: null, error: null, startedAt: Date.now(), undone: false, cancelling: false, config };
    state.review = { runId: null, items: [], index: 0, lastNumber: null, outcomes: new Map(), loaded: false };
    api.saveSettings({ ...state.settings, last_source: state.source, last_output: state.output }, { silent: true })
      .then((s) => { state.settings = s; }).catch(() => {});
    go('progress');
  } catch (e) {
    updateStart();
  }
}

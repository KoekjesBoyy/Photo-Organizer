// Screen 3 — summary of a finished run, per-number folders, undo, history.
import { state, emit, resetRun, joinPath } from '../state.js';
import { api } from '../api.js';
import { t, photos, files, fmtNumber, fmtDuration, fmtDateTime } from '../i18n.js';
import { icon } from '../icons.js';
import { h, btn, plate, callout, confirmDialog, toast, clear, compareNumbers, tFrag } from '../ui.js';
import { go } from '../router.js';

let els = {};

export function render(root) {
  els = {};
  const r = state.run.result;
  if (!r) {
    root.append(h('div', { class: 'screen-head' }, h('h1', null, t('results.title'))),
      callout('info', t('results.none')),
      h('div', { class: 'actions', style: { marginTop: '16px' } }, btn(t('results.new'), { kind: 'primary', iconName: 'refresh', onClick: newRun })));
    return;
  }
  const copied = r.file_mode === 'copy';
  const undone = state.run.undone;

  // hero -----------------------------------------------------------------------
  const hero = h('section', { class: 'hero' });
  hero.append(h('div', { class: 'hero__eyebrow' }, icon('flag'), r.cancelled ? t('results.eyebrowCancelled') : t('results.eyebrow')));
  hero.append(h('h1', null, tFrag(copied ? 'results.heroCopied' : 'results.hero', {
    photos: h('span', { class: 'num' }, photos(r.sorted)), time: fmtDuration(r.duration_secs) })));
  els.stats = h('div', { class: 'hero__stats' });
  hero.append(els.stats);
  paintStats();
  if (r.cancelled) hero.append(h('div', { style: { marginTop: '16px' } }, callout('warn', t('results.cancelledNote'))));
  if (undone) hero.append(h('div', { style: { marginTop: '16px' } }, callout('info', t('results.undoneNote'), 'undo')));

  els.reviewBtn = btn('', { kind: 'primary', size: 'lg', iconName: 'keyboard', onClick: () => go('review') });
  els.undoBtn = btn(t('results.undo'), { kind: 'danger', iconName: 'undo', onClick: undo, disabled: undone });
  hero.append(h('div', { class: 'actions hero__actions' },
    els.reviewBtn,
    btn(t('results.open'), { iconName: 'external', onClick: () => api.openPath(r.output).catch(() => {}), disabled: undone }),
    els.undoBtn,
    btn(t('results.new'), { kind: 'ghost', iconName: 'refresh', onClick: newRun })));
  root.append(hero);
  paintReviewBtn();

  // riders ---------------------------------------------------------------------
  els.grid = h('div', { class: 'numbers-grid' });
  root.append(h('section', { class: 'card', style: { marginTop: '20px' } },
    h('div', { class: 'card__head' }, h('div', null,
      h('h2', { class: 'card__title' }, icon('hash'), t('results.riders')),
      h('div', { class: 'card__hint' }, t('results.ridersHint')))),
    els.grid));
  paintGrid();

  // history ---------------------------------------------------------------------
  els.history = h('div', { class: 'history' }, h('div', { class: 'muted small' }, t('common.loading')));
  root.append(h('section', { class: 'card card--flat', style: { marginTop: '16px' } },
    h('div', { class: 'card__head' }, h('h2', { class: 'card__title' }, icon('clock'), t('results.history'))),
    els.history));
  loadHistory();
}

export function destroy() { els = {}; }

function paintStats() {
  const r = state.run.result;
  clear(els.stats);
  els.stats.append(
    h('div', null, plate(null), h('span', null, h('span', { class: 'num' }, fmtNumber(r.unknown)), ' ', t('results.unknown'))),
    h('div', null, icon('users'), h('span', null, h('span', { class: 'num' }, fmtNumber(r.multi)), ' ', t('results.multi'))),
    h('div', null, icon('hash'), h('span', null, t('results.riderCount', { n: r.per_number.length }))));
}

function paintReviewBtn() {
  const r = state.run.result;
  const b = els.reviewBtn;
  const n = r.unknown;
  clear(b);
  b.append(icon('keyboard'), h('span', null, n > 0 ? t('results.review', { n }) : t('results.reviewNone')));
  b.disabled = n <= 0 || state.run.undone;
  b.className = `btn btn--lg ${n > 0 && !state.run.undone ? 'btn--primary' : 'btn--secondary'}`;
}

function paintGrid() {
  const r = state.run.result;
  clear(els.grid);
  const list = [...r.per_number].filter((x) => x.count > 0).sort((a, b) => compareNumbers(a.number, b.number));
  if (!list.length && !r.unknown) { els.grid.append(h('div', { class: 'muted' }, t('results.noRiders'))); return; }
  for (const x of list) {
    els.grid.append(h('button', { type: 'button', class: 'number-tile', disabled: state.run.undone, title: joinPath(r.output, x.number),
      onClick: () => api.openPath(joinPath(r.output, x.number)).catch(() => {}) },
      plate(x.number), h('span', { class: 'number-tile__count' }, tFrag('results.photoCount', { n: h('strong', null, fmtNumber(x.count)), _n: x.count }))));
  }
  if (r.unknown > 0) {
    els.grid.append(h('button', { type: 'button', class: 'number-tile number-tile--unknown', disabled: state.run.undone, title: joinPath(r.output, r.unknown_folder),
      onClick: () => api.openPath(joinPath(r.output, r.unknown_folder)).catch(() => {}) },
      plate(null), h('span', { class: 'number-tile__count' }, tFrag('results.photoCount', { n: h('strong', null, fmtNumber(r.unknown)), _n: r.unknown }))));
  }
}

async function loadHistory() {
  const r = state.run.result;
  let runs = [];
  try { runs = await api.listRuns(r.output, { silent: true }); } catch (e) { runs = []; }
  if (!els.history) return;
  state.runs = runs;
  clear(els.history);
  if (!runs.length) { els.history.append(h('div', { class: 'muted small' }, t('results.historyEmpty'))); return; }
  runs.sort((a, b) => String(b.started_at).localeCompare(String(a.started_at)));
  for (const s of runs) {
    const isCurrent = s.run_id === r.run_id;
    els.history.append(h('div', { class: 'history__row', dataset: { undone: String(!!s.undone) } },
      h('span', null, fmtDateTime(s.started_at)),
      h('span', { class: 'muted' }, t('results.historyLine', { sorted: fmtNumber(s.sorted), unknown: fmtNumber(s.unknown) })),
      h('span', { class: 'tag' }, s.undone ? t('results.historyUndone') : (isCurrent ? t('results.historyCurrent') : photos(s.total)))));
  }
}

async function undo() {
  const r = state.run.result;
  const ok = await confirmDialog({ title: t('results.undoTitle'), message: t('results.undoText', { photos: photos(r.total) }), confirmLabel: t('results.undoConfirm'), danger: true, iconName: 'undo', iconKind: 'warn' });
  if (!ok) return;
  els.undoBtn.disabled = true;
  const busy = toast({ kind: 'info', title: t('results.undoBusy'), timeout: 0 });
  try {
    const res = await api.undoRun(r.run_id);
    state.run.undone = true;
    busy.remove();
    toast({ kind: 'success', title: t('results.undoDone', { photos: photos(res.restored) }) });
    if (res.failed && res.failed.length) toast({ kind: 'warn', title: t('results.undoFailed', { files: files(res.failed.length) }), message: res.failed.slice(0, 3).join('\n') });
    emit('state');
    go('results');
  } catch (e) {
    busy.remove();
    els.undoBtn.disabled = false;
  }
}

function newRun() {
  resetRun();
  state.scan = null;
  state.source = null;
  state.outputCustom = false;
  state.output = '';
  emit('state');
  go('setup');
}

/** Called by the review screen after each assignment to keep the result in sync. */
export function adjustResult(prevNumber, nextNumber) {
  const r = state.run.result;
  if (!r) return;
  const bump = (num, d) => {
    if (!num) return;
    const e = r.per_number.find((x) => x.number === num);
    if (e) e.count += d; else if (d > 0) r.per_number.push({ number: num, count: d });
  };
  if (prevNumber) { bump(prevNumber, -1); r.sorted -= 1; r.unknown += 1; }
  if (nextNumber) { bump(nextNumber, +1); r.sorted += 1; r.unknown -= 1; }
}

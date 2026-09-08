// Screen 4 — assign unknown photos one by one. Keyboard-first.
import { state, emit } from '../state.js';
import { api } from '../api.js';
import { t, photos, fmtNumber, fmtTime } from '../i18n.js';
import { icon } from '../icons.js';
import { h, btn, plate, callout, spinner, clear, toast, tFrag, append } from '../ui.js';
import { go } from '../router.js';
import { adjustResult } from './results.js';

const PREVIEW_SIDE = 1600;
const THUMB_SIDE = 240;
const NUMBER_RE = /^[0-9]{1,3}[A-Z]?$/;

let els = {};
let previewCache = new Map();   // path -> Promise<dataUrl>
let thumbCache = new Map();
let loadToken = 0;
let keyHandler = null;
let busy = false;

export function render(root) {
  els = { root };
  const r = state.run.result;
  if (!r) { go('results'); return; }
  const rv = state.review;
  if (!rv.loaded || rv.runId !== r.run_id) {
    rv.runId = r.run_id; rv.items = []; rv.index = 0; rv.lastNumber = null; rv.outcomes = new Map(); rv.loaded = false;
    previewCache = new Map(); thumbCache = new Map();
    root.append(h('div', { class: 'row', style: { padding: '48px 0', justifyContent: 'center' } }, spinner(), h('span', { class: 'muted' }, t('common.loading'))));
    api.listUnknowns(r.run_id).then((items) => {
      rv.items = Array.isArray(items) ? items : [];
      rv.loaded = true;
      if (state.screen === 'review') { clear(root); build(root); }
    }).catch(() => { if (state.screen === 'review') go('results'); });
    return;
  }
  build(root);
}

export function destroy() {
  if (keyHandler) document.removeEventListener('keydown', keyHandler, true);
  keyHandler = null;
  els = {};
  loadToken++;
}

function build(root) {
  const rv = state.review;
  if (!rv.items.length) {
    root.append(h('div', { class: 'screen-head' }, h('h1', null, t('review.title'))),
      callout('ok', t('review.empty')),
      h('div', { class: 'actions', style: { marginTop: '16px' } }, btn(t('review.back'), { kind: 'primary', iconName: 'arrowLeft', onClick: () => go('results') })));
    return;
  }

  els.count = h('span', { class: 'review-top__count' });
  els.topFill = h('div', { class: 'bar__fill' });
  root.append(h('div', { class: 'review-top' },
    btn(t('review.back'), { kind: 'ghost', iconName: 'arrowLeft', onClick: () => go('results') }),
    h('div', { class: 'bar bar--sm', role: 'progressbar', 'aria-valuemin': 0, 'aria-valuemax': rv.items.length }, els.topFill),
    els.count));

  els.body = h('div');
  root.append(els.body);

  keyHandler = onKey;
  document.addEventListener('keydown', keyHandler, true);
  show(rv.index);
}

function current() { return state.review.items[state.review.index]; }

function show(index) {
  const rv = state.review;
  rv.index = Math.max(0, Math.min(index, rv.items.length));
  const total = rv.items.length;
  const done = rv.outcomes.size;
  els.topFill.style.width = Math.round((Math.min(rv.index, total) / total) * 100) + '%';
  clear(els.count);
  if (rv.index >= total) { els.count.append(t('review.progress', { i: fmtNumber(total), n: fmtNumber(total) })); paintDone(); return; }
  els.count.append(tFrag('review.progress', { i: h('span', { class: 'num' }, fmtNumber(rv.index + 1)), n: fmtNumber(total) }));
  paintItem(current());
  prefetch(rv.index);
  emit('state');
}

function paintDone() {
  const rv = state.review;
  clear(els.body);
  const assigned = [...rv.outcomes.values()].filter((o) => o.number).length;
  const left = rv.items.length - assigned;
  els.body.append(h('div', { class: 'card celebrate' },
    h('div', { class: 'celebrate__flag' }, icon('flag')),
    h('h1', null, t('review.doneTitle')),
    h('p', null, t('review.doneText', { assigned: photos(assigned), left: fmtNumber(left), folder: state.run.result.unknown_folder })),
    h('div', { class: 'actions', style: { justifyContent: 'center' } },
      btn(t('review.back'), { kind: 'primary', size: 'lg', iconName: 'arrowLeft', onClick: () => go('results') }),
      left > 0 ? btn(t('review.prev'), { iconName: 'arrowLeft', onClick: () => show(rv.items.length - 1) }) : null)));
}

function paintItem(item) {
  const rv = state.review;
  clear(els.body);
  const outcome = rv.outcomes.get(rv.index);

  // left: preview + burst ------------------------------------------------------
  els.img = h('img', { alt: item.name || '', hidden: true });
  els.loading = h('div', { class: 'preview__loading' }, spinner(), t('review.loading'));
  const preview = h('div', { class: 'preview' }, els.loading, els.img);
  const meta = h('div', { class: 'preview__meta' },
    h('span', { class: 'path', title: item.file }, item.name || ''),
    item.timestamp ? h('span', null, t('review.timestamp', { time: fmtTime(item.timestamp) })) : null);
  const burst = h('div', { class: 'burst' },
    h('div', { class: 'burst__title' }, icon('burst'), h('span', null, t('review.burst')), h('span', { class: 'burst__hint' }, t('review.burstHint'))),
    buildBurst(item));

  // right: panel -------------------------------------------------------------------
  els.input = h('input', { type: 'text', inputmode: 'numeric', autocomplete: 'off', spellcheck: 'false', placeholder: t('review.inputPlaceholder'),
    'aria-label': t('review.inputLabel'), maxlength: 4, value: outcome && outcome.number ? outcome.number : '' });
  els.input.addEventListener('input', () => {
    const v = els.input.value.toUpperCase().replace(/[^0-9A-Z]/g, '');
    const m = v.match(/^[0-9]{0,3}[A-Z]?/);
    els.input.value = m ? m[0] : '';
    paintAssignBtn();
  });

  els.assignBtn = btn(t('review.assign'), { kind: 'primary', size: 'lg', iconName: 'check', kbd: '⏎', onClick: () => assign(els.input.value) });
  els.sameBtn = btn(t('review.same'), { iconName: 'copy', kbd: 'S', disabled: !rv.lastNumber, onClick: () => rv.lastNumber && assign(rv.lastNumber) });
  if (rv.lastNumber) els.sameBtn.append(plate(rv.lastNumber));

  const panel = h('div', { class: 'review-panel' },
    h('div', { class: 'card' },
      h('h3', { style: { marginBottom: '10px' } }, t('review.saw')),
      buildCandidates(item),
      outcome ? h('div', { style: { marginTop: '12px' } }, callout(outcome.number ? 'ok' : 'info', outcome.number ? t('review.alreadyAssigned', { number: outcome.number }) : t('review.alreadyLeft'))) : null),
    h('div', { class: 'card' },
      h('div', { class: 'number-entry' }, h('label', { class: 'field__label', for: 'review-number' }, t('review.inputLabel')), els.input),
      h('div', { class: 'review-actions', style: { marginTop: '12px' } },
        els.assignBtn,
        btn(t('review.noNumber'), { iconName: 'eyeOff', kbd: 'N', onClick: () => noNumber() }),
        els.sameBtn,
        h('div', { class: 'review-actions__row' },
          btn(t('review.prev'), { iconName: 'arrowLeft', kbd: '←', disabled: rv.index === 0, onClick: () => show(rv.index - 1) }),
          btn(t('review.skip'), { iconRight: 'arrowRight', kbd: '→', onClick: () => show(rv.index + 1) }))),
      h('div', { class: 'kbd-hint', style: { marginTop: '12px' } }, t('review.kbd'))));
  els.input.id = 'review-number';

  els.body.append(h('div', { class: 'review' }, h('div', null, preview, meta, burst), panel));
  paintAssignBtn();
  loadPreview(item);
  setTimeout(() => { if (els.input && els.input.isConnected) els.input.focus({ preventScroll: true }); }, 0);
}

function paintAssignBtn() {
  if (!els.assignBtn) return;
  const v = els.input.value;
  clear(els.assignBtn);
  append(els.assignBtn, [icon('check'), h('span', null, t('review.assign')), NUMBER_RE.test(v) ? plate(v) : null, h('span', { class: 'btn__kbd', 'aria-hidden': 'true' }, '⏎')]);
}

function buildCandidates(item) {
  const cands = (item.candidates || []).slice().sort((a, b) => b.score - a.score).slice(0, 4);
  if (!cands.length) return h('div', { class: 'candidate__none' }, t('review.sawNone'));
  return h('div', { class: 'candidates' }, cands.map((c) => {
    const pct = Math.round(Math.max(0, Math.min(1, c.score)) * 100);
    return h('button', { type: 'button', class: 'candidate', onClick: () => assign(c.number) },
      plate(c.number, { size: 'lg' }),
      h('div', { class: 'candidate__score' },
        h('div', { class: 'bar bar--sm', 'aria-hidden': 'true' }, h('div', { class: 'bar__fill', style: { width: pct + '%' } })),
        h('span', null, t('review.score', { pct }))),
      c.crop ? h('div', { class: 'candidate__crop' }, h('img', { src: c.crop, alt: '' })) : h('span'));
  }));
}

function buildBurst(item) {
  const rv = state.review;
  const nb = Array.isArray(item.burst) ? item.burst : [];
  const strip = h('div', { class: 'burst__strip' });
  if (!nb.length) return strip;
  let mid = Math.floor(nb.length / 2);
  if (nb.some((b) => typeof b.offset === 'number')) mid = nb.filter((b) => b.offset < 0).length;
  const entries = [...nb.slice(0, mid), { current: true, file: item.file, number: null }, ...nb.slice(mid)];
  for (const e of entries) {
    const thumbBox = h('div', { class: 'burst__thumb' });
    const b = h('button', { type: 'button', class: 'burst__item', dataset: { current: String(!!e.current) }, disabled: e.current || !e.number, title: e.file,
      onClick: () => { if (e.number) { els.input.value = e.number; paintAssignBtn(); els.input.focus(); } } },
      thumbBox,
      e.current ? h('small', null, t('review.burstThis')) : plate(e.number || null));
    strip.append(b);
    const src = e.current ? item.thumb : null;
    if (src) thumbBox.append(h('img', { src, alt: '' }));
    else getThumb(e.file).then((url) => { if (url && thumbBox.isConnected) thumbBox.append(h('img', { src: url, alt: '' })); }).catch(() => {});
  }
  return strip;
}

function getThumb(path) {
  if (!thumbCache.has(path)) thumbCache.set(path, api.getThumbnail(path, THUMB_SIDE, { silent: true }));
  if (thumbCache.size > 60) thumbCache.delete(thumbCache.keys().next().value);
  return thumbCache.get(path);
}

function getPreview(item) {
  const key = item.file;
  if (!previewCache.has(key)) previewCache.set(key, api.getThumbnail(item.file, PREVIEW_SIDE, { silent: true }));
  while (previewCache.size > 12) previewCache.delete(previewCache.keys().next().value);
  return previewCache.get(key);
}

function prefetch(index) {
  const items = state.review.items;
  for (let i = index + 1; i <= index + 2 && i < items.length; i++) getPreview(items[i]).catch(() => {});
}

async function loadPreview(item) {
  const token = ++loadToken;
  if (item.thumb && els.img) { els.img.src = item.thumb; els.img.hidden = false; }
  try {
    const url = await getPreview(item);
    if (token !== loadToken || !els.img) return;
    els.img.src = url;
    els.img.hidden = false;
    els.loading.hidden = true;
  } catch (e) {
    if (token !== loadToken || !els.loading) return;
    els.loading.hidden = !!item.thumb;
  }
}

// ---- actions ---------------------------------------------------------------------
async function assign(raw) {
  if (busy) return;
  const number = String(raw || '').trim().toUpperCase();
  if (!NUMBER_RE.test(number)) { toast({ kind: 'warn', title: t('review.invalid'), timeout: 3000 }); els.input && els.input.focus(); return; }
  await commit(number);
}

async function noNumber() {
  if (busy) return;
  await commit(null);
}

async function commit(number) {
  const rv = state.review;
  const item = current();
  if (!item) return;
  const prev = rv.outcomes.get(rv.index);
  if (prev && prev.number === number) { show(rv.index + 1); return; }
  busy = true;
  if (els.assignBtn) els.assignBtn.disabled = true;
  try {
    const res = await api.assignPhoto(rv.runId, item.file, number);
    if (res && res.new_path) item.file = res.new_path;
    rv.outcomes.set(rv.index, { number, newPath: res ? res.new_path : item.file });
    adjustResult(prev ? prev.number : null, number);
    if (number) rv.lastNumber = number;
    toast({ kind: number ? 'success' : 'info', title: number ? t('review.assigned', { number }) : t('review.left', { folder: state.run.result.unknown_folder }), timeout: 1800 });
    show(rv.index + 1);
  } catch (e) {
    if (els.assignBtn) els.assignBtn.disabled = false;
  } finally {
    busy = false;
  }
}

function onKey(e) {
  if (document.getElementById('modal-root').childElementCount) return;
  if (state.screen !== 'review' || !els.body) return;
  const rv = state.review;
  const inInput = document.activeElement === els.input;
  const atEnd = rv.index >= rv.items.length;
  if (e.key === 'ArrowRight') { e.preventDefault(); if (!atEnd) show(rv.index + 1); return; }
  if (e.key === 'ArrowLeft') { e.preventDefault(); if (rv.index > 0) show(rv.index - 1); return; }
  if (atEnd) return;
  if (e.key === 'Enter') { e.preventDefault(); assign(els.input.value); return; }
  const k = e.key.toUpperCase();
  const empty = !els.input.value;
  if (k === 'S' && (empty || !inInput) && !e.metaKey && !e.ctrlKey) { e.preventDefault(); if (rv.lastNumber) assign(rv.lastNumber); return; }
  if (k === 'N' && (empty || !inInput) && !e.metaKey && !e.ctrlKey) { e.preventDefault(); noNumber(); return; }
  if (!inInput && /^[0-9]$/.test(e.key) && !e.metaKey && !e.ctrlKey) {
    e.preventDefault();
    els.input.value = (els.input.value + e.key).slice(0, 3);
    paintAssignBtn();
    els.input.focus();
    return;
  }
  if (!inInput && e.key === 'Backspace') { e.preventDefault(); els.input.value = els.input.value.slice(0, -1); paintAssignBtn(); els.input.focus(); }
}

// Screen 4 — assign unknown photos one by one. Keyboard-first.
//
// `list_unknowns` returns LIGHTWEIGHT items (no thumb, no candidate crops, no burst thumbs) so
// it stays fast for 1000+ unknowns. The full item (160 px thumb, crops, burst thumbs) comes from
// `get_unknown_item`, fetched per shown item, cached by file and prefetched for the next two.
// While it loads the screen shows the lightweight data with neutral placeholder boxes and fills
// the images in place once it arrives; if the call fails the lightweight item is kept and burst
// thumbs fall back to `get_thumbnail`. The big preview always comes from `get_thumbnail(1600)`.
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
const FULL_CACHE_MAX = 24;

let els = {};
let previewCache = new Map();   // file -> Promise<dataUrl> (1600 px preview)
let thumbCache = new Map();     // file -> Promise<dataUrl> (240 px fallback for burst tiles without a thumb)
let fullCache = new Map();      // file -> { promise: Promise<UnknownItem>, item: UnknownItem|null } (get_unknown_item)
let aliases = new Map();        // old/new path of an assigned photo -> { file, number } (one shared object per photo)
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
    previewCache = new Map(); thumbCache = new Map(); fullCache = new Map(); aliases = new Map();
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
  const token = ++loadToken;
  const full = peekFull(item);   // already fetched: render the final state right away
  const view = full || item;     // otherwise the lightweight item with neutral placeholders

  // left: preview + burst ------------------------------------------------------
  els.img = h('img', { alt: item.name || '', hidden: true });
  els.bigLoaded = false;
  els.bigFailed = false;
  els.loading = h('div', { class: 'preview__loading' }, spinner(), t('review.loading'));
  const preview = h('div', { class: 'preview' }, els.loading, els.img);
  const meta = h('div', { class: 'preview__meta' },
    h('span', { class: 'path', title: item.file }, item.name || ''),
    item.timestamp ? h('span', null, t('review.timestamp', { time: fmtTime(item.timestamp) })) : null);
  const burst = h('div', { class: 'burst' },
    h('div', { class: 'burst__title' }, icon('burst'), h('span', null, t('review.burst')), h('span', { class: 'burst__hint' }, t('review.burstHint'))),
    buildBurst(item, view, !full));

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
      buildCandidates(view, !full),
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
  loadPreview(item, token);
  if (!full) loadFull(item, token);
  setTimeout(() => { if (els.input && els.input.isConnected) els.input.focus({ preventScroll: true }); }, 0);
}

function paintAssignBtn() {
  if (!els.assignBtn) return;
  const v = els.input.value;
  clear(els.assignBtn);
  append(els.assignBtn, [icon('check'), h('span', null, t('review.assign')), NUMBER_RE.test(v) ? plate(v) : null, h('span', { class: 'btn__kbd', 'aria-hidden': 'true' }, '⏎')]);
}

// ---- candidates ------------------------------------------------------------------
function topCandidates(src) {
  return (Array.isArray(src.candidates) ? src.candidates : []).filter((c) => c && c.number != null).slice().sort((a, b) => b.score - a.score).slice(0, 4);
}
function sigCands(list) { return list.map((c) => c.number + ':' + c.score).join('|'); }

/** `pending` = the full item is still loading: unknown crops get an empty (neutral) box instead of nothing. */
function buildCandidates(src, pending) {
  const cands = topCandidates(src);
  els.candList = cands;
  els.candRows = [];
  if (!cands.length) { els.candidates = h('div', { class: 'candidate__none' }, t('review.sawNone')); return els.candidates; }
  els.candidates = h('div', { class: 'candidates' }, cands.map((c) => {
    const pct = Math.round(Math.max(0, Math.min(1, c.score)) * 100);
    const box = c.crop || pending ? h('div', { class: 'candidate__crop' }, c.crop ? h('img', { src: c.crop, alt: '' }) : null) : h('span');
    els.candRows.push({ number: c.number, box });
    return h('button', { type: 'button', class: 'candidate', onClick: () => assign(c.number) },
      plate(c.number, { size: 'lg' }),
      h('div', { class: 'candidate__score' },
        h('div', { class: 'bar bar--sm', 'aria-hidden': 'true' }, h('div', { class: 'bar__fill', style: { width: pct + '%' } })),
        h('span', null, t('review.score', { pct }))),
      box);
  }));
  return els.candidates;
}

function setCrop(box, crop) {
  if (!box.isConnected || box.tagName !== 'DIV' || box.firstChild) return;
  if (crop) box.append(h('img', { src: crop, alt: '' }));
  else box.replaceWith(h('span'));
}

// ---- burst strip -------------------------------------------------------------------
/** Neighbours in time order with this photo in the middle. The backend may include this photo itself (offset 0). */
function burstEntries(item, src) {
  const nb = (Array.isArray(src.burst) ? src.burst : []).filter((b) => b && typeof b === 'object' && b.file);
  if (!nb.length) return [];
  const selfIdx = nb.findIndex((b) => b.offset === 0 || b.file === item.file);
  const self = { current: true, file: item.file, number: null, offset: 0, thumb: (selfIdx >= 0 && nb[selfIdx].thumb) || src.thumb || null };
  if (selfIdx >= 0) return nb.map((b, i) => (i === selfIdx ? self : b));
  let mid = Math.floor(nb.length / 2);
  if (nb.some((b) => typeof b.offset === 'number')) mid = nb.filter((b) => b.offset < 0).length;
  return [...nb.slice(0, mid), self, ...nb.slice(mid)];
}
function sigBurst(entries) { return entries.map((e) => (e.current ? '*' : e.file) + ':' + (e.number == null ? '' : e.number)).join('|'); }

/** `pending` = the full item is still loading: tiles stay empty (neutral) boxes until fillBurst(). */
function buildBurst(item, src, pending) {
  const entries = burstEntries(item, src);
  els.burstEntries = entries;
  els.burstTiles = [];
  els.burstStrip = h('div', { class: 'burst__strip' });
  for (const e of entries) {
    const thumbBox = h('div', { class: 'burst__thumb' });
    const b = h('button', { type: 'button', class: 'burst__item', dataset: { current: String(!!e.current) }, disabled: e.current || !e.number, title: e.file,
      onClick: () => { if (e.number) { els.input.value = e.number; paintAssignBtn(); els.input.focus(); } } },
      thumbBox,
      e.current ? h('small', null, t('review.burstThis')) : plate(e.number || null));
    els.burstStrip.append(b);
    els.burstTiles.push({ entry: e, box: thumbBox });
  }
  if (!pending) fillBurst(entries);
  return els.burstStrip;
}

/** Puts thumbs into the tiles (same order as the rendered entries); tiles without one fall back to get_thumbnail. */
function fillBurst(entries) {
  els.burstTiles.forEach((tile, i) => setThumb(tile.box, entries[i] ? entries[i].thumb : null, tile.entry.file));
}

function setThumb(box, thumb, file) {
  if (box.firstChild) return;   // may run before the strip is attached (item already cached)
  if (thumb) { box.append(h('img', { src: thumb, alt: '' })); return; }
  getThumb(file).then((url) => { if (url && box.isConnected && !box.firstChild) box.append(h('img', { src: url, alt: '' })); }).catch(() => {});
}

function getThumb(path) {
  if (!thumbCache.has(path)) thumbCache.set(path, api.getThumbnail(path, THUMB_SIDE, { silent: true }));
  if (thumbCache.size > 60) thumbCache.delete(thumbCache.keys().next().value);
  return thumbCache.get(path);
}

// ---- full item (get_unknown_item) --------------------------------------------------
function getFull(item) {
  const key = item.file;
  let entry = fullCache.get(key);
  if (!entry) {
    entry = { promise: null, item: null };
    entry.promise = api.getUnknownItem(state.review.runId, key, { silent: true }).then((full) => {
      if (!full || typeof full !== 'object') throw new Error('Empty item');
      applyAliases(full);
      entry.item = full;
      return full;
    }).catch((err) => {
      for (const [k, v] of fullCache) if (v === entry) fullCache.delete(k);   // allow a retry next time
      throw err;
    });
    fullCache.set(key, entry);
    while (fullCache.size > FULL_CACHE_MAX) fullCache.delete(fullCache.keys().next().value);
  }
  return entry.promise;
}

function peekFull(item) {
  const entry = fullCache.get(item.file);
  return entry && entry.item ? entry.item : null;
}

async function loadFull(item, token) {
  let full = null;
  try { full = await getFull(item); } catch (e) { /* keep the lightweight item */ }
  if (token !== loadToken || !els.body) return;
  applyFull(item, full);
}

/** Fills crops, burst thumbs and the small preview placeholder in place; `full` = null means the call failed. */
function applyFull(item, full) {
  if (full && full.thumb) showSmall(full.thumb);
  const cands = full ? topCandidates(full) : null;
  if (cands && sigCands(cands) !== sigCands(els.candList)) { const old = els.candidates; old.replaceWith(buildCandidates(full, false)); }
  else for (const row of els.candRows) { const c = cands ? cands.find((x) => x.number === row.number) : null; setCrop(row.box, c ? c.crop : null); }
  const entries = full ? burstEntries(item, full) : [];
  if (full && sigBurst(entries) !== sigBurst(els.burstEntries)) { const old = els.burstStrip; old.replaceWith(buildBurst(item, full, false)); }
  else fillBurst(entries);
}

/** Burst neighbours may name a photo that was assigned meanwhile: use its new path and number. */
function applyAliases(src) {
  if (!src || !Array.isArray(src.burst)) return;
  for (const b of src.burst) {
    const a = b && aliases.get(b.file);
    if (a) { b.file = a.file; b.number = a.number; }
  }
}

function noteAssignment(oldFile, newFile, number) {
  const a = aliases.get(oldFile) || {};   // shared by every path this photo has had, so chains stay consistent
  a.file = newFile;
  a.number = number;
  aliases.set(oldFile, a);
  aliases.set(newFile, a);
  rekey(fullCache, oldFile, newFile);
  rekey(previewCache, oldFile, newFile);
  const entry = fullCache.get(newFile);
  if (entry && entry.item) entry.item.file = newFile;
  for (const it of state.review.items) applyAliases(it);
  for (const e of fullCache.values()) if (e.item) applyAliases(e.item);
}

function rekey(map, from, to) {
  if (from === to || !map.has(from)) return;
  const v = map.get(from);
  map.delete(from);
  map.set(to, v);
}

// ---- big preview -------------------------------------------------------------------
function getPreview(item) {
  const key = item.file;
  if (!previewCache.has(key)) previewCache.set(key, api.getThumbnail(item.file, PREVIEW_SIDE, { silent: true }));
  while (previewCache.size > 12) previewCache.delete(previewCache.keys().next().value);
  return previewCache.get(key);
}

function prefetch(index) {
  const items = state.review.items;
  for (let i = index + 1; i <= index + 2 && i < items.length; i++) {
    getFull(items[i]).catch(() => {});
    getPreview(items[i]).catch(() => {});
  }
}

/** Instant blurred placeholder (the 160 px thumb) until the big preview arrives. */
function showSmall(thumb) {
  if (!els.img || els.bigLoaded || !thumb) return;
  els.img.style.filter = 'blur(6px)';
  els.img.src = thumb;
  els.img.hidden = false;
  if (els.bigFailed && els.loading) els.loading.hidden = true;
}

function showBig(url) {
  const img = els.img;
  els.bigLoaded = true;
  img.src = url;
  img.hidden = false;
  const unblur = () => { if (els.img === img && img.src === url) img.style.filter = ''; };
  if (typeof img.decode === 'function') img.decode().then(unblur, unblur); else unblur();
}

async function loadPreview(item, token) {
  const known = peekFull(item);
  if (known) showSmall(known.thumb);
  try {
    const url = await getPreview(item);
    if (token !== loadToken || !els.img) return;
    showBig(url);
    els.loading.hidden = true;
  } catch (e) {
    if (token !== loadToken || !els.loading) return;
    els.bigFailed = true;
    els.loading.hidden = !els.img.hidden;   // keep "loading…" only while nothing is shown at all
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
    const oldFile = item.file;
    const newFile = res && res.new_path ? res.new_path : oldFile;
    item.file = newFile;
    rv.outcomes.set(rv.index, { number, newPath: newFile });
    noteAssignment(oldFile, newFile, number);   // burst strips of other items now show this number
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

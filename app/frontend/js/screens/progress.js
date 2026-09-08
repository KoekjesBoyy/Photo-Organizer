// Screen 2 — live progress of a run (driven by run://progress events).
import { state, on, resetRun } from '../state.js';
import { api } from '../api.js';
import { t, fmtNumber, fmtEta, fmtDuration } from '../i18n.js';
import { icon } from '../icons.js';
import { h, btn, plate, callout, confirmDialog, clear } from '../ui.js';
import { go } from '../router.js';

let els = {};
let offs = [];
let timer = null;
let shown = new Set();

export function render(root) {
  els = {};
  shown = new Set();
  els.cancelBtn = btn(t('progress.cancel'), { kind: 'danger', iconName: 'stop', onClick: cancel });
  root.append(h('div', { class: 'screen-head' },
    h('div', null, h('h1', null, t('progress.title')), h('p', null, t('progress.hint'))),
    els.cancelBtn));

  els.phase = h('div', { class: 'progress-phase' }, icon('search'), h('span', null, t('progress.waiting')));
  els.pct = h('div', { class: 'progress-big__pct' }, '0', h('small', null, '%'));
  els.of = h('div', { class: 'progress-big__of' });
  els.fill = h('div', { class: 'bar__fill' });
  els.bar = h('div', { class: 'bar bar--indeterminate', role: 'progressbar', 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': 0 }, els.fill);
  els.speed = h('strong', null, '—');
  els.eta = h('strong', null, t('progress.etaUnknown'));
  els.elapsed = h('strong', null, '');
  root.append(h('section', { class: 'card progress-hero' },
    els.phase,
    h('div', { class: 'progress-big' }, els.pct, els.of),
    els.bar,
    h('div', { class: 'progress-meta' },
      h('div', null, icon('gauge'), els.speed),
      h('div', null, icon('clock'), els.eta),
      h('div', null, icon('flag'), els.elapsed))));

  els.counts = {};
  const tiles = h('div', { class: 'stat-tiles', style: { marginTop: '16px' } });
  for (const [k, ic] of [['sorted', 'checkCircle'], ['unknown', 'question'], ['multi', 'users']]) {
    els.counts[k] = h('div', { class: 'stat-tile__num' }, '0');
    tiles.append(h('div', { class: 'stat-tile', dataset: { kind: k } },
      h('div', { class: 'stat-tile__icon' }, icon(ic)),
      h('div', null, els.counts[k], h('div', { class: 'stat-tile__label' }, t('progress.counts.' + k)))));
  }
  root.append(tiles);

  els.feed = h('div', { class: 'feed', 'aria-live': 'off' });
  root.append(h('section', { class: 'card', style: { marginTop: '16px' } },
    h('div', { class: 'card__head' }, h('h2', { class: 'card__title' }, icon('image'), t('progress.feedTitle'))),
    els.feed));

  els.errorBox = h('div', { style: { marginTop: '16px' } });
  root.append(els.errorBox);


  if (state.run.progress) paint(state.run.progress);
  if (state.run.error) paintError();
  if (state.run.cancelling) setCancelling();

  offs.push(on('progress', (e) => paint(e.detail)));
  offs.push(on('run-error', () => paintError()));
  timer = setInterval(tickElapsed, 1000);
  tickElapsed();
}

export function destroy() {
  offs.forEach((f) => f());
  offs = [];
  clearInterval(timer);
  timer = null;
  els = {};
}

function tickElapsed() {
  if (!els.elapsed || !state.run.startedAt) return;
  const secs = (Date.now() - state.run.startedAt) / 1000;
  els.elapsed.textContent = t('progress.elapsed', { time: fmtDuration(secs) });
}

const PHASE_ICON = { scanning: 'search', recognizing: 'hash', grouping: 'burst', moving: 'move', done: 'checkCircle', cancelled: 'stop', error: 'warning' };

function paint(p) {
  if (!els.bar || !p) return;
  clear(els.phase);
  els.phase.append(icon(PHASE_ICON[p.phase] || 'search'), h('span', null, t('progress.phase.' + p.phase)));

  const total = p.total || 0;
  const done = Math.min(p.done || 0, total || p.done || 0);
  const known = total > 0 && p.phase !== 'scanning';
  const pct = known ? Math.floor((done / total) * 100) : 0;
  els.bar.classList.toggle('bar--indeterminate', !known);
  els.fill.style.width = known ? pct + '%' : '';
  els.bar.setAttribute('aria-valuenow', String(pct));
  clear(els.pct);
  els.pct.append(known ? String(pct) : '…', h('small', null, known ? '%' : ''));
  clear(els.of);
  if (total > 0) els.of.append(h('span', { class: 'num' }, fmtNumber(done)), ' ', t('progress.of', { total: fmtNumber(total) }));

  const perMin = Math.round((p.per_sec || 0) * 60);
  els.speed.textContent = perMin > 0 ? t('progress.speed', { n: perMin }) : '—';
  els.eta.textContent = p.phase === 'recognizing' || p.phase === 'moving' ? fmtEta(p.eta_secs) : (p.phase === 'scanning' ? t('progress.etaUnknown') : t('progress.etaSoon'));

  if (p.counts) for (const k of ['sorted', 'unknown', 'multi']) els.counts[k].textContent = fmtNumber(p.counts[k] || 0);

  if (Array.isArray(p.recent) && p.recent.length) paintFeed(p.recent);
}

function paintFeed(recent) {
  // `recent` is newest-first; prepend items we have not shown yet.
  const cap = Math.max(4, Math.floor((els.feed.clientWidth || 800) / 140));
  const fresh = recent.filter((r) => !shown.has(r.file));
  for (const r of fresh.slice().reverse()) {
    shown.add(r.file);
    const thumb = h('div', { class: 'feed__thumb' }, r.thumb ? h('img', { src: r.thumb, alt: '' }) : null);
    const badge = r.status === 'unknown' ? plate(null) : plate(r.numbers && r.numbers.length ? r.numbers : null);
    els.feed.prepend(h('div', { class: 'feed__item', title: r.file }, thumb, badge));
  }
  while (els.feed.children.length > cap) els.feed.lastElementChild.remove();
  if (shown.size > 400) shown = new Set([...shown].slice(-200));
}

function setCancelling() {
  if (!els.cancelBtn) return;
  els.cancelBtn.disabled = true;
  clear(els.cancelBtn);
  els.cancelBtn.append(h('span', { class: 'spinner' }), h('span', null, t('progress.cancelling')));
}

async function cancel() {
  const ok = await confirmDialog({ title: t('progress.cancelTitle'), message: t('progress.cancelText'), confirmLabel: t('progress.cancelConfirm'), cancelLabel: t('progress.cancelKeep'), danger: true });
  if (!ok) return;
  state.run.cancelling = true;
  setCancelling();
  try { await api.cancelRun(); } catch (e) { state.run.cancelling = false; }
}

function paintError() {
  if (!els.errorBox) return;
  clear(els.errorBox);
  els.errorBox.append(
    callout('danger', `${t('progress.errorTitle')}: ${state.run.error || ''}`),
    h('div', { class: 'actions', style: { marginTop: '12px' } },
      btn(t('progress.errorBack'), { kind: 'primary', iconName: 'arrowLeft', onClick: () => { resetRun(); go('setup'); } })));
  if (els.cancelBtn) els.cancelBtn.disabled = true;
}

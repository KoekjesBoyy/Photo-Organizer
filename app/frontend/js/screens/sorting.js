// While photos are being sorted: the photo that was just read, how far it is, how long it takes.

import { ask, picture } from '../backend.js';
import { h, fill, button } from '../dom.js';
import { icon } from '../icons.js';
import { t, num, clock, duration } from '../i18n.js';
import { store, on, go } from '../store.js';
import { meter, trouble } from '../widgets.js';
import { setStep } from '../shell.js';
import { Viewer } from '../viewer.js';
import { plates } from '../tiles.js';

export function sorting(root, params = {}) {
  setStep(2);
  const id = params.id ?? store.progress?.run_id;
  const info = () => store.races.find((r) => r.run_id === id);
  let paused = null; // the race, after it was stopped
  let stopping = false;

  const viewer = new Viewer();
  const waiting = h('div', { class: 'empty' }, h('div', { class: 'spinner' }), h('p', { class: 'muted' }, t('phase.scanning')));
  const name = h('div', { class: 'photo-name' });
  const recent = h('div', { class: 'recent' });
  const percent = h('div', { class: 'percent' });
  const bar = meter(null);
  const phase = h('h2');
  const count = h('p', { class: 'muted' });
  const time = h('p', { class: 'time' });
  const counts = h('dl', { class: 'counts' });
  const foot = h('div', { class: 'side-foot' });
  root.append(
    h('div', { class: 'live' }, viewer.el, waiting, name),
    recent,
    h('aside', { class: 'side right sorting-side' },
      h('div', { class: 'side-part' }, h('p', { class: 'cut faint' }, params.name ?? info()?.name ?? ''), phase, percent, bar, count, time),
      h('div', { class: 'side-part' }, h('h3', null, t('sorting.sofar')), counts),
      h('div', { class: 'grow' }),
      foot));

  let shownId = '';
  const tiles = new Map();

  function show(p) {
    if (paused) return;
    const reading = p?.phase === 'recognizing';
    fill(phase, t('phase.' + (p?.phase ?? 'scanning')));
    const part = p?.total ? p.done / p.total : null;
    bar.set(part);
    fill(percent, part == null ? '' : [num(Math.floor(100 * part)), h('small', null, '%')]);
    fill(count, p?.total ? t('sorting.count', { done: p.done, total: p.total }) : '');
    fill(time, reading && p.eta_secs != null ? [t('sorting.left', { time: duration(p.eta_secs) }), h('small', { class: 'faint' }, t('sorting.ready', { time: clock(new Date(Date.now() + 1000 * p.eta_secs)) }))] : reading ? h('span', { class: 'faint' }, t('sorting.measuring')) : '');
    const c = p?.counts ?? { sorted: 0, multi: 0, unknown: 0 };
    fill(counts, [['one', c.sorted], ['more', c.multi], ['none', c.unknown]].map(([k, n]) => [h('dt', null, t('sorting.' + k)), h('dd', null, num(n))]));
    drawFoot(p);
    if (p?.shown && p.shown.id !== shownId) {
      shownId = p.shown.id;
      waiting.hidden = true;
      viewer.show({ large: picture('live', shownId) }, p.shown.numbers.map((n) => ({ ...n, sure: true })));
      fill(name, p.shown.name);
    }
    drawRecent(p?.recent ?? []);
  }

  function drawRecent(items) {
    const keep = new Set(items.map((i) => i.id));
    for (const [key, el] of tiles) {
      if (!keep.has(key)) {
        el.remove();
        tiles.delete(key);
      }
    }
    for (const [i, item] of items.entries()) {
      if (!tiles.has(item.id)) {
        const img = h('img', { alt: '', src: picture('thumb', id, item.id), onerror: () => img.classList.add('missing') });
        tiles.set(item.id, h('figure', { class: 'tile' }, h('div', { class: 'tile-photo' }, img), h('figcaption', null, item.numbers.length ? plates(item.numbers) : h('span', { class: 'faint' }, t('noNumberYet')))));
      }
      const el = tiles.get(item.id);
      if (recent.children[i] !== el) recent.insertBefore(el, recent.children[i] ?? null);
    }
  }

  function drawFoot(p) {
    const moving = p && ['grouping', 'moving'].includes(p.phase);
    const key = paused ? 'paused' : stopping ? 'stopping' : moving ? 'moving' : 'reading';
    if (foot.dataset.key === key) return;
    foot.dataset.key = key;
    if (paused) {
      fill(foot, h('p', { class: 'hint' }, icon('info'), t('sorting.paused.text')),
        button(t('home.goOn'), goOn, { look: 'primary wide', icon: 'play' }), button(t('sorting.later'), () => go('home'), { look: 'wide' }));
    } else {
      fill(foot, h('p', { class: 'hint' }, icon('info'), t(moving ? 'sorting.moving.hint' : 'sorting.hint')),
        !moving && button(stopping ? t('sorting.stopping') : t('sorting.pause'), pause, { look: 'wide', icon: 'pause', disabled: stopping }),
        !moving && h('p', { class: 'small faint' }, t('sorting.pause.hint')));
    }
  }

  function pause() {
    stopping = true;
    drawFoot(store.progress);
    ask('cancel_run').catch(trouble);
  }

  async function goOn() {
    try {
      await ask('resume_run', { run_id: id });
      go('sorting', { ...params, id });
    } catch (e) {
      trouble(e);
    }
  }

  const off = [
    on('progress', (p) => p && show(p)),
    on('broken', () => go('home')),
    on('finished', (race) => {
      if (race.run_id !== id) return;
      if (race.state === 'done') return go('race', { id, finished: true });
      paused = race;
      stopping = false;
      fill(phase, t('sorting.paused'));
      fill(time, '');
      drawFoot(null);
    }),
  ];
  show(store.progress);
  return { leave: () => off.forEach((f) => f()), params: { ...params, id } };
}

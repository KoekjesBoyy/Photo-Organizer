// Photos without a number, one by one: look, type the number, Enter, next.

import { picture } from '../backend.js';
import { h, fill, button } from '../dom.js';
import { t, photos, exactClock } from '../i18n.js';
import { provide } from '../commands.js';
import { meter, toast, toggle, trouble } from '../widgets.js';
import { Strip } from '../strip.js';
import { Viewer } from '../viewer.js';
import { numberField, suggestions } from '../details.js';
import { fillTile, makeTile } from '../tiles.js';
import { firstTour, startTour } from '../coach.js';

/** A number is filled in beforehand from this probability on. */
const PREFILL = 0.5;

/** Go through `queue`, photos of `race`, from number `start`; `back` closes it. */
export function check(root, race, queue, start, back) {
  const ids = queue.map((p) => p.id);
  let at = start;
  let busy = false;
  let whole = false; // the number is for the whole series

  const bar = meter();
  const count = h('span', { class: 'faint' });
  const viewer = new Viewer();
  const time = h('div', { class: 'photo-name' });
  const strip = new Strip({ makeTile, fillTile: (tile, item) => fillTile(tile, race, item.id), chosen: (i) => show(i) });
  const closeUp = h('img', { alt: '' });
  const closeBox = h('div', { class: 'close-up' }, closeUp);
  const field = numberField({ save: (numbers, e) => save(numbers, e?.shiftKey || whole), label: t('check.field') });
  const ideas = h('div');
  const series = h('div', { class: 'series' });
  const saveButton = button(t('check.save'), () => field.send(), { look: 'primary wide large', keys: 'Enter' });
  const noneButton = button(t('do.noNumber'), () => save([], whole), { look: 'wide', keys: '−' });

  const el = h('div', { class: 'check' },
    h('div', { class: 'bar' },
      button(t('check.back'), close, { look: 'quiet', icon: 'left' }),
      h('div', { class: 'check-count' }, h('b', null, t('check.title')), count, bar),
      button(t('check.previous'), () => move(-1), { look: 'quiet', icon: 'left', 'data-tip': t('check.previous.tip'), 'data-keys': '←' }),
      button(t('check.next'), () => move(1), { look: 'quiet', icon: 'right', 'data-tip': t('check.next.tip'), 'data-keys': '→' })),
    h('div', { class: 'check-photo' }, viewer.el, time),
    strip.el,
    h('aside', { class: 'side right check-side' }, h('div', { class: 'side-scroll' }, closeBox,
      h('div', { class: 'side-part' }, h('h3', null, t('check.which')), field, h('p', { class: 'small faint' }, t('check.hint')), series, saveButton, noneButton),
      ideas)));
  closeUp.addEventListener('error', () => (closeBox.hidden = true));

  const photo = () => race.photo(ids[at]);

  function show(i) {
    if (i < 0) return;
    if (i >= ids.length) return finish();
    at = i;
    const p = photo();
    viewer.show({ small: picture('thumb', race.id, p.id), large: picture('view', race.id, p.id), full: picture('full', race.id, p.id) },
      p.candidates.filter((c) => c.score >= 0.1 || p.numbers.includes(c.number)).map((c) => ({ ...c, sure: p.numbers.includes(c.number) })));
    fill(time, p.name, p.time && h('span', { class: 'faint' }, exactClock(p.time)));
    fill(count, t('check.count', { n: at + 1, total: ids.length }));
    bar.set((at + 1) / ids.length);

    const best = p.candidates[0];
    const guess = !p.numbers.length && p.open && best?.score >= PREFILL ? best.number : null;
    field.set(guess ? [guess] : p.numbers);
    closeBox.hidden = !p.candidates.some((c) => c.area);
    look(0);
    fill(ideas, ideasFor(p));
    drawSeries(p);
    strip.setAt(at);
    field.focus();
    field.select();
    // The next ones are ready before they are needed.
    for (const j of [at + 1, at + 2]) if (ids[j]) new Image().src = picture('view', race.id, ids[j]);
  }

  /** The plate up close: that of suggestion `n`. */
  function look(n) {
    const p = photo();
    if (p.candidates[n]?.area) closeUp.src = picture('plate', race.id, p.id, n);
  }

  function ideasFor(p) {
    const list = suggestions(p, race, (n) => {
      field.set([...new Set([...(document.activeElement === field && field.selectionStart === 0 && field.selectionEnd === field.value.length ? [] : field.value.split(' ').filter(Boolean)), n])]);
      field.focus();
    });
    if (!list) return null;
    list.addEventListener('pointerover', (e) => {
      const n = e.target.closest('.suggestion')?.dataset.at;
      if (n) look(Number(n));
    });
    return h('div', { class: 'side-part' }, h('h3', null, t('check.ideas')), list);
  }

  /** Photos of the same moment that have no number either. */
  const others = (p) => race.series(p).filter((o) => o.id !== p.id && o.open);

  function drawSeries(p) {
    const list = others(p);
    const mark = () => {
      strip.also = new Set(whole ? list.map((o) => o.id) : []);
      strip.redraw();
    };
    if (!list.length) whole = false;
    fill(series, list.length > 0 && toggle(t('check.series', { n: list.length + 1 }), t('check.series.hint'), whole, (v) => {
      whole = v;
      mark();
      field.focus();
    }));
    mark();
  }

  async function save(numbers, all) {
    if (busy) return;
    const p = photo();
    if (!numbers.length && !p.open && !p.numbers.length) return move(1);
    busy = true;
    const list = all ? [p, ...others(p)] : [p];
    try {
      await race.change(list.map((x) => ({ id: x.id, numbers, seen: true })));
      strip.redraw();
      if (list.length > 1) toast(t('saved', { photos: photos(list.length), numbers: numbers.join(', ') || t('noNumberSeen') }), { action: [t('do.undo'), () => step(true)] });
      whole = false;
      next();
    } catch (e) {
      await trouble(e);
      show(at);
    } finally {
      busy = false;
    }
  }

  /** To the next photo that still has no number; when there is none, the end. */
  function next() {
    for (let i = at + 1; i < ids.length; i++) if (race.photo(ids[i]).open) return show(i);
    if (at + 1 < ids.length) return show(ids.length);
    finish();
  }

  function move(by) {
    if (at + by >= 0) show(at + by);
  }

  async function step(undo) {
    try {
      const changed = await race.step(undo);
      strip.redraw();
      const i = ids.indexOf(changed[0]);
      if (i >= 0) show(i);
    } catch (e) {
      trouble(e);
    }
  }

  function finish() {
    const left = ids.filter((id) => race.photo(id).open).length;
    if (left && at < ids.length - 1) return show(ids.findIndex((id) => race.photo(id).open));
    leave();
    el.remove();
    back();
    toast(left ? t('check.end.left', { n: left }) : t('check.end'), { look: left ? '' : 'good', stay: 9000 });
  }

  function close() {
    leave();
    el.remove();
    back();
  }

  const keys = (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || document.querySelector('dialog[open], .menu')) return;
    const typing = document.activeElement === field;
    const ideasList = [...ideas.querySelectorAll('.suggestion .plate')].map((x) => x.textContent);
    const act = {
      Escape: close,
      ArrowLeft: () => move(-1),
      ArrowRight: () => move(1),
      '-': () => save([], whole),
      ArrowDown: () => cycle(ideasList, 1),
      ArrowUp: () => cycle(ideasList, -1),
      PageDown: () => move(1),
      PageUp: () => move(-1),
    }[e.key];
    if (act) {
      e.preventDefault();
      act();
    } else if (!typing && /^\d$/.test(e.key)) {
      e.preventDefault();
      field.value = e.key;
      field.focus();
    }
  };

  /** The next suggestion in the field. */
  function cycle(list, by) {
    if (!list.length) return;
    const i = list.indexOf(field.value.trim());
    const n = list[(i + by + list.length + (i < 0 && by < 0 ? 1 : 0)) % list.length];
    field.set([n]);
    field.focus();
    field.select();
    const found = photo().candidates.findIndex((c) => c.number === n);
    if (found >= 0) look(found);
  }

  const TOUR = [
    ['tour.check.field', () => field],
    ['tour.check.none', () => noneButton],
    ['tour.check.ideas', () => ideas.firstChild],
  ];
  provide({
    undo: { run: () => step(true), off: () => !race.past.length },
    redo: { run: () => step(false), off: () => !race.future.length },
    noNumber: () => save([], whole),
    bigger: () => viewer.zoomTo(viewer.zoom * 1.5),
    smaller: () => viewer.zoomTo(viewer.zoom / 1.5),
    grid: close,
    help: () => startTour('check', TOUR),
  });
  document.addEventListener('keydown', keys, true);
  function leave() {
    document.removeEventListener('keydown', keys, true);
  }

  root.append(el);
  strip.setItems(ids.map((id) => ({ id })));
  show(at);
  firstTour('check', TOUR);
  return { leave };
}

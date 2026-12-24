// A short tour of a screen: what to do first, pointed out one thing at a time. It comes by
// itself the first time a screen is used, and again with F1.

import { h, fill, button } from './dom.js';
import { t } from './i18n.js';

let tour = null;

const seen = (name) => {
  try {
    return localStorage.getItem('tour.' + name) === 'seen';
  } catch {
    return true;
  }
};

export function endTour() {
  tour?.stop();
  tour = null;
}

/** Show the tour `name` when it was not seen before. `stops`: `[[text key, () => element], …]`. */
export function firstTour(name, stops) {
  if (!seen(name)) setTimeout(() => startTour(name, stops), 400);
}

export function startTour(name, stops) {
  endTour();
  try {
    localStorage.setItem('tour.' + name, 'seen');
  } catch { /* it comes again next time */ }
  const there = stops.map(([key, find]) => [key, find()]).filter(([, el]) => el?.isConnected && el.offsetWidth > 0);
  if (!there.length || document.querySelector('dialog[open]')) return;
  const ring = h('div', { class: 'coach-ring' });
  const text = h('p');
  const count = h('span', { class: 'grow' });
  const next = button(t('tour.next'), () => step(1));
  const back = button(t('tour.back'), () => step(-1), { look: 'quiet' });
  const bubble = h('div', { class: 'coach', role: 'dialog', 'aria-label': t('do.help') }, h('b'), text, h('div', { class: 'coach-foot' }, count, back, next));
  const before = document.activeElement;
  let at = 0;

  function place() {
    const el = there[at][1];
    if (!el.isConnected) return endTour();
    const r = el.getBoundingClientRect();
    const [x1, y1] = [Math.max(1, r.left - 4), Math.max(1, r.top - 4)];
    Object.assign(ring.style, { left: `${x1}px`, top: `${y1}px`, width: `${Math.min(innerWidth - 1, r.right + 4) - x1}px`, height: `${Math.min(innerHeight - 1, r.bottom + 4) - y1}px` });
    const [w, hgt, gap] = [bubble.offsetWidth, bubble.offsetHeight, 14];
    const fits = {
      right: r.right + gap + w < innerWidth, left: r.left - gap - w > 0,
      below: r.bottom + gap + hgt < innerHeight, above: r.top - gap - hgt > 0,
    };
    const big = r.width > innerWidth / 2 && r.height > innerHeight / 2;
    const side = big ? 'inside' : (r.width > innerWidth / 2 ? ['below', 'above', 'right', 'left'] : ['right', 'left', 'below', 'above']).find((s) => fits[s]) ?? 'inside';
    const mid = [r.left + r.width / 2 - w / 2, r.top + Math.min(r.height / 2, 60) - 30];
    const [x, y] = { right: [r.right + gap, mid[1]], left: [r.left - gap - w, mid[1]], below: [mid[0], r.bottom + gap], above: [mid[0], r.top - gap - hgt], inside: [mid[0], r.top + 24] }[side];
    bubble.dataset.side = side;
    bubble.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, x))}px`;
    bubble.style.top = `${Math.max(8, Math.min(innerHeight - hgt - 8, y))}px`;
  }

  function step(by) {
    at += by;
    if (at >= there.length) return endTour();
    fill(bubble.firstChild, t(there[at][0] + '.title'));
    fill(text, t(there[at][0]));
    fill(count, there.length > 1 && t('tour.count', { n: at + 1, total: there.length }));
    fill(next, at === there.length - 1 ? t('tour.end') : t('tour.next'));
    back.hidden = at === 0;
    place();
    next.focus({ preventScroll: true });
  }

  const keys = (e) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    endTour();
  };
  const away = (e) => !bubble.contains(e.target) && endTour();
  document.body.append(ring, bubble);
  window.addEventListener('resize', place);
  document.addEventListener('keydown', keys, true);
  document.addEventListener('pointerdown', away, true);
  tour = {
    stop() {
      ring.remove();
      bubble.remove();
      window.removeEventListener('resize', place);
      document.removeEventListener('keydown', keys, true);
      document.removeEventListener('pointerdown', away, true);
      if (before?.isConnected) before.focus({ preventScroll: true });
    },
  };
  step(0);
}

// A small photo with its numbers, in the grid and in the strips.

import { picture } from './backend.js';
import { h, fill, plate } from './dom.js';
import { icon } from './icons.js';
import { t, exactClock } from './i18n.js';

export function makeTile() {
  const img = h('img', { alt: '', decoding: 'async' });
  img.addEventListener('error', () => img.classList.add('missing'));
  img.addEventListener('load', () => img.classList.remove('missing'));
  return h('div', { class: 'tile', role: 'option' }, h('div', { class: 'tile-photo' }, img), h('div', { class: 'tile-text' }));
}

/** At most three plates, and how many more there are. */
export const plates = (numbers) => h('span', { class: 'plates' }, numbers.slice(0, 3).map((n) => plate(n)), numbers.length > 3 && h('span', { class: 'faint' }, `+${numbers.length - 3}`));

/** From this probability on a guess is worth showing. */
const GUESS = 0.35;

export function fillTile(tile, race, id) {
  const photo = race.photo(id);
  const best = photo.candidates[0];
  const img = tile.firstChild.firstChild;
  const src = picture('thumb', race.id, photo.id);
  if (img.dataset.src !== src) {
    img.dataset.src = src;
    img.src = src;
  }
  tile.setAttribute('aria-label', `${photo.name}: ${photo.numbers.join(', ') || t(photo.open ? 'noNumberYet' : 'noNumberSeen')}`);
  fill(tile.lastChild,
    photo.numbers.length ? plates(photo.numbers)
      : photo.open ? h('span', { class: 'open-sign' }, icon('question'), best && (best.score >= GUESS || race.isClearUnlisted(best)) ? plate(best.number, 'maybe') : h('span', { class: 'cut' }, t(photo.error ? 'damaged' : 'noNumberYet')))
        : h('span', { class: 'cut faint' }, t('noNumberSeen')),
    photo.time && h('span', { class: 'tile-time faint' }, exactClock(photo.time)));
}

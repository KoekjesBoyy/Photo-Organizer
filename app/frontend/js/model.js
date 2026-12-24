// A race on the screen: its photos, who is on them, and what was changed by hand.

import { ask } from './backend.js';
import { byNumber } from './numbers.js';
import { emit } from './store.js';

/** Photos taken within this many milliseconds of a photo are of the same moment. */
const SERIES = 2000;
/** Numbers of photos this close in time are worth suggesting. */
const NEAR = 10_000;

export class Race {
  constructor({ race, photos, failed }) {
    this.info = race;
    this.id = race.run_id;
    this.photos = photos;
    this.failed = failed;
    this.place = new Map(photos.map((p, i) => [p.id, i]));
    for (const p of photos) p.ms = p.time ? Date.parse(p.time + 'Z') : null;
    this.past = [];
    this.future = [];
    this.count();
  }

  photo(id) {
    return this.photos[this.place.get(id)];
  }

  count() {
    const c = { all: this.photos.length, open: 0, none: 0, multi: 0, manual: 0 };
    const riders = new Map();
    for (const p of this.photos) {
      if (p.open) c.open++;
      else if (!p.numbers.length) c.none++;
      if (p.numbers.length > 1) c.multi++;
      if (p.by === 'manual') c.manual++;
      for (const n of p.numbers) riders.set(n, (riders.get(n) ?? 0) + 1);
    }
    this.counts = c;
    this.riders = riders;
    this.numbers = [...riders.keys()].sort(byNumber);
  }

  /** The photos of `all`, `open`, `none`, `multi`, `manual` or a rider (`#18`). */
  list(what) {
    if (what[0] === '#') return this.photos.filter((p) => p.numbers.includes(what.slice(1)));
    const test = { open: (p) => p.open, none: (p) => !p.open && !p.numbers.length, multi: (p) => p.numbers.length > 1, manual: (p) => p.by === 'manual' }[what];
    return test ? this.photos.filter(test) : this.photos;
  }

  /** The photos of the same moment, this one included. */
  series(photo) {
    if (photo.ms == null) return [photo];
    let a = this.place.get(photo.id);
    let b = a;
    const near = (i) => this.photos[i]?.ms != null && Math.abs(this.photos[i].ms - photo.ms) <= SERIES;
    while (near(a - 1)) a--;
    while (near(b + 1)) b++;
    return this.photos.slice(a, b + 1);
  }

  /** Riders on the photos just before and after: `[{ number, ms }]`, the nearest first. */
  around(photo, most = 4) {
    if (photo.ms == null) return [];
    const at = this.place.get(photo.id);
    const found = new Map();
    for (const step of [-1, 1]) {
      for (let i = at + step, seen = 0; this.photos[i]?.ms != null && Math.abs(this.photos[i].ms - photo.ms) <= NEAR && seen < 40; i += step, seen++) {
        const ms = this.photos[i].ms - photo.ms;
        for (const n of this.photos[i].numbers) if (!found.has(n) || Math.abs(ms) < Math.abs(found.get(n))) found.set(n, ms);
      }
    }
    return [...found].map(([number, ms]) => ({ number, ms })).sort((a, b) => Math.abs(a.ms) - Math.abs(b.ms)).slice(0, most);
  }

  /**
   * Give photos other numbers. `changes`: `[{ id, numbers, seen }]`. What worked stays when
   * something goes wrong halfway, and is what undo takes back.
   */
  async change(changes, progress) {
    const undo = [];
    try {
      for (const [i, c] of changes.entries()) {
        const p = this.photo(c.id);
        const before = { id: c.id, numbers: p.numbers, seen: !p.open };
        await this.apply(c);
        undo.push([before, c]);
        progress?.(i + 1, changes.length);
      }
    } finally {
      if (undo.length) {
        this.past.push(undo);
        this.future = [];
      }
      this.count();
      emit('race');
    }
    return undo.length;
  }

  async apply({ id, numbers, seen }) {
    const { photo, race } = await ask('set_numbers', { run_id: this.id, id, numbers, seen });
    photo.ms = this.photo(id).ms;
    this.photos[this.place.get(id)] = photo;
    this.info = race;
  }

  /** Take the last change back, or do it again. Gives the photos it was about. */
  async step(back) {
    const [from, to] = back ? [this.past, this.future] : [this.future, this.past];
    const set = from.pop();
    if (!set) return [];
    try {
      for (const [before, after] of back ? [...set].reverse() : set) await this.apply(back ? before : after);
      to.push(set);
    } finally {
      this.count();
      emit('race');
    }
    return set.map(([c]) => c.id);
  }
}

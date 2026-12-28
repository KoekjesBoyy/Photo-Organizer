// A race on the screen: its photos, who is on them, and what was changed by hand.

import { ask } from './backend.js';
import { byNumber } from './numbers.js';
import { emit } from './store.js';

/** Photos taken within this many milliseconds of a photo are of the same moment. */
const SERIES = 2000;
/** Numbers of photos this close in time are worth suggesting. */
const NEAR = 10_000;
/** From this probability on a guess is shown: on its photo and under it. */
export const GUESS = 0.6;

export class Race {
  constructor({ race, photos, failed, unlisted_from }) {
    this.info = race;
    this.id = race.run_id;
    this.photos = photos;
    this.failed = failed;
    this.unlistedFrom = unlisted_from;
    this.startList = new Set(race.config.start_list);
    this.place = new Map(photos.map((p, i) => [p.id, i]));
    for (const p of photos) p.ms = p.time ? Date.parse(p.time + 'Z') : null;
    this.past = [];
    this.future = [];
    this.turn = Promise.resolve();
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

  /** There is a start list, and this number is not on it. */
  isUnlisted(number) {
    return this.startList.size > 0 && !this.startList.has(number);
  }

  /** Easy to read, but not on the start list. */
  isClearUnlisted({ number, score }) {
    return score >= this.unlistedFrom && this.isUnlisted(number);
  }

  /** The numbers worth pointing out in a photo: those it has, and guesses that are more often right than wrong. */
  marks(photo) {
    const worth = (c) => c.score >= GUESS || this.isClearUnlisted(c);
    return photo.candidates.map((c) => ({ ...c, sure: photo.numbers.includes(c.number) })).filter((c) => c.sure || worth(c));
  }

  /**
   * Numbers that would have been good enough without the start list, on more than one photo:
   * `[{ number, photos }]`, most photos first.
   */
  unlisted() {
    const found = new Map();
    for (const p of this.startList.size ? this.photos : []) {
      if (p.by === 'manual') continue;
      for (const c of p.candidates) {
        const { number } = c;
        if (!this.isClearUnlisted(c) || p.numbers.includes(number)) continue;
        if (found.has(number)) found.get(number).push(p);
        else found.set(number, [p]);
      }
    }
    return [...found].map(([number, photos]) => ({ number, photos })).filter((f) => f.photos.length > 1).sort((a, b) => b.photos.length - a.photos.length || byNumber(a.number, b.number));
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

  /** One thing after the other: undo while a long change is busy takes that change back. */
  inTurn(f) {
    const run = this.turn.then(f);
    this.turn = run.catch(() => {});
    return run;
  }

  /**
   * Give photos other numbers. `changes`: `[{ id, numbers, seen }]`. What worked stays when
   * something goes wrong halfway, and is what undo takes back.
   */
  change(changes, progress) {
    return this.inTurn(() => this.make(changes, progress));
  }

  async make(changes, progress) {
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
  step(back, progress) {
    return this.inTurn(() => this.redo(back, progress));
  }

  async redo(back, progress) {
    const [from, to] = back ? [this.past, this.future] : [this.future, this.past];
    const set = from.pop();
    if (!set) return [];
    const order = back ? [...set].reverse() : set;
    let done = 0;
    try {
      for (const [before, after] of order) {
        await this.apply(back ? before : after);
        progress?.(++done, set.length);
      }
    } finally {
      // When it stopped halfway, the rest can be tried again.
      for (const [list, part] of [[to, order.slice(0, done)], [from, order.slice(done)]]) if (part.length) list.push(back ? part.reverse() : part);
      this.count();
      emit('race');
    }
    return set.map(([c]) => c.id);
  }
}

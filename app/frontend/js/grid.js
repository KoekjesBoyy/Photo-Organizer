// A grid for thousands of photos: only what is on the screen exists. Choosing works like in
// Explorer, Finder and Lightroom: click, Shift+click, Ctrl+click, arrows.

import { h, isMac } from './dom.js';

const GAP = 6;
const EDGE = 10;

export class Grid {
  /**
   * `fillTile(tile, item)` draws an item, `items` have an `id`. `chosen()` is called when the
   * choice changes, `opened(item)` on a double click, `menu(e)` on a right click.
   */
  constructor({ label, size, makeTile, fillTile, caption, chosen, opened, menu }) {
    Object.assign(this, { makeTile, fillTile, caption, chosen, opened });
    this.items = [];
    this.at = -1; // the photo with the frame
    this.from = -1; // where Shift+click starts
    this.picked = new Set();
    this.size = size;
    this.tiles = new Map(); // index -> tile
    this.spare = [];
    this.sheet = h('div', { class: 'grid-sheet' });
    this.el = h('div', { class: 'grid', tabindex: 0, role: 'listbox', 'aria-multiselectable': 'true', 'aria-label': label }, this.sheet);
    this.el.addEventListener('scroll', () => this.show(), { passive: true });
    this.el.addEventListener('keydown', (e) => this.key(e));
    this.el.addEventListener('pointerdown', (e) => this.point(e));
    this.el.addEventListener('dblclick', (e) => this.tileAt(e) !== null && this.opened(this.items[this.at]));
    this.el.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      const i = this.tileAt(e);
      if (i === null) return;
      if (!this.picked.has(this.items[i].id)) this.choose(i);
      menu(e);
    });
    new ResizeObserver(() => this.layout()).observe(this.el);
  }

  /** Other items; what was chosen and is still there stays chosen. */
  setItems(items) {
    const current = this.items[this.at]?.id;
    const at = this.at;
    this.items = items;
    const there = new Set(items.map((i) => i.id));
    this.picked = new Set([...this.picked].filter((id) => there.has(id)));
    this.at = current ? items.findIndex((i) => i.id === current) : -1;
    if (this.at < 0 && current && items.length) {
      // It moved to another folder: go on with what is in its place now.
      this.at = Math.min(at, items.length - 1);
      if (!this.picked.size) this.picked.add(items[this.at].id);
    }
    this.from = this.at;
    this.layout();
    this.redraw();
  }

  /** Draw what is on the screen again. */
  redraw() {
    for (const [i, tile] of this.tiles) this.fill(tile, i);
  }

  setSize(size) {
    const middle = this.el.scrollTop + this.el.clientHeight / 2;
    const row = this.row ? middle / this.row : 0;
    const item = row * (this.columns || 1);
    this.size = size;
    this.layout();
    this.el.scrollTop = (item / this.columns) * this.row - this.el.clientHeight / 2;
  }

  layout() {
    const width = this.el.clientWidth - 2 * EDGE;
    if (width <= 0) return;
    this.columns = Math.max(1, Math.floor((width + GAP) / (this.size + GAP)));
    this.tile = Math.floor((width - GAP * (this.columns - 1)) / this.columns);
    this.high = Math.round(this.tile * 0.7) + this.caption();
    this.row = this.high + GAP;
    this.sheet.classList.toggle('narrow', this.tile < 7.5 * this.caption());
    this.sheet.style.height = `${Math.ceil(this.items.length / this.columns) * this.row + 2 * EDGE - GAP}px`;
    this.sheet.style.setProperty('--tile', `${this.tile}px`);
    this.sheet.style.setProperty('--high', `${this.high}px`);
    for (const [i, tile] of this.tiles) this.place(tile, i);
    this.show();
  }

  place(tile, i) {
    tile.style.transform = `translate(${EDGE + (i % this.columns) * (this.tile + GAP)}px, ${EDGE + Math.floor(i / this.columns) * this.row}px)`;
  }

  show() {
    if (!this.columns) return;
    const top = this.el.scrollTop - EDGE;
    const first = Math.max(0, (Math.floor(top / this.row) - 1) * this.columns);
    const last = Math.min(this.items.length, (Math.ceil((top + this.el.clientHeight) / this.row) + 1) * this.columns);
    for (const [i, tile] of this.tiles) {
      if (i < first || i >= last) {
        this.tiles.delete(i);
        tile.hidden = true;
        this.spare.push(tile);
      }
    }
    for (let i = first; i < last; i++) {
      if (this.tiles.has(i)) continue;
      let tile = this.spare.pop();
      if (!tile) {
        tile = this.makeTile();
        this.sheet.append(tile);
      }
      tile.hidden = false;
      this.tiles.set(i, tile);
      this.place(tile, i);
      this.fill(tile, i);
    }
  }

  fill(tile, i) {
    const item = this.items[i];
    if (!item) return;
    tile.id = `tile-${i}`;
    tile.dataset.at = i;
    this.fillTile(tile, item);
    this.mark(tile, i);
  }

  mark(tile, i) {
    tile.classList.toggle('picked', this.picked.has(this.items[i].id));
    tile.classList.toggle('current', i === this.at);
    tile.setAttribute('aria-selected', String(this.picked.has(this.items[i].id)));
  }

  marks() {
    for (const [i, tile] of this.tiles) this.mark(tile, i);
    this.el.setAttribute('aria-activedescendant', this.at >= 0 ? `tile-${this.at}` : '');
    this.chosen();
  }

  tileAt(e) {
    const tile = e.target.closest('.tile');
    return tile ? Number(tile.dataset.at) : null;
  }

  point(e) {
    if (e.button !== 0) return;
    const i = this.tileAt(e);
    if (i === null) return e.offsetX < this.el.clientWidth && this.clear();
    if (e.shiftKey) this.reach(i);
    else if (isMac ? e.metaKey : e.ctrlKey) this.flip(i);
    else this.choose(i);
  }

  choose(i, tell = true) {
    if (!this.items[i]) return;
    this.at = this.from = i;
    this.picked = new Set([this.items[i].id]);
    this.reveal(i);
    if (tell) this.marks();
  }

  flip(i) {
    const { id } = this.items[i];
    if (this.picked.has(id)) this.picked.delete(id);
    else this.picked.add(id);
    this.at = this.from = i;
    this.marks();
  }

  reach(i) {
    const from = this.from < 0 ? i : this.from;
    this.picked = new Set(this.items.slice(Math.min(from, i), Math.max(from, i) + 1).map((x) => x.id));
    this.at = i;
    this.from = from;
    this.reveal(i);
    this.marks();
  }

  all() {
    this.picked = new Set(this.items.map((i) => i.id));
    if (this.at < 0 && this.items.length) this.at = this.from = 0;
    this.marks();
  }

  clear() {
    this.picked.clear();
    this.marks();
  }

  selection() {
    return this.items.filter((i) => this.picked.has(i.id));
  }

  /** Scroll so that item `i` is on the screen. */
  reveal(i) {
    if (!this.row) return;
    const top = EDGE + Math.floor(i / this.columns) * this.row;
    const el = this.el;
    if (top < el.scrollTop + EDGE) el.scrollTop = top - EDGE;
    else if (top + this.high > el.scrollTop + el.clientHeight - EDGE) el.scrollTop = top + this.high - el.clientHeight + EDGE;
  }

  key(e) {
    if (e.altKey || e.metaKey || e.ctrlKey) return;
    const page = Math.max(1, Math.floor(this.el.clientHeight / this.row)) * this.columns;
    const by = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: this.columns, ArrowUp: -this.columns, PageDown: page, PageUp: -page, Home: -Infinity, End: Infinity }[e.key];
    if (by === undefined || !this.items.length) return;
    e.preventDefault();
    let i = this.at < 0 ? 0 : this.at + by;
    if (Math.abs(by) === this.columns && (i < 0 || i >= this.items.length)) i = by > 0 && Math.floor(this.at / this.columns) < Math.floor((this.items.length - 1) / this.columns) ? this.items.length - 1 : this.at;
    i = Math.max(0, Math.min(this.items.length - 1, i));
    if (e.shiftKey) this.reach(i);
    else this.choose(i);
  }
}

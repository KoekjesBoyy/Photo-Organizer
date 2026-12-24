// A row of small photos under a large one. Only what is on the screen exists.

import { h } from './dom.js';

export class Strip {
  constructor({ makeTile, fillTile, chosen, width = 112 }) {
    Object.assign(this, { makeTile, fillTile, chosen });
    this.wide = width;
    this.items = [];
    this.at = -1;
    this.also = new Set(); // ids that are marked with the current one
    this.tiles = new Map();
    this.sheet = h('div', { class: 'strip-sheet' });
    this.el = h('div', { class: 'strip' }, this.sheet);
    this.el.addEventListener('scroll', () => this.show(), { passive: true });
    this.el.addEventListener('wheel', (e) => {
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) this.el.scrollLeft += e.deltaY;
    }, { passive: true });
    this.el.addEventListener('click', (e) => {
      const tile = e.target.closest('.tile');
      if (tile) this.chosen(Number(tile.dataset.at));
    });
    new ResizeObserver(() => this.show()).observe(this.el);
  }

  setItems(items) {
    this.items = items;
    for (const tile of this.tiles.values()) tile.remove();
    this.tiles.clear();
    this.sheet.style.width = `${items.length * this.wide}px`;
    this.show();
  }

  setAt(i) {
    this.at = i;
    // The current one in the middle, with what comes next to the right of it.
    this.el.scrollLeft = (i + 0.5) * this.wide - this.el.clientWidth / 2;
    this.show();
    this.redraw();
  }

  redraw() {
    for (const [i, tile] of this.tiles) this.fill(tile, i);
  }

  fill(tile, i) {
    this.fillTile(tile, this.items[i], i);
    tile.classList.toggle('current', i === this.at);
    tile.classList.toggle('also', this.also.has(this.items[i].id));
  }

  show() {
    const first = Math.max(0, Math.floor(this.el.scrollLeft / this.wide) - 2);
    const last = Math.min(this.items.length, Math.ceil((this.el.scrollLeft + this.el.clientWidth) / this.wide) + 2);
    for (const [i, tile] of this.tiles) {
      if (i < first || i >= last) {
        tile.remove();
        this.tiles.delete(i);
      }
    }
    for (let i = first; i < last; i++) {
      if (this.tiles.has(i)) continue;
      const tile = this.makeTile();
      tile.dataset.at = i;
      tile.style.left = `${i * this.wide}px`;
      this.tiles.set(i, tile);
      this.fill(tile, i);
      this.sheet.append(tile);
    }
  }
}

// One photo, as large as it fits. A click or the wheel zooms in, dragging moves it, and the
// places where numbers were read can be marked.

import { h, fill, plate } from './dom.js';

const MOST = 8; // times the size at which it fits

export class Viewer {
  constructor({ zoomed } = {}) {
    this.small = h('img', { alt: '', class: 'small-one' });
    this.large = h('img', { alt: '' });
    this.marks = h('div', { class: 'spots' });
    this.sheet = h('div', { class: 'viewer-sheet' }, this.small, this.large, this.marks);
    this.el = h('div', { class: 'viewer', tabindex: 0 }, this.sheet);
    this.zoomed = zoomed;
    this.shape = 1.5;
    this.zoom = 1;
    this.pan = [0, 0];
    this.sources = null;
    new ResizeObserver(() => this.layout()).observe(this.el);
    this.small.addEventListener('load', () => this.setShape(this.small));
    this.large.addEventListener('load', () => {
      this.setShape(this.large);
      this.large.hidden = false;
      this.small.hidden = true;
    });
    this.el.addEventListener('wheel', (e) => {
      e.preventDefault();
      this.zoomTo(this.zoom * Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0025)), e);
    }, { passive: false });
    this.el.addEventListener('pointerdown', (e) => this.grab(e));
  }

  /** `{ small, large, full }` are addresses; the same photo again only changes the marks. */
  show(sources, marks = []) {
    if (this.sources?.large !== sources.large) {
      this.sources = sources;
      this.full = false;
      this.zoom = 1;
      this.pan = [0, 0];
      this.large.hidden = true;
      this.small.hidden = !sources.small;
      if (sources.small) this.small.src = sources.small;
      this.large.src = sources.large;
      this.el.classList.remove('zoomed');
      this.layout();
    }
    fill(this.marks, marks.filter((m) => m.area).map((m) => h('div', { class: `spot ${m.sure ? 'sure' : ''}`, vars: { left: pct(m.area[0]), top: pct(m.area[1]), width: pct(m.area[2]), height: pct(m.area[3]) } }, plate(m.number, m.sure ? '' : 'maybe'))));
  }

  setShape(img) {
    if (!img.naturalWidth) return;
    this.shape = img.naturalWidth / img.naturalHeight;
    this.layout();
  }

  layout() {
    const [w, hgt] = [this.el.clientWidth, this.el.clientHeight];
    if (!w || !hgt) return;
    this.fit = Math.min(w, hgt * this.shape);
    const width = this.fit * this.zoom;
    const height = width / this.shape;
    const limit = (size, room) => Math.max(0, (size - room) / 2);
    this.pan = [Math.max(-limit(width, w), Math.min(limit(width, w), this.pan[0])), Math.max(-limit(height, hgt), Math.min(limit(height, hgt), this.pan[1]))];
    Object.assign(this.sheet.style, { width: `${width}px`, height: `${height}px`, left: `${(w - width) / 2 + this.pan[0]}px`, top: `${(hgt - height) / 2 + this.pan[1]}px` });
  }

  /** Zoom to `z` times fitting; what is under the pointer stays there. */
  zoomTo(z, e) {
    const to = Math.max(1, Math.min(MOST, z));
    const box = this.el.getBoundingClientRect();
    const p = e ? [e.clientX - box.left - box.width / 2, e.clientY - box.top - box.height / 2] : [0, 0];
    this.pan = this.pan.map((v, i) => p[i] - ((p[i] - v) * to) / this.zoom);
    this.zoom = to;
    if (to > 1.4 && !this.full && this.sources?.full) {
      // More detail than the picture that fills the window has.
      this.full = true;
      const img = new Image();
      const { full } = this.sources;
      img.onload = () => {
        if (this.sources?.full === full) this.large.src = full;
      };
      img.src = full;
    }
    this.el.classList.toggle('zoomed', to > 1);
    this.layout();
    this.zoomed?.(to);
  }

  grab(e) {
    if (e.button !== 0) return;
    const start = [e.clientX, e.clientY];
    const pan = [...this.pan];
    let moved = false;
    this.el.setPointerCapture(e.pointerId);
    const move = (m) => {
      if (Math.hypot(m.clientX - start[0], m.clientY - start[1]) > 4) moved = true;
      if (!moved || this.zoom === 1) return;
      this.el.classList.add('grabbed');
      this.pan = [pan[0] + m.clientX - start[0], pan[1] + m.clientY - start[1]];
      this.layout();
    };
    const up = (u) => {
      this.el.removeEventListener('pointermove', move);
      this.el.classList.remove('grabbed');
      if (!moved && u.type === 'pointerup') this.zoomTo(this.zoom > 1 ? 1 : 3, u);
    };
    this.el.addEventListener('pointermove', move);
    this.el.addEventListener('pointerup', up, { once: true });
    this.el.addEventListener('pointercancel', up, { once: true });
  }
}

const pct = (v) => `${100 * v}%`;

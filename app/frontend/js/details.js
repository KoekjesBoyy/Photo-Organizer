// The panel about the chosen photos: their numbers, up close, and what else is known.

import { ask, picture } from './backend.js';
import { h, fill, button, plate, place, folderName } from './dom.js';
import { icon } from './icons.js';
import { t, num, photos, exactClock, day } from './i18n.js';
import { trouble } from './widgets.js';
import { readNumbers } from './numbers.js';

/** A field for one or more numbers that looks like the plate they are read from. */
export function numberField({ save, label = t('details.numbers'), placeholder = '' }) {
  const input = h('input', {
    class: 'plate-field', type: 'text', inputmode: 'numeric', autocomplete: 'off', spellcheck: 'false', maxlength: 60, 'aria-label': label, placeholder,
    oninput: () => {
      input.classList.toggle('wrong', readNumbers(input.value).wrong.length > 0);
      resize();
    },
    onkeydown: (e) => {
      if (e.key !== 'Enter' || e.isComposing) return;
      e.preventDefault();
      e.stopPropagation();
      send(e);
    },
  });
  const resize = () => input.style.setProperty('--letters', Math.max(4, input.value.length));
  function send(e) {
    const { numbers, wrong } = readNumbers(input.value);
    input.classList.toggle('wrong', wrong.length > 0);
    if (wrong.length) return input.select();
    save(numbers, e);
  }
  input.set = (numbers) => {
    input.value = numbers.join(' ');
    input.classList.remove('wrong');
    resize();
  };
  input.send = send;
  resize();
  return input;
}

/** How sure, in a word. */
export const sureness = (p) => t(p >= 0.7 ? 'sure.likely' : p >= 0.35 ? 'sure.maybe' : 'sure.guess');

/** Numbers to choose from, each with a reason. */
export function suggestions(photo, race, pick, { skip = [] } = {}) {
  const marked = race.marks(photo).map((c) => c.number);
  const read = photo.candidates.filter((c) => !skip.includes(c.number)).filter((c, i) => i < 4 || marked.includes(c.number)).map((c) => ({ number: c.number, why: !race.isUnlisted(c.number) ? sureness(c.score) : t(race.riders.has(c.number) ? 'sure.rider' : 'sure.unlisted'), at: photo.candidates.indexOf(c) }));
  const near = race.around(photo).filter((n) => !skip.includes(n.number) && !read.some((r) => r.number === n.number))
    .map((n) => ({ number: n.number, why: t(n.ms < 0 ? 'near.before' : 'near.after', { n: Math.max(1, Math.round(Math.abs(n.ms) / 1000)) }) }));
  const list = [...read, ...near];
  const el = h('div', { class: 'suggestions' }, list.map((s) => h('button', { type: 'button', class: 'suggestion', onclick: () => pick(s.number), data: { at: s.at ?? '' } }, plate(s.number), h('span', { class: 'cut faint' }, s.why))));
  return list.length ? el : null;
}

export class Details {
  /** `save(photos, numbers)` puts photos in the folders of these numbers. */
  constructor({ race, save, noNumber }) {
    Object.assign(this, { race, save, noNumber });
    this.close = h('img', { alt: '' });
    this.closeUp = h('div', { class: 'close-up' }, this.close);
    this.field = numberField({ save: (numbers) => this.photos.length && this.save(this.photos, numbers) });
    this.body = h('div', { class: 'side-scroll' });
    this.el = h('aside', { class: 'side right details' }, this.body);
    this.photos = [];
    this.close.addEventListener('error', () => (this.closeUp.hidden = true));
  }

  show(list) {
    const same = list.length === this.photos.length && list.every((p, i) => p === this.photos[i]);
    this.photos = list;
    if (same && this.body.childElementCount) return;
    if (!list.length) return this.overview();
    const [photo] = list;
    const one = list.length === 1;
    const shared = photo.numbers.filter((n) => list.every((p) => p.numbers.includes(n)));
    const equal = list.every((p) => p.numbers.length === shared.length);
    this.field.set(equal ? shared : []);
    this.field.placeholder = !equal ? '···' : list.some((p) => p.open) ? '?' : '';
    clearTimeout(this.timer);
    this.closeUp.hidden = !one || !photo.candidates.some((c) => c.area);
    if (!this.closeUp.hidden) {
      this.close.removeAttribute('src');
      const at = Math.max(0, photo.candidates.findIndex((c) => c.area && (!photo.numbers.length || photo.numbers.includes(c.number))));
      // Not for every photo that is only passed by.
      this.timer = setTimeout(() => this.look(photo, at), 180);
    }
    fill(this.body,
      this.closeUp,
      h('div', { class: 'side-part' },
        h('h3', null, one ? t('details.numbers') : t('details.several', { photos: photos(list.length) })),
        this.field,
        one ? this.origin(photo) : null,
        h('p', { class: 'small faint' }, t(!one ? 'details.hint.several' : photo.open ? 'details.hint.open' : 'details.hint')),
        one && suggestions(photo, this.race, (n) => this.save(list, [...photo.numbers, n]), { skip: photo.numbers }),
        list.some((p) => p.open || p.numbers.length) && button(t('do.noNumber'), () => this.noNumber(list), { look: 'wide quiet line', icon: 'noNumber' })),
      one && h('div', { class: 'side-part' }, h('h3', null, t('details.photo')), h('dl', { class: 'facts' },
        h('dt', null, t('details.name')), h('dd', { class: 'cut selectable', 'data-tip': photo.name }, photo.name),
        photo.time && [h('dt', null, t('details.time')), h('dd', null, `${exactClock(photo.time)}`, h('small', { class: 'faint' }, day(photo.time)))],
        photo.error && [h('dt', null, t('details.error')), h('dd', { class: 'problem' }, t('details.damaged'))]),
      button(t('do.reveal'), () => ask('show_photo', { run_id: this.race.id, id: photo.id }).catch(trouble), { look: 'wide', icon: 'outside' })));
  }

  look(photo, at) {
    if (photo.candidates[at]?.area) this.close.src = picture('plate', this.race.id, photo.id, at);
  }

  origin(photo) {
    const text = photo.open ? (photo.error ? null : t(photo.candidates.length ? 'by.unsure' : 'by.nobody')) : t({ ocr: 'by.reader', burst: 'by.series', manual: photo.numbers.length ? 'by.hand' : 'by.hand.none', unknown: 'by.nobody' }[photo.by]);
    return text && h('p', { class: 'origin small muted' }, icon({ ocr: 'number', burst: 'clock', manual: 'hand' }[photo.by] ?? 'question'), text);
  }

  /** Nothing chosen: about the race. */
  overview() {
    const { info, counts, numbers } = this.race;
    const row = (k, v) => [h('dt', null, k), h('dd', null, v)];
    const folder = (label, path, which) => h('div', { class: 'stack' }, h('span', { class: 'small muted' }, label),
      h('div', { class: 'folder-name', 'data-tip': path }, h('b', { class: 'cut' }, folderName(path)), h('small', { class: 'cut faint' }, place(path, { parent: true }))),
      button(t('do.openFolder'), () => ask('open_folder', { run_id: info.run_id, which }).catch(trouble), { look: 'quiet line', icon: 'open' }));
    fill(this.body, h('div', { class: 'side-part' }, h('h3', null, info.name),
      h('dl', { class: 'counts' }, row(t('overview.photos'), num(counts.all)), row(t('overview.riders'), num(numbers.length)), row(t('overview.sorted'), num(counts.all - counts.open - counts.none)), row(t('overview.open'), num(counts.open)))),
    h('div', { class: 'side-part' }, folder(t('overview.to'), info.output, 'race'), folder(t('overview.from'), info.source, 'source')),
    h('div', { class: 'side-part' }, h('p', { class: 'hint' }, icon('info'), t('overview.hint'))));
  }

  /** Start typing a number for the chosen photos. */
  type(first) {
    if (!this.photos.length) return;
    this.field.focus();
    if (first !== undefined) {
      this.field.value = first;
      this.field.dispatchEvent(new Event('input'));
    } else this.field.select();
  }
}

// Riders who are not on the start list but whose numbers were read well: late entries, or a
// list that is not complete. A person who sees the plates knows who took part.

import { picture } from '../backend.js';
import { h, button, plate } from '../dom.js';
import { t, photos } from '../i18n.js';
import { showDialog } from '../widgets.js';

/** Up to `most` photos of different moments, the clearest first. */
function clearest(list, number, most = 4) {
  const score = (p) => p.candidates.find((c) => c.number === number).score;
  const out = [];
  for (const p of [...list].sort((a, b) => score(b) - score(a))) {
    if (out.length < most && !out.some((o) => o.ms != null && Math.abs(o.ms - p.ms) < 2000)) out.push(p);
  }
  return out;
}

/** Ask who took part. Gives the numbers, or null when that was put off. */
export function unlistedDialog(race) {
  return new Promise((resolve) => {
    const list = race.unlisted();
    const chosen = new Set();
    let answer = null;
    const boxes = list.map(({ number }) => h('input', { type: 'checkbox', onchange: (e) => {
      if (e.currentTarget.checked) chosen.add(number);
      else chosen.delete(number);
      count();
    } }));
    const all = h('input', { type: 'checkbox', onchange: () => {
      boxes.forEach((b, i) => {
        b.checked = all.checked;
        if (all.checked) chosen.add(list[i].number);
        else chosen.delete(list[i].number);
      });
      count();
    } });
    const add = button('', () => {
      answer = [...chosen];
      el.close();
    }, { look: 'primary' });
    const count = () => {
      add.textContent = chosen.size ? t('unlisted.yes', { n: chosen.size }) : t('unlisted.add');
      add.disabled = !chosen.size;
      all.checked = chosen.size === list.length;
      all.indeterminate = chosen.size > 0 && !all.checked;
    };
    const row = ({ number, photos: found }, i) => h('li', null, h('label', null, boxes[i], plate(number),
      h('span', { class: 'plate-pictures' }, clearest(found, number).map((p) => h('img', {
        src: picture('plate', race.id, p.id, p.candidates.findIndex((c) => c.number === number)), alt: '', loading: 'lazy', onerror: (e) => e.currentTarget.remove(),
      }))),
      h('span', { class: 'n' }, photos(found.length))));
    const el = h('dialog', { class: 'unlisted', 'aria-label': t('unlisted.title') },
      h('div', { class: 'dialog-body' }, h('h2', null, t('unlisted.title')), h('p', { class: 'muted' }, t('unlisted.text')),
        h('label', { class: 'unlisted-all' }, all, h('span', { class: 'grow' }, t('unlisted.all')), h('span', { class: 'faint' }, t('unlisted.count', { n: list.length }))),
        h('ul', null, list.map(row))),
      h('div', { class: 'dialog-foot' }, button(t('unlisted.skip'), () => el.close()), add));
    el.addEventListener('close', () => {
      el.remove();
      resolve(answer);
    });
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && e.target.tagName === 'INPUT') {
        e.preventDefault();
        add.click();
      }
      e.stopPropagation();
    });
    count();
    showDialog(el);
    boxes[0]?.focus();
  });
}

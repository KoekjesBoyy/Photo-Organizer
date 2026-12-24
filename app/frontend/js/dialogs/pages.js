// A dialog with subjects on the left, like the options of Office.

import { h, fill, button } from '../dom.js';
import { icon } from '../icons.js';
import { t } from '../i18n.js';
import { showDialog } from '../widgets.js';

/** `pages`: `[[name, icon, text, () => content], …]`. Gives a function that closes it. */
export function pagesDialog(title, pages, first = pages[0][0]) {
  const content = h('div', { class: 'pages-content selectable-text' });
  const names = pages.map(([name, sign, text, make]) => h('button', { type: 'button', class: 'side-link', onclick: () => show(name) }, icon(sign), text));
  const el = h('dialog', { class: 'pages', 'aria-label': title },
    h('div', { class: 'pages-frame' }, h('nav', null, h('h2', null, title), names), content),
    h('div', { class: 'dialog-foot' }, button(t('close'), () => el.close(), { look: 'primary' })));
  let current = first;
  function show(name) {
    current = name;
    pages.forEach(([n], i) => names[i].setAttribute('aria-current', String(n === name)));
    fill(content, pages.find(([n]) => n === name)[3]());
    content.scrollTop = 0;
  }
  show(first);
  el.addEventListener('close', () => el.remove());
  el.addEventListener('keydown', (e) => e.stopPropagation());
  showDialog(el);
  el.querySelector('.dialog-foot .btn').focus();
  return { close: () => el.close(), page: () => current };
}

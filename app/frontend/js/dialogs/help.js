// Explanation, shortcuts, and about the app.

import { h, keyText } from '../dom.js';
import { t, list } from '../i18n.js';
import { store } from '../store.js';
import { KEYS } from '../commands.js';
import { dialog } from '../widgets.js';
import { logo } from '../icons.js';
import { pagesDialog } from './pages.js';

const talk = (name) => () => list('manual.' + name).map(([head, ...text]) => h('section', null, h('h3', null, head), text.map((p) => h('p', { class: 'muted' }, p))));

export function manualDialog(first) {
  pagesDialog(t('manual.title'), [
    ['quick', 'flag', t('manual.quick.name'), talk('quick')],
    ['numbers', 'number', t('manual.numbers.name'), talk('numbers')],
    ['mistakes', 'undo', t('manual.mistakes.name'), talk('mistakes')],
    ['files', 'folder', t('manual.files.name'), talk('files')],
    ['speed', 'speed', t('manual.speed.name'), talk('speed')],
    ['keys', 'text', t('do.shortcuts'), shortcuts],
  ], first);
}

export const shortcutsDialog = () => manualDialog('keys');

function shortcuts() {
  const table = (title, rows) => h('section', null, h('h3', null, title), h('dl', { class: 'keys-table' }, rows.map(([keys, text]) => [h('dt', null, keys.map((k) => h('kbd', null, k))), h('dd', null, text)])));
  const k = (...names) => names.map((n) => keyText(KEYS[n] ?? n));
  return [
    table(t('keys.check'), [[['0–9'], t('keys.type')], [k('Enter'), t('keys.save')], [[keyText('Shift+Enter')], t('keys.series')], [['−'], t('do.noNumber')], [['↑', '↓'], t('keys.ideas')], [['←', '→'], t('keys.around')], [k('Esc'), t('keys.back')]]),
    table(t('keys.race'), [[['0–9'], t('keys.type.many')], [k('grid'), t('do.grid')], [k('large'), t('do.large')], [k('check'), t('do.check')], [k('undo'), t('do.undo')], [k('redo'), t('do.redo')], [k('selectAll'), t('do.selectAll')], [k('bigger', 'smaller'), t('keys.size')], [k('marks'), t('do.marks')], [k('panels'), t('do.panels')]]),
    table(t('keys.app'), [[k('new'), t('do.new')], [k('open'), t('do.open.race')], [k('folder'), t('do.folder')], [k('settings'), t('do.settings')], [k('help'), t('do.help')]]),
  ];
}

export function aboutDialog() {
  const parts = [['YOLOX', 'Apache 2.0'], ['PP-OCR (PaddleOCR, RapidOCR)', 'Apache 2.0'], ['ONNX Runtime', 'MIT'], ['Tauri', 'MIT / Apache 2.0']];
  dialog({
    look: 'about', title: '',
    body: [h('div', { class: 'about-head' }, logo(), h('div', null, h('h2', null, 'MX Sorter'), h('p', { class: 'muted' }, t('about.version', { version: store.info.version })))),
      h('p', { class: 'muted' }, t('about.text')), h('p', { class: 'muted' }, t('about.private')),
      h('h3', null, t('about.parts')), h('dl', { class: 'facts' }, parts.map(([name, licence]) => [h('dt', null, name), h('dd', null, licence)]))],
    buttons: [[true, t('close'), 'primary']],
  });
}

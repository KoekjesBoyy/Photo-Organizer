// Everything the menus and the shortcuts can do. The app gives the commands that always work;
// each screen adds its own while it is shown.

import { isMac, isTyping, pressed } from './dom.js';

export const KEYS = {
  new: 'Mod+N',
  open: 'Mod+O',
  folder: 'Mod+Shift+O',
  settings: 'Mod+,',
  quit: 'Mod+Q',
  undo: 'Mod+Z',
  redo: isMac ? 'Mod+Shift+Z' : 'Mod+Y',
  selectAll: 'Mod+A',
  selectNone: 'Mod+D',
  number: 'Enter',
  reveal: 'Mod+R',
  grid: 'G',
  large: 'E',
  check: 'C',
  marks: 'O',
  bigger: '+',
  smaller: '-',
  panels: 'Tab',
  help: 'F1',
};
const ALSO = { 'Mod+Shift+Z': 'redo', 'Mod+Y': 'redo', '=': 'bigger' };

/** The menus; `null` is a line. */
export const MENUS = {
  file: ['new', 'open', 'folder', null, 'home', 'settings', null, 'quit'],
  edit: ['undo', 'redo', null, 'number', 'noNumber', null, 'selectAll', 'selectNone', null, 'reveal'],
  view: ['grid', 'large', 'check', null, 'bigger', 'smaller', null, 'marks', 'panels'],
  race: ['check', 'unlisted', 'folder', null, 'again', 'putBack', 'forget'],
  help: ['help', 'manual', 'shortcuts', null, 'about'],
};
/** These have a tick when they are on. */
export const CHECKED = ['grid', 'large', 'check', 'marks', 'panels'];

let always = {};
let here = {};

export const provideAlways = (commands) => (always = commands);
/** What this screen can do: `{ name: f }` or `{ name: { run, off?: () => bool, on?: () => bool } }`. */
export const provide = (commands) => (here = commands);

const find = (name) => {
  const c = here[name] ?? always[name];
  return typeof c === 'function' ? { run: c } : c;
};
export const canRun = (name) => !!find(name) && !find(name).off?.();
export const isOn = (name) => !!find(name)?.on?.();
export const run = (name) => canRun(name) && find(name).run();

const byKey = { ...Object.fromEntries(Object.entries(KEYS).map(([name, key]) => [key, name])), ...ALSO };

document.addEventListener('keydown', (e) => {
  if (e.defaultPrevented || document.querySelector('dialog[open], .menu')) return;
  const key = pressed(e);
  const name = byKey[key];
  const special = key.startsWith('Mod+') || /^F\d/.test(key);
  if (!name || (!special && isTyping())) return;
  // In a field these are about its text.
  if (isTyping() && ['undo', 'redo', 'selectAll'].includes(name) && document.activeElement.value) return;
  // Enter and Tab keep their meaning on buttons and in panels.
  if (name === 'number' && document.activeElement?.closest('button, a')) return;
  if (name === 'panels' && !document.activeElement?.closest('.grid, .viewer') && document.activeElement !== document.body) return;
  if (canRun(name)) {
    e.preventDefault();
    run(name);
  } else if (name === 'panels' ? false : special) e.preventDefault();
});

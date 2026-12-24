// The bar at the top: menus, where you are, help and settings.

import { h, fill, tool } from './dom.js';
import { icon, logo } from './icons.js';
import { t, num } from './i18n.js';
import { store, on, go } from './store.js';
import { KEYS, canRun, isOn, run } from './commands.js';
import { closeMenu, openMenu, meter } from './widgets.js';

const MENUS = {
  file: ['new', 'open', 'folder', null, 'home', 'settings', null, 'quit'],
  edit: ['undo', 'redo', null, 'number', 'noNumber', null, 'selectAll', 'selectNone', null, 'reveal'],
  view: ['grid', 'large', 'check', null, 'bigger', 'smaller', null, 'marks', 'panels'],
  race: ['check', 'unlisted', 'folder', null, 'again', 'putBack', 'forget'],
  help: ['help', 'manual', 'shortcuts', null, 'about'],
};
const CHECKED = ['grid', 'large', 'check', 'marks', 'panels'];
const STEPS = ['choose', 'sort', 'check', 'done'];

let steps, busy, busyText, busyMeter;

export function shell() {
  const bar = h('header', { class: 'top' });
  const menus = h('nav', { class: 'menubar', role: 'menubar', 'aria-label': t('menu.all') });
  let open = null;
  const items = (name) => MENUS[name].map((c) => c && ({
    text: t('do.' + c), keys: KEYS[c], disabled: !canRun(c), action: () => run(c), ...(CHECKED.includes(c) ? { checked: isOn(c) } : {}),
  }));
  const names = Object.keys(MENUS);
  const heads = names.map((name) => h('button', {
    type: 'button', role: 'menuitem', 'aria-haspopup': 'menu', 'aria-expanded': 'false',
    onpointerdown: (e) => {
      e.preventDefault();
      if (open === name) closeMenu();
      else show(name);
    },
    onclick: (e) => e.detail === 0 && show(name), // Enter or space
    onpointerenter: () => open && open !== name && show(name),
  }, t('menu.' + name)));
  function show(name) {
    const at = names.indexOf(name);
    const el = openMenu(heads[at], items(name), { closed: () => (open = null) });
    open = name;
    el.addEventListener('keydown', (e) => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (step) show(names[(at + step + names.length) % names.length]);
    });
  }
  menus.append(...heads);

  steps = h('ol', { class: 'steps', 'aria-label': t('steps.all') });
  busyText = h('span');
  busyMeter = meter();
  busy = h('button', { type: 'button', class: 'busy-run', hidden: true, 'data-tip': t('busy.tip'), onclick: () => go('sorting') }, busyText, busyMeter);
  bar.append(
    h('button', { type: 'button', class: 'home-button', 'aria-label': t('do.home'), 'data-tip': t('do.home'), onclick: () => run('home') }, logo()),
    menus, steps, h('div', { class: 'top-right' }, busy,
      tool('help', t('do.help'), () => run('help'), { keys: KEYS.help }),
      tool('settings', t('do.settings'), () => run('settings'), { keys: KEYS.settings })));
  return bar;
}

/** Where in the work this screen is: 1 choose … 4 done; 0 = nowhere. */
export function setStep(n) {
  fill(steps, n > 0 && STEPS.map((name, i) => h('li', { class: i + 1 < n ? 'past' : i + 1 === n ? 'now' : '', 'aria-current': i + 1 === n ? 'step' : null },
    h('span', { class: 'step-sign' }, i + 1 < n || (n === 4 && i === 3) ? icon('check') : num(i + 1)), h('span', null, t('steps.' + name)))));
}

/** The run that goes on while another screen is shown. */
function showBusy() {
  const p = store.progress;
  busy.hidden = !p || store.screen === 'sorting';
  if (busy.hidden) return;
  const part = p.total ? p.done / p.total : 0;
  fill(busyText, p.phase === 'recognizing' ? t('busy.reading', { percent: num(Math.floor(100 * part)) }) : t('phase.' + p.phase));
  busyMeter.set(part);
}
on('progress', () => steps && showBusy());
on('screen', () => steps && showBusy());

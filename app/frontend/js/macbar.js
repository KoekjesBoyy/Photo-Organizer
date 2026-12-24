// On a Mac the menus are in the bar at the top of the screen, as in every other program there.

import { menuParts, log } from './backend.js';
import { t } from './i18n.js';
import { isTyping } from './dom.js';
import { store } from './store.js';
import { KEYS, MENUS, CHECKED, canRun, isOn, run } from './commands.js';

// With a capital: what the Mac does by itself.
const BAR = {
  app: ['about', null, 'settings', null, 'Hide', 'HideOthers', 'ShowAll', null, 'quit'],
  file: ['new', 'open', 'folder', null, 'home', null, 'CloseWindow'],
  edit: ['undo', 'redo', null, 'Cut', 'Copy', 'Paste', 'selectAll', 'selectNone', null, 'number', 'noNumber', null, 'reveal'],
  view: [...MENUS.view, null, 'Fullscreen'],
  race: MENUS.race,
  window: ['Minimize', 'Maximize'],
  help: ['help', 'manual', 'shortcuts'],
};
/** In a field these are about its text. */
const TEXT = ['undo', 'redo', 'selectAll'];

const items = new Map();
let told = {};
let timer = 0;

const inText = (c) => TEXT.includes(c) && isTyping() && !!document.activeElement.value;
const can = (c) => inText(c) || (canRun(c) && (c === 'quit' || !document.querySelector('dialog[open]')));

function choose(c) {
  if (CHECKED.includes(c)) told[c].checked = !told[c].checked; // the Mac has changed the tick already
  if (inText(c)) document.execCommand(c);
  else if (can(c)) run(c);
  soon();
}

const soon = () => (timer ||= setTimeout(refresh, 100));

/** Tell the bar what can be done now. */
function refresh() {
  timer = 0;
  for (const [c, item] of items) {
    const now = { enabled: can(c), checked: CHECKED.includes(c) ? isOn(c) : null };
    if (now.enabled !== told[c].enabled) item.setEnabled(now.enabled);
    if (now.checked !== told[c].checked) item.setChecked(now.checked);
    told[c] = now;
  }
}

/** Make the bar in the language of the app. */
export async function macBar() {
  if (!menuParts) return;
  const { Menu, Submenu, MenuItem, CheckMenuItem, PredefinedMenuItem } = menuParts;
  items.clear();
  told = {};
  const menus = {};
  for (const [name, list] of Object.entries(BAR)) {
    menus[name] = await Submenu.new({
      text: name === 'app' ? 'MX Sorter' : t('menu.' + name),
      items: await Promise.all(list.map(async (c) => {
        if (!c) return PredefinedMenuItem.new({ item: 'Separator' });
        if (/^[A-Z]/.test(c)) return PredefinedMenuItem.new({ item: c, text: t('mac.' + c) });
        const checked = CHECKED.includes(c);
        const keys = /^Mod|^F\d/.test(KEYS[c]) ? KEYS[c].replace('Mod', 'CmdOrCtrl') : undefined;
        told[c] = { enabled: can(c), checked: checked ? isOn(c) : null };
        const item = await (checked ? CheckMenuItem : MenuItem).new({ id: c, text: t('do.' + c), accelerator: keys, enabled: told[c].enabled, ...(checked && { checked: told[c].checked }), action: () => choose(c) });
        items.set(c, item);
        return item;
      })),
    });
  }
  await (await Menu.new({ items: Object.values(menus) })).setAsAppMenu();
  await menus.window.setAsWindowsMenuForNSApp();
  await menus.help.setAsHelpMenuForNSApp();
  if (!store.macBar) {
    // Whatever changes what can be done also changes something in the window.
    new MutationObserver(soon).observe(document.body, { subtree: true, childList: true, attributes: true });
    for (const what of ['focusin', 'focusout', 'input']) document.addEventListener(what, soon);
  }
  store.macBar = true;
}

/** The same, but without it the app goes on with the menus in its window. */
export const makeMacBar = () => macBar().catch((e) => log('error', `no menu bar: ${e?.stack ?? e?.message ?? e}`));

// Start: settings, the bar at the top, the screens and what they share.

import { ask, listen, onDrop, log } from './backend.js';
import { h, fill } from './dom.js';
import { t, failure } from './i18n.js';
import { applySettings, nameFolders } from './prefs.js';
import { store, setNavigator, go, emit, on } from './store.js';
import { provide, provideAlways } from './commands.js';
import { shell } from './shell.js';
import { makeMacBar } from './macbar.js';
import { closeMenu, dialog, toast, trouble } from './widgets.js';
import { openFolder } from './actions.js';
import { endTour } from './coach.js';
import { settingsDialog } from './dialogs/settings.js';
import { aboutDialog, manualDialog, shortcutsDialog } from './dialogs/help.js';
import { home } from './screens/home.js';
import { newRace } from './screens/new-race.js';
import { sorting } from './screens/sorting.js';
import { race } from './screens/race.js';

const SCREENS = { home, new: newRace, sorting, race };

const stage = h('div', { class: 'stage' });
let shown = { name: 'home', params: undefined, leave: null };

setNavigator((name, params) => {
  closeMenu();
  endTour();
  shown.leave?.();
  provide({});
  store.screen = name;
  const root = h('div', { class: `screen ${name}-screen` });
  fill(stage, root);
  const screen = SCREENS[name](root, params) ?? {};
  shown = { name, params: screen.params ?? params, leave: screen.leave };
  emit('screen', name);
});

function draw() {
  fill(document.body, shell(), stage);
  go(shown.name, typeof shown.params === 'function' ? shown.params() : shown.params);
}

let closing = false;

/** Close the app: while photos are being sorted after a question, and when the last ones are done. */
async function quit(busy = !!store.progress) {
  if (closing) return;
  closing = true;
  if (busy && !(await askToStop())) {
    closing = false;
    return ask('keep_open');
  }
  if (busy) setTimeout(finishing, 500);
  ask('quit').catch(trouble);
}

const finishing = () => dialog({
  title: t('sorting.stopping'), body: h('div', { class: 'wait' }, h('div', { class: 'spinner' }), h('p', { class: 'muted' }, t('closing.wait'))), buttons: [],
});

/** The question goes away when everything is sorted in the meantime. */
async function askToStop() {
  let off;
  const stop = await dialog({
    title: t('closing.title'), body: h('p', { class: 'muted' }, t('closing.text')),
    buttons: [[true, t('closing.stop')], [false, t('closing.stay'), 'primary']],
    setup: (el) => (off = on('progress', (p) => p || el.close())),
  });
  off();
  return stop;
}

provideAlways({
  new: () => go('new', {}),
  open: () => openFolder(),
  home: () => go('home'),
  settings: () => settingsDialog(),
  quit,
  help: () => manualDialog(),
  manual: () => manualDialog(),
  shortcuts: () => shortcutsDialog(),
  about: () => aboutDialog(),
});

/** Where the digits of a number plate are in their line depends on the font this computer has. */
function measurePlates() {
  const root = document.documentElement;
  const canvas = h('canvas').getContext('2d');
  canvas.font = `700 100px ${getComputedStyle(root).getPropertyValue('--font-plate')}`;
  const m = canvas.measureText('0');
  const digits = m.actualBoundingBoxAscent - m.actualBoundingBoxDescent;
  root.style.setProperty('--lift', `${(digits - m.fontBoundingBoxAscent + m.fontBoundingBoxDescent) / 200}em`);
}

async function start() {
  [store.info, store.settings] = await Promise.all([ask('get_app_info'), ask('get_settings')]);
  measurePlates();
  applySettings();

  await Promise.all([
    listen('run://progress', (p) => {
      store.progress = p;
      emit('progress', p);
    }),
    listen('run://finished', (race) => {
      const { screen } = store;
      store.progress = null;
      emit('progress', null);
      emit('finished', race);
      if (screen === 'sorting') return; // it shows the race itself
      if (race.state === 'done') toast(t('finished.elsewhere', { name: race.name }), { look: 'good', stay: 0, action: [t('finished.look'), () => go('race', { id: race.run_id, finished: true })] });
    }),
    listen('run://error', (e) => {
      store.progress = null;
      emit('progress', null);
      emit('broken', e);
      trouble(e, t('error.run'));
    }),
    listen('undo://progress', (p) => emit('undoing', p)),
    listen('app://closing', () => quit(true)),
    onDrop({
      over: () => {
        if (!['home', 'new'].includes(store.screen)) return;
        stage.dataset.drop = t('dropHere');
        document.body.classList.add('dropping');
      },
      leave: () => document.body.classList.remove('dropping'),
      drop: (path) => {
        document.body.classList.remove('dropping');
        if (['home', 'new'].includes(store.screen)) go('new', { path });
      },
    }),
  ]);
  on('language', () => makeMacBar().then(draw));

  [store.progress, store.races] = await Promise.all([ask('get_run_status'), ask('list_races').catch(() => [])]);
  if (!store.races.length) await nameFolders().catch(() => {});
  shown.name = store.progress ? 'sorting' : 'home';
  await makeMacBar();
  draw();
  if (!store.info.models_ok) trouble({ code: 'no_models', message: store.info.models_dir });
  ask('ready');
}

start().catch((e) => {
  document.body.append(h('p', { class: 'broken' }, failure(e)));
  log('error', e.stack ?? e.message);
});

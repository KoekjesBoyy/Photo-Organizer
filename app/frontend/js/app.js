// Start: settings, the bar at the top, the screens and what they share.

import { ask, listen, onDrop, log } from './backend.js';
import { h, fill } from './dom.js';
import { t, failure } from './i18n.js';
import { applySettings } from './prefs.js';
import { store, setNavigator, go, emit, on } from './store.js';
import { provide, provideAlways } from './commands.js';
import { shell } from './shell.js';
import { closeMenu, confirm, dialog, toast, trouble } from './widgets.js';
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

/** Choose a folder with a race that was sorted before, or start one with it. */
async function openFolder() {
  try {
    const path = await ask('pick_folder', { title: t('open.title'), start: store.settings.last_output });
    if (!path) return;
    const race = await ask('add_race', { path });
    go('race', { id: race.run_id });
  } catch (e) {
    if (e.code !== 'no_race') return trouble(e);
    if (await confirm(t('open.none.title'), t('open.none'), t('do.new'))) go('new', {});
  }
}

async function quit() {
  if (store.progress && !(await askToStop())) return;
  ask('quit').catch(trouble);
}

const askToStop = () => dialog({
  title: t('closing.title'), body: h('p', { class: 'muted' }, t('closing.text')),
  buttons: [[true, t('closing.stop')], [false, t('closing.stay'), 'primary']],
});

provideAlways({
  new: () => go('new', {}),
  open: openFolder,
  home: () => go('home'),
  settings: () => settingsDialog(),
  quit,
  help: () => manualDialog(),
  manual: () => manualDialog(),
  shortcuts: () => shortcutsDialog(),
  about: () => aboutDialog(),
});

async function start() {
  [store.info, store.settings] = await Promise.all([ask('get_app_info'), ask('get_settings')]);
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
    listen('app://closing', async () => {
      if (await askToStop()) ask('quit').catch(trouble);
      else ask('keep_open');
    }),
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
  on('language', draw);

  store.progress = await ask('get_run_status');
  shown.name = store.progress ? 'sorting' : 'home';
  draw();
  if (!store.info.models_ok) trouble({ code: 'no_models', message: store.info.models_dir });
}

start().catch((e) => {
  document.body.append(h('p', { class: 'broken' }, failure(e)));
  log('error', e.stack ?? e.message);
});

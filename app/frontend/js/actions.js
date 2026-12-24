// What can be done with a race from more than one screen.

import { ask } from './backend.js';
import { h, fill } from './dom.js';
import { t, photos } from './i18n.js';
import { store, on, go } from './store.js';
import { confirm, dialog, meter, showDialog, toast, trouble } from './widgets.js';

const isCopied = (r) => r.config.file_mode === 'copy';

/** Put all photos of a race back, with a bar while it takes long. */
async function undo(r) {
  const bar = meter(null);
  const title = t(isCopied(r) ? 'putBack.busy.copies' : 'putBack.busy');
  const text = h('p', { class: 'muted' }, r.name);
  const box = h('dialog', { class: 'waiting', oncancel: (e) => e.preventDefault() }, h('div', { class: 'dialog-body' }, h('h2', null, title), text, bar));
  showDialog(box);
  const off = on('undoing', ({ done, total }) => {
    bar.set(done / Math.max(total, 1));
    fill(text, t('putBack.count', { name: r.name, done, total }));
  });
  try {
    return await ask('undo_run', { run_id: r.run_id });
  } finally {
    off();
    box.close();
    box.remove();
  }
}

/** Ask, and put all photos of a race back where they were. True when that happened. */
export async function putBack(r) {
  const copied = isCopied(r);
  if (!(await confirm(t('putBack.title', { name: r.name }), t(copied ? 'putBack.copies' : 'putBack.text', { n: r.total }), t('putBack.yes')))) return false;
  try {
    const u = await undo(r);
    if (u.failed.length) {
      await dialog({ title: t('putBack.some.title'), body: [h('p', { class: 'muted' }, t('putBack.some', { n: u.failed.length })), h('ul', { class: 'failures selectable' }, u.failed.slice(0, 200).map((f) => h('li', null, f)))], buttons: [[true, t('ok'), 'primary']] });
    } else toast(copied ? t('putBack.done.copies') : t('putBack.done', { photos: photos(u.restored) }), { look: 'good' });
    return true;
  } catch (e) {
    await trouble(e);
    return false;
  }
}

/**
 * Sort a race once more, with other settings: the photos go back first. `late`: riders who
 * were added and are not on the start list.
 */
export async function sortAgain(r, changedByHand, late = []) {
  const text = [t('again.text')];
  if (changedByHand) text.push(t('again.byHand', { n: changedByHand }));
  if (!(await confirm(t('again.title', { name: r.name }), text, t('again.yes')))) return;
  try {
    const u = await undo(r);
    if (u.failed.length) toast(t('putBack.some', { n: u.failed.length }), { look: 'bad', stay: 12000 });
    go('new', { path: r.source, config: { ...r.config, start_list: [...r.config.start_list, ...late] } });
  } catch (e) {
    trouble(e);
  }
}

/** Open a race as it is now. `again` when its folder could be there after all. */
export function openRace(r, again) {
  if (!r.reachable) findRace(r, again);
  else if (r.state === 'undone') go('new', { path: r.source, config: r.config });
  else if (r.state === 'done') go('race', { id: r.run_id });
  else go('home'); // not finished: it is at the top there
}

/** Open the race that was sorted into the folder `path`. */
export async function openRaceIn(path) {
  openRace(await ask('add_race', { path }));
}

/** Choose a folder with a race that was sorted before, or start one with it. */
export async function openFolder(title = t('open.title')) {
  let path;
  try {
    path = await ask('pick_folder', { title, start: store.settings.last_output });
    if (!path) return;
    await openRaceIn(path);
  } catch (e) {
    if (e.code !== 'no_race') return trouble(e);
    if (await confirm(t('open.none.title'), t('open.none'), t('do.new'))) go('new', { path });
  }
}

/** The folder of a race is not there: is its disk away, or does it have another place now? */
export async function findRace(r, again) {
  const what = await dialog({
    title: t('find.title', { name: r.name }), body: [h('p', { class: 'muted' }, t('find.text')), h('p', { class: 'muted' }, t('find.text.moved'))],
    buttons: [[null, t('cancel')], ['again', t('find.again')], ['find', t('do.find'), 'primary']],
  });
  if (what === 'again') again();
  if (what === 'find') openFolder(t('find.pick', { name: r.name }));
}

/** Ask, and take a race off the list. True when that happened. */
export async function forget(r) {
  const waiting = ['reading', 'moving'].includes(r.state);
  if (!(await confirm(t('forget.title', { name: r.name }), t(waiting ? 'forget.unfinished' : 'forget.text'), t('do.forget')))) return false;
  try {
    await ask('forget_race', { run_id: r.run_id });
    toast(t('forgotten', { name: r.name }));
    return true;
  } catch (e) {
    await trouble(e);
    return false;
  }
}

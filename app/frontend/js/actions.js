// What can be done with a race from more than one screen.

import { ask } from './backend.js';
import { h, fill } from './dom.js';
import { t, photos } from './i18n.js';
import { on, go } from './store.js';
import { confirm, dialog, meter, toast, trouble } from './widgets.js';

/** Put all photos of a race back, with a bar while it takes long. */
async function undo(r) {
  const bar = meter(null);
  const text = h('p', { class: 'muted' }, t('putBack.busy'));
  const box = h('dialog', { class: 'waiting', oncancel: (e) => e.preventDefault() }, h('div', { class: 'dialog-body' }, h('h2', null, r.name), text, bar));
  document.body.append(box);
  box.showModal();
  const off = on('undoing', ({ done, total }) => {
    bar.set(done / Math.max(total, 1));
    fill(text, t('putBack.count', { done, total }));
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
  const copied = r.config.file_mode === 'copy';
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

/** Sort a race once more, with other settings: the photos go back first. */
export async function sortAgain(r, changedByHand) {
  const text = [t('again.text')];
  if (changedByHand) text.push(t('again.byHand', { n: changedByHand }));
  if (!(await confirm(t('again.title', { name: r.name }), text, t('again.yes')))) return;
  try {
    const u = await undo(r);
    if (u.failed.length) toast(t('putBack.some', { n: u.failed.length }), { look: 'bad', stay: 12000 });
    go('new', { path: r.source, config: r.config });
  } catch (e) {
    trouble(e);
  }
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

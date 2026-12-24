// A new race: which photos, where to, and how. Then: start.

import { ask, picture } from '../backend.js';
import { h, fill, button, plate, place, folderName } from '../dom.js';
import { icon } from '../icons.js';
import { t, num, bytes, duration, period, photos } from '../i18n.js';
import { store, go } from '../store.js';
import { ask as askName, confirm, message, openMenu, section, segments, select, toast, toggle, trouble } from '../widgets.js';
import { provide } from '../commands.js';
import { setStep } from '../shell.js';
import { readStartList } from '../numbers.js';
import { CARE, care } from '../care.js';
import { saveSettings } from '../prefs.js';
import { firstTour, startTour } from '../coach.js';
import { openRaceIn } from '../actions.js';

let version = 0;

/** `path`: a folder with photos; `choosing`: ask for it at once. */
export function newRace(root, { path, config, choosing } = {}) {
  setStep(1);
  const s = store.settings;
  const race = {
    file_mode: config?.file_mode ?? s.file_mode,
    strictness: config?.strictness ?? s.strictness,
    burst_grouping: config?.burst_grouping ?? s.burst_grouping,
    allow_letters: config?.allow_letters ?? s.allow_letters,
    multi_rider: config?.multi_rider ?? s.multi_rider,
    include_subfolders: config?.include_subfolders ?? s.include_subfolders,
    output: '',
  };
  let folder = null;
  let looking = false;
  let list = (config?.start_list ?? []).join(' ');

  const from = h('div', { class: 'route-end' });
  const how = h('div', { class: 'route-how' });
  const to = h('div', { class: 'route-end' });
  const sheet = h('div', { class: 'sheet' });
  const side = h('aside', { class: 'side right' });
  const summary = h('div', { class: 'grow' });
  const startButton = button(t('new.start'), start, { look: 'primary large' });
  root.append(
    h('div', { class: 'route' }, from, icon('right'), how, icon('right'), to),
    sheet, side,
    h('footer', { class: 'foot' }, summary, button(t('cancel'), () => go('home'), { look: 'quiet' }), startButton));

  // ---- the folders ----

  function draw() {
    fill(from, h('span', { class: 'route-label' }, t('new.from')), end(folder?.path, t('new.noFolder'), choose));
    fill(how,
      segments([['move', t('new.move'), 'move'], ['copy', t('new.copy'), 'copy']], race.file_mode, (v) => {
        race.file_mode = v;
        draw();
      }, { label: t('new.how') }),
      h('p', { class: 'small faint' }, race.file_mode === 'move' ? t('new.move.hint') : t('new.copy.hint', { size: folder ? bytes(folder.total_bytes) : '' }).trim()));
    fill(to, h('span', { class: 'route-label' }, t('new.to')), end(folder && race.output, t('new.noFolder.to'), chooseOutput));
    const ready = folder && !looking && folder.photo_count > 0 && store.info.models_ok;
    startButton.disabled = !ready;
    fill(summary, ready && [
      h('b', null, photos(folder.photo_count)), ` · ${bytes(folder.total_bytes)}`, folder.first && ` · ${period(folder.first, folder.last)}`,
      h('p', { class: 'small faint' }, folder.known >= folder.photo_count ? t('new.known')
        : folder.estimate_secs ? t('new.time', { time: duration(folder.estimate_secs) }) : t('new.time.first')),
    ]);
    pictures();
  }

  const end = (path, empty, change) => h('div', { class: 'route-folder' }, icon('folder'),
    h('div', { class: 'grow' }, path ? [h('b', { class: 'cut' }, folderName(path)), h('small', { class: 'cut faint', 'data-tip': path }, place(path, { parent: true }))] : h('span', { class: 'faint' }, empty)),
    path && button(t('new.change'), change, { look: 'quiet' }));

  function pictures() {
    if (looking) return fill(sheet, h('div', { class: 'empty' }, h('div', { class: 'spinner' }), h('p', { class: 'muted' }, t('new.looking'))));
    if (!folder) {
      return fill(sheet, h('div', { class: 'empty' }, h('h2', null, t('new.which')), h('p', { class: 'muted' }, t('new.which.text')), button(t('home.choose'), choose, { look: 'primary large', icon: 'folder' })));
    }
    const openIt = () => openRaceIn(folder.race).catch(trouble);
    if (!folder.photo_count && folder.race) {
      return fill(sheet, h('div', { class: 'empty' }, h('h2', null, t('new.sorted')), h('p', { class: 'muted' }, t('new.sorted.text')),
        h('div', { class: 'pair' }, button(t('new.openRace'), openIt, { look: 'primary' }), button(t('new.other'), choose))));
    }
    if (!folder.photo_count) {
      return fill(sheet, h('div', { class: 'empty' }, h('h2', null, t('new.empty')), h('p', { class: 'muted' }, folder.unsupported_count ? t('new.empty.other', { n: folder.unsupported_count }) : t('new.empty.text')), button(t('new.other'), choose, { look: 'primary' })));
    }
    const notes = [];
    if (folder.race) notes.push(message('info', t('new.sortedBefore'), [[t('new.openRace'), openIt]]));
    if (folder.subfolder_photo_count) notes.push(message('info', t('new.below', { photos: photos(folder.subfolder_photo_count) }), [[t('new.below.take'), () => look(folder.path, true, race.output)]]));
    fill(sheet, notes,
      h('p', { class: 'sheet-note faint' }, folder.photo_count > folder.samples.length ? t('new.sample', { n: folder.samples.length, total: folder.photo_count }) : t('new.all', { n: folder.photo_count }),
        folder.unsupported_count > 0 && ` ${t('new.unsupported', { n: folder.unsupported_count })}`),
      h('div', { class: 'sheet-grid' }, folder.samples.map((name, i) => h('figure', null, h('div', null, h('img', { src: `${picture('sample', i)}?${version}`, loading: 'lazy', alt: '', onerror: (e) => e.currentTarget.replaceWith(icon('photo')) })), h('figcaption', { class: 'cut' }, name)))));
  }

  async function choose() {
    try {
      const chosen = await ask('pick_folder', { title: t('new.pick'), start: folder?.path ?? s.last_source });
      if (chosen) await look(chosen);
    } catch (e) {
      trouble(e);
    }
  }

  async function chooseOutput() {
    try {
      const chosen = await ask('pick_folder', { title: t('new.pick.to'), start: folder.path });
      if (chosen) await look(folder.path, race.include_subfolders, chosen);
    } catch (e) {
      trouble(e);
    }
  }

  async function look(where, deeper = race.include_subfolders, output = config?.source === where ? config.output : undefined) {
    looking = true;
    draw();
    try {
      let found = await ask('scan_folder', { path: where, recursive: deeper, output });
      // The folder of a camera has its photos one level down.
      if (!found.photo_count && found.subfolder_photo_count && !deeper) {
        deeper = true;
        found = await ask('scan_folder', { path: found.path, recursive: true, output });
      }
      version++;
      folder = found;
      race.include_subfolders = deeper;
      race.output = found.output;
      if (found.photo_count) {
        firstTour('new', TOUR);
      }
    } catch (e) {
      trouble(e);
    } finally {
      looking = false;
      draw();
      options();
    }
  }

  // ---- how to sort ----

  const listField = h('textarea', { class: 'field', rows: 5, spellcheck: 'false', placeholder: t('new.list.example'), 'aria-label': t('new.list'), value: list, oninput: () => {
    list = listField.value;
    showList();
  } });
  const listCount = h('div', { class: 'list-count' });
  const saved = h('div', { class: 'list-saved' });

  function showList() {
    const numbers = readStartList(list);
    fill(listCount, numbers.length ? [h('b', null, t('new.list.count', { n: numbers.length })), h('div', { class: 'plates wrap' }, numbers.slice(0, 60).map((n) => plate(n)), numbers.length > 60 && h('span', { class: 'faint' }, t('more', { n: numbers.length - 60 })))] : null);
    const lists = store.settings.start_lists;
    fill(saved,
      lists.length > 0 && h('button', { type: 'button', class: 'link', onclick: (e) => openMenu(e.currentTarget, [
        ...lists.map((l) => ({ text: `${l.name} (${num(l.numbers.length)})`, action: () => take(l) })), null,
        ...lists.map((l) => ({ text: t('new.list.delete', { name: l.name }), action: () => drop(l) })),
      ]) }, t('new.list.saved')),
      numbers.length > 0 && h('button', { type: 'button', class: 'link', onclick: () => keep(numbers) }, t('new.list.keep')));
  }
  function take(l) {
    listField.value = list = l.numbers.join(' ');
    showList();
  }
  async function keep(numbers) {
    const name = await askName(t('new.list.keep'), t('new.list.name'), folder?.name ?? '', t('save'));
    if (!name) return;
    const others = store.settings.start_lists.filter((l) => l.name !== name);
    if (others.length < store.settings.start_lists.length && !(await confirm(t('new.list.replace', { name }), t('new.list.replace.text'), t('new.list.replace.yes')))) return;
    try {
      await saveSettings({ start_lists: [...others, { name, numbers }] });
      toast(t('new.list.kept', { name }), { look: 'good' });
    } catch (e) {
      trouble(e);
    }
    showList();
  }
  async function drop(l) {
    if (!(await confirm(t('new.list.delete.title', { name: l.name }), t('new.list.delete.text'), t('delete')))) return;
    await saveSettings({ start_lists: store.settings.start_lists.filter((x) => x.name !== l.name) }).catch(trouble);
    showList();
  }

  const listPart = h('div', { class: 'list-part' }, h('p', { class: 'muted' }, t('new.list.hint')), listField, listCount, saved);
  const sections = {};

  function options() {
    const careText = h('p', { class: 'small muted' });
    const showCare = () => fill(careText, t(`care.${CARE.find(([v]) => v === care(race.strictness))[1]}.hint`));
    showCare();
    const isOpen = (name, first) => (sections[name] ? !sections[name].querySelector('.section-body').hidden : first);
    const part = (name, first, ...children) => (sections[name] = section(t('new.' + name), isOpen(name, first), children));
    fill(side,
      part('list', true, listPart),
      part('care', true, segments(CARE.map(([v, name]) => [v, t('care.' + name)]), care(race.strictness), (v) => {
        race.strictness = v;
        showCare();
      }, { look: 'wide', label: t('new.care') }), careText),
      part('options', false,
        toggle(t('option.subfolders'), t('option.subfolders.hint'), race.include_subfolders, (v) => {
          race.include_subfolders = v;
          if (folder) look(folder.path, v, race.output);
        }),
        toggle(t('option.burst'), t('option.burst.hint'), race.burst_grouping, (v) => (race.burst_grouping = v)),
        toggle(t('option.letters'), t('option.letters.hint'), race.allow_letters, (v) => (race.allow_letters = v)),
        h('div', { class: 'stack' }, h('span', null, t('option.multi')),
          select([['copy_to_each', t('option.multi.each')], ['first_only', t('option.multi.first')]], race.multi_rider, (v) => (race.multi_rider = v), { label: t('option.multi') }))));
  }

  // ---- go ----

  async function start() {
    const { start_lists, output_subfolder, theme, language, text_size, last_output, last_source, ...rest } = store.settings;
    const setup = { ...rest, ...race, source: folder.path, start_list: readStartList(list) };
    startButton.disabled = true;
    try {
      const { run_id } = await ask('start_run', { config: setup });
      // What was chosen here is what the next race starts with.
      const { file_mode, strictness, burst_grouping, allow_letters, multi_rider } = race;
      saveSettings({ file_mode, strictness, burst_grouping, allow_letters, multi_rider, last_source: folder.path, last_output: race.output }).catch(() => {});
      go('sorting', { id: run_id, name: folder.name, config: setup });
    } catch (e) {
      startButton.disabled = false;
      trouble(e);
    }
  }

  const TOUR = [
    ['tour.new.photos', () => sheet],
    ['tour.new.list', () => listField],
    ['tour.new.start', () => startButton],
  ];
  provide({ help: () => startTour('new', TOUR) });

  options();
  showList();
  draw();
  if (path) look(path);
  else if (choosing) choose();
  return { params: () => ({ path: folder?.path, config: { ...config, ...race, start_list: readStartList(list) } }) };
}

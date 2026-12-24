// A sorted race: every photo by rider, large or small, and everything that can be changed.

import { ask, picture } from '../backend.js';
import { h, fill, button, plate, isTyping } from '../dom.js';
import { icon } from '../icons.js';
import { t, num, photos } from '../i18n.js';
import { store, on, go } from '../store.js';
import { KEYS, provide } from '../commands.js';
import { dialog, message, openMenu, segments, select, toast, trouble, ask as askText } from '../widgets.js';
import { setStep } from '../shell.js';
import { forget, putBack, sortAgain } from '../actions.js';
import { fillTile, makeTile } from '../tiles.js';
import { Race } from '../model.js';
import { Grid } from '../grid.js';
import { Strip } from '../strip.js';
import { Viewer } from '../viewer.js';
import { Details } from '../details.js';
import { unlistedDialog } from '../dialogs/unlisted.js';
import { check } from './check.js';
import { readNumbers } from '../numbers.js';
import { markSeen, wasSeen } from '../prefs.js';
import { firstTour, startTour } from '../coach.js';

const SIZES = [110, 340];
let size = 176;
let panels = true;
let marks = true;

export function race(root, params) {
  const { id } = params;
  setStep(3);
  const wait = h('div', { class: 'empty' }, h('div', { class: 'spinner' }));
  root.append(wait);
  let screen = null;
  let left = false;
  ask('open_race', { run_id: id }).then((data) => {
    if (left) return;
    wait.remove();
    screen = opened(root, new Race(data), params);
  }).catch((e) => {
    if (left) return;
    go('home');
    trouble(e);
  });
  return {
    params: () => ({ id, ...screen?.where() }),
    leave: () => {
      left = true;
      screen?.leave();
    },
  };
}

function opened(root, race, params) {
  let what = params.what ?? (params.finished && race.counts.open ? 'open' : 'all');
  let view = params.view ?? 'grid';
  let order = params.order ?? 'time';
  let ridersBy = 'number';
  let shut = false; // the message was closed
  let checking = null;
  if (what[0] === '#' && !race.riders.has(what.slice(1))) what = 'all';

  // ---- what is where ----

  const title = h('h2', { class: 'cut' });
  const titleCount = h('span', { class: 'faint' });
  const rail = h('nav', { class: 'side left rail', 'aria-label': t('race.show') });
  const bar = h('div', { class: 'bar' });
  const notice = h('div', { class: 'notice' });
  const center = h('div', { class: 'center' });
  const statusText = h('span', { class: 'grow cut' });
  const slider = h('input', { type: 'range', min: SIZES[0], max: SIZES[1], value: size, 'aria-label': t('race.size'), oninput: () => resize(Number(slider.value)) });
  const sizes = h('div', { class: 'sizes', 'data-tip': t('race.size') }, icon('small'), slider, icon('large'));
  const status = h('footer', { class: 'status' }, statusText, sizes);

  const grid = new Grid({
    label: t('race.photos'), size, makeTile, fillTile: (tile, item) => fillTile(tile, race, item.id),
    caption: () => Math.round(27 * (store.settings.text_size / 100)),
    chosen, opened: () => setView('large'), menu: photoMenu,
  });
  const viewer = new Viewer();
  const strip = new Strip({ makeTile, fillTile: (tile, item) => fillTile(tile, race, item.id), chosen: (i) => grid.choose(i) });
  const large = h('div', { class: 'large-view' }, viewer.el, strip.el);
  const details = new Details({ race, save, noNumber: (list) => save(list, []) });

  // ---- choosing what to see ----

  const filter = h('input', { class: 'field', type: 'text', placeholder: t('race.find'), 'aria-label': t('race.find'), oninput: () => drawRiders(), onkeydown: (e) => {
    if (e.key === 'Escape') {
      filter.value = '';
      drawRiders();
      grid.el.focus();
    } else if (e.key === 'Enter') riders.querySelector('button')?.click();
  } });
  const riders = h('div', { class: 'rider-list' });
  const groups = h('div', { class: 'groups' });
  const ridersHead = h('div', { class: 'rail-head' });
  fill(rail, groups, ridersHead, h('div', { class: 'search' }, icon('search'), filter), riders);

  const item = (key, name, sign, n, look = '') => h('button', { type: 'button', class: `rail-item ${look}`, 'aria-current': String(what === key), disabled: n === 0 && key !== 'all' && what !== key, onclick: () => setWhat(key) }, icon(sign), h('span', { class: 'grow cut' }, name), h('span', { class: 'n' }, num(n)));

  function drawRail() {
    const c = race.counts;
    fill(groups,
      item('all', t('race.all'), 'grid', c.all),
      item('open', t('race.open'), 'question', c.open, c.open ? 'to-do' : ''),
      item('multi', t('race.multi'), 'riders', c.multi),
      item('none', t('race.none'), 'noNumber', c.none),
      item('manual', t('race.manual'), 'hand', c.manual));
    fill(ridersHead, h('h3', { class: 'grow' }, t('race.riders', { n: race.numbers.length })),
      select([['number', t('race.by.number')], ['count', t('race.by.count')]], ridersBy, (v) => {
        ridersBy = v;
        drawRiders();
      }, { look: 'quiet', label: t('race.by') }));
    drawRiders();
  }

  function drawRiders() {
    const q = filter.value.trim().toUpperCase();
    const list = race.numbers.filter((n) => n.startsWith(q));
    if (ridersBy === 'count') list.sort((a, b) => race.riders.get(b) - race.riders.get(a));
    fill(riders, list.map((n) => h('button', { type: 'button', class: 'rail-item rider', 'aria-current': String(what === '#' + n), onclick: () => setWhat('#' + n), oncontextmenu: (e) => {
      e.preventDefault();
      riderMenu(n, { x: e.clientX, y: e.clientY });
    } }, plate(n), h('span', { class: 'grow' }), h('span', { class: 'n' }, num(race.riders.get(n))))), !list.length && h('p', { class: 'small faint none' }, t('race.noRider')));
  }

  const nameOf = (key) => (key[0] === '#' ? t('race.rider', { number: key.slice(1) }) : t('race.' + key));

  function setWhat(key) {
    what = key;
    grid.at = -1;
    grid.picked.clear();
    grid.el.scrollTop = 0;
    refresh();
    grid.choose(0);
    grid.el.scrollTop = 0;
  }

  // ---- drawing ----

  function refresh() {
    drawRail();
    let list = race.list(what);
    if (order === 'name') list = [...list].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    grid.setItems(list);
    strip.setItems(list);
    fill(title, nameOf(what));
    fill(titleCount, photos(list.length));
    nothing.hidden = list.length > 0;
    if (!list.length) fill(nothing, empty());
    drawNotice();
    chosen();
  }

  const nothing = h('div', { class: 'empty', hidden: true });
  function empty() {
    if (what === 'open') return [h('div', { class: 'big-check' }, icon('check')), h('h2', null, t('race.empty.open')), h('p', { class: 'muted' }, t('race.empty.open.text')), button(t('do.folder'), () => openFolder('race'), { look: 'primary', icon: 'open' })];
    return h('p', { class: 'muted' }, t('race.empty'));
  }

  function drawBar() {
    fill(bar,
      h('div', { class: 'bar-title' }, title, titleCount),
      segments([['grid', '', 'grid', t('do.grid'), KEYS.grid], ['large', '', 'photo', t('do.large'), KEYS.large]], view, setView, { label: t('menu.view') }),
      select([['time', t('race.order.time')], ['name', t('race.order.name')]], order, (v) => {
        order = v;
        refresh();
      }, { look: 'quiet', label: t('race.order') }),
      button(h('span', { class: 'label' }, t('race.openFolder')), () => openFolder(...(what[0] === '#' ? ['rider', what.slice(1)] : [['open', 'none'].includes(what) ? 'unknown' : 'race'])), { icon: 'open', 'aria-label': t('race.openFolder'), 'data-tip': t('race.openFolder.tip') }));
  }

  function drawNotice() {
    const c = race.counts;
    const late = wasSeen('unlisted.' + race.id) ? 0 : race.unlisted().length;
    const close = () => {
      shut = true;
      drawNotice();
    };
    fill(notice, shut || (what === 'open' && !c.open) ? null
      : race.failed.length ? message('bad', t('notice.failed', { n: race.failed.length }), [[t('notice.failed.show'), showFailed]], close)
        : late ? message('info', t('notice.unlisted', { n: late }), [[t('notice.unlisted.show'), addUnlisted, 'primary']], () => {
          markSeen('unlisted.' + race.id);
          drawNotice();
        })
          : c.open ? message('attention', t('notice.open', { n: c.open }), [[t('notice.open.check'), startCheck, 'primary']], close)
            : message('good', t('notice.done', { n: race.numbers.length }), [[t('do.folder'), () => openFolder('race')]], close));
    setStep(c.open ? 3 : 4);
  }

  function showFailed() {
    dialog({
      title: t('notice.failed', { n: race.failed.length }),
      body: [h('p', { class: 'muted' }, t('notice.failed.text')), h('ul', { class: 'failures selectable' }, race.failed.slice(0, 200).map((f) => h('li', null, f.file.split(/[\\/]/).at(-1), h('small', { class: 'faint' }, f.message))))],
      buttons: [[true, t('ok'), 'primary']],
    });
  }

  function setView(v) {
    view = v;
    if (v === 'large' && grid.at < 0) grid.choose(0, false);
    fill(center, v === 'large' ? large : [grid.el, nothing]);
    sizes.hidden = v === 'large';
    drawBar();
    chosen();
    if (v === 'large') {
      viewer.el.focus();
      requestAnimationFrame(() => strip.setAt(grid.at));
    } else {
      requestAnimationFrame(() => {
        grid.layout();
        grid.reveal(grid.at);
        grid.marks();
      });
      grid.el.focus();
    }
  }

  function chosen() {
    const list = view === 'large' ? [grid.items[grid.at]].filter(Boolean) : grid.selection();
    details.show(list.map((p) => race.photo(p.id)));
    fill(statusText, list.length > 1 ? t('race.chosen', { n: list.length, total: grid.items.length }) : list.length ? t('race.at', { n: grid.at + 1, total: grid.items.length }) : photos(grid.items.length));
    if (view === 'large' && list.length) {
      showLarge(race.photo(list[0].id));
      strip.setAt(grid.at);
      for (const i of [grid.at + 1, grid.at - 1]) if (grid.items[i]) new Image().src = picture('view', race.id, grid.items[i].id);
    }
  }

  function showLarge(p) {
    viewer.show({ small: picture('thumb', race.id, p.id), large: picture('view', race.id, p.id), full: picture('full', race.id, p.id) },
      marks ? p.candidates.filter((c) => c.score >= 0.2 || p.numbers.includes(c.number)).map((c) => ({ ...c, sure: p.numbers.includes(c.number) })) : []);
  }

  function resize(v) {
    size = Math.max(SIZES[0], Math.min(SIZES[1], v));
    slider.value = size;
    grid.setSize(size);
  }

  // ---- changing ----

  /** Do something with photos; when it is about many, count along. */
  async function counting(f) {
    let busy = null;
    try {
      return await f((n, total) => {
        if (total <= 15) return;
        busy ??= toast('', { stay: 0 });
        fill(busy.firstChild, t('saving', { n, total }));
      });
    } finally {
      busy?.remove();
    }
  }

  /** Change photos and say `text`, with a way back. True when all of it worked. */
  async function change(changes, text) {
    try {
      await counting((progress) => race.change(changes, progress));
      toast(text, { action: [t('do.undo'), () => step(true)] });
      return true;
    } catch (e) {
      await trouble(e);
      return false;
    }
  }

  /** Put photos in the folders of these numbers; none = looked at, no number to see. */
  async function save(list, numbers) {
    const changes = list.map((p) => ({ id: p.id, numbers, seen: true })).filter((c, i) => c.numbers.join() !== list[i].numbers.join() || list[i].open);
    if (changes.length) await change(changes, numbers.length ? t('saved', { photos: photos(changes.length), numbers: numbers.join(', ') }) : t('saved.none', { photos: photos(changes.length) }));
    (view === 'large' ? viewer.el : grid.el).focus();
  }

  const again = () => sortAgain(race.info, race.counts.manual, race.numbers.filter((n) => race.isUnlisted(n)));

  /** Who took part without being on the start list? */
  async function addUnlisted() {
    const list = race.unlisted();
    const numbers = await unlistedDialog(race);
    markSeen('unlisted.' + race.id);
    if (!numbers) return drawNotice();
    const wanted = new Map();
    for (const u of list.filter((u) => numbers.includes(u.number))) for (const p of u.photos) wanted.set(p, [...(wanted.get(p) ?? p.numbers), u.number]);
    await change([...wanted].map(([p, all]) => ({ id: p.id, numbers: all, seen: true })), t('unlisted.saved', { photos: photos(wanted.size), n: numbers.length }));
  }

  async function step(back) {
    try {
      const ids = await counting((progress) => race.step(back, progress));
      if (!ids.length) return;
      toast(t(back ? 'undone' : 'redone', { photos: photos(ids.length) }));
      const at = grid.items.findIndex((p) => p.id === ids[0]);
      if (at >= 0) grid.choose(at);
    } catch (e) {
      trouble(e);
    }
  }

  async function renumber(n) {
    const list = race.list('#' + n);
    const answer = await askText(t('renumber.title', { number: n }), t('renumber.label', { photos: photos(list.length) }), n, t('renumber.yes'));
    if (answer === null) return;
    const { numbers, wrong } = readNumbers(answer);
    if (wrong.length || !numbers.length) return toast(t('wrongNumber'), { look: 'bad' });
    const changes = list.map((p) => ({ id: p.id, numbers: [...new Set(p.numbers.flatMap((x) => (x === n ? numbers : [x])))], seen: true }));
    const here = what === '#' + n;
    if (await change(changes, t('saved', { photos: photos(changes.length), numbers: numbers.join(', ') })) && here) setWhat('#' + numbers[0]);
  }

  const openFolder = (which, number) => ask('open_folder', { run_id: race.id, which, number }).catch(trouble);

  function photoMenu(e) {
    const list = grid.selection().map((p) => race.photo(p.id));
    const [p] = list;
    const free = p.candidates.filter((c) => c.score >= 0.1 && !p.numbers.includes(c.number)).slice(0, 3);
    openMenu({ x: e.clientX, y: e.clientY }, [
      { text: t('do.number'), keys: KEYS.number, icon: 'hand', action: () => details.type() },
      ...(list.length === 1 ? free.map((c) => ({ text: t('menu.add', { number: c.number }), action: () => save(list, [...p.numbers, c.number]) })) : []),
      { text: t('do.noNumber'), icon: 'noNumber', action: () => save(list, []) },
      null,
      { text: t('do.large'), keys: KEYS.large, icon: 'photo', action: () => setView('large') },
      { text: t('do.reveal'), keys: KEYS.reveal, icon: 'outside', action: () => ask('show_photo', { run_id: race.id, id: p.id }).catch(trouble) },
    ]);
  }

  function riderMenu(n, at) {
    openMenu(at, [
      { text: t('race.show.rider', { number: n }), action: () => setWhat('#' + n) },
      { text: t('do.openFolder'), icon: 'open', action: () => openFolder('rider', n) },
      null,
      { text: t('renumber.menu'), icon: 'hand', action: () => renumber(n) },
    ]);
  }

  // ---- checking one by one ----

  function startCheck() {
    const queue = race.list('open');
    if (!queue.length) return;
    const start = what === 'open' && grid.items[grid.at] ? Math.max(0, queue.indexOf(grid.items[grid.at])) : 0;
    workspace.hidden = true;
    checking = check(root, race, queue, start, () => {
      checking = null;
      workspace.hidden = false;
      commands();
      refresh();
      setView(view);
    });
  }

  // ---- keys and menus ----

  const some = () => details.photos.length > 0;
  function commands() {
    provide({
      undo: { run: () => step(true), off: () => !race.past.length },
      redo: { run: () => step(false), off: () => !race.future.length },
      selectAll: () => {
        if (view === 'large') setView('grid');
        grid.all();
      },
      selectNone: { run: () => grid.clear(), off: () => !some() },
      number: { run: () => details.type(), off: () => !some() },
      noNumber: { run: () => save(details.photos, []), off: () => !some() },
      reveal: { run: () => ask('show_photo', { run_id: race.id, id: details.photos[0].id }).catch(trouble), off: () => !some() },
      grid: { run: () => setView('grid'), on: () => view === 'grid' },
      large: { run: () => setView('large'), on: () => view === 'large', off: () => !grid.items.length },
      check: { run: startCheck, off: () => !race.counts.open },
      unlisted: { run: addUnlisted, off: () => !race.unlisted().length },
      bigger: () => (view === 'large' ? viewer.zoomTo(viewer.zoom * 1.5) : resize(size * 1.2)),
      smaller: () => (view === 'large' ? viewer.zoomTo(viewer.zoom / 1.5) : resize(size / 1.2)),
      marks: {
        run: () => {
          marks = !marks;
          chosen();
        }, on: () => marks,
      },
      panels: {
        run: () => {
          panels = !panels;
          workspace.classList.toggle('bare', !panels);
        }, on: () => panels,
      },
      folder: () => openFolder('race'),
      again,
      putBack: async () => (await putBack(race.info)) && go('home'),
      forget: async () => (await forget(race.info)) && go('home'),
      help: () => startTour('race', TOUR),
    });
  }

  const keys = (e) => {
    if (checking || e.defaultPrevented || document.querySelector('dialog[open], .menu')) return;
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey;
    if (plain && /^\d$/.test(e.key) && !isTyping() && some()) {
      e.preventDefault();
      details.type(e.key);
    } else if (e.key === 'Escape') {
      if (isTyping()) {
        details.photos = [];
        chosen();
        (view === 'large' ? viewer.el : grid.el).focus();
      } else if (view === 'large') setView('grid');
      else grid.clear();
    } else if (view === 'large' && plain && !isTyping() && ['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key) && !e.target.closest('[role="radiogroup"]')) grid.key(e);
  };
  document.addEventListener('keydown', keys);

  const TOUR = [
    ['tour.race.rail', () => rail],
    ['tour.race.notice', () => notice.firstChild],
    ['tour.race.details', () => details.el],
    ['tour.race.folder', () => bar.lastChild],
  ];

  const workspace = h('div', { class: `workspace ${panels ? '' : 'bare'}` }, rail, h('div', { class: 'middle' }, bar, notice, center, status), details.el);
  root.append(workspace);
  commands();
  drawBar();
  refresh();
  setView(view);
  if (grid.at < 0 && grid.items.length) grid.choose(0);

  const off = [on('race', () => {
    if (checking) return;
    if (!isTyping()) details.photos = []; // what it says about them may be different now
    refresh();
  })];

  if (params.finished) finished();
  else firstTour('race', TOUR);

  async function finished() {
    delete params.finished;
    const c = race.counts;
    const found = c.all - c.open - c.none;
    const bare = !race.info.config.start_list.length;
    const late = race.unlisted().length;
    const rows = [['finished.sorted', found, 'number'], ['finished.riders', race.numbers.length, 'folder'], ['finished.open', c.open, 'question']];
    if (late) rows.push(['finished.unlisted', late, 'list']);
    const next = await dialog({
      look: 'finished', title: t('finished.title'),
      body: [h('p', { class: 'muted' }, t('finished.text', { name: race.info.name })),
        h('ul', { class: 'result' }, rows.map(([key, n, sign]) => h('li', null, icon(sign), h('b', null, num(n)), h('span', null, t(key, { n }))))),
        c.open > 0 && h('p', { class: 'muted' }, t(late ? 'finished.unlisted.text' : bare ? 'finished.open.list' : 'finished.open.text'))],
      buttons: late ? [['look', t('finished.look.all')], ['late', t('finished.unlisted.look'), 'primary']] : c.open ? [bare && ['list', t('finished.list'), 'aside'], ['look', t('finished.look.all')], ['check', t('finished.check'), 'primary']].filter(Boolean) : [['folder', t('do.folder')], ['look', t('finished.look.all'), 'primary']],
    });
    if (next === 'check') startCheck();
    else if (next === 'late') addUnlisted();
    else if (next === 'folder') openFolder('race');
    else if (next === 'list') again();
    else {
      if (what === 'open') setWhat('all');
      firstTour('race', TOUR);
    }
  }

  return {
    where: () => ({ what, view, order }),
    leave: () => {
      checking?.leave();
      document.removeEventListener('keydown', keys);
      off.forEach((f) => f());
    },
  };
}

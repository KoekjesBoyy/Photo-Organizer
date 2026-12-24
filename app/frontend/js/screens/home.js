// The start screen: a new race, or one of the earlier ones.

import { ask, picture } from '../backend.js';
import { h, fill, button, tool, place } from '../dom.js';
import { icon } from '../icons.js';
import { t, num, shortDay, clock } from '../i18n.js';
import { store, on, go } from '../store.js';
import { run } from '../commands.js';
import { meter, openMenu, trouble } from '../widgets.js';
import { setStep } from '../shell.js';
import { findRace, forget, putBack } from '../actions.js';

export function home(root) {
  setStep(0);
  const main = h('main', { class: 'home-main' });
  let live = null; // shows how far the race is that is being sorted
  root.append(
    h('nav', { class: 'home-side' },
      button(t('home.new'), () => run('new'), { look: 'primary large wide', icon: 'plus' }),
      button(t('home.open'), () => run('open'), { look: 'wide', 'data-tip': t('home.open.tip') }),
      h('div', { class: 'grow' }),
      h('button', { type: 'button', class: 'side-link', onclick: () => run('manual') }, icon('help'), t('do.manual')),
      h('button', { type: 'button', class: 'side-link', onclick: () => run('settings') }, icon('settings'), t('home.settings'))),
    main);

  const draw = () => fill(main, store.races.length ? races() : welcome());

  async function load() {
    try {
      store.races = await ask('list_races');
      draw();
    } catch (e) {
      trouble(e);
    }
  }
  load();
  const off = [on('finished', load), on('progress', (p) => (p ? live?.(p) : load()))];

  // ---- the first time ----

  function welcome() {
    const step = (n, name) => h('li', null, picture3(name), h('h3', null, `${n}. ${t(`home.step${n}.title`)}`), h('p', { class: 'muted' }, t(`home.step${n}`)));
    return h('div', { class: 'welcome' },
      h('h1', null, t('home.welcome')),
      h('p', { class: 'lead muted' }, t('home.welcome.text')),
      h('ol', { class: 'how' }, step(1, 'folder'), step(2, 'read'), step(3, 'sorted')),
      h('div', { class: 'drop' }, icon('folder'), h('div', { class: 'grow' }, h('b', null, t('home.drop')), h('p', { class: 'muted' }, t('home.drop.text'))),
        button(t('home.choose'), () => run('new'), { look: 'primary' })));
  }

  // ---- the races ----

  function races() {
    const waiting = store.races.filter((r) => ['reading', 'moving'].includes(r.state));
    const rest = store.races.filter((r) => !waiting.includes(r));
    return [
      waiting.map(unfinished),
      rest.length > 0 && h('h2', null, t('home.races')),
      rest.length > 0 && h('div', { class: 'races', role: 'table' },
        h('div', { class: 'races-head', role: 'row' }, ['name', 'day', 'photos', 'riders', 'state'].map((c) => h('span', { class: c, role: 'columnheader' }, t('home.col.' + c))), h('span')),
        rest.map(row)),
    ];
  }

  function unfinished(r) {
    const busy = store.progress?.run_id === r.run_id;
    const text = h('p', { class: 'muted' });
    const bar = meter();
    live = null;
    const show = (key, { done, total }) => {
      fill(text, t(key, { done, total }));
      bar.set(total ? done / total : 0);
    };
    if (busy) {
      live = (p) => show(p.phase === 'recognizing' ? 'home.busy.text' : 'phase.' + p.phase, p);
      live(store.progress);
    } else show(!r.reachable ? 'home.away' : r.state === 'moving' ? 'home.unfinished.moving' : 'home.unfinished.text', r);
    return h('section', { class: 'unfinished' },
      h('div', { class: 'grow' }, h('h2', null, busy ? t('home.busy', { name: r.name }) : t('home.unfinished', { name: r.name })), text, bar),
      r.reachable ? button(busy ? t('home.look') : t('home.goOn'), () => goOn(r), { look: 'primary', icon: busy ? null : 'play' }) : button(t('do.find'), () => findRace(r, load)),
      !busy && tool('more', t('home.more'), (e) => openMenu(e.currentTarget, [{ text: t('do.forget'), action: async () => (await forget(r)) && load() }], { side: 'right' })));
  }

  function row(r) {
    const undone = r.state === 'undone';
    const state = !r.reachable ? h('span', { class: 'faint' }, t('home.away'))
      : undone ? h('span', { class: 'faint' }, t('home.undone'))
        : r.open ? h('span', { class: 'to-do' }, t('home.toCheck', { n: r.open }))
          : h('span', { class: 'all-done' }, icon('check'), t('home.done'));
    const more = (at, side) => openMenu(at, [
      { text: !r.reachable ? t('do.find') : undone ? t('do.again') : t('home.openRace'), action: () => open(r) },
      { text: t('do.folder'), disabled: !r.reachable, action: () => ask('open_folder', { run_id: r.run_id, which: undone ? 'source' : 'race' }).catch(trouble) },
      null,
      { text: t('do.putBack'), disabled: !r.reachable || undone, action: async () => (await putBack(r)) && load() },
      { text: t('do.forget'), action: async () => (await forget(r)) && load() },
    ], { side });
    return h('div', { class: `race-row ${r.reachable && !undone ? '' : 'dim'}`, role: 'row', oncontextmenu: (e) => {
      e.preventDefault();
      more({ x: e.clientX, y: e.clientY });
    } },
    h('button', { type: 'button', class: 'race-open', onclick: () => open(r) },
      h('span', { class: 'name' },
        h('span', { class: 'cover' }, r.cover && !undone ? h('img', { src: picture('thumb', r.run_id, r.cover), alt: '', onerror: (e) => e.currentTarget.remove() }) : icon('photo')),
        h('span', { class: 'cut' }, h('b', { class: 'cut' }, r.name), h('small', { class: 'cut faint', 'data-tip': r.source }, place(r.source, { parent: true })))),
      h('span', { class: 'day' }, shortDay(r.started_at), h('small', { class: 'faint' }, clock(r.started_at))),
      h('span', { class: 'photos' }, num(r.total)),
      h('span', { class: 'riders' }, undone ? '–' : num(r.riders)),
      h('span', { class: 'state' }, state)),
    tool('more', t('home.more'), (e) => more(e.currentTarget, 'right')));
  }

  function open(r) {
    if (!r.reachable) findRace(r, load);
    else if (r.state === 'undone') go('new', { path: r.source, config: r.config });
    else go('race', { id: r.run_id });
  }

  async function goOn(r) {
    if (store.progress) return go('sorting');
    try {
      await ask('resume_run', { run_id: r.run_id });
      go('sorting', { config: r.config, name: r.name, id: r.run_id });
    } catch (e) {
      trouble(e);
    }
  }

  return { leave: () => off.forEach((f) => f()) };
}

/** The three steps, drawn. */
function picture3(name) {
  const el = h('div', { class: 'how-picture', 'aria-hidden': 'true' });
  const bike = (x, y, s, plate) =>
    `<g transform="translate(${x} ${y}) scale(${s})"><circle cx="8" cy="31" r="7"/><circle cx="43" cy="31" r="7"/><path d="M8 31l9-13h14l12 13M17 18l-6-5h-4M31 18l5-8h5M22 18l-2-6 6-5 6 4"/><circle cx="25" cy="4" r="3.4"/>${plate ? `<rect class="p" x="33" y="11" width="13" height="9" rx="1.6"/>` : ''}</g>`;
  const art = {
    folder: `<path d="M22 100V26h34l9 11h73v63z"/>${[0, 1, 2].map((i) => `<g transform="translate(${34 + i * 32} 52)"><rect class="s" width="27" height="36" rx="1.5"/></g>`).join('')}${bike(36, 58, 0.44)}${bike(68, 58, 0.44)}${bike(100, 58, 0.44)}`,
    read: `<rect x="16" y="20" width="128" height="80" rx="2"/>${bike(44, 38, 1.35, true)}<path class="a" d="M83 46v-6h6M111 46v-6h-6M83 68v6h6M111 68v6h-6"/>`,
    sorted: [['18', 14], ['42', 62], ['7', 110]].map(([n, x]) => `<g transform="translate(${x} 38)"><path d="M0 44V0h14l4 5h20v39z"/><rect class="p" x="8" y="15" width="22" height="16" rx="2.4"/><text x="19" y="27.6">${n}</text></g>`).join(''),
  };
  el.innerHTML = `<svg viewBox="0 0 160 120">${art[name]}</svg>`;
  return el;
}

// The start screen: a new race, or one of the earlier ones.

import { ask, picture } from '../backend.js';
import { h, fill, button, tool, place } from '../dom.js';
import { icon } from '../icons.js';
import { t, num, shortDay, clock } from '../i18n.js';
import { store, on, go } from '../store.js';
import { run } from '../commands.js';
import { meter, openMenu, trouble } from '../widgets.js';
import { setStep } from '../shell.js';
import { findRace, forget, openRace, putBack } from '../actions.js';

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
        button(t('home.choose'), () => go('new', { choosing: true }), { look: 'primary' })));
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
      { text: !r.reachable ? t('do.find') : undone ? t('do.again') : t('home.openRace'), action: () => openRace(r, load) },
      { text: t('do.folder'), disabled: !r.reachable, action: () => ask('open_folder', { run_id: r.run_id, which: undone ? 'source' : 'race' }).catch(trouble) },
      null,
      { text: t('do.putBack'), disabled: !r.reachable || undone, action: async () => (await putBack(r)) && load() },
      { text: t('do.forget'), action: async () => (await forget(r)) && load() },
    ], { side });
    return h('div', { class: `race-row ${r.reachable && !undone ? '' : 'dim'}`, role: 'row', oncontextmenu: (e) => {
      e.preventDefault();
      more({ x: e.clientX, y: e.clientY });
    } },
    h('button', { type: 'button', class: 'race-open', onclick: () => openRace(r, load) },
      h('span', { class: 'name' },
        h('span', { class: 'cover' }, r.cover && !undone ? h('img', { src: picture('thumb', r.run_id, r.cover), alt: '', onerror: (e) => e.currentTarget.remove() }) : icon('photo')),
        h('span', { class: 'cut' }, h('b', { class: 'cut' }, r.name), h('small', { class: 'cut faint', 'data-tip': r.source }, place(r.source, { parent: true })))),
      h('span', { class: 'day' }, shortDay(r.started_at), h('small', { class: 'faint' }, clock(r.started_at))),
      h('span', { class: 'photos' }, num(r.total)),
      h('span', { class: 'riders' }, undone ? '–' : num(r.riders)),
      h('span', { class: 'state' }, state)),
    tool('more', t('home.more'), (e) => more(e.currentTarget, 'right')));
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

/** A rider on a motocross bike from the side, about 100 wide and 74 high. */
const RIDER = `<circle class="tyre" cx="20" cy="58" r="13"/><circle class="tyre" cx="81" cy="57" r="14"/>
  <path class="metal" d="M20 58l27-5M81 57L69.500 25l-6-4"/>
  <path class="bike" d="M44 44h20l-3 17.500H46.500zM5 27q17 6 33 5l15-4q10-2 17 2.500l-7.500 15.500-15 2-19-3Q16 38 5 27zM67 35q18-7 31 6-16-4-29 1z"/>
  <path class="rider" stroke-width="7" d="M58.500 44L49 59.500l6 1"/><path class="rider" stroke-width="9" d="M57.500 43L40 27.500l13.500-13"/><path class="rider" stroke-width="5" d="M54.500 15l5 11.500 7-4.500"/>
  <path class="helmet" d="M55.500 8.500Q56 0 64.500-.500q6 0 8.300 4.300l9-1.300-7.600 5.200 1.300 6.300-7.200 3.300q-11 .2-12.800-8.800z"/><path class="gap" d="M67.500 6.800l7 .2.600 4.200-6-.2z"/>`;

/** The three steps, drawn. */
function picture3(name) {
  const el = h('div', { class: 'how-picture', 'aria-hidden': 'true' });
  const rider = (x, y, s) => `<g transform="translate(${x} ${y}) scale(${s})">${RIDER}</g>`;
  const plate = (x, y, n) => `<rect class="p" x="${x - 11}" y="${y - 8}" width="22" height="16" rx="2.4"/><text x="${x}" y="${y + 4.6}">${n}</text>`;
  const art = {
    folder: `<path d="M20 100V26h34l9 11h77v63z"/>${[30, 65, 100].map((x) => `<rect class="sky" x="${x}" y="54" width="30" height="23" rx="1.5"/>${rider(x + 4.5, 58.5, 0.21)}`).join('')}`,
    read: `<rect class="sky" x="12" y="16" width="136" height="88" rx="2"/><path d="M22 95.500h116"/>${rider(29, 27.5, 0.95)}<path class="p" d="M52.500 58.500l14 1.500-1.500 10.500-9.500-1.500z"/><text class="small" x="59.300" y="67.800">42</text><path class="a" d="M49 60v-5.500h5.500M65 54.500h5.500V60M49 69v5.500h5.500M65 74.500h5.500V69"/>${plate(47, 41, 42)}`,
    sorted: [['18', 14], ['42', 62], ['7', 110]].map(([n, x]) => `<g transform="translate(${x} 38)"><path d="M0 44V0h14l4 5h20v39z"/>${plate(19, 24, n)}</g>`).join(''),
  };
  el.innerHTML = `<svg viewBox="0 0 160 120">${art[name]}</svg>`;
  return el;
}

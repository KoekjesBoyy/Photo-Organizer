// Persistent left sidebar: brand, the 4 steps, model status, settings/help, version.
import { state, on } from './state.js';
import { t, photos } from './i18n.js';
import { icon } from './icons.js';
import { h, clear, plate } from './ui.js';
import { go } from './router.js';
import { api } from './api.js';
import { openSettings } from './screens/settings.js';
import { openHelp } from './screens/help.js';

const STEPS = ['setup', 'progress', 'results', 'review'];

function stepState(name) {
  const current = state.screen;
  const idx = STEPS.indexOf(name);
  const curIdx = STEPS.indexOf(current);
  if (name === current) return 'current';
  if (name === 'setup') return state.scan ? 'done' : 'todo';
  if (name === 'progress') return state.run.result ? 'done' : 'todo';
  if (name === 'results') return state.run.result && curIdx > idx ? 'done' : 'todo';
  return 'todo';
}

function stepClickable(name) {
  if (state.run.active) return name === 'progress';
  if (name === 'setup') return true;
  if (name === 'progress') return false;
  if (name === 'results') return !!state.run.result;
  if (name === 'review') return !!state.run.result && state.run.result.unknown > 0 && !state.run.undone;
  return false;
}

function stepSub(name) {
  if (name === 'setup' && state.scan && state.scan.photo_count > 0) return photos(state.scan.photo_count);
  if (name === 'progress' && state.run.active) return t('nav.sub.running');
  if (name === 'results' && state.run.result) return t('nav.sub.done');
  if (name === 'review' && state.run.result && !state.run.undone) {
    const left = state.review.loaded ? state.review.items.length - state.review.outcomes.size : state.run.result.unknown;
    return left > 0 ? t('nav.sub.unknown', { n: left }) : null;
  }
  return null;
}

export function renderSidebar() {
  const root = document.getElementById('sidebar');
  clear(root);
  root.setAttribute('aria-label', t('nav.aria'));

  root.append(h('div', { class: 'brand' },
    h('div', { class: 'brand__mark', 'aria-hidden': 'true' }, plate('MX')),
    h('div', null, h('div', { class: 'brand__name' }, t('app.name')), h('div', { class: 'brand__sub' }, t('app.tagline'))),
  ));

  const list = h('ol', { class: 'steps' });
  STEPS.forEach((name, i) => {
    const st = stepState(name);
    const clickable = stepClickable(name);
    const sub = stepSub(name);
    const b = h('button', {
      type: 'button', class: 'step', dataset: { state: st, clickable: String(clickable) },
      disabled: !clickable && st !== 'current', 'aria-current': st === 'current' ? 'step' : null,
      onClick: () => { if (clickable && state.screen !== name) go(name); },
    },
      h('span', { class: 'step__num', 'aria-hidden': 'true' }, st === 'done' ? icon('check') : String(i + 1)),
      h('span', null,
        h('span', { class: 'sr-only' }, t('nav.stepLabel', { n: i + 1 }) + ': '),
        h('div', { class: 'step__label' }, t('nav.step' + (i + 1))),
        sub ? h('div', { class: 'step__sub' }, sub) : null,
      ),
    );
    list.append(h('li', null, b));
  });
  root.append(list);
  root.append(h('div', { class: 'sidebar__spacer' }));

  const foot = h('div', { class: 'sidebar__foot' });
  const info = state.appInfo;
  const ok = !info || info.models_ok !== false;
  foot.append(h('div', { class: 'status-pill', dataset: { state: ok ? 'ok' : 'warn' }, title: ok ? '' : t('models.missingHint', { dir: info.models_dir }) },
    icon(ok ? 'shield' : 'warning'), h('span', null, ok ? t('models.ok') : t('models.missing'))));
  foot.append(h('button', { type: 'button', class: 'sidebar-btn', onClick: () => openSettings() }, icon('sliders'), t('nav.settings')));
  foot.append(h('button', { type: 'button', class: 'sidebar-btn', onClick: () => openHelp() }, icon('help'), t('nav.help')));
  foot.append(h('div', { class: 'sidebar__version' }, info ? t('app.version', { version: info.version }) : '', api.isMock ? ' · ' + t('app.mock') : ''));
  root.append(foot);
}

on('navigate', renderSidebar);
on('state', renderSidebar);
on('lang', renderSidebar);

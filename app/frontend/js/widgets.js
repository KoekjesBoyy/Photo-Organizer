// Menus, dialogs, messages and other things that more than one screen uses.

import { h, fill, button, keyText } from './dom.js';
import { icon } from './icons.js';
import { t, failure } from './i18n.js';
import { log } from './backend.js';

// ---- short explanations at the pointer ---------------------------------------------------

const tip = h('div', { class: 'tip', role: 'tooltip', hidden: true });
let tipTimer = 0;
let still = ''; // where the pointer was pressed: what appears under it was not pointed at

function showTip(el) {
  fill(tip, el.dataset.tip, el.dataset.keys && h('span', { class: 'keys' }, el.dataset.keys));
  (el.closest('dialog') ?? document.body).append(tip);
  tip.hidden = false;
  const r = el.getBoundingClientRect();
  const w = tip.offsetWidth;
  const below = r.bottom + 6 + tip.offsetHeight < innerHeight;
  tip.style.left = `${Math.max(6, Math.min(innerWidth - w - 6, r.left + r.width / 2 - w / 2))}px`;
  tip.style.top = `${below ? r.bottom + 6 : r.top - 6 - tip.offsetHeight}px`;
}

function hideTip() {
  clearTimeout(tipTimer);
  tip.hidden = true;
}

document.addEventListener('pointerover', (e) => {
  hideTip();
  const el = e.target.closest?.('[data-tip]');
  if (still === `${e.clientX} ${e.clientY}`) return;
  if (el && el.dataset.tip) tipTimer = setTimeout(() => el.isConnected && showTip(el), 450);
});
document.addEventListener('pointerdown', (e) => (still = `${e.clientX} ${e.clientY}`), true);
for (const what of ['pointerdown', 'keydown', 'wheel', 'blur']) window.addEventListener(what, hideTip, { capture: true, passive: true });

// ---- menus -------------------------------------------------------------------------------

let menu = null;

export function closeMenu() {
  if (!menu) return;
  const { el, anchor, back, closed } = menu;
  menu = null;
  el.remove();
  anchor?.setAttribute('aria-expanded', 'false');
  if (back?.isConnected) back.focus({ preventScroll: true });
  closed?.();
}

/**
 * Open a menu under `anchor` (an element) or at `{ x, y }`. Items:
 * `{ text, action, icon?, keys?, checked?, disabled? }`, `{ note }` or `null` for a line.
 */
export function openMenu(anchor, items, { side, closed } = {}) {
  closeMenu();
  const marks = items.some((i) => i && ('checked' in i || i.icon));
  const el = h('div', { class: 'menu', role: 'menu', tabindex: -1 },
    items.map((item) => {
      if (!item) return h('hr');
      if (item.note) return h('p', null, item.note);
      const choose = () => {
        closeMenu();
        item.action();
      };
      const mark = item.checked ? icon('check') : item.icon ? icon(item.icon) : null;
      return h('button', {
        type: 'button', role: 'checked' in item ? 'menuitemcheckbox' : 'menuitem', 'aria-checked': 'checked' in item ? String(!!item.checked) : null,
        disabled: item.disabled, onclick: choose, onpointerenter: (e) => e.currentTarget.focus({ preventScroll: true }),
      }, marks && h('span', { class: 'mark' }, mark), h('span', null, item.text), item.keys && h('span', { class: 'keys' }, keyText(item.keys)));
    }));
  const isEl = anchor instanceof Element;
  ((isEl && anchor.closest('dialog')) || document.body).append(el); // a dialog is on top of the page
  const r = isEl ? anchor.getBoundingClientRect() : { left: anchor.x, right: anchor.x, top: anchor.y, bottom: anchor.y };
  const x = side === 'right' ? r.right - el.offsetWidth : r.left;
  const below = r.bottom + el.offsetHeight + 8 < innerHeight;
  el.style.left = `${Math.max(6, Math.min(innerWidth - el.offsetWidth - 6, x))}px`;
  el.style.top = `${below ? r.bottom + 2 : Math.max(6, r.top - el.offsetHeight - 2)}px`;
  menu = { el, anchor: isEl ? anchor : null, back: document.activeElement, closed };
  if (isEl) anchor.setAttribute('aria-expanded', 'true');
  el.addEventListener('keydown', (e) => {
    const all = [...el.querySelectorAll('button:not(:disabled)')];
    const at = all.indexOf(document.activeElement);
    const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? all.length - 1 : at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (to !== undefined) all[(to + all.length) % all.length]?.focus();
    else if (e.key === 'Escape' || e.key === 'Tab') closeMenu();
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  (el.querySelector('[aria-checked="true"]') ?? el.querySelector('button:not(:disabled)') ?? el).focus({ preventScroll: true });
  return el;
}

document.addEventListener('pointerdown', (e) => {
  if (menu && !menu.el.contains(e.target) && !menu.anchor?.contains(e.target)) closeMenu();
}, true);
window.addEventListener('blur', closeMenu);
window.addEventListener('resize', closeMenu);
document.addEventListener('contextmenu', (e) => {
  if (!e.target.closest('.selectable, .field')) e.preventDefault();
});

/** A field that opens a menu to choose from. `choices`: `[[value, text], …]`. */
export function select(choices, value, change, { look = '', label } = {}) {
  const text = h('span', { class: 'cut' });
  const el = h('button', { type: 'button', class: `select ${look}`, 'aria-haspopup': 'menu', 'aria-label': label }, text, icon('down'));
  const show = () => fill(text, choices.find(([v]) => v === value)?.[1] ?? '');
  el.addEventListener('click', () => {
    if (menu?.anchor === el) return closeMenu();
    openMenu(el, choices.map(([v, name]) => ({
      text: name, checked: v === value, action: () => {
        value = v;
        show();
        change(v);
      },
    })));
  });
  show();
  return el;
}

/** A few choices next to each other. `choices`: `[[value, text, icon?, tip?, keys?], …]`. */
export function segments(choices, value, change, { look = '', label } = {}) {
  const el = h('div', { class: `segments ${look}`, role: 'radiogroup', 'aria-label': label });
  const buttons = choices.map(([v, text, name, hint, keys]) =>
    h('button', { type: 'button', role: 'radio', 'data-tip': hint, 'data-keys': keyText(keys), 'aria-label': text || hint, onclick: () => set(v, true) }, name && icon(name), text));
  function set(v, tell) {
    choices.forEach(([w], i) => {
      buttons[i].setAttribute('aria-checked', String(w === v));
      buttons[i].tabIndex = w === v ? 0 : -1;
    });
    if (tell && v !== value) change(v);
    value = v;
  }
  el.addEventListener('keydown', (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    e.stopPropagation();
    const i = (choices.findIndex(([v]) => v === value) + step + choices.length) % choices.length;
    set(choices[i][0], true);
    buttons[i].focus();
  });
  el.append(...buttons);
  set(value, false);
  el.set = (v) => set(v, false);
  return el;
}

/** Something that is on or off, with an explanation under it. */
export function toggle(text, hint, value, change) {
  const el = h('button', { type: 'button', class: 'switch', role: 'switch' }, h('i'), h('span', { class: 'grow' }, text, hint && h('small', null, hint)));
  const set = (v) => {
    value = v;
    el.setAttribute('aria-checked', String(v));
  };
  el.addEventListener('click', () => {
    set(!value);
    change(value);
  });
  set(value);
  return el;
}

/** A part of a panel that can be folded away. */
export function section(title, open, ...children) {
  const body = h('div', { class: 'section-body' }, children);
  const head = h('button', { type: 'button', class: 'section-head', onclick: () => set(body.hidden) }, icon('down'), h('span', { class: 'grow' }, title));
  const el = h('section', { class: 'section' }, head, body);
  function set(v) {
    body.hidden = !v;
    head.setAttribute('aria-expanded', String(v));
  }
  set(open);
  el.set = set;
  return el;
}

/** A bar for how far something is, 0…1. */
export function meter(part = 0) {
  const el = h('div', { class: 'meter', role: 'progressbar', 'aria-valuemin': 0, 'aria-valuemax': 100 }, h('i'));
  el.set = (v) => {
    el.classList.toggle('busy', v == null);
    el.style.setProperty('--part', v ?? 0);
    if (v != null) el.setAttribute('aria-valuenow', Math.round(100 * v));
  };
  el.set(part);
  return el;
}

// ---- dialogs -----------------------------------------------------------------------------

/** Put a dialog on the screen, above everything else. */
export function showDialog(el) {
  closeMenu();
  document.body.append(el);
  el.showModal();
}

/**
 * Ask something. `buttons`: `[[value, text, look], …]`, the last one is for Enter. Gives the
 * value of the button, or null when the dialog was closed in another way.
 */
export function dialog({ title, body, buttons, look = '', setup }) {
  return new Promise((resolve) => {
    let value = null;
    const el = h('dialog', { class: look, 'aria-label': title });
    const foot = buttons.map(([v, text, kind = '']) => button(text, () => {
      value = v;
      el.close();
    }, { look: kind === 'aside' ? 'quiet aside' : kind }));
    el.append(h('div', { class: 'dialog-body' }, title && h('h2', null, title), body), h('div', { class: 'dialog-foot' }, foot));
    el.addEventListener('close', () => {
      el.remove();
      resolve(value);
    });
    showDialog(el);
    const main = foot.at(-1);
    main?.focus();
    setup?.(el, main);
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && e.target.tagName === 'INPUT') {
        e.preventDefault(); // or it would also press the button that gets the focus back
        if (!main.disabled) main.click();
      }
      e.stopPropagation();
    });
  });
}

/** Yes or no. */
export const confirm = (title, text, yes, look = 'primary') =>
  dialog({ title, body: [].concat(text).map((p) => h('p', { class: 'muted' }, p)), buttons: [[false, t('cancel')], [true, yes, look]] });

/** Ask for a line of text; null when it was called off. */
export async function ask(title, label, value, yes) {
  const input = h('input', { class: 'field', value, 'aria-label': label, maxlength: 60 });
  const ok = await dialog({
    title, body: h('label', null, h('span', { class: 'muted small' }, label), input), buttons: [[false, t('cancel')], [true, yes, 'primary']],
    setup: (_, main) => {
      const check = () => (main.disabled = !input.value.trim());
      input.addEventListener('input', check);
      check();
      input.select();
      input.focus();
    },
  });
  return ok ? input.value.trim() : null;
}

/** Something did not work: say so, in a dialog. */
export function trouble(e, title = t('error.title')) {
  log('warn', `${e.code}: ${e.message}`);
  return dialog({ title, body: h('p', { class: 'muted selectable' }, failure(e)), buttons: [[true, t('ok'), 'primary']] });
}

// ---- messages at the bottom --------------------------------------------------------------

let toasts = null;

/** A short message. `action`: `[text, function]`. */
export function toast(text, { look = '', action, stay = 6000 } = {}) {
  toasts ??= h('div', { class: 'toasts', role: 'status', 'aria-live': 'polite' });
  document.body.append(toasts);
  const el = h('div', { class: `toast ${look} ${stay ? 'passing' : ''}` }, h('span', null, text),
    action && h('button', { type: 'button', onclick: () => {
      el.remove();
      action[1]();
    } }, action[0]),
    h('button', { type: 'button', class: 'shut', 'aria-label': t('close'), onclick: () => el.remove() }, icon('close')));
  for (const old of toasts.querySelectorAll('.passing')) old.remove(); // what is done now matters
  toasts.append(el);
  if (stay) setTimeout(() => el.remove(), stay);
  return el;
}

/** An Office-like bar over the photos that says what is next. */
export function message(look, text, actions = [], shut) {
  const names = { attention: 'warning', good: 'check', info: 'info', bad: 'warning' };
  return h('div', { class: `message ${look}`, role: 'status' }, icon(names[look]), h('span', { class: 'grow' }, text),
    actions.map(([label, f, kind = '']) => button(label, f, { look: kind })),
    shut && h('button', { type: 'button', class: 'tool', 'aria-label': t('close'), 'data-tip': t('close'), onclick: shut }, icon('close')));
}

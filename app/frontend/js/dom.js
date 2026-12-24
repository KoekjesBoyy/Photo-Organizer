// Making and changing elements.

import { icon } from './icons.js';

/**
 * An element: `h('p', { class: 'muted', onclick: f }, 'text', other)`. Children that are
 * null or false are left out.
 */
export function h(tag, props, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue;
    if (name.startsWith('on')) el.addEventListener(name.slice(2), value);
    else if (name === 'data') Object.assign(el.dataset, value);
    else if (name === 'vars') Object.entries(value).forEach(([k, v]) => el.style.setProperty(k, v));
    else if (name === 'value') el.value = value;
    else el.setAttribute(name, value === true ? '' : value);
  }
  el.append(...flat(children));
  return el;
}

const flat = (children) => children.flat(Infinity).filter((c) => c != null && c !== false);

/** Replace what is in `el`. */
export function fill(el, ...children) {
  el.replaceChildren(...flat(children));
  return el;
}

/**
 * A picture in a list, that is only asked for when it can be seen. The app begins with the one it
 * was asked for last, so the top one goes last.
 */
export function pictureInList(src, onerror) {
  const img = h('img', { data: { src }, alt: '', onerror });
  inSight.observe(img);
  return img;
}
const inSight = new IntersectionObserver((pictures) => {
  for (const { target, isIntersecting } of pictures.reverse()) {
    if (!isIntersecting) continue;
    inSight.unobserve(target);
    target.src = target.dataset.src;
  }
});

/** The shortcut in the way of this computer: `Mod+Shift+N` is ⇧⌘N or Ctrl+Shift+N. */
export const isMac = /Mac/.test(window.navigator.platform);
export function keyText(keys) {
  if (!keys) return '';
  const parts = keys.split('+').map((k) => (k === '' ? '+' : k));
  if (!isMac) return parts.map((k) => ({ Mod: 'Ctrl', Up: '↑', Down: '↓' })[k] ?? k).join('+');
  const sign = { Mod: '⌘', Shift: '⇧', Alt: '⌥', Enter: '↩', Esc: 'esc', Up: '↑', Down: '↓' };
  return ['Alt', 'Shift', 'Mod'].filter((k) => parts.includes(k)).map((k) => sign[k]).join('') + (sign[parts.at(-1)] ?? parts.at(-1));
}

/** The name of a key press, e.g. `Mod+Shift+Z`. */
export function pressed(e) {
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const names = { ' ': 'Space', Escape: 'Esc', ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right' };
  const key = names[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key);
  return (mod ? 'Mod+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey && /^[A-Z]$|^.{2,}$/.test(key) ? 'Shift+' : '') + key;
}

/**
 * A folder the way Office shows it, `Afbeeldingen › 2026 › Halle`: without what every folder
 * of this person starts with, and only its last part when it is long.
 */
export function place(path, { most = 3, parent = false } = {}) {
  const parts = path.split(/[\\/]/).filter(Boolean);
  const start = [/^[A-Z]:\\Users\\[^\\]+/i, /^\/(Users|home|media)\/[^/]+/, /^\/run\/media\/[^/]+/, /^\/Volumes/].map((r) => path.match(r)?.[0]).find(Boolean);
  if (start) parts.splice(0, start.split(/[\\/]/).filter(Boolean).length);
  if (parent) parts.pop();
  return (parts.length > most ? '… › ' : '') + parts.slice(-most).join(' › ');
}
export const folderName = (path) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

export const isTyping = (el = document.activeElement) => !!el && (el.tagName === 'INPUT' ? el.type !== 'range' : el.tagName === 'TEXTAREA');

/** A button with text: `button('Save', save, { look: 'primary', icon: 'check' })`. */
export function button(text, action, { look = '', icon: name, keys, tip, ...props } = {}) {
  return h('button', { type: 'button', class: `btn ${look}`, onclick: action, 'data-tip': tip, ...props }, name && icon(name), text, keys && h('span', { class: 'keys' }, keyText(keys)));
}

/** A button with only an icon; `tip` says what it does. */
export function tool(name, tip, action, { keys, ...props } = {}) {
  return h('button', { type: 'button', class: 'tool', 'aria-label': tip, 'data-tip': tip, 'data-keys': keyText(keys), onclick: action, ...props }, icon(name));
}

/** A race number as it looks on a bike. */
export const plate = (number, look = '') => h('span', { class: `plate ${look}` }, number);

// DOM helpers and shared widgets: h(), plates, toasts, modal/confirm/prompt, switch, segmented.
import { t } from './i18n.js';
import { icon } from './icons.js';

/** Hyperscript-style element builder. h('div', {class:'x', onClick}, child, ...) */
export function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'html') el.innerHTML = v;
      else if (k === 'text') el.textContent = v;
      else if (k === 'style' && typeof v === 'object') Object.assign(el.style, v);
      else if (k === 'dataset') Object.assign(el.dataset, v);
      else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
      else if (v === true) el.setAttribute(k, '');
      else el.setAttribute(k, String(v));
    }
  }
  append(el, children);
  return el;
}

export function append(el, children) {
  for (const c of children.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

export function clear(el) { while (el.firstChild) el.removeChild(el.firstChild); return el; }

/** Shorten a long absolute path for display, keeping the last segments. */
export function shortPath(path, max = 48) {
  if (!path) return '';
  if (path.length <= max) return path;
  const parts = path.split(/[\\/]+/).filter(Boolean);
  let out = '';
  for (let i = parts.length - 1; i >= 0; i--) {
    const next = parts[i] + (out ? '/' + out : '');
    if (next.length > max - 2 && out) break;
    out = next;
  }
  return '…/' + out;
}

/** Path display: the parent part shrinks with an ellipsis, the last segment always stays visible. */
export function pathEl(path, max) {
  const short = shortPath(path, max);
  const idx = Math.max(short.lastIndexOf('/'), short.lastIndexOf('\\'));
  const parent = idx >= 0 ? short.slice(0, idx + 1) : '';
  const name = idx >= 0 ? short.slice(idx + 1) : short;
  return h('span', { class: 'path', title: path },
    parent ? h('span', { class: 'path__parent' }, parent) : null,
    h('span', { class: 'path__name' }, name));
}

export function btn(label, opts = {}) {
  const { kind = 'secondary', size, iconName, iconRight, onClick, disabled, kbd, cls = '', type = 'button', title } = opts;
  const el = h('button', { type, class: `btn btn--${kind} ${size ? 'btn--' + size : ''} ${cls}`, disabled, onClick, title, 'aria-label': opts.ariaLabel });
  if (iconName) el.append(icon(iconName));
  if (label != null) el.append(h('span', null, label));
  if (kbd) el.append(h('span', { class: 'btn__kbd', 'aria-hidden': 'true' }, kbd));
  if (iconRight) el.append(icon(iconRight));
  return el;
}

// ---- number plates ----------------------------------------------------------
/** plate('18') | plate(null) (unknown) | plate(['18','24']) (stack) */
export function plate(number, opts = {}) {
  const { size = '', ghost = false } = opts;
  if (Array.isArray(number)) {
    if (number.length === 0) return plate(null, opts);
    if (number.length === 1) return plate(number[0], opts);
    return h('span', { class: 'plate-stack', title: number.join(', ') }, number.slice(0, 3).map((n) => plate(n, opts)));
  }
  const cls = ['plate', size ? 'plate--' + size : '', ghost ? 'plate--ghost' : ''];
  if (number == null || number === '' || number === '?') {
    cls.push('plate--unknown');
    return h('span', { class: cls.join(' '), 'aria-label': t('results.unknownTile') }, '?');
  }
  return h('span', { class: cls.join(' ') }, String(number));
}

// ---- toasts ------------------------------------------------------------------
export function toast({ kind = 'info', title, message, timeout = 6000 }) {
  const root = document.getElementById('toast-root');
  const iconName = kind === 'error' ? 'warning' : kind === 'success' ? 'checkCircle' : kind === 'warn' ? 'warning' : 'info';
  const el = h('div', { class: 'toast', dataset: { kind }, role: kind === 'error' ? 'alert' : 'status' },
    icon(iconName),
    h('div', null, title ? h('strong', null, title) : null, message ? h('p', null, message) : null),
    h('button', { type: 'button', class: 'icon-btn', 'aria-label': t('common.close'), onClick: () => remove() }, icon('close')),
  );
  let timer = null;
  function remove() {
    if (!el.isConnected) return;
    clearTimeout(timer);
    el.classList.add('is-leaving');
    setTimeout(() => el.remove(), 200);
  }
  root.append(el);
  while (root.children.length > 4) root.firstElementChild.remove();
  if (timeout > 0) timer = setTimeout(remove, timeout);
  return { remove };
}

export function showError(err) {
  const message = (err && err.message) ? err.message : String(err);
  toast({ kind: 'error', title: t('error.title'), message: message + ' — ' + t('error.hint'), timeout: 10000 });
}

// ---- modals ------------------------------------------------------------------
let openModals = [];

export function openModal({ title, body, actions = [], wide = false, iconName, iconKind = 'info', cls = '', onClose, closeLabel }) {
  const root = document.getElementById('modal-root');
  const previouslyFocused = document.activeElement;
  let closed = false;

  const titleId = 'modal-title-' + Math.random().toString(36).slice(2, 8);
  const modal = h('div', { class: `modal ${wide ? 'modal--wide' : ''} ${cls}`, role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': titleId });
  const backdrop = h('div', { class: 'modal-backdrop' }, modal);

  function close(result) {
    if (closed) return;
    closed = true;
    backdrop.remove();
    openModals = openModals.filter((m) => m !== api);
    document.removeEventListener('keydown', onKey, true);
    if (onClose) onClose(result);
    if (previouslyFocused && previouslyFocused.focus) previouslyFocused.focus({ preventScroll: true });
  }
  function onKey(e) {
    if (openModals[openModals.length - 1] !== api) return;
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(null); }
    if (e.key === 'Tab') {
      const f = focusables();
      if (!f.length) return;
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    }
  }
  function focusables() {
    return [...modal.querySelectorAll('button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])')];
  }

  if (iconName) modal.append(h('div', { class: `modal-icon modal-icon--${iconKind}` }, icon(iconName)));
  modal.append(h('div', { class: 'modal__head' },
    h('h2', { id: titleId }, title),
    h('button', { type: 'button', class: 'icon-btn', 'aria-label': closeLabel || t('common.close'), onClick: () => close(null) }, icon('close')),
  ));
  const bodyEl = h('div', { class: 'modal__body' });
  append(bodyEl, [body]);
  modal.append(bodyEl);
  if (actions.length) {
    modal.append(h('div', { class: 'modal__actions' }, actions.map((a) => {
      const b = btn(a.label, { kind: a.kind || 'secondary', iconName: a.iconName, size: a.size, onClick: async () => {
        if (a.onClick) { const r = await a.onClick(); if (r === false) return; }
        if (a.close !== false) close(a.value ?? a.label);
      } });
      if (a.primary) b.dataset.primary = 'true';
      if (a.autofocus) b.dataset.autofocus = 'true';
      return b;
    })));
  }
  backdrop.addEventListener('mousedown', (e) => { if (e.target === backdrop) close(null); });
  document.addEventListener('keydown', onKey, true);
  root.append(backdrop);
  const api = { close, el: modal, body: bodyEl };
  openModals.push(api);
  setTimeout(() => {
    const auto = modal.querySelector('[data-autofocus], [autofocus]');
    const target = auto || modal.querySelector('input, select, textarea') || focusables()[0];
    if (target) target.focus({ preventScroll: true });
  }, 0);
  return api;
}

export function confirmDialog({ title, message, confirmLabel, cancelLabel, danger = false, iconName, iconKind }) {
  return new Promise((resolve) => {
    openModal({
      title,
      cls: 'modal--confirm',
      iconName: iconName || (danger ? 'warning' : 'help'),
      iconKind: iconKind || (danger ? 'danger' : 'info'),
      body: h('p', null, message),
      onClose: (r) => resolve(r === 'yes'),
      actions: [
        { label: cancelLabel || t('common.cancel'), kind: 'secondary', value: 'no', autofocus: !danger ? false : true },
        { label: confirmLabel || t('common.ok'), kind: danger ? 'danger' : 'primary', value: 'yes', autofocus: !danger },
      ],
    });
  });
}

export function promptDialog({ title, label, placeholder, value = '', confirmLabel }) {
  return new Promise((resolve) => {
    const input = h('input', { class: 'input', type: 'text', value, placeholder, maxlength: 60, autofocus: true });
    let result = null;
    const m = openModal({
      title,
      body: h('label', { class: 'field' }, h('span', { class: 'field__label' }, label), input),
      onClose: () => resolve(result),
      actions: [
        { label: t('common.cancel'), kind: 'secondary' },
        { label: confirmLabel || t('common.save'), kind: 'primary', onClick: () => { result = input.value.trim(); if (!result) { input.focus(); return false; } } },
      ],
    });
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); result = input.value.trim(); if (result) m.close('ok'); } });
  });
}

// ---- controls ----------------------------------------------------------------
export function switchControl({ label, hint, checked, onChange, id }) {
  const el = h('button', { type: 'button', class: 'switch', role: 'switch', 'aria-checked': String(!!checked), id },
    h('span', { class: 'switch__track', 'aria-hidden': 'true' }),
    h('span', { class: 'switch__text' }, h('strong', null, label), hint ? h('span', null, hint) : null),
  );
  el.addEventListener('click', () => {
    const next = el.getAttribute('aria-checked') !== 'true';
    el.setAttribute('aria-checked', String(next));
    onChange(next);
  });
  el.set = (v) => el.setAttribute('aria-checked', String(!!v));
  return el;
}

/** options: [{value, label, hint, iconName}] */
export function segmented(options, value, onChange, { compact = false, ariaLabel } = {}) {
  const el = h('div', { class: `segmented ${compact ? 'segmented--compact' : ''}`, role: 'radiogroup', 'aria-label': ariaLabel });
  const buttons = options.map((o) => {
    const b = h('button', { type: 'button', class: 'segmented__opt', role: 'radio', 'aria-checked': String(o.value === value), dataset: { value: o.value } },
      h('strong', null, o.iconName ? icon(o.iconName) : null, o.label),
      o.hint ? h('span', null, o.hint) : null,
    );
    b.addEventListener('click', () => { el.set(o.value); onChange(o.value); });
    return b;
  });
  el.set = (v) => buttons.forEach((b) => b.setAttribute('aria-checked', String(b.dataset.value === String(v))));
  append(el, buttons);
  return el;
}

export function field(label, control, hint, opts = {}) {
  const id = control.id || ('f-' + Math.random().toString(36).slice(2, 8));
  control.id = id;
  return h('div', { class: 'field' },
    h('label', { class: 'field__label', for: id }, label),
    control,
    hint ? h('div', { class: 'field__hint' }, hint) : null,
  );
}

export function selectEl(options, value, onChange, attrs = {}) {
  const el = h('select', { class: 'select', ...attrs }, options.map((o) => h('option', { value: o.value, selected: String(o.value) === String(value) }, o.label)));
  el.addEventListener('change', () => onChange(el.value));
  return el;
}

export function callout(kind, text, iconName) {
  const name = iconName || (kind === 'warn' ? 'warning' : kind === 'ok' ? 'checkCircle' : kind === 'danger' ? 'warning' : 'info');
  return h('div', { class: `callout callout--${kind}`, role: kind === 'warn' || kind === 'danger' ? 'alert' : null }, icon(name), h('p', null, text));
}

export function spinner() { return h('span', { class: 'spinner', 'aria-hidden': 'true' }); }

/** Parse a pasted start list: separators space/comma/newline; keeps 1-3 digits + optional letter. */
export function parseStartList(text) {
  const seen = new Set();
  const out = [];
  for (const raw of String(text || '').split(/[\s,;]+/)) {
    const tok = raw.trim().toUpperCase();
    if (!tok) continue;
    if (/^[0-9]{1,3}[A-Z]?$/.test(tok)) {
      const norm = tok.replace(/^0+(?=\d)/, '');
      if (!seen.has(norm)) { seen.add(norm); out.push(norm); }
    }
  }
  return out;
}

/** Sort rider numbers numerically (18 < 101), letters after. */
export function compareNumbers(a, b) {
  const na = parseInt(a, 10), nb = parseInt(b, 10);
  if (na !== nb) return na - nb;
  return String(a).localeCompare(String(b));
}

/** Translate with DOM nodes as params: returns a DocumentFragment. Pass `_n` (number) for plural selection. */
export function tFrag(key, params) {
  const strParams = {};
  for (const [k, v] of Object.entries(params)) if (!(v instanceof Node)) strParams[k] = v;
  const str = t(key, strParams);
  const frag = document.createDocumentFragment();
  const re = /\{(\w+)\}/g;
  let last = 0, m;
  while ((m = re.exec(str))) {
    frag.append(str.slice(last, m.index));
    const v = params[m[1]];
    frag.append(v instanceof Node ? v : m[0]);
    last = m.index + m[0].length;
  }
  frag.append(str.slice(last));
  return frag;
}

// Minimal screen router: registerScreen(name, {render, destroy}); go(name, params).
import { state, emit } from './state.js';

const screens = new Map();
let active = null;

export function registerScreen(name, mod) { screens.set(name, mod); }

export function go(name, params = {}) {
  const mod = screens.get(name);
  if (!mod) throw new Error('Unknown screen: ' + name);
  const main = document.getElementById('main');
  if (active && active.mod.destroy) { try { active.mod.destroy(); } catch (e) { console.error(e); } }
  main.innerHTML = '';
  main.scrollTop = 0;
  window.scrollTo(0, 0);
  state.screen = name;
  const root = document.createElement('div');
  root.className = 'screen screen--' + name;
  root.dataset.screen = name;
  main.appendChild(root);
  active = { name, mod };
  mod.render(root, params);
  emit('navigate', { name });
  main.focus({ preventScroll: true });
}

export function currentScreen() { return active ? active.name : null; }

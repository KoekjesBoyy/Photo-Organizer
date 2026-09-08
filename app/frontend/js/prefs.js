// Language + theme application (kept separate to avoid import cycles).
import { state, emit } from './state.js';
import { setLang, resolveLang } from './i18n.js';

export function applyTheme(theme) {
  const v = theme === 'light' || theme === 'dark' ? theme : 'auto';
  document.documentElement.dataset.theme = v;
  try { localStorage.setItem('mxsorter.theme', v); } catch (e) { /* ignore */ }
}

export function applyLanguage(setting) {
  const l = resolveLang(setting);
  setLang(l);
  state.lang = l;
  try { localStorage.setItem('mxsorter.lang', setting || 'auto'); } catch (e) { /* ignore */ }
  emit('lang', { lang: l });
}

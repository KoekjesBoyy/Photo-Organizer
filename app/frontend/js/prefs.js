// The settings: keep them, and show what they change.

import { ask } from './backend.js';
import { setLanguage } from './i18n.js';
import { store, emit } from './store.js';

const light = matchMedia('(prefers-color-scheme: light)');

export function applySettings() {
  const { theme, text_size, language } = store.settings;
  document.documentElement.dataset.theme = theme === 'light' || (theme === 'auto' && light.matches) ? 'light' : 'dark';
  document.documentElement.style.setProperty('--zoom', text_size / 100);
  setLanguage(language);
}
light.addEventListener('change', () => store.settings && applySettings());

/** Keep changed settings. Every screen is drawn again when the language is another one. */
export async function saveSettings(changes) {
  const { language } = store.settings;
  store.settings = await ask('save_settings', { settings: { ...store.settings, ...changes } });
  applySettings();
  if (language !== store.settings.language) emit('language');
}

/** Things that are shown once: the tours, and a message that was dealt with. */
export const wasSeen = (name) => {
  try {
    return localStorage.getItem(name) === 'seen';
  } catch {
    return true;
  }
};
export const markSeen = (name) => {
  try {
    localStorage.setItem(name, 'seen');
  } catch { /* it comes again next time */ }
};

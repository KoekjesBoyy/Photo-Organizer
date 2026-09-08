// Settings modal: language, theme, defaults. Saved via save_settings on close.
import { state, emit } from '../state.js';
import { api } from '../api.js';
import { t, getLang } from '../i18n.js';
import { h, openModal, segmented, field, selectEl, toast } from '../ui.js';
import { applyLanguage, applyTheme } from '../prefs.js';
import { go, currentScreen } from '../router.js';
import { strictnessControl } from './setup.js';

export function openSettings() {
  const s = state.settings;
  const draft = { ...s };
  let changed = false;
  const mark = () => { changed = true; };

  const numInput = (key, attrs) => {
    const el = h('input', { class: 'input', type: 'number', value: s[key], ...attrs });
    el.addEventListener('change', () => { const v = Number(el.value); if (!isNaN(v) && v > 0) { draft[key] = v; mark(); } else el.value = draft[key]; });
    return el;
  };
  const textInput = (key) => {
    const el = h('input', { class: 'input', type: 'text', value: s[key], maxlength: 40 });
    el.addEventListener('change', () => { const v = el.value.trim(); if (v) { draft[key] = v; mark(); } else el.value = draft[key]; });
    return el;
  };

  const body = [
    h('div', { class: 'settings-section' },
      h('h3', null, t('settings.appearance')),
      h('div', { class: 'form-grid' },
        field(t('settings.language'), selectEl([
          { value: 'nl', label: t('settings.lang.nl') }, { value: 'en', label: t('settings.lang.en') },
        ], getLang(), (v) => { draft.language = v; mark(); applyLanguage(v); rerenderModal(); })),
        h('div', { class: 'field' }, h('span', { class: 'field__label' }, t('settings.theme')),
          segmented([
            { value: 'auto', label: t('settings.theme.auto') }, { value: 'light', label: t('settings.theme.light'), iconName: 'sun' }, { value: 'dark', label: t('settings.theme.dark'), iconName: 'moon' },
          ], s.theme, (v) => { draft.theme = v; mark(); applyTheme(v); }, { compact: true, ariaLabel: t('settings.theme') })))),
    h('div', { class: 'settings-section' },
      h('h3', null, t('settings.defaults')),
      h('div', { class: 'field' }, h('span', { class: 'field__label' }, t('settings.fileMode')),
        segmented([
          { value: 'move', label: t('setup.mode.move'), iconName: 'move' }, { value: 'copy', label: t('setup.mode.copy'), iconName: 'copy' },
        ], s.file_mode, (v) => { draft.file_mode = v; mark(); }, { compact: true, ariaLabel: t('settings.fileMode') })),
      h('div', { class: 'field' }, h('span', { class: 'field__label' }, t('settings.strictness')),
        strictnessControl(s.strictness, (v) => { draft.strictness = v; mark(); })),
      h('div', { class: 'form-grid' },
        field(t('settings.burstGap'), numInput('burst_gap_secs', { min: 0.5, max: 30, step: 0.5 }), t('settings.burstGapHint')),
        field(t('settings.outputSub'), textInput('output_subfolder')),
        field(t('settings.unknownName'), textInput('unknown_folder_name')))),
    h('div', { class: 'settings-section' },
      h('h3', null, t('settings.about')),
      h('p', { class: 'small' }, t('settings.aboutText', { version: state.appInfo ? state.appInfo.version : '?', n: state.appInfo ? state.appInfo.cpu_threads : '?' }))),
  ];

  async function save() {
    if (!changed) return;
    changed = false;
    try {
      state.settings = await api.saveSettings(draft);
      if (!state.run.active) {
        // new defaults also apply to the setup form that has not been started yet
        Object.assign(state.config, { file_mode: draft.file_mode, strictness: draft.strictness, burst_gap_secs: draft.burst_gap_secs, unknown_folder_name: draft.unknown_folder_name });
      }
      toast({ kind: 'success', title: t('settings.saved'), timeout: 2500 });
    } catch (e) { /* error toast already shown by api */ }
  }

  let closingForLanguage = false;
  const modal = openModal({
    title: t('settings.title'), wide: true, body,
    actions: [{ label: t('common.save'), kind: 'primary', primary: true }],
    onClose: async () => {
      if (closingForLanguage) return;
      await save();
      applyLanguage(state.settings.language);
      applyTheme(state.settings.theme);
      emit('state');
      if (currentScreen()) go(currentScreen());
    },
  });

  async function rerenderModal() {
    // language changed live: persist, rebuild the current screen and this modal in the new language
    closingForLanguage = true;
    await save();
    modal.close(null);
    emit('state');
    if (currentScreen()) go(currentScreen());
    openSettings();
  }
}

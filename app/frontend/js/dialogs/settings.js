// The settings. They work at once; there is nothing to confirm.

import { h, fill } from '../dom.js';
import { t, failure } from '../i18n.js';
import { store } from '../store.js';
import { saveSettings } from '../prefs.js';
import { segments, select, toggle, trouble } from '../widgets.js';
import { pagesDialog } from './pages.js';
import { CARE, care } from '../care.js';

export function settingsDialog(first) {
  const s = () => store.settings;
  const save = (changes) => saveSettings(changes).catch(trouble);
  const row = (text, control, hint) => h('div', { class: 'setting' }, h('div', { class: 'grow' }, h('span', null, text), hint && h('p', { class: 'small faint' }, hint)), control);

  function name(key) {
    const wrong = h('p', { class: 'small problem' });
    const input = h('input', { class: 'field', value: s()[key], maxlength: 60, 'aria-label': t('settings.' + key), onchange: async () => {
      try {
        await saveSettings({ [key]: input.value });
        input.value = s()[key];
        fill(wrong);
      } catch (e) {
        fill(wrong, failure(e));
      }
      input.classList.toggle('wrong', !!wrong.textContent);
    } });
    return h('div', { class: 'stack' }, h('span', null, t('settings.' + key)), input, h('p', { class: 'small faint' }, t(`settings.${key}.hint`)), wrong);
  }

  const threads = [[0, t('settings.threads.auto')], ...[1, 2, 4, 6, 8].filter((n) => n <= store.info.cpu_threads).map((n) => [n, t('settings.threads.n', { n })])];

  const box = pagesDialog(t('do.settings'), [
    ['look', 'text', t('settings.look'), () => [
      row(t('settings.language'), select([['auto', t('settings.language.auto')], ['nl', 'Nederlands'], ['en', 'English']], s().language, async (v) => {
        const page = box.page();
        await save({ language: v });
        box.close();
        settingsDialog(page);
      }, { label: t('settings.language') })),
      row(t('settings.text'), segments([[100, t('settings.text.normal')], [115, t('settings.text.large')], [130, t('settings.text.larger')]], s().text_size, (v) => save({ text_size: v }), { label: t('settings.text') })),
      row(t('settings.theme'), segments([['dark', t('settings.theme.dark')], ['light', t('settings.theme.light')], ['auto', t('settings.theme.auto')]], s().theme, (v) => save({ theme: v }), { label: t('settings.theme') })),
    ]],
    ['sorting', 'sliders', t('settings.sorting'), () => {
      const hint = h('p', { class: 'small faint' });
      const show = () => fill(hint, t(`care.${CARE.find(([v]) => v === care(s().strictness))[1]}.hint`));
      show();
      return [
        h('p', { class: 'small faint' }, t('settings.sorting.hint')),
        h('div', { class: 'stack' }, h('span', null, t('new.care')), segments(CARE.map(([v, k]) => [v, t('care.' + k)]), care(s().strictness), async (v) => {
          await save({ strictness: v });
          show();
        }, { look: 'wide', label: t('new.care') }), hint),
        toggle(t('option.burst'), t('option.burst.hint'), s().burst_grouping, (v) => save({ burst_grouping: v })),
        toggle(t('option.letters'), t('option.letters.hint'), s().allow_letters, (v) => save({ allow_letters: v })),
        toggle(t('option.subfolders'), t('option.subfolders.hint'), s().include_subfolders, (v) => save({ include_subfolders: v })),
        h('div', { class: 'stack' }, h('span', null, t('option.multi')), select([['copy_to_each', t('option.multi.each')], ['first_only', t('option.multi.first')]], s().multi_rider, (v) => save({ multi_rider: v }), { label: t('option.multi') })),
      ];
    }],
    ['folders', 'folder', t('settings.folders'), () => [name('output_subfolder'), name('unknown_folder_name')]],
    ['computer', 'speed', t('settings.computer'), () => [
      row(t('settings.threads'), select(threads, s().threads, (v) => save({ threads: v }), { label: t('settings.threads') }), t('settings.threads.hint')),
    ]],
  ], first);
}

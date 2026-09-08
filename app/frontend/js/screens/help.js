// Help modal: 3 plain-language steps + a short FAQ.
import { t } from '../i18n.js';
import { icon } from '../icons.js';
import { h, openModal } from '../ui.js';

export function openHelp() {
  const steps = h('div', { class: 'help-steps' }, [1, 2, 3].map((n) =>
    h('div', { class: 'help-step' },
      h('div', { class: 'help-step__num', 'aria-hidden': 'true' }, String(n)),
      h('div', null, h('strong', null, t(`help.step${n}.title`)), h('p', null, t(`help.step${n}.text`))))));
  const faq = h('div', { class: 'faq' }, [1, 2, 3, 4, 5].map((n) =>
    h('details', null, h('summary', null, t(`help.q${n}`), icon('chevronDown')), h('p', null, t(`help.a${n}`)))));
  openModal({
    title: t('help.title'), wide: true,
    body: [steps, h('div', null, h('h3', { style: { marginBottom: '10px' } }, t('help.faqTitle')), faq)],
    actions: [{ label: t('common.close'), kind: 'primary', primary: true }],
  });
}

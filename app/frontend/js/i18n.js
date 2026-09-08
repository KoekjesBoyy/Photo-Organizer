// Tiny i18n runtime: t(key, params), number/byte/duration formatting per language.
import nl from './i18n/nl.js';
import en from './i18n/en.js';

const dicts = { nl, en };
let lang = 'en';
let numberFmt = new Intl.NumberFormat('en-GB');

/** Resolve a settings value ("auto" | "nl" | "en") to a concrete language. */
export function resolveLang(setting) {
  if (setting === 'nl' || setting === 'en') return setting;
  return String(navigator.language || 'en').toLowerCase().startsWith('nl') ? 'nl' : 'en';
}

export function setLang(l) {
  lang = dicts[l] ? l : 'en';
  numberFmt = new Intl.NumberFormat(locale());
  document.documentElement.lang = lang;
}

export function getLang() { return lang; }
export function locale() { return lang === 'nl' ? 'nl-NL' : 'en-GB'; }

/**
 * Translate a key. `params.n` (a number) selects the *_one / *_other variant and is
 * formatted with thousands separators; other params are inserted verbatim.
 */
export function t(key, params) {
  const d = dicts[lang] || dicts.en;
  let str;
  // plural: `n` (number) or `_n` (count when `n` itself is a DOM node, see tFrag)
  const count = params ? (typeof params.n === 'number' ? params.n : typeof params._n === 'number' ? params._n : null) : null;
  if (count != null && (key + '_one') in d) {
    str = d[count === 1 ? key + '_one' : key + '_other'];
  } else {
    str = d[key];
  }
  if (str == null) str = dicts.en[key] ?? (dicts.en[key + '_other'] ?? key);
  if (params) {
    str = str.replace(/\{(\w+)\}/g, (m, k) => {
      const v = params[k];
      if (v == null) return m;
      return typeof v === 'number' ? fmtNumber(v) : String(v);
    });
  }
  return str;
}

export function fmtNumber(n) { return numberFmt.format(n); }

export function fmtBytes(bytes) {
  const one = new Intl.NumberFormat(locale(), { maximumFractionDigits: 1 });
  if (bytes >= 1e12) return one.format(bytes / 1e12) + ' TB';
  if (bytes >= 1e9) return one.format(bytes / 1e9) + ' GB';
  if (bytes >= 1e6) return new Intl.NumberFormat(locale(), { maximumFractionDigits: 0 }).format(bytes / 1e6) + ' MB';
  return new Intl.NumberFormat(locale(), { maximumFractionDigits: 0 }).format(bytes / 1e3) + ' kB';
}

/** Plain-words duration: "12 minuten", "1 uur en 5 minuten", "40 seconden". */
export function fmtDuration(secs) {
  secs = Math.max(0, Math.round(secs));
  if (secs < 60) return t('time.secs', { n: secs });
  const mins = Math.round(secs / 60);
  if (mins < 60) return t('time.mins', { n: mins });
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  if (m === 0) return t('time.hours', { n: h });
  return t('time.hoursMins', { h: t('time.hours', { n: h }), m: t('time.mins', { n: m }) });
}

/** ETA sentence for the progress screen. */
export function fmtEta(secs) {
  if (secs == null || !isFinite(secs)) return t('progress.etaUnknown');
  if (secs < 45) return t('progress.etaSoon');
  if (secs < 90) return t('progress.eta', { time: t('time.mins', { n: 1 }) });
  return t('progress.eta', { time: fmtDuration(secs) });
}

export function fmtDateTime(iso) {
  const d = iso ? new Date(iso) : null;
  if (!d || isNaN(d)) return iso || '';
  return new Intl.DateTimeFormat(locale(), { dateStyle: 'medium', timeStyle: 'short' }).format(d);
}

export function fmtTime(iso) {
  const d = iso ? new Date(iso) : null;
  if (!d || isNaN(d)) return iso || '';
  return new Intl.DateTimeFormat(locale(), { timeStyle: 'medium' }).format(d);
}

export const photos = (n) => t('common.photos', { n });
export const files = (n) => t('common.files', { n });

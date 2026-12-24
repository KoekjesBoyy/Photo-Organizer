// Texts, numbers, dates and times in the language of the user.

import nl from './i18n/nl.js';
import en from './i18n/en.js';

let texts = nl;
let locale = 'nl-NL';

export function setLanguage(choice) {
  const dutch = choice === 'nl' || (choice === 'auto' && navigator.languages.some((l) => l.toLowerCase().startsWith('nl')));
  texts = dutch ? nl : en;
  locale = dutch ? 'nl-NL' : 'en-GB';
  document.documentElement.lang = dutch ? 'nl' : 'en';
}

/** Text `key` with `{name}` filled in. With a number `n` there may be a `key.one` for 1. */
export function t(key, values = {}) {
  let text = values.n === 1 ? texts[key + '.one'] ?? texts[key] : texts[key];
  if (text === undefined) {
    console.error('no text for ' + key);
    return key;
  }
  for (const [name, v] of Object.entries(values)) text = text.replaceAll(`{${name}}`, typeof v === 'number' ? num(v) : v);
  return text;
}

/** Text `key` in every language. */
export const everyLanguage = (key) => [nl[key], en[key]];

/** A text that is a list: `[[heading, paragraph, …], …]`. */
export const list = (key) => texts[key] ?? [];

export const num = (n) => new Intl.NumberFormat(locale).format(n);
export const photos = (n) => t('photos', { n });

export function bytes(n) {
  const gb = n / 1e9;
  const [v, unit, digits] = gb >= 1 ? [gb, 'GB', gb < 10 ? 1 : 0] : [n / 1e6, 'MB', 0];
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: digits }).format(Math.max(v, 1))} ${unit}`;
}

/** Times of photos have no zone: they are what the clock of the camera said. */
const date = (time) => (time instanceof Date ? time : new Date(time.replace(/([+-]\d\d:\d\d|Z)$/, '')));
const format = (options) => (time) => new Intl.DateTimeFormat(locale, options).format(date(time));
export const day = format({ day: 'numeric', month: 'long', year: 'numeric' });
export const shortDay = format({ day: 'numeric', month: 'short', year: 'numeric' });
export const clock = format({ hour: '2-digit', minute: '2-digit' });
export const exactClock = format({ hour: '2-digit', minute: '2-digit', second: '2-digit' });

/** "14 September 2026, 09:12 – 17:45" */
export function period(first, last) {
  if (!first) return '';
  if (day(first) !== day(last)) return `${shortDay(first)} – ${shortDay(last)}`;
  return first === last ? day(first) : `${day(first)}, ${clock(first)} – ${clock(last)}`;
}

/** "about 5 minutes", and from an hour on in steps of five. */
export function duration(secs) {
  const minutes = Math.round(secs / 60);
  if (minutes < 1) return t('time.moment');
  if (minutes < 60) return t('time.about', { time: t('time.minutes', { n: minutes }) });
  const m = Math.round(minutes / 5) * 5;
  const hours = t('time.hours', { n: Math.floor(m / 60) });
  return t('time.about', { time: m % 60 ? t('time.both', { hours, minutes: t('time.minutes', { n: m % 60 }) }) : hours });
}

/** What went wrong, for a person. */
export function failure(e) {
  if (e.code === 'no_room' && e.room) return t('error.no_room', { need: bytes(e.room[0]), free: bytes(e.room[1]) });
  const known = texts['error.' + e.code];
  return known && e.code !== 'failed' ? t('error.' + e.code) : t('error.failed', { message: e.message ?? String(e) });
}

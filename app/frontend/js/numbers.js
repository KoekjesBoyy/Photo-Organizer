// Race numbers as people write them.

/** `[0-9]{1,3}` and at most one letter, without zeros in front; null when it is not a number. */
export function tidy(token) {
  const m = /^0*(\d{1,3})([a-z]?)$/i.exec(token.trim());
  return m && m[1] !== '' ? m[1] + m[2].toUpperCase() : null;
}

/** "67 68", "67+68" or "67, 68" → `{ numbers: ['67', '68'], wrong: [] }`. */
export function readNumbers(text) {
  const numbers = [];
  const wrong = [];
  for (const token of text.split(/[\s,;.+/&]+/).filter(Boolean)) {
    const n = tidy(token);
    if (!n) wrong.push(token);
    else if (!numbers.includes(n)) numbers.push(n);
  }
  return { numbers, wrong };
}

/** 7, 18, 18A, 101. */
export const byNumber = (a, b) => parseInt(a, 10) - parseInt(b, 10) || a.localeCompare(b);

/**
 * The numbers in a start list, pasted from anywhere. Lines with names give one number each:
 * the first, or the second when the first ones only count the lines.
 */
export function readStartList(text) {
  const lines = text.split(/\r?\n/).map((line) => ({
    names: /\p{L}{3,}/u.test(line),
    numbers: line.split(/[\s,;|]+/).map((w) => tidy(w.replace(/[.):#]+$/g, '').replace(/^[#(]+/g, ''))).filter(Boolean),
  })).filter((l) => l.numbers.length);
  const table = lines.filter((l) => l.names);
  const counting = table.length >= 3 && table.every((l, i) => l.numbers.length > 1 && l.numbers[0] === String(i + parseInt(table[0].numbers[0], 10))) && table[0].numbers[0] === '1';
  const all = lines.flatMap((l) => (l.names ? l.numbers.slice(counting ? 1 : 0, counting ? 2 : 1) : l.numbers));
  return [...new Set(all)].sort(byNumber);
}

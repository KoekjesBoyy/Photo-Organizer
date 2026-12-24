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

// What stands behind the names in a start list and looks like a rider.
const BRANDS = /\b(ktm|honda|yamaha|kawasaki|suzuki|husqvarna|gas ?gas|fantic|beta|sherco|triumph|ducati|stark|cobra)\b/gi;
const CLASSES = ['50', '65', '80', '85', '125', '150', '250', '300', '350', '450', '500'];
// "Zondag 20", "20 september 2026", "85 cc", and lines as "Klasse 125", "Reeks 2" and "Pagina 1 van 3".
const OTHER = /\b((maan|dins|woens|donder|vrij|zater|zon)dag|(mon|tues|wednes|thurs|fri|satur|sun)day) \d{1,2}\b|\b\d{1,2} (jan(uari|uary)?|feb(ruari|ruary)?|maart|mrt|mar(ch)?|apr(il)?|mei|may|jun[ie]?|jul[iy]?|aug(ustus|ust)?|sept?(ember)?|o[ck]t(ober)?|nov(ember)?|dec(ember)?)\.? \d{4}\b|\b\d{2,3} cc\b/gi;
const HEADING = /^\W*(klasse|class|categorie|category|reeks|groep|group|manche|heat|serie|series|wedstrijd|race|ronde|round|startlijst|start list|deelnemerslijst|entry list|(pagina|page) \d+ ?(van|of|\/))\b[^:]*$/i;

const words = /\p{L}{3,}/u;
const numbersIn = (line) => line.split(/[\s,;|]+/).map((w) => tidy(w.replace(/^[#(]+|[.):#]+$/g, ''))).filter(Boolean);

/** "Juniors: 12, 16" → "12, 16", and "12 Jansen, 16 Peeters" → a line for each of them. */
function split(line) {
  const text = line.replace(/^\s*\p{L}[^:]*:\s/u, '');
  const parts = text.split(/[,;|]/).filter((part) => part.trim());
  const riders = parts.every((part) => numbersIn(part.trim().split(/\s/)[0]).length) && parts.filter((part) => words.test(part.replace(BRANDS, ''))).length > 1;
  return riders ? parts : [text];
}

/**
 * The numbers in a start list, pasted from anywhere. A line with a name gives one number: the
 * first, or the second when the first ones only count the lines.
 */
export function readStartList(text) {
  const useful = text.replace(OTHER, '').split(/\r?\n/).filter((line) => !HEADING.test(line) || numbersIn(line).length > 2);
  const lines = useful.flatMap(split).map((line) => ({ named: words.test(line), numbers: numbersIn(line) })).filter((l) => l.numbers.length);
  const table = lines.filter((l) => l.named);
  const rows = table.slice(Math.max(0, table.findIndex((l) => l.numbers[0] === '1')));
  const counted = rows.length >= 3 && !rows.every((l) => CLASSES.includes(l.numbers[1]))
    && rows.every(({ numbers: [n, next] }, i) => next && (n === '1' || Number(n) === Number(rows[i - 1]?.numbers[0]) + 1));
  const all = lines.flatMap((l) => {
    if (!l.named || (table.length < 3 && l.numbers.length > 2)) return l.numbers; // typed in a row
    if (counted) return rows.includes(l) ? [l.numbers[1]] : [];
    return [l.numbers[0]];
  });
  return [...new Set(all)].sort(byNumber);
}

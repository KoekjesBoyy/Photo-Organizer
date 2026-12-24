// Start lists as people paste and type them. Run with: node app/tests/numbers.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const code = readFileSync(new URL('../frontend/js/numbers.js', import.meta.url), 'utf8');
const { readNumbers, readStartList } = await import('data:text/javascript,' + encodeURIComponent(code));

const LISTS = {
  'only numbers': ['7 12 18 42 101', '7 12 18 42 101'],
  'one below the other': ['12\n7\n\n101\n', '7 12 101'],
  'zeros, letters, signs and doubles': ['#012, (7a), 18. 18 1998 4711', '7A 12 18'],
  'a table with brands and classes': ['12 Jansen KTM 250\n16 Peeters Honda 450\n18 De Smet Yamaha 125', '12 16 18'],
  'two lines of a table': ['12 Jansen KTM 250\n16 Peeters KTM 125', '12 16'],
  'the name first': ['Jansen 12\nPeeters 16\nClaes 18', '12 16 18'],
  'from Excel': ['12\tJansen\tBE\tKTM\t250\n16\tPeeters\tNL\tHonda\t450\n18\tClaes\tBE\tFantic\t125', '12 16 18'],
  'from a file with commas': ['12, Jansen, KTM, 250\n16, Peeters, Honda, 450\n18, Claes, Fantic, 125', '12 16 18'],
  'a class behind the comma': ['12 Jansen, 250 KTM\n16 Peeters, 450 Honda\n18 Claes, 125 Yamaha', '12 16 18'],
  'points behind the comma': ['12 Jansen, 45\n16 Peeters, 43\n18 Claes, 41', '12 16 18'],
  'lines that are counted': ['1. 12 Jansen\n2. 16 Peeters\n3. 18 Claes', '12 16 18'],
  'counted, the number behind the name': ['1 Jansen 12\n2 Peeters 16\n3 Claes 18', '12 16 18'],
  'counted again for every class, with a title': ['Halle 20 september 2026\n1 12 Jansen\n2 16 Peeters\n3 18 Claes\n1 101 Maes\n2 104 Wouters', '12 16 18 101 104'],
  'riders 1, 2 and 3 with their class': ['1 Jansen 250\n2 Peeters 125\n3 Claes 450', '1 2 3'],
  'typed in a row, some with a name': ['12 Jansen, 16 Peeters, 18, 21, 26', '12 16 18 21 26'],
  'typed in a row, one with a name': ['12 Jansen, 16, 18, 21', '12 16 18 21'],
  'typed in rows': ['12 Jansen, 16 Peeters\n18 De Smet; 21 Claes\n26 Maes, 29 Wouters', '12 16 18 21 26 29'],
  'a word in front': ['Startnummers: 12, 16, 18, 21', '12 16 18 21'],
  'a word in front, no colon': ['Rijders 12 16 18 21', '12 16 18 21'],
  'a line for every class': ['Junioren: 101, 104, 128\nDames: 7, 9\nMX1: 12, 16\nReeks 2: 21 26', '7 9 12 16 21 26 101 104 128'],
  'with a date': ['Zondag 20 september 2026\n12 Jansen\n16 Peeters 21 mei 2004\n18 Claes', '12 16 18'],
  'with headings': ['Startlijst 2026\nKlasse 125 cc\n12 Jansen\n16 Peeters\nReeks 2\n18 Claes\nGroep 3 - Dames\n21 Maes', '12 16 18 21'],
  'copied from a PDF': ['Deelnemerslijst Halle\nPagina 1 van 3\nNr Naam Merk\n12 Jansen KTM\n16 Peeters Honda\nPagina 2 van 3\n18 Claes Yamaha', '12 16 18'],
  'a heading and only numbers': ['Klasse 85\n12 16 18\nKlasse 125\n101 104', '12 16 18 101 104'],
  'called after a month or a day': ['12 Jan Peeters\n16 Mei Claes\n18 June Smith\nFaraday 21', '12 16 18 21'],
  'classes in cc': ['Junioren 85 cc\n12 Jansen KTM 85 cc\n16 Peeters\nSenioren 250 cc - zondag 20 september\n18 Claes', '12 16 18'],
  'nothing': ['', ''],
  'only words': ['Startlijst volgt nog', ''],
};
for (const [name, [text, want]] of Object.entries(LISTS)) test(`start list: ${name}`, () => assert.equal(readStartList(text).join(' '), want));

test('the numbers of one photo', () => {
  for (const text of ['67 68', '67+68', '67, 68', '67/68', ' 067  68 67 ']) assert.deepEqual(readNumbers(text), { numbers: ['67', '68'], wrong: [] });
  assert.deepEqual(readNumbers('67 blauw 1234'), { numbers: ['67'], wrong: ['blauw', '1234'] });
});

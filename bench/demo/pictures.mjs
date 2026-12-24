// Takes pictures of every screen: walks through the real app in Chrome, in both languages.
//
//   python3 bench/demo/races.py <new folder>
//   cargo build --profile ci -p mx-sorter --example browser
//   node bench/demo/pictures.mjs <that folder> [nl|en] [picture ...]     → <that folder>/pictures/<language>/
//
// Everything is real: the races are read, sorted and put back again. With names of pictures
// behind the language, only those are kept. What the README shows (.github/images, in English)
// is replaced along with them.

import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const README = join(REPO, '.github/images');
const DEMO = resolve(process.argv[2]);
const LANGUAGES = process.argv[3] ? [process.argv[3]] : ['nl', 'en'];
const ONLY = process.argv.slice(4);
const BASE = join(DEMO, 'Afbeeldingen/Foto\'s/2026');
const CHROME = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const [APP_PORT, CHROME_PORT] = [8770, 9334];
const [WIDTH, HEIGHT, SHARP] = [1280, 800, 1.5];

const NEWEST = 'Motorcross Halle 20 september';
const EARLIER = [['Motorcross Axel 23 augustus', '2026-08-23T18:42'], ['Motorcross Lierop 6 september', '2026-09-06T19:31']];
// 108 and 222 ride along without being on the list.
const LIST = '1 2 3 5 6 7 9 12 14 16 17 18 21 23 26 27 29 31 33 35 38 39 42 44 47 48 49 52 57 60 62 64 71 75 77 83 85 88 99 100 101 104 110 116 121 123 128 204 214 228 369 417 453 457 921 940';

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, f, secs = 30) {
  for (const end = Date.now() + secs * 1000; Date.now() < end; await wait(150)) {
    const v = await f().catch(() => null);
    if (v) return v;
  }
  throw new Error(`waited ${secs} s for ${what}`);
}

const started = [];
process.on('exit', () => started.forEach((p) => p.kill()));

/** The app in its own folder of settings; `lang` is what it is set to. */
async function startApp(settings) {
  const app = spawn(join(REPO, 'target/ci/examples/browser'), [String(APP_PORT), join(BASE, NEWEST)], { env: { ...process.env, MXSORT_CONFIG_DIR: settings, RUST_LOG: 'warn' }, stdio: 'inherit' });
  started.push(app);
  await until('the app', () => fetch(`http://localhost:${APP_PORT}/`).then((r) => r.ok));
  return { stop: () => new Promise((done) => app.once('exit', done).kill()) };
}

/** One page of a Chrome of its own, without a window. */
async function startChrome() {
  const profile = join(DEMO, 'chrome');
  rmSync(profile, { recursive: true, force: true });
  started.push(spawn(CHROME, ['--headless=new', `--remote-debugging-port=${CHROME_PORT}`, `--user-data-dir=${profile}`, '--no-first-run', '--no-default-browser-check', '--disable-background-networking', '--lang=nl', 'about:blank'], { stdio: 'ignore' }));
  const target = await until('Chrome', async () => (await (await fetch(`http://127.0.0.1:${CHROME_PORT}/json`)).json()).find((t) => t.type === 'page'));
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((ok, no) => Object.assign(socket, { onopen: ok, onerror: no }));
  const open = new Map();
  let last = 0;
  socket.onmessage = ({ data }) => {
    const { id, result, error } = JSON.parse(data);
    const [ok, no] = open.get(id) ?? [];
    open.delete(id);
    if (error) no?.(new Error(error.message));
    else ok?.(result);
  };
  const send = (method, params = {}) => new Promise((ok, no) => {
    open.set(++last, [ok, no]);
    socket.send(JSON.stringify({ id: last, method, params }));
  });
  await send('Page.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: HEIGHT, deviceScaleFactor: SHARP, mobile: false });
  return send;
}

const send = await startChrome();
/** Run code in the page. */
async function js(code) {
  const { result, exceptionDetails: wrong } = await send('Runtime.evaluate', { expression: code, awaitPromise: true, returnByValue: true, userGesture: true });
  if (wrong) throw new Error(`${wrong.exception?.description ?? wrong.text}\n  in ${code}`);
  return result.value;
}
const ask = (command, args) => js(`window.__TAURI__.core.invoke('${command}', ${JSON.stringify(args ?? {})})`);
const there = (css, secs) => until(css, () => js(`!!document.querySelector(${JSON.stringify(css)})`), secs);
async function click(css, n = 0) {
  await until(css, () => js(`document.querySelectorAll(${JSON.stringify(css)}).length > ${n}`));
  await js(`document.querySelectorAll(${JSON.stringify(css)})[${n}].click()`);
  await wait(250);
}
async function key(name, code, n = 1, modifiers = 0) {
  for (; n; n--) {
    for (const type of ['rawKeyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: name, code: name, windowsVirtualKeyCode: code, modifiers });
    await wait(60);
  }
}
const type = (text) => send('Input.insertText', { text });
async function load() {
  await send('Page.navigate', { url: `http://localhost:${APP_PORT}/` });
  await there('#stage *, main *');
  await wait(400);
}

async function walk(language) {
  const settings = join(DEMO, language);
  const out = join(DEMO, 'pictures', language);
  rmSync(settings, { recursive: true, force: true });
  for (const [name] of [...EARLIER, [NEWEST]]) if (readdirSync(join(BASE, name)).some((f) => !f.endsWith('.JPG'))) throw new Error(`${name} is not as it was; make the races again`);
  mkdirSync(settings, { recursive: true });
  mkdirSync(out, { recursive: true });
  writeFileSync(join(settings, 'settings.json'), JSON.stringify({ language }));

  async function picture(name) {
    if (ONLY.length && !ONLY.includes(name)) return;
    await js('document.activeElement?.matches("button") && document.activeElement.blur()');
    await until('the photos', () => js('[...document.images].every((i) => i.complete || !i.checkVisibility() || i.getBoundingClientRect().top > innerHeight)'));
    await wait(500);
    const { data } = await send('Page.captureScreenshot', { format: 'webp', quality: 84 });
    const image = Buffer.from(data, 'base64');
    writeFileSync(join(out, name + '.webp'), image);
    const shown = join(README, name + '.webp');
    if (language === 'en' && existsSync(shown)) writeFileSync(shown, image);
    console.log(`${language}/${name}`);
  }
  const allSorted = () => until('the end of the sorting', () => ask('get_run_status').then((p) => !p || ['done', 'error'].includes(p.phase)), 1800);

  let app = await startApp(settings);
  await load();
  await js('for (const t of ["new", "race", "check"]) localStorage.setItem("tour." + t, "seen")');
  await picture('welcome');

  // The two earlier races, with every photo checked.
  for (const [name, when] of EARLIER) {
    const source = join(BASE, name);
    const { output } = await ask('scan_folder', { path: source, recursive: false });
    const { unknown_folder_name } = await ask('get_settings');
    const { run_id } = await ask('start_run', { config: { source, output, unknown_folder_name, start_list: LIST.split(' ') } });
    await wait(1000);
    await allSorted();
    await ask('open_race', { run_id });
    await js(`(async () => {
      const ask = window.__TAURI__.core.invoke;
      const { photos } = await ask('open_race', { run_id: '${run_id}' });
      for (const p of photos.filter((p) => p.open)) await ask('set_numbers', { run_id: '${run_id}', id: p.id, numbers: p.candidates.slice(0, 1).map((c) => c.number), seen: true });
    })()`);
    redate.push([source, run_id, when]);
  }
  await app.stop();
  dates(settings);
  app = await startApp(settings);
  await load();

  // The newest one, step by step.
  await click('.home-side .primary');
  await click('.sheet .primary');
  await there('.sheet-grid img');
  await click('.list-part textarea');
  await js('document.querySelector(".list-part textarea").focus()');
  await type(LIST.replaceAll(' ', '  '));
  await wait(600);
  await js('document.activeElement.blur()');
  await picture('new-race');

  await click('.foot .primary');
  await until('a quarter of the photos', () => ask('get_run_status').then((p) => p?.phase === 'recognizing' && p.done > p.total * 0.23 && p.shown?.numbers.length && p.eta_secs != null), 900);
  await picture('sorting');
  await there('dialog[open]', 1800);
  await picture('finished');
  await click('dialog[open] .dialog-foot .primary');
  await there('dialog.unlisted[open]');
  await js('document.querySelector(".unlisted-all input").click()');
  await picture('not-listed');
  await click('dialog.unlisted .dialog-foot .primary');
  await wait(1500);
  await js('document.querySelectorAll(".toast .shut").forEach((b) => b.click())');

  // A photo with two riders, among all the others.
  const { run_id } = (await ask('list_races')).find((r) => r.name === NEWEST);
  const { photos } = await ask('open_race', { run_id });
  photos.sort((a, b) => (a.time + a.name < b.time + b.name ? -1 : 1));
  await click('.rail-item');
  await js('document.querySelector(".grid").focus()');
  await key('Home', 36);
  await key('ArrowRight', 39, photos.findIndex((p) => p.numbers.length === 2));
  await wait(900);
  await picture('race');

  // One without a number that a person can read.
  await click('.notice .primary');
  await there('.check .close-up');
  await wait(1200);
  await type('1');
  await picture('check');
  await key('Escape', 27);

  // The start screen with its list.
  redate.push([join(BASE, NEWEST), run_id, '2026-09-20T20:14']);
  await app.stop();
  dates(settings);
  app = await startApp(settings);
  await load();
  await there('.race-row');
  await picture('races');
  await click('.home-side .side-link', 1);
  await there('dialog[open]');
  await picture('settings');
  await key('Escape', 27);
  await click('.race-row .race-open');
  await there('.grid-sheet img');
  await js('document.querySelector(".toast .shut")?.click()');
  await click('.menubar button', 3);
  const putBack = await js('[...document.querySelectorAll(".menu [role^=menuitem]")].findIndex((b) => /terugzetten|back/i.test(b.textContent))');
  await click('.menu [role^=menuitem]', putBack);
  await there('dialog[open]');
  await picture('put-back');
  await key('Escape', 27);

  // Everything as it was, for the next language.
  for (const r of await ask('list_races')) {
    await ask('undo_run', { run_id: r.run_id });
    await ask('forget_race', { run_id: r.run_id });
    rmSync(r.output, { recursive: true, force: true });
  }
  await app.stop();
}

/** The races were sorted on the evening of the race itself, not today. */
const redate = [];
function dates(settings) {
  const list = join(settings, 'races.json');
  let races = readFileSync(list, 'utf8');
  for (const [source, id, when] of redate.splice(0)) {
    const old = JSON.parse(races);
    const race = (Array.isArray(old) ? old : old.races).find((r) => r.run_id === id);
    const record = join(race.output, '.mxsorter', `run-${id}.json`);
    let text = readFileSync(record, 'utf8');
    for (const [from, to] of [[race.started_at, when + ':08+02:00'], [race.finished_at, when.replace(/\d\d$/, (m) => String(Number(m) + 9).padStart(2, '0')) + ':41+02:00']]) {
      if (!from) continue;
      text = text.replaceAll(from, to);
      races = races.replaceAll(from, to);
    }
    writeFileSync(record, text);
    if (!existsSync(source)) throw new Error(source);
  }
  writeFileSync(list, races);
}

for (const language of LANGUAGES) await walk(language);
process.exit(0);

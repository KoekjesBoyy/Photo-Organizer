# The screens

Plain HTML, CSS and JavaScript modules: no build step, no packages, nothing from the internet.
The first lines of every file say what is in it.

## Working on them

Run the real app in an ordinary browser, with real photos and the developer tools of that browser:

```bash
cargo run --profile ci -p mx-sorter --example browser -- 8765 "/folder/with photos"
```

Then open <http://localhost:8765>. Changes to the files here show after a refresh. The folder is
the answer to every "choose a folder"; use copies of photos, because they are really moved. The
settings are kept apart from those of the installed app.

## How they are made

- **For someone who does this a few times a year.** One main button per screen, and it says what
  happens. The bar at the top shows the four steps and where you are. Technical words stay in the
  settings.
- **Like a photo program.** Dark by default, photos as large as possible, panels at the sides,
  menus with the shortcuts next to them, everything also from the keyboard. On a Mac the menus
  are at the top of the screen (`js/macbar.js`), elsewhere in the window.
- **A race number looks like a number plate**, everywhere: white, narrow bold digits. Filled in is
  certain, dashed is a suggestion.
- **Every size is in `--u`** (`css/base.css`): one pixel, times the text size from the settings. So
  large text makes the whole program larger, not only the letters.
- **Every colour is a token**, with a dark and a light value at the top of `css/base.css`.
- **It has to fit in 880 × 560** with the largest text: that is the smallest window.
- **Grids and strips only make what is on the screen** (`grid.js`, `strip.js`), so 8000 photos
  scroll as easily as 80. A picture in any other list is a `pictureInList` (`dom.js`), which waits
  until it can be seen: each one may cost opening a whole photo.
- **Every text is in `i18n/nl.js` and `i18n/en.js`**, with the same keys. Dutch is written for
  "u". A key with `.one` is the text for exactly one.
- **A start list may look like anything.** `numbers.js` reads it; the ways people write them are in
  `../tests/numbers.test.mjs`, so a new one starts there.
- **What Rust can do is only used through `backend.js`.** The commands are in
  [`commands.rs`](../src-tauri/src/commands.rs), the data types in
  [`types.rs`](../../crates/mxsort-core/src/types.rs).

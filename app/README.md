# The app

The window around the engine, made with Tauri 2. The screens are in [`frontend`](frontend/README.md),
everything else is in `src-tauri/src`. What the two can ask and tell each other is in
[`docs/ARCHITECTURE.md`](../docs/ARCHITECTURE.md), and the tests check that both sides keep to it.

| | |
|---|---|
| `lib.rs` | starts the app, and the self-check of an installed app |
| `commands.rs` | everything the screens can ask for |
| `runner.rs` | a sorting run on its own thread, with its events |
| `races.rs` | the list on the start screen |
| `pictures.rs` | photos and small pictures for the screens (`photo:` addresses) |
| `state.rs` | everything the app remembers while it runs |
| `tests.rs` | drives the real commands without a window |
| `examples/browser.rs` | the real app in an ordinary browser, to work on the screens |

## Building

From this folder, after `npm ci` (only the Tauri command line, there is no bundler):

```bash
npx tauri build                 # the installer for this computer, in ../target/release/bundle
npx tauri build --bundles app   # Mac: only the app, without a .dmg
```

What differs per system is in `src-tauri/tauri.<system>.conf.json`. On Windows, GitHub also puts
the Visual C++ runtime and `DirectML.dll` next to the program, so that a clean PC needs nothing
else (`.github/workflows/build.yml`).

## Is an installed app complete?

```bash
mx-sorter --check photo.jpg another.jpg
```

It starts as always, waits for the first screen, reads the photos with the networks that were
installed and stops: with 0 when every photo has a number, otherwise with 1. GitHub installs every
installer and does this before anything is published.

`RUST_LOG=debug` writes more to the terminal. `MXSORT_CONFIG_DIR` keeps the settings somewhere
else, and `MXSORT_MODELS` takes the networks from another folder.

## The icon

`icon.svg` is the source. On a Mac the picture needs an empty edge, elsewhere it does not:

```bash
npx tauri icon icon.svg --output /tmp/icons    # everything except icon.icns
sed 's/viewBox="[^"]*"/viewBox="-40 -40 1104 1104"/' icon.svg > /tmp/icon-mac.svg
npx tauri icon /tmp/icon-mac.svg --output /tmp/icons-mac    # only icon.icns
```

Copy the files that are in `src-tauri/icons` over the old ones.

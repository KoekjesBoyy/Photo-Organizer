# MX Sorter

Sorts motocross photos into a folder per race number. Free, for Windows, Mac and Linux, and
everything happens on your own computer.

![A sorted race in MX Sorter](.github/images/race.webp)

**[Download](https://github.com/KoekjesBoyy/Photo-Organizer/releases/latest)** ·
[What is new](CHANGELOG.md)

The download page tells which file you need and what to click the first time.

- Every photo goes to the folder of its rider, and a photo with several riders to each of them.
- When the computer is not certain, it does not guess: those photos are kept apart for you.
- Nothing is overwritten or deleted, and everything can be put back.
- It is made for thousands of photos on an ordinary, older laptop. Stop whenever you like and
  continue later.
- With the start list of the race it finds many more numbers and makes fewer mistakes.
- Dutch and English, dark and light, large text.

## How it works

1. Choose the folder with the photos of a race, and paste the start list if you have one.
2. The computer reads photo after photo: about one per second on an ordinary laptop. An old one
   may need a night for 8000 photos.
3. Type the numbers it was not certain of, one after another or for a whole series at once.

| Choosing the photos | Filling in a number |
|---|---|
| ![The photos of a race, with the start list next to them](.github/images/new-race.webp) | ![One large photo, and the field for the number](.github/images/check.webp) |

In the app itself **F1** points out what you can do on a screen, and **Help → How it works**
explains the rest.

## For developers

| | |
|---|---|
| [`crates/mxsort-core`](crates/mxsort-core/README.md) | the engine, in Rust: finds the riders, reads the numbers, moves the photos |
| [`crates/mxsort-cli`](crates/mxsort-cli/src/main.rs) | `mxsort`: the same from the command line, and for measuring |
| [`app/src-tauri`](app/README.md) | the desktop app (Tauri 2) |
| [`app/frontend`](app/frontend/README.md) | the screens: plain HTML, CSS and JavaScript |
| [`models`](models/MODELS.md) | the three networks |
| [`bench`](bench/README.md) | measurements, and the scripts behind the networks and the pictures |

Rust comes by itself with [rustup](https://rustup.rs) (the version is in `rust-toolchain.toml`);
the installers also need Node 18 or newer and what
[Tauri needs](https://tauri.app/start/prerequisites/).

```bash
cargo test --profile ci --workspace                                      # all tests of the Rust side
node app/tests/numbers.test.mjs                                          # start lists as people write them
cargo run --profile ci -p mxsort-cli -- analyze photo.jpg                # what is read in a photo
cargo run --profile ci -p mx-sorter                                      # the app
cargo run --profile ci -p mx-sorter --example browser -- 8765 "/photos"  # the app in a browser
cd app && npm ci && npx tauri build                                      # the installer
```

**A new version** is one number: change `version` in `Cargo.toml`, write what is new in
`CHANGELOG.md` and push to `main`. GitHub then tests everything, builds the installers for
Windows, Mac and Linux, starts each of them to read real photos, and publishes the release.

## Licence

The app is [MIT](LICENSE). The networks and ONNX Runtime have their own free licences, see
[`models/MODELS.md`](models/MODELS.md). The photos in the pictures are by
[these makers](.github/images/CREDITS.md).

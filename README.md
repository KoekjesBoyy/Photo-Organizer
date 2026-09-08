# MX Sorter

Free, offline desktop app that sorts motocross race photos into folders per rider
**number plate**. Made for a photographer who shoots ~8000 photos per race and sorted them
by hand. No subscription, no cloud, no account: the recognition runs locally with small
ONNX models that work on a weak laptop (CPU only).

- Pick the folder with race photos → Start → every photo lands in `Gesorteerd/<number>/`.
- Photos the AI is not sure about go to `Gesorteerd/Onbekend/` (Unknown) and can be
  reviewed one by one in the app with big previews and keyboard shortcuts.
- Nothing is ever deleted or overwritten; every run can be undone with one click.
- Optional rider start list makes recognition much more precise.
- Burst grouping: frames shot within 2 s of a recognised frame inherit its number.
- Dutch and English interface, light and dark theme.

## How it works

`JPEG → EXIF orientation/time → downscale (long side 960) → DB text detection (PP-OCRv4 mobile,
4.7 MB) → CTC recognition (PP-OCRv4 English, 7.6 MB) → number-plate candidate scoring →
decision (sorted / multi-rider / unknown) → burst smoothing → move or copy + undo manifest`

Everything is Rust (`crates/mxsort-core`) using ONNX Runtime through the `ort` crate;
the desktop shell is Tauri 2 with a static HTML/CSS/JS frontend (`app/`).
See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the pipeline and the UI/backend contract.

## Repository layout

```
crates/mxsort-core/   sorting engine (OCR, scoring, burst grouping, file ops, undo)
crates/mxsort-cli/    command-line tool: run / undo / analyze / eval
app/src-tauri/        Tauri 2 desktop shell (commands + events)
app/frontend/         UI (NL/EN), open in a browser with the mock bridge for UI work
models/               ONNX models + dictionaries (Apache-2.0), see models/MODELS.md
bench/                Python benchmark harness + Apple Vision reference (dev only)
test-data/            openly licensed test photo manifest + ground-truth labels
docs/                 architecture, user guide
.github/workflows/    CI build for macOS (arm64 + Intel), Windows, Linux
```

## Build

Prerequisites: Rust stable, Node ≥ 18 (Tauri CLI only), platform deps from
https://tauri.app/start/prerequisites/.

```bash
cd app && npm install && npx tauri build          # release bundles in target/release/bundle/
```

Debug run: `cargo run -p mx-sorter` from the repo root, or `npx tauri build --debug --bundles app`.
CLI: `cargo build --release -p mxsort-cli` → `target/release/mxsort run <photo folder>`.

Cross-platform bundles are built by GitHub Actions on every push to `main` (see the Actions tab).

## License

App code: MIT. Bundled models: Apache-2.0 (PaddleOCR / RapidOCR), see `models/MODELS.md`.

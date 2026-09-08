# MX Sorter — frontend

Static, offline frontend for the MX Sorter desktop app (Tauri 2). Plain HTML + CSS + vanilla
JS ES modules: no build step, no npm packages, no network resources. System font stack, inline
SVG icons.

## Open it in a browser (UI work without Rust)

```sh
cd app/frontend
python3 -m http.server 8765
# open http://localhost:8765/
```

When `window.__TAURI__` is missing (normal browser), `js/api.js` dynamically imports
`mock/tauri-mock.js`, which installs a fake bridge with the exact command/event surface from
`docs/ARCHITECTURE.md`: a scan of 8 000 photos, a ~15 s simulated run with live progress and a
thumbnail feed, a result with ~60 rider numbers and ~7 % unknowns, review of unknowns with
candidates and burst neighbours, undo, and settings persisted in `localStorage`. A yellow
**MOCK** badge is shown bottom-left. Query flags: `?fast=1` (4x faster run), `?models=0`
(simulates missing OCR models), `?demo=setup|scanned|progress|results|review` (jump straight to a
screen, optionally with `&lang=nl|en&theme=light|dark`; implemented in `mock/demo.js`, browser only).

Inside the real app the mock is never loaded; `js/api.js` calls
`window.__TAURI__.core.invoke(name, args)` / `window.__TAURI__.event.listen(name, cb)` directly.
Command arguments are sent in **snake_case** exactly as in the contract (`run_id`, `max_side`),
so the Rust commands must use `#[tauri::command(rename_all = "snake_case")]`.

## Screen map

| Step | Screen | Module | Backend calls |
|---|---|---|---|
| 1 | Kies foto's / Choose photos | `js/screens/setup.js` | `pick_folder`, `scan_folder`, `save_settings` (start lists, last folders), `start_run` |
| 2 | Sorteren / Sorting | `js/screens/progress.js` | events `run://progress`, `run://finished`, `run://error`; `cancel_run` |
| 3 | Resultaat / Result | `js/screens/results.js` | `open_path`, `undo_run`, `list_runs` |
| 4 | Controleren / Review | `js/screens/review.js` | `list_unknowns` (lightweight: no images), `get_unknown_item` (per shown item: 160 px thumb, candidate crops, burst thumbs; cached by file + prefetch of the next 2), `get_thumbnail` (1600 px preview, cached + prefetch of the next 2; 240 px fallback for burst tiles without a thumb), `assign_photo` |
| – | Settings modal | `js/screens/settings.js` | `get_settings`, `save_settings` |
| – | Help modal | `js/screens/help.js` | – |

Other modules: `js/app.js` (bootstrap, event wiring, resume of an active run via
`get_run_status`), `js/router.js`, `js/sidebar.js` (persistent step bar, model status pill,
version from `get_app_info`), `js/ui.js` (DOM builder, number plates, toasts, modal/confirm/prompt,
switch, segmented control, start-list parser), `js/state.js`, `js/prefs.js` (theme + language),
`js/icons.js`.

Review keyboard: digits type into the number field, `Enter` assigns, `→` skip, `←` previous,
`S` same as previous, `N` no number visible.

## Strings / i18n

All UI text lives in `js/i18n/nl.js` and `js/i18n/en.js` (identical key sets). `t(key, params)`
from `js/i18n.js` replaces `{placeholders}`; a numeric `params.n` picks the `key_one` /
`key_other` plural variant and is formatted with thousands separators (`8.000` / `8,000`).
Number, byte, duration and date formatting also come from `js/i18n.js`.

Language resolution: `settings.language` (`auto` | `nl` | `en`); `auto` = Dutch when
`navigator.language` starts with `nl`, else English. The choice is saved with `save_settings`
and mirrored in `localStorage` (`mxsorter.lang`, `mxsorter.theme`) so `index.html` can apply it
before the first paint.

Theme: `data-theme="auto|light|dark"` on `<html>`; `auto` follows `prefers-color-scheme`.
Number plates deliberately keep the same white-plate look in both themes.

## Brand

`brand/icon.svg` (1024×1024 source) and `brand/icon-1024.png` (rasterised). Regenerate the PNG
with `qlmanage -t -s 1024 -o brand brand/icon.svg && mv brand/icon.svg.png brand/icon-1024.png`.

# MX Sorter test set (openly licensed motocross photos)

This folder holds a small, reproducible evaluation set for MX Sorter's
number-plate recognition: photos of motocross / supercross / enduro riders
where the race number (front plate or side plates) may be visible, plus a
minority of "negative" photos (tracks, crowds, podiums, parked bikes, old
scans) that the sorter should send to `Unknown`.

It is **not** the photographer's real material. It exists so the pipeline can
be benchmarked on real-world race photos without copyright problems: every
image comes from Wikimedia Commons or Openverse under a free licence, and
`manifest.csv` records the licence and author of each file.

## Contents

| Path | Committed? | What |
|------|-----------|------|
| `manifest.csv` | yes | One row per photo: `file,source,source_url,download_url,author,license,width,height,sha256` |
| `hints.csv` | yes | Weak labels derived from Commons metadata: title, heuristic bucket (`rider` / `neutral` / `negative`), and any plate numbers found in `Number N on motorcycles` categories. A starting point for ground-truth labelling, **not** verified truth. |
| `download.py` | yes | Re-creates `raw/` from `manifest.csv` (Python 3, standard library only) |
| `collect.py` | yes | The tool that originally searched Commons/Openverse and built the manifest (only needed to rebuild or extend the set) |
| `raw/` | **no** (gitignored) | The downloaded JPEGs, `wm_<pageid>.jpg` (Wikimedia Commons) and `ov_<id>.jpg` (Openverse) |

Current set: **360 JPEG photos** (290 from Wikimedia Commons, 70 from Openverse), long side
>= 800 px (Commons files were fetched at 2400 px wide), each file <= 20 MB, deduplicated by
SHA-256. 304 of them are rider-on-bike race photos by title and category; the other 56 are
unclassified. What is really in them is in `labels.json`, see `LABELS.md`.

`web/` is a second set, for tuning: the labels of 361 photos from the open web and the list of
where they came from. Those photos are not free to share, so they are only on Luca's computer.
`web/boxes.csv` says of 1561 boxes in web photos whether they are on a rider's number (`plate`, 1 or
0) and where they are (four corners, in pixels of the upright photo); `bench/plate_check.py` learns
from the ones that are not in `web/labels.json`.

## Re-downloading

```sh
python3 test-data/download.py            # fetch whatever is missing in raw/
python3 test-data/download.py --check    # verify existing files, download nothing
python3 test-data/download.py --force    # re-download everything
```

No third-party packages are needed. The script sends a descriptive
`User-Agent` (Wikimedia refuses anonymous default agents), downloads at most
4 files in parallel, verifies that every file is a complete JPEG with the
dimensions recorded in the manifest, and compares the SHA-256. If Commons has
re-encoded a thumbnail since the manifest was written, the SHA-256 will differ;
the script prints a warning and keeps the file because the picture is the same.
Images that were deleted upstream are reported as `failed`; the set is then
simply a few photos smaller.

## Licences

All photos are under free licences as recorded per file in the `license`
column of `manifest.csv` (Creative Commons BY / BY-SA of various versions,
CC0, public domain, GFDL-dual-licensed, etc.). The Openverse subset was
restricted to `by`, `by-sa`, `cc0` and `pdm` (no NonCommercial / NoDerivs).

When a photo is shown or published (for example a screenshot in the docs or
a bug report), attribute it to the `author` named in the manifest with a link
to `source_url` and the licence name, as the licences require. Using the
photos purely as an internal benchmark needs no attribution, which is why
`raw/` is not committed: only the manifest (which is the attribution list) is.

The set is *not* distributed with the app.

## How it was built

`collect.py` queried the Wikimedia Commons API (full-text searches such as
"motocross rider", "MXGP", "supercross", "motocross des nations", plus a
bounded walk over `Category:Motocross`, `Category:Motocross riders`,
`Category:Motocross in Belgium / the Netherlands / Germany / France / the
United States`, `Category:Supercross`, `Category:Motocross World Championship`,
`Category:Enduro` and their sub-categories) and the Openverse API
(`motocross`, `supercross`, `dirt bike race`, `motocross rider`).

Candidates were scored from title, description and categories to put likely
rider-on-bike photos first; Commons' `Number N on motorcycles` categories were
used as a strong "plate visible" signal. Non-photos (logos, maps, stamps,
posters), tracks without riders, freestyle/FMX, bicycles and similar were
excluded or capped, negatives were capped at ~12 % and no single author
contributes more than 60 photos. Only JPEGs were kept (PNG/SVG/TIFF skipped).

To rebuild from scratch (slow, ~10 minutes, polite API pacing):

```sh
python3 test-data/collect.py all --target 360
```

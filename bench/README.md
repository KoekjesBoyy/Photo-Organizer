# Measuring and making

Nothing here is part of the app. [`RESULTS.md`](RESULTS.md) has all measurements, newest first.

| | |
|---|---|
| `fit_score.py` | fits the weights that turn the clues about a number into a chance |
| `plate_check.py` | makes the network that tells a number plate from a glove, a helmet or a logo |
| `slim_models.py` | makes the two small text networks of the app from the official files |
| `finder_channels.npz` | what `slim_models.py` measured on real photos |
| `demo/races.py` | makes three demo races of freely licensed photos |
| `demo/pictures.mjs` | takes pictures of every screen, in both languages, from the real app |
| `round2/` | the raw results behind round 2 in `RESULTS.md` |

```bash
python3 -m venv bench/.venv
bench/.venv/bin/pip install -r bench/requirements.txt
```

## How well does it sort?

```bash
cargo build --release -p mxsort-cli
python3 test-data/download.py                 # the 360 photos of the exam, once
target/release/mxsort eval --labels test-data/labels.json --raw test-data/raw
target/release/mxsort eval --labels test-data/labels.json --raw test-data/raw --start-list auto
target/release/mxsort analyze photo.jpg       # everything that is read in one photo, and why
```

`test-data/labels.json` is the **exam**: never fit or tune anything on it. For tuning there is
`test-data/web/labels.json`, 361 other photos from the open web, whose pictures are only on Luca's
computer because they are not free to share.

## After a change

- In what is read (`ocr/`): raise `ENGINE` in `crates/mxsort-core/src/cache.rs`.
- In `plate_check.py` or `boxes.csv`: run it with `--write`, raise `ENGINE`, then fit the score again.
- In the clues (`score.rs`): `mxsort features` and `fit_score.py --write`, see the top of that file.
- In the screens: `demo/pictures.mjs`, so that the README shows what people see.

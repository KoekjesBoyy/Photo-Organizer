"""Fit the weights of the number score (crates/mxsort-core/src/score.rs) on labelled photos.

    cargo build --release -p mxsort-cli
    ./target/release/mxsort features --labels test-data/web/labels.json \
        --raw test-data/web/raw --out bench/out/features.json --readings bench/out/readings.json
    bench/.venv/bin/python bench/fit_score.py bench/out/features.json            # look
    bench/.venv/bin/python bench/fit_score.py bench/out/features.json --write    # and use it

`--readings` keeps what was read. Delete that file when something in ocr/ changed; when only the
clues in score.rs did, it saves reading all photos again.

It is a plain logistic regression: is this plate really the number of a rider in the photo?
The table comes from a cross-check: every photo is judged by weights fitted without it.
Never fit on the exam set (test-data/labels.json); measure that one with `mxsort eval`.
"""

import argparse
import json
from pathlib import Path

import numpy as np

WEIGHTS = Path(__file__).resolve().parent.parent / "crates/mxsort-core/src/score_weights.in"
FOLDS = 6
# Seen on a handful of photos only, so what they seem to say is chance (all 22 numbers at the edge
# of a photo happened to be right). They keep a cautious weight: a digit may be missing there.
FIXED = {"only a person": -0.3, "at the edge": -0.9}


def fit(X, y, w, l2, fixed):
    """Newton's method on standardised features; returns weights for the raw ones. `fixed` are
    the weights that are given, by column."""
    given = np.zeros(X.shape[1])
    given[list(fixed)] = list(fixed.values())
    offset, X = X @ given, np.where(given != 0, 0, X)
    mu, sd = X.mean(0), X.std(0) + 1e-9
    mu[0], sd[0] = 0, 1  # the bias
    Z, b = (X - mu) / sd, np.zeros(X.shape[1])
    reg = np.eye(X.shape[1]) * l2
    reg[0, 0] = 1e-6
    for _ in range(100):
        p = 1 / (1 + np.exp(-Z @ b - offset))
        step = np.linalg.solve((Z * (w * p * (1 - p))[:, None]).T @ Z + reg, Z.T @ (w * (p - y)) + reg @ b)
        b -= step
        if abs(step).max() < 1e-8:
            break
    out = b / sd
    out[0] = b[0] - (b[1:] * mu[1:] / sd[1:]).sum()
    return np.where(given != 0, given, out)


def training_rows(photos):
    X, y, w = [], [], []
    for p in photos:
        for r in p["plates"]:
            if r["number"] in p["uncertain"]:
                continue  # the labeller was not sure either
            X.append(r["x"])
            y.append(r["number"] in p["numbers"])
            w.append(1.0)
    return np.array(X, float), np.array(y, float), np.array(w)


def shared(a, b):
    """The part of the smaller box that lies in the other one."""
    w, h = min(a[2], b[2]) - max(a[0], b[0]), min(a[3], b[3]) - max(a[1], b[1])
    smallest = min((x[2] - x[0]) * (x[3] - x[1]) for x in (a, b))
    return w * h / max(smallest, 1e-6) if w > 0 and h > 0 else 0.0


def numbers(photo, weights):
    """The same rules as `score::numbers`."""
    last = max((r["looks"] for r in photo["plates"]), default=0)
    rows = [r for r in photo["plates"] if r["looks"] == last]
    scored = sorted(((1 / (1 + np.exp(-np.dot(r["x"], weights))), r["number"]) for r in rows), reverse=True)
    out, seen = {}, {}
    for p, n in scored:
        p = min(p, 0.995)
        if n not in out:
            out[n], seen[n] = p, 1
        elif seen[n] < 3:
            out[n], seen[n] = 1 - (1 - out[n]) * (1 - p), seen[n] + 1
    riders = {n: {i for r in rows if r["number"] == n for i in r["riders"]} for n in out}
    bikes = photo["bikes"]

    def same_bike(a, b):
        return any(i == j or shared(bikes[i], bikes[j]) > 0.3 for i in riders[a] for j in riders[b])

    whole = dict(out)
    for n in out:
        if any(m != n and n in m and p >= 0.35 * out[n] and (len(n) == 1 or same_bike(m, n)) for m, p in whole.items()):
            out[n] *= 0.3
    return out


def table(photos, scores):
    print("needs   right  wrong  unknown  |  wrong without number  |  riders found  |  wrong folder")
    for t in (0.5, 0.6, 0.7, 0.75, 0.8, 0.85, 0.87, 0.9, 0.93, 0.95, 0.97):
        right = wrong = unknown = empty_wrong = found = riders = 0
        for p, s in zip(photos, scores):
            got = {n for n, v in s.items() if v >= t}
            true, maybe = set(p["numbers"]), set(p["uncertain"])
            bad = bool(got - true - maybe)
            riders += len(true)
            found += len(got & true)
            if true:
                wrong += bad
                right += not bad and bool(got & true)
                unknown += not got
            else:
                empty_wrong += bad
        print(f"{t:.2f}   {right:5} {wrong:6} {unknown:8}  |  {empty_wrong:19}  |  {found:5} of {riders}  |  {100 * (wrong + empty_wrong) / len(photos):.1f} %")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("features", type=Path)
    ap.add_argument("--l2", type=float, default=8.0)
    ap.add_argument("--write", action="store_true", help="replace score_weights.in")
    a = ap.parse_args()
    data = json.loads(a.features.read_text())
    names, photos = data["features"], data["photos"]
    fixed = {names.index(n): v for n, v in FIXED.items()}

    fold = np.random.default_rng(0).permutation(len(photos)) % FOLDS
    scores = [None] * len(photos)
    for k in range(FOLDS):
        w = fit(*training_rows([p for p, f in zip(photos, fold) if f != k]), a.l2, fixed)
        for i in np.flatnonzero(fold == k):
            scores[i] = numbers(photos[i], w)
    X, y, w = training_rows(photos)
    print(f"{len(photos)} photos, {len(y)} plates, {int(y.sum())} of them right\n")
    table(photos, scores)

    # Does 0.9 mean nine out of ten?
    pairs = [(v, n in p["numbers"]) for p, s in zip(photos, scores) for n, v in s.items() if n not in p["uncertain"]]
    print("\nscore        how often right")
    for lo, hi in ((0, 0.2), (0.2, 0.4), (0.4, 0.6), (0.6, 0.8), (0.8, 0.9), (0.9, 0.95), (0.95, 1.01)):
        hits = [ok for v, ok in pairs if lo <= v < hi]
        if hits:
            print(f"{lo:.2f}-{min(hi, 1):.2f}    {np.mean(hits):.2f}  ({len(hits)})")

    weights = fit(X, y, w, a.l2, fixed)
    if a.write:
        lines = [f"    {v:.4f}, // {n}" for v, n in zip(weights, names)]
        WEIGHTS.write_text("[\n" + "\n".join(lines) + "\n]\n")
        print(f"\nwritten to {WEIGHTS}")


if __name__ == "__main__":
    main()

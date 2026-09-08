#!/usr/bin/env python3
"""Compare the Rust `ocr_image` JSON output with the rapidocr reference dump.

    bench/.venv/bin/python bench/compare_ref.py ref.json rust.json [--min-score 0.5] [--iou 0.5]

Hits are matched per image by polygon IoU (shapely). For every reference hit the
best Rust match is printed with text equality, confidence delta and IoU; unmatched
hits on either side are listed. Exit code 0 when every reference hit with
`conf >= min_score` has a Rust match with the same text and |Δconf| <= tol.
"""

import argparse
import json
import sys
from pathlib import Path

from shapely.geometry import Polygon


def iou(qa, qb):
    pa, pb = Polygon(qa), Polygon(qb)
    if not pa.is_valid or not pb.is_valid or pa.area == 0 or pb.area == 0:
        return 0.0
    inter = pa.intersection(pb).area
    union = pa.union(pb).area
    return inter / union if union > 0 else 0.0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("ref")
    ap.add_argument("rust")
    ap.add_argument("--min-score", type=float, default=0.5, help="only hits with conf >= this count")
    ap.add_argument("--iou", type=float, default=0.5, help="IoU needed for a box match")
    ap.add_argument("--conf-tol", type=float, default=0.05)
    args = ap.parse_args()

    ref = {Path(r["path"]).name: r for r in json.loads(Path(args.ref).read_text())}
    rust = {Path(r["path"]).name: r for r in json.loads(Path(args.rust).read_text())}

    ok = True
    total = matched = same_text = conf_ok = 0
    for name, r in ref.items():
        u = rust.get(name)
        if u is None:
            print(f"== {name}: missing in Rust output")
            ok = False
            continue
        rh = [h for h in r["hits"] if h["conf"] >= args.min_score]
        uh = [h for h in u["hits"] if h["conf"] >= args.min_score]
        print(
            f"== {name}: {r['width']}x{r['height']} net ref {r['net_size']} rust {u['net_size']} | "
            f"ref {len(rh)} hits (det {r['ms_det']:.0f} ms, rec {r['ms_rec']:.0f} ms) | "
            f"rust {len(uh)} hits (det {u['ms_det']:.0f} ms, rec {u['ms_rec']:.0f} ms)"
        )
        used = set()
        for a in rh:
            total += 1
            best, best_iou = None, 0.0
            for j, b in enumerate(uh):
                if j in used:
                    continue
                v = iou(a["quad"], b["quad"])
                if v > best_iou:
                    best, best_iou = j, v
            if best is None or best_iou < args.iou:
                print(f"   MISSING  ref '{a['text']}' conf {a['conf']:.3f} det {a['det_score']:.3f} {a['quad']}")
                ok = False
                continue
            used.add(best)
            b = uh[best]
            matched += 1
            text_eq = a["text"] == b["text"]
            dconf = b["conf"] - a["conf"]
            ddet = b["det_score"] - a["det_score"]
            same_text += text_eq
            conf_ok += abs(dconf) <= args.conf_tol
            flag = "ok  " if text_eq and abs(dconf) <= args.conf_tol else "DIFF"
            if not (text_eq and abs(dconf) <= args.conf_tol):
                ok = False
            print(
                f"   {flag} ref '{a['text']}' {a['conf']:.3f} | rust '{b['text']}' {b['conf']:.3f} "
                f"(Δconf {dconf:+.3f}, Δdet {ddet:+.3f}, IoU {best_iou:.3f})"
            )
        for j, b in enumerate(uh):
            if j not in used:
                print(f"   EXTRA    rust '{b['text']}' conf {b['conf']:.3f} det {b['det_score']:.3f} {b['quad']}")
    print(
        f"\nSummary: {total} reference hits, {matched} matched by box (IoU>={args.iou}), "
        f"{same_text} same text, {conf_ok} within ±{args.conf_tol} conf"
    )
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()

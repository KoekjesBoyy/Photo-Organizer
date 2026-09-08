#!/usr/bin/env python3
"""Dump rapidocr_onnxruntime reference results for a set of images as JSON.

The output has the same shape as `cargo run --example ocr_image` in
`crates/mxsort-core`, so the Rust pipeline can be diffed against the Python
reference (`bench/compare_ref.py`).

Differences to a plain `RapidOCR()(path)` call, all chosen so that the Python
side runs exactly the pipeline the Rust engine implements:

* images are loaded with PIL and **EXIF-transposed** (rapidocr's own loader does
  not apply EXIF orientation; the Rust engine does), then handed over as BGR
  ndarray so no further conversion happens;
* the detector resize policy is forced to the requested `--limit-type` /
  `--limit-side` (rapidocr ignores `limit_side_len` when `limit_type != "min"`);
* the global 2000-px downscale and the letterbox step are disabled;
* the 0/180 orientation classifier is disabled (`use_cls=False`);
* the recognizer batch size is configurable (default 1, like the Rust engine,
  which pads each crop independently);
* every detected box is reported with its detector score and the raw
  recognition result (no `text_score` filtering) — `min_score` is applied by the
  comparison script instead.

Usage:
    bench/.venv/bin/python bench/dump_rapidocr_ref.py [options] IMAGE... > ref.json
"""

import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageOps

ROOT = Path(__file__).resolve().parent.parent


def sorted_boxes_with_index(boxes):
    """rapidocr `sorted_boxes`, but returning the permutation instead of the boxes."""
    idx = sorted(range(len(boxes)), key=lambda i: (boxes[i][0][1], boxes[i][0][0]))
    for i in range(len(idx) - 1):
        for j in range(i, -1, -1):
            a, b = boxes[idx[j]], boxes[idx[j + 1]]
            if abs(b[0][1] - a[0][1]) < 10 and b[0][0] < a[0][0]:
                idx[j], idx[j + 1] = idx[j + 1], idx[j]
            else:
                break
    return idx


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("images", nargs="+")
    ap.add_argument("--models", default=str(ROOT / "models"))
    ap.add_argument("--det", default="ch_PP-OCRv4_det_infer.onnx")
    ap.add_argument("--rec", default="en_PP-OCRv4_rec_infer.onnx")
    ap.add_argument("--dict", default="en_dict.txt")
    ap.add_argument("--limit-side", type=int, default=960)
    ap.add_argument("--limit-type", choices=["max", "min"], default="max")
    ap.add_argument("--threads", type=int, default=1)
    ap.add_argument("--rec-batch", type=int, default=1)
    ap.add_argument("--out", default="-", help="output JSON file (default stdout)")
    args = ap.parse_args()

    from rapidocr_onnxruntime import RapidOCR
    from rapidocr_onnxruntime.ch_ppocr_det.utils import DetPreProcess

    models = Path(args.models)
    engine = RapidOCR(
        det_model_path=str(models / args.det),
        rec_model_path=str(models / args.rec),
        rec_keys_path=str(models / args.dict),
        intra_op_num_threads=args.threads,
        inter_op_num_threads=1,
    )
    det = engine.text_det
    det.get_preprocess = lambda max_wh: DetPreProcess(args.limit_side, args.limit_type, det.mean, det.std)
    engine.text_rec.rec_batch_num = args.rec_batch

    reports = []
    for path in args.images:
        t0 = time.perf_counter()
        pil = ImageOps.exif_transpose(Image.open(path)).convert("RGB")
        img = np.ascontiguousarray(np.array(pil)[:, :, ::-1])  # BGR, like cv2
        ms_load = (time.perf_counter() - t0) * 1e3
        h, w = img.shape[:2]

        t1 = time.perf_counter()
        pre = det.get_preprocess(max(h, w))
        x = pre(img)
        preds = det.infer(x)[0]
        boxes, scores = det.postprocess_op(preds, (h, w))
        kept = []
        for box, score in zip(boxes, scores):
            box = det.order_points_clockwise(box.astype(np.float32))
            box = det.clip_det_res(box, h, w)
            rw = int(np.linalg.norm(box[0] - box[1]))
            rh = int(np.linalg.norm(box[0] - box[3]))
            if rw <= 3 or rh <= 3:
                continue
            kept.append((box, float(score)))
        order = sorted_boxes_with_index([b for b, _ in kept]) if kept else []
        kept = [kept[i] for i in order]
        ms_det = (time.perf_counter() - t1) * 1e3

        t2 = time.perf_counter()
        hits = []
        if kept:
            crops = engine.get_crop_img_list(img, [b.copy() for b, _ in kept])
            rec_res, _ = engine.text_rec(crops)
            for (box, dscore), (text, conf) in zip(kept, rec_res):
                hits.append(
                    {
                        "text": text,
                        "conf": float(conf),
                        "quad": [[float(p[0]), float(p[1])] for p in box],
                        "det_score": dscore,
                    }
                )
        ms_rec = (time.perf_counter() - t2) * 1e3

        reports.append(
            {
                "path": path,
                "width": int(w),
                "height": int(h),
                "net_size": [int(x.shape[3]), int(x.shape[2])],
                "ms_load": ms_load,
                "ms_ocr": ms_det + ms_rec,
                "ms_det": ms_det,
                "ms_rec": ms_rec,
                "hits": hits,
            }
        )
        print(
            f"{path}: {w}x{h} -> net {x.shape[3]}x{x.shape[2]}  det {ms_det:.0f} ms, rec {ms_rec:.0f} ms ({len(hits)} boxes)",
            file=sys.stderr,
        )

    text = json.dumps(reports, indent=2, ensure_ascii=False)
    if args.out == "-":
        print(text)
    else:
        Path(args.out).write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()

#!/usr/bin/env python
"""Smoke test for the OCR models in ../models.

Renders synthetic "number plates" with PIL (big bold "18" and "42"), saves them to
bench/out/, and runs them through:
  * rapidocr_onnxruntime 1.x  (bundled PP-OCRv4 ch det/rec + cls)   -- if installed
  * rapidocr 3.x default       (bundled PP-OCRv6 small det/rec)      -- if installed
  * rapidocr 3.x with every det/rec pair from ../models

Passes when every pipeline reads both "18" and "42" on every test image.
Exit code 0 = all passed, 1 = at least one pipeline missed a number.

Usage:  bench/.venv/bin/python bench/smoke_test.py
"""
import re
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
MODELS = ROOT / "models"
OUT = Path(__file__).resolve().parent / "out"
OUT.mkdir(exist_ok=True)

FONTS = [
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/System/Library/Fonts/Supplemental/DIN Condensed Bold.ttf",
    "/System/Library/Fonts/Supplemental/Impact.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",  # linux fallback
]
NUMBERS = ["18", "42"]


def pick_font(size: int):
    for f in FONTS:
        if Path(f).exists():
            return ImageFont.truetype(f, size), Path(f).stem
    return ImageFont.load_default(), "default"


def render(fg, bg, font_size=260, size=(1100, 420)):
    """One image with '18' on the left and '42' on the right."""
    img = Image.new("RGB", size, bg)
    d = ImageDraw.Draw(img)
    font, fname = pick_font(font_size)
    w, h = size
    for txt, cx in zip(NUMBERS, (w * 0.27, w * 0.73)):
        bbox = d.textbbox((0, 0), txt, font=font)
        tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
        d.text((cx - tw / 2 - bbox[0], h / 2 - th / 2 - bbox[1]), txt, font=font, fill=fg)
    return img, fname


def found_all(texts) -> bool:
    """True if every number in NUMBERS appears as a digit-run in the recognised texts."""
    runs = set()
    for t in texts:
        runs.update(re.findall(r"\d+", t))
    joined = " ".join(texts)
    return all(n in runs or n in joined for n in NUMBERS)


def to_bgr(img: Image.Image) -> np.ndarray:
    return np.array(img.convert("RGB"))[:, :, ::-1].copy()  # PIL RGB -> BGR (cv2 convention)


def run_v1(img_bgr):
    from rapidocr_onnxruntime import RapidOCR

    engine = RapidOCR()
    res, _elapse = engine(img_bgr)
    return [r[1] for r in res] if res else []


def run_v3(img_bgr, params=None):
    from rapidocr import RapidOCR

    engine = RapidOCR(params=params)
    res = engine(img_bgr)
    return list(res.txts) if getattr(res, "txts", None) else []


def main():
    images = []
    for fg, bg, tag in [((0, 0, 0), (255, 255, 255), "black_on_white"),
                        ((255, 255, 255), (0, 0, 0), "white_on_black"),
                        ((0, 0, 0), (255, 220, 0), "black_on_yellow")]:
        img, fname = render(fg, bg)
        p = OUT / f"plate_{tag}_{fname.replace(' ', '_')}.png"
        img.save(p)
        images.append((p.name, to_bgr(img)))
    print(f"rendered {len(images)} test images into {OUT}")

    cls = MODELS / "ch_ppocr_mobile_v2.0_cls_infer.onnx"
    # PP-OCRv5 mobile det breaks big text apart when rapidocr's default resize policy
    # UPSCALES the image (limit_type=min, 736). PaddleOCR 3.x runs the v5 det at native
    # scale (limit 64/min); a downscale-only policy (max 960) behaves the same and is what
    # the app should use. See models/MODELS.md "Detector resize policy".
    DOWNSCALE_ONLY = {"Det.limit_type": "max", "Det.limit_side_len": 960}
    combos = {
        # name: (det, rec, extra rapidocr params)
        "v4det+en_v4rec": ("ch_PP-OCRv4_det_infer.onnx", "en_PP-OCRv4_rec_infer.onnx", {}),
        "v5det(max960)+en_v5rec": ("ch_PP-OCRv5_det_mobile.onnx", "en_PP-OCRv5_rec_mobile.onnx", DOWNSCALE_ONLY),
        "v5det(max960)+latin_v5rec": ("ch_PP-OCRv5_det_mobile.onnx", "latin_PP-OCRv5_rec_mobile.onnx", DOWNSCALE_ONLY),
        "v4det+en_v5rec": ("ch_PP-OCRv4_det_infer.onnx", "en_PP-OCRv5_rec_mobile.onnx", {}),
        "v6tiny_det+v6tiny_rec": ("PP-OCRv6_det_tiny.onnx", "PP-OCRv6_rec_tiny.onnx", {}),
        "v4det+ch_v4rec(fallback)": ("ch_PP-OCRv4_det_infer.onnx", "ch_PP-OCRv4_rec_infer.onnx", {}),
    }

    pipelines = []
    try:
        import rapidocr_onnxruntime  # noqa: F401
        pipelines.append(("rapidocr_onnxruntime 1.x default (ch v4)", lambda im: run_v1(im)))
    except ImportError:
        print("rapidocr_onnxruntime not installed - skipped")
    try:
        import rapidocr  # noqa: F401
        pipelines.append(("rapidocr 3.x default (v6 small)", lambda im: run_v3(im)))
        for name, (det, rec, extra) in combos.items():
            params = {
                "Det.model_path": str(MODELS / det),
                "Rec.model_path": str(MODELS / rec),
                "Cls.model_path": str(cls),
                "Global.log_level": "error",
                **extra,
            }
            pipelines.append((f"rapidocr 3.x {name}", lambda im, p=params: run_v3(im, p)))
    except ImportError:
        print("rapidocr not installed - skipped")

    ok_all = True
    for pname, fn in pipelines:
        for iname, im in images:
            try:
                texts = fn(im)
            except Exception as e:  # keep going, report
                texts, err = [], f"ERROR {type(e).__name__}: {e}"
            else:
                err = ""
            ok = found_all(texts)
            ok_all &= ok
            print(f"[{'OK ' if ok else 'BAD'}] {pname:42s} {iname:44s} -> {texts} {err}")
    print("\nRESULT:", "ALL PASSED" if ok_all else "SOME FAILED")
    sys.exit(0 if ok_all else 1)


if __name__ == "__main__":
    main()

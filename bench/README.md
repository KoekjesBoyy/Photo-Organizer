# bench/ — Python OCR benchmark environment

Python scratch area for evaluating the small ONNX OCR models that MX Sorter ships
(see [`../models/MODELS.md`](../models/MODELS.md)). Nothing in here is used by the
Rust/Tauri app at runtime; it exists to compare models, tune thresholds and produce
reference outputs that the Rust `ocr` crate can be checked against.

## Creating the virtualenv

The venv lives in `bench/.venv/` (git-ignored). Python 3.12 from Homebrew is used on
macOS; the system `/usr/bin/python3` (3.9) also works if 3.12 is unavailable.

```bash
cd /path/to/Photo-Organizer
brew install python@3.12                      # macOS; skip if already installed
/opt/homebrew/bin/python3.12 -m venv bench/.venv
bench/.venv/bin/python -m pip install --upgrade pip
bench/.venv/bin/python -m pip install -r bench/requirements.txt
```

Linux/Windows: use any Python 3.9–3.12 and the same `requirements.txt`
(`onnxruntime` wheels exist for all three platforms; use `python -m venv` and
`bench\.venv\Scripts\python` on Windows).

Installed package set (versions at the time of writing):

| package | version | why |
|---|---|---|
| numpy | 2.5.3 | tensors |
| pillow | 12.3.0 | rendering synthetic test images, loading photos |
| opencv-python-headless | 5.0.0 | resize / warpPerspective / contours (same ops the Rust port must reproduce) |
| onnxruntime | 1.29.0 | CPU inference of the `.onnx` models |
| onnx | 1.22.0 | graph inspection (`inspect_models.py`) |
| rapidocr_onnxruntime | 1.4.4 | reference PP-OCR pipeline, 1.x line; ships **PP-OCRv4 ch det/rec + cls** inside the wheel (byte-identical to `models/ch_PP-OCRv4_*_infer.onnx`, `models/ch_ppocr_mobile_v2.0_cls_infer.onnx`) |
| rapidocr | 3.9.2 | reference pipeline, 3.x line; ships **PP-OCRv6 small det/rec + cls** inside the wheel and downloads other models on demand from modelscope.cn (`rapidocr/default_models.yaml`) |

`rapidocr_onnxruntime` pulls in the non-headless `opencv-python` as a dependency;
both OpenCV wheels coexist fine.

Both rapidocr packages are pure reference implementations (Apache-2.0). The exact
pre/post-processing they implement is written down in `../models/MODELS.md` so the
Rust implementation can mirror it without reading their source.

## What is in bench/

| path | purpose |
|---|---|
| `requirements.txt` | pip package list for the venv |
| `inspect_models.py` | prints size, sha256, ORT input/output names+shapes, embedded dictionary length, final graph op, dummy-run output shape and timing for every `../models/*.onnx`. `--json` for machine-readable output. |
| `smoke_test.py` | renders synthetic number plates ("18" and "42", bold Arial, three colour schemes) into `out/`, runs them through rapidocr_onnxruntime 1.x, rapidocr 3.x default, and every det/rec pair in `../models`, and checks both numbers are read. Exit code 0 = all pass. |
| `out/` | generated images / results (git-ignored) |
| `.venv/` | the virtualenv (git-ignored) |

Run:

```bash
bench/.venv/bin/python bench/inspect_models.py
bench/.venv/bin/python bench/smoke_test.py
```

## Using rapidocr 3.x with the committed models (offline)

```python
from rapidocr import RapidOCR
M = "models"
engine = RapidOCR(params={
    "Det.model_path": f"{M}/ch_PP-OCRv4_det_infer.onnx",
    "Rec.model_path": f"{M}/en_PP-OCRv4_rec_infer.onnx",   # dict is embedded in the ONNX metadata
    "Cls.model_path": f"{M}/ch_ppocr_mobile_v2.0_cls_infer.onnx",
    "Global.log_level": "error",
    # "Det.limit_type": "max", "Det.limit_side_len": 960,  # see MODELS.md, "resize policy"
})
result = engine("photo.jpg")            # or a BGR numpy array
print(result.txts, result.scores, result.boxes)
```

With explicit `model_path`s nothing is downloaded, so the bench works fully offline.
Without them, `rapidocr` 3.9.2 uses its bundled PP-OCRv6 *small* models
(det 9.9 MB / rec 21 MB, multi-language) — bigger and slower than the mobile/tiny
models in `../models`, but a useful accuracy reference.

## Notes

- Threads: onnxruntime defaults to all cores; the weak target laptop should be
  benchmarked with `intra_op_num_threads` = 2–4 to get realistic numbers.
- All models are CPU-only float32 graphs; no GPU / CoreML provider is needed.
- Test photos go in `../test-data/` (raw photos are git-ignored).

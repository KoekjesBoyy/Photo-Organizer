# models/ — OCR models shipped with MX Sorter

Small, CPU-only, float32 ONNX models from the PP-OCR family (PaddleOCR), taken from the
RapidOCR model hub. Everything in this folder is **Apache-2.0** and is committed to the
repo; every file is < 17 MB, the whole folder is ~48 MB.

All facts below (tensor names/shapes, dictionaries, pre/post-processing, default
thresholds) were verified on 2026-09-08 with `onnxruntime 1.29.0` against the source of
`rapidocr_onnxruntime 1.4.4` and `rapidocr 3.9.2` (see `bench/README.md`) — not copied
from docs. `bench/inspect_models.py` regenerates the tensor table; `bench/smoke_test.py`
runs every det/rec pair on synthetic "18" / "42" plates.

## Source and license

| | |
|---|---|
| Model hub | https://www.modelscope.cn/models/RapidAI/RapidOCR (tag `v3.9.2`, directory `onnx/` and `paddle/` for the dictionaries). Mirror: https://huggingface.co/SWHL/RapidOCR |
| Hub license | Apache License 2.0 (`License` field of the modelscope model card / API, README front-matter `license: Apache License 2.0`) |
| Upstream | PaddleOCR (https://github.com/PaddlePaddle/PaddleOCR), Apache-2.0. The ONNX files are RapidAI's paddle2onnx conversions of the official PP-OCR inference models. |
| Provenance check | every `.onnx` sha256 below equals the `SHA256:` pinned for that file in `rapidocr/default_models.yaml` (rapidocr 3.9.2). The three `*_infer.onnx` files (v4 ch det, v4 ch rec, cls) are byte-identical to the models bundled inside the `rapidocr_onnxruntime 1.4.4` wheel (`rapidocr_onnxruntime/models/`). |

Download URL pattern (`<base>` = `https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.9.2`):
models `<base>/onnx/<version>/<task>/<hub name>`, dictionaries `<base>/paddle/<version>/rec/<hub name without .onnx>/<dict>`.

## Inventory

Names marked `*_infer.onnx` keep the historical PaddleOCR/rapidocr_onnxruntime file names
that the app code refers to; the hub calls the same bytes `*_mobile.onnx`.

| file | kind | purpose | hub name / source URL | size | sha256 | dictionary |
|---|---|---|---|---:|---|---|
| `ch_PP-OCRv4_det_infer.onnx` | det | **primary text detector** (DBNet, PP-LCNetV3 backbone), PP-OCRv4 mobile | `onnx/PP-OCRv4/det/ch_PP-OCRv4_det_mobile.onnx` | 4 745 517 | `d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9` | – |
| `ch_PP-OCRv5_det_mobile.onnx` | det | newer detector, PP-OCRv5 mobile; **needs the downscale-only resize policy** (see below) | `onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx` | 4 819 576 | `4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae` | – |
| `PP-OCRv6_det_tiny.onnx` | det | smallest/fastest detector, PP-OCRv6 tiny (multi-language) — optional/experimental | `onnx/PP-OCRv6/det/PP-OCRv6_det_tiny.onnx` | 1 829 618 | `f42c0fbd294d95eac1a550e131b277dac97462c8025fa4b6c3cec1b7894bd3d5` | – |
| `en_PP-OCRv4_rec_infer.onnx` | rec | **primary recognizer** for digits / Latin, PP-OCRv4 mobile English (SVTR-LCNet, CTC), 97 classes | `onnx/PP-OCRv4/rec/en_PP-OCRv4_rec_mobile.onnx` | 7 653 044 | `e8770c967605983d1570cdf5352041dfb68fa0c21664f49f47b155abd3e0e318` | `en_dict.txt` (95 lines, digits+ASCII, last line is a space) |
| `en_PP-OCRv5_rec_mobile.onnx` | rec | PP-OCRv5 mobile English recognizer, 438 classes | `onnx/PP-OCRv5/rec/en_PP-OCRv5_rec_mobile.onnx` | 7 872 351 | `c3461add59bb4323ecba96a492ab75e06dda42467c9e3d0c18db5d1d21924be8` | `ppocrv5_en_dict.txt` (436 lines) |
| `latin_PP-OCRv5_rec_mobile.onnx` | rec | PP-OCRv5 mobile Latin-script recognizer (accents etc.), 504 classes | `onnx/PP-OCRv5/rec/latin_PP-OCRv5_rec_mobile.onnx` | 7 904 513 | `b20bd37c168a570f583afbc8cd7925603890efbcdc000a59e22c269d160b5f5a` | `ppocrv5_latin_dict.txt` (502 lines) |
| `ch_PP-OCRv4_rec_infer.onnx` | rec | fallback recognizer, PP-OCRv4 mobile Chinese+English, 6625 classes | `onnx/PP-OCRv4/rec/ch_PP-OCRv4_rec_mobile.onnx` | 10 857 958 | `48fc40f24f6d2a207a2b1091d3437eb3cc3eb6b676dc3ef9c37384005483683b` | `ppocr_keys_v1.txt` (6623 lines) |
| `PP-OCRv6_rec_tiny.onnx` | rec | smallest/fastest recognizer, PP-OCRv6 tiny multi-language (en included), 6906 classes — optional/experimental | `onnx/PP-OCRv6/rec/PP-OCRv6_rec_tiny.onnx` | 4 489 813 | `e16e242de5937ad92609223f19bc2aff3727ee40b095f996907c24749bad251b` | `ppocrv6_tiny_dict.txt` (6904 lines) |
| `ch_ppocr_mobile_v2.0_cls_infer.onnx` | cls | 0°/180° text-line orientation classifier (optional) | `onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx` | 585 532 | `e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c` | – |

Dictionary files (sha256): `en_dict.txt` `5662df9d2d03f0e8ca0d3b0649d6acbab904b6a14b3d3521463c71c37c668ce3`,
`ppocrv5_en_dict.txt` `e025a66d31f327ba0c232e03f407ae8d105e1e709e7ccb3f408aa778c24e70d6`,
`ppocrv5_latin_dict.txt` `3c0a8a79b612653c25f765271714f71281e4e955962c153e272b7b8c1d2b13ff`,
`ppocr_keys_v1.txt` `28b2362ad4ab2dc38769aa72feb535e3a9ddb3fd2a7585a05920e6393b1dc7f7`,
`ppocrv6_tiny_dict.txt` `c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd`.

**Every rec model also carries its dictionary inside the ONNX file**, as the custom
metadata key `character` (one entry per line, `\n`-separated). It was verified to be
line-for-line identical to the `.txt` next to it. The `.txt` files are shipped so the Rust
side can load the dictionary without parsing ONNX metadata; either source is fine.

Not included (available from the same hub, same license): `ch_PP-OCRv5_rec_mobile.onnx`
(16.6 MB, 18 385 classes, Chinese-centric), `PP-OCRv6_det_small.onnx` (9.9 MB) and
`PP-OCRv6_rec_small.onnx` (21.2 MB) — these two are what `rapidocr 3.9.2` bundles and
uses by default; the server variants (> 80 MB); PP-OCRv5 `PP-LCNet_x0_25_textline_ori`
classifier (needs a [3,80,160] input).

## Tensors

All inputs are float32 NCHW named `x`, batch dimension dynamic. Measured with a dummy
input on an Apple M5 Pro, 4 intra-op threads, onnxruntime 1.29 CPU EP.

| file | input `x` | output name | output shape (dummy run) | last graph op | opset | ms/run (4 thr) |
|---|---|---|---|---|---|---:|
| `ch_PP-OCRv4_det_infer.onnx` | `[N,3,H,W]` (H,W multiples of 32) | `sigmoid_0.tmp_0` | `[N,1,H,W]` for 1×3×736×736 → `[1,1,736,736]` | Sigmoid | 12 | 30 |
| `ch_PP-OCRv5_det_mobile.onnx` | `[N,3,H,W]` | `fetch_name_0` | `[1,1,736,736]` | Sigmoid | 14 | 30 |
| `PP-OCRv6_det_tiny.onnx` | `[N,3,H,W]` | `fetch_name_0` | `[1,1,736,736]` | Sigmoid | 11 | 18–24 |
| `en_PP-OCRv4_rec_infer.onnx` | `[N,3,48,W]` (H declared `?`, trained at 48) | `softmax_2.tmp_0` | `[N, W/8, 97]` → 1×3×48×320 gives `[1,40,97]` | Softmax | 14 | 4–5 |
| `en_PP-OCRv5_rec_mobile.onnx` | `[N,3,48,W]` (H declared `?`) | `fetch_name_0` | `[1,40,438]` | Softmax | 14 | 4–5 |
| `latin_PP-OCRv5_rec_mobile.onnx` | `[N,3,48,W]` (H declared `?`) | `fetch_name_0` | `[1,40,504]` | Softmax | 14 | 4–5 |
| `ch_PP-OCRv4_rec_infer.onnx` | `[N,3,48,W]` (H declared `?`) | `softmax_11.tmp_0` | `[1,40,6625]` | Softmax | 12 | 4–5 |
| `PP-OCRv6_rec_tiny.onnx` | `[N,3,48,W]` (H fixed 48) | `fetch_name_0` | `[1,40,6906]` | Softmax | 11 | 1 |
| `ch_ppocr_mobile_v2.0_cls_infer.onnx` | `[N,3,48,192]` (declared `[N,3,?,?]`) | `save_infer_model/scale_0.tmp_1` | `[N,2]` (softmax probs for labels `0`,`180`) | Identity | 11 | <1 |

- Det output is already a probability map in [0,1] (Sigmoid is inside the graph), same
  H×W as the input.
- Rec output is already softmax-ed (rows sum to 1); time steps T = W/8 (W=32 → 4,
  W=320 → 40, W=640 → 80); classes = dictionary lines + 2 (`blank` at index 0, space at
  the end).
- Batching: rapidocr batches up to 6 crops (rec) / 6 (cls); all crops in a batch are
  padded to the same width (see rec preprocessing).

## Pre/post-processing (as implemented by rapidocr 1.4.4 and 3.9.2 — identical in both)

Colour order everywhere is **BGR** (OpenCV convention). rapidocr converts PIL/bytes/path
input from RGB to BGR (`cv2.COLOR_RGB2BGR`); a 3-channel numpy array is assumed to be BGR
already. When decoding photos with a Rust image crate (RGB) swap channels before
normalising.

### 0. Whole-image pre-step (rapidocr `Global`)

1. If `max(h,w) > max_side_len (2000)`: scale so the long side = 2000. If
   `min(h,w) < min_side_len (30)`: scale so the short side = 30. Both round each side to
   the **nearest** multiple of 32 (`round(x/32)*32`) and remember `ratio_h/ratio_w` to map
   boxes back.
2. Vertical padding (`use_vertical_padding: true`): if `h <= min_height (30)` or
   `w/h > width_height_ratio (8)`, pad top and bottom with black by
   `padding_h = |max(int(w/8), 30)*2 - h| / 2` so the detector sees a less extreme aspect
   ratio; boxes are shifted back afterwards.

### 1. Text detection (DB)

Preprocess (`DetPreProcess`, defaults from `config.yaml` — same in 1.x and 3.x):

1. Resize policy `limit_type: "min"`, `limit_side_len: 736`: if `min(h,w) < 736`, scale
   up by `736/min(h,w)`; otherwise ratio 1.0 (**never downscales** — the 2000-px cap in
   step 0 is the only downscale). With `limit_type: "max"` the rule is instead
   "if `max(h,w) > limit`, scale down by `limit/max(h,w)`", and in 3.x/1.x when
   `limit_type` is not `"min"` the limit is picked automatically: 960 if `max(h,w) < 960`,
   1500 if `< 1500`, else 2000. Either way both sides are then rounded to the **nearest**
   multiple of 32 (`int(round(side/32)*32)`; note nearest, not ceil), `cv2.resize`
   with default bilinear interpolation.
2. Normalise: `x = (pixel/255 - mean) / std` with **`mean = std = [0.5, 0.5, 0.5]`**
   (i.e. `pixel/127.5 - 1`). This is what both rapidocr versions ship in `config.yaml` and
   as the `DetPreProcess` code default. It is *not* the ImageNet
   `mean [0.485,0.456,0.406] / std [0.229,0.224,0.225]` used in PaddleOCR's own inference
   config. Measured on the synthetic plates (raw onnxruntime + rapidocr's `DBPostProcess`):
   v4 and v5 det give the same box count and box scores within ±0.05 under either
   normalisation; v6 tiny produced one spurious extra box with 0.5/0.5 in 3 of 6 images at
   native scale. The thresholds below were tuned by RapidOCR with 0.5/0.5, so use 0.5/0.5
   and treat the ImageNet variant as an equally valid alternative.
3. HWC → CHW (`transpose(2,0,1)`), add batch dim, float32.

Postprocess (`DBPostProcess`, defaults as instantiated by `TextDetector` from
`config.yaml`):

| parameter | rapidocr default | meaning |
|---|---|---|
| `thresh` | **0.3** | binarise the probability map: `pred > 0.3` |
| `box_thresh` | **0.5** | discard a candidate if its mean probability inside the (pre-unclip) box (`score_mode: fast`, `cv2.mean` under a filled polygon) is below this |
| `max_candidates` | **1000** | max contours processed |
| `unclip_ratio` | **1.6** | expand each min-area rect by `distance = area * 1.6 / perimeter` (pyclipper `JT_ROUND`, `ET_CLOSEDPOLYGON`) |
| `use_dilation` | **true** | dilate the binary mask with a 2×2 ones kernel before `findContours` |
| `score_mode` | `fast` | see `box_thresh` |
| `min_size` | **3** (hard-coded) | skip a contour whose min-area-rect short side `< 3` before unclip, and `< 3+2 = 5` after unclip |
| final filter | width or height `<= 3` px (in original image coords) dropped | `filter_det_res` |

Steps: `findContours(RETR_LIST, CHAIN_APPROX_SIMPLE)` on the (dilated) mask →
`minAreaRect` → score → unclip → `minAreaRect` again → scale the 4 points from map
coords to original coords (`x/W*orig_w`, rounded, clipped) → order points clockwise
(top-left, top-right, bottom-right, bottom-left) → drop tiny boxes → sort top-to-bottom,
and left-to-right within rows whose top-y differ by < 10 px (`sorted_boxes`).
Note the class defaults of `DBPostProcess` itself are `box_thresh 0.7 / unclip_ratio 2.0
/ use_dilation False` — those are **not** what runs; the config values above are.

Cropping for rec (`get_rotate_crop_image`): perspective-warp the quadrilateral to an
upright rectangle of size (max of the two edge lengths), `cv2.warpPerspective` with
`INTER_CUBIC` and `BORDER_REPLICATE`; if the crop is taller than wide by ≥ 1.5×, rotate it
90° (`np.rot90`).

#### Detector resize policy — important for this app

With rapidocr's default (`min` / 736) a photo whose short side is < 736 px gets **upscaled**
before detection. `ch_PP-OCRv5_det_mobile` then breaks large text into per-character or
partial boxes (measured on synthetic plates: digits ≥ ~90 px tall in a 600×200 image fail
in 4/4 cases, digits 40 px tall pass). With a downscale-only policy (`limit_type: max`,
`limit_side_len: 960`) or at native scale (`min` / 64 — PaddleOCR 3.x's own default for
PP-OCRv5) it passes all 6/6 cases. `ch_PP-OCRv4_det_infer` passes 6/6 under every policy
tried; `PP-OCRv6_det_tiny` passes 6/6 with the default and 5/6 at native scale. Practical
rules for MX Sorter:

- Prefer `ch_PP-OCRv4_det_infer.onnx` (robust to scale) as the default detector.
- Use a downscale-only policy for full frames (e.g. long side ≤ 960–1280, multiple of
  32); never upscale a plate crop. For an 8000-px-wide camera JPEG the rapidocr pipeline
  would run the detector at ~1984×1344, which is far too slow on a weak laptop.
- If a plate region is already known, skip detection and feed the crop straight to rec.

### 2. Text recognition (CTC)

Preprocess (`TextRecognizer.resize_norm_img`, `rec_img_shape: [3, 48, 320]`):

1. Target height `48`. For a batch, `max_wh_ratio = max(320/48, max(w/h of crops))`; the
   padded width is `img_width = int(48 * max_wh_ratio)` (so ≥ 320, and wider when a crop
   is wider than 6.67:1).
2. Each crop is resized to height 48 keeping aspect ratio:
   `resized_w = min(ceil(48 * w/h), img_width)`, `cv2.resize` (bilinear).
3. Normalise `(pixel/255 - 0.5) / 0.5` (`pixel/127.5 - 1`), **BGR**, HWC → CHW, float32.
4. Right-pad with zeros to `[3, 48, img_width]` (0 after normalisation = mid-grey).
5. Crops are sorted by aspect ratio and processed in batches of `rec_batch_num: 6` so
   batch-mates have similar widths; results are put back in original order.

Decode (`CTCLabelDecode`): output `[N, T, C]` softmax probabilities.
`character = ["blank"] + dict_lines + [" "]` — blank is class **0**, the space is the
**last** class. `en_dict.txt` already ends with a space line, so `en_PP-OCRv4_rec` has two
space classes (95 and 96); harmless. Per time step take `argmax`; keep a step if its index
≠ previous index (collapse repeats) and ≠ 0 (blank); text = concatenated characters;
score = mean of the kept steps' max probabilities (rounded to 5 dp); empty text → score 0.
The pipeline then drops lines with empty text and lines with `score < text_score`
(**0.5**, `Global.text_score`).

### 3. Orientation classifier (optional)

`cls_image_shape: [3, 48, 192]`: resize to height 48 keeping aspect ratio, cap width at
192, `(pixel/255 - 0.5)/0.5`, BGR, CHW, right-pad with zeros to 192, batches of 6. Output
`[N,2]` softmax over `label_list: ["0", "180"]`; the crop is rotated 180° only if the
`180` probability `> cls_thresh` (**0.9**). rapidocr enables it by default (`use_cls: true`).
For race photos it is rarely useful and costs ~1 ms/crop; safe to disable.

## Smoke-test results (bench/smoke_test.py, 2026-09-08)

Synthetic 1100×420 plates, bold Arial "18" and "42", black-on-white / white-on-black /
black-on-yellow. All 3/3 images read correctly for: rapidocr_onnxruntime 1.4.4 default
(v4 ch det+rec), rapidocr 3.9.2 default (v6 small), v4 det + en v4 rec, v4 det + en v5
rec, v5 det (max-960 policy) + en v5 rec, v5 det (max-960) + latin v5 rec, v6 tiny det +
rec, v4 det + ch v4 rec. All rec models score 1.0 on tight crops of "18" / "42", also
when driven by raw onnxruntime with the preprocessing described above.

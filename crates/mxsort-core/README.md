# mxsort-core

Core library of MX Sorter: offline text detection + recognition (PP-OCR models,
ONNX Runtime CPU via the `ort` crate). No Python, no OpenCV at runtime.

```
src/ocr/mod.rs     OcrEngine { det, rec }, recognize(&DynamicImage) -> Vec<TextHit>, load_image_oriented()
src/ocr/det.rs     DB detector: resize policy, BGR normalisation, DBPostProcess (contours, minAreaRect,
                   box score, Clipper-style unclip, reading-order sort)
src/ocr/rec.rs     CTC recognizer: crop resize/pad to 48 px height, greedy CTC decode, dictionary loading
                   (.txt file or the model's `character` metadata)
src/ocr/imgops.rs  EXIF orientation, cv2-compatible bilinear resize, bicubic perspective crop, NCHW/BGR tensor
src/ocr/geom.rs    convex hull, min-area rect, Clipper round offset, polygon mean, box ordering
examples/ocr_image.rs   CLI: hits as JSON + timing
tests/engine.rs         end-to-end test on tests/fixtures/plate_18_42.jpg
```

Pre/post-processing mirrors `rapidocr_onnxruntime` 1.4.4 step by step (see
`../../models/MODELS.md`); `../../bench/dump_rapidocr_ref.py` + `compare_ref.py`
diff the two implementations on real photos.

Run the example (from the repository root, so `models/` is found):

```
cargo run --release -p mxsort-core --example ocr_image -- --limit-side 960 photo.jpg
```

Sessions are single-threaded by default (`OcrOptions::with_threads`); create one
`OcrEngine` per worker thread.

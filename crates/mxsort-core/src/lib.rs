//! `mxsort-core` — the engine behind MX Sorter.
//!
//! Everything runs offline on the CPU: text detection (DBNet) and CTC text
//! recognition (SVTR-LCNet) from the PP-OCR family, executed with ONNX Runtime
//! through the [`ort`] crate. The pre- and post-processing mirrors the Python
//! `rapidocr_onnxruntime` reference implementation step by step, so results can be
//! validated against it (see `bench/dump_rapidocr_ref.py`).

pub mod ocr;

pub use ocr::{load_image_oriented, OcrEngine, OcrOptions, TextHit};

//! `mxsort-core` — the engine behind MX Sorter.
//!
//! Everything runs offline on the CPU: text detection (DBNet) and CTC text
//! recognition (SVTR-LCNet) from the PP-OCR family, executed with ONNX Runtime
//! through the [`ort`] crate. The pre- and post-processing mirrors the Python
//! `rapidocr_onnxruntime` reference implementation step by step, so results can be
//! validated against it (see `bench/dump_rapidocr_ref.py`).
//!
//! On top of the OCR engine ([`ocr`]) the crate provides the sorting pipeline:
//!
//! * [`types`] — the JSON contract shared with the UI (`docs/ARCHITECTURE.md`)
//! * [`scan`] — listing photos in a folder
//! * [`plate`] — from text hits to a number-plate decision
//! * [`burst`] — EXIF time, burst grouping and propagation
//! * [`run`] — the orchestrated run (worker pool, manifest, progress)
//! * [`manifest`], [`fileops`] — the undo log and safe file operations
//! * [`review`] — unknown photos: listing and manual assignment
//! * [`thumbs`] — thumbnails, crops and their cache
//! * [`settings`] — `settings.json`

pub mod burst;
pub mod fileops;
pub mod manifest;
pub mod ocr;
pub mod plate;
pub mod review;
pub mod run;
pub mod scan;
pub mod settings;
pub mod thumbs;
pub mod types;

pub use ocr::{load_image_oriented, OcrEngine, OcrOptions, TextHit};
pub use types::*;

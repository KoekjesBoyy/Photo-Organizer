//! Offline PP-OCR pipeline: DB text detection + CTC recognition on the CPU.
//!
//! ```no_run
//! use mxsort_core::ocr::{load_image_oriented, OcrEngine, OcrOptions};
//!
//! let mut engine = OcrEngine::from_models_dir("models", OcrOptions::default()).unwrap();
//! let img = load_image_oriented("photo.jpg").unwrap();
//! for hit in engine.recognize(&img).unwrap() {
//!     println!("{} ({:.2}) at {:?}", hit.text, hit.conf, hit.quad);
//! }
//! ```

pub mod det;
pub mod geom;
pub mod imgops;
pub mod rec;
mod session;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::DynamicImage;
use serde::{Deserialize, Serialize};

pub use det::{network_input_size, DetBox, DetOptions, Detector, LimitType, MAX_DET_PIXELS, MAX_UPSCALE};
pub use geom::Quad;
pub use imgops::{load_image_oriented, load_image_oriented_bytes, perspective_crop};
pub use rec::{ctc_greedy_decode, RecOptions, RecResult, Recognizer};

/// Default model file names inside the `models/` directory.
pub const DEFAULT_DET_MODEL: &str = "ch_PP-OCRv4_det_infer.onnx";
pub const DEFAULT_REC_MODEL: &str = "en_PP-OCRv4_rec_infer.onnx";
pub const DEFAULT_REC_DICT: &str = "en_dict.txt";

/// Engine configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrOptions {
    pub det: DetOptions,
    pub rec: RecOptions,
    /// Hits whose recognition confidence is below this are dropped (rapidocr `text_score`, 0.5).
    /// Set to 0.0 to receive every non-empty line.
    pub min_text_score: f32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self { det: DetOptions::default(), rec: RecOptions::default(), min_text_score: 0.5 }
    }
}

impl OcrOptions {
    /// Set the ONNX Runtime intra-op thread count of both sessions.
    pub fn with_threads(mut self, n: usize) -> Self {
        self.det.intra_threads = n;
        self.rec.intra_threads = n;
        self
    }

    /// Set the detector's side limit (see [`LimitType`] for what the side is).
    pub fn with_limit_side_len(mut self, n: u32) -> Self {
        self.det.limit_side_len = n;
        self
    }

    pub fn with_limit_type(mut self, t: LimitType) -> Self {
        self.det.limit_type = t;
        self
    }
}

/// One recognised text line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextHit {
    pub text: String,
    /// Recognition confidence (mean CTC max-probability of the kept steps).
    pub conf: f32,
    /// Detection box in original image pixels: top-left, top-right, bottom-right, bottom-left.
    pub quad: Quad,
    /// Detector box score (mean probability inside the box).
    pub det_score: f32,
}

/// Where the models come from.
#[derive(Debug, Clone)]
pub struct ModelPaths {
    pub det_model: PathBuf,
    pub rec_model: PathBuf,
    /// `None` = use the dictionary embedded in the rec model's metadata.
    pub rec_dict: Option<PathBuf>,
}

impl ModelPaths {
    /// The default PP-OCRv4 detector + English v4 recognizer in `dir`.
    pub fn defaults_in(dir: impl AsRef<Path>) -> Self {
        let dir = dir.as_ref();
        Self {
            det_model: dir.join(DEFAULT_DET_MODEL),
            rec_model: dir.join(DEFAULT_REC_MODEL),
            rec_dict: Some(dir.join(DEFAULT_REC_DICT)),
        }
    }
}

/// Detector + recognizer pair. Not `Sync`: create one engine per worker thread.
pub struct OcrEngine {
    det: Detector,
    rec: Recognizer,
    opts: OcrOptions,
}

impl OcrEngine {
    pub fn new(paths: &ModelPaths, opts: OcrOptions) -> Result<Self> {
        let det = Detector::new(&paths.det_model, opts.det.clone()).context("creating the text detector")?;
        let rec = Recognizer::new(&paths.rec_model, paths.rec_dict.as_deref(), opts.rec.clone())
            .context("creating the text recognizer")?;
        Ok(Self { det, rec, opts })
    }

    /// Convenience: default models from a `models/` directory.
    pub fn from_models_dir(dir: impl AsRef<Path>, opts: OcrOptions) -> Result<Self> {
        Self::new(&ModelPaths::defaults_in(dir), opts)
    }

    pub fn options(&self) -> &OcrOptions {
        &self.opts
    }

    pub fn detector(&mut self) -> &mut Detector {
        &mut self.det
    }

    pub fn recognizer(&mut self) -> &mut Recognizer {
        &mut self.rec
    }

    /// Detect and recognise all text lines in an image (already EXIF-oriented).
    pub fn recognize(&mut self, img: &DynamicImage) -> Result<Vec<TextHit>> {
        let rgb = img.to_rgb8();
        let boxes = self.det.detect(&rgb)?;
        let mut hits = Vec::with_capacity(boxes.len());
        for b in boxes {
            let crop = perspective_crop(&rgb, &b.quad);
            let r = self.rec.recognize(&crop)?;
            if r.text.is_empty() || r.conf < self.opts.min_text_score {
                continue;
            }
            hits.push(TextHit { text: r.text, conf: r.conf, quad: b.quad, det_score: b.score });
        }
        Ok(hits)
    }

    /// Like [`recognize`](Self::recognize) but with a different detector side limit for
    /// this call only (the engine's configured limit is restored afterwards). Lets the
    /// sorter escalate an unknown photo to a larger detection size without a second model.
    pub fn recognize_with_limit(&mut self, img: &DynamicImage, limit_side_len: u32) -> Result<Vec<TextHit>> {
        let saved = self.det.options().limit_side_len;
        self.det.set_limit_side_len(limit_side_len);
        let result = self.recognize(img);
        self.det.set_limit_side_len(saved);
        result
    }

    /// Recognise a single crop that is already known to contain one text line
    /// (e.g. a plate region found by another means); no detection is run.
    pub fn recognize_crop(&mut self, crop: &DynamicImage) -> Result<RecResult> {
        self.rec.recognize(&crop.to_rgb8())
    }
}

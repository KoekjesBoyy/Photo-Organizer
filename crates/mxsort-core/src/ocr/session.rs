//! ONNX Runtime session construction shared by the detector and the recognizer.

use std::path::Path;

use anyhow::{Context, Result};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;

/// Create a CPU session with a fixed intra-op thread count.
///
/// The app runs one `OcrEngine` per worker thread, so each session is
/// single-threaded by default (`intra_threads = 1`).
pub fn build_session(model_path: &Path, intra_threads: usize) -> Result<Session> {
    // The builder's setters return `Result<_, ort::Error<SessionBuilder>>` (the error
    // hands the builder back); `?` inside an `ort::Result` context converts it to `ort::Error`.
    let build = || -> ort::Result<Session> {
        Session::builder()?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(intra_threads.max(1))?
            .with_inter_threads(1)?
            .commit_from_file(model_path)
    };
    build().with_context(|| format!("loading ONNX model {}", model_path.display()))
}

//! ONNX Runtime sessions.

use std::path::Path;

use anyhow::{Context, Result};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;

/// A CPU session. Every worker thread has its own, so one thread per session is the norm.
pub fn build_session(model_path: &Path, threads: usize) -> Result<Session> {
    // The builder's setters hand the builder back in the error; `?` inside an `ort::Result`
    // turns that into a plain `ort::Error`.
    let build = || -> ort::Result<Session> {
        Session::builder()?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_intra_threads(threads.max(1))?
            .with_inter_threads(1)?
            // The pictures have a different size every time: a remembered memory layout
            // would never fit again and only pile up.
            .with_memory_pattern(false)?
            .commit_from_file(model_path)
    };
    build().with_context(|| format!("loading {}", model_path.display()))
}

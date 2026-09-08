//! Run the OCR engine on one or more images and print the hits as JSON.
//!
//! ```text
//! cargo run --release -p mxsort-core --example ocr_image -- [options] <image>...
//!   --models DIR      models directory (default: ./models)
//!   --det FILE        detector model file name (default: ch_PP-OCRv4_det_infer.onnx)
//!   --rec FILE        recognizer model file name (default: en_PP-OCRv4_rec_infer.onnx)
//!   --dict FILE       dictionary file name (default: en_dict.txt; "embedded" = model metadata)
//!   --limit-side N    side limit for detection (default 960)
//!   --limit-type short|max|min   short = scale so the short side equals the limit (default),
//!                     max = downscale only (long side), min = upscale only (short side)
//!   --threads N       ONNX Runtime intra-op threads per session (default 1)
//!   --min-score S     drop hits with recognition confidence < S (default 0.5; 0 = keep all)
//!   --repeat N        run each image N times and report the fastest timing (default 1)
//! ```

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use mxsort_core::ocr::{load_image_oriented, LimitType, ModelPaths, OcrEngine, OcrOptions};
use serde::Serialize;

#[derive(Serialize)]
struct ImageReport<'a> {
    path: &'a str,
    width: u32,
    height: u32,
    net_size: [u32; 2],
    ms_load: f64,
    ms_ocr: f64,
    ms_det: f64,
    ms_rec: f64,
    hits: Vec<mxsort_core::TextHit>,
}

fn main() -> Result<()> {
    let mut models_dir = PathBuf::from("models");
    let mut det_name = mxsort_core::ocr::DEFAULT_DET_MODEL.to_string();
    let mut rec_name = mxsort_core::ocr::DEFAULT_REC_MODEL.to_string();
    let mut dict_name = mxsort_core::ocr::DEFAULT_REC_DICT.to_string();
    let mut opts = OcrOptions::default();
    let mut repeat = 1usize;
    let mut images: Vec<String> = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| args.next().with_context(|| format!("{name} needs a value"));
        match a.as_str() {
            "--models" => models_dir = PathBuf::from(val("--models")?),
            "--det" => det_name = val("--det")?,
            "--rec" => rec_name = val("--rec")?,
            "--dict" => dict_name = val("--dict")?,
            "--limit-side" => opts.det.limit_side_len = val("--limit-side")?.parse()?,
            "--limit-type" => {
                opts.det.limit_type = match val("--limit-type")?.as_str() {
                    "short" => LimitType::Short,
                    "max" => LimitType::Max,
                    "min" => LimitType::Min,
                    other => bail!("unknown limit type {other}"),
                }
            }
            "--threads" => opts = opts.with_threads(val("--threads")?.parse()?),
            "--min-score" => opts.min_text_score = val("--min-score")?.parse()?,
            "--repeat" => repeat = val("--repeat")?.parse::<usize>()?.max(1),
            "-h" | "--help" => {
                eprintln!("usage: ocr_image [--models DIR] [--det F] [--rec F] [--dict F|embedded] [--limit-side N] [--limit-type short|max|min] [--threads N] [--min-score S] [--repeat N] <image>...");
                return Ok(());
            }
            s if s.starts_with("--") => bail!("unknown option {s}"),
            _ => images.push(a),
        }
    }
    if images.is_empty() {
        bail!("no images given (try --help)");
    }

    let paths = ModelPaths {
        det_model: models_dir.join(&det_name),
        rec_model: models_dir.join(&rec_name),
        rec_dict: if dict_name == "embedded" { None } else { Some(models_dir.join(&dict_name)) },
    };
    let t = Instant::now();
    let mut engine = OcrEngine::new(&paths, opts)?;
    eprintln!("engine ready in {:.0} ms ({} + {})", t.elapsed().as_secs_f64() * 1e3, det_name, rec_name);

    let mut reports = Vec::new();
    for path in &images {
        let t0 = Instant::now();
        let img = load_image_oriented(path)?;
        let ms_load = t0.elapsed().as_secs_f64() * 1e3;

        let mut best: Option<(f64, f64, f64, Vec<mxsort_core::TextHit>)> = None;
        for _ in 0..repeat {
            let rgb = img.to_rgb8();
            let t1 = Instant::now();
            let boxes = engine.detector().detect(&rgb)?;
            let ms_det = t1.elapsed().as_secs_f64() * 1e3;
            let t2 = Instant::now();
            let mut hits = Vec::new();
            let min_score = engine.options().min_text_score;
            for b in boxes {
                let crop = mxsort_core::ocr::perspective_crop(&rgb, &b.quad);
                let r = engine.recognizer().recognize(&crop)?;
                if r.text.is_empty() || r.conf < min_score {
                    continue;
                }
                hits.push(mxsort_core::TextHit { text: r.text, conf: r.conf, quad: b.quad, det_score: b.score });
            }
            let ms_rec = t2.elapsed().as_secs_f64() * 1e3;
            let ms_ocr = t1.elapsed().as_secs_f64() * 1e3;
            if best.as_ref().is_none_or(|b| ms_ocr < b.0) {
                best = Some((ms_ocr, ms_det, ms_rec, hits));
            }
        }
        let (ms_ocr, ms_det, ms_rec, hits) = best.expect("repeat >= 1");
        let net_size = engine.detector().network_size(img.width(), img.height());
        eprintln!(
            "{path}: {}x{} -> net {}x{}  load {ms_load:.0} ms, det {ms_det:.0} ms, rec {ms_rec:.0} ms ({} hits)",
            img.width(),
            img.height(),
            net_size.0,
            net_size.1,
            hits.len()
        );
        reports.push(ImageReport {
            path,
            width: img.width(),
            height: img.height(),
            net_size: [net_size.0, net_size.1],
            ms_load,
            ms_ocr,
            ms_det,
            ms_rec,
            hits,
        });
    }
    println!("{}", serde_json::to_string_pretty(&reports)?);
    Ok(())
}

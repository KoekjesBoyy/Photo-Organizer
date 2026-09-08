//! DB (Differentiable Binarization) text detector — PP-OCR `*_det` models.
//!
//! Pre-processing and `DBPostProcess` follow `rapidocr_onnxruntime` 1.4.4
//! (`ch_ppocr_det/utils.py`, `text_detect.py`) so that boxes and scores can be
//! compared 1:1 with the Python reference.

use std::path::Path;

use anyhow::{bail, Context, Result};
use image::{GrayImage, RgbImage};
use imageproc::contours::find_contours;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};

use super::geom::{
    area_and_perimeter, clipper_round_offset, min_area_rect, mini_box_order, order_points_clockwise, polygon_mean,
    sort_reading_order, Quad,
};
use super::imgops::{resize_bilinear_cv, to_nchw_bgr};
use super::session::build_session;

/// How the image is scaled before detection (rapidocr `limit_type`, plus MX Sorter's own
/// `Short` policy). Whatever the policy, the network input is capped by
/// [`MAX_UPSCALE`] and [`MAX_DET_PIXELS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitType {
    /// Downscale only: if the long side exceeds `limit_side_len`, shrink so it fits
    /// (rapidocr `max`).
    Max,
    /// Upscale only: if the short side is below `limit_side_len`, enlarge (rapidocr's
    /// default `min` / 736).
    Min,
    /// Scale so that the **short side equals** `limit_side_len`, up or down. This is what
    /// MX Sorter uses: number-plate digits are a fixed fraction of the frame, so a fixed
    /// short side gives the detector the same digit height (~25-50 px at 960) whether the
    /// photo is a 6000x4000 camera JPEG (downscaled) or a 1024 px web export (upscaled).
    Short,
}

/// Never enlarge an image more than this for detection (a tiny thumbnail gains nothing
/// from a 4x blow-up and would cost as much as a real photo).
pub const MAX_UPSCALE: f64 = 2.5;
/// Cap on the detector input area (pixels): the DB net's memory and time grow linearly
/// with it (~1 GB of activations per 4 MP with 6 workers). 4 MP is 2448x1632, i.e. a
/// short side of ~1630 for a 3:2 photo.
pub const MAX_DET_PIXELS: f64 = 4.0e6;

/// Detector configuration. Defaults are rapidocr's `config.yaml` values except
/// for the resize policy (`Short` / 960 instead of `Min` / 736).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetOptions {
    pub limit_type: LimitType,
    pub limit_side_len: u32,
    /// Binarisation threshold of the probability map.
    pub thresh: f32,
    /// Minimum mean probability inside a candidate box.
    pub box_thresh: f32,
    /// Box expansion: offset = area * unclip_ratio / perimeter.
    pub unclip_ratio: f32,
    /// Dilate the binary mask with a 2x2 kernel before contour extraction.
    pub use_dilation: bool,
    pub max_candidates: usize,
    /// Candidates whose short side is below this (in map pixels) are dropped.
    pub min_size: f32,
    /// Normalisation mean/std in **BGR** order. rapidocr ships 0.5/0.5; PaddleOCR's
    /// own config uses ImageNet statistics ([0.406,0.456,0.485] / [0.225,0.224,0.229] in BGR).
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// ONNX Runtime intra-op threads for this session (1 = one engine per worker thread).
    pub intra_threads: usize,
}

impl Default for DetOptions {
    fn default() -> Self {
        Self {
            limit_type: LimitType::Short,
            limit_side_len: 960,
            thresh: 0.3,
            box_thresh: 0.5,
            unclip_ratio: 1.6,
            use_dilation: true,
            max_candidates: 1000,
            min_size: 3.0,
            mean: [0.5; 3],
            std: [0.5; 3],
            intra_threads: 1,
        }
    }
}

impl DetOptions {
    /// ImageNet normalisation as used by PaddleOCR's inference config (BGR order).
    pub fn with_imagenet_norm(mut self) -> Self {
        self.mean = [0.406, 0.456, 0.485];
        self.std = [0.225, 0.224, 0.229];
        self
    }
}

/// Scale factor of the resize policy before the guards.
fn policy_ratio(w: u32, h: u32, limit_type: LimitType, limit_side_len: u32) -> f64 {
    let limit = limit_side_len.max(32) as f64;
    let (wf, hf) = (w as f64, h as f64);
    match limit_type {
        LimitType::Max => {
            if wf.max(hf) > limit {
                limit / wf.max(hf)
            } else {
                1.0
            }
        }
        LimitType::Min => {
            if wf.min(hf) < limit {
                limit / wf.min(hf)
            } else {
                1.0
            }
        }
        LimitType::Short => limit / wf.min(hf),
    }
}

/// rapidocr `DetPreProcess.resize` size rule: scale by the limit policy, truncate,
/// then round each side to the nearest multiple of 32 (Python `round`, ties to even).
/// The scale is capped at [`MAX_UPSCALE`] and reduced so the area stays within
/// [`MAX_DET_PIXELS`] (both guards apply to every policy).
pub fn network_input_size(w: u32, h: u32, limit_type: LimitType, limit_side_len: u32) -> (u32, u32) {
    let (wf, hf) = (w as f64, h as f64);
    let mut ratio = policy_ratio(w, h, limit_type, limit_side_len).min(MAX_UPSCALE);
    let area = wf * hf * ratio * ratio;
    if area > MAX_DET_PIXELS {
        ratio *= (MAX_DET_PIXELS / area).sqrt();
    }
    let round32 = |v: f64| ((v.trunc() / 32.0).round_ties_even() * 32.0).max(32.0) as u32;
    (round32(wf * ratio), round32(hf * ratio))
}

/// One detected text region in original-image pixel coordinates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetBox {
    /// Corners: top-left, top-right, bottom-right, bottom-left.
    pub quad: Quad,
    /// Mean probability inside the (pre-unclip) box.
    pub score: f32,
}

/// A loaded DB detector session.
pub struct Detector {
    session: Session,
    input_name: String,
    opts: DetOptions,
}

impl Detector {
    pub fn new(model_path: impl AsRef<Path>, opts: DetOptions) -> Result<Self> {
        let session = build_session(model_path.as_ref(), opts.intra_threads)?;
        let input_name =
            session.inputs().first().map(|o| o.name().to_string()).context("detector model has no inputs")?;
        Ok(Self { session, input_name, opts })
    }

    pub fn options(&self) -> &DetOptions {
        &self.opts
    }

    /// Change the side limit of the resize policy without reloading the model (MX Sorter
    /// re-runs unknown photos at a larger limit with the same session).
    pub fn set_limit_side_len(&mut self, n: u32) {
        self.opts.limit_side_len = n.max(32);
    }

    /// Target size for the network input (both sides multiples of 32, rounded to nearest).
    pub fn network_size(&self, w: u32, h: u32) -> (u32, u32) {
        network_input_size(w, h, self.opts.limit_type, self.opts.limit_side_len)
    }

    /// [`network_size`](Self::network_size) for another side limit under the same policy.
    pub fn network_size_with_limit(&self, w: u32, h: u32, limit_side_len: u32) -> (u32, u32) {
        network_input_size(w, h, self.opts.limit_type, limit_side_len)
    }

    /// Run the detector; returns boxes in reading order (top-to-bottom, left-to-right)
    /// with corner coordinates in the original image's pixel space.
    pub fn detect(&mut self, img: &RgbImage) -> Result<Vec<DetBox>> {
        let (orig_w, orig_h) = img.dimensions();
        if orig_w == 0 || orig_h == 0 {
            bail!("empty image");
        }
        let (net_w, net_h) = self.network_size(orig_w, orig_h);
        let resized = resize_bilinear_cv(img, net_w, net_h);
        let input = to_nchw_bgr(&resized, self.opts.mean, self.opts.std, net_w);

        let tensor = Tensor::from_array(([1usize, 3, net_h as usize, net_w as usize], input))?;
        let outputs = self.session.run(ort::inputs![self.input_name.as_str() => tensor])?;
        let (shape, prob) = outputs[0].try_extract_tensor::<f32>()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        if dims.len() != 4 || dims[0] != 1 || dims[1] != 1 {
            bail!("unexpected detector output shape {:?}", dims);
        }
        let (map_h, map_w) = (dims[2] as usize, dims[3] as usize);
        if prob.len() != map_h * map_w {
            bail!("detector output size mismatch");
        }

        let boxes = db_postprocess(&self.opts, prob, map_w, map_h, orig_w, orig_h);
        Ok(boxes)
    }
}

/// rapidocr `DBPostProcess` + `filter_tag_det_res` + `sorted_boxes` on a
/// `map_h x map_w` probability map; boxes are returned in `orig_w x orig_h` pixels.
pub fn db_postprocess(
    o: &DetOptions,
    prob: &[f32],
    map_w: usize,
    map_h: usize,
    orig_w: u32,
    orig_h: u32,
) -> Vec<DetBox> {
    // Binarise (and optionally dilate with a 2x2 ones kernel, OpenCV anchor semantics:
    // a pixel is set if any of (x,y), (x-1,y), (x,y-1), (x-1,y-1) is above threshold).
    let mut mask = GrayImage::new(map_w as u32, map_h as u32);
    {
        let m = mask.as_mut();
        for y in 0..map_h {
            for x in 0..map_w {
                let on = |xx: usize, yy: usize| prob[yy * map_w + xx] > o.thresh;
                let v = if o.use_dilation {
                    on(x, y)
                        || (x > 0 && on(x - 1, y))
                        || (y > 0 && on(x, y - 1))
                        || (x > 0 && y > 0 && on(x - 1, y - 1))
                } else {
                    on(x, y)
                };
                m[y * map_w + x] = if v { 255 } else { 0 };
            }
        }
    }

    let contours = find_contours::<i32>(&mask);
    let mut boxes: Vec<DetBox> = Vec::new();
    for contour in contours.iter().take(o.max_candidates) {
        let pts: Vec<(f64, f64)> = contour.points.iter().map(|p| (p.x as f64, p.y as f64)).collect();
        if pts.is_empty() {
            continue;
        }
        let rect = min_area_rect(&pts);
        let (points, sside) = mini_box_order(&rect);
        if sside < o.min_size as f64 {
            continue;
        }
        let score = polygon_mean(prob, map_w, map_h, &points) as f32;
        if o.box_thresh > score {
            continue;
        }

        // Unclip: offset distance = area * ratio / perimeter.
        let (area, perimeter) = area_and_perimeter(&points);
        if perimeter <= 0.0 {
            continue;
        }
        let distance = area * o.unclip_ratio as f64 / perimeter;
        let expanded = min_area_rect(&clipper_round_offset(&points, distance));
        let (box_pts, sside) = mini_box_order(&expanded);
        if sside < o.min_size as f64 + 2.0 {
            continue;
        }

        // Map to original coordinates (round half to even, clip, integer like rapidocr's int32 boxes).
        let mut q = [[0f32; 2]; 4];
        for (i, p) in box_pts.iter().enumerate() {
            let x = (p[0] / map_w as f64 * orig_w as f64).round_ties_even().clamp(0.0, orig_w as f64);
            let y = (p[1] / map_h as f64 * orig_h as f64).round_ties_even().clamp(0.0, orig_h as f64);
            q[i] = [x as f32, y as f32];
        }

        // filter_tag_det_res: clockwise order, clip to [0, size-1], drop tiny boxes.
        let mut q = order_points_clockwise(&q);
        for p in q.iter_mut() {
            p[0] = p[0].clamp(0.0, (orig_w - 1) as f32);
            p[1] = p[1].clamp(0.0, (orig_h - 1) as f32);
        }
        let dist = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        let rect_w = dist(q[0], q[1]).trunc();
        let rect_h = dist(q[0], q[3]).trunc();
        if rect_w <= 3.0 || rect_h <= 3.0 {
            continue;
        }
        boxes.push(DetBox { quad: q, score });
    }

    sort_reading_order(&mut boxes, |b| b.quad);
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_size_policies() {
        assert_eq!(network_input_size(2400, 1600, LimitType::Max, 960), (960, 640));
        assert_eq!(network_input_size(800, 600, LimitType::Max, 960), (800, 608));
        assert_eq!(network_input_size(800, 600, LimitType::Min, 736), (992, 736));
        assert_eq!(network_input_size(1000, 1000, LimitType::Min, 736), (992, 992));
        // 4000x3000 -> ratio 0.24 -> 960x720
        assert_eq!(network_input_size(4000, 3000, LimitType::Max, 960), (960, 704));
        // Short side: down for a camera JPEG, up for a web export, same digit height.
        assert_eq!(network_input_size(6000, 4000, LimitType::Short, 960), (1440, 960));
        assert_eq!(network_input_size(1024, 683, LimitType::Short, 960), (1440, 960));
        assert_eq!(network_input_size(683, 1024, LimitType::Short, 960), (960, 1440));
        assert_eq!(network_input_size(6000, 4000, LimitType::Short, 1600), (2400, 1600));
    }

    #[test]
    fn network_size_guards() {
        // Upscale cap: a 320x213 thumbnail at 960 would be x4.5; it stops at x2.5.
        let (w, h) = network_input_size(320, 213, LimitType::Short, 960);
        assert!(w <= 800 && h <= 544, "{w}x{h}");
        // Area cap: 6000x4000 at 2400 would be 3600x2400 = 8.6 MP; it stays under 4 MP.
        let (w, h) = network_input_size(6000, 4000, LimitType::Short, 2400);
        assert!((w as f64) * (h as f64) <= MAX_DET_PIXELS + 32.0 * 2448.0, "{w}x{h}");
        assert!(h >= 1600, "{w}x{h}");
        // ... also for rapidocr's upscale-only policy on a huge native image.
        let (w, h) = network_input_size(8000, 6000, LimitType::Min, 736);
        assert!((w as f64) * (h as f64) <= MAX_DET_PIXELS + 32.0 * 2400.0, "{w}x{h}");
        // Both sides stay multiples of 32.
        for (w, h) in [(6000, 4000), (1024, 683), (333, 777), (5, 5)] {
            let (nw, nh) = network_input_size(w, h, LimitType::Short, 960);
            assert_eq!(nw % 32, 0);
            assert_eq!(nh % 32, 0);
        }
    }
}

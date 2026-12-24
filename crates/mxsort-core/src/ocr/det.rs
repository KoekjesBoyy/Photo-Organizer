//! Text finder: a DB (differentiable binarization) network from PP-OCR and its
//! post-processing, which follows the reference implementation in RapidOCR.

use std::path::Path;

use anyhow::{bail, Context, Result};
use image::{GrayImage, RgbImage};
use imageproc::contours::find_contours;
use ort::session::Session;
use ort::value::Tensor;

use super::geom::{
    area_and_perimeter, clipper_round_offset, min_area_rect, mini_box_order, order_points_clockwise, polygon_mean, side, Quad,
};
use super::imgops::to_nchw_bgr;
use super::session::build_session;

/// The sides of every picture given to the finder are multiples of this.
pub const GRID: u32 = 32;

/// Colour scaling, in the B, G, R order of the input. The values are the ImageNet ones for
/// R, G, B: that is how the network was trained and it finds clearly more plates this way
/// than with the 0.5 / 0.5 that RapidOCR ships.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];
/// A pixel of the text map counts from here ...
const PIXEL_MIN: f32 = 0.3;
/// ... and a box from this average. Low on purpose: the score of a box is one of the things
/// the number score weighs later.
const BOX_MIN: f32 = 0.3;
/// How far a box grows around the core of the text the network marks.
const UNCLIP: f64 = 1.6;
const MIN_SIDE: f64 = 3.0;
const MAX_BOXES: usize = 1000;

/// A piece of text, in pixels of the picture that was searched.
#[derive(Debug, Clone, Copy)]
pub struct DetBox {
    /// Top-left, top-right, bottom-right, bottom-left.
    pub quad: Quad,
    pub score: f32,
}

pub struct Detector {
    session: Session,
    input: String,
}

impl Detector {
    pub fn new(model: &Path, threads: usize) -> Result<Self> {
        let session = build_session(model, threads)?;
        let input = session.inputs().first().map(|o| o.name().to_string()).context("the text finder has no input")?;
        Ok(Self { session, input })
    }

    /// Find text in a picture whose sides are multiples of [`GRID`].
    pub fn find(&mut self, view: &RgbImage) -> Result<Vec<DetBox>> {
        let (w, h) = view.dimensions();
        if w == 0 || h == 0 || w % GRID != 0 || h % GRID != 0 {
            bail!("the text finder needs sides that are multiples of {GRID}, not {w} x {h}");
        }
        let tensor = Tensor::from_array(([1usize, 3, h as usize, w as usize], to_nchw_bgr(view, MEAN, STD, w)))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor])?;
        let (shape, map) = outputs[0].try_extract_tensor::<f32>()?;
        if map.len() != w as usize * h as usize {
            bail!("unexpected output {shape:?} from the text finder");
        }
        Ok(boxes_in_map(map, w as usize, h as usize))
    }
}

/// Boxes around the bright areas of the text map.
fn boxes_in_map(map: &[f32], w: usize, h: usize) -> Vec<DetBox> {
    // Dilated with a 2 x 2 kernel: a pixel is on when it or its left/upper neighbours are.
    let mut mask = GrayImage::new(w as u32, h as u32);
    let m = mask.as_mut();
    for y in 0..h {
        for x in 0..w {
            if map[y * w + x] > PIXEL_MIN {
                m[y * w + x] = 255;
                if x + 1 < w {
                    m[y * w + x + 1] = 255;
                }
                if y + 1 < h {
                    m[(y + 1) * w + x] = 255;
                    if x + 1 < w {
                        m[(y + 1) * w + x + 1] = 255;
                    }
                }
            }
        }
    }

    let mut boxes = Vec::new();
    for contour in find_contours::<i32>(&mask).iter().take(MAX_BOXES) {
        let points: Vec<(f64, f64)> = contour.points.iter().map(|p| (p.x as f64, p.y as f64)).collect();
        if points.is_empty() {
            continue;
        }
        let (core, short) = mini_box_order(&min_area_rect(&points));
        if short < MIN_SIDE {
            continue;
        }
        let score = polygon_mean(map, w, h, &core) as f32;
        if score < BOX_MIN {
            continue;
        }
        let (area, perimeter) = area_and_perimeter(&core);
        if perimeter <= 0.0 {
            continue;
        }
        let grown = min_area_rect(&clipper_round_offset(&core, area * UNCLIP / perimeter));
        let (corners, short) = mini_box_order(&grown);
        if short < MIN_SIDE + 2.0 {
            continue;
        }
        let inside = |p: [f64; 2]| {
            [p[0].round_ties_even().clamp(0.0, w as f64 - 1.0) as f32, p[1].round_ties_even().clamp(0.0, h as f64 - 1.0) as f32]
        };
        let quad = order_points_clockwise(&corners.map(inside));
        if side(quad[0], quad[1]) < 4.0 || side(quad[0], quad[3]) < 4.0 {
            continue;
        }
        boxes.push(DetBox { quad, score });
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bright_block_becomes_one_grown_box() {
        let (w, h) = (128usize, 96usize);
        let mut map = vec![0.0f32; w * h];
        for y in 40..56 {
            for x in 30..80 {
                map[y * w + x] = 0.9;
            }
        }
        map[5 * w + 5] = 0.9; // a speck is no text
        let b = boxes_in_map(&map, w, h);
        assert_eq!(b.len(), 1);
        assert!(b[0].score > 0.8);
        let q = b[0].quad;
        assert!(q[0][0] < 30.0 && q[0][1] < 40.0 && q[2][0] > 80.0 && q[2][1] > 56.0, "{q:?}");
        assert!(q[0][0] > 10.0 && q[0][1] > 20.0 && q[2][0] < 100.0 && q[2][1] < 76.0, "{q:?}");
    }
}

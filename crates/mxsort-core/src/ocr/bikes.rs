//! Finds the motorbikes and the people in a photo (YOLOX-tiny, trained on COCO), so the
//! number reader can look at one rider at a time.

use std::path::Path;

use anyhow::{bail, Context, Result};
use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;

use super::pyramid::Pyramid;
use super::session::build_session;

/// Input side of the network.
const SIDE: usize = 416;
const STRIDES: [usize; 3] = [8, 16, 32];
const CLASS_PERSON: usize = 0;
const CLASS_MOTORBIKE: usize = 3;
const MIN_BIKE: f32 = 0.2;
const MIN_PERSON: f32 = 0.3;
const NMS_IOU: f32 = 0.6;

/// `[left, top, right, bottom]` in photo pixels.
pub type Rect = [f32; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub score: f32,
    pub at: Rect,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub bikes: Vec<Found>,
    pub people: Vec<Found>,
}

pub struct BikeFinder {
    session: Session,
    input: String,
}

impl BikeFinder {
    pub fn new(model: &Path, threads: usize) -> Result<Self> {
        let session = build_session(model, threads)?;
        let input = session.inputs().first().map(|i| i.name().to_string()).context("the bike finder has no input")?;
        Ok(Self { session, input })
    }

    pub fn find(&mut self, photo: &Pyramid) -> Result<Scene> {
        let (w, h) = (photo.width() as f32, photo.height() as f32);
        let ratio = (SIDE as f32 / w).min(SIDE as f32 / h);
        let (nw, nh) = (((w * ratio) as u32).max(1), ((h * ratio) as u32).max(1));
        let (kx, ky) = (w / nw as f32, h / nh as f32);
        let small = photo.affine(&[kx, 0.0, 0.5 * kx - 0.5, 0.0, ky, 0.5 * ky - 0.5], nw, nh);

        let tensor = Tensor::from_array(([1usize, 3, SIDE, SIDE], letterbox(&small)))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor])?;
        let (shape, data) = outputs[0].try_extract_tensor::<f32>()?;
        let cells: usize = STRIDES.iter().map(|s| (SIDE / s) * (SIDE / s)).sum();
        if shape.len() != 3 || shape[1] as usize != cells || (shape[2] as usize) < 5 + CLASS_MOTORBIKE + 1 {
            bail!("unexpected output {shape:?} from the bike finder");
        }
        Ok(decode(data, shape[2] as usize, ratio, w, h))
    }
}

/// BGR, 0..255, top-left aligned on grey.
fn letterbox(img: &RgbImage) -> Vec<f32> {
    let mut t = vec![114f32; 3 * SIDE * SIDE];
    for (x, y, p) in img.enumerate_pixels() {
        let o = y as usize * SIDE + x as usize;
        for c in 0..3 {
            t[c * SIDE * SIDE + o] = p[2 - c] as f32;
        }
    }
    t
}

fn decode(data: &[f32], width: usize, ratio: f32, w: f32, h: f32) -> Scene {
    let mut scene = Scene::default();
    let mut rows = data.chunks_exact(width);
    for stride in STRIDES {
        let n = SIDE / stride;
        for gy in 0..n {
            for gx in 0..n {
                let Some(r) = rows.next() else { return scene };
                let (bike, person) = (r[4] * r[5 + CLASS_MOTORBIKE], r[4] * r[5 + CLASS_PERSON]);
                if bike < MIN_BIKE && person < MIN_PERSON {
                    continue;
                }
                let s = stride as f32;
                let (cx, cy) = ((r[0] + gx as f32) * s, (r[1] + gy as f32) * s);
                let (hw, hh) = (r[2].exp() * s / 2.0, r[3].exp() * s / 2.0);
                let at = [
                    ((cx - hw) / ratio).clamp(0.0, w),
                    ((cy - hh) / ratio).clamp(0.0, h),
                    ((cx + hw) / ratio).clamp(0.0, w),
                    ((cy + hh) / ratio).clamp(0.0, h),
                ];
                if bike >= MIN_BIKE {
                    scene.bikes.push(Found { score: bike, at });
                }
                if person >= MIN_PERSON {
                    scene.people.push(Found { score: person, at });
                }
            }
        }
    }
    scene.bikes = suppress(scene.bikes);
    scene.people = suppress(scene.people);
    scene
}

pub fn area(r: &Rect) -> f32 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

pub fn intersection(a: &Rect, b: &Rect) -> f32 {
    area(&[a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

/// Keep the best of several boxes around the same thing.
fn suppress(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Found> = Vec::new();
    for f in found {
        let doubled = kept.iter().any(|k| {
            let i = intersection(&k.at, &f.at);
            i / (area(&k.at) + area(&f.at) - i + 1e-6) >= NMS_IOU
        });
        if !doubled {
            kept.push(f);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_are_dropped_and_neighbours_kept() {
        let f = |score, x: f32| Found { score, at: [x, 0.0, x + 100.0, 80.0] };
        let kept = suppress(vec![f(0.5, 5.0), f(0.9, 0.0), f(0.4, 90.0)]);
        assert_eq!(kept.iter().map(|k| k.score).collect::<Vec<_>>(), vec![0.9, 0.4]);
    }

    #[test]
    fn a_cell_becomes_a_box_in_photo_pixels() {
        let cells: usize = STRIDES.iter().map(|s| (SIDE / s) * (SIDE / s)).sum();
        let mut data = vec![0f32; cells * 85];
        // Third column, second row of the coarsest grid: a 64 x 32 px bike around (80, 48).
        let first32 = (SIDE / 8) * (SIDE / 8) + (SIDE / 16) * (SIDE / 16);
        let row = &mut data[(first32 + SIDE / 32 + 2) * 85..][..85];
        row[..5].copy_from_slice(&[0.5, 0.5, 2f32.ln(), 0.0, 1.0]);
        row[5 + CLASS_MOTORBIKE] = 0.8;
        let s = decode(&data, 85, 0.5, 832.0, 832.0);
        assert!(s.people.is_empty());
        assert_eq!(s.bikes.len(), 1);
        for (got, want) in s.bikes[0].at.iter().zip([96.0, 64.0, 224.0, 128.0]) {
            assert!((got - want).abs() < 0.01, "{:?}", s.bikes[0].at);
        }
    }
}

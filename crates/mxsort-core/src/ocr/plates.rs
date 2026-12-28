//! Tells whether something that was read is on a rider's number, or on a glove, a helmet, a
//! logo or nothing at all.
//!
//! The text finder and reader only see letters and digits; a crease in a glove or a gap
//! between two trees can look just like a 2. This looks at what is around the box. It is the
//! first half of the bike finder with one small layer on top (`bench/plate_check.py`).

use std::path::Path;

use anyhow::{bail, Context, Result};
use ort::session::Session;
use ort::value::Tensor;

use super::geom::{side, Quad};
use super::pyramid::Pyramid;
use super::session::build_session;

/// Input side of the network.
const SIDE: usize = 128;
/// The three pictures it gets of one box: how much they show, in times the longest side of
/// the box, and whether they are turned along with the text.
const VIEWS: [(f32, bool); 3] = [(2.0, true), (3.5, true), (6.0, false)];
/// More certain than this it never is.
const LIMIT: f32 = 8.0;

pub struct PlateCheck {
    session: Session,
    input: String,
}

impl PlateCheck {
    pub fn new(model: &Path, threads: usize) -> Result<Self> {
        let session = build_session(model, threads)?;
        let input = session.inputs().first().map(|i| i.name().to_string()).context("the plate check has no input")?;
        Ok(Self { session, input })
    }

    /// Log-odds that `quad` (in photo pixels) is on the number of a rider.
    pub fn check(&mut self, photo: &Pyramid, quad: &Quad) -> Result<f32> {
        let (_, odds) = self.run(photo, quad)?;
        Ok(odds.clamp(-LIMIT, LIMIT))
    }

    /// What the network sees, and what it makes of it. The first is only for `bench/plate_check.py`.
    pub fn run(&mut self, photo: &Pyramid, quad: &Quad) -> Result<(Vec<f32>, f32)> {
        let n = SIDE * SIDE;
        let mut data = vec![0f32; VIEWS.len() * 3 * n];
        for ((size, along), out) in VIEWS.into_iter().zip(data.chunks_exact_mut(3 * n)) {
            let picture = photo.affine(&around(quad, size, along), SIDE as u32, SIDE as u32);
            for (i, p) in picture.pixels().enumerate() {
                for c in 0..3 {
                    out[c * n + i] = p[2 - c] as f32;
                }
            }
        }
        let tensor = Tensor::from_array(([VIEWS.len(), 3, SIDE, SIDE], data))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor])?;
        let (_, odds) = outputs[0].try_extract_tensor::<f32>()?;
        let (_, seen) = outputs[1].try_extract_tensor::<f32>()?;
        let [odds] = odds else { bail!("the plate check gives {} answers", odds.len()) };
        Ok((seen.to_vec(), *odds))
    }
}

/// From pixels of a square picture to photo pixels, with the box in the middle.
fn around(q: &Quad, size: f32, along: bool) -> [f32; 6] {
    let (w, h) = (side(q[0], q[1]).max(1.0), side(q[0], q[3]).max(1.0));
    let [ux, uy] = if along { [(q[1][0] - q[0][0]) / w, (q[1][1] - q[0][1]) / w] } else { [1.0, 0.0] };
    let [cx, cy] = [0, 1].map(|i| q.iter().map(|p| p[i]).sum::<f32>() / 4.0);
    let k = size * w.max(h) / SIDE as f32;
    let m = SIDE as f32 / 2.0 - 0.5;
    [k * ux, -k * uy, cx - k * m * (ux - uy), k * uy, k * ux, cy - k * m * (uy + ux)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_is_in_the_middle_of_every_view() {
        // 40 x 20 pixels around (100, 60), turned a quarter.
        let q: Quad = [[110.0, 40.0], [110.0, 80.0], [90.0, 80.0], [90.0, 40.0]];
        for (size, along) in VIEWS {
            let m = around(&q, size, along);
            let at = |x: f32, y: f32| [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]];
            let c = at(63.5, 63.5);
            assert!((c[0] - 100.0).abs() < 1e-3 && (c[1] - 60.0).abs() < 1e-3, "{c:?}");
            // The right-hand side of the picture is where the text goes, or simply the right.
            let r = at(127.5, 63.5);
            let half = size * 40.0 / 2.0;
            let want = if along { [100.0, 60.0 + half] } else { [100.0 + half, 60.0] };
            assert!((r[0] - want[0]).abs() < 1e-3 && (r[1] - want[1]).abs() < 1e-3, "{r:?} {want:?}");
        }
    }
}

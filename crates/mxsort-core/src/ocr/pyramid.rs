//! One photo at full, half, quarter ... size.
//!
//! Every view for the finder and every crop for the reader samples from the smallest level
//! that still holds all the detail it needs. Small far-away numbers keep every pixel, large
//! ones are averaged instead of aliased, and the cost does not grow with the megapixels.

use image::{Rgb, RgbImage};
use imageproc::geometric_transformations::Projection;

use super::geom::{side, Quad};

const MAX_LEVELS: usize = 6;
/// A level is only halved while its short side is at least this long.
const MIN_SIDE: u32 = 128;

pub struct Pyramid {
    levels: Vec<RgbImage>,
}

impl Pyramid {
    pub fn new(img: RgbImage) -> Self {
        let mut levels = vec![img];
        while levels.len() < MAX_LEVELS {
            let last = &levels[levels.len() - 1];
            if last.width().min(last.height()) < MIN_SIDE {
                break;
            }
            let half = halve(last);
            levels.push(half);
        }
        Self { levels }
    }

    pub fn width(&self) -> u32 {
        self.levels[0].width()
    }

    pub fn height(&self) -> u32 {
        self.levels[0].height()
    }

    /// The smallest level whose long side is at least `side` (thumbnails start from it).
    pub fn at_least(&self, side: u32) -> &RgbImage {
        self.levels.iter().rev().find(|l| l.width().max(l.height()) >= side).unwrap_or(&self.levels[0])
    }

    /// Level for an output with `scale` pixels per photo pixel.
    fn level(&self, scale: f32) -> (&RgbImage, f32) {
        let (mut k, mut s) = (0, 1.0f32);
        while k + 1 < self.levels.len() && s * 0.5 >= scale {
            k += 1;
            s *= 0.5;
        }
        (&self.levels[k], s)
    }

    /// `w` x `h` picture whose pixel `(x, y)` shows photo position
    /// `(m[0]*x + m[1]*y + m[2], m[3]*x + m[4]*y + m[5])`; bilinear, borders replicated.
    pub fn affine(&self, m: &[f32; 6], w: u32, h: u32) -> RgbImage {
        let scale = 1.0 / (m[0].hypot(m[3])).max(m[1].hypot(m[4])).max(1e-6);
        let (img, s) = self.level(scale);
        let (sw, sh) = (img.width() as i32, img.height() as i32);
        let src = img.as_raw();
        let stride = sw as usize * 3;
        let (a, b, c) = (m[0] * s, m[1] * s, (m[2] + 0.5) * s - 0.5);
        let (d, e, f) = (m[3] * s, m[4] * s, (m[5] + 0.5) * s - 0.5);
        let mut out = vec![0u8; w as usize * h as usize * 3];
        for (y, row) in out.chunks_exact_mut(w as usize * 3).enumerate() {
            let (cx, cy) = (b * y as f32 + c, e * y as f32 + f);
            for (x, px) in row.chunks_exact_mut(3).enumerate() {
                let (sx, sy) = (a * x as f32 + cx, d * x as f32 + cy);
                let (fx, fy) = (sx.floor(), sy.floor());
                let (tx, ty) = (sx - fx, sy - fy);
                let (ix, iy) = (fx as i32, fy as i32);
                let x0 = ix.clamp(0, sw - 1) as usize * 3;
                let x1 = (ix + 1).clamp(0, sw - 1) as usize * 3;
                let r0 = iy.clamp(0, sh - 1) as usize * stride;
                let r1 = (iy + 1).clamp(0, sh - 1) as usize * stride;
                for ch in 0..3 {
                    let top = src[r0 + x0 + ch] as f32 * (1.0 - tx) + src[r0 + x1 + ch] as f32 * tx;
                    let bottom = src[r1 + x0 + ch] as f32 * (1.0 - tx) + src[r1 + x1 + ch] as f32 * tx;
                    px[ch] = (top * (1.0 - ty) + bottom * ty + 0.5) as u8;
                }
            }
        }
        RgbImage::from_raw(w, h, out).expect("buffer matches the dimensions")
    }

    /// The four-cornered area `q` of the photo as an upright `w` x `h` picture (bicubic).
    pub fn quad(&self, q: &Quad, w: u32, h: u32) -> RgbImage {
        let height = (side(q[0], q[3]) + side(q[1], q[2])) / 2.0;
        let (img, s) = self.level(h as f32 / height.max(1.0));
        let at = |p: [f32; 2]| ((p[0] + 0.5) * s - 0.5, (p[1] + 0.5) * s - 0.5);
        let (wf, hf) = (w as f32, h as f32);
        let corners = [(0.0, 0.0), (wf, 0.0), (wf, hf), (0.0, hf)];
        let mut out = RgbImage::new(w, h);
        let Some(p) = Projection::from_control_points(corners, [at(q[0]), at(q[1]), at(q[2]), at(q[3])]) else {
            return out;
        };
        for (x, y, px) in out.enumerate_pixels_mut() {
            let (sx, sy) = p * (x as f32 + 0.5, y as f32 + 0.5);
            *px = bicubic(img, sx, sy);
        }
        out
    }
}

/// Average of every 2 x 2 block (an odd last row or column is dropped).
fn halve(img: &RgbImage) -> RgbImage {
    let (w, h) = ((img.width() / 2) as usize, (img.height() / 2) as usize);
    let stride = img.width() as usize * 3;
    let src = img.as_raw();
    let mut out = vec![0u8; w * h * 3];
    for (y, row) in out.chunks_exact_mut(w * 3).enumerate() {
        let r0 = &src[2 * y * stride..][..w * 6];
        let r1 = &src[(2 * y + 1) * stride..][..w * 6];
        for ((px, a), b) in row.chunks_exact_mut(3).zip(r0.chunks_exact(6)).zip(r1.chunks_exact(6)) {
            for c in 0..3 {
                px[c] = ((a[c] as u16 + a[c + 3] as u16 + b[c] as u16 + b[c + 3] as u16 + 2) >> 2) as u8;
            }
        }
    }
    RgbImage::from_raw(w as u32, h as u32, out).expect("buffer matches the dimensions")
}

/// OpenCV's cubic kernel (A = -0.75).
#[inline]
fn cubic(t: f32) -> [f32; 4] {
    const A: f32 = -0.75;
    let w0 = ((A * (t + 1.0) - 5.0 * A) * (t + 1.0) + 8.0 * A) * (t + 1.0) - 4.0 * A;
    let w1 = ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0;
    let u = 1.0 - t;
    let w2 = ((A + 2.0) * u - (A + 3.0)) * u * u + 1.0;
    [w0, w1, w2, 1.0 - w0 - w1 - w2]
}

fn bicubic(img: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let (fx, fy) = (x.floor(), y.floor());
    let (wx, wy) = (cubic(x - fx), cubic(y - fy));
    let (ix, iy) = (fx as i64, fy as i64);
    let raw = img.as_raw();
    let mut acc = [0f32; 3];
    for (j, wj) in wy.iter().enumerate() {
        let row = (iy - 1 + j as i64).clamp(0, h - 1) as usize * w as usize;
        for (i, wi) in wx.iter().enumerate() {
            let o = (row + (ix - 1 + i as i64).clamp(0, w - 1) as usize) * 3;
            let k = wi * wj;
            for (a, v) in acc.iter_mut().zip(&raw[o..o + 3]) {
                *a += k * *v as f32;
            }
        }
    }
    Rgb(acc.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| Rgb([(x / 2) as u8, (y / 2) as u8, 7]))
    }

    #[test]
    fn levels_halve_and_keep_positions() {
        let p = Pyramid::new(ramp(500, 401));
        assert_eq!((p.levels[1].width(), p.levels[1].height()), (250, 200));
        assert_eq!(p.at_least(200).width(), 250);
        assert_eq!(p.at_least(9999).width(), 500);
        // The same spot, seen at full size and at a quarter: the same colour.
        let full = p.affine(&[1.0, 0.0, 200.0, 0.0, 1.0, 120.0], 8, 8);
        let small = p.affine(&[4.0, 0.0, 200.0, 0.0, 4.0, 120.0], 8, 8);
        for c in 0..3 {
            assert!((full.get_pixel(0, 0)[c] as i32 - small.get_pixel(0, 0)[c] as i32).abs() <= 1);
        }
        assert_eq!(small.get_pixel(5, 0)[0] as i32 - small.get_pixel(0, 0)[0] as i32, 10);
    }

    #[test]
    fn a_quad_comes_out_upright() {
        let p = Pyramid::new(ramp(400, 300));
        let q: Quad = [[100.0, 60.0], [200.0, 60.0], [200.0, 100.0], [100.0, 100.0]];
        let up = p.quad(&q, 100, 40);
        assert!((up.get_pixel(0, 0)[0] as i32 - 50).abs() <= 1 && (up.get_pixel(99, 39)[0] as i32 - 100).abs() <= 1);
        // The corners in another order turn the picture by a quarter: x now runs along y.
        let turned = p.quad(&[q[1], q[2], q[3], q[0]], 40, 100);
        assert!((turned.get_pixel(0, 0)[0] as i32 - 100).abs() <= 1);
        assert!((turned.get_pixel(0, 99)[0] as i32 - 50).abs() <= 1);
    }

    #[test]
    fn cubic_weights_sum_to_one() {
        for t in [0.0f32, 0.25, 0.5, 0.9] {
            assert!((cubic(t).iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
        assert_eq!(cubic(0.0), [0.0, 1.0, 0.0, 0.0]);
    }
}

//! Pixel-level helpers that reproduce the OpenCV operations used by rapidocr:
//! EXIF orientation, `cv2.resize` (INTER_LINEAR, no antialiasing) and
//! `cv2.warpPerspective` (INTER_CUBIC, BORDER_REPLICATE) for the text crops.

use std::io::Cursor;
use std::path::Path;

use anyhow::{Context, Result};
use image::{imageops, DynamicImage, ImageReader, Rgb, RgbImage};

use super::geom::Quad;

/// Decode an image file and apply its EXIF orientation so that the returned
/// pixels are "as seen by the photographer" (what `cv2.imread` and rapidocr see).
pub fn load_image_oriented(path: impl AsRef<Path>) -> Result<DynamicImage> {
    let path = path.as_ref();
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    load_image_oriented_bytes(&bytes).with_context(|| format!("decoding {}", path.display()))
}

/// Same as [`load_image_oriented`] for an image file that is already in memory
/// (the sorter reads each file once and uses the bytes for EXIF time and decoding).
pub fn load_image_oriented_bytes(bytes: &[u8]) -> Result<DynamicImage> {
    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("detecting the image format")?
        .decode()
        .context("decoding the image")?;
    let orientation = exif_orientation(bytes).unwrap_or(1);
    Ok(apply_exif_orientation(img, orientation))
}

/// Read the EXIF `Orientation` tag (1..=8) from an encoded image; `None` if absent.
pub fn exif_orientation(bytes: &[u8]) -> Option<u32> {
    let exif = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)).ok()?;
    let field = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?;
    field.value.get_uint(0)
}

/// Apply an EXIF orientation value (1..=8) to decoded pixels.
pub fn apply_exif_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// `cv2.resize(img, (dst_w, dst_h))` with the default `INTER_LINEAR`:
/// plain bilinear sampling with half-pixel centres and replicated borders,
/// **without** the antialiasing filter that `image::imageops::resize` applies
/// when shrinking. Used so the detector sees the same pixels as the reference.
pub fn resize_bilinear_cv(src: &RgbImage, dst_w: u32, dst_h: u32) -> RgbImage {
    let (sw, sh) = src.dimensions();
    if (sw, sh) == (dst_w, dst_h) {
        return src.clone();
    }
    assert!(sw > 0 && sh > 0 && dst_w > 0 && dst_h > 0);
    let scale_x = sw as f64 / dst_w as f64;
    let scale_y = sh as f64 / dst_h as f64;

    // Per-axis sample positions and weights (computed once).
    let axis = |dst: u32, scale: f64, src_len: u32| -> Vec<(usize, usize, f32)> {
        (0..dst)
            .map(|d| {
                let f = (d as f64 + 0.5) * scale - 0.5;
                let s = f.floor();
                let frac = (f - s) as f32;
                let s0 = (s as i64).clamp(0, src_len as i64 - 1) as usize;
                let s1 = (s as i64 + 1).clamp(0, src_len as i64 - 1) as usize;
                (s0, s1, frac)
            })
            .collect()
    };
    let xs = axis(dst_w, scale_x, sw);
    let ys = axis(dst_h, scale_y, sh);

    let sp = src.as_raw();
    let sw = sw as usize;
    let mut out = vec![0u8; (dst_w * dst_h * 3) as usize];
    for (dy, &(y0, y1, fy)) in ys.iter().enumerate() {
        let row0 = &sp[y0 * sw * 3..(y0 + 1) * sw * 3];
        let row1 = &sp[y1 * sw * 3..(y1 + 1) * sw * 3];
        let orow = &mut out[dy * dst_w as usize * 3..(dy + 1) * dst_w as usize * 3];
        for (dx, &(x0, x1, fx)) in xs.iter().enumerate() {
            for c in 0..3 {
                let a = row0[x0 * 3 + c] as f32;
                let b = row0[x1 * 3 + c] as f32;
                let cc = row1[x0 * 3 + c] as f32;
                let d = row1[x1 * 3 + c] as f32;
                let top = a + (b - a) * fx;
                let bot = cc + (d - cc) * fx;
                let v = top + (bot - top) * fy;
                orow[dx * 3 + c] = (v + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbImage::from_raw(dst_w, dst_h, out).expect("buffer size matches dimensions")
}

/// rapidocr's `get_rotate_crop_image`: perspective-warp the quadrilateral to an
/// upright rectangle (`cv2.warpPerspective`, `INTER_CUBIC`, `BORDER_REPLICATE`) and
/// rotate it by 90° when it is much taller than wide (vertical text).
pub fn perspective_crop(src: &RgbImage, quad: &Quad) -> RgbImage {
    let p = quad;
    let dist = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let crop_w = dist(p[0], p[1]).max(dist(p[2], p[3])).floor().max(1.0) as u32;
    let crop_h = dist(p[0], p[3]).max(dist(p[1], p[2])).floor().max(1.0) as u32;

    let dst_rect = [(0.0, 0.0), (crop_w as f32, 0.0), (crop_w as f32, crop_h as f32), (0.0, crop_h as f32)];
    let src_quad = [(p[0][0], p[0][1]), (p[1][0], p[1][1]), (p[2][0], p[2][1]), (p[3][0], p[3][1])];

    // Homography that maps destination (crop) pixels back onto the source image.
    let inv = imageproc::geometric_transformations::Projection::from_control_points(dst_rect, src_quad);

    let mut out = RgbImage::new(crop_w, crop_h);
    match inv {
        Some(inv) => {
            for y in 0..crop_h {
                for x in 0..crop_w {
                    let (sx, sy) = inv * (x as f32, y as f32);
                    out.put_pixel(x, y, sample_bicubic_replicate(src, sx, sy));
                }
            }
        }
        None => {
            // Degenerate quad (collinear points): fall back to the axis-aligned crop.
            let x0 = p.iter().map(|q| q[0]).fold(f32::MAX, f32::min).max(0.0) as u32;
            let y0 = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min).max(0.0) as u32;
            let x0 = x0.min(src.width().saturating_sub(1));
            let y0 = y0.min(src.height().saturating_sub(1));
            let w = crop_w.min(src.width() - x0).max(1);
            let h = crop_h.min(src.height() - y0).max(1);
            out = imageops::crop_imm(src, x0, y0, w, h).to_image();
        }
    }

    if out.height() as f32 / out.width() as f32 >= 1.5 {
        // np.rot90 == 90° counter-clockwise == image's rotate270.
        out = imageops::rotate270(&out);
    }
    out
}

/// OpenCV's cubic kernel (`interpolateCubic`, A = -0.75).
#[inline]
fn cubic_weights(t: f32) -> [f32; 4] {
    const A: f32 = -0.75;
    let w0 = ((A * (t + 1.0) - 5.0 * A) * (t + 1.0) + 8.0 * A) * (t + 1.0) - 4.0 * A;
    let w1 = ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0;
    let w2 = ((A + 2.0) * (1.0 - t) - (A + 3.0)) * (1.0 - t) * (1.0 - t) + 1.0;
    let w3 = 1.0 - w0 - w1 - w2;
    [w0, w1, w2, w3]
}

/// Bicubic sample at a sub-pixel position with replicated borders.
fn sample_bicubic_replicate(img: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let fx = x.floor();
    let fy = y.floor();
    let wx = cubic_weights(x - fx);
    let wy = cubic_weights(y - fy);
    let ix = fx as i64;
    let iy = fy as i64;
    let raw = img.as_raw();
    let mut acc = [0f32; 3];
    for (j, wyj) in wy.iter().enumerate() {
        let sy = (iy - 1 + j as i64).clamp(0, h - 1) as usize;
        let mut row = [0f32; 3];
        for (i, wxi) in wx.iter().enumerate() {
            let sx = (ix - 1 + i as i64).clamp(0, w - 1) as usize;
            let o = (sy * w as usize + sx) * 3;
            row[0] += wxi * raw[o] as f32;
            row[1] += wxi * raw[o + 1] as f32;
            row[2] += wxi * raw[o + 2] as f32;
        }
        for c in 0..3 {
            acc[c] += wyj * row[c];
        }
    }
    Rgb([
        (acc[0] + 0.5).clamp(0.0, 255.0) as u8,
        (acc[1] + 0.5).clamp(0.0, 255.0) as u8,
        (acc[2] + 0.5).clamp(0.0, 255.0) as u8,
    ])
}

/// Convert an RGB image to a planar NCHW `f32` tensor in **BGR** channel order,
/// normalised as `(pixel/255 - mean[c]) / std[c]` (mean/std given in BGR order),
/// optionally right-padded with zeros to `pad_w` columns.
pub fn to_nchw_bgr(img: &RgbImage, mean: [f32; 3], std: [f32; 3], pad_w: u32) -> Vec<f32> {
    let (w, h) = img.dimensions();
    let pad_w = pad_w.max(w) as usize;
    let (w, h) = (w as usize, h as usize);
    let raw = img.as_raw();
    let plane = pad_w * h;
    let mut out = vec![0f32; 3 * plane];
    // Output channel c takes RGB channel (2 - c): c=0 -> B, c=1 -> G, c=2 -> R.
    for c in 0..3 {
        let src_c = 2 - c;
        let scale = 1.0 / (255.0 * std[c]);
        let offset = -mean[c] / std[c];
        let dst = &mut out[c * plane..(c + 1) * plane];
        for y in 0..h {
            let srow = &raw[y * w * 3..(y + 1) * w * 3];
            let drow = &mut dst[y * pad_w..y * pad_w + w];
            for x in 0..w {
                drow[x] = srow[x * 3 + src_c] as f32 * scale + offset;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_identity_and_shrink() {
        let mut img = RgbImage::new(4, 2);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = Rgb([(x * 60) as u8; 3]);
        }
        assert_eq!(resize_bilinear_cv(&img, 4, 2), img);
        let half = resize_bilinear_cv(&img, 2, 1);
        // OpenCV INTER_LINEAR 2x shrink averages neighbouring pairs: (0+60)/2, (120+180)/2.
        assert_eq!(half.get_pixel(0, 0)[0], 30);
        assert_eq!(half.get_pixel(1, 0)[0], 150);
    }

    #[test]
    fn cubic_weights_sum_to_one() {
        for t in [0.0f32, 0.25, 0.5, 0.9] {
            let s: f32 = cubic_weights(t).iter().sum();
            assert!((s - 1.0).abs() < 1e-5);
        }
        assert_eq!(cubic_weights(0.0), [0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn nchw_is_bgr_and_padded() {
        let mut img = RgbImage::new(2, 1);
        img.put_pixel(0, 0, Rgb([255, 0, 0]));
        img.put_pixel(1, 0, Rgb([0, 0, 255]));
        let t = to_nchw_bgr(&img, [0.5; 3], [0.5; 3], 3);
        assert_eq!(t.len(), 9);
        // channel 0 = B: pixel0 -> -1, pixel1 -> +1, pad -> 0
        assert_eq!(&t[0..3], &[-1.0, 1.0, 0.0]);
        // channel 2 = R
        assert_eq!(&t[6..9], &[1.0, -1.0, 0.0]);
    }

    #[test]
    fn axis_aligned_crop_is_exact() {
        let mut img = RgbImage::new(10, 10);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgb([(x * 20) as u8, (y * 20) as u8, 7]);
        }
        let quad: Quad = [[2.0, 3.0], [8.0, 3.0], [8.0, 6.0], [2.0, 6.0]];
        let crop = perspective_crop(&img, &quad);
        assert_eq!(crop.dimensions(), (6, 3));
        assert_eq!(*crop.get_pixel(0, 0), Rgb([40, 60, 7]));
        assert_eq!(*crop.get_pixel(5, 2), Rgb([140, 100, 7]));
    }
}

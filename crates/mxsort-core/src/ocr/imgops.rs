//! Loading photos the right way up, and pictures as network input.

use std::io::Cursor;
use std::path::Path;

use anyhow::{Context, Result};
use image::{DynamicImage, ImageReader, RgbImage};

use super::pyramid::Pyramid;

/// Open a photo the way the photographer sees it (turned as its EXIF data says).
pub fn load_photo(path: &Path) -> Result<Pyramid> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    decode_photo(&bytes).with_context(|| format!("decoding {}", path.display()))
}

/// [`load_photo`] for a file that is in memory already.
pub fn decode_photo(bytes: &[u8]) -> Result<Pyramid> {
    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("detecting the image format")?
        .decode()
        .context("decoding the image")?;
    let orientation = exif_orientation(bytes).unwrap_or(1);
    Ok(Pyramid::new(apply_exif_orientation(img, orientation).into_rgb8()))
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
    use image::Rgb;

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
}

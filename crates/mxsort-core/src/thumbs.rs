//! Fast thumbnails, plate crops and the on-disk thumbnail cache
//! (`<output>/.mxsorter/thumbs/<run_id>/`, safe to delete).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};

use crate::ocr::Quad;
use crate::scan::MXSORTER_DIR;

/// Size of the feed/review thumbnails and of candidate crops.
pub const THUMB_SIDE: u32 = 160;
pub const CROP_SIDE: u32 = 240;
pub const THUMB_QUALITY: u8 = 72;

/// Downscale so the long side is `max_side` (never upscales): a box filter down to at
/// most 2x the target, then a triangle filter for the last step.
pub fn make_thumbnail(img: &DynamicImage, max_side: u32) -> RgbImage {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let max_side = max_side.max(8);
    let long = w.max(h);
    if long <= max_side {
        return img.to_rgb8();
    }
    let scale = max_side as f64 / long as f64;
    let tw = ((w as f64 * scale).round() as u32).max(1);
    let th = ((h as f64 * scale).round() as u32).max(1);
    let mut rgb = img.to_rgb8();
    if long > 2 * max_side {
        let s2 = (2 * max_side) as f64 / long as f64;
        let w2 = ((w as f64 * s2).round() as u32).max(1);
        let h2 = ((h as f64 * s2).round() as u32).max(1);
        rgb = image::imageops::thumbnail(&rgb, w2, h2);
    }
    image::imageops::resize(&rgb, tw, th, FilterType::Triangle)
}

/// JPEG-encode an RGB image.
pub fn encode_jpeg(rgb: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100));
    enc.encode_image(rgb).context("encoding JPEG")?;
    Ok(buf)
}

/// Thumbnail with long side `max_side` as JPEG bytes.
pub fn thumbnail_jpeg(img: &DynamicImage, max_side: u32, quality: u8) -> Result<Vec<u8>> {
    encode_jpeg(&make_thumbnail(img, max_side), quality)
}

/// `data:image/jpeg;base64,...`
pub fn data_url(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// Axis-aligned crop around a text box, enlarged by `margin_frac` of its size on every side.
pub fn crop_quad(img: &DynamicImage, quad: &Quad, margin_frac: f32) -> DynamicImage {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x0 = quad.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
    let x1 = quad.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
    let y0 = quad.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let y1 = quad.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let mx = (x1 - x0).max(1.0) * margin_frac;
    let my = (y1 - y0).max(1.0) * margin_frac;
    let cx0 = (x0 - mx).clamp(0.0, w - 1.0);
    let cy0 = (y0 - my).clamp(0.0, h - 1.0);
    let cx1 = (x1 + mx).clamp(cx0 + 1.0, w);
    let cy1 = (y1 + my).clamp(cy0 + 1.0, h);
    img.crop_imm(cx0 as u32, cy0 as u32, (cx1 - cx0).max(1.0) as u32, (cy1 - cy0).max(1.0) as u32)
}

/// `<output>/.mxsorter/thumbs/<run_id>`
pub fn thumbs_dir(output: &Path, run_id: &str) -> PathBuf {
    output.join(MXSORTER_DIR).join("thumbs").join(run_id)
}

/// Stable 64-bit FNV-1a hash of a path, as 16 hex digits.
pub fn path_hash(path: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Cache file for a photo: `<thumbs_dir>/<hash of src_path>-<kind>.jpg`
/// (`kind` e.g. `t160` for the small thumb, `c0`, `c1`, ... for candidate crops).
pub fn thumb_path(output: &Path, run_id: &str, src_path: &Path, kind: &str) -> PathBuf {
    thumbs_dir(output, run_id).join(format!("{}-{kind}.jpg", path_hash(src_path)))
}

/// Read a cached JPEG as a data URL, if present.
pub fn read_data_url(path: &Path) -> Option<String> {
    std::fs::read(path).ok().filter(|b| !b.is_empty()).map(|b| data_url(&b))
}

/// Data URL of a thumbnail of `photo`. When `cache_file` is given and exists it is used;
/// otherwise the thumbnail is generated (and written to `cache_file`, best-effort).
pub fn get_or_make_thumb(photo: &Path, max_side: u32, cache_file: Option<&Path>) -> Result<String> {
    if let Some(url) = cache_file.and_then(read_data_url) {
        return Ok(url);
    }
    let img = crate::ocr::load_image_oriented(photo)?;
    let jpeg = thumbnail_jpeg(&img, max_side, THUMB_QUALITY)?;
    if let Some(c) = cache_file {
        if let Some(parent) = c.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(c, &jpeg);
    }
    Ok(data_url(&jpeg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn test_image(w: u32, h: u32) -> DynamicImage {
        let mut img = RgbImage::new(w, h);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = Rgb([(x % 256) as u8, (y % 256) as u8, 128]);
        }
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn thumbnail_sizes_and_data_url() {
        let img = test_image(1200, 800);
        let t = make_thumbnail(&img, 160);
        assert_eq!((t.width(), t.height()), (160, 107));
        let t = make_thumbnail(&img, 300);
        assert_eq!((t.width(), t.height()), (300, 200));
        let small = make_thumbnail(&test_image(100, 50), 160);
        assert_eq!((small.width(), small.height()), (100, 50), "never upscaled");
        let jpeg = thumbnail_jpeg(&img, 160, 70).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let url = data_url(&jpeg);
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"));
    }

    #[test]
    fn crop_with_margin_is_clamped() {
        let img = test_image(200, 100);
        let quad: Quad = [[10.0, 10.0], [50.0, 10.0], [50.0, 30.0], [10.0, 30.0]];
        // x: 10..50 +-20 -> clamped to 0..70; y: 10..30 +-10 -> 0..40
        let c = crop_quad(&img, &quad, 0.5);
        assert_eq!((c.width(), c.height()), (70, 40));
        let edge: Quad = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]];
        let c = crop_quad(&img, &edge, 1.0);
        assert_eq!((c.width(), c.height()), (40, 20));
    }

    #[test]
    fn cache_paths_and_lazy_generation() {
        let out = Path::new("/out");
        let p = thumb_path(out, "run1", Path::new("/src/a.jpg"), "t160");
        assert!(p.starts_with("/out/.mxsorter/thumbs/run1"));
        assert!(p.to_string_lossy().ends_with("-t160.jpg"));
        assert_ne!(path_hash(Path::new("/a")), path_hash(Path::new("/b")));

        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("p.jpg");
        std::fs::write(&photo, thumbnail_jpeg(&test_image(640, 480), 640, 80).unwrap()).unwrap();
        let cache = dir.path().join("cache/x-t160.jpg");
        let url = get_or_make_thumb(&photo, 160, Some(&cache)).unwrap();
        assert!(cache.exists());
        let again = get_or_make_thumb(&photo, 160, Some(&cache)).unwrap();
        assert_eq!(url, again);
        assert!(get_or_make_thumb(&dir.path().join("missing.jpg"), 160, None).is_err());
    }
}

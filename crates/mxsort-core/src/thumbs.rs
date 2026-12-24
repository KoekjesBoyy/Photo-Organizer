//! Small versions of photos.

use std::io::Cursor;
use std::path::Path;

use anyhow::{Context, Result};
use exif::{In, Tag};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::RgbImage;

use crate::ocr::{apply_exif_orientation, load_photo, Pyramid};
use crate::time::head;

/// Long side of the small picture of a photo.
pub const THUMB_SIDE: u32 = 288;
pub const THUMB_QUALITY: u8 = 72;

/// The photo with its long side at most `side`, as JPEG.
pub fn small_jpeg(photo: &Pyramid, side: u32, quality: u8) -> Result<Vec<u8>> {
    let from = photo.at_least(2 * side);
    let long = from.width().max(from.height()).max(1);
    if long <= side {
        return encode_jpeg(from, quality);
    }
    let part = |v: u32| ((v as f64 * side as f64 / long as f64).round() as u32).max(1);
    encode_jpeg(&image::imageops::resize(from, part(from.width()), part(from.height()), FilterType::Triangle), quality)
}

pub fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)).encode_image(img).context("encoding a JPEG")?;
    Ok(out)
}

/// What is around `area` (left, top, width and height as shares of the photo), to read a plate
/// with one's own eyes: `shape` times as wide as high, at most `width` pixels wide.
pub fn detail(photo: &Pyramid, area: [f32; 4], shape: f32, width: u32) -> Result<Vec<u8>> {
    let (pw, ph) = (photo.width() as f32, photo.height() as f32);
    let [left, top, aw, ah] = [area[0] * pw, area[1] * ph, area[2] * pw, area[3] * ph];
    let w = (1.8 * aw).max(2.0 * ah * shape).max(48.0).min(pw).min(ph * shape).max(1.0);
    let h = w / shape;
    let x = (left + (aw - w) / 2.0).clamp(0.0, (pw - w).max(0.0));
    let y = (top + (ah - h) / 2.0).clamp(0.0, (ph - h).max(0.0));
    let out = (w.round() as u32).clamp(1, width);
    let step = w / out as f32;
    encode_jpeg(&photo.affine(&[step, 0.0, x, 0.0, step, y], out, ((out as f32 / shape).round() as u32).max(1)), 88)
}

/// The small picture in `kept`, or a new one made from `photo` (and stored there).
pub fn thumbnail(photo: &Path, kept: &Path) -> Result<Vec<u8>> {
    if let Ok(jpeg) = std::fs::read(kept) {
        if !jpeg.is_empty() {
            return Ok(jpeg);
        }
    }
    let jpeg = small_jpeg(&load_photo(photo)?, THUMB_SIDE, THUMB_QUALITY)?;
    if let Some(dir) = kept.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(kept, &jpeg);
    Ok(jpeg)
}

/// The small picture that cameras put in their files, the right way up and without the black
/// bars around it. `None` when there is none. A hundred times faster than opening the photo.
pub fn embedded(photo: &Path) -> Option<Vec<u8>> {
    let exif = exif::Reader::new().read_from_container(&mut Cursor::new(head(photo)?)).ok()?;
    let number = |tag, part| exif.get_field(tag, part)?.value.get_uint(0);
    let start = number(Tag::JPEGInterchangeFormat, In::THUMBNAIL)? as usize;
    let end = start.checked_add(number(Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)? as usize)?;
    let img = image::load_from_memory(exif.buf().get(start..end)?).ok()?;

    // The picture is always 4:3; that of a 3:2 photo has bars above and below.
    let (w, h) = (img.width() as f32, img.height() as f32);
    let shape = number(Tag::PixelXDimension, In::PRIMARY)? as f32 / number(Tag::PixelYDimension, In::PRIMARY)?.max(1) as f32;
    // Two lines more go: next to a bar the picture is dark as well.
    let part = |full: f32, seen: f32| if seen < full - 1.0 { (seen - 2.0).max(1.0) as u32 } else { full as u32 };
    let (cw, ch) = (part(w, h * shape), part(h, w / shape));
    let img = img.crop_imm((img.width() - cw) / 2, (img.height() - ch) / 2, cw, ch);
    let turn = number(Tag::Orientation, In::PRIMARY).unwrap_or(1);
    encode_jpeg(&apply_exif_orientation(img, turn).into_rgb8(), 85).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_detail_shows_the_plate_and_a_bit_around_it() {
        let mut img = RgbImage::from_pixel(800, 600, image::Rgb([20, 60, 20]));
        (400..480).for_each(|x| (300..340).for_each(|y| img.put_pixel(x, y, image::Rgb([240, 240, 240]))));
        let photo = Pyramid::new(img);
        let look = |area| image::load_from_memory(&detail(&photo, area, 1.6, 560).unwrap()).unwrap().to_rgb8();
        let d = look([0.5, 0.5, 0.1, 40.0 / 600.0]);
        assert_eq!((d.width(), d.height()), (144, 90));
        assert!(d.get_pixel(72, 45)[0] > 200 && d.get_pixel(4, 4)[0] < 60, "the plate is in the middle, with room around it");
        let edge = look([0.97, 0.0, 0.03, 0.05]);
        assert_eq!(edge.width(), 96, "at the edge of the photo");
        assert_eq!(look([0.0, 0.0, 1.0, 1.0]).width(), 560);
    }
    use image::Rgb;

    /// A JPEG as a camera makes it: 6000x4000 according to its EXIF data, upright (orientation
    /// 6), with a 160x120 picture that has black bars.
    fn from_a_camera() -> Vec<u8> {
        let small = RgbImage::from_fn(160, 120, |_, y| if (7..113).contains(&y) { Rgb([200, 60, 40]) } else { Rgb([0, 0, 0]) });
        let small = encode_jpeg(&small, 90).unwrap();
        let mut tiff: Vec<u8> = b"MM\0*\0\0\0\x08".to_vec();
        let entry = |t: &mut Vec<u8>, tag: u16, value: u32| {
            t.extend(tag.to_be_bytes());
            t.extend(4u16.to_be_bytes()); // LONG
            t.extend(1u32.to_be_bytes());
            t.extend(value.to_be_bytes());
        };
        // IFD0 at 8 (2 entries), EXIF IFD at 38 (2 entries), IFD1 at 68 (2 entries), picture at 98.
        tiff.extend(2u16.to_be_bytes());
        entry(&mut tiff, 0x0112, 6);
        entry(&mut tiff, 0x8769, 38);
        tiff.extend(68u32.to_be_bytes());
        tiff.extend(2u16.to_be_bytes());
        entry(&mut tiff, 0xA002, 6000);
        entry(&mut tiff, 0xA003, 4000);
        tiff.extend(0u32.to_be_bytes());
        tiff.extend(2u16.to_be_bytes());
        entry(&mut tiff, 0x0201, 98);
        entry(&mut tiff, 0x0202, small.len() as u32);
        tiff.extend(0u32.to_be_bytes());
        tiff.extend(&small);
        let photo = encode_jpeg(&RgbImage::from_pixel(60, 40, Rgb([200, 60, 40])), 90).unwrap();
        let mut file = photo[..2].to_vec();
        file.extend([0xFF, 0xE1]);
        file.extend((tiff.len() as u16 + 8).to_be_bytes());
        file.extend(b"Exif\0\0");
        file.extend(tiff);
        file.extend(&photo[2..]);
        file
    }

    #[test]
    fn the_picture_of_the_camera_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("p.jpg");
        std::fs::write(&file, from_a_camera()).unwrap();
        let img = image::load_from_memory(&embedded(&file).unwrap()).unwrap().into_rgb8();
        assert_eq!((img.width(), img.height()), (104, 160), "no bars, and upright");
        assert!(img.pixels().all(|p| p[0] > 150), "nothing black is left");
        std::fs::write(&file, encode_jpeg(&RgbImage::new(60, 40), 90).unwrap()).unwrap();
        assert!(embedded(&file).is_none());
        assert!(embedded(&tmp.path().join("gone.jpg")).is_none());
    }

    #[test]
    fn small_pictures_keep_their_shape_and_are_kept() {
        let photo = RgbImage::from_fn(1200, 800, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
        let size = |jpeg: &[u8]| {
            let i = image::load_from_memory(jpeg).unwrap();
            (i.width(), i.height())
        };
        let p = Pyramid::new(photo.clone());
        assert_eq!(size(&small_jpeg(&p, 288, 70).unwrap()), (288, 192));
        assert_eq!(size(&small_jpeg(&p, 5000, 70).unwrap()), (1200, 800), "never enlarged");

        let tmp = tempfile::tempdir().unwrap();
        let (file, kept) = (tmp.path().join("p.jpg"), tmp.path().join("thumbs/p.jpg"));
        std::fs::write(&file, encode_jpeg(&photo, 80).unwrap()).unwrap();
        let first = thumbnail(&file, &kept).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(thumbnail(&file, &kept).unwrap(), first, "from the kept file");
        assert!(thumbnail(&file, &tmp.path().join("other.jpg")).is_err());
    }
}

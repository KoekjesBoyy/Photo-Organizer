//! Reads the numbers in a photo, one rider at a time.
//!
//! The text finder is fussy: whether it sees a plate depends on how large and how tilted the
//! number is. So every motorbike is brought to a known size first and is looked at up to
//! five times, each time a little larger or tilted the other way, until its number is
//! certain or there clearly is none. Every rider in the photo gets the same treatment, also
//! those at the edge.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::bikes::{BikeFinder, Found, Rect, Scene};
use super::det::{Detector, GRID};
use super::geom::{bounds, side, Quad};
use super::plates::PlateCheck;
use super::pyramid::Pyramid;
use super::rec::{crop_for, Read, Recognizer};

/// The bike finder, the text finder, the text reader and the plate check.
pub const MODELS: [&str; 4] = ["yolox_tiny.onnx", "finder.onnx", "reader.onnx", "plates.onnx"];

/// `(size of the bike in pixels, tilt in degrees)` of the looks at one rider, cheapest first.
/// Each one finds plates the ones before it miss. A sixth and seventh find hardly any more.
pub const LOOKS: [(f32, f32); 5] = [(500.0, 0.0), (640.0, 20.0), (640.0, -20.0), (820.0, 20.0), (1000.0, 0.0)];
/// Riders looked at in one photo, largest first.
const MAX_RIDERS: usize = 12;
/// Smaller bikes (photo pixels) hold no readable number.
const MIN_BIKE: f32 = 40.0;
const MAX_ENLARGE: f32 = 2.5;
/// Largest picture for the finder, in pixels: bounds time and memory (about 270 bytes each).
const MAX_VIEW: f32 = 1.3e6;
/// A person without a bike counts as a rider when large and wide enough: seen from the front,
/// or leaning over, rider and bike look like one person. At most this many per photo.
const MAX_LOOSE: usize = 2;
const LOOSE_SCORE: f32 = 0.4;
/// Smallest size as a share of the short side of the photo and of the largest bike.
const LOOSE_SIZE: f32 = 0.2;
const LOOSE_TO_BIKE: f32 = 0.6;
/// Someone who stands is higher than this times the width.
const STANDING: f32 = 1.9;
/// Height of a race number as a share of the bike size. Smaller is sponsor text, larger a
/// banner; neither is worth reading.
const NUMBER_HEIGHT: std::ops::RangeInclusive<f32> = 0.04..=0.46;
/// A box this many times wider than high holds a word.
const MAX_ASPECT: f32 = 6.0;
/// A narrower box is one digit, or text that runs sideways.
const TALL: f32 = 0.67;
/// Anything smaller (photo pixels) is unreadable.
const MIN_BOX: f32 = 4.0;
/// Boxes that cover each other this much (shared part of both together) look the same to the plate check.
const SAME_BOX: f32 = 0.7;

/// A motorbike with its rider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rider {
    /// The part of the photo that is searched: bike, rider and a small margin.
    pub area: Rect,
    pub bike: Rect,
    /// Square root of the area of the bike.
    pub size: f32,
    /// How sure the bike finder is.
    pub score: f32,
    /// `false`: only a person was found, and `bike` is where its bike should be.
    pub bike_seen: bool,
}

/// The ways one box is read. A number that stays the same when a little more or less of the
/// picture is shown is a number; one that changes was cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Crop {
    #[serde(rename = "b")]
    Base,
    /// Turned a quarter: sideways text.
    #[serde(rename = "s")]
    Side,
    #[serde(rename = "p")]
    Padded,
    #[serde(rename = "w")]
    Wide,
    #[serde(rename = "t")]
    Tight,
}

/// One box the text finder found in one look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// Index into [`Reading::riders`].
    pub rider: u8,
    pub look: u8,
    /// How sure the text finder is.
    pub found: f32,
    pub quad: Quad,
    /// Spread of the brightness inside the box, 0..=128.
    pub contrast: f32,
    /// Log-odds that this is on the number of a rider; 0 when nothing like a number was read.
    pub plate: f32,
    pub reads: Vec<(Crop, Read)>,
}

/// Everything that was seen in one photo. [`crate::score`] turns it into numbers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub width: u32,
    pub height: u32,
    pub riders: Vec<Rider>,
    pub spots: Vec<Spot>,
}

/// Where the time of one photo went, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Spent {
    /// Reading and unpacking the file.
    pub open: f64,
    pub bikes: f64,
    /// Finding text, and how many looks that took.
    pub find: f64,
    pub looks: u32,
    /// Reading it, and how many times.
    pub read: f64,
    pub reads: u32,
    /// Checking that it is on a plate, and how many times.
    pub check: f64,
    pub checks: u32,
}

/// The four networks. Not shareable between threads: every worker has its own.
pub struct PlateReader {
    bikes: BikeFinder,
    det: Detector,
    rec: Recognizer,
    check: PlateCheck,
    /// About the last photo.
    pub spent: Spent,
}

impl PlateReader {
    pub fn new(models: &Path, threads: usize) -> Result<Self> {
        Ok(Self {
            bikes: BikeFinder::new(&models.join(MODELS[0]), threads).context("loading the bike finder")?,
            det: Detector::new(&models.join(MODELS[1]), threads).context("loading the text finder")?,
            rec: Recognizer::new(&models.join(MODELS[2]), threads).context("loading the text reader")?,
            check: PlateCheck::new(&models.join(MODELS[3]), threads).context("loading the plate check")?,
            spent: Spent::default(),
        })
    }

    /// Look at every rider until `done` says that is enough. It gets the reading so far and
    /// the number of looks that took, and returns the riders that are done.
    pub fn read(&mut self, photo: &Pyramid, done: &dyn Fn(&Reading, usize) -> Vec<u8>) -> Result<Reading> {
        let (w, h) = (photo.width() as f32, photo.height() as f32);
        let start = Instant::now();
        let scene = self.bikes.find(photo)?;
        self.spent = Spent { bikes: ms(start), ..Spent::default() };
        let mut reading =
            Reading { width: photo.width(), height: photo.height(), riders: riders(&scene, w, h), spots: Vec::new() };
        let mut todo: Vec<u8> = (0..reading.riders.len() as u8).collect();
        for (i, (size, tilt)) in LOOKS.into_iter().enumerate() {
            for &r in &todo {
                self.look(photo, &mut reading, r, i as u8, size, tilt)?;
            }
            if todo.is_empty() || i + 1 == LOOKS.len() {
                break;
            }
            let enough = done(&reading, i + 1);
            todo.retain(|r| !enough.contains(r));
        }
        Ok(reading)
    }

    /// Look at one rider with its bike at `size` pixels.
    fn look(&mut self, photo: &Pyramid, out: &mut Reading, rider: u8, look: u8, size: f32, tilt: f32) -> Result<()> {
        let Rider { area, size: bike, .. } = out.riders[rider as usize];
        let (w, h) = (area[2] - area[0], area[3] - area[1]);
        let scale = (size / bike).min(MAX_ENLARGE).min((MAX_VIEW / (w * h).max(1.0)).sqrt());
        let (vw, vh, to_photo) = view(&area, scale, tilt);
        let start = Instant::now();
        let picture = photo.affine(&to_photo, vw, vh);
        let texts = self.det.find(&picture)?;
        self.spent.find += ms(start);
        self.spent.looks += 1;
        for found in texts {
            let q = found.quad;
            let aspect = side(q[0], q[1]) / side(q[0], q[3]).max(1.0);
            if aspect > MAX_ASPECT {
                continue;
            }
            let m = &to_photo;
            let quad = q.map(|p| [round(m[0] * p[0] + m[1] * p[1] + m[2], 10.0), round(m[3] * p[0] + m[4] * p[1] + m[5], 10.0)]);
            let height = (side(quad[0], quad[3]) + side(quad[1], quad[2])) / 2.0;
            if !NUMBER_HEIGHT.contains(&(height / bike)) || height < MIN_BOX || side(quad[0], quad[1]) < MIN_BOX {
                continue;
            }
            let start = Instant::now();
            let (contrast, reads) = self.read_box(photo, &quad, aspect)?;
            self.spent.read += ms(start);
            self.spent.reads += reads.len() as u32;
            let plate = if reads.iter().any(|(_, r)| looks_like_a_number(&r.text)) { self.plate(photo, &quad, &out.spots)? } else { 0.0 };
            out.spots.push(Spot { rider, look, found: round(found.score, 1e4), quad, contrast: round(contrast, 10.0), plate, reads });
        }
        Ok(())
    }

    /// Is it on a plate? An earlier look may have found the same box already.
    fn plate(&mut self, photo: &Pyramid, q: &Quad, before: &[Spot]) -> Result<f32> {
        let b = bounds(q);
        let same = |s: &&Spot| {
            let o = bounds(&s.quad);
            let i = super::bikes::intersection(&b, &o);
            s.plate != 0.0 && i / (super::bikes::area(&b) + super::bikes::area(&o) - i).max(1e-6) >= SAME_BOX
        };
        if let Some(s) = before.iter().find(same) {
            return Ok(s.plate);
        }
        let start = Instant::now();
        let odds = round(self.check.check(photo, q)?, 100.0);
        self.spent.check += ms(start);
        self.spent.checks += 1;
        // 0 stands for "not checked".
        Ok(if odds == 0.0 { 0.01 } else { odds })
    }

    fn read_box(&mut self, photo: &Pyramid, q: &Quad, aspect: f32) -> Result<(f32, Vec<(Crop, Read)>)> {
        let mut reads = Vec::with_capacity(5);
        if aspect < TALL {
            reads.push((Crop::Side, self.rec.read(photo, &[q[1], q[2], q[3], q[0]])?));
        }
        let crop = crop_for(photo, q);
        reads.push((Crop::Base, self.rec.read_crop(&crop)?));
        if reads.iter().any(|(_, r)| looks_like_a_number(&r.text)) {
            for (kind, along, across) in [(Crop::Padded, 0.15, 0.12), (Crop::Wide, 0.75, 0.08), (Crop::Tight, -0.06, -0.08)] {
                reads.push((kind, self.rec.read(photo, &grow(q, along, across))?));
            }
        }
        Ok((contrast(&crop), reads))
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Readings are kept on disk: a few digits are enough, and rounding them here already makes
/// a kept reading score exactly like a fresh one.
fn round(v: f32, steps: f32) -> f32 {
    (v * steps).round() / steps
}

/// One search area per bike, largest first: the bike with the people on it. Then the people
/// that must have a bike the finder missed.
fn riders(scene: &Scene, w: f32, h: f32) -> Vec<Rider> {
    let mut bikes: Vec<&Found> = scene.bikes.iter().collect();
    bikes.sort_by(|a, b| super::bikes::area(&b.at).total_cmp(&super::bikes::area(&a.at)));
    let mut out: Vec<Rider> = Vec::new();
    for f in bikes {
        let b = f.at;
        let size = super::bikes::area(&b).max(1.0).sqrt();
        if size < MIN_BIKE {
            continue;
        }
        let mut a = b;
        for p in scene.people.iter().map(|p| p.at) {
            let (pw, ph) = (p[2] - p[0], p[3] - p[1]);
            let across = b[2].min(p[2]) - b[0].max(p[0]);
            let down = b[3].min(p[3]) - b[1].max(p[1]);
            let on_it = across > 0.5 * pw && down > 0.15 * ph && ph < 2.2 * (b[3] - b[1]) + 0.5 * size && ph > 0.35 * size;
            if on_it {
                a = [a[0].min(p[0]), a[1].min(p[1]), a[2].max(p[2]), a[3].max(p[3])];
            }
        }
        let g = 0.08 * size;
        let area = [(a[0] - g).max(0.0), (a[1] - g).max(0.0), (a[2] + g).min(w), (a[3] + g).min(h)];
        // Part of a rider that is searched already, at about the same scale.
        let t = 0.12 * size;
        let covered = out.iter().any(|r| {
            area[0] >= r.area[0] - t && area[1] >= r.area[1] - t && area[2] <= r.area[2] + t && area[3] <= r.area[3] + t && r.size < 1.6 * size
        });
        if !covered {
            out.push(Rider { area, bike: b, size, score: f.score, bike_seen: true });
            if out.len() == MAX_RIDERS {
                return out;
            }
        }
    }

    let largest = out.iter().map(|r| r.size).fold(0.0, f32::max);
    let mut loose: Vec<&Found> = scene.people.iter().filter(|p| p.score >= LOOSE_SCORE).collect();
    loose.sort_by(|a, b| super::bikes::area(&b.at).total_cmp(&super::bikes::area(&a.at)));
    let mut left = MAX_LOOSE.min(MAX_RIDERS - out.len());
    for p in loose {
        if left == 0 {
            break;
        }
        let [x0, y0, x1, y1] = p.at;
        let bike = [x0, y0 + 0.25 * (y1 - y0), x1, y1];
        let size = super::bikes::area(&bike).max(1.0).sqrt();
        let searched = |r: &Rider| {
            let across = (x1.min(r.area[2]) - x0.max(r.area[0])).max(0.0);
            let down = (y1.min(r.area[3]) - y0.max(r.area[1])).max(0.0);
            across * down > 0.5 * super::bikes::area(&p.at)
        };
        if size < (LOOSE_SIZE * w.min(h)).max(LOOSE_TO_BIKE * largest) || y1 - y0 > STANDING * (x1 - x0) || out.iter().any(searched) {
            continue;
        }
        let g = 0.08 * size;
        let area = [(x0 - g).max(0.0), (y0 - g).max(0.0), (x1 + g).min(w), (y1 + g).min(h)];
        out.push(Rider { area, bike, size, score: p.score, bike_seen: false });
        left -= 1;
    }
    out
}

/// Size of the picture for the finder and the matrix from its pixels to photo pixels.
fn view(area: &Rect, scale: f32, tilt: f32) -> (u32, u32, [f32; 6]) {
    let grid = |v: f32| ((v / GRID as f32).round() as u32).max(1) * GRID;
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    let (vw, vh) = (grid(w * scale), grid(h * scale));
    let (kx, ky) = (w / vw as f32, h / vh as f32);
    let (s, c) = tilt.to_radians().sin_cos();
    let (cx, cy) = (vw as f32 / 2.0, vh as f32 / 2.0);
    let m = [
        c * kx,
        -s * kx,
        (cx - c * cx + s * cy + 0.5) * kx + area[0] - 0.5,
        s * ky,
        c * ky,
        (cy - s * cx - c * cy + 0.5) * ky + area[1] - 0.5,
    ];
    (vw, vh, m)
}

/// The box with more (or less) around it, as shares of the text height: `along` the text on
/// both ends, `across` it above and below.
fn grow(q: &Quad, along: f32, across: f32) -> Quad {
    let (w, h) = (side(q[0], q[1]).max(1e-6), side(q[0], q[3]).max(1e-6));
    let u = [(q[1][0] - q[0][0]) / w, (q[1][1] - q[0][1]) / w];
    let v = [(q[3][0] - q[0][0]) / h, (q[3][1] - q[0][1]) / h];
    let shift = |p: [f32; 2], a: f32, b: f32| [p[0] + h * (a * u[0] + b * v[0]), p[1] + h * (a * u[1] + b * v[1])];
    [shift(q[0], -along, -across), shift(q[1], along, -across), shift(q[2], along, across), shift(q[3], -along, across)]
}

/// Worth more reads: it holds a digit, or is short and made of letters that look like digits.
fn looks_like_a_number(text: &str) -> bool {
    let c: Vec<char> = text.chars().filter(|c| c.is_alphanumeric() || *c == '|').collect();
    c.iter().any(|c| c.is_numeric()) || (!c.is_empty() && c.len() <= 3 && c.iter().all(|c| "OQDILZSBGT|".contains(c.to_ascii_uppercase())))
}

fn contrast(crop: &image::RgbImage) -> f32 {
    let n = (crop.width() * crop.height()).max(1) as f32;
    let (mut sum, mut squares) = (0.0f32, 0.0f32);
    for p in crop.pixels() {
        let y = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
        sum += y;
        squares += y * y;
    }
    (squares / n - (sum / n).powi(2)).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(at: Rect) -> Found {
        Found { score: 0.8, at }
    }

    #[test]
    fn every_bike_gets_its_own_area_with_its_rider() {
        let scene = Scene {
            bikes: vec![found([600.0, 500.0, 900.0, 800.0]), found([100.0, 550.0, 250.0, 700.0])],
            // on the first bike, on the second one, and a spectator between them
            people: vec![found([650.0, 300.0, 850.0, 700.0]), found([120.0, 450.0, 220.0, 650.0]), found([350.0, 300.0, 450.0, 700.0])],
        };
        let r = riders(&scene, 1600.0, 1067.0);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].bike, [600.0, 500.0, 900.0, 800.0]);
        assert_eq!(r[0].area, [576.0, 276.0, 924.0, 824.0]);
        assert_eq!(r[1].area, [88.0, 438.0, 262.0, 712.0]);
    }

    #[test]
    fn a_bike_inside_another_area_is_not_searched_twice() {
        let scene = Scene { bikes: vec![found([100.0, 100.0, 500.0, 500.0]), found([110.0, 120.0, 480.0, 470.0]), found([200.0, 200.0, 260.0, 260.0])], people: vec![] };
        let r = riders(&scene, 1000.0, 1000.0);
        assert_eq!(r.len(), 2, "the double goes, the small bike in the background stays");
        assert!(riders(&Scene { bikes: vec![found([0.0, 0.0, 30.0, 30.0])], people: vec![] }, 1000.0, 1000.0).is_empty(), "too small to read");
    }

    #[test]
    fn a_large_person_without_a_bike_is_a_rider() {
        // Leaning towards the camera; and someone who stands, someone far away, an unsure one.
        let mut people = vec![found([300.0, 100.0, 700.0, 600.0]), found([800.0, 100.0, 950.0, 600.0]), found([20.0, 20.0, 80.0, 100.0]), found([720.0, 100.0, 1100.0, 600.0])];
        people[3].score = 0.35;
        let r = riders(&Scene { bikes: vec![], people: people.clone() }, 1200.0, 800.0);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].bike, r[0].bike_seen), ([300.0, 225.0, 700.0, 600.0], false));
        // Not when that person is on a bike, or small next to one.
        let r = riders(&Scene { bikes: vec![found([280.0, 300.0, 720.0, 700.0])], people: people.clone() }, 1200.0, 800.0);
        assert_eq!(r.iter().map(|r| r.bike_seen).collect::<Vec<_>>(), [true]);
        let r = riders(&Scene { bikes: vec![found([0.0, 0.0, 1200.0, 800.0])], people }, 1200.0, 800.0);
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn a_view_maps_back_to_the_photo() {
        let area = [100.0, 200.0, 420.0, 520.0];
        for tilt in [0.0f32, 20.0, -20.0] {
            let (w, h, m) = view(&area, 2.0, tilt);
            assert_eq!((w, h), (640, 640));
            let at = |x: f32, y: f32| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
            let c = at(319.5, 319.5);
            assert!((c.0 - 259.5).abs() < 0.2 && (c.1 - 359.5).abs() < 0.2, "the centre stays: {c:?}");
        }
        // Tilted by +20 degrees (counter-clockwise), what was right of the centre moves up.
        let (_, _, m) = view(&area, 2.0, 20.0);
        let right = (m[0] * 600.0 + m[1] * 320.0 + m[2], m[3] * 600.0 + m[4] * 320.0 + m[5]);
        assert!(right.1 > 360.0 + 20.0, "{right:?}");
    }

    #[test]
    fn growing_follows_the_text_direction() {
        let q: Quad = [[10.0, 10.0], [50.0, 10.0], [50.0, 30.0], [10.0, 30.0]];
        assert_eq!(grow(&q, 0.5, 0.1), [[0.0, 8.0], [60.0, 8.0], [60.0, 32.0], [0.0, 32.0]]);
    }

    #[test]
    fn number_like_text() {
        for t in ["18", "SO", "B8", "l1", "100%"] {
            assert!(looks_like_a_number(t), "{t}");
        }
        for t in ["", "KTM", "MONSTER", "国", "BOLD"] {
            assert!(!looks_like_a_number(t), "{t}");
        }
    }
}

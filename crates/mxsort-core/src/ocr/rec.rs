//! Text reader: a PP-OCR recognizer with CTC output, reduced to the Latin characters
//! (`bench/slim_models.py`).

use std::path::Path;

use anyhow::{bail, Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};

use super::geom::{side, Quad};
use super::imgops::to_nchw_bgr;
use super::pyramid::Pyramid;
use super::session::build_session;

/// Input height of the network.
const HEIGHT: u32 = 48;
/// A number is one to three digits, at most about 100 pixels wide at this height: half the
/// usual minimum width reads them just as well in half the time.
const MIN_WIDTH: u32 = 160;
const MAX_WIDTH: u32 = 640;

/// What the network made of one area.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Read {
    pub text: String,
    /// Average certainty of the characters, 0 when there are none.
    pub conf: f32,
    /// Certainty of the weakest character.
    pub low: f32,
}

pub struct Recognizer {
    session: Session,
    input: String,
    /// Index 0 is the CTC blank, the last one a space.
    characters: Vec<String>,
}

impl Recognizer {
    /// The character table is stored in the model itself.
    pub fn new(model: &Path, threads: usize) -> Result<Self> {
        let session = build_session(model, threads)?;
        let input = session.inputs().first().map(|o| o.name().to_string()).context("the text reader has no input")?;
        let table = session.metadata()?.custom("character").context("the text reader has no character table")?;
        Ok(Self { session, input, characters: character_table(&table) })
    }

    /// Read the text inside `quad` (in photo pixels).
    pub fn read(&mut self, photo: &Pyramid, quad: &Quad) -> Result<Read> {
        self.read_crop(&crop_for(photo, quad))
    }

    pub fn read_crop(&mut self, crop: &image::RgbImage) -> Result<Read> {
        let width = crop.width().max(MIN_WIDTH);
        let data = to_nchw_bgr(crop, [0.5; 3], [0.5; 3], width);
        let tensor = Tensor::from_array(([1usize, 3, HEIGHT as usize, width as usize], data))?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor])?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
        if shape.len() != 3 || shape[2] as usize != self.characters.len() {
            bail!("the text reader gives {shape:?} but its table has {} characters", self.characters.len());
        }
        Ok(decode(probs, &self.characters))
    }
}

/// The area as an upright strip of the height the reader wants.
pub fn crop_for(photo: &Pyramid, q: &Quad) -> image::RgbImage {
    let w = side(q[0], q[1]).max(side(q[2], q[3])).floor().max(1.0);
    let h = side(q[0], q[3]).max(side(q[1], q[2])).floor().max(1.0);
    let width = ((HEIGHT as f32 * w / h).ceil() as u32).clamp(1, MAX_WIDTH);
    photo.quad(q, width, HEIGHT)
}

/// Best character per step; blanks and repeats are dropped.
fn decode(probs: &[f32], characters: &[String]) -> Read {
    let mut read = Read { low: 1.0, ..Read::default() };
    let (mut kept, mut previous) = (0u32, usize::MAX);
    for row in probs.chunks_exact(characters.len()) {
        let (best, p) = argmax(row);
        if best != 0 && best != previous {
            read.text.push_str(&characters[best]);
            read.conf += p;
            read.low = read.low.min(p);
            kept += 1;
        }
        previous = best;
    }
    if kept == 0 {
        return Read::default();
    }
    // Rounded, because readings are kept on disk and must score the same later.
    let round = |v: f32| (v * 1e4).round() / 1e4;
    Read { text: read.text, conf: round(read.conf / kept as f32), low: round(read.low) }
}

/// Position and value of the maximum.
fn argmax(row: &[f32]) -> (usize, f32) {
    row.iter().copied().enumerate().fold((0, f32::MIN), |m, v| if v.1 > m.1 { v } else { m })
}

/// `[blank, one character per line ..., space]`
fn character_table(text: &str) -> Vec<String> {
    let mut table = vec![String::new()];
    let body = text.strip_suffix('\n').unwrap_or(text);
    table.extend(body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()));
    table.push(" ".to_string());
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(s: &[(usize, f32)], classes: usize) -> Vec<f32> {
        let mut v = vec![0f32; s.len() * classes];
        for (t, &(i, p)) in s.iter().enumerate() {
            v[t * classes + i] = p;
            if i != 0 {
                v[t * classes] = 1.0 - p;
            }
        }
        v
    }

    #[test]
    fn repeats_and_blanks_collapse() {
        let table = character_table("0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n");
        assert_eq!(table.len(), 12);
        // "1" "1" blank "1" "8" "8" blank
        let r = decode(&steps(&[(2, 0.9), (2, 0.8), (0, 1.0), (2, 0.7), (9, 0.6), (9, 0.95), (0, 1.0)], 12), &table);
        assert_eq!(r.text, "118");
        assert!((r.conf - (0.9 + 0.7 + 0.6) / 3.0).abs() < 1e-4 && (r.low - 0.6).abs() < 1e-4);
        assert_eq!(decode(&steps(&[(0, 1.0), (0, 1.0)], 12), &table), Read::default());
        assert_eq!(decode(&steps(&[(5, 1.0), (11, 1.0), (6, 1.0)], 12), &table).text, "4 5");
    }

    #[test]
    fn the_table_keeps_a_line_with_only_a_space() {
        assert_eq!(character_table("a\nb\n \n"), vec!["", "a", "b", " ", " "]);
        assert_eq!(character_table("a\r\nb"), vec!["", "a", "b", " "]);
    }
}

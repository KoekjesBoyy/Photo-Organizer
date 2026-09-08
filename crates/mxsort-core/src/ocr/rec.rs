//! CTC text recognizer — PP-OCR `*_rec` models (SVTR-LCNet, softmax output).
//!
//! Mirrors `rapidocr_onnxruntime` 1.4.4 `TextRecognizer.resize_norm_img` and
//! `CTCLabelDecode` for a batch of one crop. Any PP-OCR recognizer with a
//! `[N,3,48,W] -> [N,W/8,C]` interface works; the dictionary comes either from
//! a `.txt` file (one character per line) or from the model's own `character`
//! metadata entry.

use std::path::Path;

use anyhow::{bail, Context, Result};
use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};

use super::imgops::{resize_bilinear_cv, to_nchw_bgr};
use super::session::build_session;

/// Recognizer configuration (rapidocr `rec_img_shape: [3, 48, 320]`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecOptions {
    /// Input height the model was trained at.
    pub img_height: u32,
    /// Minimum padded input width (crops narrower than this are right-padded with zeros).
    pub min_width: u32,
    /// Hard cap on the input width (very wide crops are squeezed).
    pub max_width: u32,
    /// ONNX Runtime intra-op threads for this session.
    pub intra_threads: usize,
}

impl Default for RecOptions {
    fn default() -> Self {
        Self { img_height: 48, min_width: 320, max_width: 2000, intra_threads: 1 }
    }
}

/// Recognised text for one crop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecResult {
    pub text: String,
    /// Mean of the max softmax probabilities of the kept (non-blank, non-repeat) time steps.
    pub conf: f32,
}

/// A loaded CTC recognizer session plus its character table.
pub struct Recognizer {
    session: Session,
    input_name: String,
    /// `["blank", dict lines..., " "]` — index 0 is the CTC blank.
    characters: Vec<String>,
    opts: RecOptions,
}

impl Recognizer {
    /// Load a recognizer. When `dict_path` is `None` the dictionary is read from the
    /// model's `character` metadata (all RapidOCR-hub rec models carry it).
    pub fn new(model_path: impl AsRef<Path>, dict_path: Option<&Path>, opts: RecOptions) -> Result<Self> {
        let model_path = model_path.as_ref();
        let session = build_session(model_path, opts.intra_threads)?;
        let input_name =
            session.inputs().first().map(|o| o.name().to_string()).context("recognizer model has no inputs")?;

        let dict_lines: Vec<String> = match dict_path {
            Some(p) => read_dict_file(p)?,
            None => {
                let meta = session.metadata()?;
                let chars = meta.custom("character").with_context(|| {
                    format!("{} has no `character` metadata and no dict file was given", model_path.display())
                })?;
                split_dict_text(&chars)
            }
        };
        let characters = build_character_table(dict_lines);
        Ok(Self { session, input_name, characters, opts })
    }

    pub fn options(&self) -> &RecOptions {
        &self.opts
    }

    /// The full CTC character table (`blank` first, space last).
    pub fn characters(&self) -> &[String] {
        &self.characters
    }

    /// Recognise one text-line crop (already upright, as produced by `perspective_crop`).
    pub fn recognize(&mut self, crop: &RgbImage) -> Result<RecResult> {
        let (w, h) = crop.dimensions();
        if w == 0 || h == 0 {
            bail!("empty crop");
        }
        let img_h = self.opts.img_height;
        // rapidocr, batch of one: max_wh_ratio = max(320/48, w/h); img_width = int(48 * max_wh_ratio)
        let ratio = w as f64 / h as f64;
        let max_wh_ratio = (self.opts.min_width as f64 / img_h as f64).max(ratio);
        let mut img_w = (img_h as f64 * max_wh_ratio).trunc() as u32;
        img_w = img_w.clamp(8, self.opts.max_width);
        let resized_w = ((img_h as f64 * ratio).ceil() as u32).clamp(1, img_w);

        let resized = resize_bilinear_cv(crop, resized_w, img_h);
        let input = to_nchw_bgr(&resized, [0.5; 3], [0.5; 3], img_w);

        let tensor = Tensor::from_array(([1usize, 3, img_h as usize, img_w as usize], input))?;
        let outputs = self.session.run(ort::inputs![self.input_name.as_str() => tensor])?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        if dims.len() != 3 || dims[0] != 1 {
            bail!("unexpected recognizer output shape {:?}", dims);
        }
        let (steps, classes) = (dims[1] as usize, dims[2] as usize);
        if classes != self.characters.len() {
            bail!(
                "recognizer has {} classes but the dictionary yields {} (wrong dict file for this model?)",
                classes,
                self.characters.len()
            );
        }
        Ok(ctc_greedy_decode(probs, steps, classes, &self.characters))
    }
}

/// Greedy CTC decoding as in rapidocr's `CTCLabelDecode`: argmax per time step,
/// drop blanks (index 0) and repeats of the previous index, text = concatenated
/// characters, confidence = mean max-probability of the kept steps (0 if none).
pub fn ctc_greedy_decode(probs: &[f32], steps: usize, classes: usize, characters: &[String]) -> RecResult {
    debug_assert_eq!(probs.len(), steps * classes);
    let mut text = String::new();
    let mut conf_sum = 0f32;
    let mut kept = 0usize;
    let mut prev: Option<usize> = None;
    for t in 0..steps {
        let row = &probs[t * classes..(t + 1) * classes];
        let (idx, p) =
            row.iter().enumerate().fold((0usize, f32::MIN), |(bi, bp), (i, &v)| if v > bp { (i, v) } else { (bi, bp) });
        let keep = idx != 0 && prev != Some(idx);
        prev = Some(idx);
        if keep {
            if let Some(c) = characters.get(idx) {
                text.push_str(c);
            }
            conf_sum += p;
            kept += 1;
        }
    }
    let conf = if kept == 0 { 0.0 } else { conf_sum / kept as f32 };
    RecResult { text, conf }
}

/// Read a PP-OCR dictionary file: one entry per line (`\n` or `\r\n`), a final
/// line consisting of a single space is kept, a trailing newline does not add an entry.
pub fn read_dict_file(path: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading dictionary {}", path.display()))?;
    Ok(split_dict_text(&text))
}

fn split_dict_text(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// `["blank"] + lines + [" "]`.
pub fn build_character_table(lines: Vec<String>) -> Vec<String> {
    let mut table = Vec::with_capacity(lines.len() + 2);
    table.push("blank".to_string());
    table.extend(lines);
    table.push(" ".to_string());
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<String> {
        build_character_table("0123456789".chars().map(|c| c.to_string()).collect())
    }

    /// Build a probability matrix from (index, prob) per step; the remaining mass goes to blank.
    fn probs(steps: &[(usize, f32)], classes: usize) -> Vec<f32> {
        let mut v = vec![0f32; steps.len() * classes];
        for (t, &(i, p)) in steps.iter().enumerate() {
            v[t * classes + i] = p;
            if i != 0 {
                v[t * classes] = 1.0 - p;
            }
        }
        v
    }

    #[test]
    fn ctc_collapses_repeats_and_blanks() {
        let chars = table();
        let c = chars.len();
        // "1" "1" blank "1" "8" "8" blank  -> "118"
        let p = probs(&[(2, 0.9), (2, 0.8), (0, 0.99), (2, 0.7), (9, 0.6), (9, 0.95), (0, 1.0)], c);
        let r = ctc_greedy_decode(&p, 7, c, &chars);
        assert_eq!(r.text, "118");
        let expected = (0.9 + 0.7 + 0.6) / 3.0;
        assert!((r.conf - expected).abs() < 1e-6, "{}", r.conf);
    }

    #[test]
    fn ctc_all_blank_is_empty_with_zero_conf() {
        let chars = table();
        let c = chars.len();
        let p = probs(&[(0, 1.0), (0, 1.0)], c);
        let r = ctc_greedy_decode(&p, 2, c, &chars);
        assert_eq!(r.text, "");
        assert_eq!(r.conf, 0.0);
    }

    #[test]
    fn ctc_space_is_last_class() {
        let chars = table();
        let c = chars.len();
        let space = c - 1;
        let p = probs(&[(5, 1.0), (space, 1.0), (6, 1.0)], c);
        assert_eq!(ctc_greedy_decode(&p, 3, c, &chars).text, "4 5");
    }

    #[test]
    fn dict_parsing_keeps_trailing_space_line() {
        assert_eq!(split_dict_text("a\nb\n \n"), vec!["a", "b", " "]);
        assert_eq!(split_dict_text("a\r\nb"), vec!["a", "b"]);
        assert_eq!(build_character_table(vec!["x".into()]), vec!["blank", "x", " "]);
    }
}

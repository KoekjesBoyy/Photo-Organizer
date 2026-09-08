//! From OCR text hits to a number-plate decision.
//!
//! 1. Every hit's text is split into tokens; each token is normalised
//!    ([`normalize_token`]) into a rider number (`^[0-9]{1,3}[A-Z]?$`, letters only when
//!    `allow_letters`), optionally through a confusable-character mapping.
//! 2. Each token is scored `conf x size_factor x position_factor` (x0.85 when it came
//!    through the confusable mapping) and adjusted by the optional start list.
//! 3. Scores are summed per number (front + side plates add up, capped at 1.5).
//! 4. Decision: best >= threshold -> `Sorted`; further numbers >= `multi_threshold` with
//!    their own boxes -> `Multi`; otherwise `Unknown` (candidates are kept for review).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::ocr::{Quad, TextHit};
use crate::types::Candidate;

/// Factor for a token that only became a number through the confusable mapping.
pub const CONFUSABLE_FACTOR: f32 = 0.85;
/// Start-list factors: exact member, single-edit neighbour (adopted), not on the list.
pub const START_LIST_EXACT: f32 = 1.3;
pub const START_LIST_NEAR: f32 = 0.8;
pub const START_LIST_MISS: f32 = 0.2;
/// Cap for the per-number score sum.
pub const SCORE_CAP: f32 = 1.5;
/// Text height (fraction of the image height) that gives `size_factor = 1`.
pub const REFERENCE_TEXT_HEIGHT: f32 = 0.03;

/// The single place where the user's strictness (0..=100) becomes an acceptance
/// threshold: linear, 0.30 at 0 up to 0.90 at 100 (0.66 at the default 60).
/// HIGHER strictness = HIGHER threshold = more photos end up in the unknown folder.
/// Provisional; to be retuned from the benchmark.
pub fn threshold_for_strictness(strictness: u8) -> f32 {
    let s = strictness.min(100) as f32 / 100.0;
    (0.30 + 0.60 * s).clamp(0.30, 0.90)
}

/// Rider numbers entered by the user for one event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StartList {
    /// Normalised, sorted, unique.
    members: Vec<String>,
}

impl StartList {
    /// Parse free text: numbers separated by whitespace, commas, semicolons or newlines.
    /// Tokens must match `^[0-9]{1,3}[A-Za-z]?$`; they are uppercased and leading zeros
    /// are stripped. Anything else is ignored.
    pub fn parse(text: &str) -> Self {
        let tokens = text.split(|c: char| c.is_whitespace() || c == ',' || c == ';');
        Self::from_iter(tokens)
    }

    pub fn from_numbers<S: AsRef<str>>(numbers: &[S]) -> Self {
        Self::from_iter(numbers.iter().map(|s| s.as_ref()))
    }

    fn from_iter<'a>(tokens: impl Iterator<Item = &'a str>) -> Self {
        let mut members: Vec<String> = tokens.filter_map(|t| parse_number_token(t.trim())).collect();
        members.sort();
        members.dedup();
        Self { members }
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn members(&self) -> &[String] {
        &self.members
    }

    pub fn contains(&self, number: &str) -> bool {
        self.members.binary_search_by(|m| m.as_str().cmp(number)).is_ok()
    }

    /// The one member that is a single edit (substitution, insertion or deletion) away
    /// from `number`; `None` when there is no such member or more than one.
    pub fn unique_neighbor(&self, number: &str) -> Option<&str> {
        let mut found: Option<&str> = None;
        for m in &self.members {
            if is_single_edit(number, m) {
                if found.is_some() {
                    return None;
                }
                found = Some(m.as_str());
            }
        }
        found
    }
}

impl From<&[String]> for StartList {
    fn from(numbers: &[String]) -> Self {
        Self::from_numbers(numbers)
    }
}

impl From<&Vec<String>> for StartList {
    fn from(numbers: &Vec<String>) -> Self {
        Self::from_numbers(numbers)
    }
}

/// `^[0-9]{1,3}[A-Za-z]?$` -> uppercased, leading zeros stripped ("0" stays "0").
fn parse_number_token(t: &str) -> Option<String> {
    let t = t.trim();
    if t.is_empty() || t.len() > 4 {
        return None;
    }
    let up = t.to_ascii_uppercase();
    if !is_plate_pattern(&up) {
        return None;
    }
    Some(strip_leading_zeros(&up))
}

/// `^[0-9]{1,3}[A-Z]?$`
fn is_plate_pattern(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 4 {
        return false;
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return false;
    }
    match b.len() - digits {
        0 => true,
        1 => b[digits].is_ascii_uppercase(),
        _ => false,
    }
}

fn strip_leading_zeros(s: &str) -> String {
    let digits = s.bytes().take_while(|c| c.is_ascii_digit()).count();
    let (num, suffix) = s.split_at(digits);
    let trimmed = num.trim_start_matches('0');
    let num = if trimmed.is_empty() { "0" } else { trimmed };
    format!("{num}{suffix}")
}

/// Levenshtein distance exactly 1 (one substitution, insertion or deletion).
pub fn is_single_edit(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b {
        return false;
    }
    match a.len() as isize - b.len() as isize {
        0 => a.iter().zip(&b).filter(|(x, y)| x != y).count() == 1,
        1 | -1 => {
            let (short, long) = if a.len() < b.len() { (&a, &b) } else { (&b, &a) };
            // `long` with one character removed must equal `short`.
            let mut i = 0;
            while i < short.len() && short[i] == long[i] {
                i += 1;
            }
            short[i..] == long[i + 1..]
        }
        _ => false,
    }
}

/// Map characters the recognizer confuses with digits (`O`->`0`, `I`->`1`, ...).
fn confusable(c: char) -> Option<char> {
    Some(match c {
        'O' | 'Q' | 'D' => '0',
        'I' | 'L' | '|' => '1',
        'Z' => '2',
        'S' => '5',
        'B' => '8',
        'G' => '6',
        'T' => '7',
        d if d.is_ascii_digit() => d,
        _ => return None,
    })
}

/// Normalise one OCR token into a rider number.
///
/// Returns `(number, factor)`: factor 1.0 for a direct match of `^[0-9]{1,3}[A-Z]?$`
/// (letters only when `allow_letters`), [`CONFUSABLE_FACTOR`] when the token only became
/// a number through the confusable mapping; `None` when it is not a plausible number.
/// Punctuation is stripped, letters are uppercased, leading zeros are removed.
pub fn normalize_token(token: &str, allow_letters: bool) -> Option<(String, f32)> {
    normalize_token_opts(token, allow_letters, true)
}

/// [`normalize_token`] with the `digits_only_confusables` switch: when `false` (and
/// letters are allowed) a trailing letter survives the confusable mapping
/// (`I8B` -> `18B`); when `true` every letter is mapped (`I8B` -> `188`).
pub fn normalize_token_opts(token: &str, allow_letters: bool, digits_only_confusables: bool) -> Option<(String, f32)> {
    let cleaned: String =
        token.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '|').map(|c| c.to_ascii_uppercase()).collect();
    if cleaned.is_empty() || cleaned.len() > 4 {
        return None;
    }
    let has_letter = cleaned.chars().any(|c| !c.is_ascii_digit());
    if is_plate_pattern(&cleaned) && (!has_letter || allow_letters) {
        return Some((strip_leading_zeros(&cleaned), 1.0));
    }
    // A lone letter is far more often noise (a logo, "b", "I") than a misread digit.
    if cleaned.len() == 1 && has_letter {
        return None;
    }
    let (head, tail) = if !digits_only_confusables && allow_letters {
        match cleaned.chars().last() {
            Some(c) if c.is_ascii_alphabetic() => (&cleaned[..cleaned.len() - 1], &cleaned[cleaned.len() - 1..]),
            _ => (cleaned.as_str(), ""),
        }
    } else {
        (cleaned.as_str(), "")
    };
    let mapped: Option<String> = head.chars().map(confusable).collect();
    let mapped = mapped?;
    if mapped.is_empty() || mapped.len() > 3 || !mapped.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((strip_leading_zeros(&format!("{mapped}{tail}")), CONFUSABLE_FACTOR))
}

/// Split a recognised line into tokens: whitespace, `#` and `№` separate numbers.
pub fn split_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == '#' || c == '№').filter(|t| !t.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlateOptions {
    pub allow_letters: bool,
    /// Best candidate must reach this to sort the photo.
    pub threshold: f32,
    /// Further candidates (with their own boxes) must reach this to make the photo multi-rider.
    pub multi_threshold: f32,
    /// See [`normalize_token_opts`].
    pub digits_only_confusables: bool,
}

impl Default for PlateOptions {
    fn default() -> Self {
        Self::for_strictness(60, false)
    }
}

impl PlateOptions {
    /// Options for a strictness value: `threshold` from [`threshold_for_strictness`],
    /// `multi_threshold = threshold + 0.1`.
    pub fn for_strictness(strictness: u8, allow_letters: bool) -> Self {
        let threshold = threshold_for_strictness(strictness);
        Self { allow_letters, threshold, multi_threshold: threshold + 0.1, digits_only_confusables: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlateStatus {
    Sorted,
    Multi,
    Unknown,
}

/// Why a photo got its number(s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Ocr,
    Burst,
    Manual,
    Unknown,
}

/// One number with its aggregated evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoredCandidate {
    pub number: String,
    /// Aggregated score (sum over boxes, capped at [`SCORE_CAP`]).
    pub score: f32,
    /// Box of the strongest hit for this number.
    pub quad: Quad,
    /// Text of that hit as the recognizer produced it.
    pub source_text: String,
    /// Recognition confidence of that hit.
    pub conf: f32,
    /// Indices into the `hits` slice that contributed.
    pub hits: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlateAnalysis {
    /// All candidates, best first.
    pub candidates: Vec<ScoredCandidate>,
    /// The decided number(s): one for `Sorted`, several for `Multi`, none for `Unknown`.
    pub numbers: Vec<String>,
    /// Confidence in the decision, 0..=1.
    pub confidence: f32,
    pub status: PlateStatus,
    /// `Ocr` by default; burst propagation sets `Burst`.
    pub reason: Reason,
}

impl Default for PlateAnalysis {
    fn default() -> Self {
        Self::unknown()
    }
}

impl PlateAnalysis {
    pub fn unknown() -> Self {
        Self { candidates: Vec::new(), numbers: Vec::new(), confidence: 0.0, status: PlateStatus::Unknown, reason: Reason::Ocr }
    }

    pub fn top_score(&self) -> f32 {
        self.candidates.first().map(|c| c.score).unwrap_or(0.0)
    }

    /// The best `n` candidates as UI/manifest candidates (no crops).
    pub fn to_candidates(&self, n: usize) -> Vec<Candidate> {
        self.candidates.iter().take(n).map(|c| Candidate { number: c.number.clone(), score: c.score, crop: None }).collect()
    }
}

/// Text height of a box (its shorter side, so rotated boxes behave) and its centre.
fn box_geometry(q: &Quad) -> (f32, [f32; 2]) {
    let d = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let vertical = (d(q[0], q[3]) + d(q[1], q[2])) / 2.0;
    let horizontal = (d(q[0], q[1]) + d(q[3], q[2])) / 2.0;
    let cx = q.iter().map(|p| p[0]).sum::<f32>() / 4.0;
    let cy = q.iter().map(|p| p[1]).sum::<f32>() / 4.0;
    (vertical.min(horizontal), [cx, cy])
}

/// `clamp(height / img_h / 0.03, 0.2, 1.5)`: text that is 3 % of the image height counts fully.
pub fn size_factor(box_height: f32, img_h: u32) -> f32 {
    if img_h == 0 {
        return 1.0;
    }
    (box_height / img_h as f32 / REFERENCE_TEXT_HEIGHT).clamp(0.2, 1.5)
}

/// `1 - 0.5 * (distance from the image centre / half diagonal)`: 1 in the centre, 0.5 in a corner.
pub fn position_factor(center: [f32; 2], img_w: u32, img_h: u32) -> f32 {
    if img_w == 0 || img_h == 0 {
        return 1.0;
    }
    let (w, h) = (img_w as f32, img_h as f32);
    let half_diag = (w * w + h * h).sqrt() / 2.0;
    let dx = center[0] - w / 2.0;
    let dy = center[1] - h / 2.0;
    let dist = (dx * dx + dy * dy).sqrt();
    (1.0 - 0.5 * (dist / half_diag)).clamp(0.5, 1.0)
}

/// Apply the start list to a normalised number: exact member x1.3; single-edit
/// distance to a unique member -> that member x0.8; otherwise x0.2.
fn apply_start_list(number: String, list: Option<&StartList>) -> (String, f32) {
    match list {
        None => (number, 1.0),
        Some(l) if l.is_empty() => (number, 1.0),
        Some(l) => {
            if l.contains(&number) {
                (number, START_LIST_EXACT)
            } else if let Some(m) = l.unique_neighbor(&number) {
                (m.to_string(), START_LIST_NEAR)
            } else {
                (number, START_LIST_MISS)
            }
        }
    }
}

/// Score the hits of one photo and decide.
pub fn analyze(
    hits: &[TextHit],
    img_w: u32,
    img_h: u32,
    opts: &PlateOptions,
    start_list: Option<&StartList>,
) -> PlateAnalysis {
    struct Agg {
        sum: f32,
        best_score: f32,
        best_hit: usize,
        hits: Vec<usize>,
    }
    let mut agg: BTreeMap<String, Agg> = BTreeMap::new();

    for (i, hit) in hits.iter().enumerate() {
        let (height, center) = box_geometry(&hit.quad);
        let geom = size_factor(height, img_h) * position_factor(center, img_w, img_h);
        // The same number twice in one line counts once (best score).
        let mut in_hit: HashMap<String, f32> = HashMap::new();
        for tok in split_tokens(&hit.text) {
            let Some((number, factor)) = normalize_token_opts(tok, opts.allow_letters, opts.digits_only_confusables)
            else {
                continue;
            };
            let (number, list_factor) = apply_start_list(number, start_list);
            let score = hit.conf * factor * geom * list_factor;
            in_hit.entry(number).and_modify(|s| *s = s.max(score)).or_insert(score);
        }
        for (number, score) in in_hit {
            let a = agg.entry(number).or_insert(Agg { sum: 0.0, best_score: -1.0, best_hit: i, hits: Vec::new() });
            a.sum += score;
            a.hits.push(i);
            if score > a.best_score {
                a.best_score = score;
                a.best_hit = i;
            }
        }
    }

    let mut candidates: Vec<ScoredCandidate> = agg
        .into_iter()
        .map(|(number, a)| ScoredCandidate {
            number,
            score: a.sum.min(SCORE_CAP),
            quad: hits[a.best_hit].quad,
            source_text: hits[a.best_hit].text.clone(),
            conf: hits[a.best_hit].conf,
            hits: a.hits,
        })
        .collect();
    candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.number.cmp(&b.number)));

    let mut analysis = PlateAnalysis { candidates, numbers: Vec::new(), confidence: 0.0, status: PlateStatus::Unknown, reason: Reason::Ocr };
    let Some(best) = analysis.candidates.first() else {
        return analysis;
    };
    if best.score < opts.threshold {
        return analysis;
    }
    let best_hits = best.hits.clone();
    let mut numbers = vec![best.number.clone()];
    let mut confidence = best.score;
    for c in analysis.candidates.iter().skip(1) {
        if c.score < opts.multi_threshold {
            break;
        }
        let separate_box = c.hits.iter().all(|h| !best_hits.contains(h));
        if separate_box {
            numbers.push(c.number.clone());
            confidence = confidence.min(c.score);
        }
    }
    analysis.status = if numbers.len() > 1 { PlateStatus::Multi } else { PlateStatus::Sorted };
    analysis.numbers = numbers;
    analysis.confidence = confidence.min(1.0);
    analysis
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(text: &str, conf: f32, x: f32, y: f32, w: f32, h: f32) -> TextHit {
        TextHit { text: text.into(), conf, quad: [[x, y], [x + w, y], [x + w, y + h], [x, y + h]], det_score: 0.9 }
    }

    #[test]
    fn strictness_mapping() {
        assert!((threshold_for_strictness(0) - 0.30).abs() < 1e-6);
        assert!((threshold_for_strictness(60) - 0.66).abs() < 1e-6);
        assert!((threshold_for_strictness(100) - 0.90).abs() < 1e-6);
        assert!(threshold_for_strictness(200) <= 0.90);
        assert!(threshold_for_strictness(80) > threshold_for_strictness(40));
    }

    #[test]
    fn token_normalisation() {
        assert_eq!(normalize_token("18", false), Some(("18".into(), 1.0)));
        assert_eq!(normalize_token("#018", false), Some(("18".into(), 1.0)));
        assert_eq!(normalize_token("0", false), Some(("0".into(), 1.0)));
        assert_eq!(normalize_token("000", false), Some(("0".into(), 1.0)));
        assert_eq!(normalize_token("18.", false), Some(("18".into(), 1.0)));
        assert_eq!(normalize_token("1234", false), None);
        assert_eq!(normalize_token("", false), None);
        assert_eq!(normalize_token("TOYOTA", false), None);
        // letters
        assert_eq!(normalize_token("18a", true), Some(("18A".into(), 1.0)));
        assert_eq!(normalize_token("18B", false), Some(("188".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token("1B", false), Some(("18".into(), CONFUSABLE_FACTOR)));
        // confusables
        assert_eq!(normalize_token("I8", false), Some(("18".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token("O7", false), Some(("7".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token("4S", false), Some(("45".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token("SEA", false), None);
        assert_eq!(normalize_token("b", false), None, "lone letters are noise");
        assert_eq!(normalize_token("TB", false), Some(("78".into(), CONFUSABLE_FACTOR)));
        // digits_only_confusables = false keeps a trailing letter
        assert_eq!(normalize_token_opts("I8B", true, false), Some(("18B".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token_opts("I8B", true, true), Some(("188".into(), CONFUSABLE_FACTOR)));
    }

    #[test]
    fn start_list_parsing_and_edits() {
        let l = StartList::parse("18, 42;7\n007 18a  abc 1234 0");
        assert_eq!(l.members(), &["0", "18", "18A", "42", "7"]);
        assert!(l.contains("18"));
        assert!(!l.contains("19"));
        let l2 = StartList::from(&["18".to_string(), "42".to_string()][..]);
        assert_eq!(l2.len(), 2);
        assert!(is_single_edit("18", "19"));
        assert!(is_single_edit("18", "1"));
        assert!(is_single_edit("18", "118"));
        assert!(!is_single_edit("18", "18"));
        assert!(!is_single_edit("18", "81"));
        assert!(!is_single_edit("1", "123"));
        assert_eq!(l2.unique_neighbor("19"), Some("18"));
        assert_eq!(l2.unique_neighbor("4"), Some("42"));
        let l3 = StartList::parse("18 19");
        assert_eq!(l3.unique_neighbor("1"), None, "ambiguous");
        assert_eq!(l3.unique_neighbor("18"), Some("19"), "exact matches are handled before this");
    }

    #[test]
    fn size_and_position_factors() {
        assert!((size_factor(30.0, 1000) - 1.0).abs() < 1e-6);
        assert!((size_factor(3.0, 1000) - 0.2).abs() < 1e-6);
        assert!((size_factor(300.0, 1000) - 1.5).abs() < 1e-6);
        assert!((position_factor([500.0, 500.0], 1000, 1000) - 1.0).abs() < 1e-6);
        assert!((position_factor([0.0, 0.0], 1000, 1000) - 0.5).abs() < 1e-6);
        assert!((position_factor([1000.0, 0.0], 1000, 1000) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn analyze_sorts_a_clear_plate() {
        let opts = PlateOptions::for_strictness(60, false);
        // 60px tall box in a 1000px image at the centre: size 1.5 (capped), position 1.
        let hits = vec![hit("18", 0.95, 470.0, 470.0, 60.0, 60.0), hit("TOYOTA", 0.99, 0.0, 0.0, 300.0, 40.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.numbers, vec!["18"]);
        assert_eq!(a.candidates.len(), 1);
        assert!((a.candidates[0].score - 0.95 * 1.5).abs() < 1e-5);
        assert!((a.confidence - 1.0).abs() < 1e-6, "confidence is capped at 1");
    }

    #[test]
    fn analyze_small_corner_text_is_unknown_but_kept() {
        let opts = PlateOptions::for_strictness(60, false);
        // 8px text in a corner: size 0.27, position ~0.5 -> ~0.12
        let hits = vec![hit("47", 0.9, 0.0, 0.0, 16.0, 8.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown);
        assert!(a.numbers.is_empty());
        assert_eq!(a.candidates[0].number, "47");
        assert!(a.candidates[0].score < 0.2);
    }

    #[test]
    fn analyze_aggregates_front_and_side_plates() {
        let opts = PlateOptions { threshold: 0.9, ..PlateOptions::for_strictness(60, false) };
        // Two boxes each 20px tall (size 0.67), conf 0.8, centre -> 0.53 each, sum 1.07 > 0.9.
        let hits = vec![hit("18", 0.8, 480.0, 490.0, 40.0, 20.0), hit("18", 0.8, 520.0, 490.0, 40.0, 20.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.candidates[0].hits.len(), 2);
        // The cap: five boxes do not exceed 1.5.
        let many: Vec<TextHit> = (0..5).map(|i| hit("18", 0.9, 400.0 + i as f32 * 20.0, 480.0, 60.0, 60.0)).collect();
        let a = analyze(&many, 1000, 1000, &opts, None);
        assert!((a.candidates[0].score - SCORE_CAP).abs() < 1e-6);
    }

    #[test]
    fn analyze_confusables_and_start_list() {
        let opts = PlateOptions::for_strictness(60, false);
        let list = StartList::parse("18 42");
        // "I8" -> 18 via confusables (x0.85), exact member (x1.3)
        let hits = vec![hit("I8", 0.9, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.numbers, vec!["18"]);
        assert!((a.candidates[0].score - 0.9 * 0.85 * 1.5 * 1.3).abs() < 1e-5);
        // "19" is one edit from the unique member 18 -> adopted with x0.8
        let hits = vec![hit("19", 0.9, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.numbers, vec!["18"]);
        assert!((a.candidates[0].score - 0.9 * 1.5 * 0.8).abs() < 1e-5);
        // "77" is nowhere near -> x0.2 -> unknown
        let hits = vec![hit("77", 0.9, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.status, PlateStatus::Unknown);
        assert_eq!(a.candidates[0].number, "77");
        // an empty start list is ignored
        let hits = vec![hit("77", 0.9, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&StartList::default()));
        assert_eq!(a.status, PlateStatus::Sorted);
    }

    #[test]
    fn analyze_multi_rider_needs_separate_boxes() {
        let opts = PlateOptions::for_strictness(60, false);
        let hits = vec![hit("18", 0.95, 300.0, 470.0, 60.0, 60.0), hit("42", 0.9, 600.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Multi);
        assert_eq!(a.numbers, vec!["18", "42"]);
        // Both numbers in ONE box: not multi.
        let hits = vec![hit("18 42", 0.95, 300.0, 470.0, 200.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.numbers, vec!["18"]);
        assert_eq!(a.candidates.len(), 2);
        // Second number below multi_threshold: sorted with one number.
        let hits = vec![hit("18", 0.95, 300.0, 470.0, 60.0, 60.0), hit("42", 0.9, 0.0, 0.0, 12.0, 12.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
    }

    #[test]
    fn analyze_no_hits() {
        let a = analyze(&[], 100, 100, &PlateOptions::default(), None);
        assert_eq!(a.status, PlateStatus::Unknown);
        assert!(a.candidates.is_empty());
        assert_eq!(a.top_score(), 0.0);
    }
}

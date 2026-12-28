//! Which number(s) a photo gets.
//!
//! [`crate::score`] says how likely every number in the photo is. Each number that reaches
//! the threshold gets the photo, wherever its rider is in the picture; when none does, the
//! photo goes to the unknown folder with the best guesses as suggestions.

use serde::{Deserialize, Serialize};

use crate::ocr::{Quad, Reading};
use crate::score::{self, Rules};
use crate::types::Candidate;

/// Factor for a token that only became a number through the confusable mapping.
pub const CONFUSABLE_FACTOR: f32 = 0.85;
/// Guesses kept per photo.
pub const MAX_CANDIDATES: usize = 5;
/// Less likely guesses are not worth showing: nine out of ten are wrong.
const MIN_CANDIDATE: f32 = 0.1;

/// The probability a number needs for its folder, from the strictness setting (0..=100).
/// Higher = fewer wrong folders and more unknown photos. The values come from the labelled
/// web photos, see `bench/RESULTS.md`.
pub fn threshold_for_strictness(strictness: u8) -> f32 {
    const POINTS: [(f32, f32); 3] = [(0.0, 0.75), (60.0, 0.93), (100.0, 0.97)];
    let s = strictness.min(100) as f32;
    let (a, b) = if s <= POINTS[1].0 { (POINTS[0], POINTS[1]) } else { (POINTS[1], POINTS[2]) };
    a.1 + (b.1 - a.1) * (s - a.0) / (b.0 - a.0)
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

    /// How full the list is: which part of all numbers with as many digits as `number` is on
    /// it. That is how often a badly read number is on the list by chance.
    pub fn share(&self, number: &str) -> f32 {
        let digits = |n: &str| n.bytes().filter(u8::is_ascii_digit).count().clamp(1, 3);
        let all = [9.0, 90.0, 900.0][digits(number) - 1];
        let listed = self.members.iter().filter(|m| digits(m) == digits(number)).count() as f32;
        ((listed + 1.0) / (all + 2.0)).min(1.0)
    }

    /// The one member that is a single edit (substitution, insertion or deletion) away
    /// from `number`; `None` when there is no such member or more than one. One digit in the
    /// place of another says nothing when there are no other digits.
    pub fn unique_neighbor(&self, number: &str) -> Option<&str> {
        let mut found: Option<&str> = None;
        for m in &self.members {
            if is_single_edit(number, m) && number.len().max(m.len()) > 1 {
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

/// One token as a rider number.
///
/// Returns the number and how literally it was read: 1 for a direct match of
/// `^[0-9]{1,3}[A-Z]?$` (letters only when `allow_letters`), [`CONFUSABLE_FACTOR`] when
/// letters had to be taken for digits (`I8` -> `18`). At least one real digit is needed: a
/// token of letters only (`OTO`, `DID`, `OIL`) is a word. Leading zeros are dropped.
pub fn normalize_token(token: &str, allow_letters: bool) -> Option<(String, f32)> {
    if punctuation_bound(token) {
        return None;
    }
    let cleaned: String =
        token.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '|').map(|c| c.to_ascii_uppercase()).collect();
    if cleaned.is_empty() || cleaned.len() > 4 || !cleaned.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let has_letter = cleaned.chars().any(|c| !c.is_ascii_digit());
    if is_plate_pattern(&cleaned) && (!has_letter || allow_letters) {
        return Some((strip_leading_zeros(&cleaned), 1.0));
    }
    let mapped: String = cleaned.chars().map(confusable).collect::<Option<String>>()?;
    if mapped.len() > 3 {
        return None;
    }
    Some((strip_leading_zeros(&mapped), CONFUSABLE_FACTOR))
}

/// Digit groups glued to punctuation are prices, times, phone numbers, dates or
/// fractions (`$2.00`, `6:00`, `(309)`, `452-9380`, `12,5`, `1/2`), never plates.
fn punctuation_bound(token: &str) -> bool {
    if token.chars().any(|c| matches!(c, ':' | '$' | '€' | '£' | '%' | '(' | ')')) {
        return true;
    }
    let chars: Vec<char> = token.chars().collect();
    (1..chars.len().saturating_sub(1)).any(|i| {
        matches!(chars[i], '.' | ',' | '-' | '/') && chars[i - 1].is_ascii_alphanumeric() && chars[i + 1].is_ascii_alphanumeric()
    })
}

/// Split a recognised line into tokens: whitespace, `#` and `№` separate numbers.
pub fn split_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == '#' || c == '№').filter(|t| !t.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlateOptions {
    /// Accept a letter after the number (18A).
    pub allow_letters: bool,
    /// Probability from which a number gets the photo.
    pub threshold: f32,
}

impl Default for PlateOptions {
    fn default() -> Self {
        Self::for_strictness(60, false)
    }
}

impl PlateOptions {
    pub fn for_strictness(strictness: u8, allow_letters: bool) -> Self {
        Self { allow_letters, threshold: threshold_for_strictness(strictness) }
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

/// A number the photo might belong to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoredCandidate {
    pub number: String,
    /// Probability, 0..=1.
    pub score: f32,
    /// Where it was read, in photo pixels.
    pub quad: Quad,
    /// The text as it was read, and how clear it was.
    pub source_text: String,
    pub conf: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlateAnalysis {
    /// Most likely first.
    pub candidates: Vec<ScoredCandidate>,
    /// The number(s) that get the photo: one for `Sorted`, several for `Multi`, none for `Unknown`.
    pub numbers: Vec<String>,
    /// Probability of the least certain of those numbers.
    pub confidence: f32,
    pub status: PlateStatus,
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

    /// Give the photo every candidate that reaches `threshold`.
    pub fn decide(&mut self, threshold: f32) {
        self.candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        let good: Vec<&ScoredCandidate> = self.candidates.iter().filter(|c| c.score >= threshold).collect();
        self.confidence = good.iter().map(|c| c.score).reduce(f32::min).unwrap_or(0.0);
        self.numbers = good.iter().map(|c| c.number.clone()).collect();
        self.status = status_for(self.numbers.len());
    }

    /// Give the photo `numbers` for a reason of its own (a burst, a person).
    pub fn set(&mut self, numbers: Vec<String>, confidence: f32, reason: Reason) {
        self.status = status_for(numbers.len());
        self.numbers = numbers;
        self.confidence = confidence;
        self.reason = reason;
    }

    /// The candidates as they are kept and shown. `w` and `h` are the photo size: the place
    /// of the number is given as a share of it.
    pub fn to_candidates(&self, w: u32, h: u32) -> Vec<Candidate> {
        let share = |v: f32, of: u32| (v / of.max(1) as f32).clamp(0.0, 1.0);
        self.candidates
            .iter()
            .map(|c| {
                let xs = c.quad.map(|p| share(p[0], w));
                let ys = c.quad.map(|p| share(p[1], h));
                let (x0, x1) = (xs.iter().copied().fold(1.0, f32::min), xs.iter().copied().fold(0.0, f32::max));
                let (y0, y1) = (ys.iter().copied().fold(1.0, f32::min), ys.iter().copied().fold(0.0, f32::max));
                Candidate { number: c.number.clone(), score: c.score, area: Some([x0, y0, x1 - x0, y1 - y0]) }
            })
            .collect()
    }
}

fn status_for(numbers: usize) -> PlateStatus {
    match numbers {
        0 => PlateStatus::Unknown,
        1 => PlateStatus::Sorted,
        _ => PlateStatus::Multi,
    }
}

/// Decide for one photo. Every number that gets the photo is a candidate, and so is every
/// number that would have had it when it was on the start list.
pub fn analyze(reading: &Reading, opts: &PlateOptions, start_list: Option<&StartList>) -> PlateAnalysis {
    let rules = Rules { letters: opts.allow_letters, list: start_list };
    let matters = |s: &score::Scored| s.p >= opts.threshold || (start_list.is_some_and(|l| !l.contains(&s.number)) && s.p >= score::unlisted(opts.threshold));
    let candidates = score::numbers(reading, &rules)
        .into_iter()
        .filter(|s| s.p >= MIN_CANDIDATE.min(opts.threshold))
        .enumerate()
        .filter(|(i, s)| *i < MAX_CANDIDATES || matters(s))
        .map(|(_, s)| ScoredCandidate { number: s.number, score: s.p, quad: s.quad, source_text: s.text, conf: s.conf })
        .collect();
    let mut a = PlateAnalysis { candidates, ..PlateAnalysis::unknown() };
    a.decide(opts.threshold);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strictness_mapping() {
        assert!((threshold_for_strictness(0) - 0.75).abs() < 1e-6);
        assert!((threshold_for_strictness(60) - 0.93).abs() < 1e-6);
        assert!((threshold_for_strictness(100) - 0.97).abs() < 1e-6);
        assert!((threshold_for_strictness(200) - 0.97).abs() < 1e-6);
        assert!((1..=100u8).all(|s| threshold_for_strictness(s) > threshold_for_strictness(s - 1)));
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
        // all-letter tokens are words (sponsor fragments), never plates
        assert_eq!(normalize_token("TB", false), None);
        assert_eq!(normalize_token("OTO", false), None, "MOTO fragment");
        assert_eq!(normalize_token("DID", false), None, "chain brand");
        assert_eq!(normalize_token("SL", false), None);
        assert_eq!(normalize_token("OIL", false), None);
        assert_eq!(normalize_token("GO", false), None);
        assert_eq!(normalize_token("I8", false), Some(("18".into(), CONFUSABLE_FACTOR)), "one real digit is enough");
        // digit groups bound to punctuation are prices, times, phone numbers, dates
        assert_eq!(normalize_token("$2.00", false), None);
        assert_eq!(normalize_token("6:00", false), None);
        assert_eq!(normalize_token("(309)", false), None);
        assert_eq!(normalize_token("(309", false), None);
        assert_eq!(normalize_token("452-9380", false), None);
        assert_eq!(normalize_token("12,5", false), None);
        assert_eq!(normalize_token("1/2", false), None);
        assert_eq!(normalize_token("50%", false), None);
        assert_eq!(normalize_token("12,", false), Some(("12".into(), 1.0)), "trailing punctuation is fine");
        assert_eq!(normalize_token("-18-", false), Some(("18".into(), 1.0)));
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
        let odd = StartList::parse(&(10..100).step_by(2).map(|n| n.to_string()).collect::<Vec<_>>().join(" "));
        assert!((0.48..0.52).contains(&odd.share("37")) && odd.share("137") < 0.01, "half of the numbers with two digits, none with three");
        assert_eq!(StartList::parse("33 34 6").unique_neighbor("1"), None, "1 is not a badly read 6");
        let l3 = StartList::parse("18 19");
        assert_eq!(l3.unique_neighbor("1"), None, "ambiguous");
        assert_eq!(l3.unique_neighbor("18"), Some("19"), "exact matches are handled before this");
    }

    fn candidate(number: &str, score: f32) -> ScoredCandidate {
        ScoredCandidate { number: number.into(), score, quad: [[10.0, 20.0], [30.0, 20.0], [30.0, 40.0], [10.0, 40.0]], source_text: number.into(), conf: score }
    }

    #[test]
    fn every_rider_that_is_certain_enough_gets_the_photo() {
        let mut a = PlateAnalysis { candidates: vec![candidate("12", 0.4), candidate("67", 0.93), candidate("68", 0.97)], ..PlateAnalysis::unknown() };
        a.decide(0.9);
        assert_eq!((a.status, a.numbers.clone(), a.confidence), (PlateStatus::Multi, vec!["68".to_string(), "67".to_string()], 0.93));
        a.decide(0.95);
        assert_eq!((a.status, a.numbers.clone()), (PlateStatus::Sorted, vec!["68".to_string()]));
        a.decide(0.99);
        assert_eq!((a.status, a.numbers.len(), a.confidence), (PlateStatus::Unknown, 0, 0.0));
        assert_eq!(a.candidates.len(), 3, "the guesses stay for the review");
    }

    #[test]
    fn candidates_carry_their_place_as_a_share_of_the_photo() {
        let a = PlateAnalysis { candidates: vec![candidate("67", 0.5), candidate("68", 0.4)], ..PlateAnalysis::unknown() };
        let c = a.to_candidates(100, 200);
        assert_eq!(c.len(), 2);
        for (got, want) in c[0].area.unwrap().iter().zip([0.1, 0.1, 0.2, 0.1]) {
            assert!((got - want).abs() < 1e-6);
        }
    }
}

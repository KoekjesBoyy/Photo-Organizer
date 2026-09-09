//! From OCR text hits to a number-plate decision.
//!
//! 1. Every hit's text is split into tokens; each token is normalised
//!    ([`normalize_token`]) into a rider number (`^[0-9]{1,3}[A-Z]?$`, letters only when
//!    `allow_letters`), optionally through a confusable-character mapping.
//! 2. Each token is scored `conf x confidence_factor x size_factor x position_factor`
//!    (x0.85 when it came through the confusable mapping, x0.5 in a line of three or more
//!    tokens) and adjusted by the optional start list. Text taller than 14 % of the image
//!    (banners, pit boards) is ignored.
//! 3. Scores are summed per number (front + side plates add up, capped at 1.5); a
//!    single-digit number seen in one box only is scaled by 0.4.
//! 4. Decision: best >= threshold -> `Sorted`; further numbers >= `multi_threshold` with
//!    their own boxes -> `Multi` (a partial read of the best number is not a second rider;
//!    when the best number is itself the partial one the photo stays `Unknown`);
//!    otherwise `Unknown` (candidates are kept for review).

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
/// A direct (non-confusable) read with at least this recognition confidence is trusted
/// as read: the start list does not rewrite it into a neighbouring member (an off-list
/// number then gets the miss factor and goes to review instead of a wrong folder).
pub const START_LIST_ADOPT_MAX_CONF: f32 = 0.9;
/// Cap for the per-number score sum.
pub const SCORE_CAP: f32 = 1.5;
/// Text height (fraction of the image height) that gives `size_factor = 1`.
pub const REFERENCE_TEXT_HEIGHT: f32 = 0.03;
/// A recognised line with this many tokens or more (a phone number, a date, a sponsor
/// banner, "MX2 250 SX-F") is not a number plate: its tokens are scored with
/// [`LONG_LINE_FACTOR`].
pub const LONG_LINE_TOKENS: usize = 3;
pub const LONG_LINE_FACTOR: f32 = 0.5;
/// A box this much taller than wide holding two or more characters is rotated text: its
/// text height is the horizontal side (the recognizer rotates such crops by 90 degrees).
pub const ROTATED_BOX_ASPECT: f32 = 1.5;
/// Recognition-confidence bands, measured on the labelled set (`bench/RESULTS.md`,
/// round 2): the top candidate of a photo was wrong two times out of three when its read
/// had conf < 0.8, about one in four between 0.8 and 0.9, and about one in five above.
/// A read below [`LOW_CONF`] is scaled by [`LOW_CONF_FACTOR`], one below [`MID_CONF`] by
/// [`MID_CONF_FACTOR`], so such reads go to review instead of a folder.
pub const LOW_CONF: f32 = 0.8;
pub const LOW_CONF_FACTOR: f32 = 0.4;
pub const MID_CONF: f32 = 0.9;
pub const MID_CONF_FACTOR: f32 = 0.7;
/// Text taller than this fraction of the image height is a banner, a pit board or a track
/// sign, never a number plate (every such read in the labelled set was wrong): ignored.
pub const MAX_TEXT_HEIGHT: f32 = 0.14;
/// A single-digit number seen in only one box is scaled by this. Lone digits come from
/// track markers, sponsor logos and cut-off plates three times out of four; a real
/// single-digit rider is normally seen on two plates or has to be read very big and clear.
pub const SINGLE_DIGIT_FACTOR: f32 = 0.4;
/// A box closer than this fraction of the image width or height to the frame border may
/// have a digit cut off by the frame ("36" for a 136 half out of the picture): x0.5.
pub const EDGE_MARGIN: f32 = 0.02;
pub const EDGE_FACTOR: f32 = 0.5;
/// This many numeric hits stacked in one column (same left edge, same text height) are a
/// scoreboard, a timing tower or a map legend, never plates: ignored.
pub const COLUMN_MIN_HITS: usize = 3;
/// A candidate with at least this score that *contains* the best number ("348" next to
/// a best "34") contradicts it: the photo goes to review. A fixed value, like
/// [`crate::burst::BURST_CONTRADICTION_SCORE`]: it must not grow with the strictness
/// threshold, or a *higher* strictness would let the partial read through.
pub const CONFLICT_MIN_SCORE: f32 = 0.33;
/// Banner-height text and stacked number columns are scored with this factor instead of
/// being dropped, so the number still shows up as a review suggestion but can never sort.
pub const DEMOTED_FACTOR: f32 = 0.05;

/// Scale for a hit's recognition confidence: 1 from [`MID_CONF`] up, [`MID_CONF_FACTOR`]
/// from [`LOW_CONF`] up, [`LOW_CONF_FACTOR`] below.
pub fn confidence_factor(conf: f32) -> f32 {
    if conf < LOW_CONF {
        LOW_CONF_FACTOR
    } else if conf < MID_CONF {
        MID_CONF_FACTOR
    } else {
        1.0
    }
}

/// [`EDGE_FACTOR`] for a box that comes within [`EDGE_MARGIN`] of the frame border, else 1.
pub fn edge_factor(q: &Quad, img_w: u32, img_h: u32) -> f32 {
    if img_w == 0 || img_h == 0 {
        return 1.0;
    }
    let (w, h) = (img_w as f32, img_h as f32);
    let (mx, my) = (EDGE_MARGIN * w, EDGE_MARGIN * h);
    if q.iter().any(|p| p[0] < mx || p[1] < my || p[0] > w - mx || p[1] > h - my) {
        EDGE_FACTOR
    } else {
        1.0
    }
}

/// Which hits sit in a column of at least [`COLUMN_MIN_HITS`] numeric hits: left edges
/// within half a text height, text heights within 25 %, tops at least half a text height
/// apart (stacked, not side by side) and within four text heights. Front board and side
/// plate never line up like that; scoreboards and legends do.
fn stacked_numeric_hits(hits: &[TextHit]) -> Vec<bool> {
    let geo: Vec<Option<(f32, f32, f32)>> = hits
        .iter()
        .map(|h| {
            if !h.text.chars().any(|c| c.is_ascii_digit()) {
                return None;
            }
            let chars = h.text.chars().filter(|c| c.is_ascii_alphanumeric()).count().max(1);
            let left = h.quad.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
            let top = h.quad.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            Some((left, top, text_height(&h.quad, chars)))
        })
        .collect();
    let mut stacked = vec![false; hits.len()];
    for i in 0..hits.len() {
        let Some((l, t, h)) = geo[i] else { continue };
        let column: Vec<usize> = (0..hits.len())
            .filter(|&j| {
                j == i
                    || geo[j].is_some_and(|(l2, t2, h2)| {
                        let dt = (t - t2).abs();
                        (l - l2).abs() <= 0.5 * h && (h - h2).abs() <= 0.25 * h && dt >= 0.5 * h && dt <= 4.0 * h
                    })
            })
            .collect();
        if column.len() >= COLUMN_MIN_HITS {
            for j in column {
                stacked[j] = true;
            }
        }
    }
    stacked
}

/// The single place where the user's strictness (0..=100) becomes an acceptance
/// threshold. Piecewise linear, tuned on the labelled set (`bench/RESULTS.md`, round 2):
/// 0.50 at 0, 0.66 at the default 60 (the most correct reads with at most ~3 % of all
/// photos in a wrong folder), 1.12 at 100 (at most ~1 % wrong). HIGHER strictness =
/// HIGHER threshold = more photos end up in the unknown folder.
pub fn threshold_for_strictness(strictness: u8) -> f32 {
    const AT_0: f32 = 0.50;
    const AT_60: f32 = 0.66;
    const AT_100: f32 = 1.12;
    let s = strictness.min(100) as f32 / 100.0;
    if s <= 0.6 {
        AT_0 + (AT_60 - AT_0) * (s / 0.6)
    } else {
        AT_60 + (AT_100 - AT_60) * ((s - 0.6) / 0.4)
    }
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

/// [`normalize_token`] with the `digits_only_confusables` switch: when `false` (and
/// letters are allowed) a trailing letter survives the confusable mapping
/// (`I8B` -> `18B`); when `true` every letter is mapped (`I8B` -> `188`).
///
/// The confusable path needs at least one genuine digit: a token made of letters only
/// (`OTO`, `DID`, `SL`, `TO`, `GO`, `OIL`) is a word, not a misread plate.
pub fn normalize_token_opts(token: &str, allow_letters: bool, digits_only_confusables: bool) -> Option<(String, f32)> {
    if punctuation_bound(token) {
        return None;
    }
    let cleaned: String =
        token.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '|').map(|c| c.to_ascii_uppercase()).collect();
    if cleaned.is_empty() || cleaned.len() > 4 {
        return None;
    }
    let has_letter = cleaned.chars().any(|c| !c.is_ascii_digit());
    if is_plate_pattern(&cleaned) && (!has_letter || allow_letters) {
        return Some((strip_leading_zeros(&cleaned), 1.0));
    }
    // A lone letter is far more often noise (a logo, "b", "I") than a misread digit,
    // and so is a token without a single real digit.
    if !cleaned.chars().any(|c| c.is_ascii_digit()) {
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
    /// Aggregated score (sum over boxes, capped at [`SCORE_CAP`]), after every guard.
    pub score: f32,
    /// The same sum *before* the plate-likelihood guards (confidence bands, frame edge,
    /// lone digit, banner/column demotion): `conf x size x position x line x start list`.
    /// Burst smoothing compares this against [`crate::burst::BURST_CONTRADICTION_SCORE`],
    /// so a demoted but clearly read other number still contradicts an inherited one.
    pub raw_score: f32,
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

/// Text height of a box and its centre. The height is the vertical side (top-left to
/// bottom-left): a single digit's box is taller than wide, and taking the shorter side
/// would underrate riders 1-9 by ~40 %. Only a box with two or more characters that is
/// [`ROTATED_BOX_ASPECT`] times taller than wide is rotated text, whose text height is
/// the horizontal side.
pub fn text_height(q: &Quad, chars: usize) -> f32 {
    let d = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let vertical = (d(q[0], q[3]) + d(q[1], q[2])) / 2.0;
    let horizontal = (d(q[0], q[1]) + d(q[3], q[2])) / 2.0;
    if chars >= 2 && vertical >= ROTATED_BOX_ASPECT * horizontal {
        horizontal
    } else {
        vertical
    }
}

fn box_geometry(q: &Quad, chars: usize) -> (f32, [f32; 2]) {
    let cx = q.iter().map(|p| p[0]).sum::<f32>() / 4.0;
    let cy = q.iter().map(|p| p[1]).sum::<f32>() / 4.0;
    (text_height(q, chars), [cx, cy])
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
/// distance to a unique member -> that member x0.8, unless the read is `strong` (a
/// direct, high-confidence read is what it says: a late entry or wildcard rider must not
/// be filed under the neighbouring number, and a clean `100` must not become the list's
/// `10`); a strong off-list read gets x0.2 and goes to review. Otherwise x0.2.
fn apply_start_list(number: String, list: Option<&StartList>, strong: bool) -> (String, f32) {
    match list {
        None => (number, 1.0),
        Some(l) if l.is_empty() => (number, 1.0),
        Some(l) => {
            if l.contains(&number) {
                (number, START_LIST_EXACT)
            } else if !strong {
                match l.unique_neighbor(&number) {
                    Some(m) => (m.to_string(), START_LIST_NEAR),
                    None => (number, START_LIST_MISS),
                }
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
        raw_sum: f32,
        best_score: f32,
        best_hit: usize,
        /// `(hit index, score of this number in that hit)`.
        hit_scores: Vec<(usize, f32)>,
        /// How many of those hits read a single digit (before the start list rewrote it).
        single_reads: usize,
        /// How many of those hits were not demoted (banner / number column): only these
        /// corroborate a lone digit.
        full_hits: usize,
    }
    let mut agg: BTreeMap<String, Agg> = BTreeMap::new();
    let stacked = stacked_numeric_hits(hits);
    let zero_allowed = start_list.is_some_and(|l| l.contains("0"));

    for (i, hit) in hits.iter().enumerate() {
        let chars = hit.text.chars().filter(|c| c.is_ascii_alphanumeric()).count();
        let (height, center) = box_geometry(&hit.quad, chars);
        // A column of numbers is a scoreboard or a legend, and text far taller than any
        // plate is a banner or a pit board: demoted so far that it can never sort, but kept
        // as a review suggestion.
        let banner = img_h > 0 && height / img_h as f32 > MAX_TEXT_HEIGHT;
        let demotion = if stacked[i] || banner { DEMOTED_FACTOR } else { 1.0 };
        let geom = size_factor(height, img_h) * position_factor(center, img_w, img_h);
        let guard_factor = confidence_factor(hit.conf) * edge_factor(&hit.quad, img_w, img_h) * demotion;
        let tokens: Vec<&str> = split_tokens(&hit.text).collect();
        let line_factor = if tokens.len() >= LONG_LINE_TOKENS { LONG_LINE_FACTOR } else { 1.0 };
        // The same number twice in one line counts once (best score).
        // number -> (score, raw score, the read was a single digit)
        let mut in_hit: HashMap<String, (f32, f32, bool)> = HashMap::new();
        let demoted = demotion < 1.0;
        for tok in tokens {
            let Some((number, factor)) = normalize_token_opts(tok, opts.allow_letters, opts.digits_only_confusables)
            else {
                continue;
            };
            // Nobody races as 0: a lone "0" is a tyre, a ring or the tail of a hidden number.
            if number == "0" && !zero_allowed {
                continue;
            }
            let single_read = number.chars().filter(|c| c.is_ascii_digit()).count() == 1;
            let strong = factor >= 1.0 && hit.conf >= START_LIST_ADOPT_MAX_CONF;
            let (number, list_factor) = apply_start_list(number, start_list, strong);
            let raw = hit.conf * factor * geom * line_factor * list_factor;
            let score = raw * guard_factor;
            in_hit
                .entry(number)
                .and_modify(|e| {
                    if score > e.0 {
                        *e = (score, raw, single_read);
                    }
                })
                .or_insert((score, raw, single_read));
        }
        for (number, (score, raw, single_read)) in in_hit {
            let a = agg.entry(number).or_insert(Agg { sum: 0.0, raw_sum: 0.0, best_score: -1.0, best_hit: i, hit_scores: Vec::new(), single_reads: 0, full_hits: 0 });
            a.sum += score;
            a.raw_sum += raw;
            a.hit_scores.push((i, score));
            if single_read {
                a.single_reads += 1;
            }
            if !demoted {
                a.full_hits += 1;
            }
            if score > a.best_score {
                a.best_score = score;
                a.best_hit = i;
            }
        }
    }

    let mut hit_scores: HashMap<String, Vec<(usize, f32)>> = HashMap::new();
    let mut candidates: Vec<ScoredCandidate> = agg
        .into_iter()
        .map(|(number, a)| {
            hit_scores.insert(number.clone(), a.hit_scores.clone());
            let digits = number.chars().filter(|c| c.is_ascii_digit()).count();
            let mut score = a.sum.min(SCORE_CAP);
            // A lone digit in one box - as read, whatever the start list made of it; a
            // demoted box (scoreboard column, banner) does not corroborate.
            if a.full_hits < 2 && (digits == 1 || a.single_reads == a.hit_scores.len()) {
                score *= SINGLE_DIGIT_FACTOR;
            }
            ScoredCandidate {
                number,
                score,
                raw_score: a.raw_sum.min(SCORE_CAP),
                quad: hits[a.best_hit].quad,
                source_text: hits[a.best_hit].text.clone(),
                conf: hits[a.best_hit].conf,
                hits: a.hit_scores.iter().map(|(h, _)| *h).collect(),
            }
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
    let best_number = best.number.clone();
    // The best number is a prefix or suffix of another real candidate ("34" while a
    // second box read "348"): the detector clipped a digit off the winning box. The two
    // reads contradict each other and the photo goes to review, whatever the second
    // candidate's score above the fixed [`CONFLICT_MIN_SCORE`].
    if analysis.candidates.iter().skip(1).any(|c| c.score >= CONFLICT_MIN_SCORE && c.number != best_number && c.number.contains(best_number.as_str())) {
        return analysis;
    }
    let mut numbers = vec![best_number.clone()];
    let mut confidence = best.score;
    for c in analysis.candidates.iter().skip(1) {
        if c.score < opts.multi_threshold {
            break;
        }
        // A second rider needs evidence of its own: the boxes it does not share with
        // the best number must reach the multi threshold by themselves (a shared box
        // such as "18 42" from two plates in one detection counts for neither).
        let exclusive: f32 = hit_scores
            .get(&c.number)
            .map(|hs| hs.iter().filter(|(h, _)| !best_hits.contains(h)).map(|(_, s)| *s).sum::<f32>().min(SCORE_CAP))
            .unwrap_or(0.0);
        if exclusive < opts.multi_threshold {
            continue;
        }
        // "34" next to "348" is a partial read of the same plate, not a second rider.
        // When the partial read is the BEST one the two reads contradict each other and
        // the photo goes to review rather than into the shorter number's folder.
        if best_number.contains(c.number.as_str()) {
            continue;
        }
        if c.number.contains(best_number.as_str()) {
            return analysis;
        }
        numbers.push(c.number.clone());
        confidence = confidence.min(exclusive);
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
        assert!((threshold_for_strictness(0) - 0.50).abs() < 1e-6);
        assert!((threshold_for_strictness(60) - 0.66).abs() < 1e-6);
        assert!((threshold_for_strictness(100) - 1.12).abs() < 1e-6);
        assert!((threshold_for_strictness(200) - 1.12).abs() < 1e-6);
        // monotonic, steeper above the default
        let mut prev = 0.0;
        for s in 0..=100u8 {
            let t = threshold_for_strictness(s);
            assert!(t >= prev, "{s}");
            prev = t;
        }
        assert!(threshold_for_strictness(80) - threshold_for_strictness(60) > threshold_for_strictness(60) - threshold_for_strictness(40));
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
        // digits_only_confusables = false keeps a trailing letter
        assert_eq!(normalize_token_opts("I8B", true, false), Some(("18B".into(), CONFUSABLE_FACTOR)));
        assert_eq!(normalize_token_opts("I8B", true, true), Some(("188".into(), CONFUSABLE_FACTOR)));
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
    fn text_height_of_boxes() {
        let quad = |w: f32, h: f32| -> Quad { [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]] };
        // an upright single digit is taller than wide: the height is the vertical side
        assert!((text_height(&quad(126.0, 196.0), 1) - 196.0).abs() < 1e-6);
        // a two-digit plate in a condensed font (w/h 0.83) is still upright
        assert!((text_height(&quad(83.0, 100.0), 2) - 100.0).abs() < 1e-6);
        // ordinary landscape boxes
        assert!((text_height(&quad(200.0, 100.0), 2) - 100.0).abs() < 1e-6);
        assert!((text_height(&quad(300.0, 100.0), 3) - 100.0).abs() < 1e-6);
        // a narrow tall box with several characters is rotated text
        assert!((text_height(&quad(100.0, 300.0), 2) - 100.0).abs() < 1e-6);
        // ... but not with a single character
        assert!((text_height(&quad(100.0, 300.0), 1) - 300.0).abs() < 1e-6);
    }

    #[test]
    fn single_digit_plates_are_not_underrated() {
        let opts = PlateOptions::for_strictness(60, false);
        // A 4000 px tall photo; a single "3" in a 63 x 98 px box (2.5 % of the height) at the
        // centre: text height 0.82 with the vertical side (0.52 with the shorter side), then
        // x0.4 because a lone digit in one box is usually a track marker -> review, kept.
        let hits = vec![hit("3", 1.0, 2969.0, 1951.0, 63.0, 98.0)];
        let a = analyze(&hits, 6000, 4000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown, "score {}", a.candidates[0].score);
        assert_eq!(a.candidates[0].number, "3");
        assert!((a.candidates[0].score - 98.0 / 4000.0 / REFERENCE_TEXT_HEIGHT * SINGLE_DIGIT_FACTOR).abs() < 1e-3);
        // The same digit on the front board and a side plate corroborate each other.
        let hits = vec![hit("3", 1.0, 2969.0, 1951.0, 63.0, 98.0), hit("3", 0.95, 3300.0, 2100.0, 63.0, 98.0)];
        let a = analyze(&hits, 6000, 4000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted, "score {}", a.candidates[0].score);
        assert_eq!(a.numbers, vec!["3"]);
        // A very big, very clear lone digit still makes it: 200 px tall (5 %), conf 0.99.
        let hits = vec![hit("7", 0.99, 2900.0, 1900.0, 130.0, 200.0)];
        let a = analyze(&hits, 6000, 4000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown, "0.99 x 1.5 x 0.4 = 0.59 < 0.66: still review");
        let a = analyze(&hits, 6000, 4000, &PlateOptions::for_strictness(20, false), None);
        assert_eq!(a.status, PlateStatus::Sorted, "score {} at strictness 20 (threshold 0.553)", a.candidates[0].score);
        // A narrow box of the same height read as "18" (two digits) is rotated text.
        let hits = vec![hit("18", 1.0, 2980.0, 1951.0, 40.0, 98.0)];
        let a = analyze(&hits, 6000, 4000, &opts, None);
        assert!(a.candidates[0].score < 0.5, "{}", a.candidates[0].score);
    }

    #[test]
    fn confidence_bands() {
        let opts = PlateOptions::for_strictness(60, false);
        // A big centred "24": sorted when read clearly, review when the recogniser doubts.
        for (conf, factor, sorted) in [(0.95, 1.0, true), (0.85, MID_CONF_FACTOR, true), (0.75, LOW_CONF_FACTOR, false)] {
            let hits = vec![hit("24", conf, 460.0, 470.0, 80.0, 60.0)];
            let a = analyze(&hits, 1000, 1000, &opts, None);
            assert_eq!(a.status == PlateStatus::Sorted, sorted, "conf {conf}: score {}", a.candidates[0].score);
            assert_eq!(a.candidates[0].number, "24", "the candidate is kept for review");
            assert!((a.candidates[0].score - conf * factor * 1.5).abs() < 1e-5, "conf {conf}");
        }
        assert!((confidence_factor(0.9) - 1.0).abs() < 1e-6);
        assert!((confidence_factor(0.8) - MID_CONF_FACTOR).abs() < 1e-6);
        assert!((confidence_factor(0.79) - LOW_CONF_FACTOR).abs() < 1e-6);
    }

    #[test]
    fn banner_text_is_demoted_not_sorted() {
        let opts = PlateOptions::for_strictness(60, false);
        // A "25" that is 300 px tall in a 1000 px photo is a banner or pit board: never
        // sorted, not even at strictness 0, but still offered on the review screen.
        let hits = vec![hit("25", 0.99, 300.0, 350.0, 400.0, 300.0)];
        let a = analyze(&hits, 1000, 1000, &PlateOptions::for_strictness(0, false), None);
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.candidates);
        assert_eq!(a.candidates[0].number, "25");
        assert!(a.candidates[0].score < 0.1, "{}", a.candidates[0].score);
        assert!(a.candidates[0].raw_score > 1.0, "the raw score keeps the evidence: {}", a.candidates[0].raw_score);
        // 13 % is still a (very close) plate.
        let hits = vec![hit("25", 0.99, 400.0, 435.0, 170.0, 130.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
    }

    #[test]
    fn partial_second_read_is_not_a_second_rider() {
        let opts = PlateOptions::for_strictness(60, false);
        // "348" on the front board and a second box that only caught "34": one rider, 348.
        let hits = vec![hit("348", 0.97, 400.0, 470.0, 120.0, 60.0), hit("34", 0.95, 600.0, 470.0, 80.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.numbers, vec!["348"]);
        // The partial read scoring highest: the reads contradict -> review, candidates kept.
        let hits = vec![hit("34", 0.99, 470.0, 470.0, 80.0, 60.0), hit("348", 0.9, 100.0, 100.0, 120.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.numbers);
        assert_eq!(a.candidates.len(), 2);
        // ... even when the fuller read is weak (below the multi bar) but still a real
        // candidate: half the threshold is enough to contradict.
        let strict = PlateOptions::for_strictness(100, false);
        let hits = vec![hit("34", 0.99, 470.0, 470.0, 80.0, 60.0), hit("348", 0.95, 800.0, 100.0, 120.0, 40.0)];
        let a = analyze(&hits, 1000, 1000, &strict, None);
        assert!(a.candidates[1].score < strict.multi_threshold && a.candidates[1].score >= CONFLICT_MIN_SCORE * strict.threshold, "{:?}", a.candidates);
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.numbers);
        // A negligible "348" (tiny corner text) does not veto a clear "34".
        let hits = vec![hit("34", 0.99, 470.0, 470.0, 80.0, 60.0), hit("348", 0.6, 0.0, 0.0, 30.0, 10.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        // Genuinely different numbers are still two riders.
        let hits = vec![hit("348", 0.97, 400.0, 470.0, 120.0, 60.0), hit("43", 0.95, 600.0, 470.0, 80.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Multi);
    }

    #[test]
    fn boxes_at_the_frame_border_are_suspect() {
        let opts = PlateOptions::for_strictness(60, false);
        // A clean "36" whose box starts 10 px from the left edge of a 1000 px photo: the
        // first digit may be outside the frame (136?) -> halved -> review.
        let hits = vec![hit("36", 0.99, 10.0, 470.0, 80.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown, "score {}", a.candidates[0].score);
        assert!((edge_factor(&hits[0].quad, 1000, 1000) - EDGE_FACTOR).abs() < 1e-6);
        // The same box 30 px in is fine.
        let hits = vec![hit("36", 0.99, 30.0, 470.0, 80.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert!((edge_factor(&hits[0].quad, 1000, 1000) - 1.0).abs() < 1e-6);
        // Touching the bottom or right edge counts too.
        assert!((edge_factor(&hit("1", 0.9, 900.0, 950.0, 60.0, 45.0).quad, 1000, 1000) - EDGE_FACTOR).abs() < 1e-6);
    }

    #[test]
    fn zero_is_not_a_rider_number() {
        let opts = PlateOptions::for_strictness(60, false);
        // Three tyres on the track read as "0" (three boxes, so the lone-digit rule would
        // not help): no candidate at all.
        let hits = vec![hit("0", 0.7, 300.0, 500.0, 70.0, 80.0), hit("0", 0.66, 450.0, 520.0, 74.0, 86.0), hit("0", 0.71, 600.0, 480.0, 50.0, 56.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert!(a.candidates.is_empty(), "{:?}", a.candidates);
        // ... unless a rider 0 is on the start list.
        let list = StartList::parse("0 18");
        let hits = vec![hit("0", 0.98, 470.0, 470.0, 60.0, 60.0), hit("0", 0.97, 600.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.numbers, vec!["0"]);
    }

    #[test]
    fn a_column_of_numbers_is_a_scoreboard() {
        let opts = PlateOptions::for_strictness(60, false);
        // A timing tower: "1".."5" stacked with equal heights and one left edge, plus lap
        // counts next to them. None of it is a plate.
        let mut hits = Vec::new();
        for (row, (pos, lap)) in [("1", "25"), ("2", "48"), ("3", "45"), ("4", "12"), ("5", "3")].iter().enumerate() {
            let y = 400.0 + row as f32 * 26.0;
            hits.push(hit(pos, 0.99, 320.0, y, 14.0, 23.0));
            hits.push(hit(lap, 0.99, 346.0, y, 28.0, 23.0));
        }
        let a = analyze(&hits, 1024, 768, &PlateOptions::for_strictness(0, false), None);
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.candidates);
        assert!(a.candidates.iter().all(|c| c.score < 0.1), "demoted, kept for review: {:?}", a.candidates);
        // A legend that repeats "10 m" three times must not sum up to a sorted "10".
        let hits = vec![hit("10 m", 0.99, 840.0, 1655.0, 60.0, 28.0), hit("10 m", 0.99, 840.0, 1680.0, 60.0, 30.0), hit("10 m", 0.99, 840.0, 1707.0, 60.0, 30.0)];
        let a = analyze(&hits, 1749, 1749, &PlateOptions::for_strictness(0, false), None);
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.candidates);
        assert!(a.candidates[0].score < 0.1, "{}", a.candidates[0].score);
        // Front board + side plate of one bike (two boxes, different heights) still add up.
        let hits = vec![hit("18", 0.9, 480.0, 490.0, 40.0, 20.0), hit("18", 0.9, 480.0, 560.0, 60.0, 30.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.candidates[0].hits.len(), 2);
    }

    #[test]
    fn strong_off_list_read_goes_to_review_not_to_a_shorter_member() {
        let opts = PlateOptions::for_strictness(60, false);
        let list = StartList::parse("10 18 42");
        // A clean "100" (a rider missing from the list) must not be filed under 10.
        let hits = vec![hit("100", 0.99, 455.0, 470.0, 90.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.numbers);
        assert_eq!(a.candidates[0].number, "100", "kept as read for the review screen");
        assert!((a.candidates[0].score - 0.99 * 1.5 * START_LIST_MISS).abs() < 1e-5);
        // Two clean reads 63 and 65 with 6 on the list: neither becomes "6".
        let hits = vec![hit("63", 0.99, 300.0, 470.0, 60.0, 60.0), hit("65", 0.99, 600.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&StartList::parse("6 18")));
        assert!(a.candidates.iter().all(|c| c.number != "6"), "{:?}", a.candidates);
    }

    #[test]
    fn conflict_veto_does_not_weaken_with_strictness() {
        // "34" clearly read, a weak "348" elsewhere (score ~0.44): the conflict rule sends
        // the photo to review at the default and must still do so at strictness 100.
        let hits = vec![hit("34", 0.99, 460.0, 470.0, 80.0, 60.0), hit("348", 0.85, 20.0, 20.0, 90.0, 40.0)];
        let a60 = analyze(&hits, 1000, 1000, &PlateOptions::for_strictness(60, false), None);
        assert!(a60.candidates[1].score >= CONFLICT_MIN_SCORE, "{:?}", a60.candidates);
        assert_eq!(a60.status, PlateStatus::Unknown);
        for s in [0u8, 40, 79, 90, 100] {
            let a = analyze(&hits, 1000, 1000, &PlateOptions::for_strictness(s, false), None);
            assert_eq!(a.status, PlateStatus::Unknown, "strictness {s}: {:?}", a.numbers);
        }
    }

    #[test]
    fn lone_digit_rewritten_by_the_start_list_is_still_a_lone_digit() {
        let opts = PlateOptions::for_strictness(60, false);
        // A weak lone "1" (conf 0.8, one box) that is one edit from the unique member 18:
        // the start list may rewrite it, but it stays a single-digit read in one box.
        let hits = vec![hit("1", 0.8, 485.0, 470.0, 30.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&StartList::parse("18 42")));
        assert_eq!(a.status, PlateStatus::Unknown, "{:?}", a.candidates);
        assert_eq!(a.candidates[0].number, "18");
        assert!((a.candidates[0].score - 0.8 * MID_CONF_FACTOR * 1.5 * START_LIST_NEAR * SINGLE_DIGIT_FACTOR).abs() < 1e-5);
    }

    #[test]
    fn long_lines_and_signs_are_not_plates() {
        let opts = PlateOptions::for_strictness(60, false);
        // A poster line: big, centred, high confidence — but a phone number.
        let hits = vec![hit("Phone (309) 452-9380", 0.98, 200.0, 470.0, 600.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Unknown);
        assert!(a.candidates.is_empty(), "{:?}", a.candidates);
        let hits = vec![hit("ADULTS $2.00", 0.98, 300.0, 470.0, 400.0, 60.0), hit("Practice 6:00 pm", 0.98, 300.0, 540.0, 400.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert!(a.candidates.is_empty(), "{:?}", a.candidates);
        // A date: "12" survives normalisation but sits in a 3-token line -> halved.
        let hits = vec![hit("May 12, 1973", 0.98, 300.0, 470.0, 400.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.candidates.len(), 1);
        assert!((a.candidates[0].score - 0.98 * 1.5 * LONG_LINE_FACTOR).abs() < 1e-5);
        // A plate with a short sponsor word in the same box keeps its full score.
        let hits = vec![hit("18 KTM", 0.95, 400.0, 470.0, 200.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert!((a.candidates[0].score - 0.95 * 1.5).abs() < 1e-5);
    }

    #[test]
    fn start_list_does_not_rewrite_a_strong_read() {
        let opts = PlateOptions::for_strictness(100, false);
        let list = StartList::parse("86 42");
        // A clean 0.98 read of "85" (a late entry): kept as 85 and sent to review.
        let hits = vec![hit("85", 0.98, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.status, PlateStatus::Unknown);
        assert_eq!(a.candidates[0].number, "85");
        assert!((a.candidates[0].score - 0.98 * 1.5 * START_LIST_MISS).abs() < 1e-5);
        // A weaker read of "85" may be the misread member 86.
        let hits = vec![hit("85", 0.8, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &PlateOptions::for_strictness(60, false), Some(&list));
        assert_eq!(a.numbers, vec!["86"]);
        // A confusable read is never strong.
        let hits = vec![hit("8S", 0.99, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &PlateOptions::for_strictness(60, false), Some(&list));
        assert_eq!(a.numbers, vec!["86"]);
    }

    #[test]
    fn multi_rider_second_number_needs_its_own_evidence() {
        let opts = PlateOptions::for_strictness(60, false);
        // A: "18" (front plate), B: "18 42" (two plates merged into one box), C: "42" (own box).
        let hits = vec![
            hit("18", 0.95, 300.0, 470.0, 60.0, 60.0),
            hit("18 42", 0.9, 400.0, 470.0, 200.0, 60.0),
            hit("42", 0.9, 700.0, 470.0, 60.0, 60.0),
        ];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Multi);
        assert_eq!(a.numbers, vec!["18", "42"]);
        // Without C, the shared box alone does not make 42 a second rider.
        let a = analyze(&hits[..2], 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
        assert_eq!(a.numbers, vec!["18"]);
        // C too small to reach the multi threshold on its own: not multi either.
        let hits = vec![
            hit("18", 0.95, 300.0, 470.0, 60.0, 60.0),
            hit("18 42", 0.9, 400.0, 470.0, 200.0, 60.0),
            hit("42", 0.9, 700.0, 470.0, 12.0, 12.0),
        ];
        let a = analyze(&hits, 1000, 1000, &opts, None);
        assert_eq!(a.status, PlateStatus::Sorted);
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
        // Two boxes each 20px tall (size 0.67), conf 0.9, centre -> 0.6 each, sum 1.2 > 0.9.
        let hits = vec![hit("18", 0.9, 480.0, 490.0, 40.0, 20.0), hit("18", 0.9, 520.0, 490.0, 40.0, 20.0)];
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
        // a weak "19" (conf 0.8 -> x0.7) is one edit from the unique member 18 -> adopted with x0.8
        let hits = vec![hit("19", 0.8, 470.0, 470.0, 60.0, 60.0)];
        let a = analyze(&hits, 1000, 1000, &opts, Some(&list));
        assert_eq!(a.numbers, vec!["18"]);
        assert!((a.candidates[0].score - 0.8 * MID_CONF_FACTOR * 1.5 * 0.8).abs() < 1e-5);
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

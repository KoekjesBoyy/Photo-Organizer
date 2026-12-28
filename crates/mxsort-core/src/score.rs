//! From everything that was seen in a photo to numbers with a probability.
//!
//! Boxes at the same spot are one plate, however often they were found and read. All reads of
//! a plate vote; what they agree on, how clear it was and where it sits on the bike decide
//! how likely it is that this really is the rider's number. The weights were fitted on the
//! labelled web photos (`bench/fit_score.py`), never on the exam set.

use crate::ocr::{Crop, Quad, Read, Reading, Spot};
use crate::ocr::geom::{bounds, side};
use crate::plate::{is_single_edit, normalize_token, split_tokens, StartList};

/// Two boxes that share this much of the smaller one are the same plate.
const SAME_PLATE: f32 = 0.6;
/// Log-odds of the plate check. Below this it is not the number of a rider but a glove, a helmet,
/// a logo or a sign: however clear it was read, it does not count.
const ON_A_PLATE: f32 = 1.0;
/// Two bikes that share this much of the smaller one may be the same bike, found twice.
const SAME_BIKE: f32 = 0.3;
/// A longer number read this clearly at the same spot wins from its cut-off part.
const LONGER_MIN: f32 = 0.6;
/// It also needs this share of the votes of the shorter one: the edge of a plate looks like a 1
/// now and then (96 becomes 196).
const LONGER_VOTES: f32 = 0.35;
/// Read with at least this certainty, a number is what it says: the start list may doubt it
/// but does not replace it.
const CLEAR_READ: f32 = 0.9;
/// Start list, in log-odds. To be on it speaks for a number, at most this much; when nearly every
/// number is on it that says nothing. Others are late entries at best.
const LISTED_MAX: f32 = 1.5;
const UNLISTED: f32 = -4.0;
/// However clear such a number is, a person says whether that rider took part: this is less
/// than any photo is sorted by.
const UNLISTED_MAX: f32 = 0.5;
/// One in fifty riders is not on the list.
const ON_THE_LIST: f32 = 0.98;
/// Share of the votes an unlisted number keeps when a listed one was read at the same spot.
const UNLISTED_VOTE: f32 = 0.15;
/// A number put right with the start list never counts as certain: a person confirms it.
const CORRECTED_MAX: f32 = 0.8;

/// Nothing that was seen so far looks like the number of this rider.
const HOPELESS: f32 = 0.05;
/// After this many looks that is reason enough to stop.
const GIVE_UP: usize = 3;

pub const FEATURES: usize = 30;
pub const FEATURE_NAMES: [&str; FEATURES] = [
    "bias", "share", "votes", "two votes", "confidence", "weakest digit", "very clear", "looks", "two looks", "found", "only a person",
    "size on bike", "size on bike 2", "size", "size 2", "inside bike", "height on bike", "off centre", "bike score", "one digit",
    "three digits", "width per digit", "wide agrees", "part of longer", "letters around", "at the edge", "runner-up", "percent sign",
    "contrast", "on a plate",
];
const WEIGHTS: [f32; FEATURES] = include!("score_weights.in");

/// How texts become numbers.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rules<'a> {
    /// Accept a letter after the number (18A).
    pub letters: bool,
    pub list: Option<&'a StartList>,
}

/// One number in a photo.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub number: String,
    /// Probability that a rider with this number is in the photo.
    pub p: f32,
    /// Where it was read best.
    pub quad: Quad,
    /// The text of that read, and how clear it was.
    pub text: String,
    pub conf: f32,
    /// Riders (indices into [`Reading::riders`]) that carry it.
    pub riders: Vec<u8>,
}

/// One plate: the number most reads agree on.
pub struct Plate {
    pub number: String,
    pub features: [f32; FEATURES],
    /// Riders (indices into [`Reading::riders`]) that carry it.
    pub riders: Vec<u8>,
    quad: Quad,
    text: String,
    conf: f32,
    corrected: bool,
}

/// All numbers in the photo, most likely first.
pub fn numbers(r: &Reading, rules: &Rules) -> Vec<Scored> {
    let mut plates: Vec<(f32, Plate)> = plates(r, rules).into_iter().map(|p| (probability(&p, rules), p)).collect();
    plates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<Scored> = Vec::new();
    let mut seen: Vec<u32> = Vec::new();
    for (p, plate) in plates {
        match out.iter().position(|s| s.number == plate.number) {
            // Front, side and back plate support each other; three are enough.
            Some(i) => {
                if seen[i] < 3 {
                    out[i].p = 1.0 - (1.0 - out[i].p) * (1.0 - p.min(0.995));
                    seen[i] += 1;
                }
                for r in plate.riders {
                    if !out[i].riders.contains(&r) {
                        out[i].riders.push(r);
                    }
                }
            }
            None => {
                out.push(Scored { number: plate.number, p: p.min(0.995), quad: plate.quad, text: plate.text, conf: plate.conf, riders: plate.riders });
                seen.push(1);
            }
        }
    }
    // "14" next to a believable "414" is the same plate, cut off, unless it is on a bike that
    // stands apart: then both ride there. One digit is a piece wherever it is.
    let whole: Vec<(String, f32, Vec<u8>)> = out.iter().map(|s| (s.number.clone(), s.p, s.riders.clone())).collect();
    for s in &mut out {
        let piece_of = |n: &str, riders: &[u8]| *n != s.number && n.contains(s.number.as_str()) && (s.number.len() == 1 || same_bike(r, riders, &s.riders));
        if whole.iter().any(|(n, p, riders)| *p >= 0.35 * s.p && piece_of(n, riders)) {
            s.p *= 0.3;
        }
    }
    out.sort_by(|a, b| b.p.total_cmp(&a.p));
    out
}

/// Riders that need no other look after `looks` of them: the number is known with at least
/// probability `enough`, or three looks showed nothing like a number. (Two looks would save
/// a fifth of the work, but miss one in twenty riders that can be read.)
pub fn done_riders(r: &Reading, rules: &Rules, enough: f32, looks: usize) -> Vec<u8> {
    let mut best = vec![0.0f32; r.riders.len()];
    for plate in plates(r, rules) {
        let p = probability(&plate, rules);
        for i in plate.riders {
            best[i as usize] = best[i as usize].max(p);
        }
    }
    let done = |p: f32| p >= enough || (looks >= GIVE_UP && p < HOPELESS);
    best.iter().enumerate().filter(|(_, p)| done(**p)).map(|(i, _)| i as u8).collect()
}

fn probability(p: &Plate, rules: &Rules) -> f32 {
    let z: f32 = p.features.iter().zip(&WEIGHTS).map(|(f, w)| f * w).sum();
    match rules.list {
        None => sigmoid(z),
        Some(list) if !list.contains(&p.number) => sigmoid(z + UNLISTED).min(UNLISTED_MAX),
        Some(list) => {
            let v = sigmoid(z + (ON_THE_LIST / list.share(&p.number)).ln().clamp(0.0, LISTED_MAX));
            v.min(if p.corrected { CORRECTED_MAX } else { 1.0 })
        }
    }
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

/// What a number that is not on the start list scores when it would have had `p` without one.
pub fn unlisted(p: f32) -> f32 {
    sigmoid((p / (1.0 - p)).ln() + UNLISTED)
}

/// The best number in a text and how literally it was read (1, or less when letters had to
/// be taken for digits).
fn number_in(text: &str, letters: bool) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;
    for token in split_tokens(text) {
        if let Some((n, factor)) = normalize_token(token, letters) {
            if n != "0" && best.as_ref().is_none_or(|b| factor > b.1) {
                best = Some((n, factor));
            }
        }
    }
    best
}

fn weight(c: Crop) -> f32 {
    match c {
        Crop::Base | Crop::Padded => 1.0,
        Crop::Wide | Crop::Tight => 0.6,
        Crop::Side => 0.3,
    }
}

/// Whether one of these riders may be one of the others.
fn same_bike(r: &Reading, a: &[u8], b: &[u8]) -> bool {
    let bike = |i: &u8| r.riders[*i as usize].bike;
    a.iter().any(|i| b.iter().any(|j| i == j || shared(bike(i), bike(j)) > SAME_BIKE))
}

/// The part of the smaller box that lies in the other one.
fn shared(a: [f32; 4], b: [f32; 4]) -> f32 {
    let (w, h) = (a[2].min(b[2]) - a[0].max(b[0]), a[3].min(b[3]) - a[1].max(b[1]));
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / ((a[2] - a[0]) * (a[3] - a[1])).min((b[2] - b[0]) * (b[3] - b[1])).max(1e-6)
}

/// Boxes grouped per plate, surest box first.
fn group(spots: &[Spot]) -> Vec<Vec<&Spot>> {
    let mut order: Vec<&Spot> = spots.iter().collect();
    order.sort_by(|a, b| b.found.total_cmp(&a.found));
    let mut groups: Vec<Vec<&Spot>> = Vec::new();
    for s in order {
        match groups.iter_mut().find(|g| g.iter().any(|o| shared(bounds(&s.quad), bounds(&o.quad)) > SAME_PLATE)) {
            Some(g) => g.push(s),
            None => groups.push(vec![s]),
        }
    }
    groups
}

/// Keep only the boxes that can matter for a number: this is what gets stored.
pub fn keep_numbers_only(r: &mut Reading) {
    let keep: Vec<Spot> =
        group(&r.spots).into_iter().filter(|g| g.iter().any(|s| s.reads.iter().any(|(_, t)| number_in(&t.text, true).is_some()))).flatten().cloned().collect();
    r.spots = keep;
}

struct Votes {
    number: String,
    votes: f32,
    /// The clearest read: its text, certainty and weakest digit.
    text: String,
    conf: f32,
    low: f32,
}

/// Every plate with a number on it.
pub fn plates(r: &Reading, rules: &Rules) -> Vec<Plate> {
    group(&r.spots).into_iter().filter_map(|g| plate(r, &g, rules)).collect()
}

fn plate(r: &Reading, group: &[&Spot], rules: &Rules) -> Option<Plate> {
    // 1. Every read votes, the clear ones the most.
    let mut total = 0.0;
    let mut all: Vec<Votes> = Vec::new();
    for (crop, read) in group.iter().flat_map(|s| &s.reads) {
        let w = weight(*crop) * read.conf;
        total += w;
        let Some((number, factor)) = number_in(&read.text, rules.letters) else { continue };
        let i = all.iter().position(|v| v.number == number).unwrap_or_else(|| {
            all.push(Votes { number, votes: 0.0, text: String::new(), conf: -1.0, low: 0.0 });
            all.len() - 1
        });
        let v = &mut all[i];
        v.votes += w * factor;
        if read.conf * factor > v.conf {
            (v.text, v.conf, v.low) = (read.text.clone(), read.conf * factor, read.low * factor);
        }
    }

    if let Some(list) = rules.list.filter(|l| all.iter().any(|v| l.contains(&v.number))) {
        for v in all.iter_mut().filter(|v| !list.contains(&v.number)) {
            v.votes *= UNLISTED_VOTE;
        }
    }

    // 2. A box that misses the first or last digit gives a clear but short number. When a
    //    wider crop shows the whole number, that one gets the votes.
    let mut by_length: Vec<usize> = (0..all.len()).collect();
    by_length.sort_by_key(|i| all[*i].number.len());
    for i in by_length {
        let longer = (0..all.len())
            .filter(|&o| {
                let (long, short) = (&all[o], &all[i]);
                long.number.len() > short.number.len() && long.number.contains(short.number.as_str()) && long.conf >= LONGER_MIN && long.votes >= LONGER_VOTES * short.votes
            })
            .reduce(|a, b| if all[b].votes > all[a].votes { b } else { a });
        if let Some(o) = longer {
            let v = all[i].votes;
            all[o].votes += 0.8 * v;
            all[i].votes = 0.05 * v;
        }
    }
    let best = (0..all.len()).reduce(|a, b| if all[b].votes > all[a].votes { b } else { a })?;
    let win = &all[best];
    let number = win.number.clone();

    // 3. The evidence.
    let is_it = |t: &Read| number_in(&t.text, rules.letters).is_some_and(|(n, _)| n == number);
    let same: Vec<&&Spot> = group.iter().filter(|s| s.reads.iter().any(|(_, t)| is_it(t))).collect();
    let main = same.iter().copied().reduce(|a, b| if b.found > a.found { b } else { a })?;
    let on_plate = same.iter().map(|s| s.plate).sum::<f32>() / same.len() as f32;
    if on_plate < ON_A_PLATE {
        return None;
    }
    let q = &main.quad;
    let height = (side(q[0], q[3]) + side(q[1], q[2])) / 2.0;
    let width = (side(q[0], q[1]) + side(q[2], q[3])) / 2.0;
    let centre = [0, 1].map(|i| q.iter().map(|p| p[i]).sum::<f32>() / 4.0);
    let mut riders: Vec<u8> = same.iter().map(|s| s.rider).collect();
    riders.sort_unstable();
    riders.dedup();
    let bike = riders.iter().map(|i| &r.riders[*i as usize]).reduce(|a, b| if b.size < a.size { b } else { a })?;
    let mut looks: Vec<(u8, u8)> = same.iter().map(|s| (s.rider, s.look)).collect();
    looks.sort_unstable();
    looks.dedup();
    let wide: Vec<&str> = same.iter().flat_map(|s| &s.reads).filter(|(c, _)| *c == Crop::Wide).map(|(_, t)| t.text.as_str()).collect();
    let wide_agrees = if wide.is_empty() {
        0.0
    } else {
        wide.iter().filter(|t| number_in(t, rules.letters).is_some_and(|(n, _)| n == number)).count() as f32 / wide.len() as f32
    };
    let part_of = |n: &str| n != number && n.contains(number.as_str());
    let part_of_longer = wide.iter().any(|t| number_in(t, rules.letters).is_some_and(|(n, _)| part_of(&n)))
        || all.iter().any(|v| part_of(&v.number) && v.votes > 0.25 * win.votes);
    let letters_around = wide.iter().any(|t| t.chars().filter(|c| c.is_alphabetic()).count() >= 2);
    let percent = same.iter().flat_map(|s| &s.reads).any(|(_, t)| t.text.contains('%'));
    let (w, h) = (r.width as f32, r.height as f32);
    let b = bounds(q);
    let at_edge = b[0] < 0.012 * w || b[1] < 0.012 * h || b[2] > 0.988 * w || b[3] > 0.988 * h;
    let runner_up = all.iter().enumerate().filter(|(i, _)| *i != best).map(|(_, v)| v.votes).fold(0.0, f32::max) / win.votes;
    let digits = number.chars().filter(|c| c.is_ascii_digit()).count();

    let odds = |p: f32| (p.max(0.02) / (1.0 - p).max(0.004)).ln();
    let yes = |b: bool| if b { 1.0 } else { 0.0 };
    let size = (height / w.min(h)).max(0.004);
    let size = (size / 0.05).ln();
    let bike_size = ((height / bike.size).max(0.01) / 0.13).ln();
    let x = (centre[0] - bike.bike[0]) / (bike.bike[2] - bike.bike[0]);
    let y = (centre[1] - bike.bike[1]) / (bike.bike[3] - bike.bike[1]);
    let inside = (-0.05..=1.05).contains(&x) && (-0.05..=1.05).contains(&y);
    let features = [
        1.0,
        (win.votes / total).min(1.0),
        win.votes.min(8.0) / 8.0,
        win.votes.min(2.0) / 2.0,
        odds(win.conf),
        odds(win.low),
        yes(win.conf >= 0.99),
        (looks.len() as f32).min(4.0) / 4.0,
        yes(looks.len() >= 2),
        same.iter().map(|s| s.found).fold(0.0, f32::max),
        yes(!bike.bike_seen),
        bike_size,
        bike_size * bike_size,
        size,
        size * size,
        yes(inside),
        (y - 0.35).abs(),
        (x - 0.5).abs(),
        bike.score,
        yes(digits == 1),
        yes(digits == 3),
        ((width / height.max(1.0) / digits as f32).max(0.1) / 0.6).ln().abs(),
        wide_agrees,
        yes(part_of_longer),
        yes(letters_around),
        yes(at_edge),
        runner_up.min(1.0),
        yes(percent),
        same.iter().map(|s| s.contrast).fold(0.0, f32::max).min(80.0) / 80.0,
        on_plate,
    ];

    // 4. A number that is not on the start list but differs in one digit from exactly one
    //    that is: most likely that rider, but a person has the last word.
    let (mut number, mut corrected) = (number, false);
    if let Some(list) = rules.list.filter(|l| !l.contains(&number)) {
        if let Some(n) = list.unique_neighbor(&number) {
            if win.conf < CLEAR_READ || n.contains(number.as_str()) {
                debug_assert!(is_single_edit(n, &number));
                (number, corrected) = (n.to_string(), true);
            }
        }
    }
    Some(Plate { number, features, riders, quad: *q, text: win.text.clone(), conf: win.conf, corrected })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Rider;

    /// Two bikes side by side, each 400 pixels.
    fn two_riders() -> Reading {
        let rider = |x: f32| Rider { area: [x - 30.0, 170.0, x + 430.0, 830.0], bike: [x, 400.0, x + 400.0, 800.0], size: 400.0, score: 0.9, bike_seen: true };
        Reading { width: 1600, height: 1067, riders: vec![rider(200.0), rider(900.0)], spots: vec![] }
    }

    /// A box with the number plate of rider `r`, read as `texts` (one per crop).
    fn plate_of(r: u8, look: u8, conf: f32, texts: [&str; 4]) -> Spot {
        let x = if r == 0 { 370.0 } else { 1070.0 };
        let quad = [[x, 510.0], [x + 70.0, 510.0], [x + 70.0, 560.0], [x, 560.0]];
        let reads = [Crop::Base, Crop::Padded, Crop::Wide, Crop::Tight].into_iter().zip(texts).map(|(c, t)| (c, Read { text: t.into(), conf, low: conf })).collect();
        Spot { rider: r, look, found: 0.8, quad, contrast: 70.0, plate: 4.0, reads }
    }

    fn found(r: &Reading, rules: &Rules) -> Vec<(String, f32)> {
        numbers(r, rules).into_iter().map(|s| (s.number, s.p)).collect()
    }

    #[test]
    fn both_riders_in_a_photo_are_found() {
        let mut r = two_riders();
        for look in 0..2 {
            r.spots.push(plate_of(0, look, 0.999, ["67"; 4]));
            r.spots.push(plate_of(1, look, 0.999, ["68"; 4]));
        }
        let mut n = numbers(&r, &Rules::default());
        assert!(n.iter().all(|s| s.p > 0.85), "{n:?}");
        n.sort_by(|a, b| a.number.cmp(&b.number));
        assert_eq!(n.iter().map(|s| (s.number.as_str(), s.riders.as_slice())).collect::<Vec<_>>(), [("67", &[0u8][..]), ("68", &[1])]);
        // What is kept on disk gives the same answer.
        let mut kept = r.clone();
        kept.spots.push(Spot { reads: vec![(Crop::Base, Read { text: "MONSTER".into(), conf: 0.9, low: 0.9 })], quad: [[0.0, 0.0], [50.0, 0.0], [50.0, 20.0], [0.0, 20.0]], ..r.spots[0].clone() });
        keep_numbers_only(&mut kept);
        assert_eq!(found(&kept, &Rules::default()), found(&r, &Rules::default()));
        assert_eq!(kept.spots.len(), 4);
    }

    #[test]
    fn a_vague_number_scores_low() {
        let mut r = two_riders();
        r.spots.push(plate_of(0, 0, 0.45, ["67", "57", "B7", "61"]));
        assert!(found(&r, &Rules::default())[0].1 < 0.5);
    }

    #[test]
    fn a_number_that_is_not_on_a_plate_does_not_count() {
        // A clear 2, but on a glove; and the same number on the plate as well.
        let mut r = two_riders();
        r.spots.push(Spot { plate: -3.0, ..plate_of(0, 0, 0.999, ["2"; 4]) });
        assert!(found(&r, &Rules::default()).is_empty());
        let list = StartList::parse("2 18");
        assert!(found(&r, &Rules { letters: false, list: Some(&list) }).is_empty(), "nor when it is on the start list");
        r.spots.push(plate_of(1, 0, 0.999, ["67"; 4]));
        assert_eq!(numbers(&r, &Rules::default()).iter().map(|s| s.number.as_str()).collect::<Vec<_>>(), ["67"]);
        // Kept on disk all the same: the rule may change, the reading does not.
        keep_numbers_only(&mut r);
        assert_eq!(r.spots.len(), 2);
    }

    #[test]
    fn a_number_that_was_cut_off_is_completed() {
        let mut r = two_riders();
        r.spots.push(plate_of(0, 0, 0.99, ["14", "414", "414", "14"]));
        assert_eq!(numbers(&r, &Rules::default())[0].number, "414");
    }

    #[test]
    fn the_start_list_helps_but_does_not_overrule_a_clear_plate() {
        let list = StartList::parse("18 42 7");
        let rules = Rules { letters: false, list: Some(&list) };
        let mut r = two_riders();
        // Hard to read, one digit off: probably 18, but a person decides.
        r.spots.push(plate_of(0, 0, 0.8, ["16"; 4]));
        let n = found(&r, &rules);
        assert_eq!(n[0].0, "18");
        assert!(n[0].1 <= CORRECTED_MAX);
        // Clearly 16: a late entry, or a mistake in the list. It is as clear as without a list,
        // but a person decides here as well.
        r.spots[0] = plate_of(0, 0, 0.999, ["16"; 4]);
        let (with, without) = (found(&r, &rules), found(&r, &Rules::default()));
        assert_eq!(with[0].0, "16");
        assert!((with[0].1 - unlisted(without[0].1)).abs() < 1e-4 && with[0].1 <= UNLISTED_MAX, "{with:?} {without:?}");
        // Unless one of the reads was of a number on the list.
        r.spots[0] = plate_of(0, 0, 0.999, ["16", "16", "18", "16"]);
        assert_eq!(found(&r, &rules)[0].0, "18");
        // A listed number is surer than without a list.
        r.spots[0] = plate_of(0, 0, 0.9, ["42"; 4]);
        assert!(found(&r, &rules)[0].1 > found(&r, &Rules::default())[0].1);
    }

    #[test]
    fn looking_stops_when_it_is_certain_or_hopeless() {
        let rules = Rules::default();
        let mut r = two_riders();
        r.spots.push(plate_of(0, 0, 0.999, ["67"; 4]));
        let p = found(&r, &rules)[0].1;
        assert_eq!(done_riders(&r, &rules, p - 0.01, 2), [0], "two looks are too few to give up on the other rider");
        assert_eq!(done_riders(&r, &rules, p - 0.01, 3), [0, 1]);
        assert_eq!(done_riders(&r, &rules, 0.9999, 3), [1], "67 needs another look");
    }

    #[test]
    fn a_part_of_a_number_is_not_another_rider() {
        let both = |long: &str, part: &str, apart: bool| {
            let mut r = two_riders();
            if !apart {
                // The same bike, found twice.
                r.riders[1].bike = [r.riders[0].bike[0] + 60.0, r.riders[0].bike[1], r.riders[0].bike[2] + 60.0, r.riders[0].bike[3]];
            }
            for look in 0..2 {
                r.spots.push(plate_of(0, look, 0.999, [long; 4]));
                r.spots.push(plate_of(1, look, 0.999, [part; 4]));
            }
            let n = found(&r, &Rules::default());
            [long, part].map(|w| n.iter().find(|(n, _)| n == w).unwrap().1)
        };
        let [whole, part] = both("414", "14", false);
        assert!(whole > 0.85 && part < 0.4, "{whole} {part}");
        // 242 and 42 next to each other are two riders.
        let [whole, part] = both("242", "42", true);
        assert!(whole > 0.85 && part > 0.85, "{whole} {part}");
        // A loose digit is nearly always a piece of a number.
        let [whole, part] = both("236", "3", true);
        assert!(whole > 0.85 && part < 0.4, "{whole} {part}");
    }
}

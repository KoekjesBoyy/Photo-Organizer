//! What the photos of a race tell about each other.
//!
//! * A number that was read clearly again and again takes part in the race: a vague read of
//!   it is more likely to be right. One that nobody else saw in a whole race is suspicious.
//! * In a burst the plate is often readable in some of the photos only. The others get the
//!   number as well, but only when it cannot be anyone else: riders follow each other closely
//!   and a photo in the wrong folder is worse than one a person has to look at.

use std::collections::HashMap;

use crate::plate::{PlateAnalysis, PlateStatus, Reason};

/// Read with this certainty a number counts as seen.
const CLEAR: f32 = 0.9;
/// Seen in this many moments, a number takes part.
const REGULAR: usize = 3;
/// Sightings within this time (ms) are one moment.
const MOMENT: i64 = 5000;
/// This many clear photos make a whole race, in which everyone is seen more than once.
const WHOLE_RACE: usize = 300;
/// What that is worth, in log-odds.
const TAKES_PART: f32 = 1.0;
const NOBODY_ELSE_SAW_IT: f32 = -1.0;

/// Times in ms. Between two photos of the same rider, frames are at most this far apart ...
const LINK: i64 = 1000;
const BETWEEN: i64 = 3000;
/// ... and next to only one of them the camera must have kept on shooting.
const NEXT_FRAME: i64 = 400;
const BESIDE: i64 = 1500;
/// From one frame to the next the rider stays about as large and in about the same place.
const SIZE_CHANGE: f32 = 1.5;
const PLACE_CHANGE: f32 = 0.25;
/// A frame whose own best guess is another number with this probability does not join in.
const CONTRADICTS: f32 = 0.33;

/// One photo as the others see it.
pub struct Frame<'a> {
    /// When it was taken, in ms; `None` when the camera did not write that down, or the photo
    /// is damaged.
    pub time: Option<i64>,
    /// The main rider: left, top, right, bottom as shares of the photo.
    pub subject: Option<[f32; 4]>,
    /// Size of the photo in pixels.
    pub size: (u32, u32),
    pub analysis: &'a mut PlateAnalysis,
}

/// Use what the whole race shows. For photos sorted without a start list; the frames are in
/// order of time. Returns how many photos were decided differently.
pub fn learn_numbers(frames: &mut [Frame], threshold: f32) -> usize {
    let mut seen: HashMap<String, (usize, Option<i64>)> = HashMap::new();
    let mut clear_photos = 0;
    for f in frames.iter() {
        let mut clear = false;
        for c in f.analysis.candidates.iter().filter(|c| c.score >= CLEAR) {
            clear = true;
            let s = seen.entry(c.number.clone()).or_insert((0, None));
            if !matches!((f.time, s.1), (Some(t), Some(last)) if t - last < MOMENT) {
                s.0 += 1;
            }
            s.1 = f.time.or(s.1);
        }
        clear_photos += usize::from(clear);
    }

    let mut changed = 0;
    for f in frames {
        let a = &mut *f.analysis;
        let mut touched = false;
        for c in &mut a.candidates {
            let times = seen.get(&c.number).map_or(0, |s| s.0);
            let by_others = if c.score >= CLEAR { times.saturating_sub(1) } else { times };
            let shift = if times >= REGULAR {
                TAKES_PART
            } else if by_others == 0 && clear_photos >= WHOLE_RACE {
                NOBODY_ELSE_SAW_IT
            } else {
                continue;
            };
            let odds = c.score / (1.0 - c.score).max(1e-4) * shift.exp();
            c.score = odds / (1.0 + odds);
            touched = true;
        }
        if touched {
            let before = std::mem::take(&mut a.numbers);
            a.candidates.sort_by(|x, y| y.score.total_cmp(&x.score));
            a.decide(threshold);
            changed += usize::from(a.numbers != before);
        }
    }
    changed
}

/// Give the unknown photos of a burst its number. The frames are in order of time. Returns
/// how many photos got one.
pub fn share_numbers(frames: &mut [Frame]) -> usize {
    let given: Vec<Option<(String, f32)>> = (0..frames.len())
        .map(|i| {
            if frames[i].analysis.status != PlateStatus::Unknown {
                return None;
            }
            let (before, after) = (nearest(frames, i, -1), nearest(frames, i, 1));
            let (number, confidence) = match (before, after) {
                (Near::Rider(a), Near::Rider(b)) if a.number == b.number => (a.number, a.confidence.min(b.confidence)),
                (Near::Rider(n), Near::Nobody) | (Near::Nobody, Near::Rider(n)) if n.beside => (n.number, n.confidence),
                _ => return None,
            };
            let own = frames[i].analysis.candidates.first();
            let contradicts = own.is_some_and(|c| c.score >= CONTRADICTS && !number.contains(c.number.as_str()));
            (!contradicts).then(|| (number.to_string(), 0.9 * confidence))
        })
        .collect();
    let mut changed = 0;
    for (f, g) in frames.iter_mut().zip(given) {
        if let Some((number, confidence)) = g {
            f.analysis.set(vec![number], confidence, Reason::Burst);
            changed += 1;
        }
    }
    changed
}

struct Neighbour<'a> {
    number: &'a str,
    confidence: f32,
    /// The camera kept on shooting from there to here.
    beside: bool,
}

enum Near<'a> {
    Rider(Neighbour<'a>),
    Nobody,
    /// A known photo that says nothing about this one, or someone else came into view.
    Blocked,
}

/// The first known photo before (`step` -1) or after (1) frame `i` in the same burst.
fn nearest<'a>(frames: &'a [Frame], i: usize, step: isize) -> Near<'a> {
    let Some(start) = frames[i].time else { return Near::Nobody };
    let mut beside = true;
    let mut here = i;
    loop {
        let Some(next) = here.checked_add_signed(step).filter(|n| *n < frames.len()) else { return Near::Nobody };
        let (Some(a), Some(b)) = (frames[here].time, frames[next].time) else { return Near::Nobody };
        let total = (b - start).abs();
        if (b - a).abs() > LINK || total > BETWEEN {
            return Near::Nobody;
        }
        beside &= (b - a).abs() <= NEXT_FRAME && total <= BESIDE;
        if !alike(frames[here].subject, frames[next].subject) {
            return Near::Blocked;
        }
        let f = &frames[next];
        if f.analysis.status != PlateStatus::Unknown {
            return match number_of_subject(f) {
                Some(number) => Near::Rider(Neighbour { number, confidence: f.analysis.confidence, beside }),
                None => Near::Blocked,
            };
        }
        here = next;
    }
}

/// The number of the main rider, when that is the only number in the photo.
fn number_of_subject<'a>(f: &'a Frame) -> Option<&'a str> {
    let [number] = f.analysis.numbers.as_slice() else { return None };
    let c = f.analysis.candidates.iter().find(|c| c.number == *number)?;
    let s = f.subject?;
    let x = c.quad.iter().map(|p| p[0]).sum::<f32>() / 4.0 / f.size.0 as f32;
    let y = c.quad.iter().map(|p| p[1]).sum::<f32>() / 4.0 / f.size.1 as f32;
    (x >= s[0] && x <= s[2] && y >= s[1] && y <= s[3]).then_some(number.as_str())
}

fn alike(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    let size = |r: [f32; 4]| ((r[2] - r[0]) * (r[3] - r[1])).max(1e-6).sqrt();
    let ratio = size(a) / size(b);
    let moved = |i: usize| ((a[i] + a[i + 2]) - (b[i] + b[i + 2])).abs() / 2.0;
    ratio < SIZE_CHANGE && ratio > 1.0 / SIZE_CHANGE && moved(0) < PLACE_CHANGE && moved(1) < PLACE_CHANGE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plate::ScoredCandidate;

    const CENTRE: Option<[f32; 4]> = Some([0.3, 0.3, 0.7, 0.8]);

    /// A photo with these guesses, decided at 0.87.
    fn seen(guesses: &[(&str, f32)]) -> PlateAnalysis {
        let quad = [[480.0, 480.0], [520.0, 480.0], [520.0, 520.0], [480.0, 520.0]];
        let candidates = guesses.iter().map(|(n, s)| ScoredCandidate { number: n.to_string(), score: *s, quad, source_text: n.to_string(), conf: *s }).collect();
        let mut a = PlateAnalysis { candidates, ..PlateAnalysis::unknown() };
        a.decide(0.87);
        a
    }

    fn frames<'a>(photos: &'a mut [(Option<i64>, Option<[f32; 4]>, PlateAnalysis)]) -> Vec<Frame<'a>> {
        photos.iter_mut().map(|(time, subject, analysis)| Frame { time: *time, subject: *subject, size: (1000, 1000), analysis }).collect()
    }

    /// Numbers after [`share_numbers`] of photos taken at these times (ms).
    fn share(photos: &[(i64, &[(&str, f32)])]) -> Vec<String> {
        let mut p: Vec<_> = photos.iter().map(|(t, g)| (Some(*t), CENTRE, seen(g))).collect();
        share_numbers(&mut frames(&mut p));
        p.iter().map(|x| x.2.numbers.join("+")).collect()
    }

    #[test]
    fn a_burst_shares_its_number() {
        assert_eq!(share(&[(0, &[("67", 0.95)]), (120, &[]), (240, &[("6", 0.4)]), (360, &[("67", 0.5)])]), ["67", "67", "67", "67"]);
        // Slower, but the same rider before and after.
        assert_eq!(share(&[(0, &[("67", 0.95)]), (900, &[]), (1800, &[("67", 0.9)])]), ["67", "67", "67"]);
        let mut p = [(Some(0), CENTRE, seen(&[("67", 0.95)])), (Some(100), CENTRE, seen(&[]))];
        share_numbers(&mut frames(&mut p));
        assert_eq!((p[1].2.reason, p[1].2.status), (Reason::Burst, PlateStatus::Sorted));
        assert!((p[1].2.confidence - 0.855).abs() < 1e-5);
    }

    #[test]
    fn a_number_does_not_jump_to_the_next_rider() {
        // The next one passes a second later.
        assert_eq!(share(&[(0, &[("67", 0.95)]), (900, &[])]), ["67", ""]);
        // Someone else before and after.
        assert_eq!(share(&[(0, &[("67", 0.95)]), (100, &[]), (200, &[("68", 0.95)])]), ["67", "", "68"]);
        // It looks like another number itself.
        assert_eq!(share(&[(0, &[("67", 0.95)]), (100, &[("12", 0.5)]), (200, &[("67", 0.95)])]), ["67", "", "67"]);
        // Which of the two is it?
        assert_eq!(share(&[(0, &[("67", 0.95), ("68", 0.95)]), (100, &[])]), ["67+68", ""]);
        // Too long after.
        let long: Vec<(i64, &[(&str, f32)])> = (0..8).map(|i| (i * 300, if i == 0 { &[("67", 0.95)][..] } else { &[] })).collect();
        assert_eq!(share(&long).iter().filter(|n| *n == "67").count(), 6);
        // Another place in the photo, another size, no rider at all, no time, only a file time.
        for (time, subject) in [(Some(100), Some([0.0, 0.3, 0.3, 0.8])), (Some(100), Some([0.45, 0.5, 0.6, 0.65])), (Some(100), None), (None, CENTRE)] {
            let mut p = [(Some(0), CENTRE, seen(&[("67", 0.95)])), (time, subject, seen(&[]))];
            assert_eq!(share_numbers(&mut frames(&mut p)), 0, "{time:?} {subject:?}");
        }
        // 67 is the one in the background, not the main rider.
        let mut p = [(Some(0), Some([0.6, 0.3, 1.0, 0.8]), seen(&[("67", 0.95)])), (Some(100), Some([0.6, 0.3, 1.0, 0.8]), seen(&[]))];
        assert_eq!(share_numbers(&mut frames(&mut p)), 0);
    }

    #[test]
    fn a_regular_number_is_believed_sooner() {
        let clear = |n: &str, t: i64| (Some(t), CENTRE, seen(&[(n, 0.95)]));
        let mut p = vec![clear("67", 0), clear("67", 60_000), clear("67", 120_000), (Some(200_000), CENTRE, seen(&[("67", 0.75)])), (Some(300_000), CENTRE, seen(&[("12", 0.75)]))];
        assert_eq!(learn_numbers(&mut frames(&mut p), 0.87), 1);
        assert_eq!(p[3].2.numbers, ["67"]);
        assert!(p[4].2.numbers.is_empty(), "12 was never seen clearly");
        // Three photos of one burst are one moment.
        let mut p = vec![clear("67", 0), clear("67", 100), clear("67", 200), (Some(200_000), CENTRE, seen(&[("67", 0.75)]))];
        assert_eq!(learn_numbers(&mut frames(&mut p), 0.87), 0);
    }

    #[test]
    fn a_number_nobody_else_saw_is_doubted_in_a_whole_race() {
        let race = |n: i64| -> Vec<_> { (0..n).map(|i| (Some(i * 60_000), CENTRE, seen(&[(["7", "18", "42"][i as usize % 3], 0.95)]))).collect() };
        let mut p = race(400);
        p.push((Some(99_000_000), CENTRE, seen(&[("977", 0.9)])));
        learn_numbers(&mut frames(&mut p), 0.87);
        assert!(p[400].2.numbers.is_empty());
        assert_eq!(p[400].2.candidates[0].number, "977", "it is still suggested");
        // In a small set that says nothing.
        let mut p = race(30);
        p.push((Some(99_000_000), CENTRE, seen(&[("977", 0.9)])));
        learn_numbers(&mut frames(&mut p), 0.87);
        assert_eq!(p[30].2.numbers, ["977"]);
    }
}

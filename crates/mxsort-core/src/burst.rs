//! Burst grouping: photos taken within `gap_secs` of each other (by EXIF time) form a
//! burst; an unknown frame inherits the burst's number when the confident frames agree.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime};

use crate::plate::{PlateAnalysis, PlateStatus, Reason};

/// An unknown frame whose top candidate is another number with at least this score
/// contradicts the burst and keeps its own (unknown) status. A fixed value: it must not
/// grow with the strictness threshold, or a higher strictness would let *more* frames
/// inherit (0.33 = half the default threshold, so the default behaviour is unchanged).
pub const BURST_CONTRADICTION_SCORE: f32 = 0.33;

/// Time information of one photo.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoMeta {
    pub path: PathBuf,
    /// Capture time (EXIF `DateTimeOriginal`, else `DateTime`, else the file's modified
    /// time), with sub-seconds folded in. `None` only when nothing at all is available.
    pub timestamp: Option<NaiveDateTime>,
    /// EXIF `SubSecTimeOriginal` in milliseconds, when present.
    pub subsec: Option<u32>,
    /// `true` when the time came from EXIF, `false` for the file-time fallback.
    pub from_exif: bool,
}

impl PhotoMeta {
    /// Read the file and extract its time.
    pub fn read(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => Self::from_bytes(path, &bytes),
            Err(_) => Self::from_bytes(path, &[]),
        }
    }

    /// Extract the time from an already loaded file.
    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Self {
        if let Some((ts, subsec)) = exif_datetime(bytes) {
            let ts = match subsec {
                Some(ms) => ts + chrono::Duration::milliseconds(ms as i64),
                None => ts,
            };
            return Self { path: path.to_path_buf(), timestamp: Some(ts), subsec, from_exif: true };
        }
        let modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| DateTime::<Local>::from(t).naive_local());
        Self { path: path.to_path_buf(), timestamp: modified, subsec: None, from_exif: false }
    }

    /// Unix time in milliseconds (the naive time is taken as UTC — only differences matter).
    pub fn millis(&self) -> Option<i64> {
        self.timestamp.map(|t| t.and_utc().timestamp_millis())
    }

    /// `YYYY-MM-DDTHH:MM:SS.mmm` (no zone), for manifests and the UI.
    pub fn timestamp_string(&self) -> Option<String> {
        self.timestamp.map(format_timestamp)
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

pub fn format_timestamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3f").to_string()
}

/// Parse a timestamp written by [`format_timestamp`] (also accepts EXIF-style strings).
pub fn parse_timestamp(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y:%m:%d %H:%M:%S"))
        .ok()
}

/// EXIF `DateTimeOriginal` (fallback `DateTime`) and `SubSecTimeOriginal` in milliseconds.
pub fn exif_datetime(bytes: &[u8]) -> Option<(NaiveDateTime, Option<u32>)> {
    if bytes.is_empty() {
        return None;
    }
    let exif = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)).ok()?;
    let field = exif
        .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
        .or_else(|| exif.get_field(exif::Tag::DateTime, exif::In::PRIMARY))?;
    let text = match &field.value {
        exif::Value::Ascii(v) => v.first().map(|b| String::from_utf8_lossy(b).trim_matches(char::from(0)).trim().to_string())?,
        _ => return None,
    };
    let ts = NaiveDateTime::parse_from_str(&text, "%Y:%m:%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S"))
        .ok()?;
    let subsec = exif.get_field(exif::Tag::SubSecTimeOriginal, exif::In::PRIMARY).and_then(|f| match &f.value {
        exif::Value::Ascii(v) => v.first().map(|b| String::from_utf8_lossy(b).trim().to_string()),
        _ => None,
    });
    let subsec = subsec.and_then(|s| parse_subsec_millis(&s));
    Some((ts, subsec))
}

/// `"12"` -> 120 ms, `"123"` -> 123 ms, `"1234"` -> 123 ms.
fn parse_subsec_millis(s: &str) -> Option<u32> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let mut padded = digits;
    padded.truncate(3);
    while padded.len() < 3 {
        padded.push('0');
    }
    padded.parse().ok()
}

/// Indices of `metas` sorted by (timestamp, file name); photos without a timestamp last.
pub fn time_order(metas: &[PhotoMeta]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..metas.len()).collect();
    idx.sort_by(|&a, &b| {
        let (ma, mb) = (&metas[a], &metas[b]);
        match (ma.timestamp, mb.timestamp) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| ma.file_name().cmp(&mb.file_name())),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => ma.file_name().cmp(&mb.file_name()),
        }
    });
    idx
}

/// Group photos into bursts: after sorting by (timestamp, file name), consecutive photos
/// whose EXIF capture times are at most `gap_secs` apart share a group. Photos without a
/// timestamp, and photos whose time is only the file's modified time (no EXIF: exports,
/// messenger downloads, bulk copies — written seconds apart without being a burst, and
/// with 2 s granularity on FAT cards), form single-photo groups. Returns groups of
/// indices into `metas`.
pub fn group_by_time(metas: &[PhotoMeta], gap_secs: f64) -> Vec<Vec<usize>> {
    let order = time_order(metas);
    let gap_ms = (gap_secs.max(0.0) * 1000.0).round() as i64;
    let mut groups: Vec<Vec<usize>> = Vec::new();
    // The open burst: (index into `groups`, time of its latest frame). Frames without an
    // EXIF time get a group of their own and leave the open burst untouched.
    let mut current: Option<(usize, i64)> = None;
    for i in order {
        match metas[i].millis().filter(|_| metas[i].from_exif) {
            Some(t) => match current {
                Some((g, p)) if t - p <= gap_ms => {
                    groups[g].push(i);
                    current = Some((g, t));
                }
                _ => {
                    groups.push(vec![i]);
                    current = Some((groups.len() - 1, t));
                }
            },
            None => groups.push(vec![i]),
        }
    }
    groups
}

/// Let unknown frames inherit the number set of their burst.
///
/// A group qualifies when it has at least one confident (`Sorted`/`Multi`) frame and all
/// confident frames carry the identical number set. An unknown frame inherits when
///
/// * a confident frame lies within `gap_secs` of it (a burst may chain over a long
///   stream of frames — a train of riders, continuous fire at the gate — but a number
///   only travels as far as the gap that defines a burst), and
/// * its own top candidate is absent, equal to one of those numbers, or scores below
///   [`BURST_CONTRADICTION_SCORE`].
///
/// Inherited frames get `reason = Burst` and `confidence = 0.9 * min(confidence of the
/// confident frames)`. Returns how many frames changed.
pub fn propagate(groups: &[Vec<usize>], metas: &[PhotoMeta], analyses: &mut [PlateAnalysis], gap_secs: f64) -> usize {
    let gap_ms = (gap_secs.max(0.0) * 1000.0).round() as i64;
    let mut changed = 0;
    for group in groups {
        if group.len() < 2 {
            continue;
        }
        let mut numbers: Option<Vec<String>> = None;
        let mut min_conf = f32::MAX;
        let mut agree = true;
        let mut confident_times: Vec<i64> = Vec::new();
        for &i in group {
            let a = &analyses[i];
            if a.status == PlateStatus::Unknown {
                continue;
            }
            let mut set = a.numbers.clone();
            set.sort();
            match &numbers {
                None => numbers = Some(set),
                Some(n) if *n != set => {
                    agree = false;
                    break;
                }
                _ => {}
            }
            min_conf = min_conf.min(a.confidence);
            if let Some(t) = metas.get(i).and_then(PhotoMeta::millis) {
                confident_times.push(t);
            }
        }
        let Some(numbers) = numbers else { continue };
        if !agree || numbers.is_empty() {
            continue;
        }
        for &i in group {
            let a = &mut analyses[i];
            if a.status != PlateStatus::Unknown {
                continue;
            }
            let near_confident = match metas.get(i).and_then(PhotoMeta::millis) {
                Some(t) => confident_times.iter().any(|c| (t - c).abs() <= gap_ms),
                None => false,
            };
            if !near_confident {
                continue;
            }
            let compatible = match a.candidates.first() {
                None => true,
                // The raw score: a clearly read other number contradicts the burst even
                // when the plate guards (confidence band, frame edge, lone digit) have
                // demoted it below the sorting threshold.
                Some(c) => numbers.contains(&c.number) || c.raw_score < BURST_CONTRADICTION_SCORE,
            };
            if !compatible {
                continue;
            }
            a.numbers = numbers.clone();
            a.status = if numbers.len() > 1 { PlateStatus::Multi } else { PlateStatus::Sorted };
            a.reason = Reason::Burst;
            a.confidence = (min_conf * 0.9).clamp(0.0, 1.0);
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plate::ScoredCandidate;
    use chrono::NaiveDate;

    fn meta(name: &str, secs: Option<f64>) -> PhotoMeta {
        let base = NaiveDate::from_ymd_opt(2026, 9, 8).unwrap().and_hms_opt(12, 0, 0).unwrap();
        PhotoMeta {
            path: PathBuf::from(name),
            timestamp: secs.map(|s| base + chrono::Duration::milliseconds((s * 1000.0) as i64)),
            subsec: None,
            from_exif: true,
        }
    }

    fn sorted(numbers: &[&str], conf: f32) -> PlateAnalysis {
        PlateAnalysis {
            candidates: Vec::new(),
            numbers: numbers.iter().map(|s| s.to_string()).collect(),
            confidence: conf,
            status: if numbers.len() > 1 { PlateStatus::Multi } else { PlateStatus::Sorted },
            reason: Reason::Ocr,
        }
    }

    fn unknown(top: Option<(&str, f32)>) -> PlateAnalysis {
        let mut a = PlateAnalysis::unknown();
        if let Some((n, s)) = top {
            a.candidates.push(ScoredCandidate {
                number: n.into(),
                score: s,
                raw_score: s,
                quad: [[0.0; 2]; 4],
                source_text: n.into(),
                conf: s,
                hits: vec![0],
            });
        }
        a
    }

    #[test]
    fn grouping_by_gap_and_name() {
        let metas = vec![
            meta("c.jpg", Some(0.0)),
            meta("a.jpg", Some(0.0)),
            meta("d.jpg", Some(1.5)),
            meta("e.jpg", Some(3.0)),
            meta("f.jpg", Some(10.0)),
            meta("z.jpg", None),
            meta("y.jpg", None),
        ];
        let g = group_by_time(&metas, 2.0);
        assert_eq!(g, vec![vec![1, 0, 2, 3], vec![4], vec![6], vec![5]]);
        let g = group_by_time(&metas, 0.0);
        assert_eq!(g[0], vec![1, 0]);
    }

    #[test]
    fn file_time_fallback_never_forms_a_burst() {
        // Four exports written within a second of each other, no EXIF: not a burst.
        let mut metas: Vec<PhotoMeta> = (0..4).map(|i| meta(&format!("e{i}.jpg"), Some(i as f64 * 0.3))).collect();
        for m in &mut metas {
            m.from_exif = false;
        }
        // ... and two real camera frames around them.
        metas.push(meta("cam1.jpg", Some(0.1)));
        metas.push(meta("cam2.jpg", Some(0.6)));
        let g = group_by_time(&metas, 2.0);
        let camera_group = g.iter().find(|g| g.contains(&4)).unwrap();
        assert_eq!(camera_group, &vec![4, 5], "only the EXIF-timed frames group");
        assert!(g.iter().filter(|g| g.len() == 1).count() == 4, "every export is its own group");
    }

    #[test]
    fn propagation_rules() {
        // group 0: two sorted "18" + unknown with no candidate -> inherits
        // group 1: sorted 18 and sorted 42 disagree -> nothing
        // group 2: sorted 18 + unknown whose top is a strong "42" -> stays unknown
        // group 3: sorted 18 + unknown whose top is a weak "42" -> inherits
        // group 4: multi [18, 42] + unknown top "18" -> inherits multi
        // group 5: only unknowns -> nothing
        let mut analyses = vec![
            sorted(&["18"], 0.9),
            sorted(&["18"], 0.8),
            unknown(None),
            sorted(&["18"], 0.9),
            sorted(&["42"], 0.9),
            unknown(None),
            sorted(&["18"], 0.9),
            unknown(Some(("42", 0.5))),
            sorted(&["18"], 0.9),
            unknown(Some(("42", 0.2))),
            sorted(&["42", "18"], 0.7),
            unknown(Some(("18", 0.6))),
            unknown(None),
            unknown(None),
        ];
        // every frame 0.5 s after the previous one of its group
        let metas: Vec<PhotoMeta> = (0..analyses.len()).map(|i| meta(&format!("{i}.jpg"), Some(i as f64 * 0.5))).collect();
        let groups = vec![
            vec![0, 1, 2],
            vec![3, 4, 5],
            vec![6, 7],
            vec![8, 9],
            vec![10, 11],
            vec![12, 13],
        ];
        let n = propagate(&groups, &metas, &mut analyses, 2.0);
        assert_eq!(n, 3);
        assert_eq!(analyses[2].status, PlateStatus::Sorted);
        assert_eq!(analyses[2].numbers, vec!["18"]);
        assert_eq!(analyses[2].reason, Reason::Burst);
        assert!((analyses[2].confidence - 0.72).abs() < 1e-6);
        assert_eq!(analyses[5].status, PlateStatus::Unknown);
        assert_eq!(analyses[7].status, PlateStatus::Unknown);
        assert_eq!(analyses[9].status, PlateStatus::Sorted);
        assert_eq!(analyses[11].status, PlateStatus::Multi);
        assert_eq!(analyses[11].numbers, vec!["18", "42"]);
        assert_eq!(analyses[12].status, PlateStatus::Unknown);
        // the confident frames are untouched
        assert_eq!(analyses[0].reason, Reason::Ocr);
    }

    #[test]
    fn a_number_travels_no_further_than_the_gap() {
        // A 10 s stream at 1 fps: one confident frame at t=0, everything else unknown.
        let metas: Vec<PhotoMeta> = (0..11).map(|i| meta(&format!("{i}.jpg"), Some(i as f64))).collect();
        let mut analyses: Vec<PlateAnalysis> = (0..11).map(|i| if i == 0 { sorted(&["18"], 0.9) } else { unknown(None) }).collect();
        let groups = group_by_time(&metas, 2.0);
        assert_eq!(groups.len(), 1, "consecutive gaps of 1 s chain into one group");
        let n = propagate(&groups, &metas, &mut analyses, 2.0);
        assert_eq!(n, 2, "only the frames within 2 s of the confident one inherit");
        assert_eq!(analyses[1].status, PlateStatus::Sorted);
        assert_eq!(analyses[2].status, PlateStatus::Sorted);
        assert_eq!(analyses[3].status, PlateStatus::Unknown);
        assert_eq!(analyses[10].status, PlateStatus::Unknown);

        // A second confident frame later in the stream extends the reach around itself.
        let mut analyses: Vec<PlateAnalysis> = (0..11).map(|i| if i == 0 || i == 6 { sorted(&["18"], 0.9) } else { unknown(None) }).collect();
        let n = propagate(&groups, &metas, &mut analyses, 2.0);
        assert_eq!(n, 6);
        assert_eq!(analyses[4].status, PlateStatus::Sorted);
        assert_eq!(analyses[9].status, PlateStatus::Unknown);
    }

    #[test]
    fn contradiction_tolerance_does_not_depend_on_strictness() {
        // top candidate 0.4 for another number: a contradiction at every strictness
        // (with the old 0.5 * threshold rule it inherited at strictness 100).
        let metas: Vec<PhotoMeta> = (0..2).map(|i| meta(&format!("{i}.jpg"), Some(i as f64 * 0.2))).collect();
        let groups = vec![vec![0, 1]];
        let mut analyses = vec![sorted(&["18"], 0.9), unknown(Some(("42", 0.4)))];
        assert_eq!(propagate(&groups, &metas, &mut analyses, 2.0), 0);
        assert_eq!(analyses[1].status, PlateStatus::Unknown);
        let mut analyses = vec![sorted(&["18"], 0.9), unknown(Some(("42", BURST_CONTRADICTION_SCORE - 0.01)))];
        assert_eq!(propagate(&groups, &metas, &mut analyses, 2.0), 1);
    }

    #[test]
    fn subsec_parsing_and_formatting() {
        assert_eq!(parse_subsec_millis("12"), Some(120));
        assert_eq!(parse_subsec_millis("123"), Some(123));
        assert_eq!(parse_subsec_millis("1239"), Some(123));
        assert_eq!(parse_subsec_millis(""), None);
        let t = NaiveDate::from_ymd_opt(2026, 9, 8).unwrap().and_hms_milli_opt(15, 30, 12, 340).unwrap();
        let s = format_timestamp(t);
        assert_eq!(s, "2026-09-08T15:30:12.340");
        assert_eq!(parse_timestamp(&s), Some(t));
        assert!(parse_timestamp("2026:09:08 15:30:12").is_some());
    }

    #[test]
    fn meta_falls_back_to_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.jpg");
        std::fs::write(&p, b"not a jpeg").unwrap();
        let m = PhotoMeta::read(&p);
        assert!(!m.from_exif);
        assert!(m.timestamp.is_some());
        assert!(m.timestamp_string().unwrap().len() >= 23);
    }
}

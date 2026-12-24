//! When a photo was taken.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime};

/// Time information of one photo.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoMeta {
    pub path: PathBuf,
    /// Capture time (EXIF `DateTimeOriginal`, else `DateTime`, else the file's modified
    /// time), with sub-seconds folded in. `None` only when nothing at all is available.
    pub timestamp: Option<NaiveDateTime>,
    /// `true` when the time came from EXIF, `false` for the file-time fallback.
    pub from_exif: bool,
}

/// The first part of a photo file: what the camera wrote about it is in there.
pub(crate) fn head(photo: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(photo).ok()?.take(256 * 1024).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// When a photo was taken, without reading all of it; `None` when the camera did not say.
pub fn taken(photo: &Path) -> Option<NaiveDateTime> {
    exif_datetime(&head(photo)?).map(|(t, _)| t)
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
            return Self { path: path.to_path_buf(), timestamp: Some(ts), from_exif: true };
        }
        let modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| DateTime::<Local>::from(t).naive_local());
        Self { path: path.to_path_buf(), timestamp: modified, from_exif: false }
    }

    /// Unix time in milliseconds (the naive time is taken as UTC — only differences matter).
    pub fn millis(&self) -> Option<i64> {
        self.timestamp.map(|t| t.and_utc().timestamp_millis())
    }

    /// What the clock of the camera said, `YYYY-MM-DDTHH:MM:SS.mmm` (no zone). `None` when
    /// only the date of the file is known: that may be the moment it was copied, and then a
    /// whole race would be one series.
    pub fn camera_time(&self) -> Option<String> {
        self.timestamp.filter(|_| self.from_exif).map(format_timestamp)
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn parts_of_a_second() {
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
    fn without_exif_the_time_of_the_file_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.jpg");
        std::fs::write(&p, b"no exif here").unwrap();
        let m = PhotoMeta::read(&p);
        assert!(m.timestamp.is_some() && !m.from_exif);
        assert_eq!(PhotoMeta::read(&dir.path().join("gone.jpg")).timestamp, None);
    }

    #[test]
    fn photos_are_put_in_order_of_time_and_name() {
        let at = |name: &str, s: Option<i64>| PhotoMeta {
            path: PathBuf::from(name),
            timestamp: s.map(|s| NaiveDate::from_ymd_opt(2026, 9, 8).unwrap().and_hms_opt(12, 0, 0).unwrap() + chrono::Duration::seconds(s)),
            from_exif: true,
        };
        let metas = [at("c.jpg", Some(3)), at("b.jpg", Some(0)), at("a.jpg", Some(0)), at("z.jpg", None), at("y.jpg", None)];
        assert_eq!(time_order(&metas), [2, 1, 0, 4, 3]);
    }
}

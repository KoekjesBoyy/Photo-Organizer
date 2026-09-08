//! Reviewing unknown photos after a run: listing them with candidates, crops and burst
//! neighbours, and assigning a number by hand (a move + manifest entry).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::burst::parse_timestamp;
use crate::fileops::{move_file, safe_folder_name};
use crate::manifest::{Entry, Manifest};
use crate::plate::Reason;
use crate::thumbs::{get_or_make_thumb, read_data_url, thumb_path, THUMB_SIDE};
use crate::types::{AssignResult, BurstNeighbor, Candidate, UnknownItem};

/// How many neighbours on each side appear in the burst strip.
pub const BURST_RADIUS: i32 = 3;

/// One photo of the run: its first entry (original location, time) and the entry that
/// currently says where it is (a manual assignment supersedes the run's own entry).
struct Photo<'a> {
    src: &'a str,
    first: &'a Entry,
    latest: &'a Entry,
}

/// Photos of a run in time order (timestamp, then file name), one per source file.
fn photos_in_time_order(m: &Manifest) -> Vec<Photo<'_>> {
    let mut order: Vec<&str> = Vec::new();
    let mut first: HashMap<&str, &Entry> = HashMap::new();
    let mut latest: HashMap<&str, &Entry> = HashMap::new();
    for e in &m.entries {
        let src = e.src.as_str();
        if !first.contains_key(src) {
            first.insert(src, e);
            latest.insert(src, e);
            order.push(src);
        } else if e.reason == Reason::Manual {
            latest.insert(src, e);
        }
    }
    let mut photos: Vec<Photo> = order.into_iter().map(|src| Photo { src, first: first[src], latest: latest[src] }).collect();
    photos.sort_by(|a, b| {
        let ta = a.first.timestamp.as_deref().and_then(parse_timestamp);
        let tb = b.first.timestamp.as_deref().and_then(parse_timestamp);
        let na = Path::new(a.src).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let nb = Path::new(b.src).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match (ta, tb) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| na.cmp(&nb)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => na.cmp(&nb),
        }
    });
    photos
}

fn small_thumb(output: &Path, run_id: &str, src: &str, current: &Path) -> Option<String> {
    let cache = thumb_path(output, run_id, Path::new(src), "t160");
    if let Some(url) = read_data_url(&cache) {
        return Some(url);
    }
    if !current.exists() {
        return None;
    }
    get_or_make_thumb(current, THUMB_SIDE, Some(&cache)).ok()
}

/// Unresolved unknown photos of a run that are still in the unknown folder, in time order.
pub fn list_unknowns(output: &Path, run_id: &str) -> Result<Vec<UnknownItem>> {
    let m = Manifest::load(output, run_id)?;
    let photos = photos_in_time_order(&m);
    let mut items = Vec::new();
    for (pos, p) in photos.iter().enumerate() {
        let e = p.latest;
        if e.number.is_some() || e.resolved {
            continue;
        }
        let file = Path::new(&e.dst);
        if !file.exists() {
            continue;
        }
        let candidates = e
            .candidates
            .iter()
            .enumerate()
            .map(|(i, c)| Candidate {
                number: c.number.clone(),
                score: c.score,
                crop: e.crop_paths.get(i).and_then(|p| read_data_url(Path::new(p))),
            })
            .collect();
        let mut burst = Vec::new();
        for offset in -BURST_RADIUS..=BURST_RADIUS {
            let j = pos as i64 + offset as i64;
            if j < 0 || j >= photos.len() as i64 {
                continue;
            }
            let n = &photos[j as usize];
            let current = Path::new(&n.latest.dst);
            burst.push(BurstNeighbor {
                file: n.latest.dst.clone(),
                number: n.latest.number.clone(),
                offset,
                thumb: small_thumb(output, run_id, n.src, current),
            });
        }
        items.push(UnknownItem {
            file: e.dst.clone(),
            name: file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            timestamp: e.timestamp.clone(),
            thumb: small_thumb(output, run_id, p.src, file),
            candidates,
            burst,
        });
    }
    Ok(items)
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Give an unknown photo a number (`Some`): it moves from the unknown folder to
/// `<output>/<number>/` and a manual entry is appended so undo restores the original
/// location. `None` marks the photo as reviewed and leaves it in the unknown folder.
/// `file` is the photo's current path (as listed by [`list_unknowns`]).
pub fn assign_photo(output: &Path, run_id: &str, file: &Path, number: Option<&str>) -> Result<AssignResult> {
    let mut m = Manifest::load(output, run_id)?;
    let idx = m
        .entries
        .iter()
        .rposition(|e| e.number.is_none() && !e.resolved && same_file(Path::new(&e.dst), file))
        .or_else(|| {
            // Fall back to the file name inside the unknown folder.
            let name = file.file_name()?;
            m.entries.iter().rposition(|e| {
                e.number.is_none() && !e.resolved && Path::new(&e.dst).file_name() == Some(name)
            })
        })
        .with_context(|| format!("{} is not an unresolved unknown photo of run {run_id}", file.display()))?;

    let number = number.map(|n| n.trim().to_ascii_uppercase()).filter(|n| !n.is_empty());
    let Some(number) = number else {
        m.entries[idx].resolved = true;
        m.save()?;
        return Ok(AssignResult { file: file.to_string_lossy().into_owned(), new_path: m.entries[idx].dst.clone(), number: None });
    };

    let current = PathBuf::from(&m.entries[idx].dst);
    if !current.exists() {
        bail!("{} no longer exists", current.display());
    }
    let dir = output.join(safe_folder_name(&number));
    let new_path = move_file(&current, &dir)?;
    let (src, op, timestamp) = {
        let e = &m.entries[idx];
        (e.src.clone(), e.op, e.timestamp.clone())
    };
    m.entries[idx].resolved = true;
    m.entries.push(Entry {
        src,
        dst: new_path.to_string_lossy().into_owned(),
        op,
        number: Some(number.clone()),
        confidence: 1.0,
        reason: Reason::Manual,
        candidates: Vec::new(),
        timestamp,
        crop_paths: Vec::new(),
        resolved: true,
        error: None,
    });
    m.stats.unknown = m.stats.unknown.saturating_sub(1);
    m.stats.sorted += 1;
    m.save()?;
    Ok(AssignResult { file: file.to_string_lossy().into_owned(), new_path: new_path.to_string_lossy().into_owned(), number: Some(number) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileops::undo;
    use crate::manifest::{Op, Stats};
    use crate::types::RunConfig;

    fn entry(src: &Path, dst: &Path, number: Option<&str>, ts: &str) -> Entry {
        Entry {
            src: src.to_string_lossy().into_owned(),
            dst: dst.to_string_lossy().into_owned(),
            op: Op::Move,
            number: number.map(str::to_string),
            confidence: 0.5,
            reason: if number.is_some() { Reason::Ocr } else { Reason::Unknown },
            candidates: vec![Candidate { number: "18".into(), score: 0.4, crop: None }],
            timestamp: Some(ts.into()),
            crop_paths: vec![],
            resolved: false,
            error: None,
        }
    }

    #[test]
    fn list_assign_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("src");
        let output = tmp.path().join("out");
        std::fs::create_dir_all(&source).unwrap();
        let mut cfg = RunConfig::default();
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-120000-0009", &cfg, "Onbekend");
        // three photos: p1 sorted 18 (t=1), p2 unknown (t=2), p3 unknown (t=3); files are tiny fakes
        let mut files = Vec::new();
        for (i, (num, ts)) in [(Some("18"), "2026-09-08T12:00:01.000"), (None, "2026-09-08T12:00:02.000"), (None, "2026-09-08T12:00:03.000")].iter().enumerate() {
            let src = source.join(format!("p{i}.jpg"));
            std::fs::write(&src, format!("photo {i}")).unwrap();
            let dir = match num {
                Some(n) => output.join(n),
                None => output.join("Onbekend"),
            };
            let dst = move_file(&src, &dir).unwrap();
            m.entries.push(entry(&src, &dst, *num, ts));
            files.push((src, dst));
        }
        m.stats = Stats { total: 3, sorted: 1, unknown: 2, multi: 0 };
        m.save().unwrap();

        let items = list_unknowns(&output, &m.run_id).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "p1.jpg");
        assert_eq!(items[0].candidates[0].number, "18");
        assert!(items[0].candidates[0].crop.is_none());
        assert!(items[0].thumb.is_none(), "fake files cannot be decoded; no thumb");
        let offsets: Vec<i32> = items[0].burst.iter().map(|b| b.offset).collect();
        assert_eq!(offsets, vec![-1, 0, 1]);
        assert_eq!(items[0].burst[0].number.as_deref(), Some("18"));
        assert_eq!(items[0].burst[1].number, None);

        // assign p1 -> 42
        let r = assign_photo(&output, &m.run_id, &files[1].1, Some(" 42 ")).unwrap();
        assert_eq!(r.number.as_deref(), Some("42"));
        assert!(Path::new(&r.new_path).starts_with(output.join("42")));
        assert!(!files[1].1.exists());
        let items = list_unknowns(&output, &m.run_id).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "p2.jpg");
        // the burst strip of p2 now shows p1 as 42 (manual assignment counts)
        let p1 = items[0].burst.iter().find(|b| b.offset == -1).unwrap();
        assert_eq!(p1.number.as_deref(), Some("42"));
        assert!(p1.file.contains("/42/"));

        // leave p2 in unknown
        let r = assign_photo(&output, &m.run_id, &files[2].1, None).unwrap();
        assert_eq!(r.number, None);
        assert!(files[2].1.exists());
        assert!(list_unknowns(&output, &m.run_id).unwrap().is_empty());
        assert!(assign_photo(&output, &m.run_id, &files[2].1, Some("7")).is_err(), "already resolved");

        let loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.stats.sorted, 2);
        assert_eq!(loaded.stats.unknown, 1);
        assert_eq!(loaded.entries.len(), 4);
        assert_eq!(loaded.entries[3].reason, Reason::Manual);

        // undo restores everything
        let mut loaded = loaded;
        let u = undo(&mut loaded).unwrap();
        assert!(u.failed.is_empty(), "{:?}", u.failed);
        assert_eq!(u.restored, 3);
        for (i, (src, _)) in files.iter().enumerate() {
            assert_eq!(std::fs::read(src).unwrap(), format!("photo {i}").as_bytes());
        }
        assert!(!output.join("42").exists());
    }
}

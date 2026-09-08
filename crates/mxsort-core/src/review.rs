//! Reviewing unknown photos after a run: listing them with candidates, crops and burst
//! neighbours, and assigning a number by hand (a move + manifest entry).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::burst::parse_timestamp;
use crate::fileops::{move_file, safe_folder_name};
use crate::manifest::{Entry, Journal, Manifest};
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

impl Photo<'_> {
    /// Still an unknown photo the user has not dealt with, and still on disk.
    fn is_pending(&self) -> bool {
        let e = self.latest;
        e.number.is_none() && !e.resolved && Path::new(&e.dst).exists()
    }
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

/// The review item for `photos[pos]`. With `with_images` the small thumbnail, the
/// candidate crops and the burst thumbnails are filled in (cache reads, and image
/// decoding when a cache file is missing); without it they are `None` and nothing but
/// the manifest is touched.
fn build_item(output: &Path, run_id: &str, photos: &[Photo<'_>], pos: usize, with_images: bool) -> UnknownItem {
    let p = &photos[pos];
    let e = p.latest;
    let file = Path::new(&e.dst);
    let candidates = e
        .candidates
        .iter()
        .enumerate()
        .map(|(i, c)| Candidate {
            number: c.number.clone(),
            score: c.score,
            crop: if with_images { e.crop_paths.get(i).and_then(|p| read_data_url(Path::new(p))) } else { None },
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
            thumb: if with_images { small_thumb(output, run_id, n.src, current) } else { None },
        });
    }
    UnknownItem {
        file: e.dst.clone(),
        name: file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        timestamp: e.timestamp.clone(),
        thumb: if with_images { small_thumb(output, run_id, p.src, file) } else { None },
        candidates,
        burst,
    }
}

fn list(output: &Path, run_id: &str, with_images: bool) -> Result<Vec<UnknownItem>> {
    let m = Manifest::load(output, run_id)?;
    let photos = photos_in_time_order(&m);
    Ok(photos
        .iter()
        .enumerate()
        .filter(|(_, p)| p.is_pending())
        .map(|(pos, _)| build_item(output, run_id, &photos, pos, with_images))
        .collect())
}

/// Unresolved unknown photos of a run that are still in the unknown folder, in time order,
/// with thumbnails and crops. Prefer [`list_unknowns_light`] + [`get_unknown_item`] for
/// large runs.
pub fn list_unknowns(output: &Path, run_id: &str) -> Result<Vec<UnknownItem>> {
    list(output, run_id, true)
}

/// The same items as [`list_unknowns`] but without any image data: `thumb`, every
/// candidate `crop` and every burst `thumb` are `None`. Only the manifest is read (plus
/// one `exists` check per unknown photo), so this is fast even for thousands of items.
pub fn list_unknowns_light(output: &Path, run_id: &str) -> Result<Vec<UnknownItem>> {
    list(output, run_id, false)
}

/// The full review item (thumbnail, crops, burst thumbnails) of one unresolved unknown
/// photo. `file` is its current path as listed by [`list_unknowns_light`]; a bare file
/// name inside the unknown folder is accepted as a fallback.
pub fn get_unknown_item(output: &Path, run_id: &str, file: &Path) -> Result<UnknownItem> {
    let m = Manifest::load(output, run_id)?;
    let photos = photos_in_time_order(&m);
    let pending = |p: &Photo<'_>| p.is_pending();
    let pos = photos
        .iter()
        .position(|p| pending(p) && Path::new(&p.latest.dst) == file)
        .or_else(|| photos.iter().position(|p| pending(p) && same_file(Path::new(&p.latest.dst), file)))
        .or_else(|| {
            let name = file.file_name()?;
            photos.iter().position(|p| pending(p) && Path::new(&p.latest.dst).file_name() == Some(name))
        })
        .with_context(|| format!("{} is not an unresolved unknown photo of run {run_id}", file.display()))?;
    Ok(build_item(output, run_id, &photos, pos, true))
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
    let entry = Entry {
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
        size: None,
        mtime_ms: None,
    }
    .with_identity_of(&new_path);
    // The file has moved: record it durably before anything else can fail.
    match Journal::open_append(&m).and_then(|mut j| j.entry(&entry)) {
        Ok(()) => {}
        Err(e) => log::warn!("journal: {e:#}"),
    }
    m.entries[idx].resolved = true;
    m.entries.push(entry);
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
            size: None,
            mtime_ms: None,
        }
        .with_identity_of(dst)
    }

    /// Three tiny fake photos moved by a fake run: p0 sorted to 18 (t=1), p1 unknown (t=2),
    /// p2 unknown (t=3). Returns the output folder, the saved manifest and `(src, dst)` pairs.
    fn fixture(tmp: &Path) -> (PathBuf, Manifest, Vec<(PathBuf, PathBuf)>) {
        let source = tmp.join("src");
        let output = tmp.join("out");
        std::fs::create_dir_all(&source).unwrap();
        let mut cfg = RunConfig::default();
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-120000-0009", &cfg, "Onbekend");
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
        m.stats = Stats { total: 3, sorted: 1, unknown: 2, multi: 0, failed: 0 };
        m.save().unwrap();
        (output, m, files)
    }

    #[test]
    fn list_assign_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let (output, m, files) = fixture(tmp.path());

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
        assert!(Path::new(&p1.file).starts_with(output.join("42")), "{}", p1.file);
        // The manual move is in the journal too (a crash before the save must not lose it).
        let journal = std::fs::read_to_string(m.journal_path()).unwrap();
        assert!(journal.contains("\"manual\"") && journal.contains("p1.jpg"), "{journal}");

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
        assert!(loaded.undone);
    }

    #[test]
    fn copy_mode_assignment_is_undone_by_removing_the_verified_copy() {
        use crate::fileops::copy_file;
        use crate::types::FileMode;
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("card");
        let output = tmp.path().join("out");
        std::fs::create_dir_all(&source).unwrap();
        let src = source.join("p.jpg");
        std::fs::write(&src, b"photo").unwrap();
        let mut cfg = RunConfig::default();
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        cfg.file_mode = FileMode::Copy;
        let mut m = Manifest::new("20260908-120000-0010", &cfg, "Onbekend");
        let unk = copy_file(&src, &output.join("Onbekend")).unwrap();
        let mut e = entry(&src, &unk, None, "2026-09-08T12:00:01.000");
        e.op = Op::Copy;
        m.entries.push(e);
        m.stats = Stats { total: 1, sorted: 0, unknown: 1, multi: 0, failed: 0 };
        m.finished_at = Some("2026-09-08T12:01:00+02:00".into());
        m.save().unwrap();

        let r = assign_photo(&output, &m.run_id, &unk, Some("18")).unwrap();
        assert!(Path::new(&r.new_path).starts_with(output.join("18")));
        let mut loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.entries[1].op, Op::Copy, "in copy mode the manual entry is a copy of the source");
        let u = undo(&mut loaded).unwrap();
        assert!(u.failed.is_empty(), "{:?}", u.failed);
        assert_eq!(u.removed_copies, 1);
        assert_eq!(u.restored, 0);
        assert_eq!(std::fs::read(&src).unwrap(), b"photo", "the source was never touched");
        assert!(!output.join("18").exists() && !output.join("Onbekend").exists());
        assert!(loaded.undone);
    }

    #[test]
    fn journal_only_run_can_be_reviewed_and_undone() {
        // A run that crashed before its first manifest save: only the journal exists.
        let tmp = tempfile::tempdir().unwrap();
        let (output, m, files) = fixture(tmp.path());
        let mut header = m.clone();
        header.entries.clear();
        let mut j = crate::manifest::Journal::create(&header).unwrap();
        for e in &m.entries {
            j.entry(e).unwrap();
        }
        drop(j);
        std::fs::remove_file(m.path()).unwrap();

        let runs = crate::manifest::list_runs(&output);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].crashed);
        let items = list_unknowns_light(&output, &m.run_id).unwrap();
        assert_eq!(items.len(), 2);
        let r = assign_photo(&output, &m.run_id, &files[1].1, Some("42")).unwrap();
        assert_eq!(r.number.as_deref(), Some("42"));
        assert!(m.path().is_file(), "the assignment wrote a complete .json");
        let mut loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.entries.len(), 4);
        let u = undo(&mut loaded).unwrap();
        assert!(u.failed.is_empty(), "{:?}", u.failed);
        assert_eq!(u.restored, 3);
        for (i, (src, _)) in files.iter().enumerate() {
            assert_eq!(std::fs::read(src).unwrap(), format!("photo {i}").as_bytes());
        }
    }

    #[test]
    fn light_listing_and_single_item() {
        let tmp = tempfile::tempdir().unwrap();
        let (output, m, files) = fixture(tmp.path());
        // A cached thumbnail exists for p2 so the full item has image data, the light one not.
        let cache = thumb_path(&output, &m.run_id, &files[2].0, "t160");
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"\xFF\xD8fake jpeg").unwrap();

        let light = list_unknowns_light(&output, &m.run_id).unwrap();
        let full = list_unknowns(&output, &m.run_id).unwrap();
        assert_eq!(light.len(), 2);
        assert_eq!(light.len(), full.len());
        for (l, f) in light.iter().zip(&full) {
            assert_eq!(l.file, f.file);
            assert_eq!(l.name, f.name);
            assert_eq!(l.timestamp, f.timestamp);
            assert_eq!(l.candidates.len(), f.candidates.len());
            assert_eq!(l.burst.len(), f.burst.len());
            assert!(l.thumb.is_none());
            assert!(l.candidates.iter().all(|c| c.crop.is_none()));
            assert!(l.burst.iter().all(|b| b.thumb.is_none()));
        }
        assert!(light[1].thumb.is_none(), "light item never carries the cached thumb");
        assert!(full[1].thumb.as_deref().unwrap().starts_with("data:image/jpeg;base64,"), "full item uses the cache");

        let item = get_unknown_item(&output, &m.run_id, &files[2].1).unwrap();
        assert_eq!(item.file, files[2].1.to_string_lossy());
        assert_eq!(item.name, "p2.jpg");
        assert!(item.thumb.is_some());
        let offsets: Vec<i32> = item.burst.iter().map(|b| b.offset).collect();
        assert_eq!(offsets, vec![-2, -1, 0]);
        // by bare file name too
        assert_eq!(get_unknown_item(&output, &m.run_id, Path::new("p1.jpg")).unwrap().file, files[1].1.to_string_lossy());
        // sorted photos and unknown paths are refused
        assert!(get_unknown_item(&output, &m.run_id, &files[0].1).is_err());
        assert!(get_unknown_item(&output, &m.run_id, Path::new("/nope.jpg")).is_err());
        // after a manual assignment the photo is gone from both listings
        assign_photo(&output, &m.run_id, &files[2].1, Some("7")).unwrap();
        assert_eq!(list_unknowns_light(&output, &m.run_id).unwrap().len(), 1);
        assert!(get_unknown_item(&output, &m.run_id, &files[2].1).is_err());
    }
}

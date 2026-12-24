//! Safe file operations: nothing is ever overwritten, moves fall back to copy+verify+delete
//! across devices, and every run can be undone from its manifest.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::manifest::{file_identity, Entry, Manifest, Op};
use crate::scan::MXSORTER_DIR;
use crate::types::UndoResult;

/// Modified times this close (seconds) count as equal (FAT stores them with 2 s
/// granularity; copies keep the original's time best-effort).
pub const MTIME_TOLERANCE_SECS: i64 = 2;

/// Names Windows refuses as file or folder names (with or without an extension).
const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT0", "LPT1",
    "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Folder name for a rider number: `[0-9A-Z]` kept (letters uppercased), anything else `_`.
/// Windows reserved device names (`CON`, `NUL`, `COM1`, ...) get a trailing `_` so the
/// same output folder works on every platform.
pub fn safe_folder_name(number: &str) -> String {
    let s: String = number
        .trim()
        .chars()
        .map(|c| c.to_ascii_uppercase())
        .map(|c| if c.is_ascii_digit() || c.is_ascii_uppercase() { c } else { '_' })
        .collect();
    if s.is_empty() {
        "_".to_string()
    } else if WINDOWS_RESERVED.contains(&s.as_str()) {
        format!("{s}_")
    } else {
        s
    }
}

/// `dir/filename`, or `dir/name (2).ext`, `dir/name (3).ext`, ... when it already exists.
pub fn unique_target(dir: &Path, filename: &str) -> PathBuf {
    let first = dir.join(filename);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match filename.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (filename, String::new()),
    };
    let mut n = 2u32;
    loop {
        let candidate = dir.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// The destination of an operation turned out to exist (someone else created it between
/// the free-name check and the operation). The caller picks another name.
#[derive(Debug)]
struct TargetExists(PathBuf);

impl std::fmt::Display for TargetExists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refusing to overwrite {}", self.0.display())
    }
}

impl std::error::Error for TargetExists {}

fn is_target_exists(e: &anyhow::Error) -> bool {
    e.downcast_ref::<TargetExists>().is_some()
}

/// The file name as UTF-8. Names that are not valid UTF-8 are refused: the manifest
/// stores paths as strings, and a lossy conversion would rename the photo silently.
fn file_name_of(path: &Path) -> Result<String> {
    let name = path.file_name().with_context(|| format!("{} has no file name", path.display()))?;
    name.to_str()
        .map(str::to_string)
        .with_context(|| format!("{}: the file name is not valid UTF-8; rename it first", path.display()))
}

/// Copy `src` to the not-yet-existing `dst` and verify the size; on any problem the
/// partial copy is removed and an error returned. The destination is reserved with
/// `create_new`, so an existing file is never overwritten, not even in a race.
/// Best-effort keeps the modified time.
fn copy_verified(src: &Path, dst: &Path) -> Result<()> {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(dst) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(TargetExists(dst.to_path_buf()).into()),
        Err(e) => return Err(e).with_context(|| format!("creating {}", dst.display())),
    }
    let src_len = match std::fs::metadata(src) {
        Ok(m) => m.len(),
        Err(e) => {
            let _ = std::fs::remove_file(dst);
            return Err(e).with_context(|| format!("reading {}", src.display()));
        }
    };
    let written = match std::fs::copy(src, dst) {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(dst);
            return Err(e).with_context(|| format!("copying {} to {}", src.display(), dst.display()));
        }
    };
    let dst_len = std::fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
    if written != src_len || dst_len != src_len {
        let _ = std::fs::remove_file(dst);
        bail!("copy of {} is incomplete ({dst_len} of {src_len} bytes)", src.display());
    }
    if let Ok(modified) = std::fs::metadata(src).and_then(|m| m.modified()) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(dst) {
            let _ = f.set_modified(modified);
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Test hook: pretend `rename` fails so the copy + delete fallback runs.
    static FORCE_COPY_FALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Rename without ever replacing an existing `dst`.
///
/// Unix: a hard link is created first (`link` fails atomically with `EEXIST` when the
/// target exists), then the old name is removed. Where hard links are unsupported
/// (exFAT, some network shares) or across devices this falls back to a plain rename,
/// which the caller has already guarded with an existence check.
#[cfg(unix)]
fn rename_noreplace(src: &Path, dst: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(src, dst) {
        Ok(()) => match std::fs::remove_file(src) {
            Ok(()) => Ok(()),
            Err(e) => {
                // Two names for one file: drop the new one, keep the original.
                let _ = std::fs::remove_file(dst);
                Err(e)
            }
        },
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            if dst.exists() {
                return Err(std::io::Error::from(ErrorKind::AlreadyExists));
            }
            std::fs::rename(src, dst)
        }
    }
}

/// Windows (and others): `std::fs::rename` replaces an existing file, so re-check right
/// before renaming; there is no atomic no-replace rename in std.
#[cfg(not(unix))]
fn rename_noreplace(src: &Path, dst: &Path) -> std::io::Result<()> {
    if dst.exists() {
        return Err(std::io::Error::from(ErrorKind::AlreadyExists));
    }
    std::fs::rename(src, dst)
}

/// Move `src` to `dst` (which must not exist): rename, or copy + verify + delete across
/// devices. When the copy succeeds but the original cannot be deleted (read-only card,
/// locked file), the fresh copy is removed again so that exactly one file remains and
/// an error is returned: a failed move never leaves a duplicate.
fn move_to(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        return Err(TargetExists(dst.to_path_buf()).into());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    #[cfg(test)]
    let try_rename = !FORCE_COPY_FALLBACK.with(|f| f.get());
    #[cfg(not(test))]
    let try_rename = true;
    if try_rename {
        match rename_noreplace(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(TargetExists(dst.to_path_buf()).into()),
            // No permission to take the file out of its folder (write-protected card,
            // locked file): copying it first would not change that, only waste the copy.
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                return Err(e).with_context(|| format!("moving {} to {}", src.display(), dst.display()));
            }
            Err(_) => {}
        }
    }
    copy_verified(src, dst)?;
    if let Err(e) = std::fs::remove_file(src) {
        return match std::fs::remove_file(dst) {
            Ok(()) => Err(e).with_context(|| format!("removing {} after copying it (the copy was discarded)", src.display())),
            Err(e2) => Err(e).with_context(|| {
                format!(
                    "removing {} after copying it; the copy at {} could not be removed either ({e2}): the photo now exists twice",
                    src.display(),
                    dst.display()
                )
            }),
        };
    }
    Ok(())
}

/// Move `src` into folder `dir` under a unique name; returns the new path.
pub fn move_file(src: &Path, dir: &Path) -> Result<PathBuf> {
    with_unique_name(src, dir, move_to)
}

/// Copy `src` into folder `dir` under a unique name (size verified, mtime kept); returns the new path.
pub fn copy_file(src: &Path, dir: &Path) -> Result<PathBuf> {
    with_unique_name(src, dir, copy_verified)
}

/// Run `op(src, dst)` with a free name in `dir`; when the name is taken in the meantime
/// (another writer), the next free name is tried.
fn with_unique_name(src: &Path, dir: &Path, op: fn(&Path, &Path) -> Result<()>) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = file_name_of(src)?;
    let mut last = None;
    for _ in 0..16 {
        let dst = unique_target(dir, &name);
        match op(src, &dst) {
            Ok(()) => return Ok(dst),
            Err(e) if is_target_exists(&e) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.expect("at least one attempt"))
}

/// Windows/macOS metadata files that do not make a folder "non-empty".
const JUNK_FILES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

/// Remove `dir` if it is empty apart from OS junk files. Returns `true` when removed.
pub fn remove_dir_if_empty(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut junk = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        if JUNK_FILES.iter().any(|j| name == *j) {
            junk.push(e.path());
        } else {
            return false;
        }
    }
    for j in junk {
        let _ = std::fs::remove_file(j);
    }
    std::fs::remove_dir(dir).is_ok()
}

/// Byte-for-byte comparison of two files (stops at the first difference).
pub(crate) fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    let mut fa = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(a)?);
    let mut fb = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(b)?);
    let mut ba = vec![0u8; 1 << 16];
    let mut bb = vec![0u8; 1 << 16];
    loop {
        let na = fa.read(&mut ba)?;
        let mut nb = 0;
        while nb < na {
            let n = fb.read(&mut bb[nb..na])?;
            if n == 0 {
                return Ok(false);
            }
            nb += n;
        }
        if na == 0 {
            return Ok(fb.read(&mut bb)? == 0);
        }
        if ba[..na] != bb[..na] {
            return Ok(false);
        }
    }
}

/// The photo of `entry` is at `photo` as well as where the race put it: the race made a copy, or
/// it was copied from the memory card once more.
pub(crate) fn is_double(entry: &Entry, photo: &Path) -> bool {
    let dst = Path::new(&entry.dst);
    let Some((size, mtime)) = file_identity(photo).filter(|_| dst.is_file()) else { return false };
    if entry.size.is_some_and(|s| s != size) {
        return false;
    }
    let close_in_time = matches!((entry.mtime_ms, mtime), (Some(a), Some(b)) if (a - b).abs() <= MTIME_TOLERANCE_SECS * 1000);
    close_in_time || same_content(photo, dst).unwrap_or(false)
}

/// Where the original of `entry` (a copy) is now: the destination of the latest `move`
/// entry of the same photo that still exists, else the original `src` if it exists.
fn original_of(entry: &Entry, moves: &HashMap<&str, Vec<&Entry>>) -> Option<PathBuf> {
    if let Some(list) = moves.get(entry.src.as_str()) {
        for m in list.iter().rev() {
            let p = Path::new(&m.dst);
            if p.is_file() {
                return Some(p.to_path_buf());
            }
        }
    }
    let src = Path::new(&entry.src);
    src.is_file().then(|| src.to_path_buf())
}

/// Is the copy at `dst` provably the same photo as `original`? `Err` carries the reason
/// why not (the copy must then be left alone).
fn verify_copy(entry: &Entry, dst: &Path, original: Option<&Path>) -> std::result::Result<(), String> {
    let Some(original) = original else {
        return Err(format!("the original {} cannot be found (was the source folder deleted?)", entry.src));
    };
    let (dst_size, dst_mtime) = file_identity(dst).ok_or_else(|| format!("{} cannot be read", dst.display()))?;
    if let Some(size) = entry.size {
        if size != dst_size {
            return Err("changed since the run".to_string());
        }
    }
    let (orig_size, orig_mtime) = file_identity(original).ok_or_else(|| format!("the original {} cannot be read", original.display()))?;
    if orig_size != dst_size {
        return Err(format!("differs in size from the original {}", original.display()));
    }
    let close_in_time = match (orig_mtime, dst_mtime) {
        (Some(a), Some(b)) => (a - b).abs() <= MTIME_TOLERANCE_SECS * 1000,
        _ => false,
    };
    if close_in_time {
        return Ok(());
    }
    match same_content(original, dst) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("differs from the original {}", original.display())),
        Err(e) => Err(format!("cannot compare with the original {}: {e}", original.display())),
    }
}

/// Undo a run: entries are processed in reverse order.
///
/// * `move` entries (also manual assignments in move mode): the file at `dst` goes back
///   to `src`. If something already exists at `src`, the file stays where it is and the
///   entry is reported in `failed`. A `dst` that no longer exists is fine when the photo
///   is back at `src` (already restored, or moved on by a later manual entry that was
///   restored); otherwise the photo is reported as not found (once per photo).
/// * `copy` entries: `dst` is removed only when the ORIGINAL can be verified: it must
///   exist (in move mode at the destination of the photo's `move` entry, otherwise at
///   `src`), have the same size, and either a modified time within 2 s or identical
///   content. Otherwise the copy is left in place and reported — a copy is never
///   deleted when it might be the last one.
///
/// Afterwards the run's now-empty number/unknown folders are removed; when every entry
/// succeeded `undone` is set; the manifest is saved either way. A run that is already undone
/// is refused (undoing it again after a later run would move that run's files), as is a run
/// whose manifest is gone.
pub fn undo(manifest: &mut Manifest) -> Result<UndoResult> {
    undo_with(manifest, &mut |_, _| {})
}

/// [`undo`] that tells how far it is: files done, files in total.
pub fn undo_with(manifest: &mut Manifest, progress: &mut dyn FnMut(usize, usize)) -> Result<UndoResult> {
    if manifest.undone {
        bail!("run {} has already been undone", manifest.run_id);
    }
    let output = Path::new(&manifest.output);
    if !output.is_dir() {
        bail!("the output folder {} no longer exists; nothing to undo", output.display());
    }
    if !manifest.path().is_file() && !manifest.journal_path().is_file() {
        bail!("run {} has no manifest in {}; nothing to undo", manifest.run_id, output.display());
    }

    let mut result =
        UndoResult { run_id: manifest.run_id.clone(), restored: 0, removed_copies: 0, failed: Vec::new() };
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut reported_missing: HashSet<&str> = HashSet::new();
    let mut moves: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for e in manifest.entries.iter().filter(|e| e.op == Op::Move && !e.gone) {
        moves.entry(e.src.as_str()).or_default().push(e);
    }

    let total = manifest.entries.len();
    for (done, entry) in manifest.entries.iter().rev().enumerate() {
        progress(done, total);
        let src = Path::new(&entry.src);
        let dst = Path::new(&entry.dst);
        if let Some(parent) = dst.parent() {
            dirs.insert(parent.to_path_buf());
        }
        if entry.gone {
            continue; // a later entry says where this file went
        }
        match entry.op {
            Op::Move => {
                if !dst.exists() {
                    if !src.exists() && reported_missing.insert(entry.src.as_str()) {
                        result.failed.push(format!("{}: not found at {}", entry.src, entry.dst));
                    }
                    continue;
                }
                if src.exists() {
                    result.failed.push(format!(
                        "{}: a file already exists at the original location; left in {}",
                        entry.src, entry.dst
                    ));
                    continue;
                }
                match move_to(dst, src) {
                    Ok(()) => result.restored += 1,
                    Err(e) => result.failed.push(format!("{}: {e:#}", entry.dst)),
                }
            }
            Op::Copy => {
                if !dst.exists() {
                    continue;
                }
                let original = original_of(entry, &moves);
                match verify_copy(entry, dst, original.as_deref()) {
                    Ok(()) => match std::fs::remove_file(dst) {
                        Ok(()) => result.removed_copies += 1,
                        Err(e) => result.failed.push(format!("{}: {e}", entry.dst)),
                    },
                    Err(why) => result.failed.push(format!("{}: {why}; copy left in place", entry.dst)),
                }
            }
        }
    }

    // Deepest folders first; never the output folder itself or .mxsorter.
    let mut dirs: Vec<PathBuf> = dirs.into_iter().collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        if d == output || d.file_name().map(|n| n == MXSORTER_DIR).unwrap_or(true) {
            continue;
        }
        if d.starts_with(output) {
            remove_dir_if_empty(&d);
        }
    }

    manifest.undone = result.failed.is_empty();
    manifest.save()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plate::Reason;
    use crate::types::RunConfig;

    fn entry(src: &Path, dst: &Path, op: Op, number: Option<&str>) -> Entry {
        Entry {
            src: src.to_string_lossy().into_owned(),
            dst: dst.to_string_lossy().into_owned(),
            op,
            number: number.map(str::to_string),
            confidence: 0.9,
            reason: if number.is_some() { Reason::Ocr } else { Reason::Unknown },
            candidates: vec![],
            timestamp: None,
            resolved: false,
            from: None,
            gone: false,
            error: None,
            size: None,
            mtime_ms: None,
        }
        .with_identity_of(dst)
    }

    #[test]
    fn folder_names() {
        assert_eq!(safe_folder_name("18"), "18");
        assert_eq!(safe_folder_name("18a"), "18A");
        assert_eq!(safe_folder_name("../x"), "___X");
        assert_eq!(safe_folder_name(""), "_");
        assert_eq!(safe_folder_name("18."), "18_", "no trailing dots (Windows)");
        assert_eq!(safe_folder_name(" 7 "), "7");
        // Windows reserved device names
        assert_eq!(safe_folder_name("con"), "CON_");
        assert_eq!(safe_folder_name("NUL"), "NUL_");
        assert_eq!(safe_folder_name("com1"), "COM1_");
        assert_eq!(safe_folder_name("LPT9"), "LPT9_");
        assert_eq!(safe_folder_name("CONS"), "CONS");
    }

    #[test]
    fn unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        assert_eq!(unique_target(d, "a.jpg"), d.join("a.jpg"));
        std::fs::write(d.join("a.jpg"), b"1").unwrap();
        assert_eq!(unique_target(d, "a.jpg"), d.join("a (2).jpg"));
        std::fs::write(d.join("a (2).jpg"), b"1").unwrap();
        assert_eq!(unique_target(d, "a.jpg"), d.join("a (3).jpg"));
        std::fs::write(d.join("noext"), b"1").unwrap();
        assert_eq!(unique_target(d, "noext"), d.join("noext (2)"));
        std::fs::write(d.join(".hidden"), b"1").unwrap();
        assert_eq!(unique_target(d, ".hidden"), d.join(".hidden (2)"));
    }

    fn cfg_for(source: &Path, output: &Path) -> RunConfig {
        let mut cfg = RunConfig::default();
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        cfg
    }

    #[test]
    fn move_copy_undo_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("src");
        let output = source.join("Gesorteerd");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        let a = source.join("a.jpg");
        let b = source.join("b.jpg");
        let c = source.join("c.jpg");
        let sub_a = source.join("sub/a.jpg");
        std::fs::write(&a, b"AAAA").unwrap();
        std::fs::write(&b, b"BB").unwrap();
        std::fs::write(&c, b"CCCCCC").unwrap();
        std::fs::write(&sub_a, b"SUB A").unwrap();
        let mut m = Manifest::new("20260908-120000-0001", &cfg_for(&source, &output), "Onbekend");

        // a -> 18 (move) + copy to 42 (multi rider); b -> 18; c -> unknown;
        // sub/a.jpg -> 18 collides with a.jpg and becomes "a (2).jpg".
        let a18 = move_file(&a, &output.join("18")).unwrap();
        m.entries.push(entry(&a, &a18, Op::Move, Some("18")));
        let a42 = copy_file(&a18, &output.join("42")).unwrap();
        m.entries.push(entry(&a, &a42, Op::Copy, Some("42")));
        let b18 = move_file(&b, &output.join("18")).unwrap();
        m.entries.push(entry(&b, &b18, Op::Move, Some("18")));
        let c_unknown = move_file(&c, &output.join("Onbekend")).unwrap();
        m.entries.push(entry(&c, &c_unknown, Op::Move, None));
        let a2 = move_file(&sub_a, &output.join("18")).unwrap();
        assert_eq!(a2.file_name().unwrap(), "a (2).jpg");
        m.entries.push(entry(&sub_a, &a2, Op::Move, Some("18")));

        assert!(!a.exists() && !b.exists() && !c.exists() && !sub_a.exists());
        assert_eq!(std::fs::read(&a18).unwrap(), b"AAAA");
        assert_eq!(std::fs::read(&a42).unwrap(), b"AAAA");
        assert_eq!(std::fs::read(&a2).unwrap(), b"SUB A");
        assert_eq!(m.entries[0].size, Some(4));
        assert!(m.entries[0].mtime_ms.is_some());
        m.save().unwrap();

        let r = undo(&mut m).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.restored, 4);
        assert_eq!(r.removed_copies, 1);
        assert_eq!(std::fs::read(&a).unwrap(), b"AAAA");
        assert_eq!(std::fs::read(&b).unwrap(), b"BB");
        assert_eq!(std::fs::read(&c).unwrap(), b"CCCCCC");
        assert_eq!(std::fs::read(&sub_a).unwrap(), b"SUB A");
        assert!(!a18.exists() && !a42.exists() && !b18.exists() && !c_unknown.exists() && !a2.exists());
        assert!(!output.join("18").exists(), "empty number folders are removed");
        assert!(!output.join("42").exists());
        assert!(!output.join("Onbekend").exists());
        assert!(output.join(".mxsorter").exists(), "the manifest folder stays");
        assert!(m.undone);
        assert!(Manifest::load(&output, &m.run_id).unwrap().undone);

        // Undoing an undone run is refused (a later run could have re-used the names).
        let err = undo(&mut m).unwrap_err().to_string();
        assert!(err.contains("already been undone"), "{err}");
    }

    #[test]
    fn undo_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("src");
        let output = tmp.path().join("out");
        std::fs::create_dir_all(&source).unwrap();
        let x = source.join("x.jpg");
        std::fs::write(&x, b"ORIGINAL").unwrap();
        let mut m = Manifest::new("20260908-120000-0002", &cfg_for(&source, &output), "Onbekend");
        let x18 = move_file(&x, &output.join("18")).unwrap();
        m.entries.push(entry(&x, &x18, Op::Move, Some("18")));
        m.save().unwrap();
        // Something new appears at the original location before undo.
        std::fs::write(&x, b"IN THE WAY").unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 0);
        assert_eq!(r.failed.len(), 1);
        assert_eq!(std::fs::read(&x).unwrap(), b"IN THE WAY");
        assert_eq!(std::fs::read(&x18).unwrap(), b"ORIGINAL", "left in place");
        assert!(output.join("18").exists());
        assert!(!m.undone, "a run with failures stays undoable");

        // A copy that was edited afterwards is not removed either.
        let d = source.join("d.jpg");
        std::fs::write(&d, b"DDDD").unwrap();
        let mut m2 = Manifest::new("20260908-120000-0003", &cfg_for(&source, &output), "Onbekend");
        let d7 = copy_file(&d, &output.join("7")).unwrap();
        m2.entries.push(entry(&d, &d7, Op::Copy, Some("7")));
        std::fs::write(&d7, b"EDITED").unwrap();
        m2.save().unwrap();
        let r = undo(&mut m2).unwrap();
        assert_eq!(r.removed_copies, 0);
        assert_eq!(r.failed.len(), 1);
        assert!(d7.exists());
        assert_eq!(std::fs::read(&d).unwrap(), b"DDDD");
    }

    #[test]
    fn manual_entries_are_restored_and_missing_photos_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("s");
        let output = tmp.path().join("o");
        std::fs::create_dir_all(&source).unwrap();
        let x = source.join("x.jpg");
        let y = source.join("y.jpg");
        std::fs::write(&x, b"X").unwrap();
        std::fs::write(&y, b"Y").unwrap();
        let mut m = Manifest::new("20260908-120000-0004", &cfg_for(&source, &output), "Onbekend");
        for (p, name) in [(&x, "x"), (&y, "y")] {
            let unk = move_file(p, &output.join("Onbekend")).unwrap();
            let mut e = entry(p, &unk, Op::Move, None);
            e.resolved = true;
            m.entries.push(e);
            // manual assignment afterwards
            let p18 = move_file(&unk, &output.join("18")).unwrap();
            let mut e = entry(p, &p18, Op::Move, Some("18"));
            e.reason = Reason::Manual;
            e.resolved = true;
            m.entries.push(e);
            let _ = name;
        }
        // y was taken out of the output folder by hand: undo must say so (once).
        std::fs::remove_file(output.join("18/y.jpg")).unwrap();
        m.save().unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 1);
        assert_eq!(std::fs::read(&x).unwrap(), b"X");
        assert_eq!(r.failed.len(), 1, "{:?}", r.failed);
        assert!(r.failed[0].contains("y.jpg") && r.failed[0].contains("not found"), "{:?}", r.failed);
        assert!(!m.undone);
    }

    #[test]
    fn copy_mode_undo_keeps_copies_when_the_originals_are_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("card");
        let output = tmp.path().join("out");
        std::fs::create_dir_all(&source).unwrap();
        let a = source.join("a.jpg");
        let b = source.join("b.jpg");
        std::fs::write(&a, b"AAAA").unwrap();
        std::fs::write(&b, b"BBBBBB").unwrap();
        let mut cfg = cfg_for(&source, &output);
        cfg.file_mode = crate::types::FileMode::Copy;
        let mut m = Manifest::new("20260908-120000-0005", &cfg, "Onbekend");
        let a18 = copy_file(&a, &output.join("18")).unwrap();
        m.entries.push(entry(&a, &a18, Op::Copy, Some("18")));
        let a42 = copy_file(&a, &output.join("42")).unwrap();
        m.entries.push(entry(&a, &a42, Op::Copy, Some("42")));
        let b_unk = copy_file(&b, &output.join("Onbekend")).unwrap();
        m.entries.push(entry(&b, &b_unk, Op::Copy, None));
        m.save().unwrap();

        // The photographer wiped the card, believing the output is a full second copy.
        std::fs::remove_dir_all(&source).unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.removed_copies, 0);
        assert_eq!(r.restored, 0);
        assert_eq!(r.failed.len(), 3, "{:?}", r.failed);
        assert!(r.failed.iter().all(|f| f.contains("original") && f.contains("left in place")), "{:?}", r.failed);
        assert!(a18.exists() && a42.exists() && b_unk.exists(), "the last copies survive");
        assert!(!m.undone);
        assert!(!Manifest::load(&output, &m.run_id).unwrap().undone);

        // The originals come back (restored from a backup: new mtimes, same bytes) -> verified by content.
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(&a, b"AAAA").unwrap();
        std::fs::write(&b, b"BBBBBB").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        for p in [&a, &b] {
            std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(old).unwrap();
        }
        // ... but b's copy was edited in the meantime (same size, other bytes).
        std::fs::write(&b_unk, b"BBBBBX").unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.removed_copies, 2, "{:?}", r.failed);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].contains("differs"), "{:?}", r.failed);
        assert!(!a18.exists() && !a42.exists());
        assert!(b_unk.exists());
        assert_eq!(std::fs::read(&a).unwrap(), b"AAAA");
    }

    #[test]
    fn move_mode_copy_is_verified_against_the_moved_primary() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("s");
        let output = tmp.path().join("o");
        std::fs::create_dir_all(&source).unwrap();
        let a = source.join("a.jpg");
        std::fs::write(&a, b"AAAA").unwrap();
        let mut m = Manifest::new("20260908-120000-0006", &cfg_for(&source, &output), "Onbekend");
        let a18 = move_file(&a, &output.join("18")).unwrap();
        m.entries.push(entry(&a, &a18, Op::Move, Some("18")));
        let a42 = copy_file(&a18, &output.join("42")).unwrap();
        m.entries.push(entry(&a, &a42, Op::Copy, Some("42")));
        m.save().unwrap();
        // Same-name file of another photo in 42/: the size differs -> kept.
        std::fs::write(&a42, b"OTHER PHOTO").unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 1);
        assert_eq!(r.removed_copies, 0);
        assert_eq!(r.failed.len(), 1, "{:?}", r.failed);
        assert!(a42.exists());
        assert_eq!(std::fs::read(&a).unwrap(), b"AAAA");
    }

    #[test]
    fn undo_refuses_without_manifest_or_output() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("s");
        let output = tmp.path().join("o");
        std::fs::create_dir_all(&source).unwrap();
        let mut m = Manifest::new("20260908-120000-0007", &cfg_for(&source, &output), "Onbekend");
        assert!(undo(&mut m).unwrap_err().to_string().contains("no longer exists"));
        std::fs::create_dir_all(&output).unwrap();
        assert!(undo(&mut m).unwrap_err().to_string().contains("no manifest"));
        m.save().unwrap();
        assert!(undo(&mut m).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn failed_delete_after_copy_leaves_exactly_one_file() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("card");
        let output = tmp.path().join("out");
        std::fs::create_dir_all(&source).unwrap();
        let a = source.join("a.jpg");
        std::fs::write(&a, b"AAAA").unwrap();
        // The source folder is read-only (write-protected card): the copy succeeds, the
        // delete cannot. A rename is impossible for the same reason; force the fallback.
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o555)).unwrap();
        FORCE_COPY_FALLBACK.with(|f| f.set(true));
        let r = move_file(&a, &output.join("18"));
        FORCE_COPY_FALLBACK.with(|f| f.set(false));
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = r.unwrap_err().to_string();
        assert!(err.contains("copy was discarded"), "{err}");
        assert_eq!(std::fs::read(&a).unwrap(), b"AAAA", "the original is untouched");
        assert!(!output.join("18/a.jpg").exists(), "no duplicate is left behind");
    }

    #[test]
    fn copy_fallback_moves_and_keeps_mtime() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.jpg");
        std::fs::write(&a, b"AAAA").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::OpenOptions::new().write(true).open(&a).unwrap().set_modified(old).unwrap();
        FORCE_COPY_FALLBACK.with(|f| f.set(true));
        let dst = move_file(&a, &tmp.path().join("18")).unwrap();
        FORCE_COPY_FALLBACK.with(|f| f.set(false));
        assert!(!a.exists());
        assert_eq!(std::fs::read(&dst).unwrap(), b"AAAA");
        let (size, mtime) = file_identity(&dst).unwrap();
        assert_eq!(size, 4);
        assert!((mtime.unwrap() - 1_600_000_000_000).abs() <= 2000);
    }

    #[test]
    fn existing_targets_are_never_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.jpg");
        let dir = tmp.path().join("18");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&a, b"NEW").unwrap();
        std::fs::write(dir.join("a.jpg"), b"OLD").unwrap();
        assert!(move_to(&a, &dir.join("a.jpg")).is_err());
        assert!(copy_verified(&a, &dir.join("a.jpg")).is_err());
        assert_eq!(std::fs::read(dir.join("a.jpg")).unwrap(), b"OLD");
        assert_eq!(std::fs::read(&a).unwrap(), b"NEW");
        let moved = move_file(&a, &dir).unwrap();
        assert_eq!(moved.file_name().unwrap(), "a (2).jpg");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_are_refused_not_mangled() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join(OsStr::from_bytes(b"caf\xe9.jpg"));
        if std::fs::write(&bad, b"X").is_err() {
            return; // file system does not allow such names
        }
        let err = move_file(&bad, &tmp.path().join("18")).unwrap_err().to_string();
        assert!(err.contains("not valid UTF-8"), "{err}");
        assert!(bad.exists());
    }

    #[test]
    fn content_comparison() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        let c = tmp.path().join("c");
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&a, &big).unwrap();
        std::fs::write(&b, &big).unwrap();
        let mut other = big.clone();
        other[199_999] ^= 1;
        std::fs::write(&c, &other).unwrap();
        assert!(same_content(&a, &b).unwrap());
        assert!(!same_content(&a, &c).unwrap());
        std::fs::write(&c, &big[..1000]).unwrap();
        assert!(!same_content(&a, &c).unwrap());
    }
}

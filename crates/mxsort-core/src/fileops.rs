//! Safe file operations: nothing is ever overwritten, moves fall back to copy+verify+delete
//! across devices, and every run can be undone from its manifest.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::manifest::{Manifest, Op};
use crate::scan::MXSORTER_DIR;
use crate::types::UndoResult;

/// Folder name for a rider number: `[0-9A-Z]` kept (letters uppercased), anything else `_`.
pub fn safe_folder_name(number: &str) -> String {
    let s: String = number
        .trim()
        .chars()
        .map(|c| c.to_ascii_uppercase())
        .map(|c| if c.is_ascii_digit() || c.is_ascii_uppercase() { c } else { '_' })
        .collect();
    if s.is_empty() {
        "_".to_string()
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

fn file_name_of(path: &Path) -> Result<String> {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .with_context(|| format!("{} has no file name", path.display()))
}

/// Copy `src` to the not-yet-existing `dst` and verify the size; on any problem the
/// partial copy is removed and an error returned. Best-effort keeps the modified time.
fn copy_verified(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        bail!("refusing to overwrite {}", dst.display());
    }
    let src_len = std::fs::metadata(src).with_context(|| format!("reading {}", src.display()))?.len();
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

/// Move `src` to `dst` (which must not exist): rename, or copy + verify + delete across devices.
fn move_to(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        bail!("refusing to overwrite {}", dst.display());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_verified(src, dst)?;
            std::fs::remove_file(src).with_context(|| format!("removing {} after copying it", src.display()))?;
            Ok(())
        }
    }
}

/// Move `src` into folder `dir` under a unique name; returns the new path.
pub fn move_file(src: &Path, dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let dst = unique_target(dir, &file_name_of(src)?);
    move_to(src, &dst)?;
    Ok(dst)
}

/// Copy `src` into folder `dir` under a unique name (size verified, mtime kept); returns the new path.
pub fn copy_file(src: &Path, dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let dst = unique_target(dir, &file_name_of(src)?);
    copy_verified(src, &dst)?;
    Ok(dst)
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

/// Undo a run: entries are processed in reverse order.
///
/// * `move` entries (also manual assignments in move mode): the file at `dst` goes back
///   to `src`. If something already exists at `src`, the file stays where it is and the
///   entry is reported in `failed`. A `dst` that no longer exists is skipped when the
///   entry was superseded (resolved unknown) or already restored; otherwise it is reported.
/// * `copy` entries: `dst` is removed only if it exists and has the same size as `src`
///   (or `src` is gone); otherwise reported.
///
/// Afterwards the run's now-empty number/unknown folders are removed, `undone` is set
/// and the manifest saved. Running undo twice is harmless. Nothing is ever overwritten.
pub fn undo(manifest: &mut Manifest) -> Result<UndoResult> {
    let mut result =
        UndoResult { run_id: manifest.run_id.clone(), restored: 0, removed_copies: 0, failed: Vec::new() };
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();

    for entry in manifest.entries.iter().rev() {
        let src = Path::new(&entry.src);
        let dst = Path::new(&entry.dst);
        if let Some(parent) = dst.parent() {
            dirs.insert(parent.to_path_buf());
        }
        match entry.op {
            Op::Move => {
                if !dst.exists() {
                    if !(entry.resolved || src.exists()) {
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
                let same_size = match (std::fs::metadata(src), std::fs::metadata(dst)) {
                    (Ok(s), Ok(d)) => s.len() == d.len(),
                    (Err(_), Ok(_)) => true,
                    _ => false,
                };
                if same_size {
                    match std::fs::remove_file(dst) {
                        Ok(()) => result.removed_copies += 1,
                        Err(e) => result.failed.push(format!("{}: {e}", entry.dst)),
                    }
                } else {
                    result.failed.push(format!("{}: differs from the original, left in place", entry.dst));
                }
            }
        }
    }

    // Deepest folders first; never the output folder itself or .mxsorter.
    let output = Path::new(&manifest.output);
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

    manifest.undone = true;
    manifest.save()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Entry;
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
            crop_paths: vec![],
            resolved: false,
            error: None,
        }
    }

    #[test]
    fn folder_names() {
        assert_eq!(safe_folder_name("18"), "18");
        assert_eq!(safe_folder_name("18a"), "18A");
        assert_eq!(safe_folder_name("../x"), "___X");
        assert_eq!(safe_folder_name(""), "_");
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
        assert_eq!(Manifest::load(&output, &m.run_id).unwrap().undone, true);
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
        // Something new appears at the original location before undo.
        std::fs::write(&x, b"IN THE WAY").unwrap();
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 0);
        assert_eq!(r.failed.len(), 1);
        assert_eq!(std::fs::read(&x).unwrap(), b"IN THE WAY");
        assert_eq!(std::fs::read(&x18).unwrap(), b"ORIGINAL", "left in place");
        assert!(output.join("18").exists());

        // A copy that was edited afterwards is not removed either.
        let d = source.join("d.jpg");
        std::fs::write(&d, b"DDDD").unwrap();
        let mut m2 = Manifest::new("20260908-120000-0003", &cfg_for(&source, &output), "Onbekend");
        let d7 = copy_file(&d, &output.join("7")).unwrap();
        std::fs::write(&d7, b"EDITED").unwrap();
        m2.entries.push(entry(&d, &d7, Op::Copy, Some("7")));
        let r = undo(&mut m2).unwrap();
        assert_eq!(r.removed_copies, 0);
        assert_eq!(r.failed.len(), 1);
        assert!(d7.exists());
        assert_eq!(std::fs::read(&d).unwrap(), b"DDDD");
    }

    #[test]
    fn undo_twice_is_harmless_and_resolved_entries_are_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("s");
        let output = tmp.path().join("o");
        std::fs::create_dir_all(&source).unwrap();
        let x = source.join("x.jpg");
        std::fs::write(&x, b"X").unwrap();
        let mut m = Manifest::new("20260908-120000-0004", &cfg_for(&source, &output), "Onbekend");
        let unk = move_file(&x, &output.join("Onbekend")).unwrap();
        let mut e = entry(&x, &unk, Op::Move, None);
        e.resolved = true;
        m.entries.push(e);
        // manual assignment afterwards
        let x18 = move_file(&unk, &output.join("18")).unwrap();
        let mut e = entry(&x, &x18, Op::Move, Some("18"));
        e.reason = Reason::Manual;
        m.entries.push(e);
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 1);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(std::fs::read(&x).unwrap(), b"X");
        let r = undo(&mut m).unwrap();
        assert_eq!(r.restored, 0);
        assert!(r.failed.is_empty());
    }
}

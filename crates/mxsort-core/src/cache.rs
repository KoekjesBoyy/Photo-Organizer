//! What was read in every photo, and its small picture, kept in the app's own folder.
//!
//! Reading is the slow part of a run. With this a run that was stopped, or a computer whose
//! battery ran out, goes on where it was, and sorting the same photos again with a start
//! list takes seconds. Nothing of it is in the photographer's folders and all of it may be
//! deleted at any time.
//!
//! `<root>/<id of the source folder>/readings.jsonl` and `.../thumbs/<photo id>.jpg`

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::time::{format_timestamp, parse_timestamp, PhotoMeta};
use crate::ocr::Reading;
use crate::types::photo_id;

/// Raise this when the networks, or the way they are used, change: old readings are then
/// not used any more.
const ENGINE: u32 = 1;
/// Folders with photos that are remembered, and for how long.
const KEEP_FOLDERS: usize = 6;
const KEEP_FOR: Duration = Duration::from_secs(60 * 24 * 3600);

#[derive(Serialize, Deserialize)]
struct Header {
    engine: u32,
    source: String,
}

/// One line of `readings.jsonl`. A photo that changed since (another size or time) is read again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Line {
    id: String,
    size: u64,
    mtime: Option<i64>,
    time: Option<String>,
    exif: bool,
    reading: Reading,
}

pub struct Cache {
    dir: PathBuf,
    known: HashMap<String, Line>,
    file: Mutex<File>,
}

/// Where everything about the photos in `source` is kept.
pub fn folder(root: &Path, source: &Path) -> PathBuf {
    root.join(photo_id(source))
}

/// The small picture of a photo of `source`.
pub fn thumb_file(root: &Path, source: &Path, id: &str) -> PathBuf {
    folder(root, source).join("thumbs").join(format!("{id}.jpg"))
}

/// How many photos of `source` were read before.
pub fn count(root: &Path, source: &Path) -> usize {
    load(&folder(root, source).join("readings.jsonl")).0.map_or(0, |known| known.len())
}

/// Forget everything about `source`.
pub fn forget(root: &Path, source: &Path) {
    let _ = std::fs::remove_dir_all(folder(root, source));
}

impl Cache {
    pub fn open(root: &Path, source: &Path) -> Result<Self> {
        let dir = folder(root, source);
        std::fs::create_dir_all(dir.join("thumbs")).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join("readings.jsonl");
        let (known, clean) = load(&path);
        if known.is_none() {
            // Not through the file below: Windows does not let a file that is open for adding
            // to be made shorter.
            let header = Header { engine: ENGINE, source: source.to_string_lossy().into_owned() };
            std::fs::write(&path, format!("{}\n", serde_json::to_string(&header)?)).with_context(|| format!("writing {}", path.display()))?;
        }
        let mut file = OpenOptions::new().append(true).open(&path).with_context(|| format!("opening {}", path.display()))?;
        if !clean {
            writeln!(file)?; // ends the line that was being written when the power went
        }
        let _ = file.set_modified(SystemTime::now());
        prune(root, &dir);
        Ok(Self { dir, known: known.unwrap_or_default(), file: Mutex::new(file) })
    }

    pub fn len(&self) -> usize {
        self.known.len()
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    /// What was read in this photo before, if the file is still the same.
    pub fn get(&self, photo: &Path, size: u64, mtime: Option<i64>) -> Option<(PhotoMeta, Reading)> {
        let l = self.known.get(&photo_id(photo)).filter(|l| l.size == size && l.mtime == mtime)?;
        let meta = PhotoMeta { path: photo.to_path_buf(), timestamp: l.time.as_deref().and_then(parse_timestamp), from_exif: l.exif };
        Some((meta, l.reading.clone()))
    }

    /// Remember a reading; from here on it survives a crash.
    pub fn put(&self, photo: &Path, size: u64, mtime: Option<i64>, meta: &PhotoMeta, reading: &Reading) -> Result<()> {
        let line = Line {
            id: photo_id(photo),
            size,
            mtime,
            time: meta.timestamp.map(format_timestamp),
            exif: meta.from_exif,
            reading: reading.clone(),
        };
        let mut text = serde_json::to_string(&line)?;
        text.push('\n');
        self.file.lock().unwrap_or_else(PoisonError::into_inner).write_all(text.as_bytes()).context("writing the readings")
    }

    pub fn thumb(&self, photo: &Path) -> PathBuf {
        self.dir.join("thumbs").join(format!("{}.jpg", photo_id(photo)))
    }
}

/// All readings in the file, and whether it ends with a whole line. `None` when there is no
/// usable file.
fn load(path: &Path) -> (Option<HashMap<String, Line>>, bool) {
    let Ok(file) = File::open(path) else { return (None, true) };
    let mut reader = BufReader::new(file);
    let mut text = String::new();
    if reader.read_line(&mut text).is_err() || serde_json::from_str::<Header>(&text).map(|h| h.engine != ENGINE).unwrap_or(true) {
        return (None, true);
    }
    let mut known = HashMap::new();
    let mut clean = true;
    loop {
        text.clear();
        match reader.read_line(&mut text) {
            Ok(0) | Err(_) => break,
            Ok(_) => clean = text.ends_with('\n'),
        }
        if let Ok(l) = serde_json::from_str::<Line>(&text) {
            known.insert(l.id.clone(), l);
        }
    }
    (Some(known), clean)
}

/// Remove what was not used for a long time, never `current`.
fn prune(root: &Path, current: &Path) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut old: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != current)
        .filter_map(|p| Some((p.join("readings.jsonl").metadata().ok()?.modified().ok()?, p)))
        .collect();
    old.sort_by_key(|o| std::cmp::Reverse(o.0));
    for (i, (used, dir)) in old.into_iter().enumerate() {
        if i + 1 >= KEEP_FOLDERS || used.elapsed().is_ok_and(|age| age > KEEP_FOR) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(p: &Path) -> PhotoMeta {
        PhotoMeta { path: p.to_path_buf(), timestamp: parse_timestamp("2026-09-08T12:00:01.250"), from_exif: true }
    }

    #[test]
    fn readings_survive_a_crash_and_follow_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, source) = (tmp.path().join("cache"), Path::new("/race"));
        let (a, b) = (Path::new("/race/a.jpg"), Path::new("/race/b.jpg"));
        let reading = Reading { width: 6000, height: 4000, ..Reading::default() };
        let c = Cache::open(&root, source).unwrap();
        assert!(c.is_empty());
        c.put(a, 10, Some(5), &meta(a), &reading).unwrap();
        drop(c);
        // The power goes while the second line is written.
        let file = folder(&root, source).join("readings.jsonl");
        OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{\"id\":\"00").unwrap();

        let c = Cache::open(&root, source).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c.get(a, 10, Some(5)), Some((meta(a), reading.clone())));
        assert_eq!(c.get(a, 11, Some(5)), None, "another file under the same name");
        assert_eq!(c.get(b, 10, Some(5)), None);
        c.put(b, 7, None, &meta(b), &reading).unwrap();
        drop(c);
        assert_eq!(Cache::open(&root, source).unwrap().len(), 2, "the torn line does no harm");
        assert_eq!((count(&root, source), count(&root, a)), (2, 0));

        // Another engine: start again.
        let text = std::fs::read_to_string(&file).unwrap().replacen(&format!("\"engine\":{ENGINE}"), "\"engine\":0", 1);
        std::fs::write(&file, text).unwrap();
        assert!(Cache::open(&root, source).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
        assert!(thumb_file(&root, source, "x").starts_with(folder(&root, source)));
        forget(&root, source);
        assert!(!folder(&root, source).exists());
    }

    #[test]
    fn only_the_last_folders_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..KEEP_FOLDERS + 3 {
            let source = PathBuf::from(format!("/race {i}"));
            drop(Cache::open(tmp.path(), &source).unwrap());
            let age = Duration::from_secs(1000 - i as u64);
            File::options().append(true).open(folder(tmp.path(), &source).join("readings.jsonl")).unwrap().set_modified(SystemTime::now() - age).unwrap();
        }
        let newest = PathBuf::from("/today");
        drop(Cache::open(tmp.path(), &newest).unwrap());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), KEEP_FOLDERS);
        assert!(folder(tmp.path(), &newest).exists() && !folder(tmp.path(), Path::new("/race 0")).exists());
    }
}

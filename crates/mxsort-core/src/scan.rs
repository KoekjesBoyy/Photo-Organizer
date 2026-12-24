//! Listing the photos in a source folder.
//!
//! Left out are hidden files and folders (names starting with `.`), the output folder (which
//! by default is *inside* the source folder, `<source>/Gesorteerd`), and every photo that is
//! in a race already. Sorting such a photo again would take it out of that race or give it a
//! double, also when a person chooses a folder above a few races, or that of one rider.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::fileops::is_double;
use crate::manifest::{load_all, Entry};
use crate::types::ScanResult;

/// Photo file extensions (matched case-insensitively).
pub const PHOTO_EXTENSIONS: &[&str] = &["jpg", "jpeg", "jpe", "png", "tif", "tiff", "webp"];

/// Name of the manifest/thumbnail folder inside the output folder.
pub const MXSORTER_DIR: &str = ".mxsorter";

/// Default output folder name (inside the source folder).
pub const DEFAULT_OUTPUT_SUBFOLDER: &str = "Gesorteerd";

/// `true` for `*.jpg`, `*.JPEG`, `*.png`, ... (by extension only).
pub fn is_photo(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .map(|e| PHOTO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// Hidden entries (`.DS_Store`, `.mxsorter`, `._foo.jpg` AppleDouble files, ...).
/// Decided on the raw bytes, so a name that is not valid UTF-8 is not silently treated
/// as hidden (such photos are listed; the file operations refuse them with a message).
pub fn is_hidden_name(name: &OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

/// A normalised form of a path for exclusion checks: canonical when the path exists,
/// otherwise absolute as given.
fn normalize(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// What the races that were not put back left in a folder.
struct Sorted {
    dir: PathBuf,
    /// Names of the folders that were made for them.
    folders: HashSet<OsString>,
    entries: Vec<Entry>,
    /// Name and size of the photos that are not where they were put.
    astray: OnceCell<HashSet<(OsString, u64)>>,
}

impl Sorted {
    fn find(dir: &Path) -> Option<Self> {
        if !dir.join(MXSORTER_DIR).is_dir() {
            return None;
        }
        let races: Vec<_> = load_all(dir).into_iter().filter(|m| !m.undone).collect();
        if races.is_empty() {
            return None;
        }
        let mut entries: Vec<Entry> = races.into_iter().flat_map(|m| m.entries).collect();
        let folders = entries.iter().filter_map(|e| Path::new(&e.dst).parent()?.file_name()).map(OsStr::to_os_string).collect();
        entries.retain(|e| !e.gone);
        Some(Self { dir: dir.to_path_buf(), folders, entries, astray: OnceCell::new() })
    }

    /// `path` is in a folder that was made for these races.
    fn holds(&self, path: &Path) -> bool {
        path.strip_prefix(&self.dir).ok().and_then(|p| p.iter().next()).is_some_and(|folder| self.folders.contains(folder))
    }

    /// A photo of these races that is not in its folder any more, because that got another
    /// name ("18 Jansen") or because a person put the photo somewhere else.
    fn lost(&self, name: &OsStr, size: u64) -> bool {
        let astray = self.astray.get_or_init(|| {
            let gone = self.entries.iter().filter(|e| !Path::new(&e.dst).exists());
            gone.filter_map(|e| Some((Path::new(&e.dst).file_name()?.to_os_string(), e.size?))).collect()
        });
        !astray.is_empty() && astray.contains(&(name.to_os_string(), size))
    }

    /// The photos by the place they came from.
    fn sources(&self) -> HashMap<(PathBuf, OsString), &Entry> {
        let mut folders: HashMap<&Path, PathBuf> = HashMap::new();
        let mut all = HashMap::new();
        for e in &self.entries {
            let src = Path::new(&e.src);
            if let (Some(dir), Some(name)) = (src.parent(), src.file_name()) {
                let dir = folders.entry(dir).or_insert_with(|| normalize(dir)).clone();
                all.insert((dir, name.to_os_string()), e);
            }
        }
        all
    }
}

/// The photos of a source folder.
#[derive(Debug, Default)]
pub struct Found {
    /// In the order of their paths.
    pub photos: Vec<PathBuf>,
    pub total_bytes: u64,
    /// Photos in subfolders that were left out.
    pub subfolder_photos: usize,
    /// Files that are not photos.
    pub unsupported: usize,
    /// Folder of a race that has photos of this folder already.
    pub race: Option<PathBuf>,
}

struct Walker<'a> {
    output: PathBuf,
    recursive: bool,
    /// Photos that are in the output folder already.
    done: HashMap<(PathBuf, OsString), &'a Entry>,
    found: Found,
}

impl Walker<'_> {
    /// `depth == 0` is the source folder, `around` the races in the folders above.
    fn walk(&mut self, dir: &Path, depth: usize, around: &[&Sorted]) {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                log::warn!("cannot read {}: {e}", dir.display());
                return;
            }
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        let here = Sorted::find(dir);
        if here.is_some() {
            self.found.race.get_or_insert_with(|| dir.to_path_buf());
        }
        let around: Vec<&Sorted> = around.iter().copied().chain(&here).collect();
        let real_dir = normalize(dir);
        for path in entries {
            let Some(name) = path.file_name() else { continue };
            if is_hidden_name(name) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if meta.is_dir() {
                if normalize(&path) != self.output && !here.as_ref().is_some_and(|s| s.holds(&path)) {
                    self.walk(&path, depth + 1, &around);
                }
            } else if meta.is_file() {
                let in_scope = self.recursive || depth == 0;
                if !is_photo(&path) {
                    self.found.unsupported += usize::from(in_scope);
                } else if let Some(s) = around.iter().find(|s| s.lost(name, meta.len())) {
                    self.found.race.get_or_insert_with(|| s.dir.clone());
                } else if self.done.get(&(real_dir.clone(), name.to_os_string())).is_some_and(|e| is_double(e, &path)) {
                    // Copied to its folders before.
                } else if in_scope {
                    self.found.total_bytes += meta.len();
                    self.found.photos.push(path);
                } else {
                    self.found.subfolder_photos += 1;
                }
            }
        }
    }
}

/// The photos in `source` that can be sorted into `output`: see the top of this file.
pub fn find_photos(source: &Path, recursive: bool, output: &Path) -> Found {
    let above: Vec<Sorted> = source.ancestors().skip(1).take(3).filter_map(Sorted::find).collect();
    if let Some(s) = above.iter().find(|s| s.holds(source)) {
        return Found { race: Some(s.dir.clone()), ..Found::default() };
    }
    let before = Sorted::find(output);
    let done = before.as_ref().map(Sorted::sources).unwrap_or_default();
    let mut walker = Walker { output: normalize(output), recursive, done, found: Found::default() };
    walker.walk(source, 0, &above.iter().collect::<Vec<_>>());
    let mut found = walker.found;
    if let Some(s) = &before {
        found.race = Some(s.dir.clone());
    }
    found
}

/// Inspect a source folder; also gives the photos. `output` is the planned output folder;
/// `None` means `<path>/Gesorteerd`.
pub fn scan_folder(path: &Path, recursive: bool, output: Option<&Path>) -> Result<(ScanResult, Vec<PathBuf>)> {
    let meta = std::fs::metadata(path).with_context(|| format!("cannot open folder {}", path.display()))?;
    if !meta.is_dir() {
        anyhow::bail!("{} is not a folder", path.display());
    }
    let output: PathBuf = output.map(Path::to_path_buf).unwrap_or_else(|| path.join(DEFAULT_OUTPUT_SUBFOLDER));
    let found = find_photos(path, recursive, &output);
    let result = ScanResult {
        path: path.to_string_lossy().into_owned(),
        photo_count: found.photos.len(),
        total_bytes: found.total_bytes,
        subfolder_photo_count: found.subfolder_photos,
        unsupported_count: found.unsupported,
        race: found.race.map(|r| r.to_string_lossy().into_owned()),
    };
    Ok((result, found.photos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Manifest, Op};
    use crate::plate::Reason;
    use crate::types::{FileMode, RunConfig};

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, p.file_name().unwrap().as_encoded_bytes()).unwrap();
    }

    fn names(found: &Found) -> Vec<String> {
        found.photos.iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect()
    }

    /// Sort photos of `source` as a run would, and leave its record.
    fn sort(source: &Path, output: &Path, mode: FileMode, photos: &[(&str, &str)]) -> Manifest {
        let config = RunConfig { source: source.to_string_lossy().into(), output: output.to_string_lossy().into(), file_mode: mode, ..RunConfig::default() };
        let mut m = Manifest::new(crate::manifest::new_run_id(), &config, "Onbekend");
        for (name, number) in photos {
            let (src, dir) = (source.join(name), output.join(number));
            let (op, dst) = match mode {
                FileMode::Move => (Op::Move, crate::fileops::move_file(&src, &dir).unwrap()),
                FileMode::Copy => (Op::Copy, crate::fileops::copy_file(&src, &dir).unwrap()),
            };
            let entry = Entry {
                src: src.to_string_lossy().into(),
                dst: dst.to_string_lossy().into(),
                op,
                number: Some(number.to_string()),
                confidence: 1.0,
                reason: Reason::Unknown,
                candidates: Vec::new(),
                timestamp: None,
                resolved: false,
                from: None,
                gone: false,
                error: None,
                size: None,
                mtime_ms: None,
            };
            m.entries.push(entry.with_identity_of(&dst));
        }
        m.finished_at = Some(crate::manifest::now_rfc3339());
        m.save().unwrap();
        m
    }

    #[test]
    fn lists_photos_and_skips_hidden_files_and_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["a.JPG", "b.jpeg", "c.txt", ".hidden.jpg", ".mxsorter/run-x.json", "sub/d.png", "sub/deeper/e.tif", "Gesorteerd/18/f.jpg"] {
            touch(&root.join(name));
        }
        let output = root.join("Gesorteerd");
        assert_eq!(names(&find_photos(root, false, &output)), ["a.JPG", "b.jpeg"]);
        assert_eq!(names(&find_photos(root, true, &output)), ["a.JPG", "b.jpeg", "d.png", "e.tif"]);
        // Another output folder: then this one is like any other.
        assert_eq!(find_photos(root, true, &root.join("Elders")).photos.len(), 5);

        let (s, photos) = scan_folder(root, false, None).unwrap();
        assert_eq!((s.photo_count, photos.len()), (2, 2));
        assert_eq!((s.subfolder_photo_count, s.unsupported_count, s.total_bytes), (2, 1, 11));
        assert_eq!(s.race, None, "there is no record of a race");
        assert!(scan_folder(&root.join("a.JPG"), true, None).is_err());
    }

    #[test]
    fn photos_of_a_race_are_not_sorted_again() {
        let dir = tempfile::tempdir().unwrap();
        let year = dir.path().join("2026");
        let (lommel, oss) = (year.join("Lommel"), year.join("Oss"));
        for name in ["Lommel/1.jpg", "Lommel/2.jpg", "Lommel/3.jpg", "Oss/4.jpg"] {
            touch(&year.join(name));
        }
        let sorted = lommel.join("Gesorteerd");
        let mut m = sort(&lommel, &sorted, FileMode::Move, &[("1.jpg", "18"), ("2.jpg", "42"), ("3.jpg", "Onbekend")]);
        let look = |at: &Path| {
            let f = find_photos(at, true, &at.join("Gesorteerd"));
            (names(&f), f.race)
        };
        let none = Vec::<String>::new;

        // Its own folder, the one with the sorted photos, that of a rider, and the one above.
        assert_eq!(look(&lommel), (none(), Some(sorted.clone())));
        assert_eq!(look(&sorted), (none(), Some(sorted.clone())));
        assert_eq!(look(&sorted.join("18")), (none(), Some(sorted.clone())));
        assert_eq!(look(&year).0, ["4.jpg"]);
        assert_eq!(look(&oss), (vec!["4.jpg".to_string()], None));

        // A second memory card, with the same names as the first.
        std::fs::write(lommel.join("1.jpg"), "another photo").unwrap();
        assert_eq!(look(&lommel), (vec!["1.jpg".to_string()], Some(sorted.clone())));

        // The rider has a name now.
        std::fs::rename(sorted.join("18"), sorted.join("18 Jansen")).unwrap();
        assert_eq!(look(&sorted), (none(), Some(sorted.clone())));
        assert_eq!(look(&sorted.join("18 Jansen")), (none(), Some(sorted.clone())));

        // Put back: they are ordinary photos again.
        std::fs::rename(sorted.join("18 Jansen"), sorted.join("18")).unwrap();
        std::fs::remove_file(lommel.join("1.jpg")).unwrap();
        crate::fileops::undo(&mut m).unwrap();
        assert_eq!(look(&lommel), (vec!["1.jpg".into(), "2.jpg".into(), "3.jpg".into()], None));
        assert_eq!(look(&year).0.len(), 4);
    }

    #[test]
    fn copied_photos_are_not_copied_again() {
        let dir = tempfile::tempdir().unwrap();
        let (source, sorted) = (dir.path().join("Lommel"), dir.path().join("Lommel/Gesorteerd"));
        touch(&source.join("1.jpg"));
        touch(&source.join("2.jpg"));
        sort(&source, &sorted, FileMode::Copy, &[("1.jpg", "18"), ("2.jpg", "42")]);
        let look = || find_photos(&source, false, &sorted);
        assert_eq!((look().photos.len(), look().race), (0, Some(sorted.clone())));
        // To another place is something else.
        assert_eq!(find_photos(&source, false, &dir.path().join("USB")).photos.len(), 2);
        // One came later, and of one the copy was thrown away.
        touch(&source.join("3.jpg"));
        std::fs::remove_file(sorted.join("42/2.jpg")).unwrap();
        assert_eq!(names(&look()), ["2.jpg", "3.jpg"]);
    }

    #[test]
    fn a_race_sorted_in_its_own_folder_leaves_room_for_more() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Lommel");
        touch(&source.join("1.jpg"));
        touch(&source.join("middag/2.jpg"));
        sort(&source, &source, FileMode::Move, &[("1.jpg", "18")]);
        let f = find_photos(&source, true, &source);
        assert_eq!((names(&f), f.race), (vec!["2.jpg".to_string()], Some(source.clone())));
        assert_eq!(names(&find_photos(&source.join("middag"), false, &source.join("middag/Gesorteerd"))), ["2.jpg"]);
    }

    #[test]
    fn extension_check_is_case_insensitive() {
        assert!(is_photo(Path::new("x.JPG")));
        assert!(is_photo(Path::new("x.TiFf")));
        assert!(!is_photo(Path::new("x.jpg.txt")));
        assert!(!is_photo(Path::new("jpg")));
    }
}

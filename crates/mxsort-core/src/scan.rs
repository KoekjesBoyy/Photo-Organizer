//! Listing photos in a source folder.
//!
//! Hidden files and folders (names starting with `.`), any `.mxsorter` folder and the
//! given exclude paths (normally the output folder, which by default lives *inside* the
//! source folder as `<source>/Gesorteerd`) are never visited.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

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

struct Walker {
    excludes: Vec<PathBuf>,
    recursive: bool,
    photos: Vec<PathBuf>,
    subfolder_photos: usize,
    unsupported: usize,
    total_bytes: u64,
}

impl Walker {
    fn is_excluded(&self, dir: &Path) -> bool {
        if self.excludes.is_empty() {
            return false;
        }
        let n = normalize(dir);
        self.excludes.iter().any(|e| *e == n || *e == dir)
    }

    /// `depth == 0` is the root. When not recursive, deeper photos are only counted.
    fn walk(&mut self, dir: &Path, depth: usize) {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) => {
                log::warn!("cannot read {}: {e}", dir.display());
                return;
            }
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for path in entries {
            let name = match path.file_name() {
                Some(n) => n,
                None => continue,
            };
            if is_hidden_name(name) || name == MXSORTER_DIR {
                continue;
            }
            let meta = match std::fs::metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_dir() {
                if self.is_excluded(&path) {
                    continue;
                }
                self.walk(&path, depth + 1);
            } else if meta.is_file() {
                let in_scope = self.recursive || depth == 0;
                if is_photo(&path) {
                    if in_scope {
                        self.total_bytes += meta.len();
                        self.photos.push(path);
                    } else {
                        self.subfolder_photos += 1;
                    }
                } else if in_scope {
                    self.unsupported += 1;
                }
            }
        }
    }
}

fn walker(root: &Path, recursive: bool, exclude: &[PathBuf]) -> Walker {
    let mut excludes: Vec<PathBuf> = exclude.iter().map(|p| normalize(p)).collect();
    excludes.extend(exclude.iter().cloned());
    let mut w = Walker { excludes, recursive, photos: Vec::new(), subfolder_photos: 0, unsupported: 0, total_bytes: 0 };
    w.walk(root, 0);
    w
}

/// All photos under `root` (sorted by path), optionally recursive, never inside `exclude`
/// folders, hidden entries or `.mxsorter`.
pub fn list_photos(root: &Path, recursive: bool, exclude: &[PathBuf]) -> Vec<PathBuf> {
    walker(root, recursive, exclude).photos
}

/// Inspect a source folder. `output` is the planned output folder (excluded from the
/// scan and checked for an earlier run); `None` means `<path>/Gesorteerd`.
pub fn scan_folder(path: &Path, recursive: bool, output: Option<&Path>) -> Result<ScanResult> {
    let meta = std::fs::metadata(path).with_context(|| format!("cannot open folder {}", path.display()))?;
    if !meta.is_dir() {
        anyhow::bail!("{} is not a folder", path.display());
    }
    let output: PathBuf = output.map(Path::to_path_buf).unwrap_or_else(|| path.join(DEFAULT_OUTPUT_SUBFOLDER));
    let w = walker(path, recursive, std::slice::from_ref(&output));
    let sample_files = w
        .photos
        .iter()
        .take(5)
        .filter_map(|p| p.file_name().and_then(OsStr::to_str).map(str::to_string))
        .collect();
    let already_sorted = path.join(MXSORTER_DIR).exists() || output.join(MXSORTER_DIR).exists();
    Ok(ScanResult {
        path: path.to_string_lossy().into_owned(),
        photo_count: w.photos.len(),
        total_bytes: w.total_bytes,
        sample_files,
        subfolder_photo_count: w.subfolder_photos,
        unsupported_count: w.unsupported,
        already_sorted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn lists_photos_and_skips_hidden_output_and_mxsorter() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("a.JPG"));
        touch(&root.join("b.jpeg"));
        touch(&root.join("c.txt"));
        touch(&root.join(".hidden.jpg"));
        touch(&root.join(".mxsorter/run-x.json"));
        touch(&root.join("sub/d.png"));
        touch(&root.join("sub/deeper/e.tif"));
        touch(&root.join("Gesorteerd/18/f.jpg"));
        touch(&root.join("Gesorteerd/.mxsorter/run-1.json"));

        let flat = list_photos(root, false, &[root.join("Gesorteerd")]);
        let names: Vec<String> = flat.iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, vec!["a.JPG", "b.jpeg"]);

        let deep = list_photos(root, true, &[root.join("Gesorteerd")]);
        let names: Vec<String> = deep.iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, vec!["a.JPG", "b.jpeg", "d.png", "e.tif"]);

        // Without the exclusion the output folder would be scanned too.
        let all = list_photos(root, true, &[]);
        assert_eq!(all.len(), 5);

        let s = scan_folder(root, false, None).unwrap();
        assert_eq!(s.photo_count, 2);
        assert_eq!(s.subfolder_photo_count, 2);
        assert_eq!(s.unsupported_count, 1);
        assert!(s.already_sorted, "output/.mxsorter exists");
        assert_eq!(s.sample_files, vec!["a.JPG", "b.jpeg"]);
        assert_eq!(s.total_bytes, 2);

        let fresh = tempfile::tempdir().unwrap();
        touch(&fresh.path().join("x.webp"));
        let s = scan_folder(fresh.path(), true, None).unwrap();
        assert!(!s.already_sorted);
        assert_eq!(s.photo_count, 1);
    }

    #[test]
    fn extension_check_is_case_insensitive() {
        assert!(is_photo(Path::new("x.JPG")));
        assert!(is_photo(Path::new("x.TiFf")));
        assert!(!is_photo(Path::new("x.jpg.txt")));
        assert!(!is_photo(Path::new("jpg")));
    }
}

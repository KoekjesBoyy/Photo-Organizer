//! The run manifest: `<output>/.mxsorter/run-<run_id>.json`, one entry per physical file
//! operation. Undo replays it backwards; the review screen reads the unknown entries.
//!
//! Next to it lives the **journal** `<output>/.mxsorter/run-<run_id>.jsonl`: one JSON line
//! per completed file operation, flushed immediately, written *before* the operation
//! counts as done in memory. The `.json` is only written periodically and at the end, so
//! after a crash, force-quit or power loss the journal is the complete record;
//! [`Manifest::load`] merges journal lines that are missing from the `.json`.

use std::collections::HashSet;
use std::io::{BufRead, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{Local, SecondsFormat};
use serde::{Deserialize, Serialize};

use crate::plate::Reason;
use crate::scan::MXSORTER_DIR;
use crate::types::{Candidate, FailedFile, FileMode, RunConfig, RunSummary};

pub const MANIFEST_VERSION: u32 = 1;

/// Physical operation recorded in an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Move,
    Copy,
}

impl From<FileMode> for Op {
    fn from(m: FileMode) -> Self {
        match m {
            FileMode::Move => Op::Move,
            FileMode::Copy => Op::Copy,
        }
    }
}

/// One file operation. `src` is always the photo's ORIGINAL location in the source
/// folder (also for manual assignments), `dst` where the operation put it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub src: String,
    pub dst: String,
    pub op: Op,
    /// Folder number; `None` = unknown folder.
    pub number: Option<String>,
    pub confidence: f32,
    pub reason: Reason,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    /// Capture time `YYYY-MM-DDTHH:MM:SS.mmm`.
    #[serde(default)]
    pub timestamp: Option<String>,
    /// Cached candidate crops (JPEG files), aligned with `candidates`.
    #[serde(default)]
    pub crop_paths: Vec<String>,
    /// An unknown entry the user has dealt with (assigned or explicitly left).
    #[serde(default)]
    pub resolved: bool,
    /// Why the photo could not be analysed (corrupt file, ...); such photos go to the unknown folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Size of the file at `dst` right after the operation (identity check for undo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Modified time of the file at `dst` right after the operation, Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
}

impl Entry {
    /// Record the size and modified time of the file now at `dst` (best effort).
    pub fn with_identity_of(mut self, path: &Path) -> Self {
        if let Some((size, mtime_ms)) = file_identity(path) {
            self.size = Some(size);
            self.mtime_ms = mtime_ms;
        }
        self
    }
}

/// `(size, modified time in Unix milliseconds)` of a file, `None` when it cannot be read.
pub fn file_identity(path: &Path) -> Option<(u64, Option<i64>)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_ms = meta.modified().ok().and_then(|t| {
        t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64).or_else(|| {
            std::time::UNIX_EPOCH.duration_since(t).ok().map(|d| -(d.as_millis() as i64))
        })
    });
    Some((meta.len(), mtime_ms))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// Photos whose primary operation succeeded.
    pub total: usize,
    pub sorted: usize,
    pub unknown: usize,
    pub multi: usize,
    /// Photos left in place because their move/copy failed (not part of `total`).
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub run_id: String,
    pub version: u32,
    pub source: String,
    pub output: String,
    pub config: RunConfig,
    /// Name of the unknown folder (inside `output`).
    pub unknown_folder: String,
    /// RFC 3339 local time.
    pub started_at: String,
    /// RFC 3339 local time; `null` while running (or after a crash).
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub undone: bool,
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub stats: Stats,
    /// Photos that could not be moved/copied; they are still at their original location.
    #[serde(default)]
    pub failed: Vec<FailedFile>,
}

impl Manifest {
    pub fn new(run_id: impl Into<String>, config: &RunConfig, unknown_folder: &str) -> Self {
        Self {
            run_id: run_id.into(),
            version: MANIFEST_VERSION,
            source: config.source.clone(),
            output: config.output.clone(),
            config: config.clone(),
            unknown_folder: unknown_folder.to_string(),
            started_at: now_rfc3339(),
            finished_at: None,
            cancelled: false,
            undone: false,
            entries: Vec::new(),
            stats: Stats::default(),
            failed: Vec::new(),
        }
    }

    pub fn path(&self) -> PathBuf {
        manifest_path(Path::new(&self.output), &self.run_id)
    }

    pub fn journal_path(&self) -> PathBuf {
        journal_path(Path::new(&self.output), &self.run_id)
    }

    /// Absolute path of the unknown folder.
    pub fn unknown_dir(&self) -> PathBuf {
        Path::new(&self.output).join(&self.unknown_folder)
    }

    /// Write atomically (temp file + rename) to `<output>/.mxsorter/run-<run_id>.json`.
    pub fn save(&self) -> Result<PathBuf> {
        let path = self.path();
        let json = serde_json::to_vec_pretty(self).context("serializing the manifest")?;
        write_atomic(&path, &json)?;
        Ok(path)
    }

    /// Load a run: the `.json` manifest, completed with any journal lines it lacks. A run
    /// whose `.json` is missing or unreadable (crash before the first save, disk full,
    /// ...) is rebuilt from the journal alone.
    pub fn load(output: &Path, run_id: &str) -> Result<Self> {
        validate_run_id(run_id)?;
        let path = manifest_path(output, run_id);
        let jpath = journal_path(output, run_id);
        let json = if path.exists() { Some(Self::load_path(&path)) } else { None };
        // A `.json` with `finished_at` that is at least as new as the journal was written
        // after the last operation (the final save, an undo, an assignment): it is
        // complete and the journal need not be read again. An assignment whose save
        // failed leaves the journal newer, so its entry is still merged.
        let complete = matches!(&json, Some(Ok(m)) if m.finished_at.is_some()) && !newer_than(&jpath, &path);
        let journal = if complete { None } else { read_journal(&jpath) };
        match (json, journal) {
            (Some(Ok(m)), None) => Ok(m),
            (Some(Ok(mut m)), Some(j)) => {
                m.merge_journal(j);
                Ok(m)
            }
            (Some(Err(e)), Some(j)) if j.header.is_some() => {
                log::warn!("{e:#}; rebuilding run {run_id} from its journal");
                Ok(Self::from_journal(j))
            }
            (Some(Err(e)), _) => Err(e),
            (None, Some(j)) if j.header.is_some() => Ok(Self::from_journal(j)),
            (None, Some(_)) => bail!("journal of run {run_id} has no header and its manifest is missing"),
            (None, None) => bail!("manifest {} not found", path.display()),
        }
    }

    pub fn load_path(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading manifest {}", path.display()))?;
        let m: Manifest = serde_json::from_slice(&bytes).with_context(|| format!("parsing manifest {}", path.display()))?;
        if m.version > MANIFEST_VERSION {
            bail!("manifest {} was written by a newer version ({})", path.display(), m.version);
        }
        Ok(m)
    }

    fn from_journal(j: JournalData) -> Self {
        let mut m = j.header.clone().expect("journal header");
        m.entries.clear();
        m.failed.clear();
        m.merge_journal(j);
        m
    }

    /// Add journal records that are not in this manifest (same `src`, `dst` and `op`),
    /// and the journal's end-of-run record when the manifest has none.
    fn merge_journal(&mut self, j: JournalData) {
        let mut seen: HashSet<(String, String, Op)> = self.entries.iter().map(|e| (e.src.clone(), e.dst.clone(), e.op)).collect();
        for e in j.entries {
            if seen.insert((e.src.clone(), e.dst.clone(), e.op)) {
                self.entries.push(e);
            }
        }
        let mut seen_failed: HashSet<(String, String)> = self.failed.iter().map(|f| (f.file.clone(), f.message.clone())).collect();
        for f in j.failed {
            if seen_failed.insert((f.file.clone(), f.message.clone())) {
                self.failed.push(f);
            }
        }
        if self.finished_at.is_none() {
            if let Some(end) = j.finished {
                self.finished_at = Some(end.finished_at);
                self.cancelled = end.cancelled;
                self.stats = end.stats;
            }
        }
        if self.stats.failed < self.failed.len() {
            self.stats.failed = self.failed.len();
        }
    }

    pub fn summary(&self) -> RunSummary {
        RunSummary {
            run_id: self.run_id.clone(),
            started_at: self.started_at.clone(),
            finished_at: self.finished_at.clone(),
            total: self.stats.total,
            sorted: self.stats.sorted,
            unknown: self.stats.unknown,
            failed: self.failed.len().max(self.stats.failed),
            output: self.output.clone(),
            undone: self.undone,
            cancelled: self.cancelled,
            crashed: self.finished_at.is_none() && !self.cancelled,
        }
    }
}

/// `<output>/.mxsorter`
pub fn manifest_dir(output: &Path) -> PathBuf {
    output.join(MXSORTER_DIR)
}

/// `<output>/.mxsorter/run-<run_id>.json`
pub fn manifest_path(output: &Path, run_id: &str) -> PathBuf {
    manifest_dir(output).join(format!("run-{run_id}.json"))
}

/// `<output>/.mxsorter/run-<run_id>.jsonl`
pub fn journal_path(output: &Path, run_id: &str) -> PathBuf {
    manifest_dir(output).join(format!("run-{run_id}.jsonl"))
}

/// Run ids are `YYYYMMDD-HHMMSS-xxxx`; anything else (e.g. `../`) is refused.
pub fn validate_run_id(run_id: &str) -> Result<()> {
    if run_id.is_empty() || !run_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid run id {run_id:?}");
    }
    Ok(())
}

/// All runs in `<output>/.mxsorter` (manifests and journal-only crashed runs), newest
/// first. Unreadable files are skipped.
pub fn list_runs(output: &Path) -> Vec<RunSummary> {
    let dir = manifest_dir(output);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut ids: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            let rest = name.strip_prefix("run-")?;
            rest.strip_suffix(".json").or_else(|| rest.strip_suffix(".jsonl")).map(str::to_string)
        })
        .filter(|id| validate_run_id(id).is_ok())
        .collect();
    ids.sort();
    ids.dedup();
    let mut runs: Vec<RunSummary> = ids
        .into_iter()
        .filter_map(|id| match Manifest::load(output, &id) {
            Ok(m) => Some(m.summary()),
            Err(err) => {
                log::warn!("skipping run {id}: {err:#}");
                None
            }
        })
        .collect();
    runs.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| b.run_id.cmp(&a.run_id)));
    runs
}

/// `YYYYMMDD-HHMMSS-xxxx` (local time + 4 random hex digits).
pub fn new_run_id() -> String {
    format!("{}-{:04x}", Local::now().format("%Y%m%d-%H%M%S"), fastrand::u16(..))
}

/// Current local time as RFC 3339 (`2026-09-08T15:30:12+02:00`).
pub fn now_rfc3339() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

/// Write `bytes` to `path` via a temporary file in the same folder + rename, creating
/// parent folders as needed. A crash never leaves a half-written file behind. The
/// rename replaces an existing file on every platform (`std::fs::rename` uses
/// `MOVEFILE_REPLACE_EXISTING` / `FILE_RENAME_FLAG_REPLACE_IF_EXISTS` on Windows); a
/// transient failure (Windows sharing violation from a sync client or virus scanner
/// holding the old file) is retried a few times.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("path has no parent folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    let mut last = None;
    for attempt in 0..4u32 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(50 * (1 << attempt)));
        }
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.expect("at least one attempt")).with_context(|| format!("replacing {}", path.display()))
}

// ---------------------------------------------------------------------------------------
// Journal
// ---------------------------------------------------------------------------------------

/// One line of the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum JournalLine {
    /// First line: the manifest without entries (so a run can be rebuilt without its `.json`).
    Header { run: Manifest },
    Entry { entry: Entry },
    Failed { file: String, message: String },
    Finished { finished_at: String, cancelled: bool, stats: Stats },
}

#[derive(Debug, Clone, Default)]
struct Finished {
    finished_at: String,
    cancelled: bool,
    stats: Stats,
}

/// Everything read back from a journal file.
#[derive(Debug, Clone, Default)]
struct JournalData {
    header: Option<Manifest>,
    entries: Vec<Entry>,
    failed: Vec<FailedFile>,
    finished: Option<Finished>,
}

/// `true` when `a` exists and was modified after `b` (or `b`'s time cannot be read).
fn newer_than(a: &Path, b: &Path) -> bool {
    let Ok(ta) = std::fs::metadata(a).and_then(|m| m.modified()) else { return false };
    match std::fs::metadata(b).and_then(|m| m.modified()) {
        Ok(tb) => ta > tb,
        Err(_) => true,
    }
}

/// `true` for an empty file or one whose last byte is `\n`.
fn ends_with_newline(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return true };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return true };
    if len == 0 {
        return true;
    }
    let mut last = [0u8; 1];
    f.seek(SeekFrom::End(-1)).is_ok() && f.read_exact(&mut last).is_ok() && last[0] == b'\n'
}

/// Read a journal; a truncated or corrupt line (crash mid-write) is skipped with a
/// warning. `None` when the file does not exist or cannot be read.
fn read_journal(path: &Path) -> Option<JournalData> {
    let file = std::fs::File::open(path).ok()?;
    let mut data = JournalData::default();
    for (n, line) in std::io::BufReader::new(file).lines().enumerate() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                log::warn!("{}: unreadable line {}: {e}", path.display(), n + 1);
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<JournalLine>(&line) {
            Ok(JournalLine::Header { run }) => data.header = Some(run),
            Ok(JournalLine::Entry { entry }) => data.entries.push(entry),
            Ok(JournalLine::Failed { file, message }) => data.failed.push(FailedFile { file, message }),
            Ok(JournalLine::Finished { finished_at, cancelled, stats }) => {
                data.finished = Some(Finished { finished_at, cancelled, stats })
            }
            Err(e) => log::warn!("{}: skipping line {}: {e}", path.display(), n + 1),
        }
    }
    Some(data)
}

/// Append-only record of a run's file operations (see the module docs).
pub struct Journal {
    path: PathBuf,
    file: BufWriter<std::fs::File>,
}

impl Journal {
    /// Start a new journal for `manifest` (any previous file with the same run id is
    /// truncated) and write the header line.
    pub fn create(manifest: &Manifest) -> Result<Self> {
        let path = manifest.journal_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let file = std::fs::File::create(&path).with_context(|| format!("creating journal {}", path.display()))?;
        let mut j = Self { path, file: BufWriter::new(file) };
        j.write_header(manifest)?;
        Ok(j)
    }

    /// Open the journal of an existing run for appending (manual assignments); a run
    /// without a journal (older version) gets one, starting with a header.
    pub fn open_append(manifest: &Manifest) -> Result<Self> {
        let path = manifest.journal_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let existed = path.exists();
        // A crash mid-write leaves a torn last line without a newline; terminate it so
        // the next record does not get glued to it (both would be unreadable).
        let torn = existed && !ends_with_newline(&path);
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .with_context(|| format!("opening journal {}", path.display()))?;
        let mut j = Self { path, file: BufWriter::new(file) };
        if torn {
            j.file.write_all(b"\n").with_context(|| format!("writing journal {}", j.path.display()))?;
        }
        if !existed {
            j.write_header(manifest)?;
        }
        Ok(j)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn write_header(&mut self, manifest: &Manifest) -> Result<()> {
        let mut run = manifest.clone();
        run.entries.clear();
        run.failed.clear();
        self.write_line(&JournalLine::Header { run })
    }

    fn write_line(&mut self, line: &JournalLine) -> Result<()> {
        let mut bytes = serde_json::to_vec(line).context("serializing a journal line")?;
        bytes.push(b'\n');
        self.file.write_all(&bytes).and_then(|()| self.file.flush()).with_context(|| format!("writing journal {}", self.path.display()))
    }

    /// Record a completed file operation (written and flushed before returning).
    pub fn entry(&mut self, entry: &Entry) -> Result<()> {
        self.write_line(&JournalLine::Entry { entry: entry.clone() })
    }

    /// Record a photo that could not be moved/copied.
    pub fn failed(&mut self, f: &FailedFile) -> Result<()> {
        self.write_line(&JournalLine::Failed { file: f.file.clone(), message: f.message.clone() })
    }

    /// Record the end of the run and sync the file to disk.
    pub fn finish(&mut self, manifest: &Manifest) -> Result<()> {
        self.write_line(&JournalLine::Finished {
            finished_at: manifest.finished_at.clone().unwrap_or_else(now_rfc3339),
            cancelled: manifest.cancelled,
            stats: manifest.stats,
        })?;
        self.sync()
    }

    /// Push buffered data to disk (best effort on platforms without fsync).
    pub fn sync(&mut self) -> Result<()> {
        self.file.flush().and_then(|()| self.file.get_ref().sync_all()).with_context(|| format!("syncing journal {}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(src: &str, dst: &str, op: Op, number: Option<&str>) -> Entry {
        Entry {
            src: src.into(),
            dst: dst.into(),
            op,
            number: number.map(str::to_string),
            confidence: 0.91,
            reason: if number.is_some() { Reason::Ocr } else { Reason::Unknown },
            candidates: vec![Candidate { number: "18".into(), score: 0.91, crop: None }],
            timestamp: Some("2026-09-08T12:00:00.000".into()),
            crop_paths: vec![],
            resolved: false,
            error: None,
            size: Some(4),
            mtime_ms: Some(1_757_332_800_000),
        }
    }

    #[test]
    fn save_load_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut cfg = RunConfig::default();
        cfg.source = dir.path().to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-120000-ab12", &cfg, "Onbekend");
        m.entries.push(entry("/a/x.jpg", "/b/18/x.jpg", Op::Move, Some("18")));
        m.stats = Stats { total: 1, sorted: 1, unknown: 0, multi: 0, failed: 0 };
        let p = m.save().unwrap();
        assert_eq!(p, output.join(".mxsorter/run-20260908-120000-ab12.json"));
        assert!(!output.join(".mxsorter").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        let loaded = Manifest::load(&output, "20260908-120000-ab12").unwrap();
        assert_eq!(loaded, m);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["entries"][0]["op"], "move");
        assert_eq!(v["entries"][0]["reason"], "ocr");
        assert_eq!(v["entries"][0]["size"], 4);
        assert_eq!(v["finished_at"], serde_json::Value::Null);
        assert!(v["entries"][0].get("error").is_none());
        assert_eq!(v["failed"], serde_json::json!([]));
        let s = loaded.summary();
        assert!(s.crashed && s.finished_at.is_none() && !s.cancelled && s.failed == 0);

        // an older run and a broken file
        let mut older = m.clone();
        older.run_id = "20260907-120000-0000".into();
        older.started_at = "2026-09-07T12:00:00+02:00".into();
        older.finished_at = Some("2026-09-07T12:01:00+02:00".into());
        older.save().unwrap();
        std::fs::write(output.join(".mxsorter/run-broken.json"), b"{").unwrap();
        let runs = list_runs(&output);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].run_id, "20260908-120000-ab12");
        assert_eq!(runs[1].run_id, "20260907-120000-0000");
        assert!(!runs[1].crashed);
        assert!(Manifest::load(&output, "../x").is_err());
        assert!(list_runs(&dir.path().join("nothing")).is_empty());
    }

    #[test]
    fn old_manifests_without_new_fields_still_load() {
        let json = r#"{"run_id":"20260901-100000-0001","version":1,"source":"/s","output":"/o",
            "config":{"source":"/s","output":"/o"},"unknown_folder":"Onbekend",
            "started_at":"2026-09-01T10:00:00+02:00",
            "entries":[{"src":"/s/a.jpg","dst":"/o/18/a.jpg","op":"move","number":"18","confidence":0.9,"reason":"ocr"}],
            "stats":{"total":1,"sorted":1,"unknown":0,"multi":0}}"#;
        let m: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.entries[0].size, None);
        assert_eq!(m.entries[0].mtime_ms, None);
        assert!(m.failed.is_empty());
        assert_eq!(m.stats.failed, 0);
    }

    #[test]
    fn journal_recovers_a_crashed_run() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut cfg = RunConfig::default();
        cfg.source = dir.path().to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-130000-0001", &cfg, "Onbekend");

        // The run saves an empty manifest, then journals three operations and one failure
        // ... and dies before the next save.
        m.save().unwrap();
        let mut j = Journal::create(&m).unwrap();
        let e1 = entry("/s/a.jpg", "/o/18/a.jpg", Op::Move, Some("18"));
        let e2 = entry("/s/a.jpg", "/o/42/a.jpg", Op::Copy, Some("42"));
        let e3 = entry("/s/b.jpg", "/o/Onbekend/b.jpg", Op::Move, None);
        j.entry(&e1).unwrap();
        j.entry(&e2).unwrap();
        j.failed(&FailedFile { file: "/s/c.jpg".into(), message: "boom".into() }).unwrap();
        j.entry(&e3).unwrap();
        drop(j);
        // a torn last line, as after a crash mid-write
        {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new().append(true).open(m.journal_path()).unwrap();
            f.write_all(b"{\"kind\":\"entry\",\"entry\":{\"src\":\"/s/d.jpg\",\"ds").unwrap();
        }

        let loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.entries, vec![e1.clone(), e2.clone(), e3.clone()]);
        assert_eq!(loaded.failed.len(), 1);
        assert_eq!(loaded.failed[0].file, "/s/c.jpg");
        assert!(loaded.finished_at.is_none());
        assert!(loaded.summary().crashed);
        assert_eq!(loaded.summary().failed, 1);
        assert_eq!(list_runs(&output).len(), 1);

        // A manifest that has a prefix of the entries gets the rest merged, in order.
        m.entries = vec![e1.clone()];
        m.save().unwrap();
        let loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.entries, vec![e1.clone(), e2.clone(), e3.clone()]);

        // Saving the merged manifest makes the .json complete; loading again changes nothing.
        loaded.save().unwrap();
        let again = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(again, loaded);

        // Without any .json the journal header is enough.
        std::fs::remove_file(m.path()).unwrap();
        let from_journal = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(from_journal.run_id, m.run_id);
        assert_eq!(from_journal.entries.len(), 3);
        assert_eq!(from_journal.unknown_folder, "Onbekend");
        let runs = list_runs(&output);
        assert_eq!(runs.len(), 1, "journal-only runs are listed");
        assert!(runs[0].crashed);

        // The end-of-run line marks it finished when the .json could not be written.
        let mut done = from_journal.clone();
        done.finished_at = Some("2026-09-08T13:05:00+02:00".into());
        done.stats = Stats { total: 2, sorted: 1, unknown: 1, multi: 1, failed: 1 };
        Journal::open_append(&done).unwrap().finish(&done).unwrap();
        let loaded = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(loaded.finished_at.as_deref(), Some("2026-09-08T13:05:00+02:00"));
        assert_eq!(loaded.stats.total, 2);
        assert!(!loaded.summary().crashed);

        // A finished, complete .json: the journal is not consulted (a stale line is ignored) ...
        loaded.save().unwrap();
        let stale = entry("/s/zzz.jpg", "/o/1/zzz.jpg", Op::Move, Some("1"));
        {
            let mut j = Journal::open_append(&loaded).unwrap();
            j.entry(&stale).unwrap();
        }
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        std::fs::OpenOptions::new().write(true).open(loaded.journal_path()).unwrap().set_modified(old).unwrap();
        assert_eq!(Manifest::load(&output, &m.run_id).unwrap().entries.len(), 3);
        // ... unless the journal is newer than the .json: an assignment whose save failed.
        let now = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::OpenOptions::new().write(true).open(loaded.journal_path()).unwrap().set_modified(now).unwrap();
        let merged = Manifest::load(&output, &m.run_id).unwrap();
        assert_eq!(merged.entries.len(), 4);
        assert_eq!(merged.entries[3].src, "/s/zzz.jpg");
    }

    #[test]
    fn run_ids_look_right() {
        let id = new_run_id();
        assert_eq!(id.len(), 8 + 1 + 6 + 1 + 4, "{id}");
        validate_run_id(&id).unwrap();
        assert!(now_rfc3339().contains('T'));
    }

    #[test]
    fn atomic_write_replaces_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/x.json");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(dir.path().join("sub")).unwrap().count(), 1, "no temp file left");
    }
}

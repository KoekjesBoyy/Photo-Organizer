//! The record of a run: what was going to happen with every photo, what did happen, and what
//! was changed by hand afterwards. Undo replays it backwards.
//!
//! The **journal** `<output>/.mxsorter/run-<run_id>.jsonl` is the truth. It starts with the
//! run itself and the complete plan, then gets one line per file operation, written right
//! after the operation. Next to it `<output>/.mxsorter/run-<run_id>.json` is a copy that is
//! easier to read; it is written now and then and may lag behind. [`Manifest::load`]
//! combines the two, so after a crash or a power cut nothing is missing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{Local, SecondsFormat};
use serde::{Deserialize, Serialize};

use crate::plate::Reason;
use crate::scan::MXSORTER_DIR;
use crate::types::{Candidate, FailedFile, FileMode, NumberCount, RunConfig, RunResult, RunSummary};

pub const MANIFEST_VERSION: u32 = 2;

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
    /// In the unknown folder because a person looked and left it there.
    #[serde(default)]
    pub resolved: bool,
    /// Moved by hand from here: the entry that had put it there is `gone`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// There is no file at `dst` any more: it went to another folder, or was a copy too many.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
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

/// What is going to happen with one photo. This is decided for all photos before the first
/// one moves, so that an interrupted run can finish exactly what it started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub src: String,
    /// The photo itself goes to the first one, copies to the others; none = unknown.
    pub numbers: Vec<String>,
    pub confidence: f32,
    pub reason: Reason,
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The folder of a run has another name or place than at the time: how its paths change.
struct Moved {
    /// Folders as they were, in parts, and where they are now.
    folders: Vec<(Vec<String>, PathBuf)>,
}

/// The folders and the name in a path, also in one from another kind of computer (a race on
/// an external disk).
fn parts(path: &str) -> Vec<&str> {
    let windows = path.starts_with(r"\\") || path.as_bytes().get(1) == Some(&b':');
    path.split(|c| c == '/' || (windows && c == '\\')).filter(|p| !p.is_empty()).collect()
}

impl Moved {
    /// `None` when the run in `run` still is where it was.
    fn find(run: &Manifest, output: &Path) -> Option<Self> {
        let owned = |path: &str| -> Vec<String> { parts(path).into_iter().map(str::to_string).collect() };
        let (was, now) = (owned(&run.output), owned(&output.to_string_lossy()));
        if was.is_empty() || was == now {
            return None;
        }
        let mut folders = vec![(was.clone(), output.to_path_buf())];
        // The sorted folder is usually inside the one with the photos, so that one moved too.
        let source = owned(&run.source);
        if was.starts_with(&source) {
            if let Some(up) = output.ancestors().nth(was.len() - source.len()) {
                folders.push((source, up.to_path_buf()));
            }
        }
        Some(Self { folders })
    }

    fn follow(&self, path: &mut String) {
        let old = parts(path);
        for (was, now) in &self.folders {
            if old.len() >= was.len() && old.iter().zip(was).all(|(a, b)| a == b) {
                let mut new = now.clone();
                new.extend(&old[was.len()..]);
                *path = new.to_string_lossy().into_owned();
                return;
            }
        }
    }
}

impl Entry {
    fn follow(&mut self, moved: &Moved) {
        moved.follow(&mut self.src);
        moved.follow(&mut self.dst);
        if let Some(from) = &mut self.from {
            moved.follow(from);
        }
    }

    /// In the unknown folder, and nobody has looked at it yet.
    pub fn is_open(&self) -> bool {
        self.number.is_none() && !self.resolved && !self.gone
    }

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

    /// Load a run: the `.json` file completed with what only the journal knows. A missing or
    /// unreadable `.json` is no problem, the journal is enough. The folder may have got another
    /// name or place since the run: every path in what comes back is one of today.
    pub fn load(output: &Path, run_id: &str) -> Result<Self> {
        validate_run_id(run_id)?;
        let output = &std::path::absolute(output).unwrap_or_else(|_| output.to_path_buf());
        let path = manifest_path(output, run_id);
        let mut json = if path.exists() { Some(Self::load_path(&path)) } else { None };
        if let Some(Ok(m)) = &mut json {
            if let Some(moved) = Moved::find(m, output) {
                m.follow(&moved);
            }
        }
        let journal = read_journal(output, run_id);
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

    fn follow(&mut self, moved: &Moved) {
        for path in [&mut self.source, &mut self.output, &mut self.config.source, &mut self.config.output] {
            moved.follow(path);
        }
        self.entries.iter_mut().for_each(|e| e.follow(moved));
        self.failed.iter_mut().for_each(|f| moved.follow(&mut f.file));
    }

    fn from_journal(j: JournalData) -> Self {
        let mut m = j.header.clone().expect("journal header");
        m.entries.clear();
        m.failed.clear();
        m.merge_journal(j);
        m
    }

    /// Add what only the journal knows. Both lists have the same order, the one in the
    /// `.json` may just stop earlier; a photo can come back to a folder it was in before,
    /// so equal entries are counted, not only recognised.
    fn merge_journal(&mut self, j: JournalData) {
        let key = |e: &Entry| (e.src.clone(), e.dst.clone(), e.op);
        let mut known: HashMap<(String, String, Op), Vec<usize>> = HashMap::new();
        for (i, e) in self.entries.iter().enumerate().rev() {
            known.entry(key(e)).or_default().push(i);
        }
        // Entry that put a file at a path, among those seen so far.
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut last_of: HashMap<String, usize> = HashMap::new();
        for event in j.events {
            match event {
                Event::Entry(e) => {
                    let i = match known.get_mut(&key(&e)).and_then(Vec::pop) {
                        Some(i) => i,
                        None => {
                            self.entries.push(*e);
                            self.entries.len() - 1
                        }
                    };
                    if let Some(old) = self.entries[i].from.as_ref().and_then(|f| at.get(f)) {
                        self.entries[*old].gone = true;
                    }
                    at.insert(self.entries[i].dst.clone(), i);
                    last_of.insert(self.entries[i].src.clone(), i);
                }
                Event::Gone(dst) => {
                    if let Some(i) = at.get(&dst) {
                        self.entries[*i].gone = true;
                    }
                }
                Event::Seen(src, seen) => {
                    if let Some(i) = last_of.get(&src) {
                        self.entries[*i].resolved = seen;
                    }
                }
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
            }
        }
        self.recount();
    }

    /// Bring `stats` up to date with the entries.
    pub fn recount(&mut self) {
        let mut folders: HashMap<&str, usize> = HashMap::new();
        for e in self.entries.iter().filter(|e| !e.gone) {
            *folders.entry(e.src.as_str()).or_default() += usize::from(e.number.is_some());
        }
        self.stats = Stats {
            total: folders.len(),
            sorted: folders.values().filter(|n| **n == 1).count(),
            unknown: folders.values().filter(|n| **n == 0).count(),
            multi: folders.values().filter(|n| **n > 1).count(),
            failed: self.failed.len(),
        };
    }

    /// Photos in the unknown folder that nobody has looked at yet.
    pub fn open(&self) -> usize {
        self.entries.iter().filter(|e| e.is_open()).count()
    }

    /// Photos per number, in the order of the numbers.
    pub fn per_number(&self) -> Vec<NumberCount> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for n in self.entries.iter().filter(|e| !e.gone).filter_map(|e| e.number.as_deref()) {
            *counts.entry(n).or_default() += 1;
        }
        let mut v: Vec<NumberCount> = counts.into_iter().map(|(n, count)| NumberCount { number: n.to_string(), count }).collect();
        v.sort_by_key(|n| number_sort_key(&n.number));
        v
    }

    /// The report of the run as it is now.
    pub fn result(&self) -> RunResult {
        let finished_at = self.finished_at.clone().unwrap_or_default();
        let time = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
        let duration_secs = match (time(&self.started_at), time(&finished_at)) {
            (Some(a), Some(b)) => (b - a).num_milliseconds().max(0) as f64 / 1000.0,
            _ => 0.0,
        };
        RunResult {
            run_id: self.run_id.clone(),
            source: self.source.clone(),
            output: self.output.clone(),
            started_at: self.started_at.clone(),
            finished_at,
            duration_secs,
            total: self.stats.total,
            sorted: self.stats.sorted,
            unknown: self.stats.unknown,
            multi: self.stats.multi,
            open: self.open(),
            per_number: self.per_number(),
            unknown_folder: self.unknown_folder.clone(),
            manifest_path: self.path().to_string_lossy().into_owned(),
            cancelled: self.cancelled,
            undone: self.undone,
            file_mode: self.config.file_mode,
            failed_count: self.failed.len(),
            failed: self.failed.clone(),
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

/// Sort numbers numerically, then alphabetically ("7" < "18" < "18A" < "100").
pub fn number_sort_key(n: &str) -> (u32, String) {
    let digits: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
    (digits.parse().unwrap_or(u32::MAX), n[digits.len()..].to_string())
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
pub fn load_all(output: &Path) -> Vec<Manifest> {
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
    let mut runs: Vec<Manifest> = ids
        .into_iter()
        .filter_map(|id| Manifest::load(output, &id).inspect_err(|e| log::warn!("skipping run {id}: {e:#}")).ok())
        .collect();
    runs.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| b.run_id.cmp(&a.run_id)));
    runs
}

/// [`load_all`] in short.
pub fn list_runs(output: &Path) -> Vec<RunSummary> {
    load_all(output).iter().map(Manifest::summary).collect()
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
    /// The decision for every photo, before the first file operation.
    Plan { photos: Vec<Planned> },
    Entry { entry: Box<Entry> },
    /// The file at `dst` was a copy too many and is not there any more.
    Gone { dst: String },
    /// A person looked at this unknown photo and left it there (or took that back).
    Seen { src: String, seen: bool },
    Failed { file: String, message: String },
    Finished { finished_at: String, cancelled: bool, stats: Stats },
    /// A stopped run goes on: the `finished` line before this one does not count.
    Resumed,
}

/// The lines that change where a photo is, in their order.
#[derive(Debug, Clone)]
enum Event {
    Entry(Box<Entry>),
    Gone(String),
    Seen(String, bool),
}

#[derive(Debug, Clone, Default)]
struct Finished {
    finished_at: String,
    cancelled: bool,
}

/// Everything in a journal file.
#[derive(Debug, Clone, Default)]
struct JournalData {
    header: Option<Manifest>,
    plan: Option<Vec<Planned>>,
    events: Vec<Event>,
    failed: Vec<FailedFile>,
    finished: Option<Finished>,
}

impl JournalData {
    fn follow(&mut self, moved: &Moved) {
        self.header.iter_mut().for_each(|h| h.follow(moved));
        self.plan.iter_mut().flatten().for_each(|p| moved.follow(&mut p.src));
        for e in &mut self.events {
            match e {
                Event::Entry(e) => e.follow(moved),
                Event::Gone(path) | Event::Seen(path, _) => moved.follow(path),
            }
        }
        self.failed.iter_mut().for_each(|f| moved.follow(&mut f.file));
    }

    /// Replace the journal by one with what is in here.
    fn write(self, path: &Path) -> Result<()> {
        let mut text = Vec::new();
        let mut add = |line: JournalLine| -> Result<()> {
            serde_json::to_writer(&mut text, &line).context("serializing journal line")?;
            text.push(b'\n');
            Ok(())
        };
        if let Some(run) = self.header {
            add(JournalLine::Header { run })?;
        }
        if let Some(photos) = self.plan {
            add(JournalLine::Plan { photos })?;
        }
        for event in self.events {
            add(match event {
                Event::Entry(entry) => JournalLine::Entry { entry },
                Event::Gone(dst) => JournalLine::Gone { dst },
                Event::Seen(src, seen) => JournalLine::Seen { src, seen },
            })?;
        }
        for FailedFile { file, message } in self.failed {
            add(JournalLine::Failed { file, message })?;
        }
        if let Some(Finished { finished_at, cancelled }) = self.finished {
            add(JournalLine::Finished { finished_at, cancelled, stats: Stats::default() })?;
        }
        write_atomic(path, &text)
    }
}

/// Where the run was when this journal was started.
fn started_in(journal: &Path) -> Option<Manifest> {
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(journal).ok()?).read_line(&mut line).ok()?;
    match serde_json::from_str(&line).ok()? {
        JournalLine::Header { run } => Some(run),
        _ => None,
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

/// Read the journal of a run, with paths of today; a truncated or corrupt line (crash
/// mid-write) is skipped with a warning. `None` when the file does not exist or cannot be
/// read.
fn read_journal(output: &Path, run_id: &str) -> Option<JournalData> {
    let path = &journal_path(output, run_id);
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
            Ok(JournalLine::Plan { photos }) => data.plan = Some(photos),
            Ok(JournalLine::Entry { entry }) => data.events.push(Event::Entry(entry)),
            Ok(JournalLine::Gone { dst }) => data.events.push(Event::Gone(dst)),
            Ok(JournalLine::Seen { src, seen }) => data.events.push(Event::Seen(src, seen)),
            Ok(JournalLine::Failed { file, message }) => data.failed.push(FailedFile { file, message }),
            Ok(JournalLine::Finished { finished_at, cancelled, .. }) => data.finished = Some(Finished { finished_at, cancelled }),
            Ok(JournalLine::Resumed) => data.finished = None,
            Err(e) => log::warn!("{}: skipping line {}: {e}", path.display(), n + 1),
        }
    }
    if let Some(moved) = data.header.as_ref().and_then(|h| Moved::find(h, output)) {
        data.follow(&moved);
    }
    Some(data)
}

/// The plan of a run, when it got as far as making one.
pub fn read_plan(output: &Path, run_id: &str) -> Option<Vec<Planned>> {
    validate_run_id(run_id).ok()?;
    read_journal(output, run_id)?.plan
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
        // One journal, one set of paths: what follows has those of today.
        if started_in(&path).is_some_and(|run| Moved::find(&run, Path::new(&manifest.output)).is_some()) {
            if let Some(old) = read_journal(Path::new(&manifest.output), &manifest.run_id) {
                old.write(&path)?;
            }
        }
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

    /// Record what is going to happen, on disk before this returns.
    pub fn plan(&mut self, photos: &[Planned]) -> Result<()> {
        self.write_line(&JournalLine::Plan { photos: photos.to_vec() })?;
        self.sync()
    }

    /// Record a completed file operation (written and flushed before returning).
    pub fn entry(&mut self, entry: &Entry) -> Result<()> {
        self.write_line(&JournalLine::Entry { entry: Box::new(entry.clone()) })
    }

    /// Record that the copy at `dst` was removed.
    pub fn gone(&mut self, dst: &str) -> Result<()> {
        self.write_line(&JournalLine::Gone { dst: dst.to_string() })
    }

    /// Record that a person looked at an unknown photo and left it there.
    pub fn seen(&mut self, src: &str, seen: bool) -> Result<()> {
        self.write_line(&JournalLine::Seen { src: src.to_string(), seen })
    }

    /// Record that a stopped run goes on.
    pub fn resumed(&mut self) -> Result<()> {
        self.write_line(&JournalLine::Resumed)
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
            candidates: vec![Candidate { number: "18".into(), score: 0.91, area: None }],
            timestamp: Some("2026-09-08T12:00:00.000".into()),
            resolved: false,
            from: None,
            gone: false,
            error: None,
            size: Some(4),
            mtime_ms: Some(1_757_332_800_000),
        }
    }

    #[test]
    fn paths_follow_a_folder_that_moved() {
        let run = |source: &str, output: &str| {
            let mut m = Manifest::new("20260908-120000-ab12", &RunConfig::default(), "Onbekend");
            (m.source, m.output) = (source.into(), output.into());
            m
        };
        let follow = |m: &Manifest, to: &str, path: &str| {
            let mut path = path.to_string();
            Moved::find(m, Path::new(to)).expect("moved").follow(&mut path);
            path.replace('\\', "/")
        };
        let m = run("/foto/Halle", "/foto/Halle/Gesorteerd");
        assert!(Moved::find(&m, Path::new("/foto/Halle/Gesorteerd")).is_none());
        // The race has another name, and so has the folder in it.
        assert_eq!(follow(&m, "/foto/2026 Halle/Klaar", "/foto/Halle/Gesorteerd/18/a.jpg"), "/foto/2026 Halle/Klaar/18/a.jpg");
        assert_eq!(follow(&m, "/foto/2026 Halle/Klaar", "/foto/Halle/a.jpg"), "/foto/2026 Halle/a.jpg");
        // Only what was inside goes along.
        assert_eq!(follow(&m, "/schijf/Halle/Gesorteerd", "/foto/Halle 2/a.jpg"), "/foto/Halle 2/a.jpg");
        assert_eq!(follow(&run("/kaart/DCIM", "/foto/Halle"), "/schijf/Halle", "/kaart/DCIM/a.jpg"), "/kaart/DCIM/a.jpg");
        // An external disk that was sorted on a Windows computer.
        let m = run(r"E:\Halle", r"E:\Halle\Gesorteerd");
        assert_eq!(follow(&m, "/Volumes/Schijf/Halle/Gesorteerd", r"E:\Halle\Gesorteerd\18\a.jpg"), "/Volumes/Schijf/Halle/Gesorteerd/18/a.jpg");
        assert_eq!(follow(&m, "/Volumes/Schijf/Halle/Gesorteerd", r"E:\Halle\a.jpg"), "/Volumes/Schijf/Halle/a.jpg");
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
    }

    /// Changes made by hand are in the journal only, until the next save.
    #[test]
    fn changes_by_hand_are_read_back_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut cfg = RunConfig::default();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-140000-0001", &cfg, "Onbekend");
        let mut j = Journal::create(&m).unwrap();
        let plan = vec![Planned {
            src: "/s/a.jpg".into(),
            numbers: vec!["18".into(), "42".into()],
            confidence: 0.9,
            reason: Reason::Ocr,
            candidates: vec![],
            timestamp: None,
            error: None,
        }];
        j.plan(&plan).unwrap();
        for e in [
            entry("/s/a.jpg", "/o/18/a.jpg", Op::Move, Some("18")),
            entry("/s/a.jpg", "/o/42/a.jpg", Op::Copy, Some("42")),
            entry("/s/b.jpg", "/o/Onbekend/b.jpg", Op::Move, None),
        ] {
            j.entry(&e).unwrap();
            m.entries.push(e);
        }
        m.finished_at = Some(now_rfc3339());
        m.recount();
        assert_eq!(m.stats, Stats { total: 2, sorted: 0, unknown: 1, multi: 1, failed: 0 });
        j.finish(&m).unwrap();
        m.save().unwrap();

        // a: 18 -> 7 -> 18 again, and the copy in 42 goes. b: looked at and left.
        let moved = |from: &str, dst: &str, n: &str| Entry { from: Some(from.into()), reason: Reason::Manual, ..entry("/s/a.jpg", dst, Op::Move, Some(n)) };
        j.entry(&moved("/o/18/a.jpg", "/o/7/a.jpg", "7")).unwrap();
        j.entry(&moved("/o/7/a.jpg", "/o/18/a.jpg", "18")).unwrap();
        j.gone("/o/42/a.jpg").unwrap();
        j.seen("/s/b.jpg", true).unwrap();
        for round in 0..2 {
            let loaded = Manifest::load(&output, &m.run_id).unwrap();
            let state: Vec<(&str, bool)> = loaded.entries.iter().map(|e| (e.dst.as_str(), e.gone)).collect();
            let want = [("/o/18/a.jpg", true), ("/o/42/a.jpg", true), ("/o/Onbekend/b.jpg", false), ("/o/7/a.jpg", true), ("/o/18/a.jpg", false)];
            assert_eq!(state, want, "round {round}");
            assert!(loaded.entries[2].resolved && loaded.open() == 0);
            assert_eq!(loaded.stats, Stats { total: 2, sorted: 1, unknown: 1, multi: 0, failed: 0 });
            assert_eq!(loaded.per_number(), vec![NumberCount { number: "18".into(), count: 1 }]);
            loaded.save().unwrap(); // the second round reads the same from the .json
        }
        assert_eq!(read_plan(&output, &m.run_id).unwrap(), plan);

        // Stopped and going on: only the end after that counts.
        j.resumed().unwrap();
        std::fs::remove_file(m.path()).unwrap();
        assert!(Manifest::load(&output, &m.run_id).unwrap().finished_at.is_none());
    }

    #[test]
    fn number_ordering() {
        let mut v = vec!["100", "18A", "7", "18", "abc", "1"];
        v.sort_by_key(|n| number_sort_key(n));
        assert_eq!(v, vec!["1", "7", "18", "18A", "100", "abc"]);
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

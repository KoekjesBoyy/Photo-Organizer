//! The run manifest: `<output>/.mxsorter/run-<run_id>.json`, one entry per physical file
//! operation. Undo replays it backwards; the review screen reads the unknown entries.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{Local, SecondsFormat};
use serde::{Deserialize, Serialize};

use crate::plate::Reason;
use crate::scan::MXSORTER_DIR;
use crate::types::{Candidate, FileMode, RunConfig, RunSummary};

pub const MANIFEST_VERSION: u32 = 1;

/// Physical operation recorded in an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub total: usize,
    pub sorted: usize,
    pub unknown: usize,
    pub multi: usize,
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
        }
    }

    pub fn path(&self) -> PathBuf {
        manifest_path(Path::new(&self.output), &self.run_id)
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

    pub fn load(output: &Path, run_id: &str) -> Result<Self> {
        validate_run_id(run_id)?;
        Self::load_path(&manifest_path(output, run_id))
    }

    pub fn load_path(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading manifest {}", path.display()))?;
        let m: Manifest = serde_json::from_slice(&bytes).with_context(|| format!("parsing manifest {}", path.display()))?;
        if m.version > MANIFEST_VERSION {
            bail!("manifest {} was written by a newer version ({})", path.display(), m.version);
        }
        Ok(m)
    }

    pub fn summary(&self) -> RunSummary {
        RunSummary {
            run_id: self.run_id.clone(),
            started_at: self.started_at.clone(),
            total: self.stats.total,
            sorted: self.stats.sorted,
            unknown: self.stats.unknown,
            output: self.output.clone(),
            undone: self.undone,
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

/// Run ids are `YYYYMMDD-HHMMSS-xxxx`; anything else (e.g. `../`) is refused.
pub fn validate_run_id(run_id: &str) -> Result<()> {
    if run_id.is_empty() || !run_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid run id {run_id:?}");
    }
    Ok(())
}

/// All manifests in `<output>/.mxsorter`, newest first. Unreadable files are skipped.
pub fn list_runs(output: &Path) -> Vec<RunSummary> {
    let dir = manifest_dir(output);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut runs: Vec<RunSummary> = rd
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("run-") && name.ends_with(".json")
        })
        .filter_map(|e| match Manifest::load_path(&e.path()) {
            Ok(m) => Some(m.summary()),
            Err(err) => {
                log::warn!("skipping {}: {err:#}", e.path().display());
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
/// parent folders as needed. A crash never leaves a half-written file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("path has no parent folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("out");
        let mut cfg = RunConfig::default();
        cfg.source = dir.path().to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-120000-ab12", &cfg, "Onbekend");
        m.entries.push(Entry {
            src: "/a/x.jpg".into(),
            dst: "/b/18/x.jpg".into(),
            op: Op::Move,
            number: Some("18".into()),
            confidence: 0.91,
            reason: Reason::Ocr,
            candidates: vec![Candidate { number: "18".into(), score: 0.91, crop: None }],
            timestamp: Some("2026-09-08T12:00:00.000".into()),
            crop_paths: vec![],
            resolved: false,
            error: None,
        });
        m.stats = Stats { total: 1, sorted: 1, unknown: 0, multi: 0 };
        let p = m.save().unwrap();
        assert_eq!(p, output.join(".mxsorter/run-20260908-120000-ab12.json"));
        assert!(!output.join(".mxsorter").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        let loaded = Manifest::load(&output, "20260908-120000-ab12").unwrap();
        assert_eq!(loaded, m);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["entries"][0]["op"], "move");
        assert_eq!(v["entries"][0]["reason"], "ocr");
        assert_eq!(v["finished_at"], serde_json::Value::Null);
        assert!(v["entries"][0].get("error").is_none());

        // an older run and a broken file
        let mut older = m.clone();
        older.run_id = "20260907-120000-0000".into();
        older.started_at = "2026-09-07T12:00:00+02:00".into();
        older.save().unwrap();
        std::fs::write(output.join(".mxsorter/run-broken.json"), b"{").unwrap();
        let runs = list_runs(&output);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].run_id, "20260908-120000-ab12");
        assert_eq!(runs[1].run_id, "20260907-120000-0000");
        assert!(Manifest::load(&output, "../x").is_err());
        assert!(list_runs(&dir.path().join("nothing")).is_empty());
    }

    #[test]
    fn run_ids_look_right() {
        let id = new_run_id();
        assert_eq!(id.len(), 8 + 1 + 6 + 1 + 4, "{id}");
        validate_run_id(&id).unwrap();
        assert!(now_rfc3339().contains('T'));
    }
}

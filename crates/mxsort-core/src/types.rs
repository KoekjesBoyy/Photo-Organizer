//! Data types shared with the desktop UI and the CLI.
//!
//! Every struct here serializes to **exactly** the JSON shape documented in
//! `docs/ARCHITECTURE.md`: `snake_case` field names, enums as lowercase strings.
//! `Settings` and `RunConfig` accept partial documents (`#[serde(default)]`) so that
//! settings files written by older versions keep loading.

use serde::{Deserialize, Serialize};

/// `"move"` (files leave the source folder) or `"copy"` (the source stays untouched).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    #[default]
    Move,
    Copy,
}

/// What happens with a photo that shows several readable numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiRider {
    /// First number gets the move (or copy), every other number a copy.
    #[default]
    CopyToEach,
    /// Only the first (best) number is used.
    FirstOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Auto,
    Nl,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

/// A saved start list (rider numbers of one event).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StartListPreset {
    pub name: String,
    pub numbers: Vec<String>,
}

/// Persistent app settings (`settings.json` in the app data dir).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub file_mode: FileMode,
    /// 0..=100, HIGHER = more careful (more unknowns, fewer wrong folders).
    pub strictness: u8,
    pub burst_grouping: bool,
    pub burst_gap_secs: f64,
    pub allow_letters: bool,
    pub multi_rider: MultiRider,
    /// 0 = auto (cores - 1, clamped to 1..=6).
    pub threads: usize,
    /// Short side of the image for text detection (pixels): the photo is scaled, up or
    /// down, so its short side is this long (a 6000x4000 camera JPEG becomes 1440x960).
    pub limit_side: u32,
    /// Re-run photos that are still unknown at the larger `escalate_side`.
    pub escalate: bool,
    /// Short side of that second pass (pixels).
    pub escalate_side: u32,
    pub include_subfolders: bool,
    /// Default output folder name, created inside the source folder.
    pub output_subfolder: String,
    pub unknown_folder_name: String,
    pub last_source: Option<String>,
    pub last_output: Option<String>,
    pub start_lists: Vec<StartListPreset>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            theme: Theme::Auto,
            file_mode: FileMode::Move,
            strictness: 60,
            burst_grouping: true,
            burst_gap_secs: 2.0,
            allow_letters: false,
            multi_rider: MultiRider::CopyToEach,
            threads: 0,
            limit_side: 960,
            escalate: true,
            escalate_side: 1600,
            include_subfolders: false,
            output_subfolder: "Gesorteerd".to_string(),
            unknown_folder_name: "Onbekend".to_string(),
            last_source: None,
            last_output: None,
            start_lists: Vec::new(),
        }
    }
}

/// Everything one sorting run needs. Stored verbatim in the run manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConfig {
    pub source: String,
    pub output: String,
    pub file_mode: FileMode,
    pub start_list: Vec<String>,
    pub strictness: u8,
    pub burst_grouping: bool,
    pub burst_gap_secs: f64,
    pub allow_letters: bool,
    pub multi_rider: MultiRider,
    pub threads: usize,
    pub limit_side: u32,
    pub escalate: bool,
    pub escalate_side: u32,
    pub include_subfolders: bool,
    pub unknown_folder_name: String,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self::from_settings(&Settings::default(), "", "")
    }
}

impl RunConfig {
    /// A run configuration with the user's settings and explicit folders.
    pub fn from_settings(s: &Settings, source: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            output: output.into(),
            file_mode: s.file_mode,
            start_list: Vec::new(),
            strictness: s.strictness,
            burst_grouping: s.burst_grouping,
            burst_gap_secs: s.burst_gap_secs,
            allow_letters: s.allow_letters,
            multi_rider: s.multi_rider,
            threads: s.threads,
            limit_side: s.limit_side,
            escalate: s.escalate,
            escalate_side: s.escalate_side,
            include_subfolders: s.include_subfolders,
            unknown_folder_name: s.unknown_folder_name.clone(),
        }
    }
}

/// Result of looking at a source folder before a run.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScanResult {
    pub path: String,
    pub photo_count: usize,
    pub total_bytes: u64,
    /// Up to five file names, for the UI preview.
    pub sample_files: Vec<String>,
    /// Photos found in subfolders (only counted when not scanning recursively).
    pub subfolder_photo_count: usize,
    /// Other, non-hidden, non-photo files in the scanned scope.
    pub unsupported_count: usize,
    /// `<path>/.mxsorter` or `<output>/.mxsorter` exists: this folder was sorted before.
    pub already_sorted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Scanning,
    Recognizing,
    Grouping,
    Moving,
    Done,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Counts {
    pub sorted: usize,
    pub unknown: usize,
    pub multi: usize,
}

/// Outcome of one photo, as shown in the live feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Sorted,
    Unknown,
    Multi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentItem {
    /// Absolute path of the source photo.
    pub file: String,
    pub numbers: Vec<String>,
    pub status: ItemStatus,
    /// 160 px JPEG data URL, if a thumbnail could be made.
    pub thumb: Option<String>,
}

/// Live progress of a run (`run://progress` event, `get_run_status`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub run_id: String,
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
    pub per_sec: f64,
    pub eta_secs: Option<f64>,
    /// Absolute path of the photo processed most recently.
    pub current_file: Option<String>,
    pub counts: Counts,
    /// Newest first, at most 12 items.
    pub recent: Vec<RecentItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberCount {
    pub number: String,
    pub count: usize,
}

/// A photo (or one of its multi-rider copies) that could not be moved/copied. The
/// photo itself is untouched: it is still where it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedFile {
    /// Absolute path of the source photo.
    pub file: String,
    /// Human-readable reason.
    pub message: String,
}

/// Final report of a run (`run://finished`, `get_run_result`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResult {
    pub run_id: String,
    pub source: String,
    pub output: String,
    pub started_at: String,
    pub finished_at: String,
    pub duration_secs: f64,
    /// Photos whose primary operation succeeded (`sorted + unknown + multi`).
    pub total: usize,
    pub sorted: usize,
    pub unknown: usize,
    pub multi: usize,
    /// Sorted numerically, then alphabetically; a multi-rider photo counts once per number.
    pub per_number: Vec<NumberCount>,
    /// Absolute path of the unknown folder.
    pub unknown_folder: String,
    /// Absolute path of the manifest (empty for a dry run or a run cancelled before moving).
    pub manifest_path: String,
    pub cancelled: bool,
    pub file_mode: FileMode,
    /// Photos that could not be moved/copied (left in place, not counted above).
    #[serde(default)]
    pub failed: Vec<FailedFile>,
    #[serde(default)]
    pub failed_count: usize,
}

/// One manifest found in `<output>/.mxsorter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    pub run_id: String,
    pub started_at: String,
    /// `null` when the run did not finish: still running, or interrupted by a crash /
    /// force-quit (`crashed`). Its journal still lists every file that was moved.
    #[serde(default)]
    pub finished_at: Option<String>,
    pub total: usize,
    pub sorted: usize,
    pub unknown: usize,
    /// Photos that could not be moved/copied (see `RunResult.failed`).
    #[serde(default)]
    pub failed: usize,
    pub output: String,
    pub undone: bool,
    /// Stopped by the user during the moving phase (the manifest is complete).
    #[serde(default)]
    pub cancelled: bool,
    /// `finished_at` is `null` and the run was not cancelled: it was interrupted (or is
    /// still running). Undo and review work from the journal.
    #[serde(default)]
    pub crashed: bool,
}

/// A number the OCR considered, with its aggregated score.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub number: String,
    pub score: f32,
    /// Small JPEG data URL of the plate region (review screen); `null` in manifests.
    #[serde(default)]
    pub crop: Option<String>,
}

/// A photo close in time to an unknown one (review strip).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurstNeighbor {
    /// Current absolute path.
    pub file: String,
    /// Number it was sorted to (manual assignments count), `null` if unknown.
    pub number: Option<String>,
    /// Position relative to the unknown photo in time order, -3..=3 (0 = the photo itself).
    pub offset: i32,
    pub thumb: Option<String>,
}

/// One photo awaiting manual review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnknownItem {
    /// Current absolute path (inside the unknown folder).
    pub file: String,
    pub name: String,
    /// EXIF time as `YYYY-MM-DDTHH:MM:SS.mmm` (no zone), or `null`.
    pub timestamp: Option<String>,
    /// Small 160 px JPEG data URL (big preview via `get_thumbnail`).
    pub thumb: Option<String>,
    pub candidates: Vec<Candidate>,
    pub burst: Vec<BurstNeighbor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignResult {
    pub file: String,
    pub new_path: String,
    pub number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoResult {
    pub run_id: String,
    pub restored: usize,
    pub removed_copies: usize,
    /// Human-readable descriptions of entries that could not be undone (nothing was lost).
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::Macos
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub version: String,
    pub platform: Platform,
    pub cpu_threads: usize,
    pub models_ok: bool,
    pub models_dir: String,
    pub app_data_dir: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_match_the_contract() {
        let s = Settings::default();
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["language"], "auto");
        assert_eq!(v["theme"], "auto");
        assert_eq!(v["file_mode"], "move");
        assert_eq!(v["strictness"], 60);
        assert_eq!(v["burst_grouping"], true);
        assert_eq!(v["burst_gap_secs"], 2.0);
        assert_eq!(v["allow_letters"], false);
        assert_eq!(v["multi_rider"], "copy_to_each");
        assert_eq!(v["threads"], 0);
        assert_eq!(v["limit_side"], 960);
        assert_eq!(v["escalate"], true);
        assert_eq!(v["escalate_side"], 1600);
        assert_eq!(v["include_subfolders"], false);
        assert_eq!(v["output_subfolder"], "Gesorteerd");
        assert_eq!(v["unknown_folder_name"], "Onbekend");
        assert_eq!(v["last_source"], serde_json::Value::Null);
        assert_eq!(v["last_output"], serde_json::Value::Null);
        assert_eq!(v["start_lists"], serde_json::json!([]));
        assert_eq!(v.as_object().unwrap().len(), 18);
    }

    #[test]
    fn old_partial_settings_still_load() {
        let s: Settings = serde_json::from_str(r#"{"strictness": 80, "file_mode": "copy"}"#).unwrap();
        assert_eq!(s.strictness, 80);
        assert_eq!(s.file_mode, FileMode::Copy);
        assert_eq!(s.unknown_folder_name, "Onbekend");
        let c: RunConfig = serde_json::from_str(r#"{"source": "/a", "output": "/b"}"#).unwrap();
        assert_eq!(c.limit_side, 960);
        assert_eq!(c.escalate_side, 1600, "a pre-escalate_side config gets the default");
        assert_eq!(c.multi_rider, MultiRider::CopyToEach);
    }

    #[test]
    fn enums_are_lowercase_strings() {
        assert_eq!(serde_json::to_string(&Phase::Recognizing).unwrap(), "\"recognizing\"");
        assert_eq!(serde_json::to_string(&ItemStatus::Multi).unwrap(), "\"multi\"");
        assert_eq!(serde_json::to_string(&MultiRider::FirstOnly).unwrap(), "\"first_only\"");
        assert_eq!(serde_json::to_string(&Platform::Macos).unwrap(), "\"macos\"");
        let p: Phase = serde_json::from_str("\"cancelled\"").unwrap();
        assert_eq!(p, Phase::Cancelled);
    }

    #[test]
    fn progress_shape() {
        let p = Progress {
            run_id: "x".into(),
            phase: Phase::Recognizing,
            done: 1,
            total: 2,
            per_sec: 3.5,
            eta_secs: None,
            current_file: None,
            counts: Counts::default(),
            recent: vec![RecentItem {
                file: "/a.jpg".into(),
                numbers: vec!["18".into()],
                status: ItemStatus::Sorted,
                thumb: None,
            }],
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["eta_secs"], serde_json::Value::Null);
        assert_eq!(v["counts"]["sorted"], 0);
        assert_eq!(v["recent"][0]["status"], "sorted");
        assert_eq!(v["recent"][0]["thumb"], serde_json::Value::Null);
    }
}

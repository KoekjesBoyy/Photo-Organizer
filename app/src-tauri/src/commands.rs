//! Tauri commands: the `docs/ARCHITECTURE.md` contract, one function per command.
//!
//! Argument names are snake_case (`rename_all = "snake_case"`), every command returns
//! `Result<T, String>` with a user-readable English message. Anything that touches the
//! disk for more than a moment is `async` so it runs off the main thread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use mxsort_core::manifest::{self, Manifest};
use mxsort_core::run::{self, number_sort_key};
use mxsort_core::types::{
    AppInfo, AssignResult, Language, NumberCount, Platform, Progress, RunConfig, RunResult, RunSummary, ScanResult, Settings, UndoResult, UnknownItem,
};
use mxsort_core::{fileops, review, scan, thumbs};
use serde::Serialize;
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::runner;
use crate::state::{lock, AppState};

fn fmt_err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn join_err(e: tauri::Error) -> String {
    format!("Background task failed: {e}")
}

#[tauri::command(rename_all = "snake_case")]
pub fn ping() -> String {
    "pong".to_string()
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_app_info<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<AppInfo, String> {
    let info = AppInfo {
        version: app.package_info().version.to_string(),
        platform: Platform::current(),
        cpu_threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        models_ok: state.models_dir.as_deref().map(run::models_ok).unwrap_or(false),
        models_dir: state.models_dir.as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        app_data_dir: state.app_data_dir.to_string_lossy().into_owned(),
    };
    log::debug!("get_app_info: {info:?}");
    Ok(info)
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    log::debug!("get_settings from {}", state.settings_path.display());
    Ok(state.settings())
}

/// A folder name that is exactly one path component.
fn check_folder_name(name: &str, what: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("{what} must not be empty."));
    }
    if name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(format!("{what} must be a plain folder name (no slashes)."));
    }
    Ok(name.to_string())
}

/// Range checks and normalisation; returns the cleaned settings.
fn validate_settings(mut s: Settings) -> Result<Settings, String> {
    if s.strictness > 100 {
        return Err("Strictness must be between 0 and 100.".to_string());
    }
    if !s.burst_gap_secs.is_finite() || !(0.1..=60.0).contains(&s.burst_gap_secs) {
        return Err("The burst gap must be between 0.1 and 60 seconds.".to_string());
    }
    if s.threads > 64 {
        return Err("Threads must be between 0 (automatic) and 64.".to_string());
    }
    if !(320..=4096).contains(&s.limit_side) {
        return Err("The detection size must be between 320 and 4096 pixels.".to_string());
    }
    if !(320..=4096).contains(&s.escalate_side) {
        return Err("The escalation size must be between 320 and 4096 pixels.".to_string());
    }
    s.output_subfolder = check_folder_name(&s.output_subfolder, "The output folder name")?;
    s.unknown_folder_name = check_folder_name(&s.unknown_folder_name, "The unknown folder name")?;
    s.last_source = s.last_source.filter(|p| !p.trim().is_empty());
    s.last_output = s.last_output.filter(|p| !p.trim().is_empty());
    for list in &mut s.start_lists {
        list.name = list.name.trim().to_string();
        let mut seen = std::collections::HashSet::new();
        list.numbers = list
            .numbers
            .iter()
            .map(|n| n.trim().to_ascii_uppercase())
            .filter(|n| !n.is_empty() && seen.insert(n.clone()))
            .collect();
    }
    Ok(s)
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings, String> {
    state.save_settings(validate_settings(settings)?)
}

/// Native folder picker. `kind` is `"source"` or `"output"`; `start` an optional folder
/// to open the dialog in. Resolves to `null` when the user cancels.
#[tauri::command(rename_all = "snake_case")]
pub async fn pick_folder<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, kind: String, start: Option<String>) -> Result<Option<String>, String> {
    let dutch = match state.settings().language {
        Language::Nl => true,
        Language::En => false,
        Language::Auto => ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty())
            .map(|v| v.to_ascii_lowercase().starts_with("nl"))
            .unwrap_or(false),
    };
    let title = match (kind.as_str(), dutch) {
        ("output", true) => "Kies doelmap",
        ("output", false) => "Choose output folder",
        (_, true) => "Kies map met foto's",
        (_, false) => "Choose photo folder",
    };
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(dir) = start.filter(|s| !s.trim().is_empty()).map(PathBuf::from).filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    // Blocking is fine here: async commands run on the async runtime, not the main thread.
    match dialog.blocking_pick_folder() {
        None => Ok(None),
        Some(fp) => {
            let path = fp.into_path().map_err(|e| format!("Unusable folder: {e}"))?;
            Ok(Some(path.to_string_lossy().into_owned()))
        }
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn scan_folder(state: State<'_, AppState>, path: String, recursive: bool) -> Result<ScanResult, String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("Choose a folder first.".to_string());
    }
    let root = PathBuf::from(&path);
    let output = root.join(state.default_output_subfolder());
    tauri::async_runtime::spawn_blocking(move || scan::scan_folder(&root, recursive, Some(&output)).map_err(fmt_err))
        .await
        .map_err(join_err)?
}

#[derive(Debug, Clone, Serialize)]
pub struct StartRunResponse {
    pub run_id: String,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_run<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, config: RunConfig) -> Result<StartRunResponse, String> {
    runner::start(&app, &state, config).map(|run_id| StartRunResponse { run_id })
}

/// Ask the active run to stop; returns at once. The run ends with phase `cancelled`
/// and a `run://finished` event (nothing is moved when cancelled during recognition).
#[tauri::command(rename_all = "snake_case")]
pub fn cancel_run(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(a) = lock(&state.active).as_ref() {
        log::info!("run {}: cancel requested", a.run_id);
        a.cancel.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_run_status(state: State<'_, AppState>) -> Result<Option<Progress>, String> {
    Ok(lock(&state.last_progress).clone())
}

/// A `RunResult` rebuilt from a manifest on disk (after a restart).
fn result_from_manifest(m: &Manifest) -> RunResult {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in &m.entries {
        if let Some(n) = &e.number {
            *counts.entry(n.clone()).or_insert(0) += 1;
        }
    }
    let mut per_number: Vec<NumberCount> = counts.into_iter().map(|(number, count)| NumberCount { number, count }).collect();
    per_number.sort_by_key(|n| number_sort_key(&n.number));
    let finished_at = m.finished_at.clone().unwrap_or_default();
    let duration_secs = match (
        chrono::DateTime::parse_from_rfc3339(&m.started_at),
        chrono::DateTime::parse_from_rfc3339(&finished_at),
    ) {
        (Ok(a), Ok(b)) => (b - a).num_milliseconds().max(0) as f64 / 1000.0,
        _ => 0.0,
    };
    RunResult {
        run_id: m.run_id.clone(),
        source: m.source.clone(),
        output: m.output.clone(),
        started_at: m.started_at.clone(),
        finished_at,
        duration_secs,
        total: m.stats.total,
        sorted: m.stats.sorted,
        unknown: m.stats.unknown,
        multi: m.stats.multi,
        per_number,
        unknown_folder: m.unknown_folder.clone(),
        manifest_path: m.path().to_string_lossy().into_owned(),
        cancelled: m.cancelled,
        file_mode: m.config.file_mode,
        failed_count: m.failed.len(),
        failed: m.failed.clone(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_run_result(state: State<'_, AppState>, run_id: String) -> Result<RunResult, String> {
    if let Some(r) = lock(&state.results).get(&run_id) {
        return Ok(r.clone());
    }
    let output = state.output_for_run(&run_id)?;
    let m = tauri::async_runtime::spawn_blocking(move || Manifest::load(&output, &run_id).map_err(fmt_err))
        .await
        .map_err(join_err)??;
    Ok(result_from_manifest(&m))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_runs(state: State<'_, AppState>, output: String) -> Result<Vec<RunSummary>, String> {
    let output = output.trim().to_string();
    if output.is_empty() {
        return Ok(Vec::new());
    }
    let dir = PathBuf::from(&output);
    let runs = tauri::async_runtime::spawn_blocking(move || manifest::list_runs(&dir)).await.map_err(join_err)?;
    for r in &runs {
        state.remember_run(&r.run_id, Path::new(&r.output));
    }
    Ok(runs)
}

/// Lightweight items: `thumb`, candidate `crop` and burst `thumb` are `null`; fetch a
/// full item with `get_unknown_item`.
#[tauri::command(rename_all = "snake_case")]
pub async fn list_unknowns(state: State<'_, AppState>, run_id: String) -> Result<Vec<UnknownItem>, String> {
    let output = state.output_for_run(&run_id)?;
    tauri::async_runtime::spawn_blocking(move || review::list_unknowns_light(&output, &run_id).map_err(fmt_err))
        .await
        .map_err(join_err)?
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_unknown_item(state: State<'_, AppState>, run_id: String, file: String) -> Result<UnknownItem, String> {
    let output = state.output_for_run(&run_id)?;
    tauri::async_runtime::spawn_blocking(move || review::get_unknown_item(&output, &run_id, Path::new(&file)).map_err(fmt_err))
        .await
        .map_err(join_err)?
}

/// JPEG data URL of `path` scaled so its long side is at most `max_side` pixels.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_thumbnail(path: String, max_side: u32) -> Result<String, String> {
    let max_side = max_side.clamp(32, 4096);
    tauri::async_runtime::spawn_blocking(move || thumbs::get_or_make_thumb(Path::new(&path), max_side, None).map_err(fmt_err))
        .await
        .map_err(join_err)?
}

#[tauri::command(rename_all = "snake_case")]
pub async fn assign_photo(state: State<'_, AppState>, run_id: String, file: String, number: Option<String>) -> Result<AssignResult, String> {
    if state.active_run().map(|(id, _)| id == run_id).unwrap_or(false) {
        return Err("This run is still in progress; wait for it to finish before reviewing.".to_string());
    }
    let output = state.output_for_run(&run_id)?;
    let cache_key = run_id.clone();
    let result = tauri::async_runtime::spawn_blocking(move || review::assign_photo(&output, &run_id, Path::new(&file), number.as_deref()).map_err(fmt_err))
        .await
        .map_err(join_err)??;
    // The cached RunResult is now stale (sorted/unknown counts changed): drop it so
    // get_run_result rebuilds it from the manifest.
    lock(&state.results).remove(&cache_key);
    Ok(result)
}

fn same_folder(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn undo_run(state: State<'_, AppState>, run_id: String) -> Result<UndoResult, String> {
    let output = state.output_for_run(&run_id)?;
    if let Some((active_id, active_output)) = state.active_run() {
        if active_id == run_id || same_folder(&active_output, &output) {
            return Err("A run is still writing to this folder. Wait for it to finish (or cancel it) before undoing.".to_string());
        }
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut m = Manifest::load(&output, &run_id).map_err(fmt_err)?;
        if m.undone {
            // The UI disables its undo button after a successful undo (and its browser
            // mock rejects a second call); a silent "0 restored" would only mislead.
            return Err(format!("Run {run_id} was already undone."));
        }
        fileops::undo(&mut m).map_err(fmt_err)
    })
    .await
    .map_err(join_err)??;
    log::info!("undo {}: {} restored, {} copies removed, {} failed", result.run_id, result.restored, result.removed_copies, result.failed.len());
    lock(&state.results).remove(&result.run_id);
    Ok(result)
}

/// Open a folder in Finder/Explorer, or reveal a file in its folder.
#[tauri::command(rename_all = "snake_case")]
pub fn open_path<R: Runtime>(app: AppHandle<R>, path: String) -> Result<(), String> {
    let p = PathBuf::from(path.trim());
    if !p.exists() {
        return Err(format!("{} does not exist.", p.display()));
    }
    let opener = app.opener();
    let done = if p.is_dir() {
        opener.open_path(p.to_string_lossy().into_owned(), None::<&str>)
    } else {
        opener.reveal_item_in_dir(&p)
    };
    done.map_err(|e| format!("Could not open {}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mxsort_core::manifest::{Entry, Op, Stats};
    use mxsort_core::plate::Reason;
    use mxsort_core::types::{FileMode, StartListPreset};

    #[test]
    fn settings_validation_and_cleanup() {
        let mut s = Settings::default();
        s.strictness = 101;
        assert!(validate_settings(s.clone()).unwrap_err().contains("Strictness"));
        s.strictness = 100;
        s.burst_gap_secs = 0.0;
        assert!(validate_settings(s.clone()).unwrap_err().contains("burst gap"));
        s.burst_gap_secs = 30.0;
        s.limit_side = 100;
        assert!(validate_settings(s.clone()).unwrap_err().contains("detection size"));
        s.limit_side = 1280;
        s.escalate_side = 5000;
        assert!(validate_settings(s.clone()).unwrap_err().contains("escalation size"));
        s.escalate_side = 1600;
        s.output_subfolder = "a/b".into();
        assert!(validate_settings(s.clone()).unwrap_err().contains("output folder name"));
        s.output_subfolder = "  Sorted ".into();
        s.unknown_folder_name = "..".into();
        assert!(validate_settings(s.clone()).is_err());
        s.unknown_folder_name = "Unknown".into();
        s.last_source = Some("  ".into());
        s.last_output = Some("/out".into());
        s.start_lists = vec![StartListPreset { name: " Club ".into(), numbers: vec![" 18 ".into(), "18".into(), "7a".into(), "".into()] }];
        let ok = validate_settings(s).unwrap();
        assert_eq!(ok.output_subfolder, "Sorted");
        assert_eq!(ok.last_source, None);
        assert_eq!(ok.last_output.as_deref(), Some("/out"));
        assert_eq!(ok.start_lists[0].name, "Club");
        assert_eq!(ok.start_lists[0].numbers, vec!["18", "7A"]);
        assert!(validate_settings(Settings::default()).is_ok());
    }

    #[test]
    fn folder_names() {
        assert_eq!(check_folder_name(" x ", "X").unwrap(), "x");
        assert!(check_folder_name("", "X").is_err());
        assert!(check_folder_name("a\\b", "X").is_err());
        assert!(check_folder_name(".", "X").is_err());
    }

    fn entry(src: &str, dst: &str, op: Op, number: Option<&str>) -> Entry {
        Entry {
            src: src.into(),
            dst: dst.into(),
            op,
            number: number.map(str::to_string),
            confidence: 0.9,
            reason: if number.is_some() { Reason::Ocr } else { Reason::Unknown },
            candidates: vec![],
            timestamp: None,
            crop_paths: vec![],
            resolved: false,
            error: None,
            size: None,
            mtime_ms: None,
        }
    }

    #[test]
    fn result_rebuilt_from_manifest() {
        let mut cfg = RunConfig::default();
        cfg.source = "/photos".into();
        cfg.output = "/photos/Gesorteerd".into();
        cfg.file_mode = FileMode::Copy;
        let mut m = Manifest::new("20260908-120000-ab12", &cfg, "Onbekend");
        m.started_at = "2026-09-08T12:00:00+02:00".into();
        m.finished_at = Some("2026-09-08T12:01:30+02:00".into());
        m.entries = vec![
            entry("/photos/a.jpg", "/photos/Gesorteerd/18/a.jpg", Op::Copy, Some("18")),
            entry("/photos/a.jpg", "/photos/Gesorteerd/42/a.jpg", Op::Copy, Some("42")),
            entry("/photos/b.jpg", "/photos/Gesorteerd/18/b.jpg", Op::Copy, Some("18")),
            entry("/photos/c.jpg", "/photos/Gesorteerd/Onbekend/c.jpg", Op::Copy, None),
        ];
        m.stats = Stats { total: 3, sorted: 1, unknown: 1, multi: 1, failed: 1 };
        m.failed = vec![mxsort_core::types::FailedFile { file: "/photos/d.jpg".into(), message: "locked".into() }];
        let r = result_from_manifest(&m);
        assert_eq!(r.run_id, "20260908-120000-ab12");
        assert_eq!((r.total, r.sorted, r.unknown, r.multi), (3, 1, 1, 1));
        assert_eq!(r.failed_count, 1);
        assert_eq!(r.failed[0].file, "/photos/d.jpg");
        assert_eq!(r.duration_secs, 90.0);
        assert_eq!(r.per_number.len(), 2);
        assert_eq!((r.per_number[0].number.as_str(), r.per_number[0].count), ("18", 2));
        assert_eq!((r.per_number[1].number.as_str(), r.per_number[1].count), ("42", 1));
        assert_eq!(r.unknown_folder, "Onbekend");
        assert!(r.manifest_path.ends_with(".mxsorter/run-20260908-120000-ab12.json"));
        assert_eq!(r.file_mode, FileMode::Copy);
        assert!(!r.cancelled);
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["file_mode"], "copy");
        assert_eq!(v["per_number"][0]["number"], "18");
    }
}


/// Log a message coming from the frontend (JS errors, unhandled rejections) so WebView
/// problems show up in the app log instead of vanishing.
#[tauri::command(rename_all = "snake_case")]
pub fn frontend_log(level: String, message: String) {
    let message: String = message.chars().take(4000).collect();
    match level.as_str() {
        "error" => log::error!("[ui] {message}"),
        "warn" => log::warn!("[ui] {message}"),
        _ => log::info!("[ui] {message}"),
    }
}

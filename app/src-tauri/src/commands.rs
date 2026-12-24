//! What the screens can ask for: one function per command of `docs/ARCHITECTURE.md`.
//!
//! Arguments are snake_case. A command that fails gives a [`Failure`]: a code the screens
//! have a text for, and the details in English. Everything that touches a disk is `async`,
//! so that it does not hold up the window.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use mxsort_core::manifest::validate_run_id;
use mxsort_core::plate::threshold_for_strictness;
use mxsort_core::recognize::models_ok;
use mxsort_core::scan::{self, MXSORTER_DIR};
use mxsort_core::score::unlisted;
use mxsort_core::types::{AppInfo, FailedFile, Photo, Platform, Progress, RunConfig, ScanResult, Settings, UndoResult};
use mxsort_core::{cache, fileops, time};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::races::{RaceInfo, RaceState};
use crate::state::{lock, races_in, AppState};
use crate::{apply_theme, runner, Failure};

pub const EVENT_UNDO: &str = "undo://progress";
/// Most photos on the contact sheet of a new race.
const SAMPLES: usize = 60;

type Answer<T> = Result<T, Failure>;

/// Run something slow away from the window.
async fn away<T: Send + 'static>(f: impl FnOnce() -> Answer<T> + Send + 'static) -> Answer<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| Failure::new("failed", format!("it stopped halfway: {e}")))?
}

/// The first screen has been drawn.
#[tauri::command(rename_all = "snake_case")]
pub fn ready(state: State<'_, AppState>) {
    log::info!("the first screen is there");
    state.drawn.store(true, Ordering::Relaxed);
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_app_info<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        platform: Platform::current(),
        cpu_threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        models_ok: state.models_dir.as_deref().is_some_and(models_ok),
        models_dir: state.models_dir.as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        app_data_dir: state.data_dir.to_string_lossy().into_owned(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

/// A name that is one folder, not a path.
fn folder_name(name: &str) -> Answer<String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0']) {
        return Err(Failure::new("bad_name", format!("{name:?} cannot be the name of a folder")));
    }
    Ok(name.to_string())
}

fn check(mut s: Settings) -> Answer<Settings> {
    s.strictness = s.strictness.min(100);
    s.threads = s.threads.min(16);
    s.text_size = s.text_size.clamp(80, 150);
    s.output_subfolder = folder_name(&s.output_subfolder)?;
    s.unknown_folder_name = folder_name(&s.unknown_folder_name)?;
    s.last_source = s.last_source.filter(|p| !p.trim().is_empty());
    s.last_output = s.last_output.filter(|p| !p.trim().is_empty());
    for list in &mut s.start_lists {
        list.name = list.name.trim().to_string();
        let mut seen = std::collections::HashSet::new();
        list.numbers = list.numbers.iter().map(|n| n.trim().to_ascii_uppercase()).filter(|n| !n.is_empty() && seen.insert(n.clone())).collect();
    }
    Ok(s)
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_settings<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, settings: Settings) -> Answer<Settings> {
    let s = state.save_settings(check(settings)?)?;
    apply_theme(&app, s.theme);
    Ok(s)
}

/// The folder dialog of the system. `null` when nothing was chosen.
#[tauri::command(rename_all = "snake_case")]
pub async fn pick_folder<R: Runtime>(app: AppHandle<R>, title: String, start: Option<String>) -> Answer<Option<String>> {
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&w);
    }
    if let Some(dir) = start.map(PathBuf::from).filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    // Waiting is fine here: this is not the thread of the window.
    match dialog.blocking_pick_folder() {
        None => Ok(None),
        Some(chosen) => Ok(Some(chosen.into_path().map_err(|e| Failure::new("no_folder", e.to_string()))?.to_string_lossy().into_owned())),
    }
}

/// A folder with photos, before a race is made of it.
#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    #[serde(flatten)]
    pub scan: ScanResult,
    /// Name the race would get.
    pub name: String,
    /// Where the sorted photos would go.
    pub output: String,
    /// File names of the photos on the contact sheet (`photo://localhost/sample/<n>`).
    pub samples: Vec<String>,
    /// When the first and the last photo were taken, `YYYY-MM-DDTHH:MM:SS`.
    pub first: Option<String>,
    pub last: Option<String>,
    /// Photos that were read before: those take no time.
    pub known: usize,
    /// How long sorting will take, when this computer did it before.
    pub estimate_secs: Option<f64>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn scan_folder<R: Runtime>(app: AppHandle<R>, path: String, recursive: bool, output: Option<String>) -> Answer<Folder> {
    away(move || {
        let state = app.state::<AppState>();
        let mut root = PathBuf::from(path.trim());
        if root.is_file() {
            root.pop(); // a photo was dropped on the window
        }
        if !root.is_dir() {
            return Err(Failure::new("no_folder", format!("the folder {} is not there", root.display())));
        }
        let output = output.map(PathBuf::from).unwrap_or_else(|| root.join(state.output_subfolder()));
        let (mut scan, photos) = scan::scan_folder(&root, recursive, Some(&output))?;
        // The race can also have been sorted to a very different place.
        let elsewhere = || lock(&state.races).all().into_iter().find(|r| r.is_sorted() && Path::new(&r.source) == root).map(|r| r.output);
        scan.race = scan.race.or_else(elsewhere);
        let step = (photos.len() as f64 / SAMPLES as f64).max(1.0);
        let sample: Vec<PathBuf> = (0..SAMPLES).map(|i| (i as f64 * step) as usize).take_while(|i| *i < photos.len()).map(|i| photos[i].clone()).collect();
        let time = |p: Option<&PathBuf>| p.and_then(|p| time::taken(p)).map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string());
        let (first, last) = (time(photos.first()), time(photos.last()));
        let known = cache::count(&state.cache_dir, &root).min(photos.len());
        let secs = lock(&state.races).secs_per_photo();
        let folder = Folder {
            name: crate::races::race_name(&root),
            output: output.to_string_lossy().into_owned(),
            samples: sample.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect(),
            first: first.clone().min(last.clone()).or(first.clone()),
            last: first.max(last),
            known,
            estimate_secs: secs.map(|s| s * (photos.len() - known) as f64),
            scan,
        };
        *lock(&state.sample) = sample;
        Ok(folder)
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub struct Started {
    pub run_id: String,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_run<R: Runtime>(app: AppHandle<R>, config: RunConfig) -> Answer<Started> {
    runner::start(&app, config).map(|run_id| Started { run_id })
}

/// Let a race that was stopped, or cut off, go on.
#[tauri::command(rename_all = "snake_case")]
pub async fn resume_run<R: Runtime>(app: AppHandle<R>, run_id: String) -> Answer<Started> {
    runner::resume(&app, &run_id).map(|run_id| Started { run_id })
}

/// Ask the run to stop; `run://finished` follows.
#[tauri::command(rename_all = "snake_case")]
pub fn cancel_run(state: State<'_, AppState>) {
    if let Some(a) = lock(&state.active).as_ref() {
        a.cancel.store(true, Ordering::SeqCst);
    }
}

/// The run that is busy; `null` when there is none.
#[tauri::command(rename_all = "snake_case")]
pub fn get_run_status(state: State<'_, AppState>) -> Option<Progress> {
    state.busy().and_then(|id| lock(&state.progress).clone().filter(|p| p.run_id == id))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_races<R: Runtime>(app: AppHandle<R>) -> Answer<Vec<RaceInfo>> {
    away(move || {
        let mut races = lock(&app.state::<AppState>().races).all();
        races.iter_mut().for_each(RaceInfo::look);
        Ok(races)
    })
    .await
}

/// Put the races that were sorted into `path` (or a folder in it) on the list. Gives the newest
/// one, if possible one that was not put back. A race that is on the list already may have
/// moved: it is where it is found now.
#[tauri::command(rename_all = "snake_case")]
pub async fn add_race<R: Runtime>(app: AppHandle<R>, path: String) -> Answer<RaceInfo> {
    away(move || {
        let state = app.state::<AppState>();
        let dir = PathBuf::from(path.trim());
        let up = dir.parent().map(Path::to_path_buf);
        let inside = || std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path());
        let found = [dir.clone(), dir.join(state.output_subfolder())]
            .into_iter()
            .chain(inside())
            .chain(up)
            .find(|d| d.join(MXSORTER_DIR).is_dir())
            .map(|d| races_in(&d))
            .filter(|r| !r.is_empty())
            .ok_or_else(|| Failure::new("no_race", format!("nothing was sorted in {}", dir.display())))?;
        let mut races = lock(&state.races);
        for r in &found {
            if races.get(&r.run_id).is_none_or(|known| known.output != r.output) {
                races.put(r.clone());
            }
        }
        let newest = found.into_iter().max_by_key(|r| (r.is_sorted(), r.run_id.clone())).expect("not empty");
        let mut race = races.get(&newest.run_id).cloned().unwrap_or(newest);
        drop(races);
        race.look();
        Ok(race)
    })
    .await
}

/// Take a race off the list. Its photos stay where they are.
#[tauri::command(rename_all = "snake_case")]
pub async fn forget_race<R: Runtime>(app: AppHandle<R>, run_id: String) -> Answer<()> {
    away(move || {
        let state = app.state::<AppState>();
        let race = state.race_info(&run_id)?;
        if state.busy().as_ref() == Some(&run_id) {
            return Err(Failure::new("busy", "this race is being sorted"));
        }
        lock(&state.races).remove(&run_id);
        let shared = lock(&state.races).all().iter().any(|r| r.source == race.source);
        if !shared {
            cache::forget(&state.cache_dir, Path::new(&race.source));
        }
        Ok(())
    })
    .await
}

/// A race with all its photos.
#[derive(Debug, Clone, Serialize)]
pub struct OpenRace {
    pub race: RaceInfo,
    /// In the order in which they were taken.
    pub photos: Vec<Photo>,
    /// Photos that could not be moved; they are still where they were.
    pub failed: Vec<FailedFile>,
    /// A number with this score that is not on the start list would have been sure without it.
    pub unlisted_from: f32,
}

/// The race as its record says it is now, and that also on the list.
fn refresh(state: &AppState, run_id: &str) -> Answer<RaceInfo> {
    let result = state.with_race(run_id, |r| Ok(r.manifest.result()))?;
    let mut races = lock(&state.races);
    races.change(run_id, |r| r.update(&result));
    races.get(run_id).cloned().ok_or_else(|| Failure::new("not_found", "the race is not in the list"))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_race<R: Runtime>(app: AppHandle<R>, run_id: String) -> Answer<OpenRace> {
    away(move || {
        let state = app.state::<AppState>();
        not_busy(&state, &run_id)?;
        if !Path::new(&state.race_info(&run_id)?.output).is_dir() {
            return Err(Failure::new("no_folder", "the folder of this race is not there"));
        }
        *lock(&state.race) = None; // read its record again
        let (photos, failed) = state.with_race(&run_id, |r| Ok((r.photos(), r.manifest.failed.clone())))?;
        // One from the middle of the day.
        let sorted: Vec<&Photo> = photos.iter().filter(|p| !p.numbers.is_empty()).collect();
        let cover = sorted.get(sorted.len() / 2).copied().or(photos.first()).map(|p| p.id.clone());
        lock(&state.races).change(&run_id, |r| r.cover = r.cover.take().or(cover));
        let race = refresh(&state, &run_id)?;
        let unlisted_from = unlisted(threshold_for_strictness(race.config.strictness));
        Ok(OpenRace { race, photos, failed, unlisted_from })
    })
    .await
}

fn not_busy(state: &AppState, run_id: &str) -> Answer<()> {
    validate_run_id(run_id)?;
    match state.busy() {
        Some(id) if id == run_id => Err(Failure::new("busy", "this race is still being sorted")),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Changed {
    pub photo: Photo,
    pub race: RaceInfo,
}

/// Put a photo in exactly the folders of these numbers; none = the unknown folder, where
/// `seen` says that a person looked and there is no number.
#[tauri::command(rename_all = "snake_case")]
pub async fn set_numbers<R: Runtime>(app: AppHandle<R>, run_id: String, id: String, numbers: Vec<String>, seen: bool) -> Answer<Changed> {
    away(move || {
        let state = app.state::<AppState>();
        not_busy(&state, &run_id)?;
        let photo = state.with_race(&run_id, |r| r.set_numbers(&id, &numbers, seen))?;
        Ok(Changed { photo, race: refresh(&state, &run_id)? })
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub struct UndoProgress {
    pub done: usize,
    pub total: usize,
}

/// Put every photo of a race back where it was.
#[tauri::command(rename_all = "snake_case")]
pub async fn undo_run<R: Runtime>(app: AppHandle<R>, run_id: String) -> Answer<UndoResult> {
    away(move || {
        let state = app.state::<AppState>();
        not_busy(&state, &run_id)?;
        if state.busy().is_some() {
            return Err(Failure::new("busy", "another race is being sorted"));
        }
        if state.race_info(&run_id)?.state == RaceState::Undone {
            return Err(Failure::new("undone", "this race was put back already"));
        }
        let mut last = std::time::Instant::now();
        let result = state.with_race(&run_id, |r| {
            fileops::undo_with(&mut r.manifest, &mut |done, total| {
                if last.elapsed() > Duration::from_millis(150) {
                    last = std::time::Instant::now();
                    let _ = app.emit(EVENT_UNDO, UndoProgress { done, total });
                }
            })
        })?;
        refresh(&state, &run_id)?;
        *lock(&state.race) = None;
        log::info!("undo {run_id}: {} back, {} copies removed, {} left", result.restored, result.removed_copies, result.failed.len());
        Ok(result)
    })
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    /// The folder the photos came from.
    Source,
    /// The folder with all riders.
    Race,
    Unknown,
    Rider,
}

/// Open a folder of a race in Explorer, Finder or the file manager.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_folder<R: Runtime>(app: AppHandle<R>, run_id: String, which: Which, number: Option<String>) -> Answer<()> {
    away(move || {
        let state = app.state::<AppState>();
        let race = state.race_info(&run_id)?;
        let dir = match which {
            Which::Source => PathBuf::from(&race.source),
            Which::Race => PathBuf::from(&race.output),
            Which::Unknown => state.with_race(&run_id, |r| Ok(r.folder(None)))?,
            Which::Rider => state.with_race(&run_id, |r| Ok(r.folder(number.as_deref())))?,
        };
        if !dir.is_dir() {
            return Err(Failure::new("no_folder", format!("the folder {} is not there", dir.display())));
        }
        Ok(app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(anyhow::Error::from)?)
    })
    .await
}

/// Show a photo in its folder.
#[tauri::command(rename_all = "snake_case")]
pub async fn show_photo<R: Runtime>(app: AppHandle<R>, run_id: String, id: String) -> Answer<()> {
    away(move || {
        let file = app.state::<AppState>().photo_file(&run_id, &id).filter(|f| f.is_file()).ok_or_else(|| Failure::new("changed", "the photo is not where it was put"))?;
        Ok(app.opener().reveal_item_in_dir(file).map_err(anyhow::Error::from)?)
    })
    .await
}

/// The answer to `app://closing`: go on sorting.
#[tauri::command(rename_all = "snake_case")]
pub fn keep_open(state: State<'_, AppState>) {
    *lock(&state.closing) = None;
}

/// Close the app. A run that is busy stops first, and can go on another time.
#[tauri::command(rename_all = "snake_case")]
pub async fn quit<R: Runtime>(app: AppHandle<R>) -> Answer<()> {
    away(move || {
        runner::stop_and_wait(&app.state::<AppState>(), Duration::from_secs(20));
        app.exit(0);
        Ok(())
    })
    .await
}

/// Something went wrong in a screen: into the log with it.
#[tauri::command(rename_all = "snake_case")]
pub fn frontend_log(level: String, message: String) {
    match level.as_str() {
        "error" => log::error!("screen: {message}"),
        "warn" => log::warn!("screen: {message}"),
        _ => log::info!("screen: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mxsort_core::types::StartListPreset;

    #[test]
    fn settings_are_checked_and_tidied() {
        let bad = |output: &str| check(Settings { output_subfolder: output.into(), ..Settings::default() }).unwrap_err().code;
        for name in ["", " ", "a/b", "a\\b", "..", "C:"] {
            assert_eq!(bad(name), "bad_name", "{name:?}");
        }
        let s = check(Settings {
            strictness: 120,
            threads: 99,
            text_size: 10,
            output_subfolder: "  Sorted ".into(),
            last_source: Some("  ".into()),
            last_output: Some("/out".into()),
            start_lists: vec![StartListPreset { name: " Club ".into(), numbers: vec![" 18 ".into(), "18".into(), "7a".into(), "".into()] }],
            ..Settings::default()
        })
        .unwrap();
        assert_eq!((s.strictness, s.threads, s.text_size), (100, 16, 80));
        assert_eq!((s.output_subfolder.as_str(), s.last_source, s.last_output.as_deref()), ("Sorted", None, Some("/out")));
        assert_eq!((s.start_lists[0].name.as_str(), &s.start_lists[0].numbers), ("Club", &vec!["18".to_string(), "7A".to_string()]));
        assert!(check(Settings::default()).is_ok());
    }
}

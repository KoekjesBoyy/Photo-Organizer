//! A sorting run on its own thread, and what it tells the screens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mxsort_core::manifest::{new_run_id, now_rfc3339};
use mxsort_core::recognize::models_ok;
use mxsort_core::run::{self, RunOptions, Watcher};
use mxsort_core::types::{Phase, Progress, RunConfig, RunResult};
use serde::Serialize;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, Runtime, UserAttentionType};

use crate::races::{RaceInfo, RaceState};
use crate::state::{lock, ActiveRun, AppState};
use crate::Failure;

pub const EVENT_PROGRESS: &str = "run://progress";
pub const EVENT_FINISHED: &str = "run://finished";
pub const EVENT_ERROR: &str = "run://error";

/// Photos that have to be read before the speed of the computer is remembered.
const ENOUGH_TO_TELL: usize = 40;
/// How far a race is, is written down after every so many photos that have been read.
const WRITE_EVERY: usize = 50;

/// Payload of `run://error`.
#[derive(Debug, Clone, Serialize)]
pub struct RunError {
    pub run_id: String,
    #[serde(flatten)]
    pub failure: Failure,
}

/// Start sorting. Returns the run id at once.
pub fn start<R: Runtime>(app: &AppHandle<R>, mut config: RunConfig) -> Result<String, Failure> {
    let state = app.state::<AppState>();
    let source = PathBuf::from(config.source.trim());
    if !source.is_dir() {
        return Err(Failure::new("no_folder", format!("the folder {} is not there", source.display())));
    }
    let output = match config.output.trim() {
        "" => source.join(state.output_subfolder()),
        o => PathBuf::from(o),
    };
    config.source = source.to_string_lossy().into_owned();
    config.output = output.to_string_lossy().into_owned();
    config.strictness = config.strictness.min(100);
    if config.unknown_folder_name.trim().is_empty() {
        config.unknown_folder_name = state.settings().unknown_folder_name;
    }
    config.start_list = config.start_list.iter().map(|n| n.trim().to_ascii_uppercase()).filter(|n| !n.is_empty()).collect();

    let run_id = new_run_id();
    launch(app, RaceInfo::new(&run_id, now_rfc3339(), &config))?;

    let mut s = state.settings();
    (s.last_source, s.last_output) = (Some(config.source), Some(config.output));
    if let Err(e) = state.save_settings(s) {
        log::warn!("{}", e.message);
    }
    Ok(run_id)
}

/// Let a race that was stopped, or cut off, go on.
pub fn resume<R: Runtime>(app: &AppHandle<R>, run_id: &str) -> Result<String, Failure> {
    let race = app.state::<AppState>().race_info(run_id)?;
    if !matches!(race.state, RaceState::Reading | RaceState::Moving) {
        return Err(Failure::new("failed", format!("race {run_id} is finished")));
    }
    if !PathBuf::from(&race.source).is_dir() {
        return Err(Failure::new("no_folder", format!("the folder {} is not there", race.source)));
    }
    launch(app, race)?;
    Ok(run_id.to_string())
}

fn launch<R: Runtime>(app: &AppHandle<R>, race: RaceInfo) -> Result<(), Failure> {
    let state = app.state::<AppState>();
    let models_dir = state.models_dir.clone().filter(|d| models_ok(d)).ok_or_else(|| Failure::new("no_models", "the models are missing; install MX Sorter again"))?;

    // Held until the thread is there: a run that ends at once must find itself in the slot.
    let mut active = lock(&state.active);
    if active.as_ref().is_some_and(|a| !a.join.is_finished()) {
        return Err(Failure::new("busy", "another race is being sorted"));
    }
    let (run_id, config) = (race.run_id.clone(), race.config.clone());
    log::info!("run {run_id}: {} -> {} ({:?}, strictness {})", config.source, config.output, config.file_mode, config.strictness);
    *lock(&state.progress) = None;
    *lock(&state.race) = None; // its record is about to change
    lock(&state.races).put(race);

    let cancel = Arc::new(AtomicBool::new(false));
    let opts = RunOptions { models_dir, cache_dir: Some(state.cache_dir.clone()), dry_run: false, run_id: Some(run_id.clone()) };
    let join = std::thread::Builder::new()
        .name("run".into())
        .spawn({
            let (app, cancel, run_id) = (app.clone(), cancel.clone(), run_id.clone());
            move || {
                let relay = Relay { app: &app, run_id: &run_id };
                let result = run::run(&config, &opts, cancel, &relay);
                finish(&app, &run_id, result);
            }
        })
        .map_err(|e| Failure::new("failed", format!("no thread for the run: {e}")))?;
    *active = Some(ActiveRun { run_id, cancel, join });
    Ok(())
}

/// Passes on what the run tells.
struct Relay<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    run_id: &'a str,
}

impl<R: Runtime> Watcher for Relay<'_, R> {
    fn progress(&self, p: &Progress) {
        let state = self.app.state::<AppState>();
        let before = lock(&state.progress).replace(p.clone());
        let part = |p: &Progress| (p.phase, if p.phase == Phase::Recognizing { p.done / WRITE_EVERY } else { 0 });
        if before.as_ref().map(part) != Some(part(p)) && matches!(p.phase, Phase::Recognizing | Phase::Grouping | Phase::Moving) {
            // What the start screen shows after a power cut. All photos have been read when it is
            // time to decide.
            lock(&state.races).change(self.run_id, |r| {
                (r.done, r.total) = (if p.phase == Phase::Grouping { p.total } else { p.done }, p.total);
                if p.phase == Phase::Moving {
                    r.state = RaceState::Moving;
                }
            });
        }
        if before.as_ref().map(|b| b.phase) != Some(p.phase) {
            log::info!("run {}: {:?}, {} photos", self.run_id, p.phase, p.total);
            if let Some(b) = before.filter(|b| b.phase == Phase::Recognizing && b.per_sec > 0.0 && b.done - b.reused >= ENOUGH_TO_TELL) {
                lock(&state.races).set_secs_per_photo(1.0 / b.per_sec);
            }
        }
        if matches!(p.phase, Phase::Recognizing | Phase::Moving) && p.total > 0 {
            taskbar(self.app, Some((p.done * 100 / p.total) as u64));
        }
        if let Err(e) = self.app.emit(EVENT_PROGRESS, p) {
            log::warn!("{EVENT_PROGRESS}: {e}");
        }
    }

    fn preview(&self, id: &str, jpeg: Vec<u8>) {
        self.app.state::<AppState>().live.put(id, jpeg);
    }
}

fn finish<R: Runtime>(app: &AppHandle<R>, run_id: &str, result: anyhow::Result<RunResult>) {
    let state = app.state::<AppState>();
    let read = lock(&state.progress).as_ref().map_or(0, |p| p.done);
    // The slot is free before anybody hears that the run ended: the next click may need it.
    let free = || drop(lock(&state.active).take());
    match result {
        Ok(r) => {
            log::info!("run {run_id} {} after {:.0} s: {} photos, {} with one number, {} with more, {} unknown, {} failed", if r.cancelled { "stopped" } else { "ready" }, r.duration_secs, r.total, r.sorted, r.multi, r.unknown, r.failed_count);
            lock(&state.races).change(run_id, |race| {
                if r.manifest_path.is_empty() {
                    race.done = read; // stopped before anything moved
                } else {
                    race.update(&r);
                }
            });
            free();
            let race = lock(&state.races).get(run_id).cloned();
            let _ = app.emit(EVENT_FINISHED, race);
        }
        Err(e) => {
            log::error!("run {run_id} failed: {e:#}");
            lock(&state.races).change(run_id, |race| race.done = race.done.max(read));
            free();
            let _ = app.emit(EVENT_ERROR, RunError { run_id: run_id.to_string(), failure: e.into() });
        }
    }
    taskbar(app, None);
    for w in app.webview_windows().values() {
        if !w.is_focused().unwrap_or(true) {
            let _ = w.request_user_attention(Some(UserAttentionType::Informational));
        }
    }
}

/// Progress in the icon of the app (task bar, Dock).
fn taskbar<R: Runtime>(app: &AppHandle<R>, percent: Option<u64>) {
    let status = if percent.is_some() { ProgressBarStatus::Normal } else { ProgressBarStatus::None };
    for w in app.webview_windows().values() {
        let _ = w.set_progress_bar(ProgressBarState { status: Some(status.clone()), progress: percent });
    }
}

/// Stop the run and wait until it has written down where it was, at most `patience`. Photos that
/// are being put back or moved to another rider all go first. The menu and the window can both
/// ask for this: the first to come back closes the app.
pub fn stop_and_wait(state: &AppState, patience: Duration) {
    let start = Instant::now();
    let going_on = || {
        let active = lock(&state.active);
        let run = active.as_ref().filter(|a| !a.join.is_finished());
        run.inspect(|a| a.cancel.store(true, Ordering::SeqCst)).is_some()
    };
    while going_on() && start.elapsed() < patience {
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(lock(&state.race));
}

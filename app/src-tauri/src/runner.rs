//! Starting a sorting run on its own thread and relaying its progress as events.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use mxsort_core::manifest::new_run_id;
use mxsort_core::run::{self, RunOptions};
use mxsort_core::types::{Counts, Phase, Progress, RunConfig};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::state::{lock, ActiveRun, AppState};

pub const EVENT_PROGRESS: &str = "run://progress";
pub const EVENT_FINISHED: &str = "run://finished";
pub const EVENT_ERROR: &str = "run://error";

/// Payload of `run://error`.
#[derive(Debug, Clone, Serialize)]
pub struct RunError {
    pub run_id: String,
    pub message: String,
}

/// Validate the configuration, generate the run id, remember the folders and start the
/// run thread. Returns the run id immediately.
pub fn start<R: Runtime>(app: &AppHandle<R>, state: &AppState, mut config: RunConfig) -> Result<String, String> {
    let source_str = config.source.trim().to_string();
    if source_str.is_empty() {
        return Err("Choose a source folder first.".to_string());
    }
    let source = PathBuf::from(&source_str);
    if !source.is_dir() {
        return Err(format!("Source folder {} does not exist.", source.display()));
    }
    let output = match config.output.trim() {
        "" => source.join(state.default_output_subfolder()),
        o => PathBuf::from(o),
    };
    config.source = source.to_string_lossy().into_owned();
    config.output = output.to_string_lossy().into_owned();
    if config.unknown_folder_name.trim().is_empty() {
        let name = state.settings().unknown_folder_name;
        config.unknown_folder_name = if name.trim().is_empty() { "Onbekend".to_string() } else { name };
    }
    if config.strictness > 100 {
        return Err("Strictness must be between 0 and 100.".to_string());
    }
    config.start_list = config.start_list.iter().map(|n| n.trim().to_ascii_uppercase()).filter(|n| !n.is_empty()).collect();

    let models_dir = state
        .models_dir
        .clone()
        .filter(|d| run::models_ok(d))
        .ok_or_else(|| "OCR models not found. Reinstall MX Sorter, or set MXSORT_MODELS to the models folder.".to_string())?;

    // Hold the lock while spawning so a run that fails instantly cannot race the insert.
    let mut active = lock(&state.active);
    if let Some(a) = active.as_ref() {
        // A thread that ended without clearing the slot (panic) does not block new runs.
        let finished = a.join.as_ref().map(|j| j.is_finished()).unwrap_or(true);
        if !finished {
            return Err(format!("A run is already in progress ({}). Wait for it to finish or cancel it first.", a.run_id));
        }
        log::warn!("run {} ended without reporting; clearing it", a.run_id);
        *active = None;
    }

    let run_id = new_run_id();
    let mut opts = RunOptions::from_config(&config, &models_dir);
    opts.run_id = Some(run_id.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    state.remember_run(&run_id, &output);
    *lock(&state.last_progress) = Some(Progress {
        run_id: run_id.clone(),
        phase: Phase::Scanning,
        done: 0,
        total: 0,
        per_sec: 0.0,
        eta_secs: None,
        current_file: None,
        counts: Counts::default(),
        recent: Vec::new(),
    });

    // Remember the folders for next time (best effort).
    let mut s = state.settings();
    s.last_source = Some(config.source.clone());
    s.last_output = Some(config.output.clone());
    if let Err(e) = state.save_settings(s) {
        log::warn!("{e}");
    }

    log::info!("run {run_id}: {} -> {} ({:?}, {} threads, strictness {})", config.source, config.output, config.file_mode, config.threads, config.strictness);
    let join = std::thread::Builder::new()
        .name(format!("mxsort-run-{run_id}"))
        .spawn({
            let app = app.clone();
            let cancel = cancel.clone();
            let last_progress = state.last_progress.clone();
            let run_id = run_id.clone();
            move || run_thread(app, config, opts, cancel, last_progress, run_id)
        })
        .map_err(|e| format!("Could not start the run: {e}"))?;
    *active = Some(ActiveRun { run_id: run_id.clone(), cancel, output, join: Some(join) });
    Ok(run_id)
}

fn run_thread<R: Runtime>(
    app: AppHandle<R>,
    config: RunConfig,
    opts: RunOptions,
    cancel: Arc<AtomicBool>,
    last_progress: Arc<Mutex<Option<Progress>>>,
    run_id: String,
) {
    let on_progress = |p: &Progress| {
        *lock(&last_progress) = Some(p.clone());
        if let Err(e) = app.emit(EVENT_PROGRESS, p) {
            log::warn!("emit {EVENT_PROGRESS}: {e}");
        }
    };
    let result = run::run(&config, &opts, cancel, &on_progress);
    let state = app.state::<AppState>();
    match result {
        Ok(r) => {
            log::info!(
                "run {run_id} {}: {} photos, {} sorted, {} unknown, {} multi in {:.1}s",
                if r.cancelled { "cancelled" } else { "finished" },
                r.total,
                r.sorted,
                r.unknown,
                r.multi,
                r.duration_secs
            );
            lock(&state.results).insert(run_id.clone(), r.clone());
            // Clear the active slot BEFORE telling the UI, so a review/undo issued right
            // on the finished event is not rejected as "still in progress".
            clear_active(&state, &run_id);
            if let Err(e) = app.emit(EVENT_FINISHED, &r) {
                log::warn!("emit {EVENT_FINISHED}: {e}");
            }
        }
        Err(e) => {
            let message = format!("{e:#}");
            log::error!("run {run_id} failed: {message}");
            if let Some(p) = lock(&last_progress).as_mut() {
                p.phase = Phase::Error;
                p.current_file = None;
            }
            if let Err(e) = app.emit(EVENT_ERROR, RunError { run_id: run_id.clone(), message }) {
                log::warn!("emit {EVENT_ERROR}: {e}");
            }
        }
    }
    clear_active(&state, &run_id);
}

fn clear_active(state: &AppState, run_id: &str) {
    let mut active = lock(&state.active);
    if active.as_ref().map(|a| a.run_id == run_id).unwrap_or(false) {
        *active = None;
    }
}

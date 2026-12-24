//! The desktop app around `mxsort-core` (Tauri 2).
//!
//! The screens are plain web pages in `../frontend`. They talk to this side through
//! `window.__TAURI__`; `docs/ARCHITECTURE.md` has every command, event and data type.
//!
//! * [`commands`]: what the screens can ask for
//! * [`runner`]: a sorting run on its own thread
//! * [`races`]: the list on the start screen
//! * [`pictures`]: photos for the screens
//! * [`state`]: everything the app remembers while it runs

mod commands;
mod pictures;
mod races;
mod runner;
mod state;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mxsort_core::plate::PlateOptions;
use mxsort_core::recognize::{recognize_photos, RecognizeParams};
use mxsort_core::run::NoRoom;
use mxsort_core::types::Theme;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime, WindowEvent};

use state::lock;

// For `examples/browser.rs`.
#[doc(hidden)]
pub use {pictures::answer as picture, state::AppState};

/// The window was asked to close during a run; the screen asks what to do.
pub const EVENT_CLOSING: &str = "app://closing";
/// Asked again after this long, the window closes anyway: the screen may not answer.
const CLOSE_FOR_SURE: Duration = Duration::from_secs(2);

/// Why something did not work.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    /// The screens have a text for each: `busy`, `no_folder`, `no_room`, `no_room_riders`,
    /// `no_models`, `no_race`, `not_found`, `changed`, `undone`, `bad_name`, and `failed` for
    /// everything else.
    pub code: &'static str,
    /// The details, in English.
    pub message: String,
    /// `no_room` and `no_room_riders`: bytes needed and free.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<(u64, u64)>,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), room: None }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<NoRoom>() {
            Some(r) => Self { code: if r.riders { "no_room_riders" } else { "no_room" }, message: r.to_string(), room: Some((r.need, r.free)) },
            None => Self::new("failed", format!("{e:#}")),
        }
    }
}

/// `RUST_LOG` sets how much is written to stderr; `info` when it is not there.
pub fn init_logging() {
    let env = env_logger::Env::default().filter_or("RUST_LOG", "info");
    let _ = env_logger::Builder::from_env(env).format_timestamp_millis().try_init();
}

/// The bar above the window has the colour of the app.
pub fn apply_theme<R: Runtime>(app: &AppHandle<R>, theme: Theme) {
    let theme = match theme {
        Theme::Auto => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    for w in app.webview_windows().values() {
        let _ = w.set_theme(theme);
    }
}

/// The app without its window system, so that the tests drive the very same thing.
pub fn build_app<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("photo", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let address = request.uri().path().trim_start_matches('/').to_string();
            app.clone().state::<AppState>().studio.ask(move || responder.respond(pictures::answer(&app.state::<AppState>(), &address)));
        })
        .setup(|app| {
            log::info!("MX Sorter {}", app.package_info().version);
            let state = AppState::init(app.handle())?;
            let theme = state.settings().theme;
            app.manage(state);
            apply_theme(app.handle(), theme);
            fit_the_screen(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                let mut asked = lock(&state.closing);
                let sure = asked.is_some_and(|t| t.elapsed() > CLOSE_FOR_SURE);
                if state.busy().is_some() && !sure {
                    api.prevent_close();
                    asked.get_or_insert_with(Instant::now);
                    let _ = window.emit(EVENT_CLOSING, ());
                } else if state.race.try_lock().is_err() {
                    // Photos are on their way back or to another rider.
                    api.prevent_close();
                    let app = window.app_handle().clone();
                    std::thread::spawn(move || {
                        runner::stop_and_wait(&app.state::<AppState>(), Duration::ZERO);
                        app.exit(0);
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::ready,
            commands::get_app_info,
            commands::get_settings,
            commands::save_settings,
            commands::pick_folder,
            commands::scan_folder,
            commands::start_run,
            commands::resume_run,
            commands::cancel_run,
            commands::get_run_status,
            commands::list_races,
            commands::add_race,
            commands::forget_race,
            commands::open_race,
            commands::set_numbers,
            commands::undo_run,
            commands::open_folder,
            commands::show_photo,
            commands::keep_open,
            commands::quit,
            commands::frontend_log,
        ])
}

/// On a small screen the window takes all of it.
fn fit_the_screen<R: Runtime>(app: &AppHandle<R>) {
    let Some(w) = app.get_webview_window("main") else { return };
    if let Ok(Some(m)) = w.current_monitor() {
        let size = m.size().to_logical::<f64>(m.scale_factor());
        if size.width < 1500.0 || size.height < 900.0 {
            let _ = w.maximize();
        }
    }
}

/// `mx-sorter --check <photo>...` starts as always, reads these photos with what has been
/// installed, and stops. GitHub does this with every installer before it is published.
fn check(state: &AppState, photos: &[PathBuf]) -> Result<(), String> {
    let started = Instant::now();
    while !state.drawn.load(Ordering::Relaxed) {
        if started.elapsed() > Duration::from_secs(60) {
            return Err("the first screen did not come".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let models_dir = state.models_dir.as_deref().ok_or("the models are missing")?;
    let plate = PlateOptions::default();
    let params = RecognizeParams { models_dir, threads: 1, plate: &plate, start_list: None, cache: None, keep_readings: false, thorough: false };
    let read = recognize_photos(photos, &params, &AtomicBool::new(false), &|o, _| {
        log::info!("{}: {:?} in {:.0} ms", o.path.display(), o.analysis.numbers, o.ms);
    });
    match read.map_err(|e| format!("{e:#}"))?.iter().flatten().filter(|o| !o.analysis.numbers.is_empty()).count() {
        n if n == photos.len() => Ok(()),
        n => Err(format!("a number in {n} of {} photos", photos.len())),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // With NVIDIA's own driver the window can stay empty (a known problem of WebKitGTK).
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/proc/driver/nvidia").exists() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    init_logging();
    // A second start (an impatient double click) shows the window that is there: two of them
    // could move the same photos.
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }));
    build_app(builder)
        .build(tauri::generate_context!())
        .expect("error while starting MX Sorter")
        .run(|app, event| match event {
            RunEvent::Ready => {
                let mut asked = std::env::args_os().skip(1);
                if asked.next().is_some_and(|a| a == "--check") {
                    let (app, photos) = (app.clone(), asked.map(PathBuf::from).collect::<Vec<_>>());
                    std::thread::spawn(move || {
                        let result = check(&app.state::<AppState>(), &photos);
                        log::info!("check: {result:?}");
                        std::process::exit(result.is_err().into()); // `app.exit` loses the code on a Mac
                    });
                }
            }
            RunEvent::Exit => runner::stop_and_wait(&app.state::<AppState>(), Duration::from_secs(5)),
            _ => {}
        });
}

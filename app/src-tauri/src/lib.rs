//! MX Sorter desktop shell (Tauri 2).
//!
//! The frontend is a plain static site in `../frontend` (no bundler). It talks to Rust
//! through `window.__TAURI__.core.invoke(...)` (enabled by `app.withGlobalTauri = true`
//! in `tauri.conf.json`); the command/event contract is in `docs/ARCHITECTURE.md`.
//!
//! * [`commands`] — one `#[tauri::command]` per contract entry
//! * [`runner`] — the run thread and the `run://*` events
//! * [`state`] — settings, models folder, active run, cached results

mod commands;
mod runner;
mod state;
#[cfg(test)]
mod tests;

use tauri::Manager;

/// `RUST_LOG` (env_logger syntax) controls the level; default `info`. Core warnings
/// (unreadable photos, skipped manifests, ...) go to stderr.
fn init_logging() {
    let env = env_logger::Env::default().filter_or("RUST_LOG", "info");
    let _ = env_logger::Builder::from_env(env).format_timestamp_millis().try_init();
}

/// Everything the app is made of, on top of any builder: the plugins, the setup hook
/// (settings + models into [`state::AppState`]) and every command of the contract.
///
/// Generic over the runtime so that [`run`] uses it on the real (Wry) runtime and the
/// tests drive the very same app on `tauri::test::MockRuntime`.
pub fn build_app<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            log::info!("MX Sorter {} starting", app.package_info().version);
            let state = state::AppState::init(app.handle())?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ping,
            commands::get_app_info,
            commands::get_settings,
            commands::save_settings,
            commands::pick_folder,
            commands::scan_folder,
            commands::start_run,
            commands::cancel_run,
            commands::get_run_status,
            commands::get_run_result,
            commands::list_runs,
            commands::list_unknowns,
            commands::get_unknown_item,
            commands::get_thumbnail,
            commands::assign_photo,
            commands::undo_run,
            commands::open_path,
            commands::frontend_log,
        ])
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();
    build_app(tauri::Builder::default())
        .run(tauri::generate_context!())
        .expect("error while running MX Sorter");
}

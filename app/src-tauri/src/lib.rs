//! MX Sorter desktop shell (Tauri 2).
//!
//! The frontend is a plain static site in `../ui` (no bundler). It talks to
//! Rust through `window.__TAURI__.core.invoke(...)` (enabled by
//! `app.withGlobalTauri = true` in `tauri.conf.json`).

/// Bridge smoke test: the UI calls `invoke("ping")` and expects `"pong"`.
#[tauri::command]
fn ping() -> String {
    "pong".to_string()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![ping])
        .run(tauri::generate_context!())
        .expect("error while running MX Sorter");
}

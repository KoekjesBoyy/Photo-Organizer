//! Shared application state, managed by Tauri (`app.manage(AppState)`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use mxsort_core::manifest::{journal_path, manifest_path, validate_run_id};
use mxsort_core::run;
use mxsort_core::scan::DEFAULT_OUTPUT_SUBFOLDER;
use mxsort_core::settings;
use mxsort_core::types::{Progress, RunResult, Settings};
use tauri::{AppHandle, Manager, Runtime};

/// The run that is currently executing on its own thread.
pub struct ActiveRun {
    pub run_id: String,
    pub cancel: Arc<AtomicBool>,
    pub output: PathBuf,
    pub join: Option<JoinHandle<()>>,
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    /// Folder with the OCR models, if found at startup.
    pub models_dir: Option<PathBuf>,
    pub app_data_dir: PathBuf,
    pub active: Mutex<Option<ActiveRun>>,
    /// Most recent progress of the current (or last) run.
    pub last_progress: Arc<Mutex<Option<Progress>>>,
    /// Results of runs finished in this session, by run id.
    pub results: Mutex<HashMap<String, RunResult>>,
    /// run id -> output folder, for commands that only receive a run id.
    pub run_outputs: Mutex<HashMap<String, PathBuf>>,
}

/// Lock a mutex, recovering from poisoning (a panicked run thread must not take the
/// whole app down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    /// Resolve paths, load settings and locate the models.
    ///
    /// Models are looked up in this order: `$MXSORT_MODELS`, `<resource dir>/models`
    /// (bundled; in dev the Tauri build script copies them to `target/<profile>/models`),
    /// `<repo>/models` (dev fallback), then the core's exe-relative candidates.
    ///
    /// `$MXSORT_CONFIG_DIR`, when set, replaces both the app config dir (`settings.json`)
    /// and the app data dir, so tests and portable installs never touch the user's own
    /// settings.
    pub fn init<R: Runtime>(app: &AppHandle<R>) -> Result<Self, Box<dyn std::error::Error>> {
        let override_dir = std::env::var_os("MXSORT_CONFIG_DIR").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
        let config_dir = match &override_dir {
            Some(dir) => dir.clone(),
            None => app.path().app_config_dir()?,
        };
        let app_data_dir = match &override_dir {
            Some(dir) => dir.clone(),
            None => app.path().app_data_dir().unwrap_or_else(|_| config_dir.clone()),
        };
        let settings_path = config_dir.join("settings.json");
        let settings = settings::load(&settings_path);

        let mut hints: Vec<PathBuf> = Vec::new();
        match app.path().resource_dir() {
            Ok(dir) => hints.push(dir.join("models")),
            Err(e) => log::warn!("no resource dir: {e}"),
        }
        hints.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
        let models_dir = run::find_models_dir(&hints);
        match &models_dir {
            Some(d) => log::info!("models: {}", d.display()),
            None => log::error!("OCR models not found (looked in {hints:?} and next to the executable)"),
        }
        log::info!("settings: {}", settings_path.display());

        Ok(Self {
            settings: Mutex::new(settings),
            settings_path,
            models_dir,
            app_data_dir,
            active: Mutex::new(None),
            last_progress: Arc::new(Mutex::new(None)),
            results: Mutex::new(HashMap::new()),
            run_outputs: Mutex::new(HashMap::new()),
        })
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Store and persist settings (atomic write); returns what was saved.
    pub fn save_settings(&self, s: Settings) -> Result<Settings, String> {
        settings::save(&self.settings_path, &s).map_err(|e| format!("Could not save settings: {e:#}"))?;
        *lock(&self.settings) = s.clone();
        Ok(s)
    }

    /// Name of the default output folder inside the source folder.
    pub fn default_output_subfolder(&self) -> String {
        let s = lock(&self.settings);
        let name = s.output_subfolder.trim();
        if name.is_empty() {
            DEFAULT_OUTPUT_SUBFOLDER.to_string()
        } else {
            name.to_string()
        }
    }

    pub fn remember_run(&self, run_id: &str, output: &Path) {
        lock(&self.run_outputs).insert(run_id.to_string(), output.to_path_buf());
    }

    /// Output folder of a run: known from this session, or found through the settings'
    /// last output / last source.
    pub fn output_for_run(&self, run_id: &str) -> Result<PathBuf, String> {
        validate_run_id(run_id).map_err(|e| e.to_string())?;
        if let Some(p) = lock(&self.run_outputs).get(run_id) {
            return Ok(p.clone());
        }
        let s = self.settings();
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(o) = s.last_output.as_deref().filter(|o| !o.is_empty()) {
            candidates.push(PathBuf::from(o));
        }
        if let Some(src) = s.last_source.as_deref().filter(|o| !o.is_empty()) {
            candidates.push(Path::new(src).join(self.default_output_subfolder()));
        }
        for c in candidates {
            // A crashed run may only have its journal.
            if manifest_path(&c, run_id).is_file() || journal_path(&c, run_id).is_file() {
                self.remember_run(run_id, &c);
                return Ok(c);
            }
        }
        Err(format!("No manifest found for run {run_id}"))
    }

    /// `(run_id, output)` of the run in progress, if any.
    pub fn active_run(&self) -> Option<(String, PathBuf)> {
        lock(&self.active).as_ref().map(|a| (a.run_id.clone(), a.output.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mxsort_core::manifest::Manifest;
    use mxsort_core::types::RunConfig;

    fn state(settings: Settings, dir: &Path) -> AppState {
        AppState {
            settings: Mutex::new(settings),
            settings_path: dir.join("settings.json"),
            models_dir: None,
            app_data_dir: dir.to_path_buf(),
            active: Mutex::new(None),
            last_progress: Arc::new(Mutex::new(None)),
            results: Mutex::new(HashMap::new()),
            run_outputs: Mutex::new(HashMap::new()),
        }
    }

    #[test]
    fn run_output_lookup_and_settings_persist() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("photos");
        let output = source.join("Gesorteerd");
        std::fs::create_dir_all(&source).unwrap();
        let mut cfg = RunConfig::default();
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        Manifest::new("20260908-120000-0001", &cfg, "Onbekend").save().unwrap();

        // nothing known, no settings: not found
        let st = state(Settings::default(), tmp.path());
        assert!(st.output_for_run("20260908-120000-0001").unwrap_err().contains("No manifest"));
        assert!(st.output_for_run("../x").is_err());

        // found through last_source/<output_subfolder>
        let mut s = Settings::default();
        s.last_source = Some(cfg.source.clone());
        let st = state(s, tmp.path());
        assert_eq!(st.output_for_run("20260908-120000-0001").unwrap(), output);
        assert!(lock(&st.run_outputs).contains_key("20260908-120000-0001"), "remembered");

        // found through last_output
        let mut s = Settings::default();
        s.last_output = Some(cfg.output.clone());
        let st = state(s, tmp.path());
        assert_eq!(st.output_for_run("20260908-120000-0001").unwrap(), output);

        // explicit registration wins
        st.remember_run("20260908-120000-0002", Path::new("/elsewhere"));
        assert_eq!(st.output_for_run("20260908-120000-0002").unwrap(), PathBuf::from("/elsewhere"));

        // save_settings writes the file and updates the in-memory copy
        let mut s = st.settings();
        s.strictness = 75;
        st.save_settings(s).unwrap();
        assert_eq!(st.settings().strictness, 75);
        assert_eq!(settings::load(&st.settings_path).strictness, 75);
        assert_eq!(st.default_output_subfolder(), "Gesorteerd");
    }
}

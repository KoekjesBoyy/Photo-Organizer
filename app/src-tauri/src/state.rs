//! Everything the app remembers while it runs (`app.manage(AppState)`).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Instant;

use mxsort_core::manifest;
use mxsort_core::race::Race;
use mxsort_core::recognize::find_models_dir;
use mxsort_core::scan::DEFAULT_OUTPUT_SUBFOLDER;
use mxsort_core::settings;
use mxsort_core::types::{Progress, Settings};
use tauri::{AppHandle, Manager, Runtime};

use crate::pictures::{Shelf, Studio};
use crate::races::{RaceInfo, Races};
use crate::Failure;

/// The run that is busy on its own thread.
pub struct ActiveRun {
    pub run_id: String,
    pub cancel: Arc<AtomicBool>,
    pub join: JoinHandle<()>,
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    settings_file: PathBuf,
    /// Folder with the networks, if found at the start.
    pub models_dir: Option<PathBuf>,
    pub data_dir: PathBuf,
    /// Readings and small pictures (see [`mxsort_core::cache`]).
    pub cache_dir: PathBuf,
    pub races: Mutex<Races>,
    pub active: Mutex<Option<ActiveRun>>,
    /// Last report of the current (or last) run.
    pub progress: Mutex<Option<Progress>>,
    /// The race that is on the screen.
    pub race: Mutex<Option<Race>>,
    /// Photos of the contact sheet of a new race.
    pub sample: Mutex<Vec<PathBuf>>,
    pub live: Shelf,
    pub views: Shelf,
    pub plates: Shelf,
    pub studio: Studio,
    /// When the window was asked to close during a run.
    pub closing: Mutex<Option<Instant>>,
    /// The first screen has been drawn.
    pub drawn: AtomicBool,
}

/// Lock a mutex, also after another thread panicked with it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    /// Find the folders, load the settings and the list of races.
    ///
    /// The networks are looked for in `$MXSORT_MODELS`, the resources of the app, the
    /// `models` folder of the repository (during development) and next to the program.
    ///
    /// `$MXSORT_CONFIG_DIR` replaces every folder the app keeps something in, so tests and
    /// trials never touch the user's own settings.
    pub fn init<R: Runtime>(app: &AppHandle<R>) -> Result<Self, Box<dyn std::error::Error>> {
        let own = std::env::var_os("MXSORT_CONFIG_DIR").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
        let (config_dir, data_dir, cache_dir) = match own {
            Some(dir) => (dir.clone(), dir.clone(), dir.join("cache")),
            None => {
                let paths = app.path();
                let config = paths.app_config_dir()?;
                let data = paths.app_data_dir().unwrap_or_else(|_| config.clone());
                let cache = paths.app_cache_dir().unwrap_or_else(|_| data.clone());
                (config, data, cache.join("photos"))
            }
        };
        let mut hints: Vec<PathBuf> = Vec::new();
        match app.path().resource_dir() {
            Ok(dir) => hints.push(dir.join("models")),
            Err(e) => log::warn!("no resource dir: {e}"),
        }
        hints.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
        let models_dir = find_models_dir(&hints);
        match &models_dir {
            Some(d) => log::info!("models: {}", d.display()),
            None => log::error!("models not found (looked in {hints:?} and next to the program)"),
        }
        log::info!("settings: {}, races: {}, pictures: {}", config_dir.display(), data_dir.display(), cache_dir.display());
        Ok(Self::new(&config_dir, &data_dir, &cache_dir, models_dir))
    }

    pub fn new(config_dir: &Path, data_dir: &Path, cache_dir: &Path, models_dir: Option<PathBuf>) -> Self {
        let settings_file = config_dir.join("settings.json");
        let settings = settings::load(&settings_file);
        let list = data_dir.join("races.json");
        let races = Races::load(&list).unwrap_or_else(|| {
            // The first start of a version with a list: begin with what the last one sorted.
            let mut races = Races::new(&list);
            for r in settings.last_output.iter().flat_map(|o| races_in(Path::new(o))) {
                races.put(r);
            }
            races
        });
        Self {
            settings: Mutex::new(settings),
            settings_file,
            models_dir,
            data_dir: data_dir.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            races: Mutex::new(races),
            active: Mutex::new(None),
            progress: Mutex::new(None),
            race: Mutex::new(None),
            sample: Mutex::new(Vec::new()),
            live: Shelf::new(4),
            views: Shelf::new(12),
            plates: Shelf::new(400),
            studio: Studio::new(3),
            closing: Mutex::new(None),
            drawn: AtomicBool::new(false),
        }
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Keep the settings; returns what was kept.
    pub fn save_settings(&self, s: Settings) -> Result<Settings, Failure> {
        settings::save(&self.settings_file, &s)?;
        *lock(&self.settings) = s.clone();
        Ok(s)
    }

    /// Name of the folder that is made inside the folder with photos.
    pub fn output_subfolder(&self) -> String {
        let s = lock(&self.settings);
        match s.output_subfolder.trim() {
            "" => DEFAULT_OUTPUT_SUBFOLDER.to_string(),
            name => name.to_string(),
        }
    }

    /// Id of the run that is busy.
    pub fn busy(&self) -> Option<String> {
        lock(&self.active).as_ref().filter(|a| !a.join.is_finished()).map(|a| a.run_id.clone())
    }

    pub fn race_info(&self, run_id: &str) -> Result<RaceInfo, Failure> {
        manifest::validate_run_id(run_id)?;
        lock(&self.races).get(run_id).cloned().ok_or_else(|| Failure::new("not_found", format!("race {run_id} is not in the list")))
    }

    /// Do something with a race; it is loaded when another one (or none) is on the screen.
    pub fn with_race<T>(&self, run_id: &str, f: impl FnOnce(&mut Race) -> anyhow::Result<T>) -> Result<T, Failure> {
        let info = self.race_info(run_id)?;
        let mut race = lock(&self.race);
        if race.as_ref().is_none_or(|r| r.manifest.run_id != run_id) {
            *race = Some(Race::load(Path::new(&info.output), run_id)?);
        }
        Ok(f(race.as_mut().expect("just loaded"))?)
    }

    /// Where a photo of a race is now.
    pub fn photo_file(&self, run_id: &str, id: &str) -> Option<PathBuf> {
        self.with_race(run_id, |r| Ok(r.file(id))).ok().flatten()
    }
}

/// The races whose record is in this folder.
pub fn races_in(output: &Path) -> Vec<RaceInfo> {
    manifest::load_all(output).iter().map(RaceInfo::from_manifest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::races::RaceState;
    use mxsort_core::manifest::Manifest;
    use mxsort_core::types::RunConfig;

    #[test]
    fn an_older_version_leaves_its_last_race() {
        let tmp = tempfile::tempdir().unwrap();
        let output = tmp.path().join("Lommel/Gesorteerd");
        let config = RunConfig {
            source: tmp.path().join("Lommel").to_string_lossy().into_owned(),
            output: output.to_string_lossy().into_owned(),
            ..RunConfig::default()
        };
        let mut m = Manifest::new("20260908-120000-0001", &config, "Onbekend");
        m.finished_at = Some("2026-09-08T12:30:00+02:00".into());
        m.save().unwrap();
        let old = Settings { last_output: Some(config.output.clone()), ..Settings::default() };
        settings::save(&tmp.path().join("app/settings.json"), &old).unwrap();

        let start = || AppState::new(&tmp.path().join("app"), &tmp.path().join("app"), &tmp.path().join("cache"), None);
        let races = lock(&start().races).all();
        assert_eq!(races.len(), 1);
        assert_eq!((races[0].name.as_str(), races[0].state), ("Lommel", RaceState::Done));

        // Taken off the list it stays away.
        lock(&start().races).remove("20260908-120000-0001");
        assert!(lock(&start().races).all().is_empty());
    }

    #[test]
    fn settings_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let start = || AppState::new(tmp.path(), tmp.path(), &tmp.path().join("cache"), None);
        let s = start();
        assert_eq!(s.output_subfolder(), "Gesorteerd");
        s.save_settings(Settings { strictness: 75, output_subfolder: " ".into(), ..s.settings() }).unwrap();
        assert_eq!(start().settings().strictness, 75);
        assert_eq!(start().output_subfolder(), "Gesorteerd");
        assert_eq!(s.race_info("../x").unwrap_err().code, "failed");
        assert_eq!(s.race_info("20260908-120000-0001").unwrap_err().code, "not_found");
    }
}

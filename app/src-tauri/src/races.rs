//! The races on the start screen, kept in `races.json` in the app's own folder.
//!
//! The truth about a race is the record in its output folder. This list says where to look,
//! and what a race was like when it was last seen, so that it is also there when its disk is
//! not connected.

use std::path::{Path, PathBuf};

use mxsort_core::manifest::{write_atomic, Manifest};
use mxsort_core::types::{RunConfig, RunResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RaceState {
    /// The photos are being read, or that was stopped. Nothing has moved.
    Reading,
    /// The photos are going to their folders, or that was stopped halfway.
    Moving,
    Done,
    /// Everything is back where it was.
    Undone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceInfo {
    pub run_id: String,
    pub name: String,
    pub source: String,
    pub output: String,
    pub state: RaceState,
    /// RFC 3339.
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    /// Photos done of an unfinished race.
    #[serde(default)]
    pub done: usize,
    pub total: usize,
    /// Photos with at least one number.
    #[serde(default)]
    pub sorted: usize,
    #[serde(default)]
    pub unknown: usize,
    /// Unknown photos nobody has looked at yet.
    #[serde(default)]
    pub open: usize,
    #[serde(default)]
    pub riders: usize,
    /// Photos that could not be moved.
    #[serde(default)]
    pub failed: usize,
    pub config: RunConfig,
    /// Photo to recognise the race by.
    #[serde(default)]
    pub cover: Option<String>,
    /// Its folder can be reached now. Not kept, see [`RaceInfo::look`].
    #[serde(default, skip_deserializing)]
    pub reachable: bool,
}

impl RaceInfo {
    pub fn new(run_id: &str, started_at: String, config: &RunConfig) -> Self {
        Self {
            run_id: run_id.to_string(),
            name: race_name(Path::new(&config.source)),
            source: config.source.clone(),
            output: config.output.clone(),
            state: RaceState::Reading,
            started_at,
            finished_at: None,
            done: 0,
            total: 0,
            sorted: 0,
            unknown: 0,
            open: 0,
            riders: 0,
            failed: 0,
            config: config.clone(),
            cover: None,
            reachable: true,
        }
    }

    pub fn from_manifest(m: &Manifest) -> Self {
        let mut r = Self::new(&m.run_id, m.started_at.clone(), &m.config);
        r.update(&m.result());
        if r.finished_at.is_none() && !m.undone {
            r.state = RaceState::Moving;
        }
        r
    }

    /// Take over the numbers of the record.
    pub fn update(&mut self, r: &RunResult) {
        self.finished_at = Some(r.finished_at.clone()).filter(|t| !t.is_empty());
        self.total = self.total.max(r.total + r.failed_count);
        self.done = r.total;
        self.sorted = r.sorted + r.multi;
        self.unknown = r.unknown;
        self.open = r.open;
        self.riders = r.per_number.len();
        self.failed = r.failed_count;
        self.state = match () {
            () if r.undone => RaceState::Undone,
            () if r.cancelled => RaceState::Moving,
            () => RaceState::Done,
        };
    }

    /// Photos have moved to their folders and were not put back.
    pub fn is_sorted(&self) -> bool {
        matches!(self.state, RaceState::Moving | RaceState::Done)
    }

    /// See whether the folder of the race is there. May wait for a slow or missing disk.
    pub fn look(&mut self) {
        let folder = if matches!(self.state, RaceState::Reading | RaceState::Undone) { &self.source } else { &self.output };
        self.reachable = Path::new(folder).is_dir();
    }
}

/// What to call a race: its folder. The folders a camera makes (`DCIM`, `100CANON`) say
/// nothing, so then it is the first other folder above them.
pub fn race_name(source: &Path) -> String {
    let of_a_camera = |n: &str| {
        let n = n.as_bytes();
        n.eq_ignore_ascii_case(b"DCIM") || (n.len() == 8 && n[..3].iter().all(u8::is_ascii_digit) && !n[3..].iter().any(|b| b" -".contains(b)))
    };
    let names: Vec<String> = source.ancestors().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
    let name = names.iter().find(|n| !of_a_camera(n)).or(names.first());
    name.cloned().unwrap_or_else(|| source.to_string_lossy().into_owned())
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    races: Vec<RaceInfo>,
    /// How long one photo took in the last run, all workers together.
    secs_per_photo: Option<f64>,
}

pub struct Races {
    file: PathBuf,
    kept: Kept,
}

impl Races {
    /// `None` when there is no list yet.
    pub fn load(file: &Path) -> Option<Self> {
        let bytes = std::fs::read(file).ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(kept) => Some(Self { file: file.to_path_buf(), kept }),
            Err(e) => {
                log::warn!("{} is damaged ({e}); starting a new list", file.display());
                let _ = std::fs::rename(file, file.with_extension("damaged.json"));
                None
            }
        }
    }

    pub fn new(file: &Path) -> Self {
        Self { file: file.to_path_buf(), kept: Kept::default() }
    }

    /// Newest first.
    pub fn all(&self) -> Vec<RaceInfo> {
        self.kept.races.clone()
    }

    pub fn get(&self, run_id: &str) -> Option<&RaceInfo> {
        self.kept.races.iter().find(|r| r.run_id == run_id)
    }

    /// Add a race, or replace what was known of it. A race that was put back and sorted again
    /// is on the list once.
    pub fn put(&mut self, race: RaceInfo) {
        let races = &mut self.kept.races;
        races.retain(|r| r.run_id != race.run_id);
        races.push(race);
        races.sort_by(|a, b| b.run_id.cmp(&a.run_id)); // run ids start with the time
        let mut newer: Vec<String> = Vec::new();
        races.retain(|r| {
            let again = r.state == RaceState::Undone && newer.contains(&r.source);
            newer.push(r.source.clone());
            !again
        });
        self.save();
    }

    pub fn change(&mut self, run_id: &str, f: impl FnOnce(&mut RaceInfo)) {
        if let Some(r) = self.kept.races.iter_mut().find(|r| r.run_id == run_id) {
            f(r);
            self.save();
        }
    }

    pub fn remove(&mut self, run_id: &str) {
        self.kept.races.retain(|r| r.run_id != run_id);
        self.save();
    }

    pub fn secs_per_photo(&self) -> Option<f64> {
        self.kept.secs_per_photo
    }

    pub fn set_secs_per_photo(&mut self, secs: f64) {
        self.kept.secs_per_photo = Some(secs);
        self.save();
    }

    /// The list is a convenience: when it cannot be written the work goes on.
    fn save(&self) {
        let written = serde_json::to_vec_pretty(&self.kept).map_err(Into::into).and_then(|json| write_atomic(&self.file, &json));
        if let Err(e) = written {
            log::warn!("the list of races could not be saved: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn race(run_id: &str) -> RaceInfo {
        let config = RunConfig { source: "/photos/Lommel".into(), output: "/photos/Lommel/Gesorteerd".into(), ..RunConfig::default() };
        RaceInfo::new(run_id, "2026-09-14T18:00:00+02:00".into(), &config)
    }

    #[test]
    fn names_skip_the_folders_of_a_camera() {
        for (path, name) in [
            ("/photos/2026-09-14 Lommel", "2026-09-14 Lommel"),
            ("/photos/Lommel/DCIM/100CANON", "Lommel"),
            ("/photos/Lommel/101_FUJI", "Lommel"),
            ("/DCIM/100CANON", "100CANON"),
            ("/photos/250 klas", "250 klas"),
        ] {
            assert_eq!(race_name(Path::new(path)), name);
        }
    }

    #[test]
    fn the_list_is_kept_and_survives_damage() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("data/races.json");
        assert!(Races::load(&file).is_none());
        let mut r = Races::new(&file);
        r.put(race("20260914-180000-0001"));
        r.put(race("20260921-180000-0001"));
        r.change("20260914-180000-0001", |r| r.state = RaceState::Done);
        r.set_secs_per_photo(0.4);
        let r = Races::load(&file).unwrap();
        let ids: Vec<String> = r.all().into_iter().map(|r| r.run_id).collect();
        assert_eq!(ids, ["20260921-180000-0001", "20260914-180000-0001"], "newest first");
        assert_eq!(r.get("20260914-180000-0001").unwrap().state, RaceState::Done);
        assert_eq!(r.secs_per_photo(), Some(0.4));

        std::fs::write(&file, "{ broken").unwrap();
        assert!(Races::load(&file).is_none());
        assert!(tmp.path().join("data/races.damaged.json").is_file());
    }

    #[test]
    fn a_race_that_was_sorted_again_is_on_the_list_once() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = Races::new(&tmp.path().join("races.json"));
        let ids = |r: &Races| r.all().into_iter().map(|r| r.run_id).collect::<Vec<_>>();
        r.put(race("20260914-180000-0001"));
        r.put(race("20260914-190000-0001"));
        assert_eq!(ids(&r).len(), 2, "photos that were added later");
        for id in ids(&r) {
            r.change(&id, |r| r.state = RaceState::Undone);
        }
        let elsewhere = RaceInfo { source: "/photos/Halle".into(), ..race("20260914-200000-0001") };
        r.put(elsewhere);
        assert_eq!(ids(&r), ["20260914-200000-0001", "20260914-190000-0001"]);
        r.put(race("20260914-210000-0001"));
        assert_eq!(ids(&r), ["20260914-210000-0001", "20260914-200000-0001"]);
    }

    #[test]
    fn the_state_follows_the_record() {
        let mut r = race("20260914-180000-0001");
        r.total = 10;
        let mut m = Manifest::new(r.run_id.clone(), &r.config, "Onbekend");
        m.finished_at = Some("2026-09-14T19:00:00+02:00".into());
        r.update(&m.result());
        assert_eq!((r.state, r.total), (RaceState::Done, 10));
        m.cancelled = true;
        r.update(&m.result());
        assert_eq!(r.state, RaceState::Moving, "stopped while moving: not finished");
        m.undone = true;
        r.update(&m.result());
        assert_eq!(r.state, RaceState::Undone);
        r.look();
        assert!(!r.reachable);
    }
}

//! Complete runs on real photos with the real networks. See `fixtures/README.md` for where
//! the photos come from.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mxsort_core::fileops::undo;
use mxsort_core::manifest::list_runs;
use mxsort_core::race::Race;
use mxsort_core::run::{run, RunOptions, Watcher};
use mxsort_core::types::{ItemStatus, Phase, Progress, RunConfig, Settings};

fn models_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
}

/// A folder with photos: three with riders, a number without a motorbike, a damaged file,
/// something else, and a photo in a subfolder.
struct Day {
    _tmp: tempfile::TempDir,
    source: PathBuf,
    config: RunConfig,
    opts: RunOptions,
    files: Vec<(PathBuf, Vec<u8>)>,
}

fn day() -> Day {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("Lommel");
    std::fs::create_dir_all(source.join("sub")).unwrap();
    let files: Vec<(PathBuf, Vec<u8>)> = [
        ("IMG_1.jpg", fixture("riders_33_34_6.jpg")),
        ("IMG_2.JPG", fixture("rider_99.jpg")),
        ("IMG_3.jpg", fixture("rider_21.jpg")),
        ("IMG_4.jpg", fixture("plate_18_42.jpg")),
        ("IMG_5.jpg", fixture("rider_21.jpg")[..300].to_vec()),
        ("notes.txt", b"not a photo".to_vec()),
        ("sub/IMG_6.jpg", b"not looked at".to_vec()),
    ]
    .map(|(name, bytes)| (source.join(name), bytes))
    .into();
    for (path, bytes) in &files {
        std::fs::write(path, bytes).unwrap();
    }
    let output = source.join("Gesorteerd");
    let config = RunConfig { threads: 2, ..RunConfig::from_settings(&Settings::default(), source.to_string_lossy(), output.to_string_lossy()) };
    let opts = RunOptions { models_dir: models_dir(), cache_dir: Some(tmp.path().join("cache")), ..RunOptions::default() };
    Day { _tmp: tmp, source, config, opts, files }
}

#[derive(Default)]
struct Notes {
    reports: Mutex<Vec<Progress>>,
    pictures: Mutex<Vec<String>>,
}

impl Watcher for Notes {
    fn progress(&self, p: &Progress) {
        self.reports.lock().unwrap().push(p.clone());
    }

    fn preview(&self, id: &str, jpeg: Vec<u8>) {
        assert_eq!(&jpeg[..2], [0xFF, 0xD8]);
        self.pictures.lock().unwrap().push(id.to_string());
    }
}

fn go() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn sort_correct_and_undo() {
    let Day { source, config, opts, files, .. } = &day();
    let output = source.join("Gesorteerd");
    let notes = Notes::default();
    let r = run(config, opts, go(), &notes).unwrap();
    assert_eq!((r.total, r.sorted, r.multi, r.unknown, r.open, r.failed_count, r.cancelled), (5, 2, 1, 2, 2, 0, false), "{r:?}");

    // Everybody who can be read gets the photo: 33 is in the middle, 34 at the edge.
    assert_eq!(names(&output), [".mxsorter", "21", "33", "34", "99", "Onbekend"]);
    let first = &files[0].1;
    assert_eq!(std::fs::read(output.join("33/IMG_1.jpg")).unwrap(), *first);
    assert_eq!(std::fs::read(output.join("34/IMG_1.jpg")).unwrap(), *first);
    assert_eq!(names(&output.join("Onbekend")), ["IMG_4.jpg", "IMG_5.jpg"], "no motorbike; damaged");
    assert_eq!(names(source), ["Gesorteerd", "notes.txt", "sub"]);
    assert_eq!(r.per_number.iter().map(|n| (n.number.as_str(), n.count)).collect::<Vec<_>>(), [("21", 1), ("33", 1), ("34", 1), ("99", 1)]);

    // What the app showed on the way.
    let reports = notes.reports.into_inner().unwrap();
    let mut phases: Vec<Phase> = reports.iter().map(|p| p.phase).collect();
    phases.dedup();
    assert_eq!(phases, [Phase::Scanning, Phase::Recognizing, Phase::Grouping, Phase::Moving, Phase::Done]);
    let shown = reports.iter().find_map(|p| p.shown.as_ref()).expect("a large photo");
    assert_eq!(notes.pictures.into_inner().unwrap()[0], shown.id);
    let recent = &reports.iter().rev().find(|p| p.phase == Phase::Grouping).unwrap().recent;
    assert_eq!(recent.len(), 5);
    let pair = recent.iter().find(|i| i.name == "IMG_1.jpg").unwrap();
    assert_eq!((pair.status, pair.numbers.as_slice()), (ItemStatus::Multi, ["33".to_string(), "34".to_string()].as_slice()));

    // The race afterwards, and changing it by hand.
    let mut race = Race::load(&output, &r.run_id).unwrap();
    let photos = race.photos();
    assert_eq!(photos.len(), 5);
    let damaged = photos.iter().find(|p| p.name == "IMG_5.jpg").unwrap();
    assert!(damaged.open && damaged.error.is_some());
    let area = photos.iter().find(|p| p.name == "IMG_2.JPG").unwrap().candidates[0].area.unwrap();
    assert!((0.3..0.7).contains(&area[0]) && (0.2..0.6).contains(&area[1]), "the plate of 99 is about in the middle: {area:?}");
    let six = race.set_numbers(&pair.id, &["33".into(), "34".into(), "6".into()], true).unwrap();
    assert_eq!(six.numbers, ["33", "34", "6"]);
    assert_eq!(std::fs::read(output.join("6/IMG_1.jpg")).unwrap(), *first);
    race.set_numbers(&damaged.id, &["7".into()], true).unwrap();

    // And everything back.
    let mut race = Race::load(&output, &r.run_id).unwrap();
    let u = undo(&mut race.manifest).unwrap();
    assert_eq!((u.restored, u.removed_copies, u.failed.len()), (5, 2, 0), "{u:?}");
    for (path, bytes) in files {
        assert_eq!(std::fs::read(path).unwrap(), *bytes, "{}", path.display());
    }
    assert_eq!(names(&output), [".mxsorter"]);
    assert!(list_runs(&output)[0].undone);
}

#[test]
fn stop_and_go_on() {
    let Day { source, config, opts, files, .. } = &day();
    let config = RunConfig { threads: 1, ..config.clone() };
    let opts = RunOptions { run_id: Some("20260914-180000-0001".into()), ..opts.clone() };
    let output = source.join("Gesorteerd");
    let stop = go();
    let r = run(&config, &opts, stop.clone(), &|p: &Progress| {
        if p.phase == Phase::Recognizing && p.done >= 1 {
            stop.store(true, Ordering::SeqCst);
        }
    })
    .unwrap();
    assert!(r.cancelled && r.total < 5 && r.manifest_path.is_empty(), "{r:?}");
    assert!(!output.exists() && files.iter().all(|(p, _)| p.is_file()), "nothing has moved");

    // The second time only the rest has to be read, and now with the start list of the day:
    // numbers that are not on it are a case for a person.
    let config = RunConfig { start_list: vec!["33".into(), "34".into(), "6".into()], ..config };
    let last = Mutex::new(None);
    let r = run(&config, &opts, go(), &|p: &Progress| {
        if p.phase == Phase::Recognizing {
            *last.lock().unwrap() = Some(p.clone());
        }
    })
    .unwrap();
    assert!(last.into_inner().unwrap().unwrap().reused >= 1);
    assert_eq!((r.total, r.sorted, r.multi, r.unknown), (5, 0, 1, 4), "{r:?}");
    assert_eq!(names(&output), [".mxsorter", "33", "34", "Onbekend"]);
    let photos = Race::load(&output, &r.run_id).unwrap().photos();
    let off_list = photos.iter().find(|p| p.name == "IMG_2.JPG").unwrap();
    assert_eq!(off_list.candidates[0].number, "99", "kept as a suggestion");
}

#[test]
fn a_dry_run_moves_nothing() {
    let Day { source, config, opts, files, .. } = &day();
    let r = run(config, &RunOptions { dry_run: true, cache_dir: None, ..opts.clone() }, go(), &|_: &Progress| {}).unwrap();
    assert_eq!((r.total, r.sorted, r.multi, r.unknown), (5, 2, 1, 2));
    assert!(r.manifest_path.is_empty() && !source.join("Gesorteerd").exists());
    assert!(files.iter().all(|(p, _)| p.is_file()));
}

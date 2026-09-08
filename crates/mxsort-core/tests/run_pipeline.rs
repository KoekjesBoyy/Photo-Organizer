//! Integration test of the whole pipeline on a temporary copy of the fixture photos:
//! run in move mode, check folders + manifest, review/assign, then undo restores every
//! byte. Skipped (with a message) when the OCR models are not available.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use mxsort_core::fileops::undo;
use mxsort_core::manifest::{list_runs, Manifest, Op};
use mxsort_core::plate::Reason;
use mxsort_core::review::{assign_photo, list_unknowns};
use mxsort_core::run::{models_ok, run, RunOptions};
use mxsort_core::types::{FileMode, Phase, Progress, RunConfig, Settings};

fn models_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models")
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// A grey JPEG without any text: always unknown.
fn blank_jpeg() -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(640, 480, image::Rgb([120, 120, 120])));
    mxsort_core::thumbs::thumbnail_jpeg(&img, 640, 80).unwrap()
}

#[test]
fn run_move_review_undo_round_trip() {
    let models = models_dir();
    if !models_ok(&models) {
        eprintln!("skipping: models not found in {}", models.display());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("race");
    std::fs::create_dir_all(source.join("sub")).unwrap();
    let plate = std::fs::read(fixture("plate_18_42.jpg")).unwrap();
    // three photos: the fixture (reads "18" and "42" -> multi), a copy of it with another
    // name, a blank image (-> unknown), a non-photo file and a photo in a subfolder (ignored).
    std::fs::write(source.join("IMG_0001.jpg"), &plate).unwrap();
    std::fs::write(source.join("IMG_0002.JPG"), &plate).unwrap();
    std::fs::write(source.join("IMG_0003.jpg"), blank_jpeg()).unwrap();
    std::fs::write(source.join("notes.txt"), b"not a photo").unwrap();
    std::fs::write(source.join("sub/IMG_0004.jpg"), &plate).unwrap();
    let originals: Vec<(PathBuf, Vec<u8>)> = ["IMG_0001.jpg", "IMG_0002.JPG", "IMG_0003.jpg", "notes.txt", "sub/IMG_0004.jpg"]
        .iter()
        .map(|n| (source.join(n), std::fs::read(source.join(n)).unwrap()))
        .collect();

    let output = source.join("Gesorteerd");
    let mut config = RunConfig::from_settings(&Settings::default(), source.to_string_lossy(), output.to_string_lossy());
    config.file_mode = FileMode::Move;
    config.burst_grouping = false;
    config.threads = 2;
    let opts = RunOptions::from_config(&config, &models);
    let progress: Mutex<Vec<Progress>> = Mutex::new(Vec::new());
    let result = run(&config, &opts, Arc::new(AtomicBool::new(false)), &|p| progress.lock().unwrap().push(p.clone())).unwrap();

    assert!(!result.cancelled);
    assert_eq!(result.total, 3, "{result:?}");
    assert_eq!(result.multi, 2);
    assert_eq!(result.unknown, 1);
    assert_eq!(result.sorted, 0);
    assert_eq!(result.per_number.iter().map(|n| (n.number.as_str(), n.count)).collect::<Vec<_>>(), vec![("18", 2), ("42", 2)]);
    assert!(output.join("18/IMG_0001.jpg").is_file());
    assert!(output.join("18/IMG_0002.JPG").is_file());
    assert!(output.join("42/IMG_0001.jpg").is_file(), "copy for the second rider");
    assert!(output.join("Onbekend/IMG_0003.jpg").is_file());
    assert!(!source.join("IMG_0001.jpg").exists());
    assert!(source.join("notes.txt").is_file(), "non-photos are untouched");
    assert!(source.join("sub/IMG_0004.jpg").is_file(), "subfolders are ignored by default");
    let phases: Vec<Phase> = progress.lock().unwrap().iter().map(|p| p.phase).collect();
    assert_eq!(phases.first(), Some(&Phase::Scanning));
    assert_eq!(phases.last(), Some(&Phase::Done));
    assert!(phases.contains(&Phase::Recognizing) && phases.contains(&Phase::Grouping) && phases.contains(&Phase::Moving));
    {
        let guard = progress.lock().unwrap();
        let recent = &guard.iter().rev().find(|p| p.phase == Phase::Recognizing).unwrap().recent;
        assert!(!recent.is_empty() && recent[0].thumb.as_deref().unwrap().starts_with("data:image/jpeg;base64,"));
    }

    // manifest
    let m = Manifest::load(&output, &result.run_id).unwrap();
    assert_eq!(m.entries.len(), 5, "2 moves + 2 copies + 1 unknown");
    assert_eq!(m.stats.total, 3);
    assert!(m.finished_at.is_some());
    let e18 = m.entries.iter().find(|e| e.number.as_deref() == Some("18") && e.src.ends_with("IMG_0001.jpg")).unwrap();
    assert_eq!(e18.op, Op::Move);
    assert_eq!(e18.reason, Reason::Ocr);
    assert!(e18.confidence > 0.7);
    let e42 = m.entries.iter().find(|e| e.number.as_deref() == Some("42") && e.src.ends_with("IMG_0001.jpg")).unwrap();
    assert_eq!(e42.op, Op::Copy);
    let unk = m.entries.iter().find(|e| e.number.is_none()).unwrap();
    assert_eq!(unk.reason, Reason::Unknown);
    assert_eq!(list_runs(&output).len(), 1);
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&result.manifest_path).unwrap()).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["unknown_folder"], "Onbekend");

    // review: one unknown, assign it to 7
    let unknowns = list_unknowns(&output, &result.run_id).unwrap();
    assert_eq!(unknowns.len(), 1);
    assert_eq!(unknowns[0].name, "IMG_0003.jpg");
    assert!(unknowns[0].thumb.is_some());
    assert_eq!(unknowns[0].burst.iter().filter(|b| b.offset == 0).count(), 1);
    let assigned = assign_photo(&output, &result.run_id, std::path::Path::new(&unknowns[0].file), Some("7")).unwrap();
    assert!(output.join("7/IMG_0003.jpg").is_file());
    assert_eq!(assigned.number.as_deref(), Some("7"));
    assert!(list_unknowns(&output, &result.run_id).unwrap().is_empty());

    // undo: everything back, byte for byte
    let mut m = Manifest::load(&output, &result.run_id).unwrap();
    let u = undo(&mut m).unwrap();
    assert!(u.failed.is_empty(), "{:?}", u.failed);
    assert_eq!(u.restored, 3);
    assert_eq!(u.removed_copies, 2);
    for (path, bytes) in &originals {
        assert_eq!(&std::fs::read(path).unwrap(), bytes, "{}", path.display());
    }
    for d in ["18", "42", "7", "Onbekend"] {
        assert!(!output.join(d).exists(), "{d} should be removed");
    }
    assert!(list_runs(&output)[0].undone);
    let mut names: Vec<String> = std::fs::read_dir(&source).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
    names.sort();
    // The output folder stays (it holds .mxsorter with the manifest), everything else is as before.
    assert_eq!(names, vec!["Gesorteerd", "IMG_0001.jpg", "IMG_0002.JPG", "IMG_0003.jpg", "notes.txt", "sub"]);
    let leftovers: Vec<String> = std::fs::read_dir(&output).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(leftovers, vec![".mxsorter"]);
}

#[test]
fn cancel_before_moving_moves_nothing() {
    let models = models_dir();
    if !models_ok(&models) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("race");
    std::fs::create_dir_all(&source).unwrap();
    let plate = std::fs::read(fixture("plate_18_42.jpg")).unwrap();
    for i in 0..4 {
        std::fs::write(source.join(format!("p{i}.jpg")), &plate).unwrap();
    }
    let output = source.join("Gesorteerd");
    let mut config = RunConfig::from_settings(&Settings::default(), source.to_string_lossy(), output.to_string_lossy());
    config.threads = 1;
    let opts = RunOptions::from_config(&config, &models);
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let result = run(&config, &opts, cancel, &move |p| {
        if p.phase == Phase::Recognizing && p.done >= 1 {
            c2.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    })
    .unwrap();
    assert!(result.cancelled);
    assert_eq!(result.sorted + result.unknown + result.multi, 0);
    assert!(result.total < 4, "stopped early: {}", result.total);
    assert!(result.manifest_path.is_empty());
    for i in 0..4 {
        assert!(source.join(format!("p{i}.jpg")).is_file());
    }
    assert!(!output.exists(), "a run cancelled before moving leaves no output folder behind");
}

#[test]
fn dry_run_moves_nothing_but_counts() {
    let models = models_dir();
    if !models_ok(&models) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("race");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("a.jpg"), std::fs::read(fixture("plate_18_42.jpg")).unwrap()).unwrap();
    let output = source.join("Gesorteerd");
    let config = RunConfig::from_settings(&Settings::default(), source.to_string_lossy(), output.to_string_lossy());
    let opts = RunOptions { dry_run: true, threads: 1, ..RunOptions::from_config(&config, &models) };
    let result = run(&config, &opts, Arc::new(AtomicBool::new(false)), &|_| {}).unwrap();
    assert_eq!(result.total, 1);
    assert_eq!(result.multi, 1);
    assert!(result.manifest_path.is_empty());
    assert!(!output.exists());
    assert!(source.join("a.jpg").is_file());
}

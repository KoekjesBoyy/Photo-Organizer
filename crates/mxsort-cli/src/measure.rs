//! Looking inside: what is read in a photo, and how often the result is right.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use mxsort_core::ocr::plates::PlateCheck;
use mxsort_core::ocr::{load_photo, Quad, Reading, MODELS};
use mxsort_core::plate::{PlateOptions, StartList};
use mxsort_core::recognize::{effective_threads, recognize_photos, PhotoOutcome, RecognizeParams};
use mxsort_core::score::{self, Rules};
use serde::{Deserialize, Serialize};

use crate::ReadArgs;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Label {
    file: String,
    numbers: Vec<String>,
    uncertain_numbers: Vec<String>,
}

impl Label {
    /// Without letters "93" is the best that can be read for a rider labelled "93B".
    fn normalize(numbers: &[String], letters: bool) -> BTreeSet<String> {
        let list = StartList::from_numbers(numbers);
        list.members().iter().map(|n| if letters { n.clone() } else { n.trim_end_matches(|c: char| c.is_ascii_alphabetic()).to_string() }).collect()
    }
}

/// The labelled photos that exist, with their label.
fn labelled(labels: &Path, raw: &Path) -> Result<(Vec<PathBuf>, Vec<Label>)> {
    let text = std::fs::read_to_string(labels).with_context(|| format!("reading {}", labels.display()))?;
    let all: Vec<Label> = serde_json::from_str(&text).context("parsing the labels file")?;
    let n = all.len();
    let (paths, kept): (Vec<PathBuf>, Vec<Label>) = all.into_iter().map(|l| (raw.join(&l.file), l)).filter(|(p, _)| p.is_file()).unzip();
    if kept.len() < n {
        eprintln!("{} labelled photo(s) are not in {}", n - kept.len(), raw.display());
    }
    if paths.is_empty() {
        bail!("no labelled photos found");
    }
    Ok((paths, kept))
}

fn read_all(paths: &[PathBuf], params: &RecognizeParams) -> Result<Vec<PhotoOutcome>> {
    let done = AtomicUsize::new(0);
    let outcomes = recognize_photos(paths, params, &AtomicBool::new(false), &|_, _| {
        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
        if d.is_multiple_of(10) || d == paths.len() {
            eprint!("\r{d}/{} ", paths.len());
        }
    })?;
    eprintln!();
    Ok(outcomes.into_iter().flatten().collect())
}

pub fn analyze(models: &Path, photos: &[PathBuf], read: &ReadArgs, json: bool) -> Result<()> {
    if photos.is_empty() {
        bail!("no photos given");
    }
    let list = read.start_list.as_deref().map(StartList::parse);
    let plate = PlateOptions::for_strictness(read.strictness, read.allow_letters);
    let params = RecognizeParams { models_dir: models, threads: read.threads.max(1), plate: &plate, start_list: list.as_ref(), cache: None, keep_readings: true, thorough: false };
    for o in recognize_photos(photos, &params, &AtomicBool::new(false), &|_, _| {})?.into_iter().flatten() {
        if json {
            println!("{}", serde_json::to_string(&serde_json::json!({ "file": o.path, "ms": o.ms, "error": o.error, "reading": o.reading, "analysis": o.analysis }))?);
        } else {
            print_analysis(&o, plate.threshold);
        }
    }
    Ok(())
}

fn print_analysis(o: &PhotoOutcome, threshold: f32) {
    let t = &o.spent;
    println!("{}  {}x{}  {:.0} ms: open {:.0}, bikes {:.0}, {} looks {:.0}, {} reads {:.0}, {} checks {:.0}", o.path.display(), o.width, o.height, o.ms, t.open, t.bikes, t.looks, t.find, t.reads, t.read, t.checks, t.check);
    if let Some(e) = &o.error {
        println!("  ERROR: {e}");
    }
    let Some(r) = &o.reading else { return };
    for (i, rider) in r.riders.iter().enumerate() {
        let what = if rider.bike_seen { "bike" } else { "person" };
        println!("  rider {i}: {what} {:.0} px, sure {:.2}, looked at {:?}", rider.size, rider.score, rider.area.map(|v| v.round()));
    }
    for s in &r.spots {
        let texts: Vec<String> = s.reads.iter().map(|(c, t)| format!("{c:?} {:?} {:.2}", t.text, t.conf)).collect();
        println!("  rider {} look {}: found {:.2}, on a plate {:.1}, at ({:.0},{:.0})  {}", s.rider, s.look, s.found, s.plate, s.quad[0][0], s.quad[0][1], texts.join("  "));
    }
    for c in &o.analysis.candidates {
        println!("  {:<5} {:.3}  read as {:?} ({:.2})", c.number, c.score, c.source_text, c.conf);
    }
    println!("  => {:?} {:?}  (needs {threshold:.2})", o.analysis.status, o.analysis.numbers);
}

#[derive(Deserialize)]
struct Boxed {
    file: String,
    quad: Quad,
}

/// For every box the clues of the plate check, one after the other as little-endian floats.
pub fn look(models: &Path, boxes: &Path, raw: &Path, out: &Path) -> Result<()> {
    let boxes: Vec<Boxed> = serde_json::from_str(&std::fs::read_to_string(boxes)?).context("parsing the boxes")?;
    let mut files: Vec<&str> = boxes.iter().map(|b| b.file.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let next = AtomicUsize::new(0);
    let work = || -> Result<Vec<(usize, Vec<f32>)>> {
        let mut check = PlateCheck::new(&models.join(MODELS[3]), 1)?;
        let mut seen = Vec::new();
        while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            let photo = load_photo(&raw.join(file))?;
            for (i, b) in boxes.iter().enumerate().filter(|(_, b)| b.file == **file) {
                seen.push((i, check.run(&photo, &b.quad)?.0));
            }
        }
        Ok(seen)
    };
    let mut all = Vec::new();
    std::thread::scope(|s| -> Result<()> {
        let workers: Vec<_> = (0..effective_threads(0)).map(|_| s.spawn(work)).collect();
        for w in workers {
            all.extend(w.join().expect("a worker does not panic")?);
        }
        Ok(())
    })?;
    all.sort_by_key(|(i, _)| *i);
    std::fs::write(out, all.iter().flat_map(|(_, s)| s).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
    Ok(())
}

/// One plate after `looks` looks at each rider.
#[derive(Serialize)]
struct PlateRow<'a> {
    looks: u8,
    number: &'a str,
    riders: &'a [u8],
    x: &'a [f32],
}

pub fn features(models: &Path, labels: &Path, raw: &Path, out: &Path, threads: usize, keep: Option<&Path>) -> Result<()> {
    let (paths, labels) = labelled(labels, raw)?;
    let plate = PlateOptions::default();
    let params = RecognizeParams { models_dir: models, threads, plate: &plate, start_list: None, cache: None, keep_readings: true, thorough: true };
    let readings: Vec<Option<Reading>> = match keep.filter(|k| k.is_file()) {
        Some(k) => serde_json::from_slice(&std::fs::read(k)?).context("parsing the kept readings")?,
        None => read_all(&paths, &params)?.into_iter().map(|o| o.reading).collect(),
    };
    if readings.len() != labels.len() {
        bail!("the kept readings are of {} photos, the labels of {}", readings.len(), labels.len());
    }
    if let Some(k) = keep.filter(|k| !k.is_file()) {
        std::fs::write(k, serde_json::to_vec(&readings)?)?;
    }
    let looks = readings.iter().flatten().flat_map(|r| &r.spots).map(|s| s.look + 1).max().unwrap_or(1);
    let mut photos = Vec::new();
    for (l, all) in labels.iter().zip(&readings) {
        let Some(all) = all else { continue };
        let stages: Vec<_> = (1..=looks)
            .map(|k| {
                let part = Reading { spots: all.spots.iter().filter(|s| s.look < k).cloned().collect(), ..all.clone() };
                (k, score::plates(&part, &Rules::default()))
            })
            .collect();
        let rows: Vec<PlateRow> = stages.iter().flat_map(|(k, p)| p.iter().map(|p| PlateRow { looks: *k, number: &p.number, riders: &p.riders, x: &p.features })).collect();
        photos.push(serde_json::json!({
            "file": l.file,
            "numbers": Label::normalize(&l.numbers, false),
            "uncertain": Label::normalize(&l.uncertain_numbers, false),
            "bikes": all.riders.iter().map(|r| r.bike).collect::<Vec<_>>(),
            "plates": rows,
        }));
    }
    let names = score::FEATURE_NAMES;
    std::fs::write(out, serde_json::to_vec(&serde_json::json!({ "features": names, "photos": photos }))?)?;
    println!("{} photos, {} features -> {}", photos.len(), names.len(), out.display());
    Ok(())
}

#[derive(Debug, Serialize)]
struct Case {
    file: String,
    got: Vec<String>,
    truth: Vec<String>,
    uncertain: Vec<String>,
    guess: Option<(String, f32)>,
}

/// "Wrong" is a photo in at least one folder where it does not belong.
#[derive(Debug, Default, Serialize)]
struct Report {
    photos: usize,
    strictness: u8,
    threshold: f32,
    /// Photos with at least one readable number.
    numbered: usize,
    right: usize,
    wrong: usize,
    unknown: usize,
    /// Only in the folder of a number the labeller was not sure of.
    unsure: usize,
    /// Photos without one.
    empty: usize,
    empty_wrong: usize,
    empty_unsure: usize,
    /// Riders whose number is readable, and how many of them got the photo.
    riders: usize,
    riders_found: usize,
    /// Share of all photos that is in a wrong folder.
    wrong_pct: f64,
    ms_per_photo: f64,
    /// Average of what that time went to.
    open_ms: f64,
    bikes_ms: f64,
    find_ms: f64,
    looks: f64,
    read_ms: f64,
    reads: f64,
    photos_per_sec: f64,
    wrong_cases: Vec<Case>,
    unknown_cases: Vec<Case>,
}

pub fn eval(models: &Path, labels: &Path, raw: &Path, read: &ReadArgs, verbose: bool, json: bool) -> Result<()> {
    let (paths, labels) = labelled(labels, raw)?;
    let list = match read.start_list.as_deref() {
        Some("auto") => Some(StartList::from_numbers(&labels.iter().flat_map(|l| l.numbers.iter().chain(&l.uncertain_numbers)).cloned().collect::<Vec<_>>())),
        other => other.map(StartList::parse),
    };
    let plate = PlateOptions::for_strictness(read.strictness, read.allow_letters);
    let params = RecognizeParams { models_dir: models, threads: read.threads, plate: &plate, start_list: list.as_ref(), cache: None, keep_readings: false, thorough: false };
    let start = Instant::now();
    let outcomes = read_all(&paths, &params)?;
    let secs = start.elapsed().as_secs_f64();

    let mut r = Report { photos: outcomes.len(), strictness: read.strictness, threshold: plate.threshold, ..Report::default() };
    for (l, o) in labels.iter().zip(&outcomes) {
        let truth = Label::normalize(&l.numbers, read.allow_letters);
        let uncertain = Label::normalize(&l.uncertain_numbers, read.allow_letters);
        let got: BTreeSet<String> = o.analysis.numbers.iter().cloned().collect();
        let wrong = got.iter().any(|n| !truth.contains(n) && !uncertain.contains(n));
        r.riders += truth.len();
        r.riders_found += truth.intersection(&got).count();
        if truth.is_empty() {
            r.empty += 1;
            r.empty_wrong += usize::from(wrong);
            r.empty_unsure += usize::from(!wrong && !got.is_empty());
        } else {
            r.numbered += 1;
            r.wrong += usize::from(wrong);
            r.unknown += usize::from(got.is_empty());
            let right = !wrong && !truth.is_disjoint(&got);
            r.right += usize::from(right);
            r.unsure += usize::from(!wrong && !right && !got.is_empty());
        }
        let guess = o.analysis.candidates.first().map(|c| (c.number.clone(), c.score));
        let case = Case { file: l.file.clone(), got: got.into_iter().collect(), truth: truth.into_iter().collect(), uncertain: uncertain.into_iter().collect(), guess };
        if wrong {
            r.wrong_cases.push(case);
        } else if case.got.is_empty() && !case.truth.is_empty() {
            r.unknown_cases.push(case);
        }
    }
    r.wrong_pct = 100.0 * (r.wrong + r.empty_wrong) as f64 / r.photos as f64;
    let average = |f: fn(&PhotoOutcome) -> f64| outcomes.iter().map(f).sum::<f64>() / outcomes.len() as f64;
    r.ms_per_photo = average(|o| o.ms);
    (r.open_ms, r.bikes_ms) = (average(|o| o.spent.open), average(|o| o.spent.bikes));
    (r.find_ms, r.looks) = (average(|o| o.spent.find), average(|o| o.spent.looks as f64));
    (r.read_ms, r.reads) = (average(|o| o.spent.read), average(|o| o.spent.reads as f64));
    r.photos_per_sec = r.photos as f64 / secs;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(());
    }
    println!("strictness {} (needs {:.2}), start list {}", r.strictness, r.threshold, list.map_or("none".into(), |l| format!("{} numbers", l.len())));
    println!("with a number:    {:>4}  right {}  wrong {}  unknown {}  unsure {}", r.numbered, r.right, r.wrong, r.unknown, r.unsure);
    println!("without a number: {:>4}  wrong {}  unsure {}", r.empty, r.empty_wrong, r.empty_unsure);
    println!("riders that got their photo: {} of {}", r.riders_found, r.riders);
    println!("in a wrong folder: {:.1} % of all photos", r.wrong_pct);
    println!("{:.0} ms per photo per thread, {:.2} photos per second with {} threads", r.ms_per_photo, r.photos_per_sec, effective_threads(read.threads));
    println!("  open {:.0}, bikes {:.0}, {:.1} looks {:.0}, {:.0} reads {:.0}", r.open_ms, r.bikes_ms, r.looks, r.find_ms, r.reads, r.read_ms);
    for c in &r.wrong_cases {
        println!("WRONG    {}  got {:?}  is {:?}  maybe {:?}", c.file, c.got, c.truth, c.uncertain);
    }
    for c in r.unknown_cases.iter().filter(|_| verbose) {
        println!("UNKNOWN  {}  is {:?}  guess {:?}", c.file, c.truth, c.guess);
    }
    Ok(())
}

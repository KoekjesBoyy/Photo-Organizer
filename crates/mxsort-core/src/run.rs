//! A sorting run: find the photos, read them, decide, and put them in folders.
//!
//! Nothing moves before every photo was read and decided on. The decisions are written down
//! first (see [`crate::manifest`]), so a run can be stopped, or cut off, at any moment and go
//! on later: while reading from the readings in the [`Cache`], while moving from the plan.

use std::collections::{HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::cache::Cache;
use crate::fileops::{copy_file, move_file, safe_folder_name};
use crate::manifest::{new_run_id, now_rfc3339, read_plan, validate_run_id, Entry, Journal, Manifest, Op, Planned};
use crate::ocr::Pyramid;
use crate::plate::{PlateOptions, PlateStatus, Reason, StartList};
use crate::recognize::{lock, models_ok, panic_message, recognize_photos, PhotoOutcome, RecognizeParams};
use crate::scan::{find_photos, DEFAULT_OUTPUT_SUBFOLDER, MXSORTER_DIR};
use crate::system::{self, Awake};
use crate::thumbs::small_jpeg;
use crate::time::time_order;
use crate::together::{learn_numbers, share_numbers, Frame};
use crate::types::{photo_id, Counts, FailedFile, FileMode, MultiRider, Phase, Progress, RecentItem, RunConfig, RunResult, Shown};

/// Minimum time between two progress reports.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// Another photo is shown large after this time; one without a number only after twice as long.
const SHOW_EVERY: Duration = Duration::from_millis(2500);
const SHOW_SIDE: u32 = 1100;
const MAX_RECENT: usize = 12;
/// The speed is taken from the last photos, at most this many.
const SPEED_WINDOW: usize = 200;
/// A longer pause between two photos was the computer sleeping, not reading.
const LONG_PAUSE: Duration = Duration::from_secs(60);
/// The easy-to-read copy of the run record is saved this often while photos are moving (the
/// journal has every step at once).
const MANIFEST_SAVE_INTERVAL: Duration = Duration::from_secs(20);
/// Attempts for the last save (another program may hold the file for a moment).
const MANIFEST_SAVE_ATTEMPTS: u32 = 3;
/// Disk space that has to stay free: as much as the photos take, up to this.
const SPARE_ROOM: u64 = 300_000_000;

/// Everything a run needs besides the (saved) `RunConfig`.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub models_dir: PathBuf,
    /// Where readings and thumbnails are kept (see [`Cache`]); `None` = nowhere, and a
    /// stopped run starts again from the first photo.
    pub cache_dir: Option<PathBuf>,
    /// Decide and report, but move nothing.
    pub dry_run: bool,
    /// Use this id instead of a new one. The id of an unfinished run makes that run go on.
    pub run_id: Option<String>,
}

/// Hears what happens during a run, from several threads; the run waits for it.
pub trait Watcher: Sync {
    fn progress(&self, p: &Progress);
    /// Picture of the photo that the next progress report has as `shown`.
    fn preview(&self, _id: &str, _jpeg: Vec<u8>) {}
}

impl<F: Fn(&Progress) + Sync> Watcher for F {
    fn progress(&self, p: &Progress) {
        self(p)
    }
}

/// The photos do not fit on the disk. Nothing was moved.
#[derive(Debug, Clone, PartialEq)]
pub struct NoRoom {
    pub need: u64,
    pub free: u64,
    /// It is about the photos with several riders, which go to each of them. That is only known
    /// when all photos have been read.
    pub riders: bool,
}

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gb = |b: u64| b as f64 / 1e9;
        write!(f, "not enough room on the disk: the photos need {:.1} GB and {:.1} GB is free", gb(self.need), gb(self.free))
    }
}

impl std::error::Error for NoRoom {}

fn check_room(photos: u64, free: Option<u64>, riders: bool) -> Result<()> {
    let need = photos + photos.min(SPARE_ROOM);
    match free {
        Some(free) if need > free => Err(NoRoom { need, free, riders }.into()),
        _ => Ok(()),
    }
}

struct ReporterState {
    phase: Phase,
    done: usize,
    total: usize,
    reused: usize,
    counts: Counts,
    recent: VecDeque<RecentItem>,
    shown: Option<Shown>,
    last_shown: Option<Instant>,
    /// When the last photos were done.
    ticks: VecDeque<Instant>,
    last_report: Option<Instant>,
}

/// Turns what the workers do into progress reports.
struct Reporter<'a> {
    run_id: String,
    watcher: &'a dyn Watcher,
    state: Mutex<ReporterState>,
}

impl<'a> Reporter<'a> {
    fn new(run_id: &str, watcher: &'a dyn Watcher) -> Self {
        Self {
            run_id: run_id.to_string(),
            watcher,
            state: Mutex::new(ReporterState {
                phase: Phase::Scanning,
                done: 0,
                total: 0,
                reused: 0,
                counts: Counts::default(),
                recent: VecDeque::new(),
                shown: None,
                last_shown: None,
                ticks: VecDeque::new(),
                last_report: None,
            }),
        }
    }

    fn report(&self, s: &mut ReporterState, now: bool) {
        if !now && s.last_report.is_some_and(|t| t.elapsed() < PROGRESS_INTERVAL) {
            return;
        }
        s.last_report = Some(Instant::now());
        let per_sec = speed(&s.ticks);
        self.watcher.progress(&Progress {
            run_id: self.run_id.clone(),
            phase: s.phase,
            done: s.done,
            total: s.total,
            reused: s.reused,
            per_sec,
            eta_secs: (per_sec > 0.0).then(|| s.total.saturating_sub(s.done) as f64 / per_sec),
            counts: s.counts,
            recent: s.recent.iter().cloned().collect(),
            shown: s.shown.clone(),
        });
    }

    fn phase(&self, phase: Phase, total: usize) {
        let mut s = lock(&self.state);
        if s.done > 0 {
            self.report(&mut s, true); // the last photos of the phase before
        }
        (s.phase, s.total, s.done, s.reused) = (phase, total, 0, 0);
        s.ticks.clear();
        s.ticks.push_back(Instant::now());
        self.report(&mut s, true);
    }

    fn photo(&self, o: &PhotoOutcome, picture: Option<&Pyramid>) {
        let a = &o.analysis;
        let name = o.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let id = photo_id(&o.path);

        // Make the large picture before the lock: the other workers need not wait for it.
        let show = picture.filter(|_| {
            let mut s = lock(&self.state);
            let wait = if a.numbers.is_empty() { 2 * SHOW_EVERY } else { SHOW_EVERY };
            let due = s.last_shown.is_none_or(|t| t.elapsed() >= wait);
            if due {
                s.last_shown = Some(Instant::now());
            }
            due
        });
        let shown = show.and_then(|p| small_jpeg(p, SHOW_SIDE, 78).ok()).map(|jpeg| {
            self.watcher.preview(&id, jpeg);
            let numbers = a.to_candidates(o.width, o.height).into_iter().filter(|c| a.numbers.contains(&c.number)).collect();
            Shown { id: id.clone(), name: name.clone(), status: o.status(), numbers }
        });

        let mut s = lock(&self.state);
        s.done += 1;
        if o.reused {
            s.reused += 1;
        } else {
            s.ticks.push_back(Instant::now());
            if s.ticks.len() > SPEED_WINDOW {
                s.ticks.pop_front();
            }
        }
        match a.status {
            PlateStatus::Sorted => s.counts.sorted += 1,
            PlateStatus::Multi => s.counts.multi += 1,
            PlateStatus::Unknown => s.counts.unknown += 1,
        }
        s.recent.push_front(RecentItem { id, name, numbers: a.numbers.clone(), status: o.status() });
        s.recent.truncate(MAX_RECENT);
        if shown.is_some() {
            s.shown = shown;
        }
        self.report(&mut s, false);
    }

    /// One more photo is in its folder.
    fn moved(&self) {
        let mut s = lock(&self.state);
        s.done += 1;
        s.ticks.push_back(Instant::now());
        if s.ticks.len() > SPEED_WINDOW {
            s.ticks.pop_front();
        }
        self.report(&mut s, false);
    }

    fn end(&self, phase: Phase) {
        let mut s = lock(&self.state);
        s.phase = phase;
        self.report(&mut s, true);
    }
}

/// Photos per second; 0 until there is something to go by.
fn speed(ticks: &VecDeque<Instant>) -> f64 {
    if ticks.len() < 6 {
        return 0.0;
    }
    let busy: Duration = ticks.iter().zip(ticks.iter().skip(1)).map(|(a, b)| b.duration_since(*a)).filter(|d| *d < LONG_PAUSE).sum();
    let secs = busy.as_secs_f64();
    if secs < 1.0 {
        return 0.0;
    }
    (ticks.len() - 1) as f64 / secs
}

/// The folders one photo goes to: the first gets the photo itself (or its copy in copy
/// mode), the others a copy.
fn targets(p: &Planned, config: &RunConfig) -> Vec<(Option<String>, Op)> {
    let first = Op::from(config.file_mode);
    let mut numbers = p.numbers.iter().cloned();
    let mut ops = vec![(numbers.next(), first)];
    if config.multi_rider == MultiRider::CopyToEach {
        ops.extend(numbers.map(|n| (Some(n), Op::Copy)));
    }
    ops
}

/// Run a complete sort, or let a stopped one go on (see [`RunOptions::run_id`]). Set `cancel`
/// from any thread to stop: during reading nothing has moved yet; during moving the run stops
/// after the photo it is at, and the record of what moved is complete.
pub fn run(config: &RunConfig, opts: &RunOptions, cancel: Arc<AtomicBool>, watcher: &dyn Watcher) -> Result<RunResult> {
    let run_id = match &opts.run_id {
        Some(id) => {
            validate_run_id(id)?;
            id.clone()
        }
        None => new_run_id(),
    };
    let source = PathBuf::from(&config.source);
    if config.source.is_empty() || !source.is_dir() {
        bail!("source folder {} does not exist", source.display());
    }
    let mut config = config.clone();
    if config.output.is_empty() {
        config.output = source.join(DEFAULT_OUTPUT_SUBFOLDER).to_string_lossy().into_owned();
    }
    if config.unknown_folder_name.trim().is_empty() {
        config.unknown_folder_name = "Onbekend".to_string();
    }
    let _awake = Awake::new();
    let reporter = Reporter::new(&run_id, watcher);
    let result = run_steps(&config, opts, &run_id, &cancel, &reporter);
    reporter.end(match &result {
        Ok(r) if r.cancelled => Phase::Cancelled,
        Ok(_) => Phase::Done,
        Err(_) => Phase::Error,
    });
    result
}

fn run_steps(config: &RunConfig, opts: &RunOptions, run_id: &str, cancel: &AtomicBool, reporter: &Reporter) -> Result<RunResult> {
    let (source, output) = (PathBuf::from(&config.source), PathBuf::from(&config.output));
    let mut manifest = Manifest::new(run_id, config, &config.unknown_folder_name);

    // A run that was busy moving photos only has to finish its plan.
    if let Some(plan) = read_plan(&output, run_id).filter(|_| !opts.dry_run) {
        manifest = Manifest::load(&output, run_id)?;
        if manifest.undone {
            bail!("run {run_id} was undone");
        }
        log::info!("run {run_id} goes on: {} of {} photos were done", manifest.stats.total, plan.len());
        let mut journal = Journal::open_append(&manifest)?;
        journal.resumed()?;
        (manifest.finished_at, manifest.cancelled) = (None, false);
        return move_photos(&plan, manifest, &mut journal, cancel, reporter);
    }

    // 1. Find the photos, and see whether they are going to fit before hours are spent on them.
    reporter.phase(Phase::Scanning, 0);
    let photos = find_photos(&source, config.include_subfolders, &output).photos;
    let stopped = |total: usize| RunResult { total, cancelled: true, manifest_path: String::new(), ..Manifest::new(run_id, config, "").result() };
    if cancel.load(Ordering::Relaxed) {
        return Ok(stopped(0));
    }
    let takes_room = config.file_mode == FileMode::Copy || !system::same_disk(&source, &output);
    if takes_room && !opts.dry_run {
        let size = photos.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum();
        check_room(size, system::free_space(&output), false)?;
    }

    // 2. Read them.
    reporter.phase(Phase::Recognizing, photos.len());
    let cache = match &opts.cache_dir {
        Some(dir) => Cache::open(dir, &source).inspect_err(|e| log::warn!("readings are not kept: {e:#}")).ok(),
        None => None,
    };
    let list = StartList::from(&config.start_list);
    let plate = PlateOptions::for_strictness(config.strictness, config.allow_letters);
    let params = RecognizeParams {
        models_dir: &opts.models_dir,
        threads: config.threads,
        plate: &plate,
        start_list: (!list.is_empty()).then_some(&list),
        cache: cache.as_ref(),
        keep_readings: false,
        thorough: false,
    };
    if !models_ok(&opts.models_dir) {
        bail!("OCR models not found in {}", opts.models_dir.display());
    }
    let outcomes = recognize_photos(&photos, &params, cancel, &|o, picture| reporter.photo(o, picture))?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(stopped(outcomes.iter().flatten().count()));
    }

    // 3. Decide, now that everything is known.
    reporter.phase(Phase::Grouping, photos.len());
    let mut outcomes: Vec<PhotoOutcome> = outcomes.into_iter().flatten().collect();
    decide(&mut outcomes, config, plate.threshold);
    let plan: Vec<Planned> = outcomes.iter().map(planned).collect();
    drop(outcomes);
    if opts.dry_run {
        return Ok(dry_result(&plan, manifest));
    }

    // 4. Write the decisions down, then do it.
    let (output_existed, record_existed) = (output.is_dir(), output.join(MXSORTER_DIR).is_dir());
    let started = check_room(room_needed(&plan, config, takes_room), system::free_space(&output), true).and_then(|()| {
        std::fs::create_dir_all(&output).with_context(|| format!("creating {}", output.display()))?;
        let mut journal = Journal::create(&manifest).context("starting the run record")?;
        journal.plan(&plan)?;
        Ok(journal)
    });
    match started {
        Ok(mut journal) => move_photos(&plan, manifest, &mut journal, cancel, reporter),
        Err(e) => {
            // Nothing moved: leave the folders as they were.
            let _ = std::fs::remove_file(manifest.journal_path());
            if !record_existed {
                let _ = std::fs::remove_dir(output.join(MXSORTER_DIR));
            }
            if !output_existed {
                let _ = std::fs::remove_dir(&output);
            }
            Err(e)
        }
    }
}

/// Look at all photos together (see [`crate::together`]).
fn decide(outcomes: &mut [PhotoOutcome], config: &RunConfig, threshold: f32) {
    let metas: Vec<_> = outcomes.iter().map(|o| o.meta.clone()).collect();
    let mut rank = vec![0; metas.len()];
    for (k, i) in time_order(&metas).into_iter().enumerate() {
        rank[i] = k;
    }
    let mut frames: Vec<(usize, Frame)> = outcomes
        .iter_mut()
        .zip(rank)
        .map(|(o, k)| {
            // A damaged photo has no time: it never gets a number from others and always ends
            // up where a person sees it.
            let time = o.meta.millis().filter(|_| o.meta.from_exif && o.error.is_none());
            (k, Frame { time, subject: o.subject, size: (o.width, o.height), analysis: &mut o.analysis })
        })
        .collect();
    frames.sort_by_key(|(k, _)| *k);
    let mut frames: Vec<Frame> = frames.into_iter().map(|(_, f)| f).collect();
    let learned = if config.start_list.is_empty() { learn_numbers(&mut frames, threshold) } else { 0 };
    let shared = if config.burst_grouping { share_numbers(&mut frames) } else { 0 };
    log::info!("{learned} photos were decided differently after seeing the whole race, {shared} got the number of their burst");
}

fn planned(o: &PhotoOutcome) -> Planned {
    let a = &o.analysis;
    Planned {
        src: o.path.to_string_lossy().into_owned(),
        numbers: a.numbers.clone(),
        confidence: a.confidence,
        reason: if a.status == PlateStatus::Unknown { Reason::Unknown } else { a.reason },
        candidates: a.to_candidates(o.width, o.height),
        timestamp: o.meta.camera_time(),
        error: o.error.clone(),
    }
}

fn room_needed(plan: &[Planned], config: &RunConfig, takes_room: bool) -> u64 {
    plan.iter()
        .map(|p| {
            let copies = targets(p, config).len() - usize::from(!takes_room);
            if copies == 0 {
                return 0;
            }
            std::fs::metadata(&p.src).map_or(0, |m| m.len()) * copies as u64
        })
        .sum()
}

fn dry_result(plan: &[Planned], mut manifest: Manifest) -> RunResult {
    for p in plan {
        for (number, op) in targets(p, &manifest.config) {
            manifest.entries.push(entry(p, String::new(), number, op));
        }
    }
    manifest.finished_at = Some(now_rfc3339());
    manifest.recount();
    RunResult { manifest_path: String::new(), ..manifest.result() }
}

fn entry(p: &Planned, dst: String, number: Option<String>, op: Op) -> Entry {
    Entry {
        src: p.src.clone(),
        dst,
        op,
        number,
        confidence: p.confidence,
        reason: p.reason,
        candidates: p.candidates.clone(),
        timestamp: p.timestamp.clone(),
        resolved: false,
        from: None,
        gone: false,
        error: p.error.clone(),
        size: None,
        mtime_ms: None,
    }
}

/// Carry out the plan, except for what `manifest` says is done already.
fn move_photos(plan: &[Planned], mut manifest: Manifest, journal: &mut Journal, cancel: &AtomicBool, reporter: &Reporter) -> Result<RunResult> {
    let config = manifest.config.clone();
    reporter.phase(Phase::Moving, plan.len());
    if let Err(e) = manifest.save() {
        log::warn!("the run record could not be saved yet: {e:#}");
    }
    let done: HashSet<(String, Option<String>)> = manifest.entries.iter().map(|e| (e.src.clone(), e.number.clone())).collect();
    let mut last_save = Instant::now();
    let mut stopped = false;

    // A panic here should not happen, but the photos are on the line: it ends the run like a
    // stop, with a complete record.
    let result = catch_unwind(AssertUnwindSafe(|| {
        for p in plan {
            if cancel.load(Ordering::Relaxed) {
                stopped = true;
                break;
            }
            put_photo(p, &config, &done, &mut manifest, journal);
            if last_save.elapsed() >= MANIFEST_SAVE_INTERVAL {
                if let Err(e) = manifest.save() {
                    log::warn!("the run record could not be saved: {e:#}");
                }
                last_save = Instant::now();
            }
            reporter.moved();
        }
    }));
    let broken = result.err().map(panic_message);

    manifest.cancelled = stopped || broken.is_some();
    manifest.finished_at = Some(now_rfc3339());
    manifest.recount();
    if let Err(e) = journal.finish(&manifest) {
        log::warn!("journal: {e:#}");
    }
    save_with_retries(&manifest)?;
    if let Some(msg) = broken {
        bail!("internal error while moving photos: {msg}. Everything that moved is recorded in {} and can be undone", manifest.path().display());
    }
    Ok(manifest.result())
}

/// Put one photo in its folders.
fn put_photo(p: &Planned, config: &RunConfig, done: &HashSet<(String, Option<String>)>, manifest: &mut Manifest, journal: &mut Journal) {
    let src = PathBuf::from(&p.src);
    // Copies of a photo that has moved are made from where it is now.
    let mut from = src.clone();
    for (k, (number, op)) in targets(p, config).into_iter().enumerate() {
        if done.contains(&(p.src.clone(), number.clone())) {
            if op == Op::Move {
                if let Some(e) = manifest.entries.iter().rev().find(|e| e.src == p.src && e.op == Op::Move) {
                    from = PathBuf::from(&e.dst);
                }
            }
            continue;
        }
        let dir = match &number {
            Some(n) => Path::new(&config.output).join(safe_folder_name(n)),
            None => manifest.unknown_dir(),
        };
        let moved = match op {
            Op::Move => move_file(&from, &dir),
            Op::Copy => copy_file(&from, &dir),
        };
        match moved {
            Ok(dst) => {
                let e = entry(p, dst.to_string_lossy().into_owned(), number, op).with_identity_of(&dst);
                // On the disk first, then in memory.
                if let Err(e) = journal.entry(&e) {
                    log::error!("journal: {e:#}");
                }
                manifest.entries.push(e);
                if op == Op::Move {
                    from = dst;
                }
            }
            Err(e) => {
                // The photo stays where it is; nothing is lost, but say so.
                let message = match (k, &number) {
                    (0, _) | (_, None) => format!("{e:#} (left in place)"),
                    (_, Some(n)) => format!("copy for {n} failed: {e:#}"),
                };
                log::error!("{}: {message}", p.src);
                let f = FailedFile { file: p.src.clone(), message };
                if let Err(e) = journal.failed(&f) {
                    log::error!("journal: {e:#}");
                }
                manifest.failed.push(f);
                if k == 0 {
                    return; // without the photo itself there is nothing to copy
                }
            }
        }
    }
}

/// Save the record, a few times if needed. The journal has everything already.
fn save_with_retries(manifest: &Manifest) -> Result<PathBuf> {
    let mut last = None;
    for attempt in 1..=MANIFEST_SAVE_ATTEMPTS {
        match manifest.save() {
            Ok(p) => return Ok(p),
            Err(e) => {
                log::warn!("saving the run record (attempt {attempt}): {e:#}");
                last = Some(e);
                std::thread::sleep(Duration::from_millis(200 * attempt as u64));
            }
        }
    }
    Err(last.expect("at least one attempt")).with_context(|| {
        format!("the photos are in their folders and every step is recorded in {}, but {} could not be written", manifest.journal_path().display(), manifest.path().display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(src: &Path, numbers: &[&str]) -> Planned {
        Planned {
            src: src.to_string_lossy().into_owned(),
            numbers: numbers.iter().map(|n| n.to_string()).collect(),
            confidence: 0.9,
            reason: if numbers.is_empty() { Reason::Unknown } else { Reason::Ocr },
            candidates: vec![],
            timestamp: None,
            error: None,
        }
    }

    #[test]
    fn every_rider_in_a_photo_gets_it() {
        let p = plan(Path::new("/a.jpg"), &["68", "67"]);
        let mut cfg = RunConfig::default();
        assert_eq!(targets(&p, &cfg), [(Some("68".into()), Op::Move), (Some("67".into()), Op::Copy)]);
        assert_eq!(targets(&plan(Path::new("/a.jpg"), &[]), &cfg), [(None, Op::Move)]);
        cfg.file_mode = FileMode::Copy;
        assert_eq!(targets(&p, &cfg), [(Some("68".into()), Op::Copy), (Some("67".into()), Op::Copy)]);
        cfg.multi_rider = MultiRider::FirstOnly;
        assert_eq!(targets(&p, &cfg), [(Some("68".into()), Op::Copy)]);
    }

    #[test]
    fn a_damaged_photo_never_gets_a_number_from_its_burst() {
        let photo = |name: &str, second: u32, number: Option<&str>, error: Option<String>| {
            let mut o = PhotoOutcome::new(Path::new(name));
            o.meta.timestamp = chrono::NaiveDate::from_ymd_opt(2026, 9, 8).unwrap().and_hms_opt(12, 0, second);
            (o.meta.from_exif, o.error, o.subject, o.width, o.height) = (true, error, Some([0.2, 0.2, 0.8, 0.8]), 1000, 1000);
            if let Some(n) = number {
                let quad = [[490.0, 490.0], [510.0, 490.0], [510.0, 510.0], [490.0, 510.0]];
                o.analysis.candidates = vec![crate::plate::ScoredCandidate { number: n.into(), score: 0.95, quad, source_text: n.into(), conf: 0.95 }];
                o.analysis.decide(0.9);
            }
            o
        };
        let numbers = |config: &RunConfig| {
            // Given in another order than they were taken.
            let mut o = vec![photo("/d.jpg", 1, None, Some("truncated".into())), photo("/c.jpg", 1, None, None), photo("/a.jpg", 1, Some("67"), None)];
            decide(&mut o, config, 0.9);
            o.iter().map(|o| o.analysis.numbers.join("+")).collect::<Vec<_>>()
        };
        assert_eq!(numbers(&RunConfig::default()), ["", "67", "67"]);
        assert_eq!(numbers(&RunConfig { burst_grouping: false, ..RunConfig::default() }), ["", "", "67"]);
    }

    #[test]
    fn the_speed_ignores_a_nap() {
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        let mut ticks: VecDeque<Instant> = (0..5).map(|i| at(i as f64)).collect();
        assert_eq!(speed(&ticks), 0.0, "too early to say");
        ticks.extend((5..11).map(|i| at(i as f64)));
        assert!((speed(&ticks) - 1.0).abs() < 1e-6);
        // The lid was closed for an hour.
        ticks.extend((1..11).map(|i| at(3610.0 + i as f64)));
        assert!((speed(&ticks) - 1.05).abs() < 0.01, "{}", speed(&ticks));
    }

    /// Stop in the middle of moving, then go on: every photo is in its folders exactly once.
    #[test]
    fn a_stopped_run_finishes_its_plan() {
        for mode in [FileMode::Move, FileMode::Copy] {
            let tmp = tempfile::tempdir().unwrap();
            let (source, output) = (tmp.path().join("card"), tmp.path().join("out"));
            std::fs::create_dir_all(&source).unwrap();
            let photos: Vec<PathBuf> = (0..5).map(|i| source.join(format!("p{i}.jpg"))).collect();
            for p in &photos {
                std::fs::write(p, p.to_string_lossy().as_bytes()).unwrap();
            }
            let plan = vec![plan(&photos[0], &["1"]), plan(&photos[1], &["67", "68"]), plan(&photos[2], &[]), plan(&photos[3], &["1"]), plan(&photos[4], &["2", "1"])];
            let mut cfg = RunConfig { file_mode: mode, ..RunConfig::default() };
            cfg.source = source.to_string_lossy().into_owned();
            cfg.output = output.to_string_lossy().into_owned();
            let opts = RunOptions { run_id: Some("20260908-120000-0001".into()), ..RunOptions::default() };
            let manifest = Manifest::new("20260908-120000-0001", &cfg, "Onbekend");
            let mut journal = Journal::create(&manifest).unwrap();
            journal.plan(&plan).unwrap();

            // The power goes after two photos, right before the copy for 68 is made.
            let quiet = |_: &Progress| {};
            let id = &manifest.run_id.clone();
            move_photos(&plan[..2], manifest, &mut journal, &AtomicBool::new(false), &Reporter::new(id, &quiet)).unwrap();
            let journal = crate::manifest::journal_path(&output, id);
            let lines: Vec<String> = std::fs::read_to_string(&journal).unwrap().lines().map(str::to_string).collect();
            let kept: Vec<String> = lines.into_iter().filter(|l| !l.contains("\"finished\"") && (l.contains("\"plan\"") || !l.contains("\"number\":\"68\""))).collect();
            std::fs::write(&journal, kept.join("\n") + "\n").unwrap();
            std::fs::remove_file(crate::manifest::manifest_path(&output, id)).unwrap();
            std::fs::remove_dir_all(output.join("68")).unwrap();

            let r = run(&cfg, &opts, Arc::new(AtomicBool::new(false)), &quiet).unwrap();
            assert_eq!((r.total, r.sorted, r.multi, r.unknown, r.failed_count), (5, 2, 2, 1, 0), "{mode:?}");
            for (dir, names) in [("1", vec!["p0.jpg", "p3.jpg", "p4.jpg"]), ("2", vec!["p4.jpg"]), ("67", vec!["p1.jpg"]), ("68", vec!["p1.jpg"]), ("Onbekend", vec!["p2.jpg"])] {
                let mut here: Vec<String> = std::fs::read_dir(output.join(dir)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
                here.sort();
                assert_eq!(here, names, "{mode:?} {dir}");
            }
            assert_eq!(photos.iter().all(|p| p.exists()), mode == FileMode::Copy);

            let mut m = Manifest::load(&output, "20260908-120000-0001").unwrap();
            let u = crate::fileops::undo(&mut m).unwrap();
            assert!(u.failed.is_empty(), "{:?}", u.failed);
            assert!(photos.iter().all(|p| std::fs::read(p).unwrap() == p.to_string_lossy().as_bytes()));
        }
    }

    #[test]
    fn a_full_disk_is_noticed_before_anything_moves() {
        const MB: u64 = 1_000_000;
        let room = |photos: u64, free: u64| check_room(photos * MB, Some(free * MB), true).map_err(|e| e.downcast::<NoRoom>().unwrap());
        assert_eq!(room(0, 0), Ok(()), "moving on the same disk takes no room");
        assert_eq!(room(8, 20), Ok(()), "a few copies fit on a card that is nearly full");
        assert_eq!(room(8, 12), Err(NoRoom { need: 16 * MB, free: 12 * MB, riders: true }));
        assert_eq!(room(10_000, 10_400), Ok(()));
        let e = room(10_000, 10_200).unwrap_err();
        assert_eq!(e.need, 10_300 * MB, "what is needed is always more than what is free");
        assert!(e.to_string().contains("10.3 GB and 10.2 GB is free"), "{e}");
        assert!(check_room(u64::MAX / 2, None, false).is_ok(), "nobody knows how much is free");
    }
}

//! The sorting run: scan -> recognize (worker pool, one OCR engine per thread) ->
//! burst grouping -> move/copy with a manifest. Also the shared photo-analysis loop used
//! by the CLI `eval` command.

use std::collections::{BTreeMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::burst::{group_by_time, propagate, PhotoMeta};
use crate::fileops::{copy_file, move_file, safe_folder_name};
use crate::manifest::{new_run_id, now_rfc3339, validate_run_id, Entry, Journal, Manifest, Op, Stats};
use crate::ocr::{load_image_oriented_bytes, OcrEngine, OcrOptions, TextHit, DEFAULT_DET_MODEL, DEFAULT_REC_DICT, DEFAULT_REC_MODEL};
use crate::plate::{analyze, PlateAnalysis, PlateOptions, PlateStatus, Reason, StartList};
use crate::scan::{list_photos, DEFAULT_OUTPUT_SUBFOLDER, MXSORTER_DIR};
use crate::thumbs::{crop_quad, data_url, make_thumbnail, encode_jpeg, thumbs_dir, path_hash, CROP_SIDE, THUMB_QUALITY, THUMB_SIDE};
use crate::types::{Counts, FailedFile, FileMode, ItemStatus, MultiRider, NumberCount, Phase, Progress, RecentItem, RunConfig, RunResult};

/// Default short side of the second detection pass over unknown photos
/// (`Settings.escalate_side`). 1600 is where the DB detector's plate recall levels off
/// against the [`MAX_DET_PIXELS`](crate::ocr::MAX_DET_PIXELS) cap (`bench/RESULTS.md`).
pub const DEFAULT_ESCALATE_SIDE: u32 = 1600;
/// Minimum interval between two progress callbacks.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// The `.json` manifest is saved after this many entries during the moving phase (the
/// journal records every entry immediately; this only limits how much a later load has
/// to merge).
pub const MANIFEST_SAVE_EVERY: usize = 200;
/// ... and at least this often.
pub const MANIFEST_SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// Attempts for the final manifest save (transient sharing violations, disk full after
/// freeing the thumbnail cache).
pub const MANIFEST_SAVE_ATTEMPTS: u32 = 3;
pub const MAX_RECENT: usize = 12;
/// Candidate crops saved per unknown/multi photo.
pub const MAX_CROPS: usize = 3;
/// Upper bound for automatic thread selection.
pub const MAX_AUTO_THREADS: usize = 6;
/// Hard upper bound for an explicitly requested thread count: every worker holds its
/// own OCR sessions and a decoded photo (~0.5 GB with 24 MP files).
pub const MAX_THREADS: usize = 16;

/// Lock a mutex, recovering from poisoning (a panic in one worker must not take the
/// others down with it).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Text of a panic payload.
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// `true` when the default detector, recognizer and dictionary are present.
pub fn models_ok(models_dir: &Path) -> bool {
    [DEFAULT_DET_MODEL, DEFAULT_REC_MODEL, DEFAULT_REC_DICT].iter().all(|f| models_dir.join(f).is_file())
}

/// Locate the models folder: `$MXSORT_MODELS`, then the given hints, then
/// `<exe dir>/models`, `<exe dir>/../Resources/models` (macOS bundle),
/// `<exe dir>/../../models` (cargo target dir), `<cwd>/models`.
pub fn find_models_dir(hints: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env) = std::env::var("MXSORT_MODELS") {
        if !env.is_empty() {
            candidates.push(PathBuf::from(env));
        }
    }
    candidates.extend(hints.iter().cloned());
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("models"));
            candidates.push(dir.join("../Resources/models"));
            candidates.push(dir.join("../../models"));
            candidates.push(dir.join("../../../models"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("models"));
    }
    candidates.into_iter().find(|c| models_ok(c)).map(|c| std::fs::canonicalize(&c).unwrap_or(c))
}

/// `clamp(cores - 1, 1, 6)`.
pub fn auto_threads() -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    cores.saturating_sub(1).clamp(1, MAX_AUTO_THREADS)
}

/// `requested` (clamped to [`MAX_THREADS`]), or [`auto_threads`] when it is 0.
pub fn effective_threads(requested: usize) -> usize {
    if requested == 0 {
        auto_threads()
    } else {
        requested.min(MAX_THREADS)
    }
}

/// Run-time options that are not part of the (persisted) `RunConfig`.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub models_dir: PathBuf,
    /// 0 = auto.
    pub threads: usize,
    /// Short side of the first detection pass (pixels).
    pub limit_side: u32,
    pub escalate: bool,
    /// Short side of the second pass over photos still unknown after the first.
    pub escalate_side: u32,
    /// Analyse and report, but move nothing and write no manifest.
    pub dry_run: bool,
    /// Use this run id (`YYYYMMDD-HHMMSS-xxxx`, see [`validate_run_id`]) instead of
    /// generating one, so a caller can know the id before the run starts.
    pub run_id: Option<String>,
}

impl RunOptions {
    /// Take threads / limit_side / escalate / escalate_side from the config.
    pub fn from_config(config: &RunConfig, models_dir: impl Into<PathBuf>) -> Self {
        Self {
            models_dir: models_dir.into(),
            threads: config.threads,
            limit_side: config.limit_side,
            escalate: config.escalate,
            escalate_side: config.escalate_side,
            dry_run: false,
            run_id: None,
        }
    }
}

/// Everything known about one analysed photo.
#[derive(Debug, Clone)]
pub struct PhotoOutcome {
    pub index: usize,
    pub path: PathBuf,
    pub meta: PhotoMeta,
    /// Raw OCR hits (only kept when `RecognizeParams::keep_hits`).
    pub hits: Vec<TextHit>,
    pub analysis: PlateAnalysis,
    /// 160 px JPEG data URL for the live feed.
    pub thumb: Option<String>,
    /// Cached candidate crops (aligned with `analysis.candidates`).
    pub crop_paths: Vec<String>,
    /// Set when the photo could not be read/decoded/analysed; the analysis is then `Unknown`.
    pub error: Option<String>,
    /// Wall time spent on this photo in its worker thread.
    pub ms: f64,
    /// The second (`escalate_side`) pass produced the final analysis.
    pub escalated: bool,
    pub width: u32,
    pub height: u32,
}

impl PhotoOutcome {
    pub fn item_status(&self) -> ItemStatus {
        status_of(&self.analysis)
    }
}

fn status_of(a: &PlateAnalysis) -> ItemStatus {
    match a.status {
        PlateStatus::Sorted => ItemStatus::Sorted,
        PlateStatus::Multi => ItemStatus::Multi,
        PlateStatus::Unknown => ItemStatus::Unknown,
    }
}

/// Parameters of the recognition loop.
#[derive(Debug, Clone)]
pub struct RecognizeParams<'a> {
    pub models_dir: &'a Path,
    /// 0 = auto.
    pub threads: usize,
    /// Short side of the first detection pass.
    pub limit_side: u32,
    pub escalate: bool,
    /// Short side of the second pass (only when `escalate` and larger than `limit_side`).
    pub escalate_side: u32,
    pub plate: PlateOptions,
    pub start_list: Option<&'a StartList>,
    /// Folder for cached thumbs/crops (`None` = keep nothing on disk).
    pub thumb_cache: Option<&'a Path>,
    /// Produce the 160 px feed thumbnail.
    pub thumbs: bool,
    /// Keep the raw OCR hits in the outcome (debugging / eval).
    pub keep_hits: bool,
}

/// `<cache_dir>/<hash of src>-<kind>.jpg`
pub fn cache_file(cache_dir: &Path, src: &Path, kind: &str) -> PathBuf {
    cache_dir.join(format!("{}-{kind}.jpg", path_hash(src)))
}

fn empty_outcome(index: usize, path: &Path) -> PhotoOutcome {
    PhotoOutcome {
        index,
        path: path.to_path_buf(),
        meta: PhotoMeta { path: path.to_path_buf(), timestamp: None, subsec: None, from_exif: false },
        hits: Vec::new(),
        analysis: PlateAnalysis::unknown(),
        thumb: None,
        crop_paths: Vec::new(),
        error: None,
        ms: 0.0,
        escalated: false,
        width: 0,
        height: 0,
    }
}

/// Analyse one photo with an engine; errors are returned to be recorded, never
/// propagated. A panic inside the decoder or the OCR engine (malformed file, library
/// assertion) is caught and recorded the same way, so one photo cannot abort the run.
fn process_photo(engine: &mut OcrEngine, index: usize, path: &Path, p: &RecognizeParams) -> PhotoOutcome {
    let t0 = Instant::now();
    match catch_unwind(AssertUnwindSafe(|| process_photo_inner(engine, index, path, p))) {
        Ok(outcome) => outcome,
        Err(payload) => {
            let msg = panic_message(payload);
            log::error!("{}: internal error: {msg}", path.display());
            let mut outcome = empty_outcome(index, path);
            outcome.error = Some(format!("internal error: {msg}"));
            outcome.ms = t0.elapsed().as_secs_f64() * 1e3;
            outcome
        }
    }
}

fn process_photo_inner(engine: &mut OcrEngine, index: usize, path: &Path, p: &RecognizeParams) -> PhotoOutcome {
    let t0 = Instant::now();
    let mut outcome = empty_outcome(index, path);
    let result: Result<()> = (|| {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        outcome.meta = PhotoMeta::from_bytes(path, &bytes);
        let img = load_image_oriented_bytes(&bytes).with_context(|| format!("decoding {}", path.display()))?;
        drop(bytes);
        let (w, h) = (img.width(), img.height());
        outcome.width = w;
        outcome.height = h;
        let mut hits = engine.recognize(&img)?;
        let mut analysis = analyze(&hits, w, h, &p.plate, p.start_list);
        // Second pass at the larger short side, only when the first left the photo
        // unknown and the larger side actually gives the detector more pixels (the
        // upscale and area caps can make both passes identical for tiny or huge photos).
        // An unknown whose top candidate already reaches the threshold was *vetoed* (the
        // partial-read conflict rule): that photo belongs in review with its candidates,
        // and a second pass must not overturn the veto with a narrower read.
        let vetoed = analysis.status == PlateStatus::Unknown && analysis.top_score() >= p.plate.threshold;
        if analysis.status == PlateStatus::Unknown && !vetoed && p.escalate && p.escalate_side > p.limit_side {
            let det = engine.detector();
            let same_size = det.network_size(w, h) == det.network_size_with_limit(w, h, p.escalate_side);
            if !same_size {
                let hits2 = engine.recognize_with_limit(&img, p.escalate_side)?;
                let a2 = analyze(&hits2, w, h, &p.plate, p.start_list);
                if a2.status != PlateStatus::Unknown || a2.top_score() > analysis.top_score() {
                    analysis = a2;
                    hits = hits2;
                    outcome.escalated = true;
                }
            }
        }
        if p.thumbs || p.thumb_cache.is_some() {
            let thumb = make_thumbnail(&img, THUMB_SIDE);
            let jpeg = encode_jpeg(&thumb, THUMB_QUALITY)?;
            if let Some(cache) = p.thumb_cache {
                let _ = std::fs::write(cache_file(cache, path, "t160"), &jpeg);
            }
            if p.thumbs {
                outcome.thumb = Some(data_url(&jpeg));
            }
        }
        if let Some(cache) = p.thumb_cache {
            if analysis.status != PlateStatus::Sorted {
                for (i, c) in analysis.candidates.iter().take(MAX_CROPS).enumerate() {
                    let crop = crop_quad(&img, &c.quad, 0.35);
                    let small = make_thumbnail(&crop, CROP_SIDE);
                    if let Ok(jpeg) = encode_jpeg(&small, THUMB_QUALITY) {
                        let f = cache_file(cache, path, &format!("c{i}"));
                        if std::fs::write(&f, &jpeg).is_ok() {
                            outcome.crop_paths.push(f.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
        if p.keep_hits {
            outcome.hits = hits;
        }
        outcome.analysis = analysis;
        Ok(())
    })();
    if let Err(e) = result {
        log::warn!("{}: {e:#}", path.display());
        outcome.error = Some(format!("{e:#}"));
        outcome.analysis = PlateAnalysis::unknown();
    }
    outcome.ms = t0.elapsed().as_secs_f64() * 1e3;
    outcome
}

/// Analyse photos on a worker pool. Returns one outcome per input path (in input order);
/// `None` for photos not reached because `cancel` was set. `on_photo` is called from the
/// worker threads as each photo completes (in completion order).
pub fn recognize_photos(
    paths: &[PathBuf],
    params: &RecognizeParams,
    cancel: &AtomicBool,
    on_photo: &(dyn Fn(&PhotoOutcome) + Sync),
) -> Result<Vec<Option<PhotoOutcome>>> {
    if !models_ok(params.models_dir) {
        bail!("OCR models not found in {}", params.models_dir.display());
    }
    if let Some(cache) = params.thumb_cache {
        std::fs::create_dir_all(cache).with_context(|| format!("creating {}", cache.display()))?;
    }
    let n = paths.len();
    let threads = effective_threads(params.threads).min(n.max(1));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<PhotoOutcome>>> = Mutex::new((0..n).map(|_| None).collect());
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let abort = AtomicBool::new(false);

    let fail = |e: anyhow::Error| {
        let mut f = lock(&failure);
        if f.is_none() {
            *f = Some(e);
        }
        abort.store(true, Ordering::SeqCst);
    };

    // A panic that still escapes (worker set-up, the scope itself) becomes an error
    // instead of unwinding through the caller with no result and no cleanup.
    let scope_result = catch_unwind(AssertUnwindSafe(|| {
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let opts = OcrOptions::default().with_threads(1).with_limit_side_len(params.limit_side);
                    let mut engine = match OcrEngine::from_models_dir(params.models_dir, opts) {
                        Ok(e) => e,
                        Err(e) => {
                            fail(e.context("loading the OCR models"));
                            return;
                        }
                    };
                    loop {
                        if cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        if i >= n {
                            break;
                        }
                        let outcome = process_photo(&mut engine, i, &paths[i], params);
                        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| on_photo(&outcome))) {
                            fail(anyhow::anyhow!("internal error in the progress callback: {}", panic_message(payload)));
                            lock(&results)[i] = Some(outcome);
                            break;
                        }
                        lock(&results)[i] = Some(outcome);
                    }
                });
            }
        });
    }));
    if let Err(payload) = scope_result {
        fail(anyhow::anyhow!("internal error in a worker thread: {}", panic_message(payload)));
    }

    if let Some(e) = lock(&failure).take() {
        return Err(e);
    }
    Ok(results.into_inner().unwrap_or_else(PoisonError::into_inner))
}

struct ReporterState {
    phase: Phase,
    done: usize,
    total: usize,
    counts: Counts,
    recent: VecDeque<RecentItem>,
    current_file: Option<String>,
    phase_start: Instant,
    last_emit: Option<Instant>,
}

/// Throttled progress reporting (at most every 250 ms, always on phase changes).
struct Reporter<'a> {
    run_id: String,
    cb: &'a (dyn Fn(&Progress) + Sync),
    state: Mutex<ReporterState>,
}

impl<'a> Reporter<'a> {
    fn new(run_id: &str, cb: &'a (dyn Fn(&Progress) + Sync)) -> Self {
        Self {
            run_id: run_id.to_string(),
            cb,
            state: Mutex::new(ReporterState {
                phase: Phase::Scanning,
                done: 0,
                total: 0,
                counts: Counts::default(),
                recent: VecDeque::new(),
                current_file: None,
                phase_start: Instant::now(),
                last_emit: None,
            }),
        }
    }

    fn snapshot(&self, s: &ReporterState) -> Progress {
        let elapsed = s.phase_start.elapsed().as_secs_f64();
        let per_sec = if elapsed > 0.0 && s.done > 0 { s.done as f64 / elapsed } else { 0.0 };
        let eta_secs = if per_sec > 0.0 && s.total >= s.done { Some((s.total - s.done) as f64 / per_sec) } else { None };
        Progress {
            run_id: self.run_id.clone(),
            phase: s.phase,
            done: s.done,
            total: s.total,
            per_sec,
            eta_secs,
            current_file: s.current_file.clone(),
            counts: s.counts,
            recent: s.recent.iter().cloned().collect(),
        }
    }

    fn emit_locked(&self, s: &mut ReporterState, force: bool) {
        let now = Instant::now();
        if !force {
            if let Some(last) = s.last_emit {
                if now.duration_since(last) < PROGRESS_INTERVAL {
                    return;
                }
            }
        }
        s.last_emit = Some(now);
        let p = self.snapshot(s);
        (self.cb)(&p);
    }

    fn set_phase(&self, phase: Phase, total: usize, counts: Option<Counts>) {
        let mut s = lock(&self.state);
        s.phase = phase;
        s.total = total;
        s.done = 0;
        s.phase_start = Instant::now();
        s.current_file = None;
        if let Some(c) = counts {
            s.counts = c;
        }
        self.emit_locked(&mut s, true);
    }

    fn photo_done(&self, o: &PhotoOutcome) {
        let mut s = lock(&self.state);
        s.done += 1;
        match o.analysis.status {
            PlateStatus::Sorted => s.counts.sorted += 1,
            PlateStatus::Multi => s.counts.multi += 1,
            PlateStatus::Unknown => s.counts.unknown += 1,
        }
        s.current_file = Some(o.path.to_string_lossy().into_owned());
        s.recent.push_front(RecentItem {
            file: o.path.to_string_lossy().into_owned(),
            numbers: o.analysis.numbers.clone(),
            status: o.item_status(),
            thumb: o.thumb.clone(),
        });
        s.recent.truncate(MAX_RECENT);
        self.emit_locked(&mut s, false);
    }

    fn step(&self, done: usize, file: &Path) {
        let mut s = lock(&self.state);
        s.done = done;
        s.current_file = Some(file.to_string_lossy().into_owned());
        self.emit_locked(&mut s, false);
    }

    fn finish(&self, phase: Phase) {
        let mut s = lock(&self.state);
        s.phase = phase;
        s.current_file = None;
        self.emit_locked(&mut s, true);
    }
}

/// Sort numbers numerically, then alphabetically ("7" < "18" < "18A" < "100").
pub fn number_sort_key(n: &str) -> (u32, String) {
    let digits: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
    (digits.parse().unwrap_or(u32::MAX), n[digits.len()..].to_string())
}

/// The planned file operations of one photo: `(number, op)`; `None` = unknown folder.
fn plan_ops(analysis: &PlateAnalysis, config: &RunConfig) -> Vec<(Option<String>, Op)> {
    let primary = Op::from(config.file_mode);
    match analysis.status {
        PlateStatus::Unknown => vec![(None, primary)],
        PlateStatus::Sorted => vec![(Some(analysis.numbers[0].clone()), primary)],
        PlateStatus::Multi => {
            let mut ops = vec![(Some(analysis.numbers[0].clone()), primary)];
            if config.multi_rider == MultiRider::CopyToEach {
                for n in analysis.numbers.iter().skip(1) {
                    ops.push((Some(n.clone()), Op::Copy));
                }
            }
            ops
        }
    }
}

/// Run a complete sort. `on_progress` is invoked from worker threads (recognizing) and
/// from the calling thread (other phases), never more often than every 250 ms except on
/// phase changes; keep it quick. Set `cancel` from any thread to stop: during
/// recognition nothing has been moved yet; during moving the run stops after the current
/// file and the manifest is complete, so undo works.
pub fn run(
    config: &RunConfig,
    opts: &RunOptions,
    cancel: Arc<AtomicBool>,
    on_progress: &(dyn Fn(&Progress) + Sync),
) -> Result<RunResult> {
    let started = Instant::now();
    let started_at = now_rfc3339();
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
    let output = if config.output.is_empty() { source.join(DEFAULT_OUTPUT_SUBFOLDER) } else { PathBuf::from(&config.output) };
    if !models_ok(&opts.models_dir) {
        bail!("OCR models not found in {}", opts.models_dir.display());
    }
    let mut config = config.clone();
    config.output = output.to_string_lossy().into_owned();
    if config.unknown_folder_name.trim().is_empty() {
        config.unknown_folder_name = "Onbekend".to_string();
    }
    let unknown_dir = output.join(&config.unknown_folder_name);
    let reporter = Reporter::new(&run_id, on_progress);
    let plate_opts = PlateOptions::for_strictness(config.strictness, config.allow_letters);
    let start_list = StartList::from(&config.start_list);
    let start_list = if start_list.is_empty() { None } else { Some(&start_list) };

    // Remembered so that a run that moves nothing (cancelled, failed) can leave the
    // output folder exactly as it found it — including a user-created empty folder.
    let output_preexisted = output.is_dir();
    let mxsorter_preexisted = output.join(MXSORTER_DIR).is_dir();

    let cancelled_result = |total: usize, reporter: &Reporter| -> RunResult {
        reporter.finish(Phase::Cancelled);
        RunResult {
            run_id: run_id.clone(),
            source: config.source.clone(),
            output: config.output.clone(),
            started_at: started_at.clone(),
            finished_at: now_rfc3339(),
            duration_secs: started.elapsed().as_secs_f64(),
            total,
            sorted: 0,
            unknown: 0,
            multi: 0,
            per_number: Vec::new(),
            unknown_folder: config.unknown_folder_name.clone(),
            manifest_path: String::new(),
            cancelled: true,
            file_mode: config.file_mode,
            failed: Vec::new(),
            failed_count: 0,
        }
    };

    // 1. scanning
    reporter.set_phase(Phase::Scanning, 0, None);
    let photos = list_photos(&source, config.include_subfolders, std::slice::from_ref(&output));
    if cancel.load(Ordering::Relaxed) {
        return Ok(cancelled_result(0, &reporter));
    }

    // 2. recognizing
    reporter.set_phase(Phase::Recognizing, photos.len(), None);
    let cache_dir = if opts.dry_run { None } else { Some(thumbs_dir(&output, &run_id)) };
    let cleanup = || cleanup_untouched_output(&output, cache_dir.as_deref(), output_preexisted, mxsorter_preexisted);
    let params = RecognizeParams {
        models_dir: &opts.models_dir,
        threads: opts.threads,
        limit_side: opts.limit_side,
        escalate: opts.escalate,
        escalate_side: opts.escalate_side,
        plate: plate_opts.clone(),
        start_list,
        thumb_cache: cache_dir.as_deref(),
        thumbs: true,
        keep_hits: false,
    };
    let outcomes = match recognize_photos(&photos, &params, &cancel, &|o| reporter.photo_done(o)) {
        Ok(o) => o,
        Err(e) => {
            // Nothing was moved: the run must not leave a ghost `.mxsorter` behind that
            // would make the folder look "already sorted".
            cleanup();
            reporter.finish(Phase::Error);
            return Err(e);
        }
    };
    if cancel.load(Ordering::Relaxed) {
        let analysed = outcomes.iter().filter(|o| o.is_some()).count();
        cleanup();
        return Ok(cancelled_result(analysed, &reporter));
    }
    let mut outcomes: Vec<PhotoOutcome> = outcomes.into_iter().map(|o| o.expect("all photos analysed")).collect();

    // 3. grouping
    reporter.set_phase(Phase::Grouping, photos.len(), None);
    if config.burst_grouping && photos.len() > 1 {
        let metas = burst_metas(&outcomes);
        let groups = group_by_time(&metas, config.burst_gap_secs);
        let mut analyses: Vec<PlateAnalysis> = outcomes.iter().map(|o| o.analysis.clone()).collect();
        let changed = propagate(&groups, &metas, &mut analyses, config.burst_gap_secs);
        log::info!("burst grouping: {} groups, {changed} photos inherited a number", groups.len());
        for (o, a) in outcomes.iter_mut().zip(analyses) {
            o.analysis = a;
        }
    }
    let mut counts = Counts::default();
    for o in &outcomes {
        match o.analysis.status {
            PlateStatus::Sorted => counts.sorted += 1,
            PlateStatus::Multi => counts.multi += 1,
            PlateStatus::Unknown => counts.unknown += 1,
        }
    }

    // 4. moving
    reporter.set_phase(Phase::Moving, photos.len(), Some(counts));
    let mut manifest = Manifest::new(&run_id, &config, &config.unknown_folder_name);
    manifest.started_at = started_at.clone();
    let mut journal: Option<Journal> = None;
    if !opts.dry_run {
        // The journal is the durable record of every operation; the .json manifest is a
        // convenience copy that may lag behind (see `Manifest::load`). Neither being
        // writable before anything moved is a reason to stop while it is still safe.
        let started = std::fs::create_dir_all(&output)
            .with_context(|| format!("creating {}", output.display()))
            .and_then(|()| Journal::create(&manifest).context("starting the run journal"));
        match started {
            Ok(j) => journal = Some(j),
            Err(e) => {
                cleanup();
                reporter.finish(Phase::Error);
                return Err(e);
            }
        }
        if let Err(e) = manifest.save() {
            log::warn!("the manifest could not be saved yet: {e:#}");
        }
    }
    let mut stats = Stats::default();
    let mut per_number: BTreeMap<String, usize> = BTreeMap::new();
    let mut since_save = 0usize;
    let mut last_save = Instant::now();
    let mut was_cancelled = false;

    // A panic in the moving loop (it should not happen, but the photos are on the line)
    // ends the run like a cancel: the manifest below is still written and consistent.
    let loop_result = catch_unwind(AssertUnwindSafe(|| {
        for (i, o) in outcomes.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                was_cancelled = true;
                break;
            }
            let a = &o.analysis;
            let ops = plan_ops(a, &config);
            let mut primary_ok = false;
            for (k, (number, op)) in ops.into_iter().enumerate() {
                let dir = match &number {
                    Some(n) => output.join(safe_folder_name(n)),
                    None => unknown_dir.clone(),
                };
                if opts.dry_run {
                    if let Some(n) = &number {
                        *per_number.entry(n.clone()).or_insert(0) += 1;
                    }
                    primary_ok = true;
                    continue;
                }
                // Copies of a multi-rider photo are made from the source in copy mode, and from
                // the already moved primary file in move mode.
                let src_now: PathBuf = if op == Op::Copy && config.file_mode == FileMode::Move {
                    manifest.entries.iter().rev().find(|e| e.src == o.path.to_string_lossy()).map(|e| PathBuf::from(&e.dst)).unwrap_or_else(|| o.path.clone())
                } else {
                    o.path.clone()
                };
                let done = match op {
                    Op::Move => move_file(&src_now, &dir),
                    Op::Copy => copy_file(&src_now, &dir),
                };
                match done {
                    Ok(dst) => {
                        let reason = if a.status == PlateStatus::Unknown { Reason::Unknown } else { a.reason };
                        let entry = Entry {
                            src: o.path.to_string_lossy().into_owned(),
                            dst: dst.to_string_lossy().into_owned(),
                            op,
                            number: number.clone(),
                            confidence: a.confidence,
                            reason,
                            candidates: a.to_candidates(MAX_CROPS),
                            timestamp: o.meta.timestamp_string(),
                            crop_paths: o.crop_paths.clone(),
                            resolved: false,
                            error: o.error.clone(),
                            size: None,
                            mtime_ms: None,
                        }
                        .with_identity_of(&dst);
                        // Durable first, then in memory.
                        if let Some(j) = journal.as_mut() {
                            if let Err(e) = j.entry(&entry) {
                                log::error!("journal: {e:#}");
                            }
                        }
                        manifest.entries.push(entry);
                        since_save += 1;
                        if k == 0 {
                            primary_ok = true;
                        }
                        if let Some(n) = &number {
                            *per_number.entry(n.clone()).or_insert(0) += 1;
                        }
                    }
                    Err(e) => {
                        // The file stays where it is; nothing is lost — but say so.
                        let message = if k == 0 {
                            format!("{e:#} (left in place)")
                        } else {
                            format!("copy for {} failed: {e:#}", number.as_deref().unwrap_or("?"))
                        };
                        log::error!("{}: {message}", o.path.display());
                        let f = FailedFile { file: o.path.to_string_lossy().into_owned(), message };
                        if let Some(j) = journal.as_mut() {
                            if let Err(e) = j.failed(&f) {
                                log::error!("journal: {e:#}");
                            }
                        }
                        manifest.failed.push(f);
                        if k == 0 {
                            break; // without the primary there is nothing to copy from
                        }
                    }
                }
            }
            if primary_ok {
                stats.total += 1;
                match a.status {
                    PlateStatus::Sorted => stats.sorted += 1,
                    PlateStatus::Multi => stats.multi += 1,
                    PlateStatus::Unknown => stats.unknown += 1,
                }
            }
            stats.failed = manifest.failed.len();
            if !opts.dry_run && (since_save >= MANIFEST_SAVE_EVERY || last_save.elapsed() >= MANIFEST_SAVE_INTERVAL) {
                manifest.stats = stats;
                if let Err(e) = manifest.save() {
                    // Not fatal: every entry is in the journal; the save is retried at the end.
                    log::warn!("the manifest could not be saved: {e:#}");
                }
                since_save = 0;
                last_save = Instant::now();
            }
            reporter.step(i + 1, &o.path);
        }
    }));
    let internal_error = loop_result.err().map(panic_message);
    if let Some(msg) = &internal_error {
        log::error!("internal error in the moving phase: {msg}; stopping after {} entries", manifest.entries.len());
        was_cancelled = true;
    }

    stats.failed = manifest.failed.len();
    manifest.stats = stats;
    manifest.cancelled = was_cancelled;
    manifest.finished_at = Some(now_rfc3339());
    let manifest_path = if opts.dry_run {
        String::new()
    } else {
        if let Some(j) = journal.as_mut() {
            if let Err(e) = j.finish(&manifest) {
                log::warn!("journal: {e:#}");
            }
        }
        match save_with_retries(&manifest, cache_dir.as_deref()) {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(e) => {
                reporter.finish(Phase::Error);
                return Err(e);
            }
        }
    };
    if let Some(msg) = internal_error {
        reporter.finish(Phase::Error);
        bail!(
            "internal error while moving photos: {msg}. The run stopped after {} file operations; they are all in the manifest {} and can be undone",
            manifest.entries.len(),
            manifest_path
        );
    }
    reporter.finish(if was_cancelled { Phase::Cancelled } else { Phase::Done });

    let mut per_number: Vec<NumberCount> = per_number.into_iter().map(|(number, count)| NumberCount { number, count }).collect();
    per_number.sort_by_key(|n| number_sort_key(&n.number));
    Ok(RunResult {
        run_id,
        source: config.source.clone(),
        output: config.output.clone(),
        started_at,
        finished_at: manifest.finished_at.clone().unwrap_or_default(),
        duration_secs: started.elapsed().as_secs_f64(),
        total: stats.total,
        sorted: stats.sorted,
        unknown: stats.unknown,
        multi: stats.multi,
        per_number,
        unknown_folder: config.unknown_folder_name.clone(),
        manifest_path,
        cancelled: was_cancelled,
        file_mode: config.file_mode,
        failed_count: manifest.failed.len(),
        failed: manifest.failed,
    })
}

/// Time metadata for burst grouping. Photos that could not be analysed (unreadable or
/// corrupt file) get no timestamp: they never join a burst and never inherit a number,
/// so a damaged file always lands in the unknown folder where the review flow shows it.
fn burst_metas(outcomes: &[PhotoOutcome]) -> Vec<PhotoMeta> {
    outcomes
        .iter()
        .map(|o| {
            let mut m = o.meta.clone();
            if o.error.is_some() {
                m.timestamp = None;
            }
            m
        })
        .collect()
}

/// Leave no trace in the output folder when nothing was moved: this run's thumbnail
/// cache, then — only when empty, and only if this run created them — the `thumbs`,
/// `.mxsorter` and output folders. A pre-existing (user-chosen) output folder and the
/// caches/manifests of other runs are never touched.
fn cleanup_untouched_output(output: &Path, cache_dir: Option<&Path>, output_preexisted: bool, mxsorter_preexisted: bool) {
    let Some(cache) = cache_dir else { return };
    let _ = std::fs::remove_dir_all(cache);
    if let Some(thumbs) = cache.parent() {
        let _ = std::fs::remove_dir(thumbs);
    }
    if !mxsorter_preexisted {
        let _ = std::fs::remove_dir(output.join(MXSORTER_DIR));
    }
    if !output_preexisted {
        let _ = std::fs::remove_dir(output);
    }
}

fn is_disk_full(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<std::io::Error>().map(|io| io.kind() == std::io::ErrorKind::StorageFull).unwrap_or(false))
}

/// Save the final manifest, retrying transient failures; when the disk is full, this
/// run's thumbnail cache (optional: thumbnails are regenerated on demand) is deleted to
/// make room. The journal already holds every operation, so a persistent failure is
/// reported with that in the message.
fn save_with_retries(manifest: &Manifest, cache_dir: Option<&Path>) -> Result<PathBuf> {
    let mut last = None;
    for attempt in 0..MANIFEST_SAVE_ATTEMPTS {
        match manifest.save() {
            Ok(p) => return Ok(p),
            Err(e) => {
                log::warn!("saving the manifest (attempt {}): {e:#}", attempt + 1);
                if let (true, Some(cache)) = (is_disk_full(&e), cache_dir) {
                    log::warn!("disk full: removing the thumbnail cache {}", cache.display());
                    let _ = std::fs::remove_dir_all(cache);
                }
                last = Some(e);
                std::thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
            }
        }
    }
    Err(last.expect("at least one attempt")).with_context(|| {
        format!(
            "the photos were moved and every operation is recorded in the journal {}, but the manifest {} could not be written",
            manifest.journal_path().display(),
            manifest.path().display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_ordering() {
        let mut v = vec!["100", "18A", "7", "18", "abc", "1"];
        v.sort_by_key(|n| number_sort_key(n));
        assert_eq!(v, vec!["1", "7", "18", "18A", "100", "abc"]);
    }

    #[test]
    fn thread_selection() {
        assert!(auto_threads() >= 1 && auto_threads() <= MAX_AUTO_THREADS);
        assert_eq!(effective_threads(3), 3);
        assert_eq!(effective_threads(0), auto_threads());
        assert_eq!(effective_threads(64), MAX_THREADS, "an explicit count is clamped");
    }

    #[test]
    fn errored_photos_never_join_a_burst() {
        let ts = chrono::NaiveDate::from_ymd_opt(2026, 9, 8).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let mut ok = empty_outcome(0, Path::new("/a.jpg"));
        ok.meta.timestamp = Some(ts);
        ok.meta.from_exif = true;
        let mut broken = empty_outcome(1, Path::new("/b.jpg"));
        broken.meta.timestamp = Some(ts);
        broken.meta.from_exif = true;
        broken.error = Some("decoding /b.jpg: truncated".into());
        let metas = burst_metas(&[ok, broken]);
        assert!(metas[0].timestamp.is_some());
        assert!(metas[1].timestamp.is_none(), "an unreadable file gets no time and forms its own group");
        assert_eq!(group_by_time(&metas, 2.0).len(), 2);
    }

    #[test]
    fn cleanup_keeps_preexisting_folders() {
        let tmp = tempfile::tempdir().unwrap();
        // Output folder created by the user, empty: must survive a cancelled run.
        let output = tmp.path().join("Race 3 sorted");
        std::fs::create_dir_all(&output).unwrap();
        let cache = thumbs_dir(&output, "20260908-120000-0001");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("x-t160.jpg"), b"x").unwrap();
        cleanup_untouched_output(&output, Some(&cache), true, false);
        assert!(!cache.exists());
        assert!(!output.join(MXSORTER_DIR).exists());
        assert!(output.exists(), "the user's folder stays");

        // Output folder created by the run, .mxsorter with another run's cache: only ours goes.
        let output = tmp.path().join("Gesorteerd");
        let other = thumbs_dir(&output, "20260907-120000-0000");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("y-t160.jpg"), b"y").unwrap();
        let cache = thumbs_dir(&output, "20260908-120000-0002");
        std::fs::create_dir_all(&cache).unwrap();
        cleanup_untouched_output(&output, Some(&cache), false, true);
        assert!(!cache.exists());
        assert!(other.join("y-t160.jpg").exists(), "another run's cache is untouched");
        assert!(output.exists());

        // Everything created by this run: all gone.
        let output = tmp.path().join("Fresh");
        let cache = thumbs_dir(&output, "20260908-120000-0003");
        std::fs::create_dir_all(&cache).unwrap();
        cleanup_untouched_output(&output, Some(&cache), false, false);
        assert!(!output.exists());
    }

    #[test]
    fn panic_messages() {
        let r = std::panic::catch_unwind(|| panic!("boom {}", 1));
        assert_eq!(panic_message(r.unwrap_err()), "boom 1");
        let r = std::panic::catch_unwind(|| panic!("static"));
        assert_eq!(panic_message(r.unwrap_err()), "static");
    }

    #[test]
    fn planned_operations() {
        let mut cfg = RunConfig::default();
        let mut a = PlateAnalysis::unknown();
        assert_eq!(plan_ops(&a, &cfg), vec![(None, Op::Move)]);
        a.status = PlateStatus::Multi;
        a.numbers = vec!["18".into(), "42".into()];
        assert_eq!(plan_ops(&a, &cfg), vec![(Some("18".into()), Op::Move), (Some("42".into()), Op::Copy)]);
        cfg.multi_rider = MultiRider::FirstOnly;
        assert_eq!(plan_ops(&a, &cfg), vec![(Some("18".into()), Op::Move)]);
        cfg.file_mode = FileMode::Copy;
        cfg.multi_rider = MultiRider::CopyToEach;
        assert_eq!(plan_ops(&a, &cfg), vec![(Some("18".into()), Op::Copy), (Some("42".into()), Op::Copy)]);
    }

    #[test]
    fn custom_run_id_is_used_and_validated() {
        let Some(models) = find_models_dir(&[]) else {
            eprintln!("models not found; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = RunConfig::default();
        cfg.source = dir.path().to_string_lossy().into_owned();
        let mut opts = RunOptions::from_config(&cfg, &models);
        opts.dry_run = true;
        opts.threads = 1;
        opts.run_id = Some("20260908-120000-beef".into());
        let cancel = Arc::new(AtomicBool::new(false));
        let r = run(&cfg, &opts, cancel.clone(), &|_| {}).unwrap();
        assert_eq!(r.run_id, "20260908-120000-beef");
        assert_eq!(r.total, 0);
        opts.run_id = Some("../evil".into());
        assert!(run(&cfg, &opts, cancel, &|_| {}).is_err());
    }

    #[test]
    fn models_lookup() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!models_ok(dir.path()));
        for f in [DEFAULT_DET_MODEL, DEFAULT_REC_MODEL, DEFAULT_REC_DICT] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        assert!(models_ok(dir.path()));
        let found = find_models_dir(&[dir.path().to_path_buf()]).unwrap();
        assert_eq!(found, std::fs::canonicalize(dir.path()).unwrap());
    }
}

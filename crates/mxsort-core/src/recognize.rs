//! Reading many photos at once: a pool of workers, each with its own reader.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use anyhow::{bail, Context, Result};

use crate::time::PhotoMeta;
use crate::cache::Cache;
use crate::manifest::file_identity;
use crate::ocr::{decode_photo, PlateReader, Pyramid, Reading, Spent, BIKE_MODEL, DET_MODEL, REC_MODEL};
use crate::plate::{analyze, PlateAnalysis, PlateOptions, PlateStatus, StartList};
use crate::score::{done_riders, keep_numbers_only, Rules};
use crate::system;
use crate::thumbs::{small_jpeg, THUMB_QUALITY, THUMB_SIDE};
use crate::types::ItemStatus;

/// Most photos read at the same time when the app may choose.
const MAX_AUTO_THREADS: usize = 6;
/// Upper bound for a number of threads that was asked for.
const MAX_THREADS: usize = 16;
/// What the computer keeps for itself and other programs, and what one worker needs for a
/// 24 megapixel photo.
const MEMORY_RESERVED: u64 = 2_500_000_000;
const MEMORY_PER_WORKER: u64 = 600_000_000;
/// A rider whose number is this certain is not looked at again.
const CERTAIN: f32 = 0.9;

/// Lock a mutex, also after another thread panicked with it.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Text of a panic.
pub(crate) fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// `true` when all three networks are in the folder.
pub fn models_ok(models_dir: &Path) -> bool {
    [BIKE_MODEL, DET_MODEL, REC_MODEL].iter().all(|f| models_dir.join(f).is_file())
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

/// Photos read at the same time: `asked`, or for 0 as many as the processor and the memory
/// can handle.
pub fn effective_threads(asked: usize) -> usize {
    if asked > 0 {
        return asked.min(MAX_THREADS);
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    auto_threads(cores, system::total_memory())
}

fn auto_threads(cores: usize, memory: Option<u64>) -> usize {
    let fit = memory.map_or(MAX_AUTO_THREADS, |m| (m.saturating_sub(MEMORY_RESERVED) / MEMORY_PER_WORKER) as usize);
    cores.saturating_sub(1).min(fit).clamp(1, MAX_AUTO_THREADS)
}

/// Everything known about one photo.
#[derive(Debug, Clone)]
pub struct PhotoOutcome {
    pub path: PathBuf,
    pub meta: PhotoMeta,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    /// The largest rider: left, top, right, bottom as shares of the photo.
    pub subject: Option<[f32; 4]>,
    pub analysis: PlateAnalysis,
    /// Only with [`RecognizeParams::keep_readings`].
    pub reading: Option<Reading>,
    /// Why the photo could not be read; its analysis is then `Unknown`.
    pub error: Option<String>,
    /// It had been read before (see [`Cache`]).
    pub reused: bool,
    /// Time its worker spent on it, and on what.
    pub ms: f64,
    pub spent: Spent,
}

impl PhotoOutcome {
    pub(crate) fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            meta: PhotoMeta { path: path.to_path_buf(), timestamp: None, from_exif: false },
            size: 0,
            width: 0,
            height: 0,
            subject: None,
            analysis: PlateAnalysis::unknown(),
            reading: None,
            error: None,
            reused: false,
            ms: 0.0,
            spent: Spent::default(),
        }
    }

    /// Decide what the reading means.
    fn judge(&mut self, r: &Reading, p: &RecognizeParams) {
        (self.width, self.height) = (r.width, r.height);
        self.subject = r.riders.first().map(|k| {
            let (w, h) = (r.width as f32, r.height as f32);
            [k.area[0] / w, k.area[1] / h, k.area[2] / w, k.area[3] / h]
        });
        self.analysis = analyze(r, p.plate, p.start_list);
    }

    pub fn status(&self) -> ItemStatus {
        match self.analysis.status {
            PlateStatus::Sorted => ItemStatus::Sorted,
            PlateStatus::Multi => ItemStatus::Multi,
            PlateStatus::Unknown => ItemStatus::Unknown,
        }
    }
}

#[derive(Clone, Copy)]
pub struct RecognizeParams<'a> {
    pub models_dir: &'a Path,
    /// 0 = automatic.
    pub threads: usize,
    pub plate: &'a PlateOptions,
    pub start_list: Option<&'a StartList>,
    /// Readings of an earlier run are used from here and new ones stored, with thumbnails.
    pub cache: Option<&'a Cache>,
    /// For measuring: keep everything that was read in the outcome ...
    pub keep_readings: bool,
    /// ... and look at every rider four times, also when its number is certain.
    pub thorough: bool,
}

impl RecognizeParams<'_> {
    fn rules(&self) -> Rules<'_> {
        Rules { letters: self.plate.allow_letters, list: self.start_list }
    }
}

/// Called by the workers for every photo that is done, with its picture unless the reading
/// was reused.
pub type OnPhoto<'a> = &'a (dyn Fn(&PhotoOutcome, Option<&Pyramid>) + Sync);

/// The reader of one worker. It is only loaded when the first photo really needs it.
struct Worker<'a> {
    p: RecognizeParams<'a>,
    reader: Option<PlateReader>,
}

impl Worker<'_> {
    /// Errors in a photo end up in its outcome; an error here ends the run.
    fn photo(&mut self, path: &Path, on_photo: OnPhoto) -> Result<PhotoOutcome> {
        let started = Instant::now();
        let mut o = PhotoOutcome::new(path);
        let (size, mtime) = file_identity(path).unwrap_or_default();
        o.size = size;
        if let Some((meta, reading)) = self.p.cache.and_then(|c| c.get(path, size, mtime)) {
            (o.meta, o.reused) = (meta, true);
            o.judge(&reading, &self.p);
            o.reading = self.p.keep_readings.then_some(reading);
            on_photo(&o, None);
            return Ok(o);
        }
        if self.reader.is_none() {
            self.reader = Some(PlateReader::new(self.p.models_dir, 1).context("loading the models")?);
        }
        let reader = self.reader.as_mut().expect("just loaded");
        // A damaged file may trip an assertion in the decoder or the networks: that photo
        // goes to the unknown folder, the run goes on.
        let read = catch_unwind(AssertUnwindSafe(|| read_photo(reader, path, &self.p, &mut o)));
        let picture = match read {
            Ok(Ok(picture)) => Some(picture),
            Ok(Err(e)) => {
                o.error = Some(format!("{e:#}"));
                None
            }
            Err(payload) => {
                o.error = Some(format!("internal error: {}", panic_message(payload)));
                self.reader = None; // its state is not to be trusted any more
                None
            }
        };
        if let Some(e) = &o.error {
            log::warn!("{}: {e}", path.display());
            (o.analysis, o.reading) = (PlateAnalysis::unknown(), None);
        } else if let (Some(cache), Some(reading)) = (self.p.cache, &mut o.reading) {
            if !self.p.keep_readings {
                keep_numbers_only(reading);
            }
            if let Err(e) = cache.put(path, size, mtime, &o.meta, reading) {
                log::warn!("{}: {e:#}", path.display());
            }
        }
        if !self.p.keep_readings {
            o.reading = None;
        }
        o.ms = started.elapsed().as_secs_f64() * 1e3;
        on_photo(&o, picture.as_ref());
        Ok(o)
    }
}

fn read_photo(reader: &mut PlateReader, path: &Path, p: &RecognizeParams, o: &mut PhotoOutcome) -> Result<Pyramid> {
    let started = Instant::now();
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    o.meta = PhotoMeta::from_bytes(path, &bytes);
    let picture = decode_photo(&bytes).with_context(|| format!("decoding {}", path.display()))?;
    drop(bytes);
    let open = started.elapsed().as_secs_f64() * 1e3;
    let rules = p.rules();
    let enough = p.plate.threshold.max(CERTAIN);
    let reading = reader.read(&picture, &|r, looks| if p.thorough { Vec::new() } else { done_riders(r, &rules, enough, looks) })?;
    o.spent = Spent { open, ..reader.spent };
    o.judge(&reading, p);
    o.reading = Some(reading);
    if let Some(cache) = p.cache {
        let _ = std::fs::write(cache.thumb(path), small_jpeg(&picture, THUMB_SIDE, THUMB_QUALITY)?);
    }
    Ok(picture)
}

/// Read all photos. Gives one outcome per path, in the same order; `None` for the photos
/// that were not reached because `cancel` was set.
pub fn recognize_photos(paths: &[PathBuf], params: &RecognizeParams, cancel: &AtomicBool, on_photo: OnPhoto) -> Result<Vec<Option<PhotoOutcome>>> {
    if !models_ok(params.models_dir) {
        bail!("OCR models not found in {}", params.models_dir.display());
    }
    let n = paths.len();
    let threads = effective_threads(params.threads).min(n.max(1));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<PhotoOutcome>>> = Mutex::new(vec![None; n]);
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    let fail = |e: anyhow::Error| {
        lock(&failure).get_or_insert(e);
        stop.store(true, Ordering::SeqCst);
    };

    let work = || {
        system::background_thread();
        let mut worker = Worker { p: *params, reader: None };
        while !cancel.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= n {
                break;
            }
            match catch_unwind(AssertUnwindSafe(|| worker.photo(&paths[i], on_photo))) {
                Ok(Ok(outcome)) => lock(&results)[i] = Some(outcome),
                Ok(Err(e)) => return fail(e),
                Err(payload) => return fail(anyhow::anyhow!("internal error in a worker: {}", panic_message(payload))),
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(work);
        }
    });

    match failure.into_inner().unwrap_or_else(PoisonError::into_inner) {
        Some(e) => Err(e),
        None => Ok(results.into_inner().unwrap_or_else(PoisonError::into_inner)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_follow_the_processor_and_the_memory() {
        const GB: u64 = 1_000_000_000;
        assert_eq!(auto_threads(4, Some(8 * GB)), 3);
        assert_eq!(auto_threads(8, Some(4 * GB)), 2, "a small memory holds few photos");
        assert_eq!(auto_threads(2, Some(2 * GB)), 1);
        assert_eq!(auto_threads(16, Some(64 * GB)), MAX_AUTO_THREADS);
        assert_eq!(auto_threads(4, None), 3);
        assert_eq!(effective_threads(3), 3);
        assert_eq!(effective_threads(64), MAX_THREADS, "bounded");
    }

    #[test]
    fn panic_messages() {
        assert_eq!(panic_message(catch_unwind(|| panic!("boom {}", 1)).unwrap_err()), "boom 1");
        assert_eq!(panic_message(catch_unwind(|| panic!("static")).unwrap_err()), "static");
    }

    #[test]
    fn models_lookup() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!models_ok(dir.path()));
        for f in [BIKE_MODEL, DET_MODEL, REC_MODEL] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        assert!(models_ok(dir.path()));
        let found = find_models_dir(&[dir.path().to_path_buf()]).unwrap();
        assert_eq!(found, std::fs::canonicalize(dir.path()).unwrap());
    }
}

//! `mxsort` — the MX Sorter pipeline from the command line (testing, benchmarks, power users).

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use mxsort_core::plate::{PlateOptions, StartList};
use mxsort_core::run::{self, PhotoOutcome, RecognizeParams, RunOptions};
use mxsort_core::types::{FileMode, MultiRider, Phase, Progress, RunConfig, Settings};
use mxsort_core::{fileops, manifest, review, scan};
use serde::{Deserialize, Serialize};

#[derive(Parser)]
#[command(name = "mxsort", version, about = "MX Sorter: sort motocross photos into folders per number plate, offline")]
struct Cli {
    /// Models folder (default: $MXSORT_MODELS, <exe dir>/models, ./models)
    #[arg(long, global = true)]
    models: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Count the photos in a folder
    Scan {
        dir: PathBuf,
        /// Include subfolders
        #[arg(long)]
        recursive: bool,
        /// Planned output folder (excluded from the scan); default <dir>/Gesorteerd
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Sort the photos of a folder
    Run {
        source: PathBuf,
        /// Output folder (default: <source>/Gesorteerd)
        #[arg(long)]
        output: Option<PathBuf>,
        /// Copy instead of move
        #[arg(long)]
        copy: bool,
        /// Start list, e.g. "18 42 7"
        #[arg(long)]
        start_list: Option<String>,
        /// 0..=100, higher = more careful (default 60)
        #[arg(long)]
        strictness: Option<u8>,
        /// Disable burst grouping
        #[arg(long)]
        no_burst: bool,
        /// Seconds between frames of one burst (default 2.0)
        #[arg(long)]
        burst_gap: Option<f64>,
        /// Worker threads (0 = auto)
        #[arg(long)]
        threads: Option<usize>,
        /// Short side of the image for detection, pixels (default 960)
        #[arg(long)]
        limit_side: Option<u32>,
        /// Do not retry unknown photos at the larger escalate side
        #[arg(long)]
        no_escalate: bool,
        /// Short side of the second pass over unknown photos (default 1600)
        #[arg(long)]
        escalate_side: Option<u32>,
        /// Accept numbers with a trailing letter (18A)
        #[arg(long)]
        allow_letters: bool,
        /// Multi-rider photos: only the first number (default: copy to each)
        #[arg(long)]
        first_only: bool,
        /// Include subfolders of the source
        #[arg(long)]
        recursive: bool,
        /// Name of the unknown folder (default "Onbekend")
        #[arg(long)]
        unknown_folder: Option<String>,
        /// Analyse only; move nothing, write no manifest
        #[arg(long)]
        dry_run: bool,
        /// Print the RunResult as JSON on stdout
        #[arg(long)]
        json: bool,
    },
    /// Undo a run (files go back to where they came from)
    Undo { output: PathBuf, run_id: String },
    /// List the runs recorded in <output>/.mxsorter
    Runs {
        output: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// List the unknown photos of a run
    Unknowns {
        output: PathBuf,
        run_id: String,
        /// Full UnknownItem JSON (including thumbnails)
        #[arg(long)]
        json: bool,
    },
    /// Give an unknown photo a number ("-" = leave it in the unknown folder)
    Assign { output: PathBuf, run_id: String, file: PathBuf, number: String },
    /// Show OCR hits, candidates and the decision for images (debugging)
    Analyze {
        images: Vec<PathBuf>,
        #[arg(long)]
        start_list: Option<String>,
        #[arg(long)]
        strictness: Option<u8>,
        #[arg(long)]
        limit_side: Option<u32>,
        #[arg(long)]
        no_escalate: bool,
        #[arg(long)]
        escalate_side: Option<u32>,
        #[arg(long)]
        allow_letters: bool,
        /// Worker threads (default 1)
        #[arg(long)]
        threads: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    /// Measure accuracy against a labels file (no burst grouping, nothing is moved)
    Eval {
        /// labels.json: [{file, numbers[], uncertain_numbers[], plate_readable, multi_rider}]
        #[arg(long)]
        labels: PathBuf,
        /// Folder with the labelled photos
        #[arg(long)]
        raw: PathBuf,
        /// "auto" = every truth number in the labels, or an explicit list "18 42"
        #[arg(long)]
        start_list: Option<String>,
        #[arg(long)]
        strictness: Option<u8>,
        #[arg(long)]
        limit_side: Option<u32>,
        #[arg(long)]
        threads: Option<usize>,
        #[arg(long)]
        no_escalate: bool,
        #[arg(long)]
        escalate_side: Option<u32>,
        #[arg(long)]
        allow_letters: bool,
        /// Also list the UNKNOWN cases
        #[arg(long)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
}

/// Minimal logger: warnings and errors from the core go to stderr.
struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{}: {}", r.level().to_string().to_lowercase(), r.args());
        }
    }
    fn flush(&self) {}
}

static LOGGER: StderrLogger = StderrLogger;

fn models_dir(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(m) = explicit {
        if !run::models_ok(&m) {
            bail!("no OCR models in {}", m.display());
        }
        return Ok(m);
    }
    run::find_models_dir(&[]).context(
        "OCR models not found: pass --models DIR or set MXSORT_MODELS (needs ch_PP-OCRv4_det_infer.onnx, en_PP-OCRv4_rec_infer.onnx, en_dict.txt)",
    )
}

fn main() -> Result<()> {
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Scan { dir, recursive, output } => {
            let r = scan::scan_folder(&dir, recursive, output.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        Cmd::Run {
            source,
            output,
            copy,
            start_list,
            strictness,
            no_burst,
            burst_gap,
            threads,
            limit_side,
            no_escalate,
            escalate_side,
            allow_letters,
            first_only,
            recursive,
            unknown_folder,
            dry_run,
            json,
        } => {
            let models = models_dir(cli.models)?;
            let source = std::path::absolute(&source)?;
            let output = match output {
                Some(o) => std::path::absolute(o)?,
                None => source.join(scan::DEFAULT_OUTPUT_SUBFOLDER),
            };
            let defaults = Settings::default();
            let mut config = RunConfig::from_settings(&defaults, source.to_string_lossy(), output.to_string_lossy());
            config.file_mode = if copy { FileMode::Copy } else { FileMode::Move };
            config.start_list = start_list.map(|s| StartList::parse(&s).members().to_vec()).unwrap_or_default();
            config.strictness = strictness.unwrap_or(defaults.strictness);
            config.burst_grouping = !no_burst;
            config.burst_gap_secs = burst_gap.unwrap_or(defaults.burst_gap_secs);
            config.allow_letters = allow_letters;
            config.multi_rider = if first_only { MultiRider::FirstOnly } else { MultiRider::CopyToEach };
            config.threads = threads.unwrap_or(0);
            config.limit_side = limit_side.unwrap_or(defaults.limit_side);
            config.escalate = !no_escalate;
            config.escalate_side = escalate_side.unwrap_or(defaults.escalate_side);
            config.include_subfolders = recursive;
            if let Some(u) = unknown_folder {
                config.unknown_folder_name = u;
            }
            let opts = RunOptions { dry_run, ..RunOptions::from_config(&config, models) };
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let c = cancel.clone();
                let _ = ctrlc_handler(move || c.store(true, Ordering::SeqCst));
            }
            let printer = ProgressPrinter::default();
            let result = run::run(&config, &opts, cancel, &|p| printer.print(p))?;
            eprintln!();
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!(
                    "{}: {} photos in {:.1} s: {} sorted, {} multi-rider, {} unknown{}{}",
                    if result.cancelled { "CANCELLED" } else { "done" },
                    result.total,
                    result.duration_secs,
                    result.sorted,
                    result.multi,
                    result.unknown,
                    if result.failed_count > 0 { format!(", {} FAILED (left in place)", result.failed_count) } else { String::new() },
                    if dry_run { " (dry run, nothing moved)" } else { "" }
                );
                for n in &result.per_number {
                    println!("  {:>6}  {}", n.number, n.count);
                }
                for f in &result.failed {
                    println!("  FAILED  {}: {}", f.file, f.message);
                }
                if !result.manifest_path.is_empty() {
                    println!("run id {}  manifest {}", result.run_id, result.manifest_path);
                }
            }
            if result.failed_count > 0 {
                std::process::exit(2);
            }
        }
        Cmd::Undo { output, run_id } => {
            let mut m = manifest::Manifest::load(&output, &run_id)?;
            let r = fileops::undo(&mut m)?;
            println!("{}", serde_json::to_string_pretty(&r)?);
            if !r.failed.is_empty() {
                eprintln!("{} entr{} could not be undone (nothing was lost); the run stays undoable", r.failed.len(), if r.failed.len() == 1 { "y" } else { "ies" });
                std::process::exit(2);
            }
        }
        Cmd::Runs { output, json } => {
            let runs = manifest::list_runs(&output);
            if json {
                println!("{}", serde_json::to_string_pretty(&runs)?);
            } else {
                for r in runs {
                    let state = if r.undone {
                        "  (undone)"
                    } else if r.crashed {
                        "  (INTERRUPTED: not finished; undo uses the journal)"
                    } else if r.cancelled {
                        "  (cancelled)"
                    } else {
                        ""
                    };
                    println!(
                        "{}  {}  total {} sorted {} unknown {}{}{}",
                        r.run_id,
                        r.started_at,
                        r.total,
                        r.sorted,
                        r.unknown,
                        if r.failed > 0 { format!(" failed {}", r.failed) } else { String::new() },
                        state
                    );
                }
            }
        }
        Cmd::Unknowns { output, run_id, json } => {
            let items = review::list_unknowns(&output, &run_id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                for it in &items {
                    let cands: Vec<String> = it.candidates.iter().map(|c| format!("{} ({:.2})", c.number, c.score)).collect();
                    let burst: Vec<String> = it
                        .burst
                        .iter()
                        .filter(|b| b.offset != 0)
                        .map(|b| format!("{:+}:{}", b.offset, b.number.as_deref().unwrap_or("?")))
                        .collect();
                    println!(
                        "{}  {}  candidates [{}]  burst [{}]  thumb {}",
                        it.name,
                        it.timestamp.as_deref().unwrap_or("-"),
                        cands.join(", "),
                        burst.join(" "),
                        if it.thumb.is_some() { "yes" } else { "no" }
                    );
                }
                println!("{} unknown photo(s)", items.len());
            }
        }
        Cmd::Assign { output, run_id, file, number } => {
            let n = if number == "-" || number.eq_ignore_ascii_case("none") { None } else { Some(number.as_str()) };
            let r = review::assign_photo(&output, &run_id, &file, n)?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        Cmd::Analyze { images, start_list, strictness, limit_side, no_escalate, escalate_side, allow_letters, threads, json } => {
            let models = models_dir(cli.models)?;
            if images.is_empty() {
                bail!("no images given");
            }
            let defaults = Settings::default();
            let list = start_list.map(|s| StartList::parse(&s));
            let params = RecognizeParams {
                models_dir: &models,
                threads: threads.unwrap_or(1),
                limit_side: limit_side.unwrap_or(defaults.limit_side),
                escalate: !no_escalate,
                escalate_side: escalate_side.unwrap_or(defaults.escalate_side),
                plate: PlateOptions::for_strictness(strictness.unwrap_or(60), allow_letters),
                start_list: list.as_ref(),
                thumb_cache: None,
                thumbs: false,
                keep_hits: true,
            };
            let outcomes = run::recognize_photos(&images, &params, &AtomicBool::new(false), &|_| {})?;
            let outcomes: Vec<PhotoOutcome> = outcomes.into_iter().flatten().collect();
            if json {
                let v: Vec<serde_json::Value> = outcomes.iter().map(analysis_json).collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for o in &outcomes {
                    print_analysis(o, &params.plate);
                }
            }
        }
        Cmd::Eval { labels, raw, start_list, strictness, limit_side, threads, no_escalate, escalate_side, allow_letters, verbose, json } => {
            let models = models_dir(cli.models)?;
            let defaults = Settings::default();
            eval(EvalArgs {
                models,
                labels,
                raw,
                start_list,
                strictness: strictness.unwrap_or(defaults.strictness),
                limit_side: limit_side.unwrap_or(defaults.limit_side),
                threads: threads.unwrap_or(0),
                escalate: !no_escalate,
                escalate_side: escalate_side.unwrap_or(defaults.escalate_side),
                allow_letters,
                verbose,
                json,
            })?;
        }
    }
    Ok(())
}

/// Ctrl-C -> cancel flag (best-effort, no extra dependency: SIGINT handler on Unix).
#[cfg(unix)]
fn ctrlc_handler(f: impl Fn() + Send + Sync + 'static) -> Result<()> {
    static HANDLER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);
    extern "C" fn on_sigint(_: i32) {
        if let Ok(h) = HANDLER.try_lock() {
            if let Some(f) = h.as_ref() {
                f();
            }
        }
    }
    *HANDLER.lock().unwrap() = Some(Box::new(f));
    // SAFETY: installing a signal handler that only touches a mutex-guarded box via try_lock.
    unsafe {
        extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        signal(2, on_sigint);
    }
    Ok(())
}

/// Windows: `SetConsoleCtrlHandler`, so Ctrl-C / closing the console stops the run
/// after the current file instead of killing the process mid-move.
#[cfg(windows)]
fn ctrlc_handler(f: impl Fn() + Send + Sync + 'static) -> Result<()> {
    static HANDLER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);
    extern "system" fn on_ctrl(_ctrl_type: u32) -> i32 {
        if let Ok(h) = HANDLER.try_lock() {
            if let Some(f) = h.as_ref() {
                f();
                return 1; // handled: the process keeps running until the run stops
            }
        }
        0
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    *HANDLER.lock().unwrap() = Some(Box::new(f));
    // SAFETY: registers a handler that only touches a mutex-guarded box via try_lock.
    let ok = unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
    if ok == 0 {
        bail!("SetConsoleCtrlHandler failed");
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn ctrlc_handler(_f: impl Fn() + Send + Sync + 'static) -> Result<()> {
    Ok(())
}

#[derive(Default)]
struct ProgressPrinter {
    last_phase: Mutex<Option<Phase>>,
}

impl ProgressPrinter {
    fn print(&self, p: &Progress) {
        let mut last = self.last_phase.lock().unwrap();
        let mut err = std::io::stderr().lock();
        if *last != Some(p.phase) {
            if last.is_some() {
                let _ = writeln!(err);
            }
            *last = Some(p.phase);
        }
        let phase = serde_json::to_value(p.phase).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let eta = p.eta_secs.map(|e| format!("eta {:>4.0}s", e)).unwrap_or_default();
        let file = p.current_file.as_deref().and_then(|f| Path::new(f).file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = write!(
            err,
            "\r{:<11} {:>5}/{:<5} {:>5.1}/s {:<9} sorted {} multi {} unknown {}  {:<40}",
            phase, p.done, p.total, p.per_sec, eta, p.counts.sorted, p.counts.multi, p.counts.unknown, file
        );
        let _ = err.flush();
    }
}

fn analysis_json(o: &PhotoOutcome) -> serde_json::Value {
    serde_json::json!({
        "file": o.path.to_string_lossy(),
        "width": o.width,
        "height": o.height,
        "ms": o.ms,
        "escalated": o.escalated,
        "error": o.error,
        "hits": o.hits,
        "candidates": o.analysis.candidates,
        "numbers": o.analysis.numbers,
        "status": o.analysis.status,
        "confidence": o.analysis.confidence,
    })
}

fn print_analysis(o: &PhotoOutcome, opts: &PlateOptions) {
    println!("{}  {}x{}  {:.0} ms{}", o.path.display(), o.width, o.height, o.ms, if o.escalated { "  (escalated)" } else { "" });
    if let Some(e) = &o.error {
        println!("  ERROR: {e}");
    }
    for h in &o.hits {
        let height = ((h.quad[3][1] - h.quad[0][1]).abs() + (h.quad[2][1] - h.quad[1][1]).abs()) / 2.0;
        println!("  hit  {:<24} conf {:.2}  det {:.2}  at ({:.0},{:.0}) h={:.0}px", format!("{:?}", h.text), h.conf, h.det_score, h.quad[0][0], h.quad[0][1], height);
    }
    for c in &o.analysis.candidates {
        println!("  cand {:<6} score {:.3}  from {:?} (conf {:.2}, {} box(es))", c.number, c.score, c.source_text, c.conf, c.hits.len());
    }
    let status = serde_json::to_value(o.analysis.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    println!(
        "  => {} {:?} confidence {:.2}  (threshold {:.2}, multi {:.2})",
        status.to_uppercase(),
        o.analysis.numbers,
        o.analysis.confidence,
        opts.threshold,
        opts.multi_threshold
    );
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Label {
    file: String,
    numbers: Vec<String>,
    uncertain_numbers: Vec<String>,
    plate_readable: String,
    multi_rider: bool,
}

struct EvalArgs {
    models: PathBuf,
    labels: PathBuf,
    raw: PathBuf,
    start_list: Option<String>,
    strictness: u8,
    limit_side: u32,
    threads: usize,
    escalate: bool,
    escalate_side: u32,
    allow_letters: bool,
    verbose: bool,
    json: bool,
}

#[derive(Debug, Serialize)]
struct EvalCase {
    file: String,
    predicted: Vec<String>,
    truth: Vec<String>,
    uncertain: Vec<String>,
    plate_readable: String,
    verdict: &'static str,
    top_score: f32,
    ms: f64,
}

#[derive(Debug, Serialize)]
struct EvalReport {
    photos: usize,
    with_numbers: usize,
    negatives: usize,
    correct: usize,
    wrong: usize,
    unknown: usize,
    correct_pct: f64,
    wrong_pct: f64,
    unknown_pct: f64,
    negatives_correct: usize,
    negatives_wrong: usize,
    /// Photos without a confident truth number where every predicted number is one of the
    /// labeller's *uncertain* numbers: probably right, not provably so; counted as neither.
    negatives_unsure: usize,
    /// Same for photos with a confident number: everything predicted is an uncertain
    /// number of that photo and none of its confident numbers.
    positives_unsure: usize,
    /// Over all photos (negatives count as correct when nothing is predicted); the four
    /// percentages add up to 100.
    all_correct_pct: f64,
    all_wrong_pct: f64,
    all_unknown_pct: f64,
    all_unsure_pct: f64,
    mean_ms_per_photo: f64,
    wall_secs: f64,
    photos_per_sec: f64,
    threads: usize,
    strictness: u8,
    threshold: f32,
    limit_side: u32,
    escalate: bool,
    escalate_side: u32,
    escalated: usize,
    /// `(plate_readable, correct, wrong, unknown, unsure)`.
    by_readability: Vec<(String, usize, usize, usize, usize)>,
    wrong_cases: Vec<EvalCase>,
    unknown_cases: Vec<EvalCase>,
    unsure_cases: Vec<EvalCase>,
}

fn normalize_set(numbers: &[String]) -> Vec<String> {
    StartList::from_numbers(numbers).members().to_vec()
}

fn eval(a: EvalArgs) -> Result<()> {
    let text = std::fs::read_to_string(&a.labels).with_context(|| format!("reading {}", a.labels.display()))?;
    let labels: Vec<Label> = serde_json::from_str(&text).context("parsing the labels file")?;
    let mut paths = Vec::new();
    let mut kept: Vec<&Label> = Vec::new();
    let mut missing = 0;
    for l in &labels {
        let p = a.raw.join(&l.file);
        if p.is_file() {
            paths.push(p);
            kept.push(l);
        } else {
            missing += 1;
        }
    }
    if missing > 0 {
        eprintln!("{missing} labelled file(s) not found in {}", a.raw.display());
    }
    if paths.is_empty() {
        bail!("no labelled photos found");
    }
    let list: Option<StartList> = match a.start_list.as_deref() {
        None => None,
        Some("auto") => {
            let mut all: Vec<String> = Vec::new();
            for l in &kept {
                all.extend(l.numbers.iter().cloned());
                all.extend(l.uncertain_numbers.iter().cloned());
            }
            Some(StartList::from_numbers(&all))
        }
        Some(s) => Some(StartList::parse(s)),
    };
    let plate = PlateOptions::for_strictness(a.strictness, a.allow_letters);
    let params = RecognizeParams {
        models_dir: &a.models,
        threads: a.threads,
        limit_side: a.limit_side,
        escalate: a.escalate,
        escalate_side: a.escalate_side,
        plate: plate.clone(),
        start_list: list.as_ref(),
        thumb_cache: None,
        thumbs: false,
        keep_hits: false,
    };
    let threads = run::effective_threads(a.threads);
    eprintln!(
        "evaluating {} photos: {} threads, strictness {} (threshold {:.2}), short side {}, escalate {} (to {}), start list {}",
        paths.len(),
        threads,
        a.strictness,
        plate.threshold,
        a.limit_side,
        a.escalate,
        a.escalate_side,
        list.as_ref().map(|l| format!("{} numbers", l.len())).unwrap_or_else(|| "none".into())
    );
    let t0 = Instant::now();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let outcomes = run::recognize_photos(&paths, &params, &AtomicBool::new(false), &|_| {
        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
        if d.is_multiple_of(10) {
            eprint!("\r{d}/{} ", paths.len());
        }
    })?;
    eprintln!("\r{}/{} ", paths.len(), paths.len());
    let wall = t0.elapsed().as_secs_f64();

    let mut report = EvalReport {
        photos: paths.len(),
        with_numbers: 0,
        negatives: 0,
        correct: 0,
        wrong: 0,
        unknown: 0,
        correct_pct: 0.0,
        wrong_pct: 0.0,
        unknown_pct: 0.0,
        negatives_correct: 0,
        negatives_wrong: 0,
        negatives_unsure: 0,
        positives_unsure: 0,
        all_correct_pct: 0.0,
        all_wrong_pct: 0.0,
        all_unknown_pct: 0.0,
        all_unsure_pct: 0.0,
        mean_ms_per_photo: 0.0,
        wall_secs: wall,
        photos_per_sec: paths.len() as f64 / wall.max(1e-9),
        threads,
        strictness: a.strictness,
        threshold: plate.threshold,
        limit_side: a.limit_side,
        escalate: a.escalate,
        escalate_side: a.escalate_side,
        escalated: 0,
        by_readability: Vec::new(),
        wrong_cases: Vec::new(),
        unknown_cases: Vec::new(),
        unsure_cases: Vec::new(),
    };
    // Without letters the pipeline can at best read "93" for a rider labelled "93B": the
    // letter is dropped from the truth so that read counts as correct.
    let strip_letters = |numbers: &[String]| -> Vec<String> {
        let mut v: Vec<String> = numbers.iter().map(|n| if a.allow_letters { n.clone() } else { n.trim_end_matches(|c: char| c.is_ascii_alphabetic()).to_string() }).collect();
        v.sort();
        v.dedup();
        v
    };
    let mut ms_sum = 0.0;
    let mut readability: std::collections::BTreeMap<String, (usize, usize, usize, usize)> = Default::default();
    for (l, o) in kept.iter().zip(outcomes.iter()) {
        let Some(o) = o else { continue };
        ms_sum += o.ms;
        if o.escalated {
            report.escalated += 1;
        }
        let truth = strip_letters(&normalize_set(&l.numbers));
        let uncertain = strip_letters(&normalize_set(&l.uncertain_numbers));
        let allowed: BTreeSet<&String> = truth.iter().chain(uncertain.iter()).collect();
        let predicted = o.analysis.numbers.clone();
        let verdict: &'static str = if truth.is_empty() {
            report.negatives += 1;
            if predicted.is_empty() {
                report.negatives_correct += 1;
                "correct"
            } else if !uncertain.is_empty() && predicted.iter().all(|p| allowed.contains(p)) {
                report.negatives_unsure += 1;
                "unsure"
            } else {
                report.negatives_wrong += 1;
                "wrong"
            }
        } else {
            report.with_numbers += 1;
            if predicted.is_empty() {
                report.unknown += 1;
                "unknown"
            } else if predicted.iter().all(|p| allowed.contains(p)) && predicted.iter().any(|p| truth.contains(p)) {
                report.correct += 1;
                "correct"
            } else if predicted.iter().all(|p| allowed.contains(p)) {
                // Only the labeller's uncertain numbers: probably right, not provably.
                report.positives_unsure += 1;
                "unsure"
            } else {
                report.wrong += 1;
                "wrong"
            }
        };
        let key = if truth.is_empty() { "none".to_string() } else if l.plate_readable.is_empty() { "unspecified".to_string() } else { l.plate_readable.clone() };
        let r = readability.entry(key).or_default();
        match verdict {
            "correct" => r.0 += 1,
            "wrong" => r.1 += 1,
            "unsure" => r.3 += 1,
            _ => r.2 += 1,
        }
        let case = EvalCase {
            file: l.file.clone(),
            predicted,
            truth,
            uncertain,
            plate_readable: l.plate_readable.clone(),
            verdict,
            top_score: o.analysis.top_score(),
            ms: o.ms,
        };
        match verdict {
            "wrong" => report.wrong_cases.push(case),
            "unknown" => report.unknown_cases.push(case),
            "unsure" => report.unsure_cases.push(case),
            _ => {}
        }
    }
    report.mean_ms_per_photo = ms_sum / paths.len() as f64;
    let n = report.with_numbers.max(1) as f64;
    report.correct_pct = 100.0 * report.correct as f64 / n;
    report.wrong_pct = 100.0 * report.wrong as f64 / n;
    report.unknown_pct = 100.0 * report.unknown as f64 / n;
    let all = (report.with_numbers + report.negatives).max(1) as f64;
    report.all_correct_pct = 100.0 * (report.correct + report.negatives_correct) as f64 / all;
    report.all_wrong_pct = 100.0 * (report.wrong + report.negatives_wrong) as f64 / all;
    report.all_unknown_pct = 100.0 * report.unknown as f64 / all;
    report.all_unsure_pct = 100.0 * (report.positives_unsure + report.negatives_unsure) as f64 / all;
    report.by_readability = readability.into_iter().map(|(k, (c, w, u, s))| (k, c, w, u, s)).collect();

    if a.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "photos with a number: {}  correct {} ({:.1}%)  wrong {} ({:.1}%)  unknown {} ({:.1}%)",
        report.with_numbers, report.correct, report.correct_pct, report.wrong, report.wrong_pct, report.unknown, report.unknown_pct
    );
    println!(
        "photos without a number: {}  correct (left unknown) {}  wrong (sorted anyway) {}  unsure (sorted under an uncertain number) {}",
        report.negatives, report.negatives_correct, report.negatives_wrong, report.negatives_unsure
    );
    println!(
        "all {} photos: correct {:.1}%  wrong {:.2}%  unknown {:.1}%  unsure {:.1}% ({} with a number sorted under one of its uncertain numbers only)",
        report.photos, report.all_correct_pct, report.all_wrong_pct, report.all_unknown_pct, report.all_unsure_pct, report.positives_unsure
    );
    println!("by plate_readable (correct/wrong/unknown/unsure):");
    for (k, c, w, u, s) in &report.by_readability {
        println!("  {k:<12} {c:>4} {w:>4} {u:>4} {s:>4}");
    }
    println!(
        "timing: mean {:.0} ms/photo per thread, {:.2} photos/s wall on {} thread(s), {:.1} s total, {} escalated",
        report.mean_ms_per_photo, report.photos_per_sec, report.threads, report.wall_secs, report.escalated
    );
    if !report.wrong_cases.is_empty() {
        println!("WRONG:");
        for c in &report.wrong_cases {
            println!("  {}  predicted {:?}  truth {:?} uncertain {:?} ({})", c.file, c.predicted, c.truth, c.uncertain, c.plate_readable);
        }
    }
    if a.verbose && !report.unknown_cases.is_empty() {
        println!("UNKNOWN:");
        for c in &report.unknown_cases {
            println!("  {}  truth {:?} ({}) top score {:.2}", c.file, c.truth, c.plate_readable, c.top_score);
        }
    }
    Ok(())
}

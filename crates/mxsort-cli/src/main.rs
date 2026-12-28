//! `mxsort`: MX Sorter from the command line, for testing, measuring and power users.

mod measure;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use mxsort_core::manifest::{self, Manifest};
use mxsort_core::plate::StartList;
use mxsort_core::race::Race;
use mxsort_core::recognize::{find_models_dir, models_ok};
use mxsort_core::run::{self, RunOptions};
use mxsort_core::types::{FileMode, MultiRider, Phase, Progress, RunConfig, Settings};
use mxsort_core::{fileops, scan};

#[derive(Parser)]
#[command(name = "mxsort", version, about = "MX Sorter: sort motocross photos into a folder per race number, offline")]
struct Cli {
    /// Models folder (default: $MXSORT_MODELS, <exe dir>/models, ./models)
    #[arg(long, global = true)]
    models: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

/// How photos are read and decided on.
#[derive(Args, Clone)]
struct ReadArgs {
    /// Start list, e.g. "18 42 7" (eval: "auto" = every number in the labels)
    #[arg(long)]
    start_list: Option<String>,
    /// 0..=100, higher = more careful
    #[arg(long, default_value_t = Settings::default().strictness)]
    strictness: u8,
    /// Accept numbers with a letter after it (18A)
    #[arg(long)]
    allow_letters: bool,
    /// Photos read at the same time (0 = automatic)
    #[arg(long, default_value_t = 0)]
    threads: usize,
}

#[derive(Subcommand)]
enum Cmd {
    /// Count the photos in a folder
    Scan {
        dir: PathBuf,
        /// Include subfolders
        #[arg(long)]
        recursive: bool,
        /// Planned output folder (not counted); default <dir>/Gesorteerd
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
        #[command(flatten)]
        read: ReadArgs,
        /// Do not let frames of one burst help each other
        #[arg(long)]
        no_burst: bool,
        /// A photo with several riders only goes to the first (default: to each)
        #[arg(long)]
        first_only: bool,
        /// Include subfolders of the source
        #[arg(long)]
        recursive: bool,
        /// Name of the folder for unknown photos
        #[arg(long, default_value_t = Settings::default().unknown_folder_name)]
        unknown_folder: String,
        /// Keep what was read here, so a stopped run can go on
        #[arg(long)]
        cache: Option<PathBuf>,
        /// Go on with this unfinished run
        #[arg(long)]
        run_id: Option<String>,
        /// Decide only; move nothing
        #[arg(long)]
        dry_run: bool,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Undo a run (the photos go back to where they came from)
    Undo { output: PathBuf, run_id: String },
    /// List the runs in <output>/.mxsorter
    Runs {
        output: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// List the photos of a run and where they are
    Photos {
        output: PathBuf,
        run_id: String,
        /// Only those in the unknown folder that nobody has looked at
        #[arg(long)]
        open: bool,
        #[arg(long)]
        json: bool,
    },
    /// Put a photo of a run in the folders of these numbers (none = the unknown folder)
    Assign { output: PathBuf, run_id: String, photo_id: String, numbers: Vec<String> },
    /// Show everything that is read in photos, and the decision
    Analyze {
        photos: Vec<PathBuf>,
        #[command(flatten)]
        read: ReadArgs,
        #[arg(long)]
        json: bool,
    },
    /// Measure how many labelled photos are sorted right
    Eval {
        /// labels.json: [{file, numbers[], uncertain_numbers[]}]
        #[arg(long)]
        labels: PathBuf,
        /// Folder with the labelled photos
        #[arg(long)]
        raw: PathBuf,
        #[command(flatten)]
        read: ReadArgs,
        /// List the unknown photos too
        #[arg(long)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    /// Write what the plate check sees around boxes in photos (used by bench/plate_check.py)
    Look {
        /// boxes.json: [{file, quad}]
        boxes: PathBuf,
        #[arg(long)]
        raw: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Write what the number score is made of for labelled photos (input of bench/fit_score.py)
    Features {
        #[arg(long)]
        labels: PathBuf,
        #[arg(long)]
        raw: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        threads: usize,
        /// Everything that was read: kept in this file, and taken from it when it exists. Saves
        /// minutes when only the clues in score.rs changed
        #[arg(long)]
        readings: Option<PathBuf>,
    },
}

/// Warnings and errors from the core go to stderr.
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

fn models_dir(explicit: Option<PathBuf>) -> Result<PathBuf> {
    match explicit {
        Some(m) if models_ok(&m) => Ok(m),
        Some(m) => bail!("the models are not in {}", m.display()),
        None => find_models_dir(&[]).context("models not found: pass --models DIR or set MXSORT_MODELS (see models/MODELS.md)"),
    }
}

fn print_json(v: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn main() -> Result<()> {
    let _ = log::set_logger(&StderrLogger).map(|()| log::set_max_level(log::LevelFilter::Warn));
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Scan { dir, recursive, output } => print_json(&scan::scan_folder(&dir, recursive, output.as_deref())?.0)?,
        Cmd::Run { source, output, copy, read, no_burst, first_only, recursive, unknown_folder, cache, run_id, dry_run, json } => {
            let source = std::path::absolute(&source)?;
            let output = match output {
                Some(o) => std::path::absolute(o)?,
                None => source.join(scan::DEFAULT_OUTPUT_SUBFOLDER),
            };
            let config = RunConfig {
                source: source.to_string_lossy().into_owned(),
                output: output.to_string_lossy().into_owned(),
                file_mode: if copy { FileMode::Copy } else { FileMode::Move },
                start_list: read.start_list.map(|s| StartList::parse(&s).members().to_vec()).unwrap_or_default(),
                strictness: read.strictness,
                burst_grouping: !no_burst,
                allow_letters: read.allow_letters,
                multi_rider: if first_only { MultiRider::FirstOnly } else { MultiRider::CopyToEach },
                threads: read.threads,
                include_subfolders: recursive,
                unknown_folder_name: unknown_folder,
            };
            let opts = RunOptions { models_dir: models_dir(cli.models)?, cache_dir: cache, dry_run, run_id };
            let cancel = Arc::new(AtomicBool::new(false));
            let c = cancel.clone();
            on_ctrl_c(move || c.store(true, Ordering::SeqCst))?;
            let printer = ProgressPrinter::default();
            let r = run::run(&config, &opts, cancel, &|p: &Progress| printer.print(p))?;
            eprintln!();
            if json {
                print_json(&r)?;
            } else {
                let state = if r.cancelled { "STOPPED" } else { "done" };
                println!("{state}: {} photos in {:.0} s: {} with one rider, {} with more, {} unknown, {} failed", r.total, r.duration_secs, r.sorted, r.multi, r.unknown, r.failed_count);
                for n in &r.per_number {
                    println!("  {:>6}  {}", n.number, n.count);
                }
                for f in &r.failed {
                    println!("  FAILED  {}: {}", f.file, f.message);
                }
                println!("run id {}{}", r.run_id, if dry_run { " (dry run, nothing moved)" } else { "" });
            }
            if r.failed_count > 0 {
                std::process::exit(2);
            }
        }
        Cmd::Undo { output, run_id } => {
            let r = fileops::undo(&mut Manifest::load(&output, &run_id)?)?;
            print_json(&r)?;
            if !r.failed.is_empty() {
                eprintln!("{} photo(s) could not be put back (nothing was lost); the run can be undone again", r.failed.len());
                std::process::exit(2);
            }
        }
        Cmd::Runs { output, json } => {
            let runs = manifest::list_runs(&output);
            if json {
                return print_json(&runs);
            }
            for r in runs {
                let state = match (r.undone, r.crashed, r.cancelled) {
                    (true, ..) => "  (undone)",
                    (_, true, _) => "  (NOT FINISHED: go on with `run --run-id`, or undo)",
                    (.., true) => "  (stopped)",
                    _ => "",
                };
                println!("{}  {}  total {} sorted {} unknown {} failed {}{state}", r.run_id, r.started_at, r.total, r.sorted, r.unknown, r.failed);
            }
        }
        Cmd::Photos { output, run_id, open, json } => {
            let race = Race::load(&output, &run_id)?;
            let photos: Vec<_> = race.photos().into_iter().filter(|p| p.open || !open).collect();
            if json {
                return print_json(&photos);
            }
            for p in &photos {
                let guesses: Vec<String> = p.candidates.iter().map(|c| format!("{} {:.2}", c.number, c.score)).collect();
                let place = if p.numbers.is_empty() { "?".to_string() } else { p.numbers.join("+") };
                println!("{}  {:<28} {:<10} {}  [{}]", p.id, p.name, place, p.time.as_deref().unwrap_or("-"), guesses.join(", "));
            }
            println!("{} photo(s)", photos.len());
        }
        Cmd::Assign { output, run_id, photo_id, numbers } => {
            print_json(&Race::load(&output, &run_id)?.set_numbers(&photo_id, &numbers, true)?)?;
        }
        Cmd::Analyze { photos, read, json } => measure::analyze(&models_dir(cli.models)?, &photos, &read, json)?,
        Cmd::Eval { labels, raw, read, verbose, json } => measure::eval(&models_dir(cli.models)?, &labels, &raw, &read, verbose, json)?,
        Cmd::Look { boxes, raw, out } => measure::look(&models_dir(cli.models)?, &boxes, &raw, &out)?,
        Cmd::Features { labels, raw, out, threads, readings } => measure::features(&models_dir(cli.models)?, &labels, &raw, &out, threads, readings.as_deref())?,
    }
    Ok(())
}

/// Ctrl-C stops the run after the photo it is at, instead of killing it in the middle.
fn on_ctrl_c(f: impl Fn() + Send + Sync + 'static) -> Result<()> {
    static HANDLER: Mutex<Option<Box<dyn Fn() + Send + Sync>>> = Mutex::new(None);
    fn call() {
        if let Ok(h) = HANDLER.try_lock() {
            if let Some(f) = h.as_ref() {
                f();
            }
        }
    }
    *HANDLER.lock().unwrap() = Some(Box::new(f));

    #[cfg(unix)]
    {
        extern "C" fn on_sigint(_: i32) {
            call();
        }
        extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        // SAFETY: the handler only looks at a mutex, with try_lock.
        unsafe {
            signal(2, on_sigint);
        }
    }
    #[cfg(windows)]
    {
        extern "system" fn on_ctrl(_: u32) -> i32 {
            call();
            1 // handled: the process stays until the run has stopped
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
        }
        // SAFETY: the handler only looks at a mutex, with try_lock.
        if unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) } == 0 {
            bail!("Ctrl-C cannot be handled");
        }
    }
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
        if last.is_some_and(|l| l != p.phase) {
            let _ = writeln!(err);
        }
        *last = Some(p.phase);
        let phase = format!("{:?}", p.phase).to_lowercase();
        let eta = p.eta_secs.map(|e| format!("{e:.0} s left")).unwrap_or_default();
        let last = p.recent.first().map(|r| format!("{} {}", r.name, r.numbers.join("+"))).unwrap_or_default();
        let c = p.counts;
        let _ = write!(err, "\r{phase:<11} {:>5}/{:<5} {:>5.1}/s {eta:<12} sorted {} more riders {} unknown {}  {last:<44.44}", p.done, p.total, p.per_sec, c.sorted, c.multi, c.unknown);
        let _ = err.flush();
    }
}

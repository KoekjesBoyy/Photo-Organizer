//! Headless end-to-end test of the Tauri backend.
//!
//! The very same app as [`crate::run`] (plugins, setup hook, every command) is built on
//! `tauri::test::MockRuntime` and driven through the IPC exactly like the frontend does
//! with `window.__TAURI__.core.invoke(name, args)` in `app/frontend/js/api.js`: the same
//! snake_case command names, the same argument objects, and the responses are checked as
//! plain JSON against the field names the screens read (`docs/ARCHITECTURE.md`).
//!
//! Needs the OCR models (`<repo>/models`) and a folder with real test photos:
//! `$MXSORT_TEST_PHOTOS`, else `<repo>/test-data/raw` (see `test-data/README.md`).
//! Nothing outside a temp folder is written: `$MXSORT_CONFIG_DIR` points the app's
//! settings there.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use crate::runner::{EVENT_ERROR, EVENT_FINISHED, EVENT_PROGRESS};
use crate::state::AppState;

/// The tests set process-wide environment variables, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

const DATA_URL_JPEG: &str = "data:image/jpeg;base64,";
const RUN_TIMEOUT: Duration = Duration::from_secs(120);

/// Photos of the test set (`test-data/manifest.csv`) and what the OCR makes of them with
/// the default models at strictness 60, 960 px, no escalation (`mxsort analyze`): eight
/// plates read with confidence 1.0, two photos whose candidates all score far below the
/// threshold (they stay unknown, but with candidates and crops for the review screen).
const TEST_PHOTOS: [(&str, Option<&str>); 10] = [
    ("wm_10301128.jpg", Some("24")),
    ("wm_10301256.jpg", Some("57")),
    ("wm_10579311.jpg", Some("921")),
    ("wm_142099799.jpg", None), // a spectator's bib, no bike: the labels say none
    ("wm_15341077.jpg", Some("291")),
    ("wm_15847801.jpg", Some("116")),
    ("ov_52f6cd5e-79de-41fa-9903-170ad71e4e51.jpg", Some("76")),
    ("ov_544ba904-36de-40f9-a6f3-fe5ec4d92dc8.jpg", None), // a hand-held grid board, not a plate
    ("wm_1305739.jpg", None),
    ("wm_15865475.jpg", None),
];
/// Plus two text-free photos, so the review flow (unknown photos) is exercised whatever
/// the OCR makes of the real ones.
const TOTAL_PHOTOS: usize = TEST_PHOTOS.len() + 2;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Folder holding every photo of [`TEST_PHOTOS`]: `$MXSORT_TEST_PHOTOS`, else
/// `<repo>/test-data/raw` (not committed; `python3 test-data/download.py` fetches it).
fn test_photos_dir() -> Result<PathBuf, String> {
    let candidates: Vec<PathBuf> = [std::env::var_os("MXSORT_TEST_PHOTOS").map(PathBuf::from), Some(repo_root().join("test-data/raw"))].into_iter().flatten().collect();
    for dir in &candidates {
        let missing: Vec<&str> = TEST_PHOTOS.iter().map(|(f, _)| *f).filter(|f| !dir.join(f).is_file()).collect();
        if missing.is_empty() {
            return Ok(dir.clone());
        }
        if dir.is_dir() {
            return Err(format!("{} lacks {} of the test photos ({})", dir.display(), missing.len(), missing.join(", ")));
        }
    }
    Err(format!("no test photo folder (looked at {candidates:?}); set MXSORT_TEST_PHOTOS or run test-data/download.py"))
}

fn sha256(path: &Path) -> Vec<u8> {
    Sha256::digest(std::fs::read(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))).to_vec()
}

/// A smooth, text-free 800x600 JPEG (the OCR finds nothing in it).
fn write_text_free_photo(path: &Path, tint: u8) {
    let img = image::RgbImage::from_fn(800, 600, |x, y| {
        let sky = 255 - (y as f32 / 600.0 * 90.0) as u8;
        image::Rgb([(x as f32 / 800.0 * 40.0) as u8 + tint, sky.saturating_sub(tint / 2), sky])
    });
    img.save(path).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

/// Fill `source` with the test photos. Returns `name -> sha256` of every file.
/// The copies get modification times 10 s apart (in list order, oldest first) so that, as
/// none of the test photos carry EXIF times, burst grouping (file-time fallback) sees
/// twelve separate photos and the review order is deterministic.
fn prepare_source(source: &Path, photos: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::create_dir_all(source).unwrap();
    let mut files: Vec<PathBuf> = Vec::new();
    for (name, _) in TEST_PHOTOS {
        let dst = source.join(name);
        std::fs::copy(photos.join(name), &dst).unwrap_or_else(|e| panic!("copying {name}: {e}"));
        files.push(dst);
    }
    for (i, tint) in [40u8, 120].iter().enumerate() {
        let dst = source.join(format!("zz_no_plate_{}.jpg", i + 1));
        write_text_free_photo(&dst, *tint);
        files.push(dst);
    }
    let now = SystemTime::now();
    let mut hashes = BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        let file = std::fs::File::options().write(true).open(f).unwrap();
        file.set_modified(now - Duration::from_secs(10 * (TOTAL_PHOTOS - i) as u64)).unwrap();
        hashes.insert(f.file_name().unwrap().to_string_lossy().into_owned(), sha256(f));
    }
    assert_eq!(hashes.len(), TOTAL_PHOTOS);
    hashes
}

/// The app on the mock runtime plus its `main` window, and the `run://*` events it emits.
struct TestApp {
    webview: WebviewWindow<MockRuntime>,
    app: App<MockRuntime>,
    events: Receiver<(String, Value)>,
}

impl TestApp {
    /// Build the app exactly like `run()` does, run the setup hook, open the main window.
    /// `config_dir` receives `settings.json` (`MXSORT_CONFIG_DIR`).
    fn start(config_dir: &Path) -> Self {
        crate::init_logging(); // core warnings (unreadable photos, ...) reach stderr with RUST_LOG=warn
        std::env::set_var("MXSORT_CONFIG_DIR", config_dir);
        std::env::set_var("MXSORT_MODELS", repo_root().join("models"));
        let mut app = crate::build_app(mock_builder()).build(mock_context(noop_assets())).expect("building the app");
        // The `.setup` hook (settings, models -> AppState) runs on the first event-loop
        // iteration; the mock runtime's iteration returns immediately.
        #[allow(deprecated)]
        app.run_iteration(|_, _| {});
        assert!(app.try_state::<AppState>().is_some(), "setup hook did not manage AppState");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("main window");
        let (tx, events) = channel();
        for name in [EVENT_PROGRESS, EVENT_FINISHED, EVENT_ERROR] {
            let tx = tx.clone();
            app.listen_any(name, move |ev| {
                let payload: Value = serde_json::from_str(ev.payload()).expect("event payload is JSON");
                let _ = tx.send((name.to_string(), payload));
            });
        }
        Self { webview, app, events }
    }

    /// The origin of the app's own pages: `tauri://localhost`, except on Windows/Android
    /// where custom protocols are served as `http://<scheme>.localhost`.
    fn local_origin() -> &'static str {
        if cfg!(any(windows, target_os = "android")) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
    }

    /// `window.__TAURI__.core.invoke(cmd, args)`: the frontend's IPC request, as JSON.
    fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        self.invoke_from(Self::local_origin(), cmd, args)
    }

    /// The same request as issued by a page at `origin` (a non-local origin only reaches
    /// commands with an explicit `remote` capability).
    fn invoke_from(&self, origin: &str, cmd: &str, args: Value) -> Result<Value, Value> {
        let request = InvokeRequest {
            cmd: cmd.to_string(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: origin.parse().unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        get_ipc_response(&self.webview, request).map(|body| body.deserialize::<Value>().expect("response is JSON"))
    }

    fn ok(&self, cmd: &str, args: Value) -> Value {
        match self.invoke(cmd, args.clone()) {
            Ok(v) => v,
            Err(e) => panic!("{cmd}({args}) rejected: {e}"),
        }
    }

    /// The command must reject with a plain string (the UI shows it verbatim).
    fn err(&self, cmd: &str, args: Value) -> String {
        match self.invoke(cmd, args.clone()) {
            Err(Value::String(s)) => {
                assert!(!s.trim().is_empty(), "{cmd}: empty error message");
                s
            }
            Err(other) => panic!("{cmd}({args}) rejected with a non-string error: {other}"),
            Ok(v) => panic!("{cmd}({args}) succeeded unexpectedly: {v}"),
        }
    }

    fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn drain_events(&self) -> Vec<(String, Value)> {
        self.events.try_iter().collect()
    }
}

fn keys(v: &Value) -> Vec<&str> {
    v.as_object().unwrap_or_else(|| panic!("not an object: {v}")).keys().map(String::as_str).collect()
}

fn assert_keys(v: &Value, expected: &[&str], what: &str) {
    let mut have = keys(v);
    have.sort_unstable();
    let mut want = expected.to_vec();
    want.sort_unstable();
    assert_eq!(have, want, "{what}: unexpected field set in {v}");
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn n(v: &Value) -> u64 {
    v.as_u64().unwrap_or_else(|| panic!("not an unsigned number: {v}"))
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap_or_else(|| panic!("not an array: {v}"))
}

/// Decode a `data:image/jpeg;base64,` URL and return the image size.
fn data_url_size(url: &str) -> (u32, u32) {
    assert!(url.starts_with(DATA_URL_JPEG), "not a JPEG data URL: {}...", &url[..url.len().min(40)]);
    let bytes = base64::engine::general_purpose::STANDARD.decode(&url[DATA_URL_JPEG.len()..]).expect("valid base64");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG magic");
    let img = image::load_from_memory(&bytes).expect("decodable JPEG");
    (img.width(), img.height())
}

/// Copy entries of multi-rider photos (`multi_rider = copy_to_each`) in a manifest.
fn copies_of_multi(manifest: &Value) -> usize {
    arr(&manifest["entries"]).iter().filter(|e| e["op"] == "copy").count()
}

fn count_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().is_file()).count()).unwrap_or(0)
}

const UNKNOWN_ITEM_KEYS: [&str; 6] = ["file", "name", "timestamp", "thumb", "candidates", "burst"];
const PROGRESS_KEYS: [&str; 9] = ["run_id", "phase", "done", "total", "per_sec", "eta_secs", "current_file", "counts", "recent"];
const RUN_RESULT_KEYS: [&str; 17] = [
    "run_id", "source", "output", "started_at", "finished_at", "duration_secs", "total", "sorted", "unknown", "multi", "per_number", "unknown_folder", "failed", "failed_count",
    "manifest_path", "cancelled", "file_mode",
];
const SETTINGS_KEYS: [&str; 18] = [
    "language", "theme", "file_mode", "strictness", "burst_grouping", "burst_gap_secs", "allow_letters", "multi_rider", "threads", "limit_side", "escalate",
    "escalate_side", "include_subfolders", "output_subfolder", "unknown_folder_name", "last_source", "last_output", "start_lists",
];

/// Shape checks shared by `list_unknowns` (lightweight) and `get_unknown_item` (full).
fn check_unknown_item(item: &Value, unknown_dir: &Path, with_images: bool) {
    assert_keys(item, &UNKNOWN_ITEM_KEYS, "UnknownItem");
    let file = Path::new(s(&item["file"]));
    assert!(file.is_absolute() && file.starts_with(unknown_dir), "unknown item lives in the unknown folder: {}", file.display());
    assert!(file.is_file(), "{} exists", file.display());
    assert_eq!(s(&item["name"]), file.file_name().unwrap().to_string_lossy());
    assert!(item["timestamp"].is_string(), "timestamp (file time fallback) is set: {item}");
    match &item["thumb"] {
        Value::Null => assert!(!with_images, "full item must carry a thumb: {item}"),
        Value::String(t) => {
            assert!(with_images, "lightweight item must not carry a thumb");
            let (w, h) = data_url_size(t);
            assert!(w.max(h) <= 160, "160 px thumb, got {w}x{h}");
        }
        other => panic!("thumb: {other}"),
    }
    for c in arr(&item["candidates"]) {
        assert_keys(c, &["number", "score", "crop"], "Candidate");
        assert!(!s(&c["number"]).is_empty());
        let score = c["score"].as_f64().unwrap();
        assert!((0.0..=1.0).contains(&score), "score {score}");
        match &c["crop"] {
            Value::Null => {}
            Value::String(crop) => {
                assert!(with_images, "lightweight candidates never carry crops");
                data_url_size(crop);
            }
            other => panic!("crop: {other}"),
        }
    }
    let burst = arr(&item["burst"]);
    assert!(!burst.is_empty() && burst.len() <= 7, "burst strip has 1..=7 entries: {}", burst.len());
    let offsets: Vec<i64> = burst.iter().map(|b| b["offset"].as_i64().expect("offset is an integer")).collect();
    assert!(offsets.windows(2).all(|w| w[1] == w[0] + 1), "offsets are consecutive: {offsets:?}");
    assert!(offsets.iter().all(|o| (-3..=3).contains(o)), "offsets within -3..=3: {offsets:?}");
    assert!(offsets.contains(&0), "the photo itself (offset 0) is included: {offsets:?}");
    for b in burst {
        assert_keys(b, &["file", "number", "offset", "thumb"], "BurstNeighbor");
        let bf = Path::new(s(&b["file"]));
        assert!(bf.is_file(), "burst neighbour {} exists", bf.display());
        assert!(b["number"].is_null() || b["number"].is_string());
        if b["offset"] == 0 {
            assert_eq!(b["file"], item["file"], "offset 0 is this photo");
            assert!(b["number"].is_null(), "this photo has no number");
        }
        match &b["thumb"] {
            Value::Null => assert!(!with_images, "full item carries burst thumbs: {b}"),
            Value::String(t) => {
                assert!(with_images);
                data_url_size(t);
            }
            other => panic!("burst thumb: {other}"),
        }
    }
}

#[test]
fn backend_end_to_end_like_the_frontend() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let photos = match test_photos_dir() {
        Ok(dir) => dir,
        Err(why) => {
            eprintln!("SKIPPED backend_end_to_end_like_the_frontend: {why}");
            return;
        }
    };
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("config");
    let source = tmp.path().join("Motorcross 2026");
    let originals = prepare_source(&source, &photos);
    let source_str = source.to_string_lossy().into_owned();
    let output = source.join("Gesorteerd");
    let output_str = output.to_string_lossy().into_owned();

    let app = TestApp::start(&config_dir);

    // ---- ping / get_app_info ------------------------------------------------------
    assert_eq!(app.ok("ping", json!({})), json!("pong"));
    let info = app.ok("get_app_info", json!({}));
    assert_keys(&info, &["version", "platform", "cpu_threads", "models_ok", "models_dir", "app_data_dir"], "AppInfo");
    assert_eq!(info["models_ok"], true, "models must be found: {info}");
    assert!(n(&info["cpu_threads"]) >= 1);
    assert!(!s(&info["version"]).is_empty());
    let expected_platform = if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" };
    assert_eq!(info["platform"], expected_platform);
    assert!(Path::new(s(&info["models_dir"])).join("en_dict.txt").is_file(), "models_dir is the models folder: {info}");
    assert_eq!(Path::new(s(&info["app_data_dir"])), config_dir, "MXSORT_CONFIG_DIR is honoured");
    assert_eq!(app.state().settings_path, config_dir.join("settings.json"), "settings go to the test folder, not the user's");

    // ---- settings round trip --------------------------------------------------------
    let settings = app.ok("get_settings", json!({}));
    assert_keys(&settings, &SETTINGS_KEYS, "Settings");
    assert_eq!(settings["language"], "auto");
    assert_eq!(settings["strictness"], 60);
    assert_eq!(settings["output_subfolder"], "Gesorteerd");
    assert_eq!(settings["unknown_folder_name"], "Onbekend");
    assert_eq!(settings["last_source"], Value::Null);
    assert_eq!(settings["start_lists"], json!([]));
    let mut draft = settings.clone();
    draft["language"] = json!("nl");
    let saved = app.ok("save_settings", json!({ "settings": draft }));
    assert_keys(&saved, &SETTINGS_KEYS, "Settings (saved)");
    assert_eq!(saved["language"], "nl");
    assert_eq!(app.ok("get_settings", json!({}))["language"], "nl");
    let on_disk = std::fs::read_to_string(config_dir.join("settings.json")).expect("settings.json written to MXSORT_CONFIG_DIR");
    assert_eq!(serde_json::from_str::<Value>(&on_disk).unwrap()["language"], "nl");
    assert_eq!(app.ok("frontend_log", json!({ "level": "info", "message": "e2e test" })), Value::Null);

    // ---- scan_folder ----------------------------------------------------------------
    let scan = app.ok("scan_folder", json!({ "path": source_str, "recursive": false }));
    assert_keys(&scan, &["path", "photo_count", "total_bytes", "sample_files", "subfolder_photo_count", "unsupported_count", "already_sorted"], "ScanResult");
    assert_eq!(scan["path"], source_str);
    assert_eq!(n(&scan["photo_count"]) as usize, TOTAL_PHOTOS);
    let expected_bytes: u64 = originals.keys().map(|name| std::fs::metadata(source.join(name)).unwrap().len()).sum();
    assert_eq!(n(&scan["total_bytes"]), expected_bytes);
    assert_eq!(arr(&scan["sample_files"]).len(), 5, "up to five sample file names");
    assert!(arr(&scan["sample_files"]).iter().all(|f| originals.contains_key(s(f))), "sample_files are bare file names: {scan}");
    assert_eq!(scan["subfolder_photo_count"], 0);
    assert_eq!(scan["unsupported_count"], 0);
    assert_eq!(scan["already_sorted"], false);

    // ---- start_run (the exact RunConfig object screens/setup.js sends) ---------------
    let config = json!({
        "source": source_str, "output": output_str, "file_mode": "move", "start_list": [],
        "strictness": 60, "burst_grouping": true, "burst_gap_secs": 2.0, "allow_letters": false,
        "multi_rider": "copy_to_each", "threads": 2, "limit_side": 960, "escalate": false, "escalate_side": 1600,
        "include_subfolders": false, "unknown_folder_name": "Onbekend",
    });
    let started = app.ok("start_run", json!({ "config": config }));
    assert_keys(&started, &["run_id"], "start_run response");
    let run_id = s(&started["run_id"]).to_string();
    assert_eq!(run_id.len(), "YYYYMMDD-HHMMSS-xxxx".len(), "run id {run_id}");
    assert!(run_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'), "run id {run_id}");
    let busy = app.err("start_run", json!({ "config": config }));
    assert!(busy.contains("already in progress"), "second start_run while running: {busy}");
    let remembered = app.ok("get_settings", json!({}));
    assert_eq!(remembered["last_source"], source_str, "start_run remembers the folders");
    assert_eq!(remembered["last_output"], output_str);

    // ---- poll get_run_status until the run ends ---------------------------------------
    let deadline = Instant::now() + RUN_TIMEOUT;
    let mut phases_seen: Vec<String> = Vec::new();
    let last_status = loop {
        let status = app.ok("get_run_status", json!({}));
        assert_keys(&status, &PROGRESS_KEYS, "Progress");
        assert_eq!(status["run_id"], run_id);
        assert_keys(&status["counts"], &["sorted", "unknown", "multi"], "Progress.counts");
        assert!(status["eta_secs"].is_null() || status["eta_secs"].is_number());
        assert!(status["current_file"].is_null() || status["current_file"].is_string());
        let recent = arr(&status["recent"]);
        assert!(recent.len() <= 12);
        for r in recent {
            assert_keys(r, &["file", "numbers", "status", "thumb"], "RecentItem");
            assert!(["sorted", "unknown", "multi"].contains(&s(&r["status"])));
            if let Value::String(t) = &r["thumb"] {
                data_url_size(t);
            }
        }
        let phase = s(&status["phase"]).to_string();
        assert!(["scanning", "recognizing", "grouping", "moving", "done", "cancelled", "error"].contains(&phase.as_str()), "phase {phase}");
        if phases_seen.last() != Some(&phase) {
            phases_seen.push(phase.clone());
        }
        if ["done", "cancelled", "error"].contains(&phase.as_str()) {
            break status;
        }
        assert!(Instant::now() < deadline, "run did not finish within {RUN_TIMEOUT:?}; last status {status}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(last_status["phase"], "done", "run ended: {last_status}");
    assert_eq!(n(&last_status["done"]) as usize, TOTAL_PHOTOS);
    assert_eq!(n(&last_status["total"]) as usize, TOTAL_PHOTOS);
    eprintln!("phases seen while polling: {phases_seen:?}");

    // The run thread publishes its result and clears the active slot a moment after the
    // final progress; the review commands refuse to touch a run that is still "active".
    let settled = Instant::now() + Duration::from_secs(10);
    while app.state().active_run().is_some() {
        assert!(Instant::now() < settled, "run thread did not release the active slot");
        std::thread::sleep(Duration::from_millis(20));
    }

    // ---- events ---------------------------------------------------------------------------
    let events = app.drain_events();
    let progress_phases: Vec<&str> = events.iter().filter(|(e, _)| e == EVENT_PROGRESS).map(|(_, p)| s(&p["phase"])).collect();
    for phase in ["scanning", "recognizing", "grouping", "moving", "done"] {
        assert!(progress_phases.contains(&phase), "run://progress announced phase {phase}: {progress_phases:?}");
    }
    assert!(events.iter().filter(|(e, _)| e == EVENT_PROGRESS).all(|(_, p)| p["run_id"] == run_id));
    let finished: Vec<&Value> = events.iter().filter(|(e, _)| e == EVENT_FINISHED).map(|(_, p)| p).collect();
    assert_eq!(finished.len(), 1, "exactly one run://finished");
    assert_keys(finished[0], &RUN_RESULT_KEYS, "run://finished payload");
    assert_eq!(finished[0]["run_id"], run_id);
    assert!(events.iter().all(|(e, _)| e != EVENT_ERROR), "no run://error: {events:?}");

    // ---- get_run_result -------------------------------------------------------------
    let result = app.ok("get_run_result", json!({ "run_id": run_id }));
    assert_keys(&result, &RUN_RESULT_KEYS, "RunResult");
    assert_eq!(&result, finished[0], "get_run_result equals the run://finished payload");
    assert_eq!(result["run_id"], run_id);
    assert_eq!(result["source"], source_str);
    assert_eq!(result["output"], output_str);
    assert_eq!(result["file_mode"], "move");
    assert_eq!(result["cancelled"], false);
    assert!(result["duration_secs"].as_f64().unwrap() > 0.0);
    assert!(s(&result["started_at"]).contains('T') && s(&result["finished_at"]).contains('T'), "RFC 3339 times: {result}");
    let (total, sorted, unknown, multi) = (n(&result["total"]) as usize, n(&result["sorted"]) as usize, n(&result["unknown"]) as usize, n(&result["multi"]) as usize);
    eprintln!("run {run_id}: total {total}, sorted {sorted}, unknown {unknown}, multi {multi}, per_number {}", result["per_number"]);
    assert_eq!(total, TOTAL_PHOTOS);
    assert_eq!(sorted + unknown + multi, total);
    assert!(unknown >= 2, "the two text-free photos must be unknown");
    let manifest_path = PathBuf::from(s(&result["manifest_path"]));
    assert_eq!(manifest_path, output.join(".mxsorter").join(format!("run-{run_id}.json")));
    assert!(manifest_path.is_file(), "manifest exists");
    let manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).expect("manifest is JSON");
    assert_eq!(manifest["run_id"], run_id);
    assert_eq!(manifest["unknown_folder"], "Onbekend", "the manifest stores the folder name");
    assert_eq!(manifest["stats"], json!({ "total": total, "sorted": sorted, "unknown": unknown, "multi": multi, "failed": 0 }));
    let failed: Vec<&Value> = arr(&manifest["entries"]).iter().filter(|e| e.get("error").is_some()).collect();
    assert!(failed.is_empty(), "every photo must be analysed without error; failed entries: {failed:#?}");
    assert_eq!(arr(&manifest["entries"]).len(), TOTAL_PHOTOS + copies_of_multi(&manifest), "one entry per file operation");
    // What the OCR made of the real photos, against the table (a wrong folder would be a
    // regression; a stricter OCR that reads fewer plates only has to keep reading one).
    let mut read = 0usize;
    for (name, expected) in TEST_PHOTOS {
        let entries: Vec<&Value> = arr(&manifest["entries"]).iter().filter(|e| Path::new(s(&e["src"])).file_name().unwrap() == name).collect();
        assert!(!entries.is_empty(), "{name} has a manifest entry");
        let number = entries[0]["number"].as_str();
        match (expected, number) {
            (Some(want), Some(got)) => {
                assert_eq!(got, want, "{name} sorted into the wrong folder");
                read += 1;
            }
            (Some(_), None) => eprintln!("note: {name} was not read this time (expected {expected:?})"),
            (None, got) => assert_eq!(got, None, "{name} is not readable and must stay unknown"),
        }
    }
    assert!(read >= 1, "none of the readable test photos was sorted; is the OCR working?");
    for e in arr(&manifest["entries"]) {
        eprintln!(
            "  {} -> {} ({}, {:.2}, {} candidates: {})",
            Path::new(s(&e["src"])).file_name().unwrap().to_string_lossy(),
            e["number"],
            e["reason"],
            e["confidence"].as_f64().unwrap_or(0.0),
            arr(&e["candidates"]).len(),
            arr(&e["candidates"]).iter().map(|c| format!("{}:{:.2}", s(&c["number"]), c["score"].as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(" ")
        );
    }
    let unknown_dir = output.join("Onbekend");
    // `RunResult.unknown_folder` is the folder NAME (the UI joins it with `output`).
    assert_eq!(s(&result["unknown_folder"]), "Onbekend");
    assert!(unknown_dir.is_dir(), "unknown folder exists at {}", unknown_dir.display());
    assert_eq!(count_files(&unknown_dir), unknown, "unknown folder holds the unknown photos");
    let mut copies = 0usize;
    let per_number = arr(&result["per_number"]);
    assert!(!per_number.is_empty() || sorted + multi == 0);
    let mut numbers_seen: Vec<&str> = Vec::new();
    for entry in per_number {
        assert_keys(entry, &["number", "count"], "NumberCount");
        let (number, count) = (s(&entry["number"]), n(&entry["count"]) as usize);
        assert!(count >= 1 && !number.is_empty());
        assert!(!numbers_seen.contains(&number), "numbers listed once: {per_number:?}");
        numbers_seen.push(number);
        assert_eq!(count_files(&output.join(number)), count, "<output>/{number} holds `count` files");
        copies += count;
    }
    copies -= sorted + multi; // extra copies of multi-rider photos
    assert_eq!(count_files(&source), 0, "move mode: the source folder is empty");
    let rescanned = app.ok("scan_folder", json!({ "path": source_str, "recursive": false }));
    assert_eq!(rescanned["photo_count"], 0);
    assert_eq!(rescanned["already_sorted"], true, "<output>/.mxsorter exists now");

    // ---- list_runs ---------------------------------------------------------------------
    let runs = app.ok("list_runs", json!({ "output": output_str }));
    assert_eq!(arr(&runs).len(), 1);
    let summary = &runs[0];
    assert_keys(summary, &["run_id", "started_at", "finished_at", "total", "sorted", "unknown", "failed", "output", "undone", "cancelled", "crashed"], "RunSummary");
    assert_eq!(summary["run_id"], run_id);
    assert_eq!(summary["started_at"], result["started_at"]);
    assert_eq!(summary["output"], output_str);
    assert_eq!((n(&summary["total"]), n(&summary["sorted"]), n(&summary["unknown"])), (total as u64, sorted as u64, unknown as u64));
    assert_eq!(summary["undone"], false);

    // ---- list_unknowns (lightweight) -------------------------------------------------
    let items = app.ok("list_unknowns", json!({ "run_id": run_id }));
    let items = arr(&items);
    assert_eq!(items.len(), unknown, "one item per unknown photo");
    for item in items {
        check_unknown_item(item, &unknown_dir, false);
    }
    let no_plate: Vec<&Value> = items.iter().filter(|i| s(&i["name"]).starts_with("zz_no_plate_")).collect();
    assert_eq!(no_plate.len(), 2, "the text-free photos are unknown: {items:?}");
    assert!(no_plate.iter().all(|i| arr(&i["candidates"]).is_empty()), "no candidates for a text-free photo");
    let first = items[0].clone();
    let second = items[1].clone();
    let first_file = s(&first["file"]).to_string();
    let second_file = s(&second["file"]).to_string();

    // ---- get_unknown_item (full) -----------------------------------------------------
    let full = app.ok("get_unknown_item", json!({ "run_id": run_id, "file": first_file }));
    check_unknown_item(&full, &unknown_dir, true);
    assert_eq!(full["file"], first["file"]);
    assert_eq!(full["name"], first["name"]);
    assert_eq!(full["timestamp"], first["timestamp"]);
    assert!(s(&full["thumb"]).starts_with(DATA_URL_JPEG));
    let light_cands: Vec<(Value, Value)> = arr(&first["candidates"]).iter().map(|c| (c["number"].clone(), c["score"].clone())).collect();
    let full_cands: Vec<(Value, Value)> = arr(&full["candidates"]).iter().map(|c| (c["number"].clone(), c["score"].clone())).collect();
    assert_eq!(light_cands, full_cands, "same candidates with and without images");
    let strip = |v: &Value| -> Vec<(Value, Value, Value)> { arr(&v["burst"]).iter().map(|b| (b["file"].clone(), b["number"].clone(), b["offset"].clone())).collect() };
    assert_eq!(strip(&first), strip(&full), "same burst strip with and without images");
    assert!(arr(&full["burst"]).iter().all(|b| b["thumb"].is_string()), "every burst neighbour has a thumb: {full}");
    // Every unknown photo (the real ones carry candidates with plate crops) as the review
    // screen fetches it, one by one.
    let mut crops = 0usize;
    for item in items {
        let full = app.ok("get_unknown_item", json!({ "run_id": run_id, "file": item["file"] }));
        check_unknown_item(&full, &unknown_dir, true);
        assert_eq!(full["file"], item["file"]);
        crops += arr(&full["candidates"]).iter().filter(|c| c["crop"].is_string()).count();
    }
    eprintln!("candidate crops delivered for {} unknown photos: {crops}", items.len());
    // a bare file name is accepted too (review.js passes item.file, but the core allows the name)
    let by_name = app.ok("get_unknown_item", json!({ "run_id": run_id, "file": first["name"] }));
    assert_eq!(by_name["file"], first["file"]);
    let not_unknown = app.err("get_unknown_item", json!({ "run_id": run_id, "file": source.join("nope.jpg").to_string_lossy() }));
    assert!(not_unknown.contains("not an unresolved unknown photo"), "{not_unknown}");

    // ---- get_thumbnail -----------------------------------------------------------------
    let thumb = app.ok("get_thumbnail", json!({ "path": first_file, "max_side": 400 }));
    let (w, h) = data_url_size(s(&thumb));
    assert!(w.max(h) <= 400 && w.max(h) >= 300, "long side at most 400 px, got {w}x{h}");
    if let Some(neighbour) = arr(&full["burst"]).iter().find(|b| b["number"].is_string()) {
        let t = app.ok("get_thumbnail", json!({ "path": neighbour["file"], "max_side": 160 }));
        let (w, h) = data_url_size(s(&t));
        assert!(w.max(h) <= 160);
    }

    // ---- assign_photo: first unknown -> 99 ------------------------------------------------
    let assigned = app.ok("assign_photo", json!({ "run_id": run_id, "file": first_file, "number": "99" }));
    assert_keys(&assigned, &["file", "new_path", "number"], "AssignResult");
    assert_eq!(assigned["file"], first_file);
    assert_eq!(assigned["number"], "99");
    let new_path = PathBuf::from(s(&assigned["new_path"]));
    assert_eq!(new_path, output.join("99").join(s(&first["name"])), "moved to <output>/99/");
    assert!(new_path.is_file() && !Path::new(&first_file).exists(), "file moved");
    assert_eq!(sha256(&new_path), originals[s(&first["name"])], "content untouched");
    let remaining = app.ok("list_unknowns", json!({ "run_id": run_id }));
    assert_eq!(arr(&remaining).len(), unknown - 1);
    assert!(arr(&remaining).iter().all(|i| i["file"] != first_file), "assigned photo left the list");
    let second_now = arr(&remaining).iter().find(|i| i["file"] == second_file).expect("second unknown still listed");
    if let Some(b) = arr(&second_now["burst"]).iter().find(|b| b["file"] == assigned["new_path"]) {
        assert_eq!(b["number"], "99", "the burst strip shows manual assignments");
    }
    assert!(app.err("assign_photo", json!({ "run_id": run_id, "file": first_file, "number": "7" })).contains("not an unresolved unknown photo"));

    // ---- assign_photo: second unknown stays unknown (number null) -------------------------
    let left = app.ok("assign_photo", json!({ "run_id": run_id, "file": second_file, "number": null }));
    assert_eq!(left["file"], second_file);
    assert_eq!(left["new_path"], second_file, "nothing moved");
    assert_eq!(left["number"], Value::Null);
    assert!(Path::new(&second_file).is_file());
    let remaining = app.ok("list_unknowns", json!({ "run_id": run_id }));
    assert_eq!(arr(&remaining).len(), unknown - 2, "a reviewed photo is not listed again");

    // ---- the result after manual review: live cache vs. a fresh app reading the manifest ---
    let cached = app.ok("get_run_result", json!({ "run_id": run_id }));
    let app2 = TestApp::start(&config_dir);
    let reloaded = app2.ok("get_run_result", json!({ "run_id": run_id }));
    assert_keys(&reloaded, &RUN_RESULT_KEYS, "RunResult (from manifest)");
    assert_eq!(reloaded["run_id"], run_id);
    assert_eq!(reloaded["manifest_path"], result["manifest_path"]);
    assert_eq!(reloaded["unknown_folder"], result["unknown_folder"]);
    assert_eq!((n(&reloaded["sorted"]) as usize, n(&reloaded["unknown"]) as usize), (sorted + 1, unknown - 1), "manifest counts the manual assignment");
    assert!(arr(&reloaded["per_number"]).iter().any(|e| e["number"] == "99" && e["count"] == 1), "{}", reloaded["per_number"]);
    eprintln!(
        "after review: cached get_run_result sorted={} unknown={} (in-session cache); reloaded from manifest sorted={} unknown={}",
        cached["sorted"], cached["unknown"], reloaded["sorted"], reloaded["unknown"]
    );
    assert_eq!(arr(&app2.ok("list_runs", json!({ "output": output_str }))).len(), 1);
    drop(app2);

    // ---- undo_run --------------------------------------------------------------------------
    let undo = app.ok("undo_run", json!({ "run_id": run_id }));
    assert_keys(&undo, &["run_id", "restored", "removed_copies", "failed"], "UndoResult");
    assert_eq!(undo["run_id"], run_id);
    assert_eq!(undo["failed"], json!([]), "nothing failed");
    assert_eq!(n(&undo["restored"]) as usize, TOTAL_PHOTOS, "every photo (incl. the one assigned to 99) is back");
    assert_eq!(n(&undo["removed_copies"]) as usize, copies, "multi-rider copies removed");
    for (name, hash) in &originals {
        let back = source.join(name);
        assert!(back.is_file(), "{name} restored");
        assert_eq!(&sha256(&back), hash, "{name} restored byte for byte");
    }
    assert_eq!(count_files(&source), TOTAL_PHOTOS);
    assert!(!output.join("99").exists() && !unknown_dir.exists(), "empty run folders removed");
    for number in &numbers_seen {
        assert!(!output.join(number).exists(), "<output>/{number} removed");
    }
    assert!(manifest_path.is_file(), "the manifest stays for the history");
    let runs = app.ok("list_runs", json!({ "output": output_str }));
    assert_eq!(runs[0]["undone"], true);
    let again = app.err("undo_run", json!({ "run_id": run_id }));
    assert!(again.contains("already undone"), "second undo rejected: {again}");
    for (name, hash) in &originals {
        assert_eq!(&sha256(&source.join(name)), hash, "a second undo changes nothing");
    }
    assert!(app.ok("list_unknowns", json!({ "run_id": run_id })).as_array().unwrap().is_empty(), "nothing left to review after undo");
    assert_eq!(app.ok("get_run_status", json!({}))["phase"], "done", "status of the last run stays readable");
}

#[test]
fn rejections_are_plain_strings_and_idle_commands_are_harmless() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let app = TestApp::start(&tmp.path().join("config"));
    let missing = tmp.path().join("does-not-exist");
    let missing_str = missing.to_string_lossy().into_owned();

    // No run: status is null, cancelling is a no-op, and there is nothing to undo.
    assert_eq!(app.ok("get_run_status", json!({})), Value::Null);
    assert_eq!(app.ok("cancel_run", json!({})), Value::Null);
    assert_eq!(app.ok("get_run_status", json!({})), Value::Null);

    // start_run with a source that does not exist (the other fields at their defaults).
    let e = app.err("start_run", json!({ "config": { "source": missing_str, "output": "" } }));
    assert!(e.contains("does not exist"), "{e}");
    assert!(e.contains(&missing_str), "names the folder: {e}");
    assert_eq!(app.ok("get_run_status", json!({})), Value::Null, "a rejected start leaves no run behind");
    let e = app.err("start_run", json!({ "config": { "source": "   ", "output": "" } }));
    assert!(e.contains("Choose a source folder"), "{e}");
    let file = tmp.path().join("photo.jpg");
    std::fs::write(&file, b"not a folder").unwrap();
    assert!(app.err("start_run", json!({ "config": { "source": file.to_string_lossy() } })).contains("does not exist"));
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(app.err("start_run", json!({ "config": { "source": empty.to_string_lossy(), "strictness": 101 } })).contains("Strictness"));
    assert_eq!(app.ok("cancel_run", json!({})), Value::Null);

    // Unknown / invalid run ids.
    let no_run = "20000101-000000-dead";
    assert!(app.err("get_run_result", json!({ "run_id": no_run })).contains("No manifest found"));
    assert!(app.err("list_unknowns", json!({ "run_id": no_run })).contains("No manifest found"));
    assert!(app.err("get_unknown_item", json!({ "run_id": no_run, "file": "x.jpg" })).contains("No manifest found"));
    assert!(app.err("assign_photo", json!({ "run_id": no_run, "file": "x.jpg", "number": "1" })).contains("No manifest found"));
    assert!(app.err("undo_run", json!({ "run_id": no_run })).contains("No manifest found"));
    assert!(app.err("get_run_result", json!({ "run_id": "../evil" })).contains("invalid run id"));

    // Folders and files.
    assert_eq!(app.err("scan_folder", json!({ "path": "", "recursive": false })), "Choose a folder first.");
    assert!(app.err("scan_folder", json!({ "path": missing_str, "recursive": true })).contains("cannot open folder"));
    assert_eq!(app.ok("list_runs", json!({ "output": "" })), json!([]));
    assert_eq!(app.ok("list_runs", json!({ "output": missing_str })), json!([]));
    assert!(app.err("get_thumbnail", json!({ "path": missing_str, "max_side": 400 })).contains(&missing_str));
    assert!(app.err("open_path", json!({ "path": missing_str })).contains("does not exist"));

    // Settings validation keeps the file untouched.
    let mut bad = app.ok("get_settings", json!({}));
    bad["strictness"] = json!(101);
    assert!(app.err("save_settings", json!({ "settings": bad })).contains("Strictness"));
    bad["strictness"] = json!(60);
    bad["output_subfolder"] = json!("a/b");
    assert!(app.err("save_settings", json!({ "settings": bad })).contains("output folder name"));
    assert_eq!(app.ok("get_settings", json!({}))["strictness"], 60);
    assert!(!tmp.path().join("config/settings.json").exists(), "nothing was written");

    // Missing / wrong argument types are rejected too (the UI always sends them).
    assert!(app.invoke("scan_folder", json!({})).is_err(), "missing arguments");
    assert!(app.invoke("get_thumbnail", json!({ "path": missing_str, "max_side": "big" })).is_err(), "wrong argument type");

    // Only the app's own origin may call the commands; a remote page is stopped by the ACL.
    assert_eq!(app.invoke_from(TestApp::local_origin(), "ping", json!({})), Ok(json!("pong")));
    for origin in ["https://example.com", "http://localhost:1420", if cfg!(any(windows, target_os = "android")) { "tauri://localhost" } else { "http://tauri.localhost" }] {
        match app.invoke_from(origin, "ping", json!({})) {
            Err(Value::String(e)) => assert!(e.contains("not allowed"), "{origin}: {e}"),
            other => panic!("{origin} must be rejected by the ACL, got {other:?}"),
        }
    }
}

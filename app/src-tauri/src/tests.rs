//! The whole app without a window: the tests ask for the same commands, with the same
//! arguments, as `app/frontend/js/backend.js` does, and check the answers field by field.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use crate::commands::EVENT_UNDO;
use crate::pictures;
use crate::runner::{self, EVENT_ERROR, EVENT_FINISHED, EVENT_PROGRESS};
use crate::state::AppState;

/// The tests set environment variables, so they run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const SETTINGS: &str = "language theme text_size file_mode strictness burst_grouping allow_letters multi_rider threads include_subfolders output_subfolder unknown_folder_name last_source last_output start_lists";
const FOLDER: &str = "path photo_count total_bytes subfolder_photo_count unsupported_count race name output samples first last known estimate_secs";
const PROGRESS: &str = "run_id phase done total reused per_sec eta_secs counts recent shown";
const RACE: &str = "run_id name source output state started_at finished_at done total sorted unknown open riders failed config cover reachable";
const PHOTO: &str = "id name time numbers by open candidates";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(root().join("crates/mxsort-core/tests/fixtures").join(name)).unwrap()
}

/// The app with its window, and the events it sends.
struct Desk {
    app: App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
    events: Receiver<(&'static str, Value)>,
}

impl Desk {
    fn new(config_dir: &Path) -> Self {
        crate::init_logging();
        std::env::set_var("MXSORT_CONFIG_DIR", config_dir);
        std::env::set_var("MXSORT_MODELS", root().join("models"));
        let mut app = crate::build_app(mock_builder()).build(mock_context(noop_assets())).expect("the app");
        #[allow(deprecated)]
        app.run_iteration(|_, _| {}); // the setup happens in the first round
        assert!(app.try_state::<AppState>().is_some());
        let window = WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("the window");
        let (tx, events) = channel();
        for name in [EVENT_PROGRESS, EVENT_FINISHED, EVENT_ERROR, EVENT_UNDO] {
            let tx = tx.clone();
            app.listen_any(name, move |e| {
                let _ = tx.send((name, serde_json::from_str(e.payload()).expect("JSON")));
            });
        }
        Self { app, window, events }
    }

    fn ask_from(&self, origin: &str, command: &str, args: Value) -> Result<Value, Value> {
        let request = InvokeRequest {
            cmd: command.to_string(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: origin.parse().unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        get_ipc_response(&self.window, request).map(|body| body.deserialize::<Value>().expect("JSON"))
    }

    fn ask(&self, command: &str, args: Value) -> Result<Value, Value> {
        self.ask_from(if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }, command, args)
    }

    fn ok(&self, command: &str, args: Value) -> Value {
        self.ask(command, args.clone()).unwrap_or_else(|e| panic!("{command}({args}): {e}"))
    }

    /// The code of the failure.
    fn no(&self, command: &str, args: Value) -> String {
        let e = self.ask(command, args.clone()).map_or_else(|e| e, |v| panic!("{command}({args}) worked: {v}"));
        assert!(e["message"].is_string(), "{command}: {e}");
        e["code"].as_str().unwrap_or_else(|| panic!("{command}: {e}")).to_string()
    }

    /// Wait for the end of the run. Gives what `run://finished` says and all reports before it.
    fn end_of_run(&self) -> (Value, Vec<Value>) {
        let mut reports = Vec::new();
        loop {
            match self.events.recv_timeout(Duration::from_secs(120)).expect("the run does not end") {
                (EVENT_FINISHED, race) => return (race, reports),
                (EVENT_ERROR, e) => panic!("{e}"),
                (_, p) => reports.push(p),
            }
        }
    }

    /// Size of the picture at an address, `None` when there is none.
    fn picture(&self, address: &str) -> Option<(u32, u32)> {
        let r = pictures::answer(&self.app.state::<AppState>(), address);
        (r.status() == 200).then(|| {
            let i = image::load_from_memory(r.body()).expect("a picture");
            (i.width(), i.height())
        })
    }
}

fn has(v: &Value, fields: &str) {
    let mut have: Vec<&str> = v.as_object().unwrap_or_else(|| panic!("not an object: {v}")).keys().map(String::as_str).filter(|k| *k != "error").collect();
    let mut want: Vec<&str> = fields.split(' ').collect();
    have.sort_unstable();
    want.sort_unstable();
    assert_eq!(have, want);
}

/// A folder with three riders and a photo without one.
fn photos(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    std::fs::create_dir_all(dir).unwrap();
    let files: BTreeMap<PathBuf, Vec<u8>> = [("a.jpg", "riders_33_34_6.jpg"), ("b.jpg", "rider_99.jpg"), ("c.jpg", "rider_21.jpg"), ("d.jpg", "plate_18_42.jpg")]
        .map(|(name, from)| (dir.join(name), fixture(from)))
        .into();
    for (path, bytes) in &files {
        std::fs::write(path, bytes).unwrap();
    }
    files
}

fn config(source: &Path) -> Value {
    json!({ "source": source, "output": "", "file_mode": "move", "threads": 2, "start_list": [], "unknown_folder_name": "Onbekend" })
}

#[test]
fn a_race_from_start_to_undo() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("2026-09-14 Lommel/DCIM");
    let files = photos(&source);
    let desk = Desk::new(&tmp.path().join("app"));

    let info = desk.ok("get_app_info", json!({}));
    has(&info, "version platform cpu_threads models_ok models_dir app_data_dir");
    assert_eq!(info["models_ok"], true);
    let settings = desk.ok("get_settings", json!({}));
    has(&settings, SETTINGS);
    assert_eq!(desk.ok("list_races", json!({})), json!([]));
    assert_eq!(desk.ok("get_run_status", json!({})), Value::Null);

    // The folder, before anything happens.
    let folder = desk.ok("scan_folder", json!({ "path": source, "recursive": false }));
    has(&folder, FOLDER);
    assert_eq!((&folder["photo_count"], &folder["name"]), (&json!(4), &json!("2026-09-14 Lommel")));
    assert_eq!(folder["samples"], json!(["a.jpg", "b.jpg", "c.jpg", "d.jpg"]));
    assert_eq!(desk.picture("sample/1").unwrap().0, 220);
    assert!(desk.picture("sample/9").is_none());
    let dropped = desk.ok("scan_folder", json!({ "path": source.join("a.jpg"), "recursive": false }));
    assert_eq!(dropped["path"], folder["path"], "a photo stands for its folder");

    // Sorting.
    let run_id = desk.ok("start_run", json!({ "config": config(&source) }))["run_id"].as_str().unwrap().to_string();
    let (race, reports) = desk.end_of_run();
    has(&race, RACE);
    assert_eq!((&race["state"], &race["total"], &race["sorted"], &race["open"], &race["riders"]), (&json!("done"), &json!(4), &json!(3), &json!(1), &json!(4)), "{race}");
    reports.iter().for_each(|p| has(p, PROGRESS));
    let shown = reports.iter().find(|p| !p["shown"].is_null()).unwrap();
    has(&shown["shown"], "id name status numbers");
    has(&shown["recent"][0], "id name numbers status");
    assert!(desk.picture(&format!("live/{}", shown["shown"]["id"].as_str().unwrap())).unwrap().0 <= 1100);
    assert_eq!(desk.ok("get_run_status", json!({})), Value::Null, "nothing is busy any more");

    // The race on the screen.
    let open = desk.ok("open_race", json!({ "run_id": run_id }));
    has(&open, "race photos failed unlisted_from");
    let all = open["photos"].as_array().unwrap();
    all.iter().for_each(|p| has(p, PHOTO));
    let find = |name: &str| all.iter().find(|p| p["name"] == name).unwrap();
    assert_eq!(find("a.jpg")["numbers"], json!(["33", "34"]));
    has(&find("a.jpg")["candidates"][0], "number score area");
    let output = source.join("Gesorteerd");
    let id = |name: &str| find(name)["id"].as_str().unwrap().to_string();
    for (what, width) in [("thumb", 288), ("view", 1280), ("full", 1280)] {
        assert_eq!(desk.picture(&format!("{what}/{run_id}/{}", id("a.jpg"))).unwrap().0, width, "{what}");
    }
    let plate = desk.picture(&format!("plate/{run_id}/{}/0", id("a.jpg"))).unwrap();
    assert!(plate.0 > 40 && plate.0 <= 560 && plate.0 > plate.1, "{plate:?}");
    assert!(desk.picture(&format!("plate/{run_id}/{}/9", id("a.jpg"))).is_none());
    for wrong in ["thumb/../x", "full/none/1", "view", "", "full/a/b/c"] {
        assert!(desk.picture(wrong).is_none(), "{wrong}");
    }
    assert!(all.iter().any(|p| p["id"] == open["race"]["cover"]));

    // By hand: the unknown photo gets a number, and then it turns out to have none.
    let change = |numbers: Value, seen: bool| desk.ok("set_numbers", json!({ "run_id": run_id, "id": id("d.jpg"), "numbers": numbers, "seen": seen }));
    let c = change(json!(["18", "42"]), true);
    has(&c, "photo race");
    assert_eq!((&c["photo"]["numbers"], &c["photo"]["by"], &c["race"]["open"], &c["race"]["sorted"]), (&json!(["18", "42"]), &json!("manual"), &json!(0), &json!(4)));
    assert!(output.join("18/d.jpg").is_file() && output.join("42/d.jpg").is_file());
    assert_eq!(desk.picture(&format!("full/{run_id}/{}", id("d.jpg"))).unwrap().0, 1600, "found in its new folder");
    let c = change(json!([]), true);
    assert_eq!((&c["photo"]["open"], &c["race"]["open"], &c["race"]["unknown"]), (&json!(false), &json!(0), &json!(1)));
    assert!(!output.join("18").exists());
    assert_eq!(desk.no("set_numbers", json!({ "run_id": run_id, "id": "nonsense", "numbers": [], "seen": true })), "failed");

    // Another start of the app still knows the race.
    drop(desk);
    let desk = Desk::new(&tmp.path().join("app"));
    let races = desk.ok("list_races", json!({}));
    assert_eq!((races[0]["run_id"].as_str().unwrap(), &races[0]["unknown"], &races[0]["reachable"]), (run_id.as_str(), &json!(1), &json!(true)));

    // The folder gets another name, and later its old one back: the race goes along.
    let (old, new) = (tmp.path().join("2026-09-14 Lommel"), tmp.path().join("Zondag, Lommel"));
    for (from, to) in [(&old, &new), (&new, &old)] {
        std::fs::rename(from, to).unwrap();
        assert_eq!(desk.ok("list_races", json!({}))[0]["reachable"], false);
        assert_eq!(desk.no("open_race", json!({ "run_id": run_id })), "no_folder");
        let race = desk.ok("add_race", json!({ "path": to.join("DCIM") }));
        assert_eq!((&race["run_id"], &race["reachable"], &race["name"]), (&json!(run_id), &json!(true), &json!(to.file_name().unwrap().to_str().unwrap())));
        let photos = desk.ok("open_race", json!({ "run_id": run_id }))["photos"].clone();
        assert!(photos.as_array().unwrap().iter().all(|p| desk.picture(&format!("thumb/{run_id}/{}", p["id"].as_str().unwrap())).is_some()));
    }

    // Its photos are not sorted again, whichever folder is chosen.
    for dir in [source.clone(), source.join("Gesorteerd"), source.join("Gesorteerd/33")] {
        let folder = desk.ok("scan_folder", json!({ "path": dir, "recursive": true }));
        assert_eq!((&folder["photo_count"], &folder["race"]), (&json!(0), &json!(source.join("Gesorteerd"))), "{}", dir.display());
    }

    // Everything back, once.
    let undone = desk.ok("undo_run", json!({ "run_id": run_id }));
    has(&undone, "run_id restored removed_copies failed");
    assert_eq!((&undone["restored"], &undone["removed_copies"], &undone["failed"]), (&json!(4), &json!(1), &json!([])));
    for (path, bytes) in &files {
        assert_eq!(std::fs::read(path).unwrap(), *bytes);
    }
    assert_eq!(desk.no("undo_run", json!({ "run_id": run_id })), "undone");
    assert_eq!(desk.ok("list_races", json!({}))[0]["state"], "undone");

    // The photos were read before, so sorting them again is quick.
    let again = desk.ok("scan_folder", json!({ "path": source, "recursive": false }));
    assert_eq!((&again["known"], &again["race"]), (&json!(4), &Value::Null));
    desk.ok("start_run", json!({ "config": config(&source) }));
    let (race, reports) = desk.end_of_run();
    assert_eq!(race["sorted"], 3);
    assert_eq!(reports.iter().map(|p| p["reused"].as_u64().unwrap()).max(), Some(4));

    // It is on the list once; off the list and back on it.
    let second = race["run_id"].clone();
    assert_eq!(desk.ok("list_races", json!({})).as_array().unwrap().len(), 1);
    desk.ok("forget_race", json!({ "run_id": second }));
    assert_eq!(desk.ok("list_races", json!({})).as_array().unwrap().len(), 0);
    assert_eq!(desk.ok("add_race", json!({ "path": source }))["run_id"], second);
    assert_eq!(desk.no("add_race", json!({ "path": tmp.path() })), "no_race");
}

#[test]
fn a_stopped_race_goes_on() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("Oss");
    let files = photos(&source);
    let desk = Desk::new(&tmp.path().join("app"));
    let mut slow = config(&source);
    slow["threads"] = json!(1);
    let run_id = desk.ok("start_run", json!({ "config": slow }))["run_id"].clone();
    assert_eq!(desk.no("start_run", json!({ "config": config(&source) })), "busy");
    assert_eq!(desk.no("open_race", json!({ "run_id": run_id })), "busy");
    assert_eq!(desk.no("forget_race", json!({ "run_id": run_id })), "busy");
    while desk.ok("get_run_status", json!({}))["done"].as_u64().unwrap_or(0) < 1 {
        std::thread::sleep(Duration::from_millis(10));
    }
    desk.ok("cancel_run", json!({}));
    let (race, _) = desk.end_of_run();
    assert_eq!(race["state"], "reading", "{race}");
    assert!((1..4).contains(&race["done"].as_u64().unwrap()) && race["total"] == 4, "{race}");
    assert!(files.keys().all(|p| p.is_file()), "nothing has moved");

    drop(desk);
    let desk = Desk::new(&tmp.path().join("app"));
    assert_eq!(desk.ok("resume_run", json!({ "run_id": run_id }))["run_id"], run_id);
    let (race, reports) = desk.end_of_run();
    assert_eq!((&race["run_id"], &race["state"], &race["sorted"]), (&run_id, &json!("done"), &json!(3)));
    assert!(reports.iter().any(|p| p["reused"].as_u64().unwrap() > 0));
    assert_eq!(desk.no("resume_run", json!({ "run_id": run_id })), "failed", "finished");
}

/// A night of reading is not lost when the photos do not fit in the folders after all.
#[test]
fn what_was_read_stays_when_the_end_goes_wrong() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("Axel");
    let files = photos(&source);
    let in_the_way = source.join("Gesorteerd");
    std::fs::write(&in_the_way, "a file with the name of the folder").unwrap();
    let desk = Desk::new(&tmp.path().join("app"));
    let run_id = desk.ok("start_run", json!({ "config": config(&source) }))["run_id"].clone();
    let e = loop {
        match desk.events.recv_timeout(Duration::from_secs(120)).expect("the run does not end") {
            (EVENT_ERROR, e) => break e,
            (EVENT_FINISHED, race) => panic!("{race}"),
            _ => {}
        }
    };
    assert_eq!((&e["code"], &e["run_id"]), (&json!("failed"), &run_id), "{e}");
    let race = &desk.ok("list_races", json!({}))[0];
    assert_eq!((&race["state"], &race["done"], &race["total"]), (&json!("reading"), &json!(4), &json!(4)), "{race}");
    assert!(files.iter().all(|(path, bytes)| &std::fs::read(path).unwrap() == bytes), "nothing has moved");

    std::fs::remove_file(&in_the_way).unwrap();
    desk.ok("resume_run", json!({ "run_id": run_id }));
    let (race, reports) = desk.end_of_run();
    assert_eq!((&race["state"], &race["sorted"]), (&json!("done"), &json!(3)), "{race}");
    assert!(reports.iter().any(|p| p["phase"] == "recognizing" && p["reused"] == 4), "read again");
}

/// The menu and the window can both ask to close. Whoever comes back first closes the app, so
/// by then the run has to be written down.
#[test]
fn closing_waits_for_the_run() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("Axel");
    photos(&source);
    let desk = Desk::new(&tmp.path().join("app"));
    let mut slow = config(&source);
    slow["threads"] = json!(1);
    let run_id = desk.ok("start_run", json!({ "config": slow }))["run_id"].clone();
    while desk.ok("get_run_status", json!({}))["done"].as_u64().unwrap_or(0) < 1 {
        std::thread::sleep(Duration::from_millis(10));
    }
    let state: &AppState = &desk.app.state::<AppState>();
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                runner::stop_and_wait(state, Duration::from_secs(60));
                assert!(state.race_info(run_id.as_str().unwrap()).unwrap().done > 0, "closed too soon");
            });
        }
    });
}

/// Whoever closes the app while photos are put back does not end up with half a race.
#[test]
fn closing_waits_for_photos_on_their_way() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let desk = Desk::new(&tmp.path().join("app"));
    let state: &AppState = &desk.app.state::<AppState>();
    let putting_back = state.race.lock().unwrap();
    std::thread::scope(|s| {
        let closing = s.spawn(|| runner::stop_and_wait(state, Duration::ZERO));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!closing.is_finished(), "closed too soon");
        drop(putting_back);
    });
}

#[test]
fn what_cannot_be_says_so() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let desk = Desk::new(&tmp.path().join("app"));
    let gone = tmp.path().join("gone");
    assert_eq!(desk.no("scan_folder", json!({ "path": gone, "recursive": false })), "no_folder");
    assert_eq!(desk.no("start_run", json!({ "config": config(&gone) })), "no_folder");
    for command in ["open_race", "undo_run", "resume_run", "forget_race"] {
        assert_eq!(desk.no(command, json!({ "run_id": "20260908-120000-0001" })), "not_found", "{command}");
    }
    let mut s = desk.ok("get_settings", json!({}));
    s["output_subfolder"] = json!("a/b");
    assert_eq!(desk.no("save_settings", json!({ "settings": s })), "bad_name");
    s["output_subfolder"] = json!("Sorted");
    s["theme"] = json!("light");
    assert_eq!(desk.ok("save_settings", json!({ "settings": s }))["output_subfolder"], "Sorted");
    assert_eq!(desk.ok("get_settings", json!({}))["theme"], "light");

    // Web pages from elsewhere get nothing.
    assert!(desk.ask_from("https://example.com", "get_settings", json!({})).is_err());
    desk.ok("ready", json!({}));
    desk.ok("frontend_log", json!({ "level": "info", "message": "hello" }));
    desk.ok("keep_open", json!({}));
}

/// Every text exists in both languages with the same values to fill in, and so does every
/// text that a screen asks for, and one for everything that can go wrong.
#[test]
fn the_texts_are_complete() {
    let js = Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/js");
    let texts = |language: &str| -> BTreeMap<String, String> {
        let file = std::fs::read_to_string(js.join(format!("i18n/{language}.js"))).unwrap();
        file.lines().filter_map(|l| l.strip_prefix("  '")?.split_once("': ").map(|(k, v)| (k.to_string(), v.to_string()))).collect()
    };
    let values = |text: &str| text.split('{').skip(1).filter_map(|v| v.split_once('}').map(|(name, _)| name.to_string())).collect::<BTreeSet<_>>();
    let (nl, en) = (texts("nl"), texts("en"));
    assert!(nl.len() > 300);
    for (a, b) in [(&nl, &en), (&en, &nl)] {
        for (key, text) in a {
            // "1 uur, 2 uur" is "1 hour, 2 hours": the text for one may be in one language only.
            match b.get(key) {
                Some(other) => assert_eq!(values(text), values(other), "{key}"),
                None => assert!(key.ends_with(".one"), "{key} is there in one language only"),
            }
        }
    }
    for dir in [js.clone(), js.join("screens"), js.join("dialogs")] {
        for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "js")) {
            let code = std::fs::read_to_string(&path).unwrap();
            for (i, _) in code.match_indices("t('") {
                let word = code[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "_$.".contains(c));
                let Some((key, rest)) = code[i + 3..].split_once('\'') else { continue };
                if !word && rest.starts_with([')', ',']) {
                    assert!(nl.contains_key(key), "{}: no text {key}", path.display());
                }
            }
        }
    }
    for file in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let code = std::fs::read_to_string(file.unwrap().path()).unwrap();
        for failure in code.split("Failure::new(\"").skip(1).filter_map(|f| f.split('"').next()).chain(["no_room", "no_room_riders"]) {
            assert!(nl.contains_key(&format!("error.{failure}")), "no text for {failure}");
        }
    }
}

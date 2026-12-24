//! The app in an ordinary browser, to work on the screens: the real commands, the real
//! networks and real photos, without the window.
//!
//! ```bash
//! cargo run --profile ci -p mx-sorter --example browser -- 8765 "/folder/with photos"
//! ```
//!
//! Then open http://localhost:8765. The folder is the answer to every "choose a folder"; add
//! `?pick=/another/folder` to the address for another one. Settings and races are kept in
//! `target/browser` (or `$MXSORT_CONFIG_DIR`), so those of the real app stay as they are.
//! Only programs on this computer can reach it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mx_sorter_lib::{build_app, init_logging, picture, AppState};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Listener, Manager, WebviewWindow, WebviewWindowBuilder};

/// What Tauri puts in a page, as far as `js/backend.js` uses it.
const BRIDGE: &str = r#"
const folder = new URLSearchParams(location.search).get('pick') ?? document.currentScript.dataset.pick;
const events = new EventSource('/events');
window.__TAURI__ = {
  core: {
    async invoke(command, args = {}) {
      if (command === 'pick_folder') return folder;
      const r = await fetch('/invoke/' + command, { method: 'POST', body: JSON.stringify(args) });
      const answer = await r.json();
      if (r.ok) return answer;
      throw answer;
    },
    convertFileSrc: (path, protocol) => '/' + protocol + '/' + encodeURIComponent(path),
  },
  event: {
    async listen(name, f) {
      const on = (e) => f({ event: name, payload: JSON.parse(e.data) });
      events.addEventListener(name, on);
      return () => events.removeEventListener(name, on);
    },
  },
  webview: { getCurrentWebview: () => ({ onDragDropEvent: async (f) => { window.dropFolder = (path) => f({ payload: { type: 'drop', paths: [path] } }); return () => {}; } }) },
};
"#;

type Listeners = Arc<Mutex<Vec<Sender<String>>>>;

struct Desk {
    window: WebviewWindow<MockRuntime>,
    frontend: PathBuf,
    csp: String,
    pick: String,
    listeners: Listeners,
}

fn main() {
    init_logging();
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(8765);
    let pick = args.next().unwrap_or_default();
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("MXSORT_CONFIG_DIR").is_none() {
        std::env::set_var("MXSORT_CONFIG_DIR", here.join("../../target/browser"));
    }
    let config: serde_json::Value = serde_json::from_slice(&std::fs::read(here.join("tauri.conf.json")).expect("tauri.conf.json")).expect("JSON");

    let mut app = build_app(mock_builder()).build(mock_context(noop_assets())).expect("the app");
    #[allow(deprecated)]
    app.run_iteration(|_, _| {});
    let window = WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("the window");
    let listeners: Listeners = Arc::default();
    for name in ["run://progress", "run://finished", "run://error", "undo://progress", "app://closing"] {
        let listeners = listeners.clone();
        app.listen_any(name, move |e| {
            let message = format!("event: {name}\ndata: {}\n\n", e.payload());
            listeners.lock().unwrap().retain(|l| l.send(message.clone()).is_ok());
        });
    }
    let desk = Arc::new(Desk {
        window,
        frontend: here.join("../frontend"),
        csp: config["app"]["security"]["csp"].as_str().unwrap_or_default().to_string(),
        pick,
        listeners,
    });

    let server = TcpListener::bind(("127.0.0.1", port)).expect("the port is taken");
    println!("http://localhost:{port}");
    std::thread::spawn(move || {
        for client in server.incoming().flatten() {
            let desk = desk.clone();
            std::thread::spawn(move || {
                let _ = serve(&desk, client);
            });
        }
    });
    loop {
        #[allow(deprecated)]
        app.run_iteration(|_, _| {});
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn serve(desk: &Desk, client: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(client.try_clone()?);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let (method, target) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or("/").to_string());
        let (mut length, mut host) = (0, String::new());
        loop {
            let mut header = String::new();
            reader.read_line(&mut header)?;
            let Some((name, value)) = header.trim_end().split_once(':') else { break };
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "host" => host = value.trim().to_string(),
                _ => {}
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        // Another name for this computer may be a web page from elsewhere.
        if !host.starts_with("localhost:") && !host.starts_with("127.0.0.1:") {
            return reply(&client, 403, "text/plain", "", b"only from this computer");
        }
        let path = target.split('?').next().unwrap_or("/");
        match (method.as_str(), path) {
            ("GET", "/events") => return events(desk, client),
            ("GET", "/bridge.js") => reply(&client, 200, "text/javascript", "", BRIDGE.as_bytes())?,
            ("GET", _) if path.starts_with("/photo/") => {
                let r = picture(&desk.window.state::<AppState>(), &path["/photo/".len()..]);
                reply(&client, r.status().as_u16(), "image/jpeg", "Cache-Control: max-age=60\r\n", r.body())?;
            }
            ("POST", _) if path.starts_with("/invoke/") => {
                let (code, answer) = invoke(desk, &path["/invoke/".len()..], &body);
                reply(&client, code, "application/json", "", answer.to_string().as_bytes())?;
            }
            _ => file(desk, &client, path)?,
        }
    }
}

fn reply(mut to: &TcpStream, code: u16, kind: &str, more: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!("HTTP/1.1 {code} .\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{more}\r\n", body.len());
    to.write_all(&[head.as_bytes(), body].concat())
}

fn invoke(desk: &Desk, command: &str, body: &[u8]) -> (u16, serde_json::Value) {
    // Nothing on the screen of whoever is working here.
    if matches!(command, "open_folder" | "show_photo" | "quit") {
        log::info!("{command} {}", String::from_utf8_lossy(body));
        return (200, serde_json::Value::Null);
    }
    let request = InvokeRequest {
        cmd: command.to_string(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }.parse().unwrap(),
        body: InvokeBody::Json(serde_json::from_slice(body).unwrap_or_default()),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    match get_ipc_response(&desk.window, request) {
        Ok(answer) => (200, answer.deserialize().unwrap_or_default()),
        Err(e) => (400, e),
    }
}

fn events(desk: &Desk, mut client: TcpStream) -> std::io::Result<()> {
    let (tx, rx) = channel();
    desk.listeners.lock().unwrap().push(tx);
    client.write_all(b"HTTP/1.1 200 .\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\n")?;
    for message in rx {
        client.write_all(message.as_bytes())?;
    }
    Ok(())
}

fn file(desk: &Desk, client: &TcpStream, path: &str) -> std::io::Result<()> {
    let name = if path == "/" { "index.html" } else { &path[1..] };
    let found = if name.split('/').any(|p| p == "..") { None } else { std::fs::read(desk.frontend.join(name)).ok() };
    let Some(mut body) = found else { return reply(client, 404, "text/plain", "", b"not here") };
    let kind = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    };
    if name == "index.html" {
        let bridge = format!("<head><script src=\"/bridge.js\" data-pick=\"{}\"></script>", desk.pick.replace('"', "&quot;"));
        body = String::from_utf8_lossy(&body).replacen("<head>", &bridge, 1).into_bytes();
    }
    reply(client, 200, kind, &format!("Cache-Control: no-store\r\nContent-Security-Policy: {}\r\n", desk.csp), &body)
}

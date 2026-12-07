use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use tauri::{command, State};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub struct LiveServer {
    server: Arc<Server>,
    handle: Option<JoinHandle<()>>,
    port: u16,
    root: PathBuf,
    version: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
}

pub type LiveState = Mutex<Option<LiveServer>>;

fn no_store() -> Header {
    Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).unwrap()
}

fn content_type(v: &str) -> Header {
    Header::from_bytes(&b"Content-Type"[..], v.as_bytes()).unwrap()
}

fn mime(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "wasm" => "application/wasm",
        "map" => "application/json; charset=utf-8",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const SNIPPET: &str = "<script>(function(){var v=null;function t(){if(document.hidden)return;fetch('/__fasditor/v',{cache:'no-store'}).then(function(r){return r.text()}).then(function(x){if(v===null)v=x;else if(x!==v)location.reload()}).catch(function(){})}setInterval(t,1000)})()</script>";

fn inject_html(text: &str) -> String {
    let lower = text.to_lowercase();
    if let Some(idx) = lower.rfind("</body>") {
        let mut out = String::with_capacity(text.len() + SNIPPET.len());
        out.push_str(&text[..idx]);
        out.push_str(SNIPPET);
        out.push_str(&text[idx..]);
        out
    } else {
        let mut out = String::with_capacity(text.len() + SNIPPET.len());
        out.push_str(text);
        out.push_str(SNIPPET);
        out
    }
}

fn listing(dir: &Path) -> String {
    let mut items: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            items.push(name);
        }
    }
    items.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    let mut html = String::from("<!doctype html><meta charset=utf-8><title>Index</title><ul>");
    for name in items {
        html.push_str(&format!("<li><a href=\"{}\">{}</a>", escape(&name), escape(&name)));
    }
    html.push_str("</ul>");
    html
}

fn handle(req: Request, root: &Path, port: u16, version: &Arc<AtomicU64>) {
    let method = req.method();
    if method != &Method::Get && method != &Method::Head {
        let _ = req.respond(Response::empty(StatusCode(405)).with_header(no_store()));
        return;
    }

    let host_ok = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| {
            let v = h.value.as_str();
            v == format!("127.0.0.1:{}", port) || v == format!("localhost:{}", port)
        })
        .unwrap_or(false);
    if !host_ok {
        let _ = req.respond(Response::empty(StatusCode(403)).with_header(no_store()));
        return;
    }

    let raw = req.url().split('?').next().unwrap_or("/").to_string();
    let decoded = match percent_encoding::percent_decode_str(&raw).decode_utf8() {
        Ok(s) => s.to_string(),
        Err(_) => {
            let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
            return;
        }
    };

    if decoded == "/__fasditor/v" {
        let body = version.load(Ordering::SeqCst).to_string();
        let _ = req.respond(
            Response::from_string(body)
                .with_header(no_store())
                .with_header(content_type("text/plain; charset=utf-8")),
        );
        return;
    }

    if decoded.contains('\0') || decoded.contains('\\') || decoded.contains(':') {
        let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
        return;
    }
    for seg in decoded.split('/') {
        if seg.starts_with('.') {
            let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
            return;
        }
    }

    let rel = decoded.trim_start_matches('/');
    let full = root.join(rel);
    let canon = match fs::canonicalize(&full) {
        Ok(c) => c,
        Err(_) => {
            let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
            return;
        }
    };
    if !canon.starts_with(root) {
        let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
        return;
    }

    let meta = match fs::metadata(&canon) {
        Ok(m) => m,
        Err(_) => {
            let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
            return;
        }
    };

    if meta.is_dir() {
        if !decoded.ends_with('/') {
            let loc = format!("{}/", decoded);
            let h = Header::from_bytes(&b"Location"[..], loc.as_bytes()).unwrap();
            let _ = req.respond(Response::empty(StatusCode(301)).with_header(h).with_header(no_store()));
            return;
        }
        let index = canon.join("index.html");
        if index.is_file() {
            serve_file(req, &index, port);
        } else {
            let body = listing(&canon);
            let _ = req.respond(
                Response::from_string(body)
                    .with_header(no_store())
                    .with_header(content_type("text/html; charset=utf-8")),
            );
        }
        return;
    }

    if meta.is_file() {
        serve_file(req, &canon, port);
    } else {
        let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
    }
}

fn serve_file(req: Request, path: &Path, _port: u16) {
    let ct = mime(path);
    let is_html = matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str(),
        "html" | "htm"
    );
    if req.method() == &Method::Head {
        let _ = req.respond(Response::from_string("").with_header(no_store()).with_header(content_type(ct)));
        return;
    }
    if is_html {
        if let Ok(mut f) = fs::File::open(path) {
            let mut buf = String::new();
            if f.read_to_string(&mut buf).is_ok() {
                let injected = inject_html(&buf);
                let _ = req.respond(
                    Response::from_string(injected)
                        .with_header(no_store())
                        .with_header(content_type(ct)),
                );
                return;
            }
        }
    }
    match fs::File::open(path) {
        Ok(f) => {
            let _ = req.respond(Response::from_file(f).with_header(no_store()).with_header(content_type(ct)));
        }
        Err(_) => {
            let _ = req.respond(Response::empty(StatusCode(404)).with_header(no_store()));
        }
    }
}

pub fn start(state: &LiveState, root: String) -> Result<u16, String> {
    let mut guard = state.lock().map_err(|e| e.to_string())?;
    if let Some(s) = guard.as_ref() {
        return Ok(s.port);
    }
    let canon = fs::canonicalize(&root).map_err(|e| e.to_string())?;
    if !canon.is_dir() {
        return Err("Not a directory".into());
    }

    let mut server = None;
    let mut port = 0u16;
    for p in 5500u16..=5510 {
        if let Ok(s) = Server::http(("127.0.0.1", p)) {
            server = Some(Arc::new(s));
            port = p;
            break;
        }
    }
    if server.is_none() {
        if let Ok(s) = Server::http(("127.0.0.1", 0)) {
            let actual = s.server_addr().to_ip().ok_or("no addr")?.port();
            server = Some(Arc::new(s));
            port = actual;
        }
    }
    let server = server.ok_or("Failed to bind")?;
    let running = Arc::new(AtomicBool::new(true));
    let version = Arc::new(AtomicU64::new(0));
    let s2 = server.clone();
    let r2 = running.clone();
    let v2 = version.clone();
    let root2 = canon.clone();
    let handle = thread::spawn(move || {
        while r2.load(Ordering::SeqCst) {
            match s2.recv() {
                Ok(req) => handle(req, &root2, port, &v2),
                Err(_) => break,
            }
        }
    });
    *guard = Some(LiveServer {
        server,
        handle: Some(handle),
        port,
        root: canon,
        version,
        running,
    });
    Ok(port)
}

pub fn stop(state: &LiveState) {
    let mut guard = match state.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some(mut s) = guard.take() {
        s.running.store(false, Ordering::SeqCst);
        s.server.unblock();
        if let Some(h) = s.handle.take() {
            let _ = h.join();
        }
    }
}

pub fn reload(state: &LiveState, saved_path: String) {
    let guard = match state.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some(s) = guard.as_ref() {
        if !s.running.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(c) = fs::canonicalize(&saved_path) {
            if c.starts_with(&s.root) {
                s.version.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
}

pub fn status(state: &LiveState) -> (bool, u16) {
    let guard = match state.lock() {
        Ok(g) => g,
        Err(_) => return (false, 0),
    };
    match guard.as_ref() {
        Some(s) => (s.running.load(Ordering::SeqCst), s.port),
        None => (false, 0),
    }
}

#[command]
pub fn live_server_start(state: State<LiveState>, root: String) -> Result<u16, String> {
    start(&state, root)
}

#[command]
pub fn live_server_stop(state: State<LiveState>) {
    stop(&state);
}

#[command]
pub fn live_server_reload(state: State<LiveState>, saved_path: String) {
    reload(&state, saved_path);
}

#[command]
pub fn live_server_status(state: State<LiveState>) -> (bool, u16) {
    status(&state)
}
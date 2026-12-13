//! Live server: on-demand static file serving for the project folder.
//!
//! Bound to 127.0.0.1 only; started and stopped from the status bar play
//! button. There is no file watcher (AGENTS.md section 8): a save counter
//! bumped by the editor on each in-editor save drives browser reload
//! through a small script injected into served HTML. The safety rules from
//! section 7 are enforced in `handle`/`resolve` below.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server};

pub const PORT: u16 = 5500;

/// HTML at or below this size gets the reload script injected; larger
/// files are served untouched so memory stays bounded.
const INJECT_MAX_BYTES: u64 = 1_048_576;
const VERSION_PATH: &str = "/__fasditor_version";
const RELOAD_SCRIPT: &str = concat!(
    "<script>(function(){var v=null;setInterval(function(){",
    "fetch('/__fasditor_version').then(function(r){return r.text();})",
    ".then(function(t){if(v===null){v=t;}else if(t!==v){location.reload();}})",
    ".catch(function(){});},1000);})();</script>"
);

pub struct LiveServer {
    pub port: u16,
    version: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl LiveServer {
    /// Binds 127.0.0.1:5500 now (so failures report immediately, before any
    /// thread exists) and starts the serving thread. `Err` is a short
    /// user-facing message.
    pub fn start(root: &Path) -> Result<LiveServer, String> {
        let root =
            fs::canonicalize(root).map_err(|_| format!("Can't serve {}.", root.display()))?;
        let server = Server::http(("127.0.0.1", PORT))
            .map_err(|_| format!("Port {PORT} is already in use."))?;
        let version = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_version = version.clone();
        let thread_stop = stop.clone();
        std::thread::spawn(move || serve_loop(server, root, thread_version, thread_stop));
        Ok(LiveServer {
            port: PORT,
            version,
            stop,
        })
    }

    /// Called after every successful in-editor save.
    pub fn bump(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    /// The serving thread exits within one `recv_timeout` tick and drops
    /// the socket; nothing remains running after that.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn serve_loop(server: Server, root: PathBuf, version: Arc<AtomicU64>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match server.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(request)) => handle(request, &root, &version),
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

enum Body {
    File(PathBuf),
    Data(Vec<u8>),
}

fn handle(request: Request, root: &Path, version: &AtomicU64) {
    let head = matches!(request.method(), Method::Head);
    if !matches!(request.method(), Method::Get | Method::Head) {
        respond(
            request,
            405,
            "text/plain; charset=utf-8",
            Body::Data(b"Method Not Allowed".to_vec()),
            head,
        );
        return;
    }
    if !host_is_localhost(&request) {
        respond(
            request,
            403,
            "text/plain; charset=utf-8",
            Body::Data(b"Forbidden".to_vec()),
            head,
        );
        return;
    }
    let raw_path = request.url().split('?').next().unwrap_or("/");
    if raw_path == VERSION_PATH {
        let text = version.load(Ordering::SeqCst).to_string();
        respond(
            request,
            200,
            "text/plain; charset=utf-8",
            Body::Data(text.into_bytes()),
            head,
        );
        return;
    }
    let Some(path) = resolve(root, raw_path) else {
        respond(
            request,
            404,
            "text/plain; charset=utf-8",
            Body::Data(b"Not Found".to_vec()),
            head,
        );
        return;
    };
    let mime = mime_of(&path);
    let is_html = mime.starts_with("text/html");
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if is_html && size <= INJECT_MAX_BYTES {
        match fs::read(&path) {
            Ok(bytes) => respond(request, 200, mime, Body::Data(inject_script(&bytes)), head),
            Err(_) => respond(
                request,
                500,
                "text/plain; charset=utf-8",
                Body::Data(b"Internal Server Error".to_vec()),
                head,
            ),
        }
    } else {
        respond(request, 200, mime, Body::File(path), head);
    }
}

fn respond(request: Request, status: u16, content_type: &str, body: Body, head: bool) {
    let content_type_header =
        Header::from_bytes(b"Content-Type" as &[u8], content_type.as_bytes()).ok();
    if head {
        // tiny_http would still send a body, so HEAD gets headers only.
        let length = match &body {
            Body::File(path) => fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            Body::Data(data) => data.len() as u64,
        };
        let mut response = Response::empty(status);
        if let Some(header) = content_type_header {
            response = response.with_header(header);
        }
        if let Ok(header) =
            Header::from_bytes(b"Content-Length" as &[u8], length.to_string().as_bytes())
        {
            response = response.with_header(header);
        }
        let _ = request.respond(response);
        return;
    }
    match body {
        Body::Data(data) => {
            let mut response = Response::from_data(data).with_status_code(status);
            if let Some(header) = content_type_header {
                response = response.with_header(header);
            }
            let _ = request.respond(response);
        }
        Body::File(path) => match fs::File::open(&path) {
            Ok(file) => {
                let mut response = Response::from_file(file).with_status_code(status);
                if let Some(header) = content_type_header {
                    response = response.with_header(header);
                }
                let _ = request.respond(response);
            }
            Err(_) => {
                let _ = request.respond(Response::empty(500));
            }
        },
    }
}

/// The Host header must be localhost (AGENTS.md section 7); anything else
/// (a browser on another machine pointing at us, a stray DNS name) is 403.
fn host_is_localhost(request: &Request) -> bool {
    let Some(value) = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("host"))
        .map(|h| h.value.to_string())
    else {
        return false;
    };
    let value = value.trim().to_ascii_lowercase();
    let host = if let Some(rest) = value.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        value.split(':').next().unwrap_or("")
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

/// Maps a request path to a real file under `root` (already canonical),
/// or None for anything unsafe or missing: percent-decoding happens here,
/// `..` and dotfile segments are rejected, directories serve index.html,
/// and the canonical result must still be inside the root so symlinks
/// cannot escape it.
fn resolve(root: &Path, raw_path: &str) -> Option<PathBuf> {
    let decoded = String::from_utf8(percent_decode(raw_path)?).ok()?;
    if decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    let mut candidate = root.to_path_buf();
    for segment in decoded.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment.starts_with('.') {
            return None;
        }
        candidate.push(segment);
    }
    if candidate.is_dir() {
        candidate.push("index.html");
    }
    if !candidate.is_file() {
        return None;
    }
    let canonical = fs::canonicalize(&candidate).ok()?;
    canonical.starts_with(root).then_some(canonical)
}

fn percent_decode(raw: &str) -> Option<Vec<u8>> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            out.push(hex_val(bytes[i + 1])? * 16 + hex_val(bytes[i + 2])?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn inject_script(bytes: &[u8]) -> Vec<u8> {
    let script = RELOAD_SCRIPT.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    match find_subslice(&lower, b"</body>") {
        Some(pos) => {
            let mut out = Vec::with_capacity(bytes.len() + script.len());
            out.extend_from_slice(&bytes[..pos]);
            out.extend_from_slice(script);
            out.extend_from_slice(&bytes[pos..]);
            out
        }
        None => {
            let mut out = bytes.to_vec();
            out.extend_from_slice(script);
            out
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn mime_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decodes_and_rejects_bad_escapes() {
        assert_eq!(percent_decode("/a%20b/%2e%2e/x").unwrap(), b"/a b/../x");
        assert_eq!(percent_decode("/plain").unwrap(), b"/plain");
        assert!(percent_decode("/bad%2").is_none());
        assert!(percent_decode("/bad%zz").is_none());
    }

    #[test]
    fn resolution_rejects_traversal_and_dotfiles() {
        let root = std::env::temp_dir().join(format!("fasditor-live-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("index.html"), "hi").unwrap();
        fs::write(root.join("sub/page.html"), "page").unwrap();
        fs::write(root.join(".secret"), "no").unwrap();
        let root = fs::canonicalize(&root).unwrap();

        assert_eq!(resolve(&root, "/").unwrap(), root.join("index.html"));
        assert_eq!(
            resolve(&root, "/sub/page.html").unwrap(),
            root.join("sub/page.html")
        );
        assert!(resolve(&root, "/../index.html").is_none());
        assert!(resolve(&root, "/%2e%2e/index.html").is_none());
        assert!(resolve(&root, "/.secret").is_none());
        assert!(resolve(&root, "/sub/../index.html").is_none());
        assert!(resolve(&root, "/missing.html").is_none());
        assert!(resolve(&root, "/sub/").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn injects_before_body_close_case_insensitively() {
        let out = inject_script(b"<HTML><BODY>x</BODY></HTML>");
        let text = String::from_utf8(out).unwrap();
        let script_at = text.find(RELOAD_SCRIPT).unwrap();
        assert!(script_at < text.find("</BODY>").unwrap());
        assert!(
            String::from_utf8(inject_script(b"no body here"))
                .unwrap()
                .ends_with(RELOAD_SCRIPT)
        );
    }

    #[test]
    fn mime_types_cover_common_web_files() {
        assert_eq!(mime_of(Path::new("a.html")), "text/html; charset=utf-8");
        assert_eq!(mime_of(Path::new("a.CSS")), "text/css; charset=utf-8");
        assert_eq!(mime_of(Path::new("a.bin")), "application/octet-stream");
        assert_eq!(mime_of(Path::new("noext")), "application/octet-stream");
    }
}

//! The monitor HTTP layer: raw `std::net`, one request per connection. Each path has its methods
//! (`allowed`); PUT and POST carry a JSON body capped at 4 KiB (`MAX_BODY`), read within the head
//! deadline. Board pages and the hub API exist only when serve opened a hub (`Ctx.hub`). Nothing
//! here writes to stdout, and no request is logged.

use dtech_aidlc_core::{home, hub, util};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// CFG-010.
const MAX_CONNECTIONS: usize = 16;
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: usize = 4096;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const DRAIN_BYTES: usize = 1024 * 1024;
const DRAIN_TIME: Duration = Duration::from_secs(1);

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

const INDEX: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const APP_CSS: &str = include_str!("assets/app.css");
const HUB_JS: &str = include_str!("assets/hub.js");
/// Vendored Chart.js 4.6.2, unchanged bytes of `dist/chart.umd.min.js` from `npm pack chart.js@4.6.2`.
/// sha256 3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113.
/// Update by hand at each release: check `npm view chart.js version` and the GitHub advisories, re-vendor with
/// `npm pack chart.js@X` in an empty dir (run nothing from it), then update this comment, the sha256 and the banner
/// in `assets_are_csp_safe`.
const CHART_JS: &str = include_str!("assets/chart.umd.min.js");

pub struct Response {
    status: u16,
    content_type: &'static str,
    body: String,
    allow: Option<&'static str>,
    www_authenticate: bool,
    /// Read and discard the unread request bytes (bounded) so the reply is delivered.
    /// Runs for every error reply except 408/503 (wider than IF-018/CFG-010's refused-method
    /// case); measured bound is about 1 MiB or 1 s, whichever comes first (DRAIN_BYTES/DRAIN_TIME).
    drain: bool,
}

impl Response {
    fn ok(content_type: &'static str, body: String) -> Response {
        Response {
            status: 200,
            content_type,
            body,
            allow: None,
            www_authenticate: false,
            drain: false,
        }
    }

    fn err(status: u16, code: &str) -> Response {
        Response {
            status,
            content_type: "application/json",
            body: format!("{{\"error\":\"{code}\"}}"),
            allow: (status == 405).then_some("GET"),
            www_authenticate: status == 401,
            drain: !matches!(status, 408 | 503),
        }
    }

    fn json(v: serde_json::Value) -> Response {
        Response::ok("application/json", v.to_string())
    }

    /// `{"error":"invalid_field","field":"<f>"}`.
    fn field_err(status: u16, field: &str) -> Response {
        let mut r = Response::err(status, "invalid_field");
        r.body = serde_json::json!({"error": "invalid_field", "field": field}).to_string();
        r
    }
}

fn not_allowed(allow: &'static str) -> Response {
    let mut r = Response::err(405, "method_not_allowed");
    r.allow = Some(allow);
    r
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn write_response(s: &mut TcpStream, r: &Response) {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: {CSP}\r\n",
        r.status,
        reason(r.status),
        r.content_type,
        r.body.len()
    );
    if let Some(v) = r.allow {
        head.push_str(&format!("Allow: {v}\r\n"));
    }
    if r.www_authenticate {
        head.push_str("WWW-Authenticate: Bearer\r\n");
    }
    head.push_str("\r\n");
    head.push_str(&r.body);
    let _ = s.write_all(head.as_bytes());
    let _ = s.flush();
}

/// Constant-time token comparison: lengths first (public), then an XOR fold of every byte.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut fold = 0u8;
    for (x, y) in a.iter().zip(b) {
        fold |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(fold) == 0
}

/// Panic guard (ADR-032 row 14): a panicking handler answers 500 `internal_error`.
pub fn guarded<F: FnOnce() -> Response>(f: F) -> Response {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Response::err(500, "internal_error"))
}

/// Releases the connection slot when dropped, also on a panic.
struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Ctx {
    home: PathBuf,
    port: u16,
    /// The hub resolved once at startup; `None` is Mode 1.
    hub: Option<home::Root>,
}

/// Accept loop. Never returns; the process ends on a signal.
pub fn serve(listener: TcpListener, home: PathBuf, hub: Option<home::Root>) -> ! {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let ctx = Arc::new(Ctx { home, port, hub });
    let slots = Arc::new(AtomicUsize::new(0));
    loop {
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        if slots.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            slots.fetch_sub(1, Ordering::SeqCst);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            write_response(&mut stream, &Response::err(503, "busy"));
            continue;
        }
        let slot = Slot(slots.clone());
        let ctx = ctx.clone();
        // A failed spawn drops the closure, and with it the slot.
        let _ = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            handle(stream, &ctx);
        });
    }
}

fn handle(mut s: TcpStream, ctx: &Ctx) {
    let _ = s.set_write_timeout(Some(WRITE_TIMEOUT));
    let resp = match guarded(|| process(&mut s, ctx)) {
        r if r.status == 0 => return,
        r => r,
    };
    write_response(&mut s, &resp);
    if resp.drain {
        let _ = s.shutdown(Shutdown::Write);
        drain(&mut s);
    }
}

fn drain(s: &mut TcpStream) {
    let start = Instant::now();
    let mut left = DRAIN_BYTES;
    let mut buf = [0u8; 16 * 1024];
    while left > 0 {
        let Some(rest) = DRAIN_TIME.checked_sub(start.elapsed()) else {
            break;
        };
        if s.set_read_timeout(Some(rest.max(Duration::from_millis(1))))
            .is_err()
        {
            break;
        }
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    // Windows reports a read timeout as TimedOut, Unix as WouldBlock.
    matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
}

enum Head {
    /// The head without its `\r\n\r\n`, and any bytes already read past it.
    Complete(Vec<u8>, Vec<u8>),
    Timeout,
    TooLarge,
    Closed,
}

fn read_head(s: &mut TcpStream, start: Instant) -> Head {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return if i + 4 > MAX_HEAD {
                Head::TooLarge
            } else {
                let extra = buf.split_off(i + 4);
                buf.truncate(i);
                Head::Complete(buf, extra)
            };
        }
        if buf.len() >= MAX_HEAD + 3 {
            return Head::TooLarge;
        }
        let Some(rest) = HEAD_DEADLINE.checked_sub(start.elapsed()) else {
            return Head::Timeout;
        };
        if s.set_read_timeout(Some(rest.max(Duration::from_millis(1))))
            .is_err()
        {
            return Head::Closed;
        }
        match s.read(&mut chunk) {
            Ok(0) => return Head::Closed,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if is_timeout(&e) => return Head::Timeout,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Head::Closed,
        }
    }
}

/// Status 0 means "close without a reply" (the peer went away before a full head).
fn silent() -> Response {
    let mut r = Response::err(500, "internal_error");
    r.status = 0;
    r
}

fn bad() -> Response {
    Response::err(400, "bad_request")
}

/// `Some(n)` when the head is a PUT or POST with exactly one `Content-Length` in `1..=MAX_BODY`.
/// Everything else is left to `route`, the single place for the rules.
fn body_len(head: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(head).ok()?;
    if !text.starts_with("PUT ") && !text.starts_with("POST ") {
        return None;
    }
    let lens: Vec<&str> = text
        .split("\r\n")
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.trim_matches(|c| c == ' ' || c == '\t'))
        .collect();
    match lens[..] {
        [v] => v.parse().ok().filter(|n| (1..=MAX_BODY).contains(n)),
        _ => None,
    }
}

fn process(s: &mut TcpStream, ctx: &Ctx) -> Response {
    let start = Instant::now();
    let (head, mut body) = match read_head(s, start) {
        Head::Complete(h, extra) => (h, extra),
        Head::Timeout => return Response::err(408, "request_timeout"),
        Head::TooLarge => return Response::err(431, "header_too_large"),
        Head::Closed => return silent(),
    };
    match body_len(&head) {
        Some(n) => {
            let mut chunk = [0u8; 2048];
            while body.len() < n {
                let Some(rest) = HEAD_DEADLINE.checked_sub(start.elapsed()) else {
                    return Response::err(408, "request_timeout");
                };
                if s.set_read_timeout(Some(rest.max(Duration::from_millis(1)))).is_err() {
                    return silent();
                }
                match s.read(&mut chunk[..(n - body.len()).min(2048)]) {
                    Ok(0) => return silent(),
                    Ok(k) => body.extend_from_slice(&chunk[..k]),
                    Err(e) if is_timeout(&e) => return Response::err(408, "request_timeout"),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => return silent(),
                }
            }
        }
        None => body.clear(),
    }
    route(&head, &body, ctx)
}

fn route(head: &[u8], body: &[u8], ctx: &Ctx) -> Response {
    // Row 3: ASCII only, no control bytes (CR and LF only as the CRLF line ends).
    if head
        .iter()
        .any(|&b| b >= 0x80 || b == 0x7f || (b < 0x20 && !matches!(b, b'\r' | b'\n' | b'\t')))
    {
        return bad();
    }
    let Ok(text) = std::str::from_utf8(head) else {
        return bad();
    };
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = request_line.split(' ').collect();
    let [method, target, version] = parts[..] else {
        return bad();
    };
    if method.is_empty()
        || !method
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        || !target.starts_with('/')
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || request_line.contains(['\r', '\n'])
    {
        return bad();
    }
    let mut headers: Vec<(String, &str)> = Vec::new();
    for line in lines {
        if line.contains(['\r', '\n']) {
            return bad();
        }
        let Some((name, value)) = line.split_once(':') else {
            return bad();
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
            return bad();
        }
        // RFC 9110 OWS (space/tab) around a field value is stripped, so a trailing space
        // after the bearer token is accepted; the token itself is compared exactly (IF-018).
        headers.push((
            name.to_ascii_lowercase(),
            value.trim_matches(|c| c == ' ' || c == '\t'),
        ));
    }
    // Row 4: the method table; anything else is 405 with `Allow`. Only a PUT or POST body is
    // read (the drain delivers other replies).
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    let allow = allowed(path);
    if !allow.split(", ").any(|m| m == method) {
        return not_allowed(allow);
    }
    let (put, post) = (method == "PUT", method == "POST");
    let all = |name: &str| -> Vec<&str> {
        headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| *v)
            .collect()
    };
    // Row 5. A GET carries no body; a PUT or POST at most one `Content-Length`.
    let hosts = all("host");
    let lens = all("content-length");
    if hosts.len() > 1
        || !all("transfer-encoding").is_empty()
        || (method == "GET" && lens.iter().any(|v| *v != "0"))
        || ((put || post) && lens.len() > 1)
    {
        return bad();
    }
    // Row 6.
    if hosts.first().copied() != Some(format!("127.0.0.1:{}", ctx.port).as_str()) {
        return Response::err(421, "host_rejected");
    }
    // Row 7.
    let origin = format!("http://127.0.0.1:{}", ctx.port);
    if all("origin").iter().any(|v| *v != origin)
        || all("sec-fetch-site")
            .iter()
            .any(|v| !matches!(*v, "same-origin" | "none"))
    {
        return Response::err(403, "origin_rejected");
    }
    // A PUT or POST must also carry exactly one Origin, ours.
    if (put || post) && all("origin")[..] != [origin.as_str()] {
        return Response::err(403, "origin_rejected");
    }
    // Row 8: exact raw target, no percent-decoding, query only on /api/events and /api/usage.
    match (path, query) {
        ("/" | "/monitor" | "/settings", None) => {
            return Response::ok("text/html; charset=utf-8", INDEX.to_owned())
        }
        ("/app.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", APP_JS.to_owned())
        }
        ("/chart.umd.min.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", CHART_JS.to_owned())
        }
        ("/app.css", None) => return Response::ok("text/css; charset=utf-8", APP_CSS.to_owned()),
        ("/hub.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", HUB_JS.to_owned())
        }
        ("/api/events" | "/api/usage" | "/api/settings/access" | "/api/settings/registry" | "/api/app", _) => {}
        (p, None) if ctx.hub.is_some() && board_page(p) => {
            return Response::ok("text/html; charset=utf-8", INDEX.to_owned())
        }
        (p, _) if ctx.hub.is_some() && hub_api(p) => {}
        _ => return Response::err(404, "not_found"),
    }
    // Row 9: exactly one `Authorization: Bearer <token>`, checked against the token file on
    // every request, so a rotate takes effect at once.
    let Ok(token) = home::token(&ctx.home) else {
        return Response::err(503, "token_unavailable");
    };
    let auth = all("authorization");
    let presented = match auth[..] {
        [one] => one.strip_prefix("Bearer "),
        _ => None,
    };
    if !presented.is_some_and(|p| ct_eq(p.as_bytes(), token.as_bytes())) {
        return Response::err(401, "unauthorized");
    }
    if let Some(h) = ctx.hub.as_ref().filter(|_| hub_api(path)) {
        if !h.path.is_dir() {
            return Response::err(503, "hub_unavailable");
        }
    }
    if put || post {
        return match (path, json_body(&all, body)) {
            (_, Err(r)) => r,
            ("/api/settings/access", Ok(obj)) => put_access(ctx, &token, &obj),
            ("/api/settings/registry", Ok(obj)) => put_registry(ctx, &obj),
            ("/api/settings/general", Ok(obj)) => put_general(ctx, &obj),
            ("/api/settings/repos", Ok(obj)) => put_repos(ctx, &obj),
            ("/api/settings/workflow", Ok(obj)) => put_workflow(ctx, &obj),
            _ => Response::err(404, "not_found"),
        };
    }
    if !matches!(path, "/api/events" | "/api/usage") {
        if query.is_some() {
            return Response::err(400, "bad_query");
        }
        return match path {
            "/api/settings/access" => get_access(ctx, &token),
            "/api/settings/registry" => get_registry(ctx),
            "/api/app" => get_app(ctx),
            "/api/settings/general" | "/api/settings/repos" | "/api/settings/workflow" => get_hub_settings(ctx, path),
            _ => Response::err(404, "not_found"),
        };
    }
    let q = query.unwrap_or("");
    let Ok(roots) = home::roots(&ctx.home) else {
        return Response::err(503, "registry_unavailable");
    };
    let result = if path == "/api/usage" {
        dtech_aidlc_core::telemetry::usage(&roots, q)
    } else {
        dtech_aidlc_core::telemetry::query(&roots, q)
    };
    match result {
        Ok(v) => Response::json(v),
        Err((status, code)) => Response::err(status, code),
    }
}

type Obj = serde_json::Map<String, serde_json::Value>;

/// The path's segments after the leading `/`.
fn segments(path: &str) -> Vec<&str> {
    path.split('/').skip(1).collect()
}

/// The method table (D9); an unknown path answers GET only (P1 rule).
fn allowed(path: &str) -> &'static str {
    match segments(path)[..] {
        ["api", "settings", "access" | "registry" | "general" | "repos" | "workflow"] => "GET, PUT",
        ["api", "tasks"] => "GET, POST",
        ["api", "tasks", _, "intents" | "done"] | ["api", "intents", _, "gate"] => "POST",
        _ => "GET",
    }
}

/// `/board`, `/board/task/<id>`, `/board/intent/<id>` with a valid id.
fn board_page(path: &str) -> bool {
    match segments(path)[..] {
        ["board"] => true,
        ["board", "task" | "intent", id] => util::valid_id(id),
        _ => false,
    }
}

/// The hub API routes (404 in Mode 1), ids checked with `valid_id`.
fn hub_api(path: &str) -> bool {
    match segments(path)[..] {
        ["api", "settings", "general" | "repos" | "workflow"] | ["api", "tasks"] => true,
        ["api", "tasks", id] | ["api", "tasks", id, "intents" | "done"] | ["api", "intents", id] | ["api", "intents", id, "gate"] => {
            util::valid_id(id)
        }
        ["api", "intents", id, "artifacts", stage] => util::valid_id(id) && util::valid_id(stage),
        _ => false,
    }
}

/// `{"mode":"repo"}`, or the hub's registry name (`root`) with its config name and description.
fn get_app(ctx: &Ctx) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::json(serde_json::json!({"mode": "repo"}));
    };
    let g = hub::general(&h.path).unwrap_or_default();
    let name = g["name"].as_str().unwrap_or(&h.name);
    let description = g["description"].as_str().unwrap_or("");
    Response::json(serde_json::json!({"mode": "hub", "hub": {"root": h.name, "name": name, "description": description}}))
}

/// PUT body rules, in order: Content-Type 415, Content-Length 400/413, length match 400, JSON object 400.
fn json_body<'a>(all: &impl Fn(&str) -> Vec<&'a str>, body: &[u8]) -> Result<Obj, Response> {
    if !matches!(all("content-type")[..], ["application/json" | "application/json; charset=utf-8"]) {
        return Err(Response::err(415, "unsupported_media_type"));
    }
    let n = match all("content-length")[..] {
        [v] => v.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if n > MAX_BODY {
        return Err(Response::err(413, "body_too_large"));
    }
    if body.len() != n {
        return Err(bad());
    }
    match serde_json::from_slice(body) {
        Ok(serde_json::Value::Object(o)) => Ok(o),
        _ => Err(bad()),
    }
}

/// True when `o` has exactly these keys.
fn keys(o: &Obj, want: &[&str]) -> bool {
    o.len() == want.len() && want.iter().all(|k| o.contains_key(*k))
}

fn get_access(ctx: &Ctx, token: &str) -> Response {
    let Ok(saved) = home::saved_port(&ctx.home) else {
        return Response::err(503, "settings_unavailable");
    };
    Response::json(serde_json::json!({"token_masked": home::masked(token), "port_saved": saved,
        "port_listening": ctx.port, "port_default": home::DEFAULT_PORT}))
}

fn get_registry(ctx: &Ctx) -> Response {
    match home::roots(&ctx.home) {
        Ok(roots) => registry_json(&roots),
        Err(_) => Response::err(503, "registry_unavailable"),
    }
}

fn registry_json(roots: &[home::Root]) -> Response {
    let rows: Vec<_> = roots
        .iter()
        .map(|r| {
            let mut row = serde_json::json!({"name": r.name, "path": r.path.to_string_lossy(), "status": home::status(r)});
            if r.hub {
                row["kind"] = "hub".into();
                if let Ok(g) = hub::general(&r.path) {
                    if let (Some(n), Some(d)) = (g["name"].as_str(), g["description"].as_str()) {
                        row["hub_name"] = n.into();
                        row["description"] = d.into();
                    }
                }
            }
            row
        })
        .collect();
    Response::json(serde_json::json!({ "roots": rows }))
}

/// `{"port": n|null}` saves the port; `{"rotate": true, "current": "<token>"}` rotates.
fn put_access(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    if keys(o, &["port"]) {
        let port = match &o["port"] {
            serde_json::Value::Null => None,
            v => match v.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0) {
                Some(n) => Some(n),
                None => return bad(),
            },
        };
        return match home::set_port(&ctx.home, port) {
            Ok(()) => Response::json(serde_json::json!({"port_saved": port, "restart_required": true})),
            Err(_) => Response::err(503, "settings_unavailable"),
        };
    }
    if keys(o, &["rotate", "current"]) && o["rotate"] == serde_json::Value::Bool(true) {
        let Some(current) = o["current"].as_str() else {
            return bad();
        };
        if !ct_eq(current.as_bytes(), token.as_bytes()) {
            return Response::err(403, "confirm_failed");
        }
        return match home::rotate_token(&ctx.home) {
            Ok(t) => {
                if let Some(h) = &ctx.hub {
                    audited(h, "access", vec![("token".into(), serde_json::Value::Null, "token rotated".into())]);
                }
                Response::json(serde_json::json!({ "token": t }))
            }
            Err(_) => Response::err(503, "token_unavailable"),
        };
    }
    bad()
}

/// Appends one settings-audit line per change. A failed append is logged without values; the
/// write it follows has already succeeded (known limit, D10).
fn audited(h: &home::Root, group: &str, changes: Vec<hub::Change>) {
    for (key, old, new) in changes {
        if hub::audit(&h.path, group, &key, old, new).is_err() {
            eprintln!("monitor: settings audit append failed for {group}");
            return;
        }
    }
}

/// GET of a hub settings group. Only reached in hub mode (row 8).
fn get_hub_settings(ctx: &Ctx, path: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let v = match path {
        "/api/settings/general" => hub::general(&h.path),
        "/api/settings/workflow" => hub::workflow(&h.path),
        _ => dtech_aidlc_core::repos::list_hub(&h.path).map(|r| serde_json::json!({ "repos": r })),
    };
    match v {
        Ok(v) => Response::json(v),
        Err(_) => Response::err(503, "settings_unavailable"),
    }
}

/// Maps a hub setting write result: `(400, field)` is `invalid_field`, anything else 503.
fn hub_write(h: &home::Root, group: &str, r: Result<Vec<hub::Change>, (u16, String)>) -> Option<Response> {
    match r {
        Ok(changes) => {
            audited(h, group, changes);
            None
        }
        Err((400, field)) => Some(Response::field_err(400, &field)),
        Err(_) => Some(Response::err(503, "settings_unavailable")),
    }
}

/// Exactly `{name, description}`, both strings.
fn put_general(ctx: &Ctx, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    if !keys(o, &["name", "description"]) {
        return bad();
    }
    let (Some(name), Some(description)) = (o["name"].as_str(), o["description"].as_str()) else {
        return Response::field_err(400, if o["name"].is_string() { "description" } else { "name" });
    };
    hub_write(h, "general", hub::set_general(&h.path, name, description))
        .unwrap_or_else(|| get_hub_settings(ctx, "/api/settings/general"))
}

/// Exactly `{gates, max_parallel, stage_timeout}` with full values.
fn put_workflow(ctx: &Ctx, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    if !keys(o, &["gates", "max_parallel", "stage_timeout"]) {
        return bad();
    }
    hub_write(h, "workflow", hub::set_workflow(&h.path, &serde_json::Value::Object(o.clone())))
        .unwrap_or_else(|| get_hub_settings(ctx, "/api/settings/workflow"))
}

/// Exactly one of `{"add": repo}`, `{"edit": {"name", "repo"}}`, `{"delete": name}`; returns the list.
fn put_repos(ctx: &Ctx, o: &Obj) -> Response {
    use dtech_aidlc_core::repos;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let edit = o.get("edit").and_then(|e| e.as_object()).filter(|e| keys(e, &["name", "repo"]));
    let r = if keys(o, &["add"]) {
        repos::add_hub(&h.path, &o["add"])
    } else if let (true, Some(e)) = (keys(o, &["edit"]), edit) {
        let Some(name) = e["name"].as_str() else {
            return bad();
        };
        repos::edit_hub(&h.path, name, &e["repo"])
    } else if let (true, Some(name)) = (keys(o, &["delete"]), o.get("delete").and_then(|v| v.as_str())) {
        repos::delete_hub(&h.path, name)
    } else {
        return bad();
    };
    match r {
        Ok((old, new)) => {
            if old != new {
                let key = new.get("name").or_else(|| old.get("name")).and_then(|n| n.as_str()).unwrap_or("").to_owned();
                audited(h, "repos", vec![(key, old, new)]);
            }
            get_hub_settings(ctx, "/api/settings/repos")
        }
        Err((400, "bad_request")) => bad(),
        Err((400, field)) => Response::field_err(400, field),
        Err((500, _)) => Response::err(503, "settings_unavailable"),
        Err((status, code)) => Response::err(status, code),
    }
}

/// `{"remove": "<name>"}` drops a missing root and returns the registry.
fn put_registry(ctx: &Ctx, o: &Obj) -> Response {
    let Some(name) = o.get("remove").and_then(|v| v.as_str()).filter(|_| keys(o, &["remove"])) else {
        return bad();
    };
    match home::remove_missing(&ctx.home, name) {
        Ok(roots) => registry_json(&roots),
        Err((status, code)) => Response::err(status, code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A parent temp dir with `home/` and one registered dir per name, plus the created token.
    fn fixture(names: &[&str]) -> (Ctx, PathBuf, String) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let parent = std::env::temp_dir().join(format!(
            "dtech-http-{}-{}-{}",
            std::process::id(),
            dtech_aidlc_core::util::now_ms(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let home = parent.join("home");
        std::fs::create_dir_all(&home).unwrap();
        for n in names {
            std::fs::create_dir_all(parent.join(n)).unwrap();
            assert_eq!(home::register(&home, &parent.join(n), false).unwrap().name, *n);
        }
        let token = home::token_or_create(&home).unwrap();
        (Ctx { home, port: 12345, hub: None }, parent, token)
    }

    fn request(ctx: &Ctx, method: &str, target: &str, host: &str, extra: &str, body: &[u8]) -> Response {
        route(format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n{extra}").trim_end_matches("\r\n").as_bytes(), body, ctx)
    }

    const ORIGIN: &str = "Origin: http://127.0.0.1:12345\r\n";
    const CT: &str = "Content-Type: application/json\r\n";

    /// A well-formed settings PUT: bearer, Origin, Content-Type and Content-Length.
    fn put(ctx: &Ctx, path: &str, body: &str, token: &str) -> Response {
        let h = format!("Authorization: Bearer {token}\r\n{ORIGIN}{CT}Content-Length: {}\r\n", body.len());
        request(ctx, "PUT", path, "127.0.0.1:12345", &h, body.as_bytes())
    }

    fn allow(r: &Response) -> Option<&'static str> {
        r.allow
    }

    fn get(ctx: &Ctx, target: &str, token: &str) -> Response {
        request(ctx, "GET", target, "127.0.0.1:12345", &format!("Authorization: Bearer {token}\r\n"), b"")
    }

    fn json(r: &Response) -> serde_json::Value {
        serde_json::from_str(&r.body).unwrap()
    }

    #[test]
    fn authenticated_session_queries_preserve_route_protections() {
        let (ctx, parent, token) = fixture(&["a"]);
        let root = parent.join("a");
        std::fs::create_dir_all(dtech_aidlc_core::telemetry::dir(&root)).unwrap();
        std::fs::write(dtech_aidlc_core::telemetry::dir(&root).join("events-2026-01-01.jsonl"),
            "{\"v\":1,\"session_id\":\"A_Z-9\",\"input_tokens\":150}\n{\"v\":1,\"trace_id\":\"legacy\"}\n").unwrap();
        let request=|method: &str,target: &str,host: &str,extra: &str| request(&ctx,method,target,host,extra,b"");
        let auth=&format!("Authorization: Bearer {token}\r\n");
        let response=request("GET","/api/events?session=A_Z-9","127.0.0.1:12345",auth);
        assert_eq!(response.status,200);
        let body=json(&response);
        assert_eq!(body["events"].as_array().unwrap().len(),1); assert_eq!(body["events"][0]["input_tokens"],150);
        assert_eq!(body["events"][0]["repo"],"a");
        for (method,target,host,headers,status) in [
            ("GET","/api/events?session=A","127.0.0.1:12345","",401),
            ("GET","/api/events?session=A","127.0.0.1:12345","Authorization: Bearer wrong\r\n",401),
            ("GET","/api/events?session=A","localhost:12345",auth,421),
            ("GET","/api/events?session=A","127.0.0.1:12345","Origin: https://invalid.example\r\n",403),
            ("POST","/api/events?session=A","127.0.0.1:12345",auth,405),
            ("GET","/other?session=A","127.0.0.1:12345",auth,404),
            ("GET","/api/events?session=../x","127.0.0.1:12345",auth,400),
            ("GET","/api/events?session=A&unknown=1","127.0.0.1:12345",auth,400),
            ("GET","/api/usage?x=1","127.0.0.1:12345",auth,400),
            ("GET","/api/usage?trace=../x","127.0.0.1:12345",auth,400),
            ("GET","/api/usage","127.0.0.1:12345","",401),
            ("GET","/api/usage","localhost:12345",auth,421),
            ("GET","/api/usage","127.0.0.1:12345","Origin: https://invalid.example\r\n",403),
            ("POST","/api/usage","127.0.0.1:12345",auth,405),
            ("GET","/api/events?root=../x","127.0.0.1:12345",auth,400),
            ("GET","/api/events?root=nope","127.0.0.1:12345",auth,400),
            ("GET","/api/events?root=a&root=a","127.0.0.1:12345",auth,400),
            ("GET","/api/events?root=","127.0.0.1:12345",auth,400),
            ("GET","/api/usage?root=../x","127.0.0.1:12345",auth,400),
            ("GET","/api/usage?root=","127.0.0.1:12345",auth,400),
            ("GET","/api/events?root=a","127.0.0.1:12345",auth,200),
            ("GET","/api/usage?root=a","127.0.0.1:12345",auth,200),
        ] {
            let r=request(method,target,host,headers);
            assert_eq!(r.status,status,"{method} {target}");
            if status==405 {assert_eq!(allow(&r),Some("GET"),"{method} {target}");}
        }
        // Settings write surface (AC14). Body for rows that must be rejected before any write.
        let body=r#"{"port":7500}"#;
        let cl=&format!("Content-Length: {}\r\n",body.len());
        let bad_token="Authorization: Bearer wrong\r\n";
        let h=|parts: &[&str]| parts.concat();
        let access="/api/settings/access";
        for (method,target,host,headers,body,status,allowed) in [
            ("PUT",access,"127.0.0.1:12345",h(&[auth,CT,cl]),body,403,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,"Origin: http://evil.example\r\n",CT,cl]),body,403,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,ORIGIN,CT,cl]),body,403,None),
            ("PUT",access,"127.0.0.1:12345",h(&[ORIGIN,CT,cl]),body,401,None),
            ("PUT",access,"127.0.0.1:12345",h(&[bad_token,ORIGIN,CT,cl]),body,401,None),
            ("PUT",access,"localhost:12345",h(&[auth,ORIGIN,CT,cl]),body,421,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,"Content-Type: text/plain\r\n",cl]),body,415,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT]),body,400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Content-Length: 0\r\n"]),"",400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Content-Length: 5000\r\n"]),"",413,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,cl,cl]),body,400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Content-Length: 99\r\n"]),body,400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Transfer-Encoding: chunked\r\n"]),body,400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Content-Length: 5\r\n"]),"nope!",400,None),
            ("PUT",access,"127.0.0.1:12345",h(&[auth,ORIGIN,CT,"Content-Length: 2\r\n"]),"[]",400,None),
            ("POST",access,"127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("DELETE",access,"127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("PATCH",access,"127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("POST","/api/settings/registry","127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("DELETE","/api/settings/registry","127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("PATCH","/api/settings/registry","127.0.0.1:12345",h(&[auth]),"",405,Some("GET, PUT")),
            ("PUT","/api/events","127.0.0.1:12345",h(&[auth,ORIGIN,CT,cl]),body,405,Some("GET")),
            ("PUT","/api/usage","127.0.0.1:12345",h(&[auth,ORIGIN,CT,cl]),body,405,Some("GET")),
            ("PUT","/api/settings/other","127.0.0.1:12345",h(&[auth,ORIGIN,CT,cl]),body,405,Some("GET")),
            ("GET","/api/settings/other","127.0.0.1:12345",h(&[auth]),"",404,None),
            ("GET","/api/settings/access?x=1","127.0.0.1:12345",h(&[auth]),"",400,None),
            ("GET","/api/settings/registry?x=1","127.0.0.1:12345",h(&[auth]),"",400,None),
            ("GET","/api/events","127.0.0.1:12345",h(&[auth,"Content-Length: 5\r\n"]),"",400,None),
        ] {
            let r=self::request(&ctx,method,target,host,&headers,body.as_bytes());
            assert_eq!(r.status,status,"{method} {target} {headers:?}");
            assert_eq!(allow(&r),allowed,"{method} {target}");
        }
        assert!(!ctx.home.join("app.json").exists(), "a rejected PUT wrote app.json");
        let ok=request("GET","/api/usage","127.0.0.1:12345",auth);
        assert_eq!(ok.status,200);
        assert_eq!(json(&ok),serde_json::json!({"usage":[],"skipped":[]}));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn missing_root_is_listed_and_all_repos_still_ok() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        dtech_aidlc_core::store::record_event(&parent.join("a"), &serde_json::json!({"v":1,"ts":"t","event":"e"})).unwrap();
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let ev = get(&ctx, "/api/events", &token);
        assert_eq!(ev.status, 200);
        let v = json(&ev);
        assert_eq!((v["events"].as_array().unwrap().len(), &v["events"][0]["repo"]), (1, &serde_json::json!("a")));
        assert_eq!(v["skipped"], serde_json::json!(["m"]));
        let us = get(&ctx, "/api/usage", &token);
        assert_eq!(us.status, 200);
        assert_eq!(json(&us)["skipped"], serde_json::json!(["m"]));
        let reg = get(&ctx, "/api/settings/registry", &token);
        assert_eq!(reg.status, 200);
        let roots = json(&reg)["roots"].clone();
        assert_eq!((&roots[1]["name"], &roots[1]["status"]), (&serde_json::json!("m"), &serde_json::json!("missing")));
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn listing(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.extend(listing(&p));
            }
            out.push(p);
        }
        out.sort();
        out
    }

    #[test]
    fn reads_create_no_db_under_roots_or_home() {
        let (ctx, parent, token) = fixture(&["r"]);
        std::fs::create_dir_all(parent.join("r").join(".dtech-aidlc")).unwrap();
        let before = listing(&parent);
        for t in ["/api/events", "/api/usage", "/api/events?root=r"] {
            assert_eq!(get(&ctx, t, &token).status, 200, "{t}");
        }
        let after = listing(&parent);
        assert_eq!(before, after);
        for p in &after {
            let n = p.to_string_lossy();
            assert!(![".db", ".db-wal", ".db-shm"].iter().any(|x| n.ends_with(x)), "{n}");
        }
        let home: Vec<_> = std::fs::read_dir(&ctx.home).unwrap().map(|e| e.unwrap().file_name()).collect();
        let mut home: Vec<_> = home.iter().map(|n| n.to_string_lossy().into_owned()).collect();
        home.sort();
        assert_eq!(home, ["registry.json", "token"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn rotate_invalidates_old_token_at_once() {
        let (ctx, parent, t1) = fixture(&["a"]);
        assert_eq!(get(&ctx, "/api/events", &t1).status, 200);
        let t2 = home::rotate_token(&ctx.home).unwrap();
        assert_eq!(get(&ctx, "/api/events", &t1).status, 401);
        assert_eq!(get(&ctx, "/api/events", &t2).status, 200);
        // The same through the settings PUT (AC12).
        let r = put(&ctx, "/api/settings/access", &format!(r#"{{"rotate":true,"current":"{t2}"}}"#), &t2);
        assert_eq!(r.status, 200);
        let t3 = json(&r)["token"].as_str().unwrap().to_owned();
        assert_eq!(json(&r), serde_json::json!({"token": t3}));
        assert_eq!(home::token(&ctx.home).unwrap(), t3);
        assert_eq!(get(&ctx, "/api/events", &t2).status, 401);
        assert_eq!(get(&ctx, "/api/events", &t3).status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn invalid_registry_or_token_is_503() {
        let (ctx, parent, token) = fixture(&["a"]);
        std::fs::write(ctx.home.join("registry.json"), "garbage").unwrap();
        assert_eq!(get(&ctx, "/api/events", &token).status, 503);
        std::fs::write(ctx.home.join("registry.json"), "{\"roots\":[]}").unwrap();
        assert_eq!(get(&ctx, "/api/events", &token).status, 200);
        std::fs::write(ctx.home.join("token"), "corrupt\n").unwrap();
        assert_eq!(get(&ctx, "/api/events", &token).status, 503);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn settings_put_writes_files() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let read = |f: &str| std::fs::read_to_string(ctx.home.join(f)).unwrap();
        let file = |f: &str| serde_json::from_str::<serde_json::Value>(&read(f)).unwrap();
        let access = "/api/settings/access";
        let r = put(&ctx, access, r#"{"port":7500}"#, &token);
        assert_eq!((r.status, json(&r)), (200, serde_json::json!({"port_saved": 7500, "restart_required": true})));
        assert_eq!(file("app.json"), serde_json::json!({"port": 7500}));
        let r = put(&ctx, access, r#"{"port":null}"#, &token);
        assert_eq!((r.status, json(&r)), (200, serde_json::json!({"port_saved": null, "restart_required": true})));
        assert_eq!(file("app.json"), serde_json::json!({}));
        for bad in [r#"{"port":0}"#, r#"{"port":7500,"x":1}"#, r#"{"port":70000}"#, r#"{"port":"7500"}"#, r#"{"port":75.5}"#,
            r#"{}"#, r#"{"rotate":false,"current":"x"}"#, r#"{"rotate":true}"#, r#"{"rotate":true,"current":"x","y":1}"#] {
            assert_eq!(put(&ctx, access, bad, &token).status, 400, "{bad}");
        }
        assert_eq!(file("app.json"), serde_json::json!({}));
        let r = put(&ctx, access, r#"{"rotate":true,"current":"wrong"}"#, &token);
        assert_eq!((r.status, json(&r)), (403, serde_json::json!({"error": "confirm_failed"})));
        assert_eq!(home::token(&ctx.home).unwrap(), token);
        let reg = "/api/settings/registry";
        assert_eq!(put(&ctx, reg, r#"{"remove":"a"}"#, &token).status, 409);
        assert_eq!(put(&ctx, reg, r#"{"remove":"nope"}"#, &token).status, 400);
        assert_eq!(put(&ctx, reg, r#"{"remove":"m","x":1}"#, &token).status, 400);
        assert_eq!(put(&ctx, reg, r#"{"port":1}"#, &token).status, 400);
        let r = put(&ctx, reg, r#"{"remove":"m"}"#, &token);
        assert_eq!(r.status, 200);
        assert_eq!(json(&r)["roots"].as_array().unwrap().len(), 1);
        assert_eq!(json(&r)["roots"][0]["name"], "a");
        assert!(!read("registry.json").contains("\"m\""));
        assert_eq!(home::roots(&ctx.home).unwrap().len(), 1);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn settings_get_shapes() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let paths: Vec<_> = home::roots(&ctx.home).unwrap().into_iter().map(|r| r.path.to_string_lossy().into_owned()).collect();
        let r = get(&ctx, "/api/settings/registry", &token);
        assert_eq!(r.status, 200);
        assert_eq!(json(&r), serde_json::json!({"roots": [
            {"name": "a", "path": paths[0], "status": "ok"},
            {"name": "m", "path": paths[1], "status": "missing"}]}));
        let r = get(&ctx, "/api/settings/access", &token);
        assert_eq!(r.status, 200);
        let v = json(&r);
        let masked = v["token_masked"].as_str().unwrap();
        assert!(masked.ends_with(&token[28..]) && !masked.contains(&token), "{masked}");
        assert_eq!((&v["port_saved"], &v["port_listening"], &v["port_default"]),
            (&serde_json::Value::Null, &serde_json::json!(12345), &serde_json::json!(7420)));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn invalid_app_json_is_503() {
        let (ctx, parent, token) = fixture(&[]);
        std::fs::write(ctx.home.join("app.json"), "garbage").unwrap();
        assert_eq!(get(&ctx, "/api/settings/access", &token).status, 503);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `process` reads a PUT body that arrives after the head, over a real socket.
    #[test]
    fn put_body_is_read_over_a_socket() {
        let (ctx, parent, token) = fixture(&[]);
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let home = ctx.home.clone();
        std::thread::spawn(move || serve(listener, home, None));
        let body = r#"{"port":7500}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "PUT /api/settings/access HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), &body[..3]).unwrap();
        s.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        s.write_all(&body.as_bytes()[3..]).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200 "), "{out}");
        assert_eq!(home::saved_port(&ctx.home), Ok(Some(7500)));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The P1 fixture plus one hub, `payments-hub` (config name "Payments Hub"), active in the ctx.
    fn fixture_hub(names: &[&str]) -> (Ctx, PathBuf, String) {
        let (mut ctx, parent, token) = fixture(names);
        dtech_aidlc_core::hub::init(&ctx.home, &parent.join("payments-hub"), Some("Payments Hub")).unwrap();
        ctx.hub = home::roots(&ctx.home).unwrap().into_iter().find(|r| r.hub);
        (ctx, parent, token)
    }

    /// A POST with bearer, Origin, Content-Type and Content-Length.
    fn post(ctx: &Ctx, path: &str, body: &str, token: &str) -> Response {
        let h = format!("Authorization: Bearer {token}\r\n{ORIGIN}{CT}Content-Length: {}\r\n", body.len());
        request(ctx, "POST", path, "127.0.0.1:12345", &h, body.as_bytes())
    }

    #[test]
    fn board_routes_hub_vs_mode1() {
        let (hub, parent, token) = fixture_hub(&[]);
        for t in ["/board", "/board/task/t-0001", "/board/intent/x"] {
            let r = request(&hub, "GET", t, "127.0.0.1:12345", "", b"");
            assert_eq!((r.status, r.content_type), (200, "text/html; charset=utf-8"), "{t}");
        }
        for t in ["/board/task/BAD..", "/board/task/", "/board/intent/x/y", "/board?x=1", "/board/other/x"] {
            assert_eq!(request(&hub, "GET", t, "127.0.0.1:12345", "", b"").status, 404, "{t}");
        }
        let js = request(&hub, "GET", "/hub.js", "127.0.0.1:12345", "", b"");
        assert_eq!((js.status, js.content_type), (200, "text/javascript; charset=utf-8"));
        // The POST check order on a hub route: 403, 401, 415, 413, 400, then the (not yet built) handler.
        let gate = "/api/intents/x/gate";
        let b = r#"{"stage":"deploy"}"#;
        let cl = format!("Content-Length: {}\r\n", b.len());
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (headers, body, status) in [
            ([auth.as_str(), CT, &cl].concat(), b, 403),
            ([&auth, "Origin: http://evil.example\r\n", CT, &cl].concat(), b, 403),
            ([ORIGIN, CT, &cl].concat(), b, 401),
            ([&auth, ORIGIN, "Content-Type: text/plain\r\n", &cl].concat(), b, 415),
            ([&auth, ORIGIN, CT, "Content-Length: 5000\r\n"].concat(), "", 413),
            ([&auth, ORIGIN, CT, "Content-Length: 5\r\n"].concat(), "nope!", 400),
            ([&auth, ORIGIN, CT, &cl, &cl].concat(), b, 400),
        ] {
            assert_eq!(request(&hub, "POST", gate, "127.0.0.1:12345", &headers, body.as_bytes()).status, status, "{headers:?}");
        }
        assert_eq!(request(&hub, "POST", gate, "localhost:12345", &[&auth, ORIGIN, CT, &cl].concat(), b.as_bytes()).status, 421);
        for (m, p, allowed) in [("GET", gate, "POST"), ("PUT", gate, "POST"), ("DELETE", "/api/tasks", "GET, POST"),
            ("PUT", "/api/tasks/t-0001", "GET"), ("POST", "/api/settings/general", "GET, PUT"), ("GET", "/api/tasks/t-0001/done", "POST")] {
            let r = get_or(&hub, m, p, &token);
            assert_eq!((r.status, allow(&r)), (405, Some(allowed)), "{m} {p}");
        }
        // Mode 1: the board pages and the hub API are 404, well-formed writes included.
        let (m1, parent1, t1) = fixture(&[]);
        for t in ["/board", "/board/task/t-0001", "/board/intent/x"] {
            assert_eq!(request(&m1, "GET", t, "127.0.0.1:12345", "", b"").status, 404, "{t}");
        }
        for t in ["/api/tasks", "/api/tasks/t-0001", "/api/intents/x", "/api/intents/x/artifacts/plan",
            "/api/settings/general", "/api/settings/repos", "/api/settings/workflow"] {
            assert_eq!(get(&m1, t, &t1).status, 404, "{t}");
        }
        assert_eq!(post(&m1, gate, r#"{"stage":"deploy","decision":"approve","revision":"r"}"#, &t1).status, 404);
        assert_eq!(post(&m1, "/api/tasks", r#"{"title":"x"}"#, &t1).status, 404);
        assert_eq!(put(&m1, "/api/settings/general", r#"{"name":"x","description":""}"#, &t1).status, 404);
        let r = get(&m1, gate, &t1);
        assert_eq!((r.status, allow(&r)), (405, Some("POST")));
        let r = get(&m1, "/api/app", &t1);
        assert_eq!((r.status, json(&r)), (200, serde_json::json!({"mode": "repo"})));
        assert_eq!(request(&m1, "GET", "/hub.js", "127.0.0.1:12345", "", b"").status, 200);
        assert!(!INDEX.contains("/board"));
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// A bodiless request with any method, bearer and Origin set.
    fn get_or(ctx: &Ctx, method: &str, target: &str, token: &str) -> Response {
        request(ctx, method, target, "127.0.0.1:12345", &format!("Authorization: Bearer {token}\r\n{ORIGIN}"), b"")
    }

    #[test]
    fn api_app_root_is_registry_name() {
        let (ctx, parent, token) = fixture_hub(&["a"]);
        let r = get(&ctx, "/api/app", &token);
        assert_eq!((r.status, json(&r)), (200, serde_json::json!({"mode": "hub",
            "hub": {"root": "payments-hub", "name": "Payments Hub", "description": ""}})));
        assert_eq!(get(&ctx, "/api/app", "wrong").status, 401);
        assert_eq!(get(&ctx, "/api/app?x=1", &token).status, 400);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `process` reads a POST body that arrives after the head, over a real socket.
    #[test]
    fn post_body_is_read_over_a_socket() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (home, hub) = (ctx.home.clone(), ctx.hub.clone());
        std::thread::spawn(move || serve(listener, home, hub));
        let send = |body: &str, split: usize| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "POST /api/tasks HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), &body[..split]).unwrap();
            s.flush().unwrap();
            std::thread::sleep(Duration::from_millis(50));
            s.write_all(&body.as_bytes()[split..]).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        // Not JSON: 400 only after the whole body was read; a complete valid body reaches the handler.
        assert!(send("{nope", 2).starts_with("HTTP/1.1 400 "));
        let out = send(r#"{"title":"Refunds"}"#, 3);
        assert!(!out.starts_with("HTTP/1.1 400 ") && !out.starts_with("HTTP/1.1 408 "), "{out}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn get_with_body_still_400() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for t in ["/api/app", "/board", "/api/tasks"] {
            assert_eq!(request(&ctx, "GET", t, "127.0.0.1:12345", &format!("{auth}Content-Length: 5\r\n"), b"").status, 400, "{t}");
        }
        assert_eq!(request(&ctx, "GET", "/api/app", "127.0.0.1:12345", &format!("{auth}Content-Length: 0\r\n"), b"").status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn registry_rows_kind() {
        let (ctx, parent, token) = fixture_hub(&["a"]);
        let rows = json(&get(&ctx, "/api/settings/registry", &token))["roots"].clone();
        let a = rows[0].as_object().unwrap();
        assert_eq!(a.keys().collect::<Vec<_>>(), ["name", "path", "status"]);
        let h = &rows[1];
        assert_eq!((&h["name"], &h["kind"], &h["hub_name"], &h["description"]),
            (&serde_json::json!("payments-hub"), &serde_json::json!("hub"), &serde_json::json!("Payments Hub"), &serde_json::json!("")));
        // An unreadable hub config leaves out the two config fields.
        std::fs::write(parent.join("payments-hub/.dtech-aidlc/config.json"), "garbage").unwrap();
        let h = json(&get(&ctx, "/api/settings/registry", &token))["roots"][1].clone();
        assert_eq!(h, serde_json::json!({"name": "payments-hub", "path": h["path"], "status": "ok", "kind": "hub"}));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn hub_folder_missing_is_503() {
        let (ctx, parent, token) = fixture_hub(&[]);
        std::fs::remove_dir_all(parent.join("payments-hub")).unwrap();
        for t in ["/api/tasks", "/api/intents/x", "/api/settings/general"] {
            let r = get(&ctx, t, &token);
            assert_eq!((r.status, json(&r)), (503, serde_json::json!({"error": "hub_unavailable"})), "{t}");
        }
        assert_eq!(get(&ctx, "/api/tasks", "wrong").status, 401);
        let app = get(&ctx, "/api/app", &token);
        assert_eq!((app.status, &json(&app)["hub"]["name"]), (200, &serde_json::json!("payments-hub")));
        assert_eq!(get(&ctx, "/api/events", &token).status, 200);
        assert_eq!(request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn audit_lines(ctx: &Ctx) -> Vec<serde_json::Value> {
        let p = ctx.hub.as_ref().unwrap().path.join(".dtech-aidlc/settings-audit.jsonl");
        std::fs::read_to_string(p).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// The current workflow with `f` applied, as a PUT body.
    fn workflow_body(ctx: &Ctx, token: &str, f: impl Fn(&mut serde_json::Value)) -> String {
        let mut v = json(&get(ctx, "/api/settings/workflow", token));
        f(&mut v);
        v.to_string()
    }

    #[test]
    fn workflow_put_field_errors() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let cfg = || std::fs::read(parent.join("payments-hub/.dtech-aidlc/config.json")).unwrap();
        let before = cfg();
        let wf = "/api/settings/workflow";
        for (f, field) in [
            (Box::new(|v: &mut serde_json::Value| v["gates"]["build"] = "auto".into()) as Box<dyn Fn(&mut serde_json::Value)>, "gates.build"),
            (Box::new(|v| v["max_parallel"] = 0.into()), "max_parallel"),
            (Box::new(|v| v["stage_timeout"] = "30".into()), "stage_timeout"),
            (Box::new(|v| { v["gates"].as_object_mut().unwrap().remove("test"); }), "gates"),
        ] {
            let r = put(&ctx, wf, &workflow_body(&ctx, &token, f), &token);
            assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "invalid_field", "field": field})), "{field}");
        }
        assert_eq!(put(&ctx, wf, r#"{"gates":{},"max_parallel":1}"#, &token).status, 400);
        assert_eq!(cfg(), before);
        assert!(audit_lines(&ctx).is_empty());
        let r = put(&ctx, wf, &workflow_body(&ctx, &token, |v| v["max_parallel"] = 4.into()), &token);
        assert_eq!((r.status, &json(&r)["max_parallel"]), (200, &serde_json::json!(4)));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn general_put_and_api_app() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let g = "/api/settings/general";
        assert_eq!(json(&get(&ctx, g, &token)), serde_json::json!({"name": "Payments Hub", "description": ""}));
        let r = put(&ctx, g, r#"{"name":"Pay Hub","description":"d"}"#, &token);
        assert_eq!((r.status, json(&r)), (200, serde_json::json!({"name": "Pay Hub", "description": "d"})));
        assert_eq!(json(&get(&ctx, "/api/app", &token))["hub"]["name"], "Pay Hub");
        let row = json(&get(&ctx, "/api/settings/registry", &token))["roots"][0].clone();
        assert_eq!((&row["kind"], &row["hub_name"], &row["description"]),
            (&serde_json::json!("hub"), &serde_json::json!("Pay Hub"), &serde_json::json!("d")));
        let long = "x".repeat(81);
        for body in [r#"{"name":"","description":"d"}"#.to_owned(), format!(r#"{{"name":"{long}","description":"d"}}"#),
            r#"{"name":1,"description":"d"}"#.to_owned()] {
            let r = put(&ctx, g, &body, &token);
            assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "invalid_field", "field": "name"})), "{body}");
        }
        assert_eq!(put(&ctx, g, r#"{"name":"x"}"#, &token).status, 400);
        assert_eq!(put(&ctx, g, r#"{"name":"x","description":"d","y":1}"#, &token).status, 400);
        assert_eq!(json(&get(&ctx, "/api/app", &token))["hub"]["name"], "Pay Hub");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn hub_settings_404_in_mode1() {
        let (ctx, parent, token) = fixture(&["a"]);
        for g in ["general", "repos", "workflow"] {
            let p = format!("/api/settings/{g}");
            assert_eq!(get(&ctx, &p, &token).status, 404, "{p}");
            assert_eq!(put(&ctx, &p, r#"{"delete":"a"}"#, &token).status, 404, "{p}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn audit_three_lines_then_rotate() {
        let (ctx, parent, token) = fixture_hub(&["m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        assert_eq!(put(&ctx, "/api/settings/general", r#"{"name":"Pay Hub","description":""}"#, &token).status, 200);
        let add = r#"{"add":{"name":"payments-api","github":"acme/pay","description":"API"}}"#;
        assert_eq!(put(&ctx, "/api/settings/repos", add, &token).status, 200);
        let body = workflow_body(&ctx, &token, |v| v["gates"]["deploy"] = "delegated".into());
        assert_eq!(put(&ctx, "/api/settings/workflow", &body, &token).status, 200);
        // Writes that change nothing append nothing.
        assert_eq!(put(&ctx, "/api/settings/workflow", &body, &token).status, 200);
        assert_eq!(put(&ctx, "/api/settings/general", r#"{"name":"Pay Hub","description":""}"#, &token).status, 200);
        let lines = audit_lines(&ctx);
        assert_eq!(lines.iter().map(|l| l["key"].as_str().unwrap()).collect::<Vec<_>>(), ["name", "payments-api", "gates.deploy"]);
        for l in &lines {
            let mut k: Vec<_> = l.as_object().unwrap().keys().map(String::as_str).collect();
            k.sort();
            assert_eq!(k, ["actor", "at", "group", "key", "new", "old"]);
            assert_eq!(l["actor"], "local");
        }
        assert_eq!((&lines[0]["group"], &lines[0]["old"], &lines[0]["new"]),
            (&serde_json::json!("general"), &serde_json::json!("Payments Hub"), &serde_json::json!("Pay Hub")));
        assert_eq!((&lines[1]["group"], &lines[1]["old"], &lines[1]["new"]["github"]),
            (&serde_json::json!("repos"), &serde_json::Value::Null, &serde_json::json!("acme/pay")));
        assert_eq!((&lines[2]["group"], &lines[2]["old"], &lines[2]["new"]),
            (&serde_json::json!("workflow"), &serde_json::json!("human"), &serde_json::json!("delegated")));
        // Port and registry writes are machine-level: no hub audit line.
        assert_eq!(put(&ctx, "/api/settings/access", r#"{"port":7500}"#, &token).status, 200);
        assert_eq!(put(&ctx, "/api/settings/registry", r#"{"remove":"m"}"#, &token).status, 200);
        assert_eq!(audit_lines(&ctx).len(), 3);
        let r = put(&ctx, "/api/settings/access", &format!(r#"{{"rotate":true,"current":"{token}"}}"#), &token);
        let new = json(&r)["token"].as_str().unwrap().to_owned();
        let lines = audit_lines(&ctx);
        assert_eq!(lines.len(), 4);
        assert_eq!((&lines[3]["group"], &lines[3]["key"], &lines[3]["old"], &lines[3]["new"]),
            (&serde_json::json!("access"), &serde_json::json!("token"), &serde_json::Value::Null, &serde_json::json!("token rotated")));
        let text = std::fs::read_to_string(parent.join("payments-hub/.dtech-aidlc/settings-audit.jsonl")).unwrap();
        assert!(!text.contains(&token) && !text.contains(&new));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_rows_not_checked() {
        let (ctx, parent, token) = fixture_hub(&[]);
        assert_eq!(json(&get(&ctx, "/api/settings/repos", &token)), serde_json::json!({"repos": []}));
        for (n, g) in [("a", "acme/a"), ("b", "acme/b")] {
            let body = format!(r#"{{"add":{{"name":"{n}","github":"{g}","description":"d"}}}}"#);
            assert_eq!(put(&ctx, "/api/settings/repos", &body, &token).status, 200);
        }
        let rows = json(&get(&ctx, "/api/settings/repos", &token))["repos"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert!(rows.as_array().unwrap().iter().all(|r| r["access"] == "not checked"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_put_shapes() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let r = "/api/settings/repos";
        let names = |resp: &Response| json(resp)["repos"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        let a = put(&ctx, r, r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#, &token);
        assert_eq!((a.status, names(&a)), (200, vec!["a".to_owned()]));
        let e = put(&ctx, r, r#"{"edit":{"name":"a","repo":{"name":"a2","github":"https://github.com/acme/a.git","description":"d2"}}}"#, &token);
        assert_eq!((e.status, names(&e)), (200, vec!["a2".to_owned()]));
        assert_eq!(json(&e)["repos"][0]["github"], "acme/a");
        for (body, status, field) in [
            (r#"{"edit":{"name":"nope","repo":{"name":"x","github":"acme/x","description":"d"}}}"#, 404, None),
            (r#"{"delete":"nope"}"#, 404, None),
            (r#"{"add":{"name":"b","github":"acme","description":"d"}}"#, 400, Some("github")),
            (r#"{"add":{"name":"b","github":"ACME/A","description":"d"}}"#, 400, Some("github")),
            (r#"{"add":{"name":"b","github":"acme/b","description":""}}"#, 400, Some("description")),
            (r#"{"add":{"name":"b","github":"acme/b","description":"d","x":1}}"#, 400, None),
            (r#"{"add":{"name":"b","github":"acme/b","description":"d"},"delete":"a2"}"#, 400, None),
            (r#"{"edit":{"name":"a2"}}"#, 400, None),
            (r#"{"delete":1}"#, 400, None),
            (r#"{}"#, 400, None),
        ] {
            let resp = put(&ctx, r, body, &token);
            assert_eq!(resp.status, status, "{body}");
            if let Some(f) = field {
                assert_eq!(json(&resp), serde_json::json!({"error": "invalid_field", "field": f}), "{body}");
            }
        }
        let d = put(&ctx, r, r#"{"delete":"a2"}"#, &token);
        assert_eq!((d.status, names(&d)), (200, Vec::<String>::new()));
        let keys: Vec<_> = audit_lines(&ctx).iter().map(|l| l["key"].as_str().unwrap().to_owned()).collect();
        assert_eq!(keys, ["a", "a2", "a2"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn ct_eq_table() {
        for (a, b, want) in [("abc", "abc", true), ("abc", "abd", false), ("abc", "abcd", false), ("", "", true), ("", "a", false)] {
            assert_eq!(ct_eq(a.as_bytes(), b.as_bytes()), want, "{a:?} {b:?}");
        }
    }

    #[test]
    fn bind_is_loopback() {
        assert_eq!(crate::monitor::BIND, std::net::Ipv4Addr::LOCALHOST);
    }

    /// R15: the full token is in no response body but the rotate PUT's.
    #[test]
    fn token_only_in_rotate_response() {
        let (ctx, parent, token) = fixture(&["a"]);
        let mut bodies = vec![];
        for t in ["/", "/monitor", "/settings", "/app.js", "/app.css", "/api/events", "/api/usage",
            "/api/settings/access", "/api/settings/registry", "/nope", "/api/settings/access?x=1"] {
            bodies.push(get(&ctx, t, &token).body);
            bodies.push(get(&ctx, t, "wrong").body);
        }
        bodies.push(put(&ctx, "/api/settings/access", r#"{"port":7500}"#, &token).body);
        bodies.push(put(&ctx, "/api/settings/registry", r#"{"remove":"a"}"#, &token).body);
        bodies.push(put(&ctx, "/api/settings/access", r#"{"rotate":true,"current":"wrong"}"#, &token).body);
        for b in &bodies {
            assert!(!b.contains(&token), "token leaked: {}", &b[..b.len().min(200)]);
        }
        let r = put(&ctx, "/api/settings/access", &format!(r#"{{"rotate":true,"current":"{token}"}}"#), &token);
        let new = json(&r)["token"].as_str().unwrap().to_owned();
        assert!(r.body.contains(&new));
        let after = get(&ctx, "/api/settings/access", &new).body;
        assert!(!after.contains(&new));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The CSP allows no inline script or style and Trusted Types 'none' (spec R9, AC18).
    #[test]
    fn assets_are_csp_safe() {
        let banned = [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "style=",
            ".style.",
            "http://",
            "https://",
            "url(",
            "@import",
        ];
        // app.css is Tailwind output: only its exact licence banner at byte 0 may hold a URL.
        let pre = "/*! tailwindcss v";
        assert!(
            APP_CSS.starts_with(pre),
            "app.css must start with the Tailwind banner"
        );
        let end = APP_CSS.find("*/").expect("app.css banner has no end") + 2;
        let (head, css) = APP_CSS.split_at(end);
        let ver = head[pre.len()..]
            .strip_suffix(" | MIT License | https://tailwindcss.com */")
            .expect("app.css banner is not the Tailwind banner");
        assert!(
            !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit() || c == '.'),
            "app.css banner has a bad version: {ver}"
        );
        for (name, text) in [("index.html", INDEX), ("app.js", APP_JS), ("app.css", css)] {
            for b in banned {
                assert!(!text.contains(b), "{name} contains {b}");
            }
            for (i, _) in text.match_indices("<script") {
                let tag = &text[i..i + text[i..].find('>').unwrap_or(text.len() - i)];
                assert!(tag.contains("src="), "{name} has an inline <script>");
            }
        }
        // Vendored Chart.js: exact version banner, its own ban list, one https string. `.style.` is allowed
        // here only (CSSOM writes pass `style-src 'self'`).
        let banner = "/*!\n * Chart.js v4.6.2\n * https://www.chartjs.org\n * (c) 2026 Chart.js Contributors\n * Released under the MIT License\n */";
        let normalized_chart = CHART_JS.replace("\r\n", "\n");
        assert!(normalized_chart.starts_with(banner), "chart.umd.min.js is not Chart.js v4.6.2");
        let body = &normalized_chart[banner.len()..];
        for b in [
            "innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function",
            "style=", "http://", "url(", "@import",
        ] {
            assert!(!body.contains(b), "chart.umd.min.js contains {b}");
        }
        assert!(
            !body.replace("https://github.com/kurkle/color#readme", "").contains("https://"),
            "chart.umd.min.js contains an unexpected https://"
        );
    }

    /// `/chart.umd.min.js` is served like `/app.js`: no auth, no query.
    #[test]
    fn chart_js_is_served() {
        let (ctx, parent, _) = fixture(&[]);
        let get = |target: &str| route(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:12345").as_bytes(), b"", &ctx);
        let ok = get("/chart.umd.min.js");
        assert_eq!(ok.status, 200);
        assert_eq!(ok.content_type, "text/javascript; charset=utf-8");
        assert!(ok.body.replace("\r\n", "\n").starts_with("/*!\n * Chart.js v4.6.2"));
        assert_eq!(get("/chart.umd.min.js?x=1").status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The Intents table has the four usage columns and the page loads `/api/usage`.
    #[test]
    fn intents_table_shows_usage() {
        assert!(APP_JS.contains("/api/usage"));
        let start = INDEX.find("id=\"intents\"").unwrap();
        let table = &INDEX[start..start + INDEX[start..].find("</tr>").unwrap()];
        assert_eq!(table.matches("<th>").count() + table.matches("<th ").count(), 10, "{table}");
        for h in ["Input", "Output", "Cache read", "Cache write"] {
            assert!(table.contains(&format!(">{h}</th>")), "{h}");
        }
    }

    #[test]
    fn pages_and_top_nav() {
        let (ctx, parent, _) = fixture(&[]);
        for t in ["/", "/monitor", "/settings"] {
            let r = request(&ctx, "GET", t, "127.0.0.1:12345", "", b"");
            assert_eq!((r.status, r.content_type), (200, "text/html; charset=utf-8"), "{t}");
        }
        assert_eq!(request(&ctx, "GET", "/monitor?x=1", "127.0.0.1:12345", "", b"").status, 404);
        let top = INDEX.find("id=\"topbar\"").unwrap();
        let end = top + INDEX[top..].find("</header>").unwrap();
        let bar = &INDEX[top..end];
        assert!(bar.contains("href=\"/monitor\"") && bar.contains("href=\"/settings\""));
        assert!(!INDEX.contains("/board") && !INDEX.contains("id=\"side\""));
        let sel = bar.find("<select id=\"repo\"").expect("#repo inside #topbar");
        let first = &bar[sel..][bar[sel..].find("<option").unwrap()..];
        assert!(first.starts_with("<option value=\"\">All repos</option>"), "{first}");
        assert!(APP_JS.contains("/api/settings/registry") && !APP_JS.contains("$('side')"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repo_column_only_under_all_repos() {
        let start = INDEX.find("id=\"intents\"").unwrap();
        assert!(INDEX[start..].split("</tr>").next().unwrap().contains("<th id=\"intents-repo\" hidden>Repo</th>"));
        let start = INDEX.find("id=\"events\"").unwrap();
        assert!(INDEX[start..].split("</tr>").next().unwrap().contains("<th id=\"events-repo\" hidden>Repo</th>"));
        assert!(APP_JS.contains("$('intents-repo').hidden = repo !== '';"));
        assert!(APP_JS.contains("$('events-repo').hidden = repo !== '';"));
    }

    #[test]
    fn settings_view_is_mode1_subset() {
        let start = INDEX.find("<main id=\"view-settings\"").unwrap();
        let view = &INDEX[start..start + INDEX[start..].find("</main>").unwrap()];
        for id in ["token-masked", "port", "rotate-current", "rotate-new", "registry", "copy-access", "copy-new"] {
            assert!(view.contains(&format!("id=\"{id}\"")), "{id}");
        }
        assert!(view.contains("restart required"));
        for banned in ["GitHub", "AI profile", "Workflow", "Hub name", "Repos.json"] {
            assert!(!view.contains(banned), "{banned}");
        }
    }

    #[test]
    fn unauthorized_shows_sign_in_again() {
        assert!(APP_JS.contains("401") && APP_JS.contains("dtech-aidlc-app token show"));
    }

    /// The token goes only into the Authorization header: never a link, title, #msg or console.
    #[test]
    fn token_stays_in_the_header() {
        // Whole word only: usage fields such as `input_tokens` are not the auth token.
        let words = |l: &str| {
            l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|w| *w == "token")
                .count()
        };
        for line in APP_JS.lines().filter(|l| words(l) > 0) {
            let l = line.trim();
            let ok = l.starts_with("//")
                || (words(l) == 1 && l.contains("'Bearer ' + token"))
                || [
                    "let token = new URLSearchParams(location.hash.slice(1)).get('token') || '';",
                    "token = body.token;",
                    "$('rotate-new').value = body.token;",
                    "navigator.clipboard.writeText(token);",
                    // These two carry no token value: an element id and the 401 text.
                    "$('token-masked').textContent = a.token_masked;",
                    "const SIGNIN = 'Token changed or missing. Open the link printed by dtech-aidlc-app serve, or run dtech-aidlc-app token show.';",
                ]
                .contains(&l);
            assert!(ok, "app.js uses the token outside the header: {l}");
        }
        for b in ["console.", "localStorage", "sessionStorage"] {
            assert!(!APP_JS.contains(b), "app.js contains {b}");
        }
    }
}

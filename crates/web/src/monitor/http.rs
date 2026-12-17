//! The monitor HTTP layer: raw `std::net`, one request per connection. Each path has its methods
//! (`allowed`); PUT and POST carry a JSON body capped at 4 KiB (`MAX_BODY`; 64 KiB on the extension
//! routes, `max_body`), read within the head deadline. Board pages and the hub API exist only when serve opened a hub (`Ctx.hub`). Nothing
//! here writes to stdout, and no request is logged.

use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::keychain::{self, Keychain};
use dtech_aidlc_core::{ai, github, home, hub, runner, util};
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
const EXT_JS: &str = include_str!("assets/ext.js");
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

    /// `{"error": code, "message": message}` (502 `gh_failed` carries gh's first stderr line).
    fn err_msg(status: u16, code: &str, message: &str) -> Response {
        let mut r = Response::err(status, code);
        r.body = serde_json::json!({"error": code, "message": message}).to_string();
        r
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
        502 => "Bad Gateway",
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

pub(crate) struct Ctx {
    home: PathBuf,
    port: u16,
    /// The hub resolved once at startup; `None` is Mode 1.
    hub: Option<home::Root>,
    /// The external tools and the base env for `gh` calls (Check access, GitHub settings).
    tools: Tools,
    base_env: Vec<(String, String)>,
}

/// Accept loop. Never returns; the process ends on a signal.
pub fn serve(listener: TcpListener, home: PathBuf, hub: Option<home::Root>, tools: Tools, base_env: Vec<(String, String)>) -> ! {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let ctx = Arc::new(Ctx { home, port, hub, tools, base_env });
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

/// The extension routes take 64 KiB bodies (P2d D7); every other PUT or POST 4 KiB.
const EXT_MAX_BODY: usize = 64 * 1024;

/// The body cap of a request path.
fn max_body(path: &str) -> usize {
    if path.starts_with("/api/extensions/") { EXT_MAX_BODY } else { MAX_BODY }
}

/// One parsed request: header names lowercased, values OWS-trimmed (RFC 9110 space/tab), the
/// body empty unless `body_len` allowed reading it.
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Request {
    /// Every value of the header `name` (lowercase), in order.
    fn all(&self, name: &str) -> Vec<&str> {
        self.headers.iter().filter(|(n, _)| n == name).map(|(_, v)| v.as_str()).collect()
    }
}

/// `Some(n)` when the request is a PUT or POST with exactly one `Content-Length` in
/// `1..=max_body(path)`. Everything else is left to `route`, the single place for the rules.
pub(crate) fn body_len(method: &str, path: &str, headers: &[(String, String)]) -> Option<usize> {
    if method != "PUT" && method != "POST" {
        return None;
    }
    let lens: Vec<&str> = headers.iter().filter(|(n, _)| n == "content-length").map(|(_, v)| v.as_str()).collect();
    match lens[..] {
        [v] => v.parse().ok().filter(|n| (1..=max_body(path)).contains(n)),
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
    let mut r = match parse(&head) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    match body_len(&r.method, &r.path, &r.headers) {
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
    r.body = body;
    if let Err(resp) = check(&r, ctx.port) {
        return resp;
    }
    route(&r, ctx)
}

/// Splits a raw head into a `Request` (row 3 byte rule and the request-line shape).
fn parse(head: &[u8]) -> Result<Request, Response> {
    // Row 3: ASCII only, no control bytes (CR and LF only as the CRLF line ends).
    if head
        .iter()
        .any(|&b| b >= 0x80 || b == 0x7f || (b < 0x20 && !matches!(b, b'\r' | b'\n' | b'\t')))
    {
        return Err(bad());
    }
    let Ok(text) = std::str::from_utf8(head) else {
        return Err(bad());
    };
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = request_line.split(' ').collect();
    let [method, target, version] = parts[..] else {
        return Err(bad());
    };
    if !target.starts_with('/') || !matches!(version, "HTTP/1.0" | "HTTP/1.1") || request_line.contains(['\r', '\n']) {
        return Err(bad());
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.contains(['\r', '\n']) {
            return Err(bad());
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(bad());
        };
        // RFC 9110 OWS (space/tab) around a field value is stripped, so a trailing space
        // after the bearer token is accepted; the token itself is compared exactly (IF-018).
        headers.push((name.to_ascii_lowercase(), value.trim_matches(|c| c == ' ' || c == '\t').to_owned()));
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q.to_owned())),
        None => (target, None),
    };
    Ok(Request { method: method.to_owned(), path: path.to_owned(), query, headers, body: Vec::new() })
}

/// Rows 3–7: the byte rule, the method table, Host, Transfer-Encoding, GET body, Origin.
pub(crate) fn check(r: &Request, port: u16) -> Result<(), Response> {
    // Row 3 on each part (the transport may have parsed the head already).
    let bad_byte = |s: &str| s.bytes().any(|b| b >= 0x80 || b == 0x7f || (b < 0x20 && b != b'\t'));
    if bad_byte(&r.method)
        || bad_byte(&r.path)
        || r.query.as_deref().is_some_and(bad_byte)
        || r.headers.iter().any(|(n, v)| bad_byte(n) || bad_byte(v))
    {
        return Err(bad());
    }
    let method = r.method.as_str();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
        return Err(bad());
    }
    if r.headers.iter().any(|(name, _)| name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':')) {
        return Err(bad());
    }
    // Row 4: the method table; anything else is 405 with `Allow`. Only a PUT or POST body is
    // read.
    let allow = allowed(&r.path);
    if !allow.split(", ").any(|m| m == method) {
        return Err(not_allowed(allow));
    }
    let (put, post) = (method == "PUT", method == "POST");
    // Row 5. A GET carries no body; a PUT or POST at most one `Content-Length`.
    let hosts = r.all("host");
    let lens = r.all("content-length");
    if hosts.len() > 1
        || !r.all("transfer-encoding").is_empty()
        || (method == "GET" && lens.iter().any(|v| *v != "0"))
        || ((put || post) && lens.len() > 1)
    {
        return Err(bad());
    }
    // Row 6.
    if hosts.first().copied() != Some(format!("127.0.0.1:{port}").as_str()) {
        return Err(Response::err(421, "host_rejected"));
    }
    // Row 7.
    let origin = format!("http://127.0.0.1:{port}");
    let origins = r.all("origin");
    if origins.iter().any(|v| *v != origin)
        || r.all("sec-fetch-site").iter().any(|v| !matches!(*v, "same-origin" | "none"))
    {
        return Err(Response::err(403, "origin_rejected"));
    }
    // A PUT, POST or DELETE must also carry exactly one Origin, ours.
    if (put || post || method == "DELETE") && origins[..] != [origin.as_str()] {
        return Err(Response::err(403, "origin_rejected"));
    }
    Ok(())
}

/// Row 8 (which paths exist), row 9 (the token) and the dispatch, for a request `check` passed.
pub(crate) fn route(r: &Request, ctx: &Ctx) -> Response {
    let (method, path, query) = (r.method.as_str(), r.path.as_str(), r.query.as_deref());
    let (put, post) = (method == "PUT", method == "POST");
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
        ("/ext.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", EXT_JS.to_owned())
        }
        ("/api/events" | "/api/usage" | "/api/settings/access" | "/api/settings/registry" | "/api/app", _) => {}
        (p, _) if ext_api(p) => {}
        ("/extensions", None) if ctx.hub.is_none() => {
            return Response::ok("text/html; charset=utf-8", INDEX.to_owned())
        }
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
    let auth = r.all("authorization");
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
        let seg = segments(path);
        return match (path, json_body(r)) {
            (_, Err(r)) => r,
            (_, Ok(_)) if matches!(seg[..], ["api", "extensions", "repo", _, _]) => Response::err(403, "repo_layer_read_only"),
            (_, Ok(obj)) if matches!(seg[..], ["api", "extensions", "hub", _, _]) => match &ctx.hub {
                Some(h) => put_extension(h, seg[3], seg[4], &obj),
                None => Response::err(404, "not_found"),
            },
            ("/api/settings/access", Ok(obj)) => put_access(ctx, &token, &obj),
            ("/api/settings/registry", Ok(obj)) => put_registry(ctx, &obj),
            ("/api/settings/general", Ok(obj)) => put_general(ctx, &obj),
            ("/api/settings/repos", Ok(obj)) => put_repos(ctx, &obj),
            ("/api/settings/workflow", Ok(obj)) => put_workflow(ctx, &obj),
            ("/api/settings/github", Ok(obj)) => put_github(ctx, &token, &obj),
            ("/api/settings/repos/check", Ok(obj)) => post_repos_check(ctx, &token, &obj),
            ("/api/settings/ai", Ok(obj)) => put_ai(ctx, &token, &obj),
            ("/api/settings/ai/test", Ok(obj)) => post_ai_test(ctx, &token, &obj),
            ("/api/settings/github/test", Ok(obj)) => post_github_test(ctx, &token, &obj),
            ("/api/settings/github/login", Ok(obj)) if obj.is_empty() => post_login(ctx, &token),
            ("/api/settings/github/login", Ok(_)) => bad(),
            (p, Ok(obj)) => match &ctx.hub {
                Some(h) if hub_api(p) => post_hub(h, p, &obj),
                _ => Response::err(404, "not_found"),
            },
        };
    }
    if method == "DELETE" {
        return match path {
            "/api/settings/github/login" => delete_login(),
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
            "/api/settings/github" => get_github(ctx, &token),
            "/api/settings/ai" => get_ai(ctx, &token),
            "/api/settings/agents" => get_agents(ctx),
            "/api/settings/github/login" => get_login(ctx, &token),
            p if ext_api(p) => get_extensions(ctx, p),
            p => match &ctx.hub {
                Some(h) if hub_api(p) => get_hub(h, p),
                _ => Response::err(404, "not_found"),
            },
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
        ["api", "settings", "access" | "registry" | "general" | "repos" | "workflow" | "github" | "ai"] => "GET, PUT",
        ["api", "settings", "ai" | "github", "test"] => "POST",
        ["api", "tasks"] => "GET, POST",
        ["api", "settings", "github", "login"] => "GET, POST, DELETE",
        ["api", "tasks", _, "intents" | "done"] | ["api", "intents", _, "gate" | "retry" | "run"] | ["api", "settings", "repos", "check"] => {
            "POST"
        }
        ["api", "extensions", "hub" | "repo", _, _] => "PUT",
        _ => "GET",
    }
}

/// `/board`, `/board/task/<id>`, `/board/intent/<id>` with a valid id.
fn board_page(path: &str) -> bool {
    match segments(path)[..] {
        ["board"] => true,
        ["board", "task" | "intent", id] => util::valid_id(id),
        ["board", "extensions"] => true,
        _ => false,
    }
}

/// `/api/extensions` and `/api/extensions/<kind>/<name>` with an allow-listed kind and name
/// (GET, both modes, P2d D7).
fn ext_api(path: &str) -> bool {
    use dtech_aidlc_core::extension::item_rel;
    match segments(path)[..] {
        ["api", "extensions"] => true,
        ["api", "extensions", k, n] => item_rel(k, n).is_some(),
        _ => false,
    }
}

/// `{"content": string, "revision": string|null, "dry_run"?: bool}` → `extension::save_hub`;
/// a refusal is `{error, errors}`.
fn put_extension(h: &home::Root, kind: &str, name: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::extension;
    use serde_json::Value;
    let revision = match o.get("revision") {
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        _ => None,
    };
    let dry_run = o.get("dry_run").map_or(Some(false), Value::as_bool);
    let content = o.get("content").and_then(Value::as_str);
    let (true, Some(content), Some(revision), Some(dry_run)) = (shape(o, &["content", "revision"], &["dry_run"]), content, revision, dry_run) else {
        return bad();
    };
    if content.len() > extension::CONTENT_MAX {
        return Response::field_err(400, "content");
    }
    match extension::save_hub(&h.path, kind, name, content, revision, dry_run) {
        Ok(v) => Response::json(v),
        Err((status, code, errors)) => {
            let mut r = Response::err(status, code);
            r.body = serde_json::json!({"error": code, "errors": errors}).to_string();
            r
        }
    }
}

/// The two extension GETs: the hub with its repos' `origin/<db>`, or in Mode 1 the registered
/// project roots read from their working copy.
fn get_extensions(ctx: &Ctx, path: &str) -> Response {
    use dtech_aidlc_core::extension;
    let (hub, sources) = match &ctx.hub {
        Some(h) => (Some(h.path.as_path()), extension::hub_sources(&h.path)),
        None => {
            let Ok(roots) = home::roots(&ctx.home) else {
                return Response::err(503, "registry_unavailable");
            };
            let rows = roots.into_iter().filter(|r| !r.hub).map(|r| (r.name, "working-copy".to_owned(), Ok(extension::Source::Dir(r.path)))).collect();
            (None, rows)
        }
    };
    match segments(path)[..] {
        ["api", "extensions", k, n] => extension::detail(k, n, hub, &sources).map_or_else(|| Response::err(404, "not_found"), Response::json),
        _ => Response::json(extension::listing(&sources, hub)),
    }
}

/// The hub API routes (404 in Mode 1), ids checked with `valid_id`.
fn hub_api(path: &str) -> bool {
    match segments(path)[..] {
        ["api", "settings", "general" | "repos" | "workflow" | "github" | "ai" | "agents"]
        | ["api", "settings", "repos", "check"]
        | ["api", "settings", "ai" | "github", "test"]
        | ["api", "settings", "github", "login"]
        | ["api", "tasks"] => true,
        ["api", "tasks", id]
        | ["api", "tasks", id, "intents" | "done"]
        | ["api", "intents", id]
        | ["api", "intents", id, "gate" | "retry" | "run"] => {
            util::valid_id(id)
        }
        ["api", "intents", id, "artifacts", stage] => util::valid_id(id) && util::valid_id(stage),
        ["api", "intents", id, "extensions", stage] => util::valid_id(id) && dtech_aidlc_core::stages::get(stage).is_some(),
        ["api", "extensions", "hub" | "repo", k, n] => dtech_aidlc_core::extension::item_rel(k, n).is_some(),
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
fn json_body(r: &Request) -> Result<Obj, Response> {
    let (path, body) = (r.path.as_str(), r.body.as_slice());
    if !matches!(r.all("content-type")[..], ["application/json" | "application/json; charset=utf-8"]) {
        return Err(Response::err(415, "unsupported_media_type"));
    }
    let n = match r.all("content-length")[..] {
        [v] => v.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if n > max_body(path) {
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

/// Core task errors `(status, message)` as HTTP codes; a 400 names its field.
fn task_err((status, message): dtech_aidlc_core::task::Error) -> Response {
    match status {
        404 => Response::err(404, "no_task"),
        409 => Response::err(409, "task_done"),
        400 => Response::field_err(400, if message.contains("repo hint") { "repo_hints" } else { "title" }),
        _ => Response::err(500, "task_failed"),
    }
}

/// Intent read errors: a missing intent is 404, anything else 500.
fn intent_err(message: String) -> Response {
    if message.starts_with("no intent ") {
        Response::err(404, "no_intent")
    } else {
        Response::err(500, "intent_unavailable")
    }
}

/// True when `o` has every key of `need` and nothing outside `need` and `opt`.
fn shape(o: &Obj, need: &[&str], opt: &[&str]) -> bool {
    need.iter().all(|k| o.contains_key(*k)) && o.keys().all(|k| need.contains(&k.as_str()) || opt.contains(&k.as_str()))
}

/// An optional string-array field: absent is `Some(None)`, a string array `Some(Some(v))`, anything else `None`.
fn opt_strings(o: &Obj, k: &str) -> Option<Option<Vec<String>>> {
    match o.get(k) {
        None => Some(None),
        Some(v) => v.as_array()?.iter().map(|s| s.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>().map(Some),
    }
}

/// GET of a task or intent route. Only reached in hub mode with valid ids (row 8).
fn get_hub(h: &home::Root, path: &str) -> Response {
    use dtech_aidlc_core::{intent, stages, task};
    match segments(path)[..] {
        ["api", "tasks"] => task::list(&h.path).map_or_else(task_err, Response::json),
        ["api", "tasks", id] => match task::show(&h.path, id) {
            Ok(mut t) => {
                let detail: Vec<serde_json::Value> = t["intents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|i| i.as_str())
                    .map(|i| match intent::status(&h.path, Some(i)) {
                        Ok(s) => {
                            let cur = s["stage"].clone();
                            let row = s["stages"].as_array().and_then(|rows| rows.iter().find(|r| r["stage"] == cur));
                            let status = row.map_or(cur.clone(), |r| r["status"].clone());
                            let repos = s.get("repos").cloned().unwrap_or_else(|| serde_json::json!([]));
                            let runner = runner_view(&h.path, i)["state"].clone();
                            serde_json::json!({"id": i, "title": s["title"], "stage": cur, "status": status, "repos": repos, "runner": runner})
                        }
                        Err(_) => serde_json::json!({"id": i, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null}),
                    })
                    .collect();
                t["intents_detail"] = detail.into();
                Response::json(t)
            }
            Err(e) => task_err(e),
        },
        ["api", "intents", id] => match intent::status(&h.path, Some(id)) {
            Ok(mut v) => {
                // Every row carries `policy`, `revision`, `extensions` (the recorded revisions)
                // and `ext_stale` (null when absent) for the board.
                let st = intent::state(&h.path, id).unwrap_or_default();
                for row in v["stages"].as_array_mut().into_iter().flatten() {
                    if let Some(x) = row["stage"].as_str().and_then(|s| st["stages"][s].get("extensions")) {
                        row["extensions"] = x.clone();
                    }
                    for k in ["policy", "revision", "extensions", "ext_stale"] {
                        if row.get(k).is_none() {
                            row[k] = serde_json::Value::Null;
                        }
                    }
                }
                // `repos` is `[]` until Design freezes it; PR and CI are not tracked yet.
                let mut repos = v.get("repos").cloned().unwrap_or_else(|| serde_json::json!([]));
                for r in repos.as_array_mut().into_iter().flatten() {
                    r["pr"] = serde_json::Value::Null;
                    r["ci"] = serde_json::Value::Null;
                }
                v["repos"] = repos;
                v["runner"] = runner_view(&h.path, id);
                Response::json(v)
            }
            Err(e) => intent_err(e),
        },
        ["api", "intents", id, "artifacts", stage] if stages::get(stage).is_some() => {
            intent::artifact(&h.path, id, stage).map_or_else(intent_err, Response::json)
        }
        ["api", "intents", id, "extensions", stage] => intent::stage_extensions(&h.path, id, stage).map_or_else(intent_err, Response::json),
        _ => Response::err(404, "not_found"),
    }
}

/// POST of a task or gate route. Only reached in hub mode with valid ids (row 8).
fn post_hub(h: &home::Root, path: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::task;
    let title = o.get("title").and_then(|v| v.as_str());
    match segments(path)[..] {
        ["api", "tasks"] => {
            let description = o.get("description").map_or(Some(""), |v| v.as_str());
            match (shape(o, &["title"], &["description", "repo_hints"]), title, description, opt_strings(o, "repo_hints")) {
                (true, Some(t), Some(d), Some(hints)) => task::new(&h.path, t, d, hints.unwrap_or_default()).map_or_else(task_err, Response::json),
                _ => bad(),
            }
        }
        ["api", "tasks", id, "intents"] => match (shape(o, &["title"], &["repo_hints"]), title, opt_strings(o, "repo_hints")) {
            (true, Some(t), Some(hints)) => task::add_intent(&h.path, "board", id, t, hints).map_or_else(task_err, Response::json),
            _ => bad(),
        },
        ["api", "tasks", id, "done"] if o.is_empty() => task::done(&h.path, id).map_or_else(task_err, Response::json),
        ["api", "intents", id, "gate"] => post_gate(h, id, o),
        ["api", "intents", id, verb @ ("retry" | "run")] if o.is_empty() => {
            let f = if verb == "retry" { runner::retry } else { runner::run };
            match f(&h.path, id, util::now_ms()) {
                Ok(_) => Response::json(serde_json::json!({ "runner": runner_view(&h.path, id) })),
                Err((status, code)) => Response::err(status, code),
            }
        }
        _ => bad(),
    }
}

/// The board's runner view, or null when the intent is not managed.
fn runner_view(hub: &std::path::Path, id: &str) -> serde_json::Value {
    let Ok(Some(r)) = runner::load(hub, id) else {
        return serde_json::Value::Null;
    };
    let elapsed = r.started_at.filter(|_| r.state == "running").map(|t| util::now_ms() - t);
    let tail = runner::log_tail(&dtech_aidlc_core::intent::intent_dir(hub, id), &r);
    serde_json::json!({"state": r.state, "stage": r.stage, "pid": r.pid, "elapsed_ms": elapsed, "retries": r.retries,
        "spawns": r.spawns, "reason": r.reason, "log_tail": tail, "ai": r.ai})
}

// ---- Settings -> AI (P2c D10) ----

fn kc(ctx: &Ctx) -> Keychain {
    Keychain::from_env(&ctx.base_env)
}

/// The AI status (keys masked), the active profile's env preview (secrets masked) and the
/// unverified-machine warning.
fn get_ai(ctx: &Ctx, _token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let kc = kc(ctx);
    let Ok(mut v) = ai::status(&h.path, &kc) else {
        return Response::err(503, "settings_unavailable");
    };
    match dtech_aidlc_core::spawn::session_env(&h.path, &ctx.home, &ctx.base_env, &kc, None) {
        Ok(se) => {
            let secret = [ai::var("api_key"), ai::var("bearer")];
            let rows: Vec<serde_json::Value> = se
                .vars
                .iter()
                .filter(|(k, _)| ai::ENV.iter().any(|(_, n)| n == k))
                .map(|(k, val)| serde_json::json!([k, if secret.contains(&k.as_str()) { keychain::last4(val) } else { val.clone() }]))
                .collect();
            v["env_preview"] = serde_json::json!(rows);
        }
        Err(e) => {
            v["env_preview"] = serde_json::Value::Null;
            v["env_error"] = serde_json::json!(e);
        }
    }
    let active = v["profiles"].as_array().and_then(|ps| ps.iter().find(|p| p["name"] == v["active"])).cloned().unwrap_or_default();
    let all_ok = active["last_test"]["results"].as_array().is_some_and(|r| !r.is_empty() && r.iter().all(|p| p["status"] == "ok"));
    v["warn_machine_unverified"] = serde_json::json!(active["kind"] == "machine" && !all_ok);
    Response::json(v)
}

fn ai_err(e: ai::Error) -> Response {
    match e {
        (400, field) => Response::field_err(400, &field),
        (404, _) => Response::err(404, "no_profile"),
        (409, _) => Response::err(409, "profile_active"),
        (503, _) => Response::err(503, "keychain_unavailable"),
        _ => Response::err(503, "settings_unavailable"),
    }
}

/// Exactly one of `{"active"}`, `{"profile":{name,…}}`, `{"delete"}`, `{"key":{"profile","value"}}`,
/// `{"remove_key"}`; audited, then the GET body. The key value is never echoed or logged.
fn put_ai(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let kc = kc(ctx);
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let r = if keys(o, &["active"]) && s("active").is_some() {
        ai::set_active(&h.path, s("active").unwrap_or_default())
    } else if keys(o, &["delete"]) && s("delete").is_some() {
        ai::delete_profile(&h.path, &kc, s("delete").unwrap_or_default())
    } else if keys(o, &["remove_key"]) && s("remove_key").is_some() {
        ai::remove_key(&h.path, &kc, s("remove_key").unwrap_or_default())
    } else if let (true, Some(k)) = (keys(o, &["key"]), o.get("key").and_then(|v| v.as_object())) {
        let (Some(p), Some(val), true) = (k.get("profile").and_then(|v| v.as_str()), k.get("value").and_then(|v| v.as_str()), keys(k, &["profile", "value"])) else {
            return bad();
        };
        ai::set_key(&h.path, &kc, p, val)
    } else if let (true, Some(p)) = (keys(o, &["profile"]), o.get("profile").and_then(|v| v.as_object())) {
        let Some(name) = p.get("name").and_then(|v| v.as_str()) else {
            return Response::field_err(400, "profile.name");
        };
        let mut fields = p.clone();
        fields.remove("name");
        ai::upsert_profile(&h.path, name, &serde_json::Value::Object(fields))
    } else {
        return bad();
    };
    match r {
        Ok(changes) => {
            audited(h, "ai", changes);
            get_ai(ctx, token)
        }
        Err(e) => ai_err(e),
    }
}

/// `{"profile"}`: the probes through the runner's env, or 409 with the runner's block text.
fn post_ai_test(ctx: &Ctx, _token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let Some(p) = o.get("profile").and_then(|v| v.as_str()).filter(|_| keys(o, &["profile"])) else {
        return bad();
    };
    #[cfg(unix)]
    {
        match dtech_aidlc_core::runner_loop::ai_test(&h.path, &ctx.home, &ctx.base_env, &kc(ctx), &ctx.tools, p) {
            Ok(res) => Response::json(serde_json::json!({"results": res.iter().map(|r| r.to_json()).collect::<Vec<_>>()})),
            Err(e) => Response::err_msg(409, "ai_test_blocked", &e),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (h, p);
        Response::err(501, "not_supported")
    }
}

/// `config::list` rows plus the model each resolves to under the active profile.
fn get_agents(ctx: &Ctx) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let (Ok(mut rows), Ok(a)) = (dtech_aidlc_core::config::list(&h.path), ai::load(&h.path)) else {
        return Response::err(503, "settings_unavailable");
    };
    for r in rows.as_array_mut().into_iter().flatten() {
        let (_, resolved, source) = ai::resolve_model(&a.active, r["model"].as_str().unwrap_or("inherit"));
        r["resolved"] = serde_json::json!(resolved);
        r["resolved_source"] = serde_json::json!(source);
    }
    Response::json(serde_json::json!({"profile": a.active.name, "agents": rows}))
}

/// The machine (method A) env for `gh`: the session allowlist, minus any value holding the
/// token. Account switch, sign out, sign in and the A status always use it.
fn machine_env(ctx: &Ctx, token: &str) -> Vec<(String, String)> {
    dtech_aidlc_core::spawn::child_env(&ctx.base_env, token, &[])
}

/// The env for hub `gh` calls under the active method (P2c R22). Built from `github::auth_env`
/// directly, not `session_env`, so an AI key problem never blocks Check access. B without a
/// usable token is 409 `no_token`, and no gh runs.
fn gh_env(ctx: &Ctx, token: &str) -> Result<Vec<(String, String)>, Response> {
    let h = ctx.hub.as_ref().ok_or_else(|| Response::err(404, "not_found"))?;
    let extra = github::auth_env(&h.path, &kc(ctx)).map_err(|e| Response::err_msg(409, "no_token", &e))?;
    let refs: Vec<(&str, String)> = extra.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    Ok(dtech_aidlc_core::spawn::child_env(&ctx.base_env, token, &refs))
}

/// `{"name"}`: asks gh for the repo's access, stores it, audits each change, returns the list.
fn post_repos_check(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::repos;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let Some(name) = o.get("name").and_then(|v| v.as_str()).filter(|_| keys(o, &["name"])) else {
        return bad();
    };
    let Ok(list) = repos::load_hub(&h.path) else {
        return Response::err(503, "settings_unavailable");
    };
    let Some(repo) = list.iter().find(|r| r.name == name) else {
        return Response::err(404, "no_repo");
    };
    let env = match gh_env(ctx, token) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let (access, branch) = match github::check_access(&ctx.tools.gh, &env, &repo.github) {
        Ok(v) => v,
        Err(e) => return Response::err_msg(502, "gh_failed", &e),
    };
    match repos::set_access(&h.path, name, &access, branch.as_deref()) {
        Ok(changes) => {
            audited(h, "repos", changes);
            get_hub_settings(ctx, "/api/settings/repos")
        }
        Err((404, code)) => Response::err(404, code),
        Err(_) => Response::err(503, "settings_unavailable"),
    }
}

/// `{method, keychain, a: <machine gh status>, b: {set, last4, login, expires_at, expires_in_days, warn}}`.
fn get_github(ctx: &Ctx, token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let kc = kc(ctx);
    let pat = github::token(&h.path, &kc).ok().flatten();
    let b = dtech_aidlc_core::config::load(&h.path).ok().and_then(|c| c.get("github").map(|g| g["b"].clone())).unwrap_or_default();
    let exp = b["expires_at"].as_str().map(str::to_owned);
    let days = exp.as_deref().and_then(|e| github::expires_in_days(e, util::now_ms()));
    Response::json(serde_json::json!({
        "method": github::method(&h.path), "keychain": kc.label(),
        "a": github::status(&ctx.tools.gh, &machine_env(ctx, token)),
        "b": {"set": pat.is_some(), "last4": pat.as_deref().map(keychain::last4), "login": b["login"], "expires_at": exp,
              "expires_in_days": days, "warn": days.is_some_and(|d| d <= 7)},
    }))
}

/// `{}` tests the saved token (and stores the result in `github.b`); `{"token"}` tests a pasted
/// one (nothing stored). Both run `gh api user -i` with the method B env of that token.
fn post_github_test(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let (pat, saved) = match o.get("token") {
        None if o.is_empty() => match github::token(&h.path, &kc(ctx)) {
            Ok(Some(t)) => (t, true),
            Ok(None) => return Response::err(409, "no_token"),
            Err(e) => return Response::err_msg(409, "no_token", &e),
        },
        Some(serde_json::Value::String(t)) if keys(o, &["token"]) && keychain::valid_secret(t) => (t.clone(), false),
        Some(serde_json::Value::String(_)) if keys(o, &["token"]) => return Response::field_err(400, "token"),
        _ => return bad(),
    };
    let extra = match github::b_env(&h.path, &pat) {
        Ok(e) => e,
        Err(e) => return Response::err_msg(503, "settings_unavailable", &e),
    };
    let refs: Vec<(&str, String)> = extra.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let info = match github::test_token(&ctx.tools.gh, &dtech_aidlc_core::spawn::child_env(&ctx.base_env, token, &refs)) {
        Ok(i) => i,
        Err(e) => return Response::err_msg(502, "gh_failed", &e),
    };
    if saved && github::save_check(&h.path, &info).is_err() {
        return Response::err(503, "settings_unavailable");
    }
    Response::json(serde_json::json!({"login": info.login, "expires_at": info.expires_at}))
}

/// Exactly `{"switch": "<login>"}` or `{"logout": "<login>"}`; one audit line, then the new status.
fn put_github(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let b_change = if keys(o, &["method"]) {
        Some(o["method"].as_str().map_or(Err((400, "method".to_owned())), |m| github::set_method(&h.path, m)))
    } else if keys(o, &["token"]) {
        Some(o["token"].as_str().map_or(Err((400, "token".to_owned())), |t| github::set_token(&h.path, &kc(ctx), t)))
    } else if keys(o, &["remove_token"]) && o["remove_token"] == true {
        Some(github::remove_token(&h.path, &kc(ctx)))
    } else {
        None
    };
    if let Some(r) = b_change {
        return match r {
            Ok(changes) => {
                audited(h, "github", changes);
                get_github(ctx, token)
            }
            Err((400, f)) => Response::field_err(400, &f),
            Err((503, _)) => Response::err(503, "keychain_unavailable"),
            Err(_) => Response::err(503, "settings_unavailable"),
        };
    }
    let valid = |s: &&str| (1..=39).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let op = ["switch", "logout"].into_iter().find(|k| keys(o, &[k]));
    let Some((op, login)) = op.and_then(|k| o[k].as_str().filter(valid).map(|l| (k, l))) else {
        return bad();
    };
    // The machine accounts: always the method A env (reviewer note 1).
    let env = machine_env(ctx, token);
    let before = github::status(&ctx.tools.gh, &env);
    let result = if op == "switch" { github::switch(&ctx.tools.gh, &env, login) } else { github::logout(&ctx.tools.gh, &env, login) };
    if let Err(e) = result {
        return Response::err_msg(502, "gh_failed", &e);
    }
    let changes = if op == "switch" {
        vec![("account".into(), github::active(&before), serde_json::json!(login))]
    } else {
        github::logout_changes(&before, &github::status(&ctx.tools.gh, &env), login)
    };
    audited(h, "github", changes);
    get_github(ctx, token)
}

// ---- Device-code Sign in for method A (P2c D7) ----

/// One flow per serve. `child` is `None` once reaped; `done` is the outcome.
struct Flow {
    gen: u64,
    child: Option<std::process::Child>,
    code: String,
    url: String,
    started: Instant,
    done: Option<Result<(), String>>,
    last_err: String,
    lines: std::sync::mpsc::Receiver<String>,
    before: serde_json::Value,
    audited: bool,
}

static LOGIN: std::sync::Mutex<Option<Flow>> = std::sync::Mutex::new(None);
/// The start/cancel generation: each start takes the next value, each DELETE bumps it.
static LOGIN_GEN: AtomicUsize = AtomicUsize::new(0);
/// Set while a start runs `gh` without the lock.
static LOGIN_STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Clears `LOGIN_STARTING` on every return path of `post_login`.
struct Starting;
impl Drop for Starting {
    fn drop(&mut self) {
        LOGIN_STARTING.store(false, Ordering::SeqCst);
    }
}

/// The device-code lifetime; short in tests (reviewer note 3: a `cfg!` value, not a
/// `#[cfg(test)]` item).
const LOGIN_TIMEOUT: Duration = if cfg!(test) { Duration::from_secs(3) } else { Duration::from_secs(900) };

fn login_lock() -> std::sync::MutexGuard<'static, Option<Flow>> {
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

fn login_view(f: Option<&Flow>) -> serde_json::Value {
    let Some(f) = f else { return serde_json::json!({"state": "idle", "code": null, "url": null, "message": null}) };
    let (state, message) = match &f.done {
        None => ("waiting", None),
        Some(Ok(())) => ("done", None),
        Some(Err(e)) => ("error", Some(e.clone())),
    };
    serde_json::json!({"state": state, "code": f.code, "url": f.url, "message": message})
}

/// Polls the flow `gen` every second: records the exit (and reaps it), or kills it at the timeout.
fn login_waiter(gen: u64) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let mut g = login_lock();
        let Some(f) = g.as_mut().filter(|f| f.gen == gen && f.done.is_none()) else { return };
        while let Ok(l) = f.lines.try_recv() {
            if !l.trim().is_empty() {
                f.last_err = l.trim().to_owned();
            }
        }
        let Some(child) = f.child.as_mut() else { return };
        match child.try_wait() {
            Ok(Some(st)) if st.success() => f.done = Some(Ok(())),
            Ok(Some(st)) => {
                let msg = if f.last_err.is_empty() { format!("gh exited {}", st.code().unwrap_or(-1)) } else { f.last_err.clone() };
                f.done = Some(Err(msg));
            }
            Ok(None) if f.started.elapsed() >= LOGIN_TIMEOUT => {
                github::stop_login(child);
                f.done = Some(Err("timed out".into()));
            }
            Ok(None) => continue,
            Err(e) => {
                github::stop_login(child);
                f.done = Some(Err(format!("gh: {e}")));
            }
        }
        f.child = None;
        return;
    }
}

/// Starts `gh auth login --web` with the machine env; 409 while a flow is starting or waiting.
/// `LOGIN` is never held across a `gh` call; a DELETE during the start cancels it.
fn post_login(ctx: &Ctx, token: &str) -> Response {
    if ctx.hub.is_none() {
        return Response::err(404, "not_found");
    }
    let gen = {
        let g = login_lock();
        let waiting = g.as_ref().filter(|f| f.done.is_none());
        if waiting.is_some() || LOGIN_STARTING.load(Ordering::SeqCst) {
            let mut r = Response::err(409, "sign_in_running");
            r.body = serde_json::json!({"error": "sign_in_running", "code": waiting.map(|f| &f.code), "url": waiting.map(|f| &f.url)}).to_string();
            return r;
        }
        LOGIN_STARTING.store(true, Ordering::SeqCst);
        LOGIN_GEN.fetch_add(1, Ordering::SeqCst) as u64 + 1
    };
    let _starting = Starting;
    let env = machine_env(ctx, token);
    let before = github::status(&ctx.tools.gh, &env);
    let res = github::login_device(&ctx.tools.gh, &env);
    let mut g = login_lock();
    if LOGIN_GEN.load(Ordering::SeqCst) as u64 != gen {
        drop(g);
        if let Ok(mut d) = res {
            github::stop_login(&mut d.child);
        }
        return Response::err(409, "sign_in_cancelled");
    }
    let d = match res {
        Ok(d) => d,
        Err(e) => return Response::err_msg(502, "gh_failed", &e),
    };
    let flow = Flow { gen, child: Some(d.child), code: d.code, url: d.url, started: Instant::now(), done: None,
        last_err: String::new(), lines: d.lines, before, audited: false };
    let view = login_view(Some(&flow));
    *g = Some(flow);
    drop(g);
    std::thread::spawn(move || login_waiter(gen));
    Response::json(view)
}

/// The flow state; after a successful sign-in, the account change is audited once (the `gh`
/// call runs without the lock).
fn get_login(ctx: &Ctx, token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let before = {
        let mut g = login_lock();
        g.as_mut().filter(|f| matches!(f.done, Some(Ok(()))) && !f.audited).map(|f| {
            f.audited = true;
            f.before.clone()
        })
    };
    if let Some(before) = before {
        let after = github::status(&ctx.tools.gh, &machine_env(ctx, token));
        audited(h, "github", vec![("account".into(), github::active(&before), github::active(&after))]);
    }
    Response::json(login_view(login_lock().as_ref()))
}

/// Cancels: a start in flight (new generation), or kills and reaps gh and clears the flow.
fn delete_login() -> Response {
    let mut g = login_lock();
    LOGIN_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(mut f) = g.take() {
        if let Some(c) = f.child.as_mut() {
            github::stop_login(c);
        }
    }
    Response::json(login_view(None))
}

/// Exactly `stage`, `decision`, a non-empty `revision`, and an optional `reason` (string or null).
/// The same `intent::gate` as `dtech-aidlc approve|reject`, with `via "board"`.
fn post_gate(h: &home::Root, id: &str, o: &Obj) -> Response {
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let reason = match o.get("reason") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(r)) => Some(r.as_str()),
        Some(_) => return bad(),
    };
    let (true, Some(stage), Some(decision), Some(revision)) =
        (shape(o, &["stage", "decision", "revision"], &["reason"]), s("stage"), s("decision"), s("revision").filter(|r| !r.is_empty()))
    else {
        return bad();
    };
    match dtech_aidlc_core::intent::gate(&h.path, "board", id, stage, decision, Some(revision), reason) {
        Ok(v) => Response::json(v),
        Err(e) => Response::err(e.status, e.code),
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
        // No test reaches the real keychain (P2c R0).
        let base_env = vec![("DTECH_AIDLC_FAKE_KEYCHAIN".into(), parent.join("keychain").display().to_string())];
        (Ctx { home, port: 12345, hub: None, tools: test_tools(&parent), base_env }, parent, token)
    }

    /// Tools that can never reach a real binary: missing paths inside the test temp dir.
    fn test_tools(dir: &std::path::Path) -> Tools {
        Tools { claude: dir.join("missing-claude"), gh: dir.join("missing-gh"), github_url: format!("file://{}/remotes/", dir.display()) }
    }

    fn request(ctx: &Ctx, method: &str, target: &str, host: &str, extra: &str, body: &[u8]) -> Response {
        let head = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n{extra}");
        let mut r = match parse(head.trim_end_matches("\r\n").as_bytes()) {
            Ok(r) => r,
            Err(resp) => return resp,
        };
        r.body = body.to_vec();
        match check(&r, ctx.port) {
            Ok(()) => route(&r, ctx),
            Err(resp) => resp,
        }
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
        let tools = test_tools(&parent);
        std::thread::spawn(move || serve(listener, home, None, tools, vec![]));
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
            ("PUT", "/api/tasks/t-0001", "GET"), ("POST", "/api/settings/general", "GET, PUT"), ("GET", "/api/tasks/t-0001/done", "POST"),
            ("GET", "/api/intents/x/retry", "POST"), ("PUT", "/api/intents/x/run", "POST"), ("GET", "/api/settings/repos/check", "POST"),
            ("POST", "/api/settings/github", "GET, PUT"), ("POST", "/api/settings/ai", "GET, PUT"), ("GET", "/api/settings/ai/test", "POST"),
            ("PUT", "/api/settings/agents", "GET"), ("GET", "/api/settings/github/test", "POST")] {
            let r = get_or(&hub, m, p, &token);
            assert_eq!((r.status, allow(&r)), (405, Some(allowed)), "{m} {p}");
        }
        // Mode 1: the board pages and the hub API are 404, well-formed writes included.
        let (m1, parent1, t1) = fixture(&[]);
        for t in ["/board", "/board/task/t-0001", "/board/intent/x"] {
            assert_eq!(request(&m1, "GET", t, "127.0.0.1:12345", "", b"").status, 404, "{t}");
        }
        for t in ["/api/tasks", "/api/tasks/t-0001", "/api/intents/x", "/api/intents/x/artifacts/plan",
            "/api/settings/general", "/api/settings/repos", "/api/settings/workflow", "/api/settings/github", "/api/settings/ai",
            "/api/settings/agents"] {
            assert_eq!(get(&m1, t, &t1).status, 404, "{t}");
        }
        assert_eq!(put(&m1, "/api/settings/ai", r#"{"active":"machine"}"#, &t1).status, 404);
        assert_eq!(post(&m1, "/api/settings/ai/test", r#"{"profile":"machine"}"#, &t1).status, 404);
        assert_eq!(post(&m1, "/api/settings/github/test", "{}", &t1).status, 404);
        for t in ["/api/intents/x/retry", "/api/intents/x/run"] {
            assert_eq!(post(&m1, t, "{}", &t1).status, 404, "{t}");
        }
        assert_eq!(post(&m1, "/api/settings/repos/check", r#"{"name":"a"}"#, &t1).status, 404);
        assert_eq!(put(&m1, "/api/settings/github", r#"{"switch":"a"}"#, &t1).status, 404);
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
        let tools = test_tools(&parent);
        std::thread::spawn(move || serve(listener, home, hub, tools, vec![]));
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
        assert!(out.starts_with("HTTP/1.1 200 ") && out.contains("\"t-0001\""), "{out}");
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
        assert!(rows.as_array().unwrap().iter().all(|r| r["access"] == "not-checked"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_put_with_access_is_400() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let r = "/api/settings/repos";
        let file = hub_path(&ctx).join(".dtech-aidlc/repos.json");
        assert_eq!(put(&ctx, r, r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#, &token).status, 200);
        let before = std::fs::read(&file).unwrap();
        for body in [
            r#"{"add":{"name":"b","github":"acme/b","description":"d","access":"push"}}"#,
            r#"{"edit":{"name":"a","repo":{"name":"a","github":"acme/a","description":"d","access":"push"}}}"#,
        ] {
            let resp = put(&ctx, r, body, &token);
            assert_eq!((resp.status, json(&resp)["error"].clone()), (400, serde_json::json!("bad_request")), "{body}");
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(json(&get(&ctx, r, &token))["repos"][0]["access"], "not-checked");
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

    use dtech_aidlc_core::{intent, stages};

    fn hub_path(ctx: &Ctx) -> PathBuf {
        ctx.hub.as_ref().unwrap().path.clone()
    }

    /// A complete artifact (every required heading has content) for `stage`.
    fn write_art(hub: &std::path::Path, id: &str, stage: &str) {
        let s = stages::get(stage).unwrap();
        let mut text = format!("# {stage}\n");
        for h in s.headings() {
            text += &format!("\n## {h}\nContent for {h}.\n");
        }
        // Hub intents (and any state with `repos`) need an Affected repos table at Design (P2c R7).
        let hub_mode = dtech_aidlc_core::config::hub_mode(hub).unwrap_or(false);
        if stage == "design" && (hub_mode || intent::state(hub, id).unwrap().get("repos").is_some()) {
            text += "\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n";
            // The one repo a Design report needs when the hub has none (P2c R7).
            if dtech_aidlc_core::repos::load_hub(hub).unwrap().is_empty() {
                dtech_aidlc_core::repos::add_hub(hub, &serde_json::json!({"name": "app", "github": "acme/app", "description": "App"})).unwrap();
            }
            for r in dtech_aidlc_core::repos::load_hub(hub).unwrap() {
                text += &format!("| {} | test | 1 |\n", r.name);
            }
        }
        std::fs::write(intent::intent_dir(hub, id).join(s.artifact), text).unwrap();
    }

    /// Write, report and approve one stage (CLI path).
    fn pass(hub: &std::path::Path, id: &str, stage: &str) {
        write_art(hub, id, stage);
        intent::report(hub, "cli", Some(id), stage).unwrap();
        intent::approve(hub, id, stage, None).unwrap();
    }

    /// A new hub intent with every stage before `upto` passed and `upto` reported.
    fn intent_at(ctx: &Ctx, title: &str, upto: &str) -> String {
        let hub = hub_path(ctx);
        let id = intent::start(&hub, "cli", title, None).unwrap()["id"].as_str().unwrap().to_owned();
        for s in stages::STAGES.iter().take_while(|s| s.id != upto) {
            pass(&hub, &id, s.id);
        }
        write_art(&hub, &id, upto);
        intent::report(&hub, "cli", Some(&id), upto).unwrap();
        id
    }

    fn st_bytes(ctx: &Ctx, id: &str) -> Vec<u8> {
        std::fs::read(intent::intent_dir(&hub_path(ctx), id).join("state.json")).unwrap()
    }

    fn st(ctx: &Ctx, id: &str) -> serde_json::Value {
        serde_json::from_slice(&st_bytes(ctx, id)).unwrap()
    }

    fn gate_body(stage: &str, decision: &str, revision: &str, reason: Option<&str>) -> String {
        let mut v = serde_json::json!({"stage": stage, "decision": decision, "revision": revision});
        if let Some(r) = reason {
            v["reason"] = r.into();
        }
        v.to_string()
    }

    /// AC18: the gate route status table; every non-200 row leaves every state unchanged.
    #[test]
    fn gate_status_table() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "gate table", "deploy");
        let rev = st(&ctx, &id)["stages"]["deploy"]["revision"].as_str().unwrap().to_owned();
        assert_eq!(st(&ctx, &id)["stages"]["deploy"]["policy"], "human");
        // Current stage pending: Test approved, Deploy not reported.
        let pending = intent_at(&ctx, "gate pending", "test");
        intent::approve(&hub_path(&ctx), &pending, "test", None).unwrap();
        // A delegated stage (Test, by default) that is ready.
        let deleg = intent_at(&ctx, "gate delegated", "test");
        let deleg_rev = st(&ctx, &deleg)["stages"]["test"]["revision"].as_str().unwrap().to_owned();
        let ids = [id.clone(), pending.clone(), deleg.clone()];
        let snapshot = || ids.iter().map(|i| st_bytes(&ctx, i)).collect::<Vec<_>>();
        let before = snapshot();
        let gate = format!("/api/intents/{id}/gate");
        let ok = gate_body("deploy", "approve", &rev, Some("ok"));
        let auth = format!("Authorization: Bearer {token}\r\n");
        let cl = |b: &str| format!("Content-Length: {}\r\n", b.len());
        let raw = |method: &str, path: &str, host: &str, headers: String, body: &str| {
            request(&ctx, method, path, host, &headers, body.as_bytes())
        };
        let h = "127.0.0.1:12345";
        let rows: Vec<(&str, Response, u16, Option<&str>)> = vec![
            ("no auth", raw("POST", &gate, h, [ORIGIN, CT, &cl(&ok)].concat(), &ok), 401, None),
            ("wrong token", raw("POST", &gate, h, ["Authorization: Bearer nope\r\n", ORIGIN, CT, &cl(&ok)].concat(), &ok), 401, None),
            ("evil origin", raw("POST", &gate, h, [&auth, "Origin: http://evil.example\r\n", CT, &cl(&ok)].concat(), &ok), 403, None),
            ("no origin", raw("POST", &gate, h, [&auth, CT, &cl(&ok)].concat(), &ok), 403, None),
            ("bad host", raw("POST", &gate, "localhost:12345", [&auth, ORIGIN, CT, &cl(&ok)].concat(), &ok), 421, None),
            ("retry no auth", raw("POST", &format!("/api/intents/{id}/retry"), h, [ORIGIN, CT, &cl("{}")].concat(), "{}"), 401, None),
            ("retry bad host", raw("POST", &format!("/api/intents/{id}/retry"), "localhost:12345", [&auth, ORIGIN, CT, &cl("{}")].concat(), "{}"), 421, None),
            ("run GET", get_or(&ctx, "GET", &format!("/api/intents/{id}/run"), &token), 405, None),
            ("ai no auth", raw("PUT", "/api/settings/ai", h, [ORIGIN, CT, &cl("{}")].concat(), "{}"), 401, None),
            ("ai test bad host", raw("POST", "/api/settings/ai/test", "localhost:12345", [&auth, ORIGIN, CT, &cl("{}")].concat(), "{}"), 421, None),
            ("GET", get_or(&ctx, "GET", &gate, &token), 405, None),
            ("PUT", get_or(&ctx, "PUT", &gate, &token), 405, None),
            ("text/plain", raw("POST", &gate, h, [&auth, ORIGIN, "Content-Type: text/plain\r\n", &cl(&ok)].concat(), &ok), 415, None),
            ("5000", raw("POST", &gate, h, [&auth, ORIGIN, CT, "Content-Length: 5000\r\n"].concat(), ""), 413, None),
            ("nope!", post(&ctx, &gate, "nope!", &token), 400, None),
            ("[]", post(&ctx, &gate, "[]", &token), 400, None),
            ("unknown key", post(&ctx, &gate, r#"{"stage":"deploy","decision":"approve","revision":"r","x":1}"#, &token), 400, None),
            ("ship", post(&ctx, &gate, &gate_body("ship", "approve", &rev, None), &token), 400, Some("unknown_stage")),
            ("maybe", post(&ctx, &gate, &gate_body("deploy", "maybe", &rev, None), &token), 400, Some("bad_decision")),
            ("no revision", post(&ctx, &gate, r#"{"stage":"deploy","decision":"approve"}"#, &token), 400, None),
            ("empty revision", post(&ctx, &gate, &gate_body("deploy", "approve", "", None), &token), 400, None),
            ("revision number", post(&ctx, &gate, r#"{"stage":"deploy","decision":"approve","revision":1}"#, &token), 400, None),
            ("reason number", post(&ctx, &gate, &format!(r#"{{"stage":"deploy","decision":"approve","revision":"{rev}","reason":1}}"#), &token), 400, None),
            ("no intent", post(&ctx, "/api/intents/nope/gate", &ok, &token), 404, Some("no_intent")),
            ("not current", post(&ctx, &gate, &gate_body("design", "approve", &rev, None), &token), 409, Some("not_current_stage")),
            ("not ready", post(&ctx, &format!("/api/intents/{pending}/gate"), &gate_body("deploy", "approve", "r", None), &token), 409, Some("not_ready")),
            ("delegated", post(&ctx, &format!("/api/intents/{deleg}/gate"), &gate_body("test", "approve", &deleg_rev, None), &token), 409, Some("policy_delegated")),
            ("stale", post(&ctx, &gate, &gate_body("deploy", "approve", "fnv1a64:0:0", None), &token), 409, Some("stale_revision")),
        ];
        for (name, r, status, code) in rows {
            assert_eq!(r.status, status, "{name}: {}", r.body);
            if status == 405 {
                assert_eq!(allow(&r), Some("POST"), "{name}");
            }
            if let Some(c) = code {
                assert_eq!(json(&r), serde_json::json!({ "error": c }), "{name}");
            }
            assert!(!r.body.contains(&token), "{name}");
            assert_eq!(snapshot(), before, "{name} changed state");
        }
        let r = post(&ctx, &gate, &ok, &token);
        assert_eq!((r.status, &json(&r)["revision"]), (200, &serde_json::json!(rev)), "{}", r.body);
        assert_eq!(st(&ctx, &id)["stages"]["deploy"]["status"], "approved");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC16: the board history entry, and a blank reject reason is refused without a change.
    #[test]
    fn board_approve_history() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "history", "deploy");
        let rev = st(&ctx, &id)["stages"]["deploy"]["revision"].as_str().unwrap().to_owned();
        let gate = format!("/api/intents/{id}/gate");
        let before = st_bytes(&ctx, &id);
        let r = post(&ctx, &gate, &gate_body("deploy", "reject", &rev, Some("  ")), &token);
        assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "reason_required"})));
        let r = post(&ctx, &gate, &gate_body("deploy", "reject", &rev, None), &token);
        assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "reason_required"})));
        assert_eq!(st_bytes(&ctx, &id), before);
        assert_eq!(post(&ctx, &gate, &gate_body("deploy", "approve", &rev, Some("ok")), &token).status, 200);
        let s = st(&ctx, &id);
        let last = s["history"].as_array().unwrap().last().unwrap().clone();
        for (k, v) in [("decision", "approve"), ("actor", "local"), ("via", "board"), ("origin", "app"), ("reason", "ok"), ("note", "ok")] {
            assert_eq!(last[k], v, "{k}");
        }
        assert_eq!(last["revision"], rev.as_str());
        assert!(last["at"].is_string());
        assert_eq!((&s["stages"]["deploy"]["origin"], &s["stages"]["deploy"]["policy"]), (&serde_json::json!("app"), &serde_json::json!("human")));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC17: an artifact edited after report makes the loaded revision stale.
    #[test]
    fn stale_revision_board() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "stale", "design");
        let r1 = st(&ctx, &id)["stages"]["design"]["revision"].as_str().unwrap().to_owned();
        let spec = intent::intent_dir(&hub_path(&ctx), &id).join("spec.md");
        std::fs::write(&spec, std::fs::read_to_string(&spec).unwrap() + "\nedited\n").unwrap();
        let before = st_bytes(&ctx, &id);
        let r = post(&ctx, &format!("/api/intents/{id}/gate"), &gate_body("design", "approve", &r1, None), &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "stale_revision"})));
        assert_eq!(st_bytes(&ctx, &id), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC14 board half: a hub extension edited after report makes the loaded revision stale.
    #[test]
    fn stale_revision_on_ext_change() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "ext stale", "design");
        let r1 = st(&ctx, &id)["stages"]["design"]["revision"].as_str().unwrap().to_owned();
        assert!(st(&ctx, &id)["stages"]["design"]["extensions"]["revision"].is_string());
        let tpl = hub_path(&ctx).join(".dtech-aidlc/templates/design.md");
        std::fs::create_dir_all(tpl.parent().unwrap()).unwrap();
        std::fs::write(&tpl, "## Extra\nx\n").unwrap();
        let before = st_bytes(&ctx, &id);
        let r = post(&ctx, &format!("/api/intents/{id}/gate"), &gate_body("design", "approve", &r1, None), &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "stale_revision"})));
        assert_eq!(st_bytes(&ctx, &id), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC9 board half: a policy change never alters a stage that already opened.
    #[test]
    fn snapshot_vs_board() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let x = intent_at(&ctx, "before change", "deploy");
        let body = workflow_body(&ctx, &token, |v| v["gates"]["deploy"] = "delegated".into());
        assert_eq!(put(&ctx, "/api/settings/workflow", &body, &token).status, 200);
        let rows = json(&get(&ctx, &format!("/api/intents/{x}"), &token))["stages"].clone();
        assert_eq!(rows[4]["stage"], "deploy");
        assert_eq!(rows[4]["policy"], "human");
        let y = intent_at(&ctx, "after change", "deploy");
        assert_eq!(st(&ctx, &y)["stages"]["deploy"]["policy"], "delegated");
        let yrev = st(&ctx, &y)["stages"]["deploy"]["revision"].as_str().unwrap().to_owned();
        let r = post(&ctx, &format!("/api/intents/{y}/gate"), &gate_body("deploy", "approve", &yrev, None), &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "policy_delegated"})));
        let xrev = rows[4]["revision"].as_str().unwrap().to_owned();
        let r = post(&ctx, &format!("/api/intents/{x}/gate"), &gate_body("deploy", "approve", &xrev, None), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let e = &st(&ctx, &x)["stages"]["deploy"];
        assert_eq!((&e["status"], &e["policy"]), (&serde_json::json!("approved"), &serde_json::json!("human")));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC13: six rows with policy and revision; Build posts `review_revision` (git-backed hub).
    #[test]
    fn intent_rows_and_build_revision() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-C"])
                .arg(&hub)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(hub.join("README"), "hub\n").unwrap();
        git(&["add", "README"]);
        git(&["commit", "-q", "-m", "init"]);
        let id = intent::start(&hub, "cli", "build rows", None).unwrap()["id"].as_str().unwrap().to_owned();
        pass(&hub, &id, "plan");
        let body = workflow_body(&ctx, &token, |v| v["gates"]["build"] = "human".into());
        assert_eq!(put(&ctx, "/api/settings/workflow", &body, &token).status, 200);
        pass(&hub, &id, "design");
        // P2c R7: a plain hub intent builds in the frozen repo's worktree (a `file://` remote).
        let seed = parent.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        for args in [&["init", "-q", "-b", "main"][..], &["commit", "-q", "--allow-empty", "-m", "seed"]] {
            let ok = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-C"]).arg(&seed).args(args).status().unwrap();
            assert!(ok.success());
        }
        let bare = parent.join("remotes/acme/app.git");
        let ok = std::process::Command::new("git").args(["clone", "-q", "--bare"]).arg(&seed).arg(&bare).status().unwrap();
        assert!(ok.success());
        let frozen = dtech_aidlc_core::worktree::frozen(&hub, &st(&ctx, &id)).unwrap();
        dtech_aidlc_core::worktree::prepare(&hub, &id, &frozen, &ctx.tools.github_url, &[]).unwrap();
        write_art(&hub, &id, "build");
        let plan_rev = intent::report(&hub, "cli", Some(&id), "build").unwrap()["revision"].as_str().unwrap().to_owned();
        intent::agent_review(&hub, &id, "build", "plan-accept", &plan_rev, None).unwrap();
        std::fs::write(hub.join(".dtech-aidlc/worktrees").join(&id).join("app/feature.txt"), "implemented\n").unwrap();
        intent::report(&hub, "cli", Some(&id), "build").unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let rows = v["stages"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        for r in rows {
            for k in ["stage", "status", "artifact", "policy", "revision"] {
                assert!(r.get(k).is_some(), "{k} in {r}");
            }
        }
        assert!(v["history"].is_array());
        let s = st(&ctx, &id);
        assert_eq!(rows[0]["revision"], s["stages"]["plan"]["revision"]);
        assert_eq!(rows[2]["policy"], "human");
        let build_rev = rows[2]["revision"].as_str().unwrap().to_owned();
        assert_eq!(build_rev, s["stages"]["build"]["review_revision"].as_str().unwrap());
        assert!(build_rev.starts_with("build:"), "{build_rev}");
        assert_eq!((&rows[5]["policy"], &rows[5]["revision"]), (&serde_json::Value::Null, &serde_json::Value::Null));
        // The artifact viewer: text, path and the same revision; a missing file is null.
        let a = json(&get(&ctx, &format!("/api/intents/{id}/artifacts/build"), &token));
        assert_eq!((&a["stage"], &a["revision"]), (&serde_json::json!("build"), &serde_json::json!(build_rev)));
        assert!(a["text"].as_str().unwrap().starts_with("# build"));
        assert_eq!(a["path"], format!(".dtech-aidlc/intents/{id}/plan.md"));
        assert_eq!(json(&get(&ctx, &format!("/api/intents/{id}/artifacts/maintain"), &token))["text"], serde_json::Value::Null);
        assert_eq!(get(&ctx, &format!("/api/intents/{id}/artifacts/ship"), &token).status, 404);
        let r = get(&ctx, "/api/intents/nope/artifacts/plan", &token);
        assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "no_intent"})));
        let r = get(&ctx, "/api/intents/nope", &token);
        assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "no_intent"})));
        let r = post(&ctx, &format!("/api/intents/{id}/gate"), &gate_body("build", "approve", &build_rev, None), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(st(&ctx, &id)["stages"]["build"]["status"], "approved");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC6 HTTP half and the task route errors.
    #[test]
    fn tasks_api() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let add = r#"{"add":{"name":"payments-api","github":"acme/pay","description":"API"}}"#;
        assert_eq!(put(&ctx, "/api/settings/repos", add, &token).status, 200);
        let r = post(&ctx, "/api/tasks", r#"{"title":"Refunds","repo_hints":["payments-api"]}"#, &token);
        assert_eq!((r.status, &json(&r)["id"], &json(&r)["status"]), (200, &serde_json::json!("t-0001"), &serde_json::json!("New")));
        for (body, field) in [(r#"{"title":"  "}"#, "title"), (r#"{"title":"x","repo_hints":["nope"]}"#, "repo_hints")] {
            let r = post(&ctx, "/api/tasks", body, &token);
            assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "invalid_field", "field": field})), "{body}");
        }
        for body in [r#"{"title":1}"#, r#"{"title":"x","y":1}"#, r#"{"title":"x","repo_hints":"a"}"#, r#"{"description":"d"}"#, r#"{"title":"x","description":2}"#] {
            assert_eq!(json(&post(&ctx, "/api/tasks", body, &token)), serde_json::json!({"error": "bad_request"}), "{body}");
        }
        let start = |t: &str, title: &str| {
            let r = post(&ctx, &format!("/api/tasks/{t}/intents"), &format!(r#"{{"title":"{title}"}}"#), &token);
            assert_eq!(r.status, 200, "{}", r.body);
            json(&r)["id"].as_str().unwrap().to_owned()
        };
        let a = start("t-0001", "One");
        let b = start("t-0001", "Two");
        assert_eq!(st(&ctx, &a)["repo_hints"], serde_json::json!(["payments-api"]));
        for s in ["plan", "design", "build", "test"] {
            pass(&hub, &a, s);
        }
        for s in ["deploy", "maintain"] {
            intent::skip(&hub, &a, s, "not needed").unwrap();
        }
        pass(&hub, &b, "plan");
        let list = || json(&get(&ctx, "/api/tasks", &token))[0].clone();
        assert_eq!((&list()["suggest_done"], &list()["status"]), (&serde_json::json!(false), &serde_json::json!("Active")));
        intent::close(&hub, &b, "dropped").unwrap();
        assert_eq!((&list()["suggest_done"], &list()["status"]), (&serde_json::json!(true), &serde_json::json!("Active")));
        let t = json(&get(&ctx, "/api/tasks/t-0001", &token));
        let detail = t["intents_detail"].as_array().unwrap();
        assert_eq!(detail.len(), 2);
        assert_eq!(detail[0], serde_json::json!({"id": a, "title": "One", "stage": "done", "status": "done",
            "repos": [{"name": "payments-api", "why": "test", "deploy_order": 1, "branch": format!("aidlc/{a}")}], "runner": "queued"}));
        assert_eq!((&detail[1]["stage"], &detail[1]["status"]), (&serde_json::json!("closed"), &serde_json::json!("closed")));
        assert_eq!(post(&ctx, "/api/tasks", r#"{"title":"Twin"}"#, &token).status, 200);
        let r = post(&ctx, "/api/tasks/t-0002/done", "{}", &token);
        assert_eq!((r.status, &json(&r)["status"]), (200, &serde_json::json!("Done")));
        assert_eq!(post(&ctx, "/api/tasks/t-0002/done", r#"{"x":1}"#, &token).status, 400);
        let r = post(&ctx, "/api/tasks/t-0002/intents", r#"{"title":"Late"}"#, &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "task_done"})));
        let r = post(&ctx, "/api/tasks/t-0002/intents", r#"{"title":"Late","repo_hints":[],"x":1}"#, &token);
        assert_eq!(r.status, 400);
        for (method, path) in [("GET", "/api/tasks/t-0009"), ("POST", "/api/tasks/t-0009/done"), ("POST", "/api/tasks/t-0009/intents")] {
            let r = if method == "GET" { get(&ctx, path, &token) } else { post(&ctx, path, if path.ends_with("done") { "{}" } else { r#"{"title":"x"}"# }, &token) };
            assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "no_task"})), "{path}");
        }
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
        // Every hub route, GET and POST/PUT, valid and invalid (AC20).
        let (hctx, hparent, htoken) = fixture_hub(&[]);
        let id = intent_at(&hctx, "token check", "deploy");
        let rev = st(&hctx, &id)["stages"]["deploy"]["revision"].as_str().unwrap().to_owned();
        let mut hub_bodies = vec![];
        for (path, body) in [
            ("/api/tasks", r#"{"title":"T"}"#), ("/api/tasks", r#"{"title":""}"#), ("/api/tasks", "nope"),
            ("/api/tasks/t-0001/intents", r#"{"title":"I"}"#), ("/api/tasks/t-0001/intents", r#"{"x":1}"#),
            ("/api/tasks/t-0001/done", "{}"), ("/api/tasks/t-0009/done", "{}"),
            (&format!("/api/intents/{id}/gate"), &gate_body("deploy", "approve", "stale", None)),
            (&format!("/api/intents/{id}/gate"), r#"{"stage":"deploy"}"#),
            (&format!("/api/intents/{id}/gate"), &gate_body("deploy", "approve", &rev, Some("ok"))),
        ] {
            hub_bodies.push(post(&hctx, path, body, &htoken).body);
            hub_bodies.push(post(&hctx, path, body, "wrong").body);
        }
        for (path, body) in [
            ("/api/settings/general", r#"{"name":"N","description":""}"#), ("/api/settings/general", r#"{"name":""}"#),
            ("/api/settings/repos", r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#), ("/api/settings/repos", "{}"),
            ("/api/settings/workflow", r#"{"gates":{}}"#),
        ] {
            hub_bodies.push(put(&hctx, path, body, &htoken).body);
        }
        for t in ["/board", "/board/task/t-0001", &format!("/board/intent/{id}"), "/hub.js", "/api/app", "/api/tasks", "/api/tasks/t-0001",
            &format!("/api/intents/{id}"), &format!("/api/intents/{id}/artifacts/deploy"), "/api/intents/nope",
            "/api/settings/general", "/api/settings/repos", "/api/settings/workflow"] {
            hub_bodies.push(get(&hctx, t, &htoken).body);
            hub_bodies.push(get(&hctx, t, "wrong").body);
        }
        for b in &hub_bodies {
            assert!(!b.contains(&htoken), "token leaked: {}", &b[..b.len().min(200)]);
        }
        std::fs::remove_dir_all(hparent).unwrap();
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
        for (name, text) in [("index.html", INDEX), ("app.js", APP_JS), ("hub.js", HUB_JS), ("ext.js", EXT_JS), ("app.css", css)] {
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
        let get = |target: &str| request(&ctx, "GET", target, "127.0.0.1:12345", "", b"");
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
        // P2d: the Extensions view is a page in both modes (`/extensions` only without a hub).
        let r = request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!((r.status, r.content_type), (200, "text/html; charset=utf-8"));
        std::fs::remove_dir_all(parent).unwrap();
        let (hub, parent, _) = fixture_hub(&[]);
        let r = request(&hub, "GET", "/board/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!((r.status, r.content_type), (200, "text/html; charset=utf-8"));
        assert_eq!(request(&hub, "GET", "/extensions", "127.0.0.1:12345", "", b"").status, 404);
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
        assert!(APP_JS.contains("401") && APP_JS.contains("dtech-aidlc token show"));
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
                    "const SIGNIN = 'Token changed or missing. Open the link printed by dtech-aidlc-web, or run dtech-aidlc token show.';",
                ]
                .contains(&l);
            assert!(ok, "app.js uses the token outside the header: {l}");
        }
        for b in ["console.", "localStorage", "sessionStorage"] {
            assert!(!APP_JS.contains(b), "app.js contains {b}");
        }
        // hub.js never touches the token: it calls app.js's shared request helper.
        // The one exception names the GitHub PAT field (P2c D10), not the access value.
        for line in HUB_JS.lines().filter(|l| words(l) > 0) {
            assert!(line.trim().starts_with("//") || line.trim() == "const PAT_FIELD = 'token';", "hub.js names the token: {line}");
        }
        for b in ["console.", "localStorage", "sessionStorage", "Authorization"] {
            assert!(!HUB_JS.contains(b), "hub.js contains {b}");
        }
    }

    /// AC13: the board strings, and no HTML parsing (also in `assets_are_csp_safe`).
    #[test]
    fn hub_js_board_strings() {
        for s in ["'New'", "'Active'", "'Done'", "Mark Done?", "waiting for Design", "/api/usage", "'Approval'", "/gate", "revision"] {
            assert!(HUB_JS.contains(s), "hub.js lacks {s}");
        }
        assert!(HUB_JS.contains(STALE_TEXT));
        for b in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write"] {
            assert!(!HUB_JS.contains(b), "hub.js contains {b}");
        }
    }
    const STALE_TEXT: &str = "The artifact changed since this page loaded. Reload to review the new revision.";

    /// P2b board hooks: runner Retry/Run, Check access, GitHub settings; still no HTML parsing.
    #[test]
    fn hub_js_runner_and_github_hooks() {
        for x in ["/retry", "/run", "/api/settings/repos/check", "/api/settings/github", "hub-github", "Affected repos: chosen at Design",
            "Sign in: run dtech-aidlc github login in a terminal", "Check access", "'not-checked'"] {
            assert!(HUB_JS.contains(x), "hub.js lacks {x}");
        }
        assert!(!HUB_JS.contains("innerHTML"));
        assert!(INDEX.contains("id=\"hub-github\""));
    }

    /// P2c AC20: the GitHub method B panel (layout is a manual look).
    #[test]
    fn hub_js_github_b_hooks() {
        for x in ["'/api/settings/github/test'", "remove_token", "Pull requests RW", "GitHub sent no expiry", "method: method.value", "type: 'password'",
            "'/api/settings/github/login'", "rel: 'noopener'", "target: '_blank'", "send('DELETE', L)"] {
            assert!(HUB_JS.contains(x), "hub.js lacks {x}");
        }
        assert!(!HUB_JS.contains("innerHTML"));
    }

    /// P2c AC12, AC16: Settings -> AI and Agents, and the runner AI line, through `h()` only.
    #[test]
    fn hub_js_ai_hooks() {
        for x in ["aiGroup", "agentsGroup", "'/api/settings/ai'", "'/api/settings/ai/test'", "'/api/settings/agents'", "Resolved model",
            "'AI profile '", "Use a key made only for this hub; agents can read their own environment.",
            "Claude Code login on this machine is not verified; run Test", "keychain: fake (test)", "type: 'password'"] {
            assert!(HUB_JS.contains(x), "hub.js lacks {x}");
        }
        assert!(!HUB_JS.contains("innerHTML"));
        assert!(INDEX.contains("id=\"hub-ai\"") && INDEX.contains("id=\"hub-agents\""));
    }

    /// AC12: the Board link is added only after `/api/app` says hub; index.html has no `/board`.
    #[test]
    fn hub_js_hub_mode_only() {
        let gate = HUB_JS.find("if (app.mode === 'hub') {").expect("hub mode check");
        let board = HUB_JS.find("'Board')").expect("Board link");
        assert!(board > gate, "the Board link sits behind mode === 'hub'");
        assert!(HUB_JS.matches("'Board')").count() == 1);
        assert!(!INDEX.contains("/board"));
        assert!(INDEX.contains("<script src=\"/hub.js\" defer></script>"));
        assert!(APP_JS.contains("window.dtechApp = Object.freeze({ req, el, fmt, dur, onShow"));
    }

    /// AC10: hub name in the title and nav via textContent; Repo selector labels from the registry rows.
    #[test]
    fn hub_js_title_and_selector() {
        for s in ["document.title = hub.name", "lastChild.textContent = hub.name", "r.hub_name", "o.title = r.description"] {
            assert!(HUB_JS.contains(s), "hub.js lacks {s}");
        }
    }

    /// AC14: monitor rows of the active hub link to their board page.
    #[test]
    fn hub_js_monitor_links() {
        assert!(HUB_JS.contains("repo !== hub.root"));
        assert!(HUB_JS.contains("link('/board/intent/' + enc(id), id)"));
        // Board links keep the URL fragment.
        assert!(HUB_JS.contains("history.pushState(null, '', path + location.hash);"));
        assert!(APP_JS.contains("history.replaceState(null, '', '/board' + location.hash);"));
    }

    /// AC2 (board half): a gate on a missing intent is 404 and records no event.
    #[test]
    fn gate_on_missing_intent_records_nothing() {
        let (ctx, parent, token) = fixture_hub(&[]);
        intent::start(&hub_path(&ctx), "cli", "real", None).unwrap();
        let roots = home::roots(&ctx.home).unwrap();
        let count = || dtech_aidlc_core::telemetry::query(&roots, "limit=5000").unwrap()["events"].as_array().unwrap().len();
        let n = count();
        assert!(n > 0);
        let r = post(&ctx, "/api/intents/nope/gate", &gate_body("plan", "approve", "r", None), &token);
        assert_eq!((r.status, json(&r)["error"].clone()), (404, serde_json::json!("no_intent")), "{}", r.body);
        assert_eq!(count(), n);
        let ev = json(&get(&ctx, "/api/events?limit=5000", &token));
        assert!(ev["events"].as_array().unwrap().iter().all(|e| e["trace_id"] != "nope"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- P2b: runner, repos check and GitHub routes ----

    use dtech_aidlc_core::runner::{self as core_runner, Run};

    /// A hub with repos a..d (acme/a..d) and the fake gh (tests/fixtures/fake-gh.sh) in `tools.gh`.
    #[cfg(unix)]
    fn fixture_gh() -> (Ctx, PathBuf, String) {
        use std::os::unix::fs::PermissionsExt;
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let rows: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|n| format!(r#"{{"name":"{n}","github":"acme/{n}","description":"Repo {n}"}}"#))
            .collect();
        std::fs::write(dtech_aidlc_core::repos::path(&hub_path(&ctx)), format!(r#"{{"repos":[{}]}}"#, rows.join(","))).unwrap();
        let gh = parent.join("fakebin/gh");
        std::fs::create_dir_all(gh.parent().unwrap()).unwrap();
        let text = include_str!("../../../../tests/fixtures/fake-gh.sh").replace("__DIR__", &parent.display().to_string());
        std::fs::write(&gh, text).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        ctx.tools.gh = gh;
        assert!(ctx.tools.gh.starts_with(&parent) && ctx.tools.claude.starts_with(&parent));
        ctx.base_env.extend([("PATH".into(), "/usr/bin:/bin".into()), ("DTECH_AIDLC_HOME".into(), ctx.home.display().to_string())]);
        (ctx, parent, token)
    }

    fn gh_log(parent: &std::path::Path) -> String {
        std::fs::read_to_string(parent.join("gh.log")).unwrap_or_default()
    }

    /// A plain hub intent with a runner entry in `state`.
    fn managed(ctx: &Ctx, title: &str, state: &str) -> String {
        let hub = hub_path(ctx);
        let id = intent::start(&hub, "cli", title, None).unwrap()["id"].as_str().unwrap().to_owned();
        core_runner::run(&hub, &id, 1).unwrap();
        core_runner::update(&hub, &id, |cur| -> Result<Run, ()> {
            let mut r = cur.unwrap();
            r.state = state.into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        id
    }

    /// AC7: Retry needs bearer, Origin and Host like every write; only a blocked run is retried.
    #[test]
    fn retry_route_table() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = managed(&ctx, "blocked one", "blocked");
        let p = format!("/api/intents/{id}/retry");
        let cl = "Content-Length: 2\r\n";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let h = "127.0.0.1:12345";
        assert_eq!(request(&ctx, "POST", &p, h, &[ORIGIN, CT, cl].concat(), b"{}").status, 401);
        assert_eq!(request(&ctx, "POST", &p, h, &[&auth, "Origin: http://evil\r\n", CT, cl].concat(), b"{}").status, 403);
        assert_eq!(request(&ctx, "POST", &p, "localhost:12345", &[&auth, ORIGIN, CT, cl].concat(), b"{}").status, 421);
        assert_eq!(post(&ctx, &p, r#"{"x":1}"#, &token).status, 400);
        assert_eq!(core_runner::load(&hub_path(&ctx), &id).unwrap().unwrap().state, "blocked");
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!((r.status, json(&r)["runner"]["state"].clone()), (200, serde_json::json!("queued")), "{}", r.body);
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "not_blocked"})));
        let r = post(&ctx, "/api/intents/nope/retry", "{}", &token);
        assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "no_intent"})));
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(post(&m1, &p, "{}", &t1).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// AC7: Run puts an unmanaged intent under the runner once.
    #[test]
    fn run_route() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent::start(&hub_path(&ctx), "cli", "plain", None).unwrap()["id"].as_str().unwrap().to_owned();
        let p = format!("/api/intents/{id}/run");
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!((r.status, json(&r)["runner"]["state"].clone()), (200, serde_json::json!("queued")), "{}", r.body);
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!((r.status, json(&r)), (409, serde_json::json!({"error": "already_managed"})));
        assert_eq!(post(&ctx, "/api/intents/nope/run", "{}", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC6 (HTTP): after a failed session, only the board Retry spawns again.
    #[cfg(unix)]
    #[test]
    fn retry_respawns_once() {
        use std::os::unix::fs::PermissionsExt;
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let claude = parent.join("fakebin/fake-claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, include_str!("../../../../tests/fixtures/fake-claude.sh").replace("__DIR__", &parent.display().to_string())).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(parent.join("fake.mode"), "exit1").unwrap();
        ctx.tools.claude = claude;
        assert!(ctx.tools.claude.starts_with(&parent) && ctx.tools.gh.starts_with(&parent));
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "fails", None).unwrap()["id"].as_str().unwrap().to_owned();
        core_runner::run(&hub, &id, 1).unwrap();
        let env = vec![("PATH".into(), "/usr/bin:/bin".into()), ("DTECH_AIDLC_HOME".into(), ctx.home.display().to_string())];
        let mut r = dtech_aidlc_core::runner_loop::Runner::new(hub.clone(), ctx.home.clone(), ctx.tools.clone(), env);
        let calls = || std::fs::read_dir(parent.join("calls")).map(|d| d.count()).unwrap_or(0);
        let until_blocked = |r: &mut dtech_aidlc_core::runner_loop::Runner| {
            let t = std::time::Instant::now();
            loop {
                r.tick(dtech_aidlc_core::util::now_ms());
                if core_runner::load(&hub, &id).unwrap().unwrap().state == "blocked" {
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(10), "never blocked");
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        until_blocked(&mut r);
        assert_eq!(calls(), 1);
        r.tick(dtech_aidlc_core::util::now_ms());
        assert_eq!(calls(), 1);
        assert_eq!(post(&ctx, &format!("/api/intents/{id}/retry"), "{}", &token).status, 200);
        until_blocked(&mut r);
        let run = core_runner::load(&hub, &id).unwrap().unwrap();
        assert_eq!((calls(), run.retries), (2, 1));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC5 (HTTP): the intent GET carries the runner state and the log tail.
    #[test]
    fn intent_get_runner_and_log_tail() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let plain = intent::start(&hub, "cli", "unmanaged", None).unwrap()["id"].as_str().unwrap().to_owned();
        assert_eq!(json(&get(&ctx, &format!("/api/intents/{plain}"), &token))["runner"], serde_json::Value::Null);
        let id = managed(&ctx, "with log", "queued");
        let dir = intent::intent_dir(&hub, &id);
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        std::fs::write(dir.join("runs/plan-1.log"), "first\nsecond\nlast line\n").unwrap();
        core_runner::update(&hub, &id, |cur| -> Result<Run, ()> {
            let mut r = cur.unwrap();
            (r.state, r.pid, r.retries, r.spawns) = ("blocked".into(), Some(4242), 2, 3);
            (r.reason, r.log, r.started_at) = (Some("session exited 1 without reporting".into()), Some("runs/plan-1.log".into()), Some(5));
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let run = &v["runner"];
        assert!(run["log_tail"].as_str().unwrap().ends_with("last line"), "{run}");
        assert_eq!((&run["state"], &run["stage"], &run["pid"], &run["retries"], &run["spawns"]),
            (&serde_json::json!("blocked"), &serde_json::json!("plan"), &serde_json::json!(4242), &serde_json::json!(2), &serde_json::json!(3)));
        assert_eq!(run["reason"], "session exited 1 without reporting");
        assert_eq!(run["elapsed_ms"], serde_json::Value::Null);
        assert_eq!(v["repos"], serde_json::json!([]));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC15 (HTTP): `repos` is empty until Design is approved, then one row per frozen repo.
    #[test]
    fn intent_get_repos_before_and_after_freeze() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        std::fs::write(dtech_aidlc_core::repos::path(&hub), r#"{"repos":[{"name":"a","github":"acme/a","description":"A"},{"name":"b","github":"acme/b","description":"B"}]}"#).unwrap();
        dtech_aidlc_core::task::new(&hub, "T", "", vec![]).unwrap();
        let id = dtech_aidlc_core::task::add_intent(&hub, "cli", "t-0001", "freeze", None).unwrap()["id"].as_str().unwrap().to_owned();
        pass(&hub, &id, "plan");
        write_art(&hub, &id, "design");
        intent::report(&hub, "cli", Some(&id), "design").unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        assert_eq!(v["repos"], serde_json::json!([]));
        assert_eq!(v["runner"]["state"], "queued");
        intent::approve(&hub, &id, "design", None).unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let rows = v["repos"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{v}");
        for r in rows {
            assert_eq!(r["branch"], format!("aidlc/{id}"));
            assert_eq!((&r["pr"], &r["ci"]), (&serde_json::Value::Null, &serde_json::Value::Null));
        }
        let t = json(&get(&ctx, "/api/tasks/t-0001", &token));
        assert_eq!(t["intents_detail"][0]["runner"], "queued");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC18: Check access maps gh's answer; a gh failure writes nothing; plain repo edits never call gh.
    #[cfg(unix)]
    #[test]
    fn repos_check_table() {
        let (ctx, parent, token) = fixture_gh();
        let c = "/api/settings/repos/check";
        assert_eq!(put(&ctx, "/api/settings/repos", r#"{"add":{"name":"e","github":"acme/e","description":"E"}}"#, &token).status, 200);
        assert_eq!(put(&ctx, "/api/settings/repos", r#"{"edit":{"name":"e","repo":{"name":"e","github":"acme/e","description":"E2"}}}"#, &token).status, 200);
        assert_eq!(gh_log(&parent), "");
        let before = audit_lines(&ctx).len();
        let row = |r: &Response, n: &str| json(r)["repos"].as_array().unwrap().iter().find(|x| x["name"] == n).unwrap().clone();
        let r = post(&ctx, c, r#"{"name":"a"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!((&row(&r, "a")["access"], &row(&r, "a")["default_branch"]), (&serde_json::json!("push"), &serde_json::json!("main")));
        let r = post(&ctx, c, r#"{"name":"b"}"#, &token);
        assert_eq!(row(&r, "b")["access"], "read-only");
        let r = post(&ctx, c, r#"{"name":"c"}"#, &token);
        assert_eq!(row(&r, "c")["access"], "not-found");
        let file = dtech_aidlc_core::repos::path(&hub_path(&ctx));
        let stored = std::fs::read(&file).unwrap();
        let n = audit_lines(&ctx).len();
        let r = post(&ctx, c, r#"{"name":"d"}"#, &token);
        assert_eq!((r.status, json(&r)["error"].clone()), (502, serde_json::json!("gh_failed")), "{}", r.body);
        assert!(json(&r)["message"].as_str().unwrap().contains("not logged in"));
        assert_eq!(std::fs::read(&file).unwrap(), stored);
        assert_eq!(audit_lines(&ctx).len(), n);
        // a, b: access + default_branch; c: access.
        let lines = &audit_lines(&ctx)[before..];
        assert_eq!(lines.iter().map(|l| l["key"].as_str().unwrap()).collect::<Vec<_>>(), ["a.access", "a.default_branch", "b.access", "b.default_branch", "c.access"]);
        assert!(lines.iter().all(|l| l["group"] == "repos"));
        // Checking again changes nothing and audits nothing.
        assert_eq!(post(&ctx, c, r#"{"name":"a"}"#, &token).status, 200);
        assert_eq!(audit_lines(&ctx).len(), n);
        assert_eq!(post(&ctx, c, r#"{"name":"zz"}"#, &token).status, 404);
        assert_eq!(post(&ctx, c, r#"{"name":"a","x":1}"#, &token).status, 400);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC19: GitHub settings list, switch and sign out through the seam, each audited once, no token.
    #[cfg(unix)]
    #[test]
    fn github_settings_routes() {
        let (ctx, parent, token) = fixture_gh();
        let g = "/api/settings/github";
        let v = json(&get(&ctx, g, &token));
        assert_eq!(v["a"]["accounts"], serde_json::json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}]));
        assert!(!v.to_string().contains("gho_"));
        let r = put(&ctx, g, r#"{"switch":"bob"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(gh_log(&parent).lines().any(|l| l == "auth switch --hostname github.com --user bob"));
        assert_eq!(audit_lines(&ctx).len(), 1);
        let r = put(&ctx, g, r#"{"logout":"bob"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(gh_log(&parent).lines().any(|l| l == "auth logout --hostname github.com --user bob"));
        let lines = audit_lines(&ctx);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l["group"] == "github"));
        assert_eq!(lines[0]["key"], "account");
        assert_eq!((&lines[1]["key"], &lines[1]["old"], &lines[1]["new"]), (&serde_json::json!("account.logout"), &serde_json::json!("bob"), &serde_json::Value::Null));
        let text = std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/settings-audit.jsonl")).unwrap();
        assert!(!text.contains("gho_") && !text.contains("token"), "{text}");
        let log = gh_log(&parent);
        for body in [r#"{"merge":"x"}"#, r#"{"switch":"bad login!"}"#, r#"{"switch":"a","logout":"b"}"#, r#"{"switch":1}"#] {
            assert_eq!(put(&ctx, g, body, &token).status, 400, "{body}");
        }
        assert_eq!(gh_log(&parent), log);
        assert_eq!(audit_lines(&ctx).len(), 2);
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(get(&m1, g, &t1).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    // ---- P2c: Settings -> AI ----

    const AI_SECRET: &str = "sk-test-SECRET-1234";

    fn corp_body() -> String {
        serde_json::json!({"profile": {"name": "corp", "kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer",
            "models": {"sonnet": "gw-sonnet"}, "default_model": "sonnet"}}).to_string()
    }

    fn key_body(v: &str) -> String {
        serde_json::json!({"key": {"profile": "corp", "value": v}}).to_string()
    }

    /// The fake keychain file of the hub's `corp` key.
    fn corp_item(ctx: &Ctx, parent: &std::path::Path) -> PathBuf {
        let id = dtech_aidlc_core::config::hub_id(&hub_path(ctx), false).unwrap().unwrap();
        parent.join("keychain").join(util::hex(format!("dtech-aidlc-hub/{id}/ai/corp\ndtech-aidlc").as_bytes()))
    }

    /// AC10: the key goes to the keychain seam only, masked everywhere; Missing is 503.
    #[test]
    fn ai_key_routes() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let a = "/api/settings/ai";
        assert_eq!(put(&ctx, a, &corp_body(), &token).status, 200);
        let r = put(&ctx, a, &key_body(AI_SECRET), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(!r.body.contains("SECRET"));
        assert_eq!(std::fs::read_to_string(corp_item(&ctx, &parent)).unwrap(), AI_SECRET);
        let r = get(&ctx, a, &token);
        assert!(!r.body.contains("SECRET"), "{}", r.body);
        let v = json(&r);
        let corp = v["profiles"].as_array().unwrap().iter().find(|p| p["name"] == "corp").unwrap().clone();
        assert_eq!((&corp["key"], &v["keychain"]), (&serde_json::json!("****1234"), &serde_json::json!("fake (test)")));
        assert_eq!(put(&ctx, a, r#"{"remove_key":"corp"}"#, &token).status, 200);
        assert!(!corp_item(&ctx, &parent).exists());
        assert_eq!(put(&ctx, a, &key_body("bad"), &token).status, 400);
        assert_eq!(put(&ctx, a, r#"{"remove_key":"ghost"}"#, &token).status, 404);
        assert_eq!(put(&ctx, a, r#"{"active":"corp","delete":"corp"}"#, &token).status, 400);
        let mut missing = ctx;
        missing.base_env = vec![("DTECH_AIDLC_FAKE_KEYCHAIN".into(), "missing".into())];
        let r = put(&missing, a, &key_body(AI_SECRET), &token);
        assert_eq!((r.status, json(&r)["error"].as_str()), (503, Some("keychain_unavailable")));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC18: AI writes need the token, our Origin and our Host; Mode 1 is 404.
    #[test]
    fn ai_route_guards() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (m, p, b) in [("PUT", "/api/settings/ai", r#"{"active":"machine"}"#), ("POST", "/api/settings/ai/test", r#"{"profile":"machine"}"#)] {
            let cl = format!("Content-Length: {}\r\n", b.len());
            let h = "127.0.0.1:12345";
            assert_eq!(request(&ctx, m, p, h, &[ORIGIN, CT, &cl].concat(), b.as_bytes()).status, 401, "{p}");
            assert_eq!(request(&ctx, m, p, h, &[&auth, "Origin: http://evil\r\n", CT, &cl].concat(), b.as_bytes()).status, 403, "{p}");
            assert_eq!(request(&ctx, m, p, "localhost:12345", &[&auth, ORIGIN, CT, &cl].concat(), b.as_bytes()).status, 421, "{p}");
        }
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(put(&m1, "/api/settings/ai", r#"{"active":"machine"}"#, &t1).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// AC18: one audit line per AI change, never the key.
    #[test]
    fn ai_audit_lines() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let a = "/api/settings/ai";
        let mut alias = serde_json::from_str::<serde_json::Value>(&corp_body()).unwrap();
        alias["profile"]["models"]["sonnet"] = serde_json::json!("gw-sonnet-2");
        let n = serde_json::Value::Null;
        let j = |s: &str| serde_json::json!(s);
        let steps: Vec<(String, (&str, serde_json::Value, serde_json::Value))> = vec![
            (corp_body(), ("corp", n.clone(), j("endpoint"))),
            (key_body(AI_SECRET), ("corp.key", n.clone(), j("set"))),
            (key_body("sk-test-SECRET-5678"), ("corp.key", j("set"), j("replaced"))),
            (r#"{"remove_key":"corp"}"#.into(), ("corp.key", j("set"), j("removed"))),
            (alias.to_string(), ("corp.models.sonnet", j("gw-sonnet"), j("gw-sonnet-2"))),
            (r#"{"active":"corp"}"#.into(), ("active", j("machine"), j("corp"))),
            (r#"{"active":"machine"}"#.into(), ("active", j("corp"), j("machine"))),
            (r#"{"delete":"corp"}"#.into(), ("corp", j("endpoint"), n.clone())),
        ];
        for (body, (key, old, new)) in steps {
            let before = audit_lines(&ctx).len();
            let r = put(&ctx, a, &body, &token);
            assert_eq!(r.status, 200, "{body}: {}", r.body);
            let lines = &audit_lines(&ctx)[before..];
            assert_eq!(lines.len(), 1, "{body}");
            assert_eq!((&lines[0]["group"], &lines[0]["key"], &lines[0]["old"], &lines[0]["new"]), (&j("ai"), &j(key), &old, &new), "{body}");
        }
        let text = std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/settings-audit.jsonl")).unwrap();
        assert!(!text.contains("SECRET"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC16: the masked env preview, the unverified-machine warning, and resolved agent models.
    #[test]
    fn ai_get_preview_and_warn() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let a = "/api/settings/ai";
        let v = json(&get(&ctx, a, &token));
        assert_eq!((&v["active"], &v["warn_machine_unverified"]), (&serde_json::json!("machine"), &serde_json::json!(true)));
        assert_eq!(v["env_preview"], serde_json::json!([]));
        put(&ctx, a, &corp_body(), &token);
        put(&ctx, a, r#"{"active":"corp"}"#, &token);
        let v = json(&get(&ctx, a, &token));
        assert_eq!(v["env_preview"], serde_json::Value::Null);
        assert!(v["env_error"].as_str().unwrap().contains("AI profile corp: no key set"), "{v}");
        put(&ctx, a, &key_body(AI_SECRET), &token);
        let r = get(&ctx, a, &token);
        assert!(!r.body.contains("SECRET"));
        let v = json(&r);
        let preview = v["env_preview"].as_array().unwrap();
        assert!(preview.contains(&serde_json::json!(["ANTHROPIC_AUTH_TOKEN", "****1234"])), "{v}");
        assert!(preview.contains(&serde_json::json!(["ANTHROPIC_BASE_URL", "https://gw.example"])), "{v}");
        assert_eq!(v["warn_machine_unverified"], false);
        let g = json(&get(&ctx, "/api/settings/agents", &token));
        let rows = g["agents"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|r| r["resolved"].is_string() && r["resolved_source"].is_string()), "{g}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC15: saving a profile, the active profile or a key starts no process.
    #[test]
    fn ai_put_never_spawns() {
        let (ctx, parent, token) = fixture_hub(&[]);
        for b in [corp_body(), key_body(AI_SECRET), r#"{"active":"corp"}"#.into()] {
            assert_eq!(put(&ctx, "/api/settings/ai", &b, &token).status, 200, "{b}");
        }
        assert!(!parent.join("calls").exists());
        assert!(!hub_path(&ctx).join(".dtech-aidlc/ai-test").exists());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC12: the intent view carries the runner's per-stage AI record.
    #[test]
    fn intent_get_runner_ai() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "ai record", None).unwrap()["id"].as_str().unwrap().to_owned();
        runner::enqueue(&hub, &id, 1).unwrap();
        runner::update(&hub, &id, |cur| -> Result<runner::Run, ()> {
            let mut r = cur.unwrap();
            r.ai.insert("design".into(), serde_json::json!({"profile": "corp", "model": "gw-sonnet", "model_source": "default_model", "at": "t"}));
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        assert_eq!(v["runner"]["ai"]["design"]["model"], "gw-sonnet", "{v}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- P2c: GitHub method B ----

    const PAT: &str = "github_pat_TEST_SECRET_9876";

    fn pat_item(ctx: &Ctx, parent: &std::path::Path) -> PathBuf {
        let id = dtech_aidlc_core::config::hub_id(&hub_path(ctx), false).unwrap().unwrap();
        parent.join("keychain").join(util::hex(format!("dtech-aidlc-hub/{id}\ngithub-pat").as_bytes()))
    }

    fn gh_env_log(parent: &std::path::Path) -> String {
        std::fs::read_to_string(parent.join("gh.env.log")).unwrap_or_default()
    }

    /// AC19, AC23: method and token through PUT, the PAT only in the keychain seam, audited.
    #[cfg(unix)]
    #[test]
    fn github_b_token_routes() {
        let (ctx, parent, token) = fixture_gh();
        let g = "/api/settings/github";
        let before = audit_lines(&ctx).len();
        assert_eq!(put(&ctx, g, r#"{"method":"B"}"#, &token).status, 200);
        let r = put(&ctx, g, &serde_json::json!({"token": PAT}).to_string(), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(!r.body.contains("TEST_SECRET"));
        assert_eq!(std::fs::read_to_string(pat_item(&ctx, &parent)).unwrap(), PAT);
        let v = json(&get(&ctx, g, &token));
        assert_eq!((&v["method"], &v["b"]["set"], &v["b"]["last4"]), (&serde_json::json!("B"), &serde_json::json!(true), &serde_json::json!("****9876")));
        assert_eq!(put(&ctx, g, &serde_json::json!({"token": "github_pat_TEST_SECRET_0000"}).to_string(), &token).status, 200);
        assert_eq!(put(&ctx, g, r#"{"remove_token":true}"#, &token).status, 200);
        assert!(!pat_item(&ctx, &parent).exists());
        assert_eq!(put(&ctx, g, r#"{"token":"bad token"}"#, &token).status, 400);
        assert_eq!(put(&ctx, g, r#"{"method":"C"}"#, &token).status, 400);
        let lines = &audit_lines(&ctx)[before..];
        let got: Vec<(String, serde_json::Value, serde_json::Value)> =
            lines.iter().map(|l| (l["key"].as_str().unwrap().to_owned(), l["old"].clone(), l["new"].clone())).collect();
        let j = |s: &str| serde_json::json!(s);
        assert_eq!(got, vec![("method".into(), j("A"), j("B")), ("token".into(), serde_json::Value::Null, j("set")),
            ("token".into(), j("set"), j("replaced")), ("token".into(), j("set"), j("removed"))]);
        let text = std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/settings-audit.jsonl")).unwrap();
        assert!(!text.contains("TEST_SECRET"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `YYYY-MM-DD HH:MM:SS UTC`, as GitHub sends the expiry header, `days` from now plus a minute.
    fn expiry_in(days: i64) -> String {
        let iso = util::iso(util::now_ms() + days * 86_400_000 + 60_000);
        format!("{} {} UTC", &iso[..10], &iso[11..19])
    }

    /// AC20: a saved-token Test stores the expiry; 7 days or less warns; no header, no warning.
    #[cfg(unix)]
    #[test]
    fn github_b_expiry_warning() {
        let (ctx, parent, token) = fixture_gh();
        let g = "/api/settings/github";
        std::fs::write(parent.join("gh.token"), PAT).unwrap();
        put(&ctx, g, r#"{"method":"B"}"#, &token);
        put(&ctx, g, &serde_json::json!({"token": PAT}).to_string(), &token);
        for (days, warn) in [(Some(5), true), (Some(30), false), (None, false)] {
            match days {
                Some(d) => std::fs::write(parent.join("gh.expiry"), expiry_in(d)).unwrap(),
                None => { let _ = std::fs::remove_file(parent.join("gh.expiry")); }
            }
            let r = post(&ctx, "/api/settings/github/test", "{}", &token);
            assert_eq!(r.status, 200, "{}", r.body);
            assert_eq!(json(&r)["login"], "botuser");
            let b = json(&get(&ctx, g, &token))["b"].clone();
            assert_eq!((&b["expires_in_days"], &b["warn"]), (&serde_json::json!(days), &serde_json::json!(warn)), "{b}");
            assert_eq!(b["expires_at"].is_null(), days.is_none());
            assert_eq!(b["login"], "botuser");
        }
        // A pasted token is tested but not stored.
        std::fs::write(parent.join("gh.token"), "github_pat_TEST_SECRET_1111").unwrap();
        let r = post(&ctx, "/api/settings/github/test", r#"{"token":"github_pat_TEST_SECRET_1111"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(std::fs::read_to_string(pat_item(&ctx, &parent)).unwrap(), PAT);
        let r = post(&ctx, "/api/settings/github/test", "{}", &token);
        assert_eq!((r.status, json(&r)["message"].as_str()), (502, Some("token rejected (401)")));
        assert!(!std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/config.json")).unwrap().contains("TEST_SECRET"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC22: Check access follows method B and never falls back to the machine login.
    #[cfg(unix)]
    #[test]
    fn repos_check_uses_method_b() {
        let (ctx, parent, token) = fixture_gh();
        let g = "/api/settings/github";
        put(&ctx, g, r#"{"method":"B"}"#, &token);
        let (log, env_log) = (gh_log(&parent), gh_env_log(&parent));
        let r = post(&ctx, "/api/settings/repos/check", r#"{"name":"a"}"#, &token);
        assert_eq!((r.status, json(&r)["error"].as_str()), (409, Some("no_token")));
        assert_eq!((gh_log(&parent), gh_env_log(&parent)), (log, env_log));
        put(&ctx, g, &serde_json::json!({"token": PAT}).to_string(), &token);
        assert_eq!(post(&ctx, "/api/settings/repos/check", r#"{"name":"a"}"#, &token).status, 200);
        let last = gh_env_log(&parent).lines().last().unwrap().to_owned();
        assert_eq!(last, format!("GH_TOKEN-set:yes GH_CONFIG_DIR:{}", hub_path(&ctx).join(".dtech-aidlc/gh-b").display()));
        // Switch and sign out stay on the machine login.
        assert_eq!(put(&ctx, g, r#"{"switch":"bob"}"#, &token).status, 200);
        assert!(gh_env_log(&parent).lines().last().unwrap().starts_with("GH_TOKEN-set:no"), "{}", gh_env_log(&parent));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The GitHub B writes are guarded like every write.
    #[test]
    fn github_b_route_guards() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (m, p, b) in [("PUT", "/api/settings/github", r#"{"method":"B"}"#), ("POST", "/api/settings/github/test", "{}")] {
            let cl = format!("Content-Length: {}\r\n", b.len());
            let h = "127.0.0.1:12345";
            assert_eq!(request(&ctx, m, p, h, &[ORIGIN, CT, &cl].concat(), b.as_bytes()).status, 401, "{p}");
            assert_eq!(request(&ctx, m, p, h, &[&auth, "Origin: http://evil\r\n", CT, &cl].concat(), b.as_bytes()).status, 403, "{p}");
            assert_eq!(request(&ctx, m, p, "localhost:12345", &[&auth, ORIGIN, CT, &cl].concat(), b.as_bytes()).status, 421, "{p}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC24, in one test because the flow is process-wide: start, 409 while waiting, done with one
    /// `account` audit line, a failed login, the timeout, cancel; gh never outlives a case.
    /// The login statics are process-wide: the login tests run one at a time.
    static LOGIN_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    #[test]
    fn github_device_login_flow() {
        let _g = LOGIN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let fake = parent.join("fakebin/gh").display().to_string();
        let none_left = || {
            let o = std::process::Command::new("pgrep").args(["-f", &fake]).output().unwrap();
            assert!(String::from_utf8_lossy(&o.stdout).trim().is_empty(), "gh still running: {}", String::from_utf8_lossy(&o.stdout));
        };
        let wait_for = |state: &str| {
            let t = Instant::now();
            loop {
                let v = json(&get(&ctx, l, &token));
                if v["state"] == state {
                    return v;
                }
                assert!(t.elapsed() < Duration::from_secs(12), "still {v}");
                std::thread::sleep(Duration::from_millis(200));
            }
        };
        // Guards first.
        let cl = "Content-Length: 2\r\n";
        assert_eq!(request(&ctx, "POST", l, "127.0.0.1:12345", &[ORIGIN, CT, cl].concat(), b"{}").status, 401);
        let auth = format!("Authorization: Bearer {token}\r\n");
        assert_eq!(request(&ctx, "POST", l, "127.0.0.1:12345", &[&auth, "Origin: http://evil\r\n", CT, cl].concat(), b"{}").status, 403);
        assert_eq!(request(&ctx, "DELETE", l, "127.0.0.1:12345", &auth, b"").status, 403);
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        // 1. Success: waiting, 409, done, one audit line alice -> bob.
        let before = audit_lines(&ctx).len();
        let v = json(&post(&ctx, l, "{}", &token));
        assert_eq!((&v["state"], &v["code"], &v["url"]), (&serde_json::json!("waiting"), &serde_json::json!("AB12-CD34"), &serde_json::json!("https://github.com/login/device")));
        let r = post(&ctx, l, "{}", &token);
        assert_eq!((r.status, json(&r)["error"].as_str(), json(&r)["code"].as_str()), (409, Some("sign_in_running"), Some("AB12-CD34")));
        wait_for("done");
        wait_for("done");
        let lines = &audit_lines(&ctx)[before..];
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!((&lines[0]["key"], &lines[0]["old"], &lines[0]["new"]), (&serde_json::json!("account"), &serde_json::json!("alice"), &serde_json::json!("bob")));
        none_left();
        // 2. gh exits 1.
        std::fs::remove_file(parent.join("gh.active")).unwrap();
        std::fs::write(parent.join("gh.login.exit"), "1").unwrap();
        assert_eq!(post(&ctx, l, "{}", &token).status, 200);
        let v = wait_for("error");
        assert_eq!(v["message"], "fake: login failed");
        none_left();
        // 3. The timeout (3 s in tests) kills it.
        std::fs::write(parent.join("gh.login.exit"), "0").unwrap();
        std::fs::write(parent.join("gh.login.delay"), "10").unwrap();
        assert_eq!(post(&ctx, l, "{}", &token).status, 200);
        let v = wait_for("error");
        assert_eq!(v["message"], "timed out");
        none_left();
        // 4. Cancel.
        assert_eq!(post(&ctx, l, "{}", &token).status, 200);
        let r = request(&ctx, "DELETE", l, "127.0.0.1:12345", &[&auth, ORIGIN].concat(), b"");
        assert_eq!((r.status, json(&r)["state"].as_str()), (200, Some("idle")));
        none_left();
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        assert_eq!(audit_lines(&ctx).len(), before + 1);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC1: `POST /api/settings/ai/test` under method B with a PAT, an apikey key and a
    /// bearer key, and a fake claude that prints its env: no raw secret in either body.
    #[cfg(unix)]
    #[test]
    fn ai_test_route_masks() {
        use std::os::unix::fs::PermissionsExt;
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let kc = kc(&ctx);
        let secrets = ["ghp_TESTSECRET0000000000001", "sk-TESTSECRET000000000002", "bt-TESTSECRET0000000003"];
        github::set_method(&hub, "B").unwrap();
        github::set_token(&hub, &kc, secrets[0]).unwrap();
        ai::upsert_profile(&hub, "apikey", &serde_json::json!({"kind": "apikey"})).unwrap();
        let ep = serde_json::json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
        ai::upsert_profile(&hub, "corpb", &ep).unwrap();
        ai::set_key(&hub, &kc, "apikey", secrets[1]).unwrap();
        ai::set_key(&hub, &kc, "corpb", secrets[2]).unwrap();
        let claude = parent.join("fakebin/fake-claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, include_str!("../../../../tests/fixtures/fake-claude.sh").replace("__DIR__", &parent.display().to_string())).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(parent.join("fake.mode"), "probe-env").unwrap();
        ctx.tools.claude = claude;
        assert!(ctx.tools.claude.starts_with(&parent) && ctx.tools.gh.starts_with(&parent));
        ctx.base_env.push(("PATH".into(), "/usr/bin:/bin".into()));
        let mut bodies = String::new();
        for p in ["apikey", "corpb"] {
            let r = post(&ctx, "/api/settings/ai/test", &format!(r#"{{"profile":"{p}"}}"#), &token);
            assert!(r.status == 200 && r.body.contains("GH_TOKEN=…0001"), "{p}: {} {}", r.status, r.body);
            bodies += &r.body;
        }
        for s in secrets {
            assert!(!bodies.contains(s), "{s} in: {bodies}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `(response, elapsed)` of one call.
    fn timed(f: impl FnOnce() -> Response) -> (Response, Duration) {
        let t = Instant::now();
        let r = f();
        (r, t.elapsed())
    }

    /// P2d AC5: while `gh auth login` has not printed its code yet, GET login, GET github and a
    /// second POST answer at once.
    #[cfg(unix)]
    #[test]
    fn login_lock_not_held_across_gh() {
        let _g = LOGIN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let delete = || request(&ctx, "DELETE", l, "127.0.0.1:12345", &[&auth, ORIGIN].concat(), b"");
        delete();
        std::fs::write(parent.join("gh.login.predelay"), "3").unwrap();
        std::thread::scope(|s| {
            let a = s.spawn(|| post(&ctx, l, "{}", &token));
            std::thread::sleep(Duration::from_millis(300));
            let (r, e) = timed(|| get(&ctx, l, &token));
            assert!(e < Duration::from_secs(1), "GET login took {e:?}: {}", r.body);
            assert_eq!(json(&r)["state"], "idle");
            assert!(!a.is_finished());
            let (r, e) = timed(|| get(&ctx, "/api/settings/github", &token));
            assert!(e < Duration::from_secs(1) && r.status == 200, "GET github took {e:?}: {}", r.body);
            assert!(!a.is_finished());
            let (r, e) = timed(|| post(&ctx, l, "{}", &token));
            assert!(e < Duration::from_secs(1), "second POST took {e:?}: {}", r.body);
            assert_eq!((r.status, json(&r)["error"].as_str()), (409, Some("sign_in_running")));
            assert!(!a.is_finished());
            let r = a.join().unwrap();
            assert_eq!((r.status, json(&r)["code"].as_str()), (200, Some("AB12-CD34")), "{}", r.body);
        });
        assert_eq!(delete().status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC5b: a DELETE while the start is in flight cancels it; gh is killed before it ends.
    #[cfg(unix)]
    #[test]
    fn login_delete_cancels_start() {
        let _g = LOGIN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let delete = || request(&ctx, "DELETE", l, "127.0.0.1:12345", &[&auth, ORIGIN].concat(), b"");
        delete();
        for (f, v) in [("gh.login.predelay", "2"), ("gh.login.delay", "1"), ("gh.login.exit", "0")] {
            std::fs::write(parent.join(f), v).unwrap();
        }
        std::thread::scope(|s| {
            let a = s.spawn(|| post(&ctx, l, "{}", &token));
            std::thread::sleep(Duration::from_millis(300));
            let (r, e) = timed(delete);
            assert!(e < Duration::from_secs(1) && r.status == 200, "DELETE took {e:?}: {} {}", r.status, r.body);
            let r = a.join().unwrap();
            assert_eq!((r.status, json(&r)["error"].as_str()), (409, Some("sign_in_cancelled")), "{}", r.body);
        });
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        std::thread::sleep(Duration::from_secs(3));
        assert!(!parent.join("gh.active").exists(), "gh finished its sign-in");
        assert_eq!(delete().status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `git -c user… -C <dir> <args>`, asserted; trimmed stdout.
    fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-C"])
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// Hub repos with `file://` remotes (`remotes/acme/<name>.git`) holding `files`, and their base
    /// clones under `<hub>/.dtech-aidlc/repos/`. Returns each repo's `origin/main` sha.
    fn ext_repos(ctx: &Ctx, parent: &std::path::Path, repos: &[(&str, &[(&str, &str)])]) -> Vec<String> {
        let hub = hub_path(ctx);
        let mut shas = Vec::new();
        for (name, files) in repos {
            let seed = parent.join("seeds").join(name);
            std::fs::create_dir_all(&seed).unwrap();
            git_in(&seed, &["init", "-q", "-b", "main"]);
            std::fs::write(seed.join("README"), "r\n").unwrap();
            for (rel, text) in *files {
                std::fs::create_dir_all(seed.join(rel).parent().unwrap()).unwrap();
                std::fs::write(seed.join(rel), text).unwrap();
            }
            git_in(&seed, &["add", "-A"]);
            git_in(&seed, &["commit", "-q", "-m", "seed"]);
            let bare = parent.join(format!("remotes/acme/{name}.git"));
            git_in(parent, &["clone", "-q", "--bare", seed.to_str().unwrap(), bare.to_str().unwrap()]);
            dtech_aidlc_core::repos::add_hub(&hub, &serde_json::json!({"name": name, "github": format!("acme/{name}"), "description": "r"})).unwrap();
            let r = dtech_aidlc_core::repos::load_hub(&hub).unwrap().into_iter().find(|r| r.name == *name).unwrap();
            let clone = dtech_aidlc_core::worktree::ensure_clone(&hub, &r, &ctx.tools.github_url, &[]).unwrap();
            shas.push(git_in(&clone, &["rev-parse", "origin/main"]));
        }
        shas
    }

    fn hub_file(ctx: &Ctx, rel: &str, text: &str) {
        let p = hub_path(ctx).join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// P2d AC16: the hub listing (7 agents, 6 templates, flags) and the detail read from `origin/main`.
    #[test]
    fn extensions_list_hub() {
        let (ctx, parent, token) = fixture_hub(&[]);
        hub_file(&ctx, ".dtech-aidlc/templates/design.md", "## Hub notes\nh\n");
        hub_file(&ctx, ".dtech-aidlc/templates/plan.md", "## Extra\nh\n");
        let shas = ext_repos(&ctx, &parent, &[
            ("a", &[(".dtech-aidlc/templates/design.md", "## A notes\na\n")]),
            ("b", &[(".dtech-aidlc/agents/dtech-aidlc-designer.md", "Be careful.\n"), (".dtech-aidlc/templates/plan.md", "## extra\nb\n")]),
        ]);
        let r = get(&ctx, "/api/extensions", &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        assert_eq!(v["mode"], "hub");
        assert_eq!(v["repos"], serde_json::json!([
            {"name": "a", "source": "origin/main", "base": shas[0], "error": null},
            {"name": "b", "source": "origin/main", "base": shas[1], "error": null},
        ]));
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.iter().filter(|i| i["kind"] == "agent").count(), 7);
        assert_eq!(items.iter().filter(|i| i["kind"] == "template").count(), 6);
        let item = |k: &str, n: &str| items.iter().find(|i| i["kind"] == k && i["name"] == n).unwrap().clone();
        let design = item("template", "design");
        assert_eq!((&design["hub"]["present"], &design["repos"]["a"]["present"], &design["repos"]["b"]["present"]), (&true.into(), &true.into(), &false.into()));
        assert_eq!(design["conflict"], false);
        assert_eq!(item("template", "plan")["conflict"], true, "hub ## Extra vs repo b ## extra");
        assert_eq!(item("agent", "dtech-aidlc-designer")["repos"]["b"]["present"], true);
        assert_eq!(item("agent", "dtech-aidlc-designer")["hub"]["present"], false);
        assert_eq!(v["audit"], serde_json::json!([]));
        let d = json(&get(&ctx, "/api/extensions/template/design", &token));
        assert_eq!((&d["kind"], &d["name"], &d["path"]), (&"template".into(), &"design".into(), &".dtech-aidlc/templates/design.md".into()));
        assert!(d["standard"].as_str().unwrap().contains("## "), "{d}");
        assert_eq!(d["hub"]["text"], "## Hub notes\nh\n");
        assert_eq!((&d["repos"][0]["source"], &d["repos"][0]["base"], &d["repos"][0]["text"]), (&"origin/main".into(), &shas[0].clone().into(), &"## A notes\na\n".into()));
        assert_eq!(d["errors"], serde_json::json!([]));
        let pa = d["preview"]["a"].as_str().unwrap();
        assert!(pa.contains("<!-- hub layer · ") && pa.contains("Hub notes") && pa.contains(&format!("<!-- repo layer · a @ {} · ", &shas[0][..7])) && pa.contains("A notes"), "{pa}");
        assert!(!d["preview"]["-"].as_str().unwrap().contains("A notes"));
        let d = json(&get(&ctx, "/api/extensions/template/plan", &token));
        assert!(d["errors"][0].as_str().unwrap().starts_with("duplicate template heading: ## Extra"), "{d}");
        assert_eq!(get(&ctx, "/api/extensions/agent/evil", &token).status, 404);
        assert_eq!(get(&ctx, "/api/extensions/skill/design", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC17 (GET half): Mode 1 lists the registered roots from their working copy.
    #[test]
    fn extensions_mode1_read_only() {
        let (ctx, parent, token) = fixture(&["p"]);
        std::fs::create_dir_all(parent.join("p/.dtech-aidlc/templates")).unwrap();
        std::fs::write(parent.join("p/.dtech-aidlc/templates/design.md"), "## P notes\np\n").unwrap();
        let r = request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!((r.status, r.content_type), (200, "text/html; charset=utf-8"));
        assert_eq!(request(&ctx, "GET", "/board/extensions", "127.0.0.1:12345", "", b"").status, 404);
        let v = json(&get(&ctx, "/api/extensions", &token));
        assert_eq!((&v["mode"], &v["hub"]), (&"repo".into(), &serde_json::Value::Null));
        assert_eq!(v["repos"], serde_json::json!([{"name": "p", "source": "working-copy", "base": null, "error": null}]));
        let design = v["items"].as_array().unwrap().iter().find(|i| i["name"] == "design").unwrap().clone();
        assert_eq!((&design["hub"], &design["repos"]["p"]["present"]), (&serde_json::Value::Null, &true.into()));
        let d = json(&get(&ctx, "/api/extensions/template/design", &token));
        assert!(d["preview"]["p"].as_str().unwrap().contains("P notes"), "{d}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC21: approved stage rows carry the recorded revisions; the badge route previews them.
    #[test]
    fn intent_stage_extensions_route() {
        let (ctx, parent, token) = fixture_hub(&[]);
        hub_file(&ctx, ".dtech-aidlc/agents/dtech-aidlc-planner.md", "Plan carefully.\n");
        let id = intent_at(&ctx, "badges", "design");
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let rows = v["stages"].as_array().unwrap();
        let plan = rows.iter().find(|r| r["stage"] == "plan").unwrap();
        assert!(plan["extensions"]["hub"].is_string() && plan["extensions"]["repo"].is_null(), "{plan}");
        assert_eq!(plan["ext_stale"], serde_json::Value::Null);
        let test = rows.iter().find(|r| r["stage"] == "test").unwrap();
        assert_eq!((&test["extensions"], &test["ext_stale"]), (&serde_json::Value::Null, &serde_json::Value::Null));
        let r = get(&ctx, &format!("/api/intents/{id}/extensions/plan"), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let b = json(&r);
        assert!(b["current"]["preview"].as_str().unwrap().contains("Plan carefully."), "{b}");
        assert_eq!(b["changed"], false);
        assert_eq!(get(&ctx, &format!("/api/intents/{id}/extensions/nope"), &token).status, 404);
        assert_eq!(get(&ctx, "/api/intents/missing-id/extensions/plan", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC13f (http half): an invalid hub template still lets the intent page load.
    #[test]
    fn intent_get_extension_error() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "bad ext", None).unwrap()["id"].as_str().unwrap().to_owned();
        let std_heading = stages::get("plan").unwrap().headings()[0];
        hub_file(&ctx, ".dtech-aidlc/templates/plan.md", &format!("## {}\nx\n", std_heading.to_lowercase()));
        let r = get(&ctx, &format!("/api/intents/{id}"), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let e = json(&r)["extension_error"].as_str().unwrap().to_owned();
        assert!(e.starts_with("extensions invalid:") && e.contains("templates/plan.md"), "{e}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn ext_body(content: &str, revision: Option<&str>, dry_run: Option<bool>) -> String {
        let mut v = serde_json::json!({"content": content, "revision": revision});
        if let Some(d) = dry_run {
            v["dry_run"] = d.into();
        }
        v.to_string()
    }

    /// Every file under `<hub>/.dtech-aidlc` with its bytes (the "nothing written" compare).
    fn hub_tree(ctx: &Ctx) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        listing(&hub_path(ctx).join(".dtech-aidlc")).into_iter().map(|p| {
            let b = if p.is_file() { Some(std::fs::read(&p).unwrap()) } else { None };
            (p, b)
        }).collect()
    }

    fn ext_audit(ctx: &Ctx) -> Vec<serde_json::Value> {
        std::fs::read_to_string(hub_path(ctx).join(".dtech-aidlc/extensions-audit.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// One raw request over a real socket to a hub server; the whole reply.
    fn over_socket(ctx: &Ctx, parent: &std::path::Path, path: &str, body: &str, token: &str) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (home, hub, tools) = (ctx.home.clone(), ctx.hub.clone(), test_tools(parent));
        std::thread::spawn(move || serve(listener, home, hub, tools, vec![]));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "PUT {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        let _ = s.write_all(body.as_bytes());
        let _ = s.flush();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    const DESIGN_PUT: &str = "/api/extensions/hub/template/design";

    /// P2d AC19a: bearer, Origin and Host come first; nothing is written.
    #[test]
    fn ext_put_auth_origin_host() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let before = hub_tree(&ctx);
        let body = ext_body("## Extra\nx\n", None, None);
        let len = format!("Content-Length: {}\r\n", body.len());
        let r = request(&ctx, "PUT", DESIGN_PUT, "127.0.0.1:12345", &format!("{ORIGIN}{CT}{len}"), body.as_bytes());
        assert_eq!((r.status, json(&r)), (401, serde_json::json!({"error": "unauthorized"})));
        let auth = format!("Authorization: Bearer {token}\r\n");
        let r = request(&ctx, "PUT", DESIGN_PUT, "127.0.0.1:12345", &format!("{auth}Origin: http://evil.example\r\n{CT}{len}"), body.as_bytes());
        assert_eq!((r.status, json(&r)), (403, serde_json::json!({"error": "origin_rejected"})));
        let r = request(&ctx, "PUT", DESIGN_PUT, "localhost:12345", &format!("{auth}{ORIGIN}{CT}{len}"), body.as_bytes());
        assert_eq!((r.status, json(&r)), (421, serde_json::json!({"error": "host_rejected"})));
        assert_eq!(hub_tree(&ctx), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19b: an invalid template is 400 `extension_invalid` with errors; nothing changes.
    #[test]
    fn ext_put_invalid() {
        let (ctx, parent, token) = fixture_hub(&[]);
        hub_file(&ctx, ".dtech-aidlc/templates/design.md", "## Old\nx\n");
        let rev = dtech_aidlc_core::util::fingerprint(b"## Old\nx\n");
        let before = hub_tree(&ctx);
        let r = put(&ctx, DESIGN_PUT, &ext_body("preamble\n## Extra\nx\n", Some(&rev), None), &token);
        assert_eq!(r.status, 400, "{}", r.body);
        let v = json(&r);
        assert_eq!(v["error"], "extension_invalid");
        assert!(v["errors"][0].as_str().unwrap().contains("content before its first ## heading"), "{v}");
        let r = put(&ctx, DESIGN_PUT, &ext_body("## x\n", Some(&rev), Some(true)), &token);
        assert_eq!((r.status, json(&r)["errors"].as_array().unwrap().is_empty()), (200, false), "empty section, dry run");
        for body in [r###"{"content":"## A\nx\n"}"###, r#"{"content":1,"revision":null}"#, r#"{"content":"x","revision":1}"#, r#"{"content":"x","revision":null,"dry_run":"yes"}"#, r#"{"content":"x","revision":null,"extra":1}"#] {
            let r = put(&ctx, DESIGN_PUT, body, &token);
            assert_eq!((r.status, json(&r)), (400, serde_json::json!({"error": "bad_request"})), "{body}");
        }
        assert_eq!(hub_tree(&ctx), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19c and AC18: a dry run writes nothing; the real PUT writes, audits once, and
    /// `GET /api/extensions` shows that revision first.
    #[test]
    fn ext_put_writes_and_audits() {
        let (ctx, parent, token) = fixture_hub(&[]);
        ext_repos(&ctx, &parent, &[("a", &[(".dtech-aidlc/templates/design.md", "## Extra\na\n")])]);
        let before = hub_tree(&ctx);
        let r = put(&ctx, DESIGN_PUT, &ext_body("## EXTRA\nh\n", None, Some(true)), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        assert!(v["errors"][0].as_str().unwrap().starts_with("duplicate template heading: ## EXTRA in hub "), "{v}");
        assert_eq!(hub_tree(&ctx), before, "dry run writes nothing");
        let r = put(&ctx, DESIGN_PUT, &ext_body("## Hub only\nh\n", None, Some(true)), &token);
        let v = json(&r);
        assert_eq!((r.status, &v["errors"]), (200, &serde_json::json!([])));
        assert!(v["preview"]["a"].as_str().unwrap().contains("Hub only"), "{v}");
        assert_eq!(hub_tree(&ctx), before);
        let r = put(&ctx, DESIGN_PUT, &ext_body("## Hub only\nh\n", None, None), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        let rev = dtech_aidlc_core::util::fingerprint(b"## Hub only\nh\n");
        assert_eq!((&v["layer"], &v["kind"], &v["name"], &v["path"], &v["revision"]), (&"hub".into(), &"template".into(), &"design".into(), &".dtech-aidlc/templates/design.md".into(), &rev.clone().into()));
        assert_eq!(std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/templates/design.md")).unwrap(), "## Hub only\nh\n");
        let audit = ext_audit(&ctx);
        assert_eq!(audit.len(), 1);
        let mut keys: Vec<&str> = audit[0].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["actor", "at", "kind", "layer", "name", "revision"]);
        assert_eq!((&audit[0]["layer"], &audit[0]["actor"], &audit[0]["revision"]), (&"hub".into(), &"local".into(), &rev.clone().into()));
        assert_eq!(json(&get(&ctx, "/api/extensions", &token))["audit"][0]["revision"], rev.as_str());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19d: the repo layer is read-only here; the base clone and a worktree stay clean.
    #[test]
    fn ext_put_repo_refused() {
        let (ctx, parent, token) = fixture_hub(&[]);
        ext_repos(&ctx, &parent, &[("a", &[])]);
        let clone = hub_path(&ctx).join(".dtech-aidlc/repos/a");
        let wt = hub_path(&ctx).join(".dtech-aidlc/worktrees/x/a");
        git_in(&clone, &["worktree", "add", "-q", "-b", "aidlc/x", wt.to_str().unwrap()]);
        let before = hub_tree(&ctx);
        let r = put(&ctx, "/api/extensions/repo/template/design", &ext_body("## Extra\nx\n", None, None), &token);
        assert_eq!((r.status, json(&r)), (403, serde_json::json!({"error": "repo_layer_read_only"})));
        assert_eq!(git_in(&clone, &["status", "--porcelain"]), "");
        assert_eq!(git_in(&wt, &["status", "--porcelain"]), "");
        assert_eq!(hub_tree(&ctx), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19e: unknown names, encoded slashes and extra segments never reach the disk; a
    /// symlinked `templates` dir is refused. P2d AC17 PUT half: Mode 1 has no PUT route.
    #[test]
    fn ext_put_paths() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let before = hub_tree(&ctx);
        let body = ext_body("## Extra\nx\n", None, None);
        for p in ["/api/extensions/hub/skill/x", "/api/extensions/hub/agent/evil", "/api/extensions/hub/agent/..%2F..%2Fconfig"] {
            let r = put(&ctx, p, &body, &token);
            assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "not_found"})), "{p}");
        }
        let r = put(&ctx, "/api/extensions/hub/template/../config", &body, &token);
        assert_eq!((r.status, json(&r)), (405, serde_json::json!({"error": "method_not_allowed"})));
        assert_eq!(hub_tree(&ctx), before);
        assert!(ext_audit(&ctx).is_empty());
        let outside = parent.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, hub_path(&ctx).join(".dtech-aidlc/templates")).unwrap();
        let r = put(&ctx, DESIGN_PUT, &body, &token);
        assert_eq!(r.status, 409, "{}", r.body);
        assert_eq!(json(&r)["error"], "extension_unsafe");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert!(ext_audit(&ctx).is_empty());
        // A symlinked target file is refused too.
        std::fs::remove_file(hub_path(&ctx).join(".dtech-aidlc/templates")).unwrap();
        hub_file(&ctx, ".dtech-aidlc/notes.md", "n\n");
        std::fs::create_dir_all(hub_path(&ctx).join(".dtech-aidlc/agents")).unwrap();
        std::os::unix::fs::symlink(hub_path(&ctx).join(".dtech-aidlc/notes.md"), hub_path(&ctx).join(".dtech-aidlc/agents/dtech-aidlc-planner.md")).unwrap();
        let rev = dtech_aidlc_core::util::fingerprint(b"n\n");
        let r = put(&ctx, "/api/extensions/hub/agent/dtech-aidlc-planner", &ext_body("Be brief.\n", Some(&rev), None), &token);
        assert_eq!((r.status, json(&r)["error"].clone()), (409, "extension_unsafe".into()), "{}", r.body);
        assert_eq!(std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/notes.md")).unwrap(), "n\n");
        std::fs::remove_dir_all(parent).unwrap();
        // Mode 1: 404, nothing written.
        let (m1, parent, token) = fixture(&["p"]);
        let before = listing(&parent);
        let r = put(&m1, "/api/extensions/hub/agent/dtech-aidlc-planner", &body, &token);
        assert_eq!((r.status, json(&r)), (404, serde_json::json!({"error": "not_found"})));
        assert_eq!(listing(&parent), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19f: the 64 KiB body cap (over a socket), the 32 KiB content cap, a stale revision,
    /// and an empty content that deletes and audits `revision: null`.
    #[test]
    fn ext_put_caps_and_revision() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let before = hub_tree(&ctx);
        let huge = ext_body(&format!("## Extra\n{}\n", "x".repeat(65 * 1024)), None, None);
        let out = over_socket(&ctx, &parent, DESIGN_PUT, &huge, &token);
        assert!(out.starts_with("HTTP/1.1 413 ") && out.contains("body_too_large"), "{out}");
        let big = ext_body(&format!("## Extra\n{}\n", "x".repeat(33 * 1024)), None, None);
        let out = over_socket(&ctx, &parent, DESIGN_PUT, &big, &token);
        assert!(out.starts_with("HTTP/1.1 400 ") && out.contains(r#"{"error":"invalid_field","field":"content"}"#), "{out}");
        assert_eq!(hub_tree(&ctx), before);
        // A 20 KiB content is read in full over the socket and saved.
        let ok = format!("## Extra\n{}\n", "y".repeat(20 * 1024));
        let out = over_socket(&ctx, &parent, DESIGN_PUT, &ext_body(&ok, None, None), &token);
        assert!(out.starts_with("HTTP/1.1 200 "), "{}", &out[..out.len().min(300)]);
        let rev = dtech_aidlc_core::util::fingerprint(ok.as_bytes());
        let r = put(&ctx, DESIGN_PUT, &ext_body("## Other\nz\n", None, None), &token);
        assert_eq!((r.status, json(&r)["error"].clone()), (409, "stale_revision".into()));
        let r = put(&ctx, DESIGN_PUT, &ext_body("## Other\nz\n", Some("fnv1a64:0000000000000000:1"), None), &token);
        assert_eq!((r.status, json(&r)["error"].clone()), (409, "stale_revision".into()));
        let r = put(&ctx, DESIGN_PUT, &ext_body("  \n", Some(&rev), None), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(json(&r)["revision"], serde_json::Value::Null);
        assert!(!hub_path(&ctx).join(".dtech-aidlc/templates/design.md").exists());
        let audit = ext_audit(&ctx);
        assert_eq!((audit.len(), &audit[1]["revision"]), (2, &serde_json::Value::Null));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC7: the empty-hub banner strings in `hub.js`.
    #[test]
    fn hub_js_ext_badges() {
        // R21: per-stage badges from the recorded revisions open the stage's resolved brief.
        for l in ["'ext: hub · '", "'ext: repo · '", "'/extensions/'", "extension_error", "ext_stale",
                  "changed since this stage ran", "extBadges(id, r)", "d.showModal()"] {
            assert!(HUB_JS.contains(l), "{l}");
        }
    }

    #[test]
    fn hub_js_empty_hub_banner() {
        for want in ["Add a repo in Settings → Repos", "/settings#hub-repos", "function repoBanner", "repos.length > 0", "repoBanner(repos)", "repoBanner(rs.repos || [])"] {
            assert!(HUB_JS.contains(want), "{want}");
        }
    }

    /// P2d D8: `/ext.js` is served like `/hub.js` and loaded by `index.html` after it.
    #[test]
    fn ext_js_served_and_csp_safe() {
        let (ctx, parent, _) = fixture(&[]);
        let r = request(&ctx, "GET", "/ext.js", "127.0.0.1:12345", "", b"");
        assert_eq!((r.status, r.content_type), (200, "text/javascript; charset=utf-8"));
        assert_eq!(r.body, EXT_JS);
        assert_eq!(request(&ctx, "GET", "/ext.js?x=1", "127.0.0.1:12345", "", b"").status, 404);
        let (hub_js, ext_js) = (INDEX.find("<script src=\"/hub.js\" defer>").unwrap(), INDEX.find("<script src=\"/ext.js\" defer>").unwrap());
        assert!(ext_js > hub_js);
        assert!(INDEX.contains("<main id=\"view-extensions\"") && HUB_JS.contains("window.DtechHub = Object.freeze({ h, getJson, problem, send, modal })"));
        assert!(EXT_JS.contains("textContent") && !EXT_JS.contains("innerHTML"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC17 (asset half): Save and the PUT exist only in hub mode, through one helper.
    #[test]
    fn ext_js_mode_gates_save() {
        assert!(EXT_JS.contains("if (S.mode === 'hub') {"));
        assert_eq!(EXT_JS.matches("'PUT'").count(), 1);
        let put_fn = EXT_JS.find("function putExt(").unwrap();
        let put_lit = EXT_JS.find("'PUT'").unwrap();
        assert!(put_lit > put_fn && put_lit < put_fn + EXT_JS[put_fn..].find("\n  }\n").unwrap());
        // Every call site of putExt is inside the hub-mode editor (schedule and save).
        assert_eq!(EXT_JS.matches("putExt(").count(), 4, "definition + dry run + save + wizard save");
        let save_btn = EXT_JS.find("'Save hub layer'").unwrap();
        let gate = EXT_JS[..save_btn].rfind("if (S.mode === 'hub') {").unwrap();
        assert!(!EXT_JS[gate..save_btn].contains("} else {"), "Save is built only in the hub branch");
        assert!(EXT_JS.contains("read-only in Mode 1") && EXT_JS.contains("setTimeout(") && EXT_JS.contains(", 300)"));
        assert!(EXT_JS.contains("Saved · rev "));
    }

    #[test]
    fn ext_js_wizard_shape() {
        // AC20: the 4 type choices, the layer and target selects, Copy suggestion for the repo layer.
        for l in ["'Agent instruction'", "'Template section'", "'Both'", "'None'", "Use the standard workflow",
                  "'Copy suggestion'", "navigator.clipboard.writeText", "'wiz-layer'", "'Stage'", "'Agent'"] {
            assert!(EXT_JS.contains(l), "{l}");
        }
        let start = EXT_JS.find("  function wizard(").unwrap();
        let wiz = &EXT_JS[start..start + EXT_JS[start..].find("window.DtechExt").unwrap()];
        // The wizard's only write sits in the Save onclick; nothing is sent before the click.
        assert_eq!(wiz.matches("putExt(").count(), 1);
        let call = wiz.find("putExt(").unwrap();
        let handler = wiz[..call].rfind("onclick: async () => {").unwrap();
        assert!(wiz[handler..call].contains("for (const [k, n] of targets())"));
        assert!(wiz[..handler].ends_with("if (W.layer === 'hub') {\n          foot.appendChild(h('button', { type: 'button', class: 'btn-primary', "));
        assert!(!wiz.contains("'PUT'") && EXT_JS.matches("'PUT'").count() == 1);
        // The repo branch builds Copy suggestion, and the wizard is opened only from hub mode.
        assert!(wiz.find("W.layer === 'repo' ? ").unwrap() < wiz.find("'Copy suggestion'").unwrap());
        assert!(EXT_JS.contains("hubMode ? h('button', { type: 'button', onclick: wizard }, 'Expand wizard')"));
    }
}

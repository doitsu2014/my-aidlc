//! The monitor HTTP layer: raw `std::net`, one request per connection, read-only. Nothing here writes to stdout, and no request is logged.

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
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const DRAIN_BYTES: usize = 1024 * 1024;
const DRAIN_TIME: Duration = Duration::from_secs(1);

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

const INDEX: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const APP_CSS: &str = include_str!("assets/app.css");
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
    allow: bool,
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
            allow: false,
            www_authenticate: false,
            drain: false,
        }
    }

    fn err(status: u16, code: &str) -> Response {
        Response {
            status,
            content_type: "application/json",
            body: format!("{{\"error\":\"{code}\"}}"),
            allow: status == 405,
            www_authenticate: status == 401,
            drain: !matches!(status, 408 | 503),
        }
    }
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
    if r.allow {
        head.push_str("Allow: GET\r\n");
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
    root: PathBuf,
    token: String,
    port: u16,
}

/// Accept loop. Never returns; the process ends on a signal.
pub fn serve(listener: TcpListener, root: PathBuf, token: String) -> ! {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let ctx = Arc::new(Ctx {
        root,
        token,
        port,
    });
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
    Complete(Vec<u8>),
    Timeout,
    TooLarge,
    Closed,
}

fn read_head(s: &mut TcpStream) -> Head {
    let start = Instant::now();
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return if i + 4 > MAX_HEAD {
                Head::TooLarge
            } else {
                buf.truncate(i);
                Head::Complete(buf)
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

fn process(s: &mut TcpStream, ctx: &Ctx) -> Response {
    let head = match read_head(s) {
        Head::Complete(h) => h,
        Head::Timeout => return Response::err(408, "request_timeout"),
        Head::TooLarge => return Response::err(431, "header_too_large"),
        Head::Closed => return silent(),
    };
    route(&head, ctx)
}

fn route(head: &[u8], ctx: &Ctx) -> Response {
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
    // Row 4: only GET; the body is never read (the drain delivers the reply).
    if method != "GET" {
        return Response::err(405, "method_not_allowed");
    }
    let all = |name: &str| -> Vec<&str> {
        headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| *v)
            .collect()
    };
    // Row 5.
    let hosts = all("host");
    if hosts.len() > 1
        || all("content-length").iter().any(|v| *v != "0")
        || !all("transfer-encoding").is_empty()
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
    // Row 8: exact raw target, no percent-decoding, query only on /api/events and /api/usage.
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    match (path, query) {
        ("/", None) => return Response::ok("text/html; charset=utf-8", INDEX.to_owned()),
        ("/app.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", APP_JS.to_owned())
        }
        ("/chart.umd.min.js", None) => {
            return Response::ok("text/javascript; charset=utf-8", CHART_JS.to_owned())
        }
        ("/app.css", None) => return Response::ok("text/css; charset=utf-8", APP_CSS.to_owned()),
        ("/api/events" | "/api/usage", _) => {}
        _ => return Response::err(404, "not_found"),
    }
    // Row 9: exactly one `Authorization: Bearer <token>`.
    let auth = all("authorization");
    let presented = match auth[..] {
        [one] => one.strip_prefix("Bearer "),
        _ => None,
    };
    if !presented.is_some_and(|p| ct_eq(p.as_bytes(), ctx.token.as_bytes())) {
        return Response::err(401, "unauthorized");
    }
    let q = query.unwrap_or("");
    let roots = [dtech_aidlc_core::home::Root { name: "r".into(), path: ctx.root.clone() }];
    let result = if path == "/api/usage" {
        dtech_aidlc_core::telemetry::usage(&roots, q)
    } else {
        dtech_aidlc_core::telemetry::query(&roots, q)
    };
    match result {
        Ok(v) => Response::ok("application/json", v.to_string()),
        Err((status, code)) => Response::err(status, code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticated_session_queries_preserve_route_protections() {
        let root = std::env::temp_dir().join(format!("dtech-http-session-{}-{}",std::process::id(),dtech_aidlc_core::util::now_ms()));
        std::fs::create_dir_all(dtech_aidlc_core::telemetry::dir(&root)).unwrap();
        std::fs::write(dtech_aidlc_core::telemetry::dir(&root).join("events-2026-01-01.jsonl"),
            "{\"v\":1,\"session_id\":\"A_Z-9\",\"input_tokens\":150}\n{\"v\":1,\"trace_id\":\"legacy\"}\n").unwrap();
        let ctx=Ctx {root:root.clone(),token:"synthetic-token".into(),port:12345};
        let request=|method: &str,target: &str,host: &str,extra: &str| {
            route(format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n{extra}").trim_end_matches("\r\n").as_bytes(),&ctx)
        };
        let auth="Authorization: Bearer synthetic-token\r\n";
        let response=request("GET","/api/events?session=A_Z-9","127.0.0.1:12345",auth);
        assert_eq!(response.status,200);
        let body:serde_json::Value=serde_json::from_str(&response.body).unwrap();
        assert_eq!(body["events"].as_array().unwrap().len(),1); assert_eq!(body["events"][0]["input_tokens"],150);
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
        ] {assert_eq!(request(method,target,host,headers).status,status,"{method} {target}");}
        let ok=request("GET","/api/usage","127.0.0.1:12345",auth);
        assert_eq!(ok.status,200);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&ok.body).unwrap(),serde_json::json!({"usage":[],"skipped":[]}));
        std::fs::remove_dir_all(root).unwrap();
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
        let ctx = Ctx { root: std::env::temp_dir(), token: "synthetic-token".into(), port: 12345 };
        let get = |target: &str| route(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:12345").as_bytes(), &ctx);
        let ok = get("/chart.umd.min.js");
        assert_eq!(ok.status, 200);
        assert_eq!(ok.content_type, "text/javascript; charset=utf-8");
        assert!(ok.body.replace("\r\n", "\n").starts_with("/*!\n * Chart.js v4.6.2"));
        assert_eq!(get("/chart.umd.min.js?x=1").status, 404);
    }

    /// The Intents table has the four usage columns and the page loads `/api/usage`.
    #[test]
    fn intents_table_shows_usage() {
        assert!(APP_JS.contains("/api/usage"));
        let start = INDEX.find("id=\"intents\"").unwrap();
        let table = &INDEX[start..start + INDEX[start..].find("</tr>").unwrap()];
        assert_eq!(table.matches("<th>").count() + table.matches("<th ").count(), 9, "{table}");
        for h in ["Input", "Output", "Cache read", "Cache write"] {
            assert!(table.contains(&format!(">{h}</th>")), "{h}");
        }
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
                || l == "const token = new URLSearchParams(location.hash.slice(1)).get('token') || '';"
                || (words(l) == 1 && l.contains("'Bearer ' + token"));
            assert!(ok, "app.js uses the token outside the header: {l}");
        }
        for b in ["console.", "localStorage", "sessionStorage"] {
            assert!(!APP_JS.contains(b), "app.js contains {b}");
        }
    }
}

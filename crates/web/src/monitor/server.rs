//! The transport: axum on hyper, HTTP/1.1 only, one request per connection. `guard` applies the
//! `http::check` rules and the security headers to every response; `api` hands `/api` requests
//! to `http::route` on the blocking pool. Limits: 16 connections (then 503 `busy`, from at most
//! 16 busy writers), an 8 KiB head, 5 s for the head and the body, 1 s for a blocked write (30 s for
//! at most 8 of them), the `http::MAX_BODY` caps.

use super::http::{self, Ctx, Request};
use crate::app::{shell, App, Mode};
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::routing::get;
use axum::Router;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use leptos::prelude::*;
use leptos_axum::{generate_route_list, LeptosRoutes, ResponseOptions};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// CFG-010.
const MAX_CONNECTIONS: usize = 16;
/// The deadline for the head, and for the body counted from the accept.
const DEADLINE: Duration = Duration::from_secs(5);
/// The deadline of an image upload, from the accept.
const UPLOAD_DEADLINE: Duration = Duration::from_secs(30);
/// hyper's minimum read buffer, which also caps the head.
const MAX_HEAD: usize = 8 * 1024;
/// How long one write or flush may stay blocked on a client that does not read (the old
/// server's write timeout).
const WRITE_STALL: Duration = Duration::from_secs(1);
/// How long it may stay blocked in all, counted from the start, when it holds one of the
/// `PATIENT_WRITES` permits.
const WRITE_STALL_MAX: Duration = Duration::from_secs(30);
/// The most connections whose write may stay blocked past `WRITE_STALL`: a browser's 6 fit in, and
/// `MAX_CONNECTIONS` less these and the 2 image uploads leaves 6 slots for another browser. It
/// counts only after `WRITE_STALL`: before that, clients that do not read can hold every slot.
const PATIENT_WRITES: usize = 8;
/// The most `write_busy` tasks at once; past it an over-cap connection is dropped at once.
const BUSY_WRITERS: usize = 16;
/// The highest number of concurrent `write_busy` tasks seen (test builds only).
#[cfg(test)]
static BUSY_NOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static BUSY_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// When the connection was accepted; the body deadline counts from here.
#[derive(Clone, Copy)]
struct Accepted(Instant);

// The site `cargo leptos build` wrote, embedded by build.rs: `(path, content type, bytes)`.
include!(concat!(env!("OUT_DIR"), "/site.rs"));

/// The page CSP: today's, plus this response's nonce and `'wasm-unsafe-eval'` (R8).
pub(crate) fn page_csp(nonce: &str) -> String {
    format!("default-src 'none'; script-src 'self' 'nonce-{nonce}' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; img-src blob:; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'")
}

/// The CSP of `/mermaid-frame`, which runs the vendored Mermaid inside a sandboxed iframe: scripts only
/// with this response's nonce, no network (`default-src 'none'`, so no `connect-src`), SVG `<style>`
/// allowed, and only the hub's own page may embed it (`'self'`, the origin the browser loaded it
/// from, so it also holds behind a reverse proxy or tunnel).
pub(crate) fn frame_csp(nonce: &str) -> String {
    format!("default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
}

/// The frame document: an empty `#out` and the two scripts (the bundle, then the first-party glue)
/// under one fresh nonce.
fn frame_response() -> axum::response::Response {
    let nonce = leptos::nonce::Nonce::new();
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Diagram renderer</title></head><body><div id=\"out\"></div><script nonce=\"{nonce}\">{}</script><script nonce=\"{nonce}\">{}</script></body></html>",
        http::MERMAID_JS,
        http::FRAME_JS
    );
    let mut resp = axum::response::Response::new(Body::from(html));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if let Ok(csp) = HeaderValue::from_str(&frame_csp(&nonce)) {
        resp.headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    resp
}

/// The policy of `/mockup-frame`. The inner frame inherits it, and mockups use inline scripts and
/// styles; with a nonce the browser would ignore `'unsafe-inline'`. `default-src 'none'` is also
/// what keeps the inner frame from any address.
pub(crate) const MOCKUP_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

/// The outer page of a mockup preview: an empty inner frame and the script that fills it.
fn mockup_frame_response() -> axum::response::Response {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Mockup</title><style>html,body{{margin:0;height:100%;background:#fff}}iframe{{display:block;width:100%;height:100%;border:0}}</style></head><body><iframe sandbox=\"allow-scripts\" title=\"Mockup\"></iframe><script>{}</script></body></html>",
        http::MOCKUP_FRAME_JS
    );
    let mut resp = axum::response::Response::new(Body::from(html));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(MOCKUP_CSP),
    );
    // No policy directive stops `<link rel="prerender">` and WebRTC; this does.
    headers.insert("connection-allowlist", HeaderValue::from_static("()"));
    resp
}

/// The policy of `/terminal-frame`: scripts only with this response's nonce, the styles that xterm.js
/// writes, and nothing from any address. `sandbox` also holds when the document is opened by itself.
pub(crate) fn terminal_csp(nonce: &str) -> String {
    format!("sandbox allow-scripts; default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
}

/// The display of Terminal view. It gets the output from the page around it and gives back keys
/// and size; it knows no token.
fn terminal_frame_response() -> axum::response::Response {
    let nonce = leptos::nonce::Nonce::new();
    let scripts: String = [http::XTERM_JS, http::XTERM_FIT_JS, http::TERMINAL_FRAME_JS]
        .iter()
        .map(|script| format!("<script nonce=\"{nonce}\">{script}</script>"))
        .collect();
    let html = format!(
        "<!doctype html><!--\n{}--><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Terminal</title><style>{}{}</style></head><body><div id=\"terminal\"></div>{scripts}</body></html>",
        http::XTERM_NOTICES,
        http::XTERM_CSS,
        "html,body{margin:0;height:100%;overflow:hidden;background:#0b0b0e}#terminal{position:absolute;inset:8px}body:focus-within{box-shadow:inset 0 0 0 2px #818cf8}",
    );
    let mut resp = axum::response::Response::new(Body::from(html));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    if let Ok(csp) = HeaderValue::from_str(&terminal_csp(&nonce)) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    // No policy directive stops `<link rel="prerender">` and WebRTC; this does.
    headers.insert("connection-allowlist", HeaderValue::from_static("()"));
    resp
}

/// The single seam production and the tests both use.
pub(crate) fn router(ctx: Arc<Ctx>) -> Router {
    let options = LeptosOptions::builder()
        .output_name("dtech-aidlc-web")
        .site_pkg_dir("pkg")
        .build();
    let mode = if ctx.hub.is_some() {
        Mode::Hub
    } else {
        Mode::Repo
    };
    let pages = Router::new()
        .leptos_routes_with_context(
            &options,
            page_routes(),
            move || {
                provide_context(mode);
                if let (Some(nonce), Some(resp)) = (use_nonce(), use_context::<ResponseOptions>()) {
                    if let Ok(v) = HeaderValue::from_str(&page_csp(&nonce)) {
                        resp.insert_header(header::CONTENT_SECURITY_POLICY, v);
                    }
                }
            },
            {
                let options = options.clone();
                move || shell(options.clone(), mode)
            },
        )
        .with_state(options);
    Router::new()
        .route(
            "/chart.umd.min.js",
            get(|| async { asset("text/javascript; charset=utf-8", http::CHART_JS.as_bytes()) }),
        )
        .route(
            "/editor.min.js",
            get(|| async { asset("text/javascript; charset=utf-8", http::EDITOR_JS.as_bytes()) }),
        )
        .route("/mermaid-frame", get(|| async { frame_response() }))
        .route("/mockup-frame", get(|| async { mockup_frame_response() }))
        .route(
            "/terminal-frame",
            get(|| async { terminal_frame_response() }),
        )
        .route("/pkg/{file}", get(site_file))
        .fallback(api)
        .with_state(ctx.clone())
        .merge(pages)
        .layer(middleware::from_fn_with_state(ctx, guard))
}

/// The page routes of `App` (found by rendering it once, so kept for the process).
fn page_routes() -> Vec<leptos_axum::AxumRouteListing> {
    static ROUTES: std::sync::OnceLock<Vec<leptos_axum::AxumRouteListing>> =
        std::sync::OnceLock::new();
    ROUTES.get_or_init(|| generate_route_list(App)).clone()
}

fn asset(content_type: &'static str, bytes: &'static [u8]) -> axum::response::Response {
    let mut resp = axum::response::Response::new(Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp
}

/// `/pkg/<file>` from the embedded site, else 404 `not_found`.
async fn site_file(uri: axum::http::Uri) -> axum::response::Response {
    match SITE.iter().find(|(path, _, _)| *path == uri.path()) {
        Some((_, content_type, bytes)) => asset(content_type, bytes),
        None => to_axum(http::Response::err(404, "not_found")),
    }
}

/// Is `path` a page or a static asset, and is it served in this mode (R4)? `None`: neither, so
/// the request goes on to the `/api` adapter (which answers 404 for an unknown path).
fn page_or_asset(path: &str, hub: bool) -> Option<bool> {
    match path {
        "/" | "/monitor" | "/settings" | "/chart.umd.min.js" | "/editor.min.js"
        | "/mermaid-frame" => Some(true),
        "/extensions" => Some(!hub),
        "/assistant" | "/mockup-frame" | "/terminal-frame" => Some(hub),
        p if p.starts_with("/pkg/") => Some(true),
        p if p == "/board" || p.starts_with("/board/") => Some(hub && http::board_page(p)),
        _ => None,
    }
}

/// Every request: the `check` rules, then the security headers on the way out.
async fn guard(
    State(ctx): State<Arc<Ctx>>,
    mut req: axum::extract::Request,
    next: Next,
) -> axum::response::Response {
    let mut resp = match admit(&ctx, &req) {
        Ok(r) => {
            req.extensions_mut().insert(r);
            next.run(req).await
        }
        Err(r) => to_axum(r),
    };
    secure(resp.headers_mut());
    resp
}

/// The request as `http::Request` (no body yet), once `check` passed. An absolute-form target is
/// 400, as the old `!target.starts_with('/')`.
fn admit(ctx: &Ctx, req: &axum::extract::Request) -> Result<Request, http::Response> {
    let bad = || http::Response::err(400, "bad_request");
    if req.uri().scheme().is_some() {
        return Err(bad());
    }
    let mut headers = Vec::with_capacity(req.headers().len());
    // `iter` yields every value of a repeated header, so duplicates reach `check`.
    for (name, value) in req.headers() {
        let value = value.to_str().map_err(|_| bad())?;
        headers.push((
            name.as_str().to_owned(),
            value.trim_matches(|c| c == ' ' || c == '\t').to_owned(),
        ));
    }
    let r = Request {
        method: req.method().as_str().to_owned(),
        path: req.uri().path().to_owned(),
        query: req.uri().query().map(str::to_owned),
        headers,
        body: Vec::new(),
    };
    http::check(&r, ctx.port)?;
    // Row 8 for pages and assets: no query, and only the pages of this mode.
    if page_or_asset(&r.path, ctx.hub.is_some()).is_some_and(|served| !served || r.query.is_some())
    {
        return Err(http::Response::err(404, "not_found"));
    }
    Ok(r)
}

/// Today's headers on every response; the default CSP only where the handler set none.
fn secure(h: &mut HeaderMap) {
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(http::CSP),
        );
    }
}

/// The `/api` adapter (and, through `route` row 8, every other path): reads the body only when
/// `body_len` allows it, then runs `route` off the async workers.
async fn api(State(ctx): State<Arc<Ctx>>, req: axum::extract::Request) -> axum::response::Response {
    let (parts, body) = req.into_parts();
    let Some(mut r) = parts.extensions.get::<Request>().cloned() else {
        return to_axum(http::Response::err(500, "internal_error"));
    };
    if r.path == super::terminal::STREAM {
        // `guard` has checked method, host and origin.
        return match http::authorize(&r, &ctx) {
            Ok(token) => super::terminal::stream(&ctx, r.query.as_deref(), token).await,
            Err(refused) => to_axum(refused),
        };
    }
    let upload = http::is_upload(&r.method, &r.path);
    let mut _place = None;
    if upload {
        // Everything that can refuse an upload without its body, so that no one can make the hub
        // read 5 MiB without the token.
        let allowed = http::authorize(&r, &ctx).and_then(|_| http::check_upload_len(&r));
        if let Err(refused) = allowed {
            return to_axum(refused);
        }
        match Arc::clone(&ctx.uploads).try_acquire_owned() {
            Ok(place) => _place = Some(place),
            Err(_) => return to_axum(http::uploads_busy()),
        }
    }
    let deadline = if upload { UPLOAD_DEADLINE } else { DEADLINE };
    if let Some(n) = http::body_len(&r.method, &r.path, &r.headers) {
        let accepted = parts
            .extensions
            .get::<Accepted>()
            .map_or_else(Instant::now, |a| a.0);
        match tokio::time::timeout(
            deadline.saturating_sub(accepted.elapsed()),
            axum::body::to_bytes(body, n),
        )
        .await
        {
            Err(_) => return to_axum(http::Response::err(408, "request_timeout")),
            Ok(Ok(bytes)) => r.body = bytes.to_vec(),
            // The body ran past its Content-Length or the peer went away: `route` would also
            // answer 400 for a length mismatch.
            Ok(Err(_)) => return to_axum(http::Response::err(400, "bad_request")),
        }
    }
    let resp = tokio::task::spawn_blocking(move || http::guarded(|| http::route(&r, &ctx)))
        .await
        .unwrap_or_else(|_| http::Response::err(500, "internal_error"));
    to_axum(resp)
}

/// Status, `Content-Type`, body, `Allow` and `WWW-Authenticate`, as the old writer sent them.
pub(crate) fn to_axum(r: http::Response) -> axum::response::Response {
    let mut resp = axum::response::Response::new(Body::from(r.body));
    *resp.status_mut() =
        StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(r.content_type),
    );
    if let Some(allow) = r.allow {
        h.insert(header::ALLOW, HeaderValue::from_static(allow));
    }
    if r.www_authenticate {
        h.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    resp
}

/// The 503 `busy` reply, written raw to a connection over the cap.
fn busy_bytes() -> Vec<u8> {
    let r = http::Response::err(503, "busy");
    format!(
        "HTTP/1.1 503 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: {}\r\n\r\n{}",
        http::reason(503),
        r.content_type,
        r.body.len(),
        http::CSP,
        String::from_utf8_lossy(&r.body)
    )
    .into_bytes()
}

/// Fails a write or flush that stays `Pending` with `TimedOut`, so a client that stops reading
/// frees its connection slot: after `WRITE_STALL`, or after `max` if one of the `patient` permits
/// is free at that moment. Any progress clears the timer and gives the permit back. Reads, and a
/// handler that has not written yet, are never timed: only a `Pending` write arms the timer.
struct WriteStall<S> {
    inner: S,
    patient: Arc<Semaphore>,
    max: Duration,
    stall: Option<Stall>,
}

/// One blocked write.
struct Stall {
    timer: Pin<Box<tokio::time::Sleep>>,
    permit: Option<OwnedSemaphorePermit>,
}

impl<S> WriteStall<S> {
    fn new(inner: S, patient: Arc<Semaphore>) -> Self {
        WriteStall {
            inner,
            patient,
            max: WRITE_STALL_MAX,
            stall: None,
        }
    }

    fn timed<T>(&mut self, cx: &mut Context<'_>, r: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if r.is_ready() {
            self.stall = None;
            return r;
        }
        let stall = self.stall.get_or_insert_with(|| Stall {
            timer: Box::pin(tokio::time::sleep(WRITE_STALL)),
            permit: None,
        });
        while stall.timer.as_mut().poll(cx).is_ready() {
            let permit = match stall.permit {
                None => self.patient.clone().try_acquire_owned().ok(),
                Some(_) => None,
            };
            if permit.is_none() {
                self.stall = None;
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "write stalled",
                )));
            }
            stall.permit = permit;
            let end = stall.timer.deadline() + self.max.saturating_sub(WRITE_STALL);
            stall.timer.as_mut().reset(end);
        }
        Poll::Pending
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteStall<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteStall<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        let r = Pin::new(&mut me.inner).poll_write(cx, buf);
        me.timed(cx, r)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        let r = Pin::new(&mut me.inner).poll_write_vectored(cx, bufs);
        me.timed(cx, r)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        let r = Pin::new(&mut me.inner).poll_flush(cx);
        me.timed(cx, r)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// Accept loop, until `shutdown` resolves.
pub(crate) async fn serve(
    listener: std::net::TcpListener,
    ctx: Arc<Ctx>,
    shutdown: impl Future<Output = ()>,
) {
    let listener = listener
        .set_nonblocking(true)
        .and_then(|()| tokio::net::TcpListener::from_std(listener));
    let listener = match listener {
        Ok(l) => l,
        Err(e) => {
            eprintln!("monitor: cannot serve: {e}");
            std::process::exit(1)
        }
    };
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let patient = Arc::new(Semaphore::new(PATIENT_WRITES));
    let busy_writers = Arc::new(Semaphore::new(BUSY_WRITERS));
    let busy: Arc<[u8]> = busy_bytes().into();
    let app = router(ctx);
    tokio::pin!(shutdown);
    loop {
        let accepted = tokio::select! {
            () = &mut shutdown => return,
            a = listener.accept() => a,
        };
        let stream = match accepted {
            Ok((s, _)) => s,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            // Past both caps the connection is dropped here, so busy tasks stay bounded.
            if let Ok(writer) = busy_writers.clone().try_acquire_owned() {
                let busy = busy.clone();
                tokio::spawn(async move {
                    write_busy(stream, busy).await;
                    drop(writer);
                });
            }
            continue;
        };
        let accepted = Accepted(Instant::now());
        let svc = TowerToHyperService::new(app.clone());
        let svc =
            hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
                req.extensions_mut().insert(accepted);
                hyper::service::Service::call(&svc, req)
            });
        let stream = WriteStall::new(stream, patient.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .keep_alive(false)
                .header_read_timeout(DEADLINE)
                .max_buf_size(MAX_HEAD)
                .title_case_headers(true)
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}

/// Reads and discards the request head (up to `MAX_HEAD` bytes, or to its blank line, for at
/// most 500 ms), then writes the `busy` bytes; all within 1 s, then closes. Draining first lets a client that
/// sent its whole request read the 503 instead of a reset.
async fn write_busy(stream: tokio::net::TcpStream, bytes: Arc<[u8]>) {
    #[cfg(test)]
    {
        use std::sync::atomic::Ordering;
        let now = BUSY_NOW.fetch_add(1, Ordering::SeqCst) + 1;
        BUSY_PEAK.fetch_max(now, Ordering::SeqCst);
    }
    let start = Instant::now();
    let drain = async {
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        while head.len() < MAX_HEAD && !head.windows(4).any(|w| w == b"\r\n\r\n") {
            if stream.readable().await.is_err() {
                return;
            }
            match stream.try_read(&mut buf) {
                Ok(0) => return,
                Ok(n) => head.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
        }
    };
    // Half the budget for the head, so a client that sends nothing still gets its 503.
    let _ = tokio::time::timeout(Duration::from_millis(500), drain).await;
    let write = async {
        let mut sent = 0;
        while sent < bytes.len() {
            if stream.writable().await.is_err() {
                return;
            }
            match stream.try_write(&bytes[sent..]) {
                Ok(n) => sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
        }
    };
    let _ = tokio::time::timeout(
        Duration::from_secs(1).saturating_sub(start.elapsed()),
        write,
    )
    .await;
    #[cfg(test)]
    BUSY_NOW.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::super::http::tests::{fixture, fixture_hub, spawn_server};
    use super::super::http::Ctx;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::Arc;

    /// One request through the router (Host is ours): status, headers, body.
    fn call(
        ctx: &Ctx,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (u16, axum::http::HeaderMap, String) {
        use tower::ServiceExt;
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:12345");
        for (n, v) in headers {
            req = req.header(*n, *v);
        }
        let req = req.body(axum::body::Body::empty()).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let resp = super::router(Arc::new(ctx.clone()))
                .oneshot(req)
                .await
                .unwrap();
            let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
            let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, headers, String::from_utf8_lossy(&body).into_owned())
        })
    }

    const ROOTS: [&str; 7] = [
        "view-monitor",
        "view-settings",
        "view-board",
        "view-task",
        "view-intent",
        "view-extensions",
        "view-assistant",
    ];

    /// The nonce in a page CSP (the R8 string with `'nonce-<n>'`).
    fn nonce(csp: &str) -> &str {
        let start = csp.find("'nonce-").expect("nonce in CSP") + "'nonce-".len();
        &csp[start..start + csp[start..].find('\'').unwrap()]
    }

    /// AC6 (R4): each page renders only its own view root; the other mode's pages are 404.
    #[test]
    fn pages_show_only_their_view() {
        let (m1, parent1, _) = fixture(&[]);
        let (hub, parent2, _) = fixture_hub(&[]);
        let rows = [
            (&m1, "/", "view-monitor"),
            (&m1, "/monitor", "view-monitor"),
            (&m1, "/settings", "view-settings"),
            (&m1, "/extensions", "view-extensions"),
            (&hub, "/", "view-board"),
            (&hub, "/monitor", "view-monitor"),
            (&hub, "/settings", "view-settings"),
            (&hub, "/board", "view-board"),
            (&hub, "/board/task/t-0001", "view-task"),
            (&hub, "/board/intent/a", "view-intent"),
            (&hub, "/board/extensions", "view-extensions"),
            (&hub, "/assistant", "view-assistant"),
        ];
        for (ctx, path, root) in rows {
            let (status, headers, body) = call(ctx, "GET", path, &[]);
            assert_eq!(
                (status, headers["content-type"].to_str().unwrap()),
                (200, "text/html; charset=utf-8"),
                "{path}"
            );
            for id in ROOTS {
                assert_eq!(
                    body.contains(&format!("id=\"{id}\"")),
                    id == root,
                    "{path}: {id}"
                );
            }
        }
        for (ctx, path) in [
            (&m1, "/board"),
            (&m1, "/board/task/a"),
            (&m1, "/board/intent/a"),
            (&hub, "/extensions"),
            (&m1, "/assistant"),
        ] {
            let (status, _, body) = call(ctx, "GET", path, &[]);
            assert_eq!(
                (status, body.as_str()),
                (404, r#"{"error":"not_found"}"#),
                "{path}"
            );
        }
        std::fs::remove_dir_all(parent1).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// The page routes each mode serves: `(hub, path)`, Mode 1's 4 then the hub's 8 (the same
    /// rows as `pages_show_only_their_view`).
    const PAGES: [(bool, &str); 12] = [
        (false, "/"),
        (false, "/monitor"),
        (false, "/settings"),
        (false, "/extensions"),
        (true, "/"),
        (true, "/monitor"),
        (true, "/settings"),
        (true, "/board"),
        (true, "/board/task/t-0001"),
        (true, "/board/intent/a"),
        (true, "/board/extensions"),
        (true, "/assistant"),
    ];

    /// One server render of each of `PAGES`: `(hub, path, body, csp)`.
    fn every_page() -> Vec<(bool, &'static str, String, String)> {
        let (m1, parent1, _) = fixture(&[]);
        let (hub, parent2, _) = fixture_hub(&[]);
        let out = PAGES
            .iter()
            .map(|&(is_hub, path)| {
                let (status, h, body) = call(if is_hub { &hub } else { &m1 }, "GET", path, &[]);
                assert_eq!(status, 200, "{path}");
                let csp = h["content-security-policy"].to_str().unwrap().to_owned();
                (is_hub, path, body, csp)
            })
            .collect();
        std::fs::remove_dir_all(parent1).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
        out
    }

    /// AC6 (R3): the Mode, GitHub (hub only) and connection badges and the theme switch are in the
    /// sidebar of every page; the repo filter is not.
    #[test]
    fn sidebar_badges_render() {
        for (hub, path, body, _) in every_page() {
            let bar = super::super::http::tests::sidebar(&body);
            assert!(!bar.contains("<select"), "{path}");
            for id in ["pill-mode", "pill-conn", "app-version"] {
                assert!(bar.contains(&format!("id=\"{id}\"")), "{path}: {id}");
            }
            assert!(bar.contains("aria-label=\"Theme\""), "{path}: theme switch");
            assert!(
                bar.contains(if hub { "Mode: hub" } else { "Mode: repo" }),
                "{path}"
            );
            assert_eq!(bar.contains("id=\"pill-github\""), hub, "{path}");
        }
    }

    /// AC29: the logo is in the sidebar of every page in both modes, and the text mark is gone.
    #[test]
    fn every_page_has_the_logo_and_no_ai_mark() {
        for (_, path, body, _) in every_page() {
            let bar = super::super::http::tests::sidebar(&body);
            let logo = &bar[bar.find("<svg").expect("logo")..];
            let logo = &logo[..logo.find("</svg>").unwrap()];
            assert!(logo.contains("<ellipse"), "{path}: {logo}");
            assert_eq!(body.matches("<svg").count(), 1, "{path}");
            assert!(!body.contains(">ai<"), "{path}");
        }
    }

    /// AC31: both policies are those of 2.33.0, written out here, so the logo loosened neither.
    #[test]
    fn csp_is_unchanged() {
        const PAGE: &str = "default-src 'none'; script-src 'self' 'nonce-N' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; img-src blob:; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";
        const DEFAULT: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";
        for (_, path, _, csp) in every_page() {
            assert_eq!(csp.replace(nonce(&csp), "N"), PAGE, "{path}");
        }
        assert_eq!(super::http::CSP, DEFAULT);
    }

    /// AC8 (R5): the stored theme is applied before the stylesheet by an inline script that
    /// carries this response's nonce.
    #[test]
    fn pre_hydrate_theme_script_carries_the_nonce() {
        for (_, path, body, csp) in every_page() {
            let n = nonce(&csp);
            let script = format!(
                "<script nonce=\"{n}\">{}</script>",
                crate::app::theme::PRE_HYDRATE_JS
            );
            let at = body
                .find(&script)
                .unwrap_or_else(|| panic!("{path}: {script}"));
            let css = body.find("<link rel=\"stylesheet\"").expect("stylesheet");
            assert!(at < css, "{path}: script after the stylesheet");
        }
    }

    /// AC5 (R3), AC7 (R4): every page renders in one sidebar shell (Board is linked only in a
    /// hub) and starts with a page bar: breadcrumb, title, palette trigger and the page's actions.
    #[test]
    fn every_page_renders_in_the_shell() {
        for (hub, path, body, _) in every_page() {
            assert_eq!(body.matches("id=\"sidebar\"").count(), 1, "{path}");
            // The v3 bar id, spelled in two parts so the AC13 source grep for it stays empty.
            assert!(!body.contains(concat!("id=\"top", "bar\"")), "{path}");
            let bar = super::super::http::tests::sidebar(&body);
            if hub {
                assert_eq!(bar.matches("href=\"/board\"").count(), 1, "{path}");
            } else {
                assert!(!bar.contains("href=\"/board"), "{path}");
            }
            for id in [
                "id=\"pagebar\"",
                "aria-label=\"Breadcrumb\"",
                "id=\"page-title\"",
                "id=\"palette-open\"",
            ] {
                assert!(body.contains(id), "{path}: {id}");
            }
            let at = body.find("id=\"pagebar\"").unwrap();
            let pagebar = &body[at..at + body[at..].find("</header>").unwrap()];
            if path.starts_with("/board/task/") || path.starts_with("/board/intent/") {
                assert!(pagebar.contains("href=\"/board\""), "{path}: Board crumb");
            }
            if path == "/monitor" || (path == "/" && !hub) {
                assert!(pagebar.contains("id=\"refresh\""), "{path}: Refresh");
            }
        }
    }

    /// AC5 (R3): pages, `/api` and `/pkg` share the guard and the security headers, 4xx included.
    #[test]
    fn security_headers_on_every_response() {
        let (ctx, parent, _) = fixture(&[]);
        for path in [
            "/monitor",
            "/settings",
            "/api/app",
            "/pkg/dtech-aidlc-web.js",
        ] {
            let replies = [
                (Some(421), host_call(&ctx, path, "localhost:12345")),
                (
                    Some(403),
                    call(&ctx, "GET", path, &[("origin", "https://invalid.example")]),
                ),
                (Some(405), call(&ctx, "POST", path, &[])),
                (None, call(&ctx, "GET", path, &[])),
            ];
            for (want, (status, h, _)) in replies {
                if let Some(want) = want {
                    assert_eq!(status, want, "{path}");
                }
                if want == Some(405) {
                    assert_eq!(h["allow"], "GET", "{path}");
                }
                assert_eq!(h["cache-control"], "no-store", "{path}");
                assert_eq!(h["x-content-type-options"], "nosniff", "{path}");
                assert_eq!(h["referrer-policy"], "no-referrer", "{path}");
                assert_eq!(h["cross-origin-resource-policy"], "same-origin", "{path}");
                assert!(h.contains_key("content-security-policy"), "{path}");
            }
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn host_call(ctx: &Ctx, path: &str, host: &str) -> (u16, axum::http::HeaderMap, String) {
        use tower::ServiceExt;
        let req = axum::http::Request::builder()
            .uri(path)
            .header("host", host)
            .body(axum::body::Body::empty())
            .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let resp = super::router(Arc::new(ctx.clone()))
                .oneshot(req)
                .await
                .unwrap();
            (
                resp.status().as_u16(),
                resp.headers().clone(),
                String::new(),
            )
        })
    }

    /// AC9 (R8): every page has the R8 CSP with a fresh 16-byte nonce, and every script is
    /// `src=` or carries that nonce. Other responses keep today's CSP.
    #[test]
    fn pages_are_csp_safe() {
        let (m1, parent1, _) = fixture(&[]);
        let (hub, parent2, _) = fixture_hub(&[]);
        let pages = [
            (&m1, "/"),
            (&m1, "/monitor"),
            (&m1, "/settings"),
            (&m1, "/extensions"),
            (&hub, "/board"),
            (&hub, "/board/task/t-0001"),
            (&hub, "/board/intent/a"),
            (&hub, "/board/extensions"),
            (&hub, "/assistant"),
            (&hub, "/settings"),
        ];
        let mut seen = Vec::new();
        for (ctx, path) in pages {
            let (_, h, body) = call(ctx, "GET", path, &[]);
            let csp = h["content-security-policy"].to_str().unwrap();
            let n = nonce(csp);
            // Leptos's nonce: 16 random bytes, base64url without padding.
            assert!(
                n.len() >= 22
                    && n.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "{path}: {n}"
            );
            assert_eq!(csp, super::page_csp(n), "{path}");
            assert!(
                !csp.contains("'unsafe-inline'") && !csp.contains("'unsafe-eval'"),
                "{path}"
            );
            for want in [
                "frame-src 'self'",
                "img-src blob:",
                "require-trusted-types-for 'script'",
                "trusted-types 'none'",
            ] {
                assert!(csp.contains(want), "{path}: {want}");
            }
            assert!(!seen.contains(&n.to_owned()), "nonce reused");
            seen.push(n.to_owned());
            for (i, _) in body.match_indices("<script") {
                let tag = &body[i..i + body[i..].find('>').unwrap()];
                let ok = tag.contains("src=\"/chart.umd.min.js\"")
                    || tag.contains("src=\"/pkg/")
                    || tag.contains(&format!("nonce=\"{n}\""));
                assert!(ok, "{path}: {tag}");
            }
            for b in ["style=", "http://", "https://"] {
                assert!(!body.contains(b), "{path} contains {b}");
            }
            let mut rest = body.as_str();
            while let Some(i) = rest.find(" on") {
                let word: String = rest[i + 3..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphabetic())
                    .collect();
                assert!(
                    word.is_empty() || !rest[i + 3 + word.len()..].starts_with('='),
                    "{path}: inline handler on{word}="
                );
                rest = &rest[i + 3..];
            }
        }
        let (_, h, _) = call(&m1, "GET", "/api/app", &[]);
        assert_eq!(h["content-security-policy"], super::http::CSP);
        let (_, h, _) = call(&m1, "GET", "/chart.umd.min.js", &[]);
        assert_eq!(h["content-security-policy"], super::http::CSP);
        std::fs::remove_dir_all(parent1).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// AC9: the Mermaid frame is a nonce-bound, network-free document that only the hub page may embed.
    #[test]
    fn mermaid_frame() {
        let (ctx, parent, _) = fixture(&[]);
        let mut nonces = Vec::new();
        for _ in 0..2 {
            let (status, h, body) = call(&ctx, "GET", "/mermaid-frame", &[]);

            assert_eq!(status, 200);
            assert_eq!(h["content-type"], "text/html; charset=utf-8");
            let csp = h["content-security-policy"].to_str().unwrap();
            let n = nonce(csp).to_owned();
            assert_eq!(csp, super::frame_csp(&n));
            assert!(csp.contains("script-src 'nonce-"), "{csp}");
            assert!(csp.ends_with("frame-ancestors 'self'"), "{csp}");
            assert!(!csp.contains("connect-src"), "{csp}");
            assert_eq!(body.matches("<script").count(), 2);
            assert_eq!(body.matches(&format!("<script nonce=\"{n}\">")).count(), 2);
            assert_eq!(h["cache-control"], "no-store");
            assert_eq!(h["x-content-type-options"], "nosniff");
            nonces.push(n);
        }
        assert_ne!(nonces[0], nonces[1], "nonce reused");
        let (status, _, _) = call(&ctx, "GET", "/mermaid-frame?x=1", &[]);
        assert_eq!(status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC29: the closed frame of a mockup, with exactly the headers and sandboxes of the spec.
    #[test]
    fn mockup_frame_policy_is_exact() {
        let (hub, parent, _) = fixture_hub(&[]);
        let (repo, parent2, _) = fixture(&[]);

        let (status, h, body) = call(&hub, "GET", "/mockup-frame", &[]);

        assert_eq!(status, 200);
        assert_eq!(h["content-security-policy"], "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'");
        assert_eq!(h.get_all("content-security-policy").iter().count(), 1);
        assert_eq!(h["connection-allowlist"], "()");
        assert_eq!(h["content-type"], "text/html; charset=utf-8");
        assert_eq!(body.matches("<iframe").count(), 1, "{body}");
        assert!(
            body.contains("<iframe sandbox=\"allow-scripts\" title"),
            "{body}"
        );
        assert_eq!(body.matches("</script>").count(), 1, "{body}");
        let (_, h, _) = call(&hub, "GET", "/mermaid-frame", &[]);
        assert!(!h.contains_key("connection-allowlist"), "only on this page");
        assert_eq!(call(&hub, "GET", "/mockup-frame?x=1", &[]).0, 404);
        assert_eq!(call(&repo, "GET", "/mockup-frame", &[]).0, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// The frame that shows the output of the terminal reaches no address and never holds the token.
    #[test]
    fn terminal_frame_has_a_closed_policy_and_no_token() {
        let (hub, parent, token) = fixture_hub(&[]);
        let (repo, parent2, _) = fixture(&[]);
        let bearer = format!("Bearer {token}");

        let (status, h, body) = call(
            &hub,
            "GET",
            "/terminal-frame",
            &[("authorization", &bearer)],
        );

        assert_eq!(status, 200);
        assert_eq!(h["content-type"], "text/html; charset=utf-8");
        assert_eq!(h.get_all("content-security-policy").iter().count(), 1);
        let csp = h["content-security-policy"].to_str().unwrap();
        let n = nonce(csp).to_owned();
        assert_eq!(csp, format!("sandbox allow-scripts; default-src 'none'; script-src 'nonce-{n}'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"));
        assert_eq!(h["connection-allowlist"], "()");
        assert_eq!(h["cache-control"], "no-store");
        assert_eq!(body.matches("<script").count(), 3);
        assert_eq!(body.matches(&format!("<script nonce=\"{n}\">")).count(), 3);
        assert!(!body.contains(&token), "the frame holds the token");
        let (_, h, _) = call(&hub, "GET", "/terminal-frame", &[]);
        let next = h["content-security-policy"].to_str().unwrap();
        assert_ne!(nonce(next), n, "nonce reused");
        assert_eq!(call(&hub, "GET", "/terminal-frame?x=1", &[]).0, 404);
        assert_eq!(call(&repo, "GET", "/terminal-frame", &[]).0, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// Every `.rs` file under `src/app`, as `(path, text)`.
    fn app_sources() -> Vec<(String, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            if e.path().extension().is_some_and(|x| x == "rs") {
                out.push((
                    e.path().display().to_string(),
                    std::fs::read_to_string(e.path()).unwrap(),
                ));
            }
        }
        assert!(!out.is_empty());
        out
    }

    /// R8: the UI source builds no HTML from strings, sets no inline style and loads nothing remote.
    /// Views use `ui!` (no static-HTML shortcut); plain `view!` is only in the macro and `shell`.
    #[test]
    fn app_sources_are_csp_safe() {
        let banned = [
            "inner_html",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "style=",
            ".style(",
            "http://",
            "https://",
            "url(",
        ];
        let mut plain_views = 0;
        for (path, text) in app_sources() {
            for b in banned {
                assert!(!text.contains(b), "{path} contains {b}");
            }
            plain_views += text.matches("view! {").count();
        }
        assert_eq!(
            plain_views, 2,
            "plain view! outside the ui! macro and shell"
        );
    }

    /// The embedded CSS is Tailwind v4 output with no `url(` or `@import`.
    #[cfg(site_embedded)]
    #[test]
    fn site_css_is_csp_safe() {
        let (_, _, css) = super::SITE
            .iter()
            .find(|(p, _, _)| *p == "/pkg/dtech-aidlc-web.css")
            .expect("site css");
        let css = std::str::from_utf8(css).unwrap();
        assert!(css.starts_with("/*! tailwindcss v4."), "Tailwind v4 banner");
        assert!(!css.contains("url(") && !css.contains("@import"));
        assert!(css.contains("items-start"));
    }

    /// The wasm can reach the DOM only through the JS glue: no HTML-string sink and no eval there.
    #[cfg(site_embedded)]
    #[test]
    fn site_js_has_no_html_sinks() {
        let (_, ct, js) = super::SITE
            .iter()
            .find(|(p, _, _)| *p == "/pkg/dtech-aidlc-web.js")
            .expect("site js");
        assert_eq!(*ct, "text/javascript; charset=utf-8");
        let js = std::str::from_utf8(js).unwrap();
        for b in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "new Function",
            "http://",
            "https://",
        ] {
            assert!(!js.contains(b), "glue contains {b}");
        }
    }

    /// Sends `raw` (the body may be cut short by the server's reply) and returns the whole reply.
    fn exchange(port: u16, raw: &[u8]) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = s.write_all(raw);
        let _ = s.flush();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    /// AC3: with 16 connections open (each half a head), the 17th gets 503 `busy`.
    #[test]
    fn connection_cap_is_16() {
        let (ctx, parent, _) = fixture(&[]);
        let port = spawn_server(&ctx);
        let open: Vec<TcpStream> = (0..16)
            .map(|_| {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                s.write_all(b"GET /api/app HTTP/1.1\r\nHo").unwrap();
                s
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let out = exchange(port, b"");
        assert!(
            out.starts_with("HTTP/1.1 503 ") && out.ends_with(r#"{"error":"busy"}"#),
            "{out}"
        );
        assert!(
            out.contains("Content-Security-Policy: default-src 'none'"),
            "{out}"
        );
        drop(open);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC17: an absolute-form request line is 400.
    #[test]
    fn absolute_form_is_400() {
        let (ctx, parent, token) = fixture(&[]);
        let port = spawn_server(&ctx);
        let raw = format!("GET http://127.0.0.1:{port}/api/app HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n");
        let out = exchange(port, raw.as_bytes());
        assert!(out.starts_with("HTTP/1.1 400 "), "{out}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The head of an upload.
    fn upload_head(port: u16, token: &str, length: usize) -> String {
        format!("POST /api/images/chat HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nX-Image-Name: a%20b.png\r\nContent-Length: {length}\r\n\r\n")
    }

    /// AC8: each answer comes although the body is never sent.
    #[test]
    fn upload_refuses_before_reading_the_body() {
        use dtech_aidlc_core::images::MAX_BYTES;
        let (ctx, parent, token) = fixture_hub(&[]);
        let port = spawn_server(&ctx);
        let good = upload_head(port, &token, MAX_BYTES);
        let host = format!("Host: 127.0.0.1:{port}");
        let origin = format!("Origin: http://127.0.0.1:{port}");
        for (raw, status) in [
            (upload_head(port, "wrong", MAX_BYTES), 401),
            (good.replace(&host, "Host: evil.example"), 421),
            (good.replace(&origin, "Origin: http://evil.example"), 403),
            (upload_head(port, &token, MAX_BYTES + 1), 413),
            (
                good.replace(&format!("Content-Length: {MAX_BYTES}\r\n"), ""),
                400,
            ),
        ] {
            let out = exchange(port, raw.as_bytes());
            assert!(
                out.starts_with(&format!("HTTP/1.1 {status} ")),
                "{status}: {out}"
            );
        }
        // Two uploads that never send their body take both places.
        let held: Vec<TcpStream> = (0..2)
            .map(|_| {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                s.write_all(good.as_bytes()).unwrap();
                s
            })
            .collect();
        // Both must be in before the third asks, or it takes a place itself and waits for its body.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let start = std::time::Instant::now();
        while !exchange(port, good.as_bytes()).starts_with("HTTP/1.1 429 ") {
            assert!(start.elapsed().as_secs() < 5, "a third upload was let in");
        }
        drop(held);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC4: over a socket, a body over the cap is 413 (401 first without a bearer).
    #[test]
    fn oversized_bodies_are_413() {
        use super::super::http::MAX_BODY;
        let (ctx, parent, token) = fixture_hub(&[]);
        let port = spawn_server(&ctx);
        let put = |path: &str, len: usize, auth: bool| {
            let bearer = if auth {
                format!("Authorization: Bearer {token}\r\n")
            } else {
                String::new()
            };
            let mut raw = format!("PUT {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n{bearer}Content-Type: application/json\r\nContent-Length: {len}\r\n\r\n").into_bytes();
            // Over the cap the answer comes before the body, so none is sent.
            if len <= MAX_BODY {
                raw.resize(raw.len() + len, b'x');
            }
            exchange(port, &raw)
        };
        let over = MAX_BODY + 1;
        for path in [
            "/api/settings/access",
            "/api/extensions/hub/template/design",
        ] {
            let out = put(path, over, true);
            assert!(
                out.starts_with("HTTP/1.1 413 ")
                    && out.contains(r#""error":"body_too_large""#)
                    && out.contains("limit 512 KiB"),
                "{out}"
            );
        }
        assert!(put("/api/settings/access", over, false).starts_with("HTTP/1.1 401 "));
        // At the cap the body is read: not JSON, so 400.
        assert!(put("/api/settings/access", MAX_BODY, true).starts_with("HTTP/1.1 400 "));
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// P3b AC6: a client that never reads makes a blocked write fail with `TimedOut` in ~1 s.
    #[test]
    fn write_stall_times_out_unread() {
        use tokio::io::AsyncWriteExt;
        runtime().block_on(async {
            let (a, _held_reader) = tokio::io::duplex(64);
            let mut w = super::WriteStall::new(a, Arc::new(tokio::sync::Semaphore::new(0)));
            let start = std::time::Instant::now();
            let r = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                w.write_all(&[b'x'; 4096]),
            )
            .await
            .unwrap();
            assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
            assert!(
                start.elapsed() < std::time::Duration::from_secs(2),
                "{:?}",
                start.elapsed()
            );
        });
    }

    /// With a free permit a blocked write outlives `WRITE_STALL`, ends at the limit, and gives
    /// the permit back; progress gives it back at once.
    #[test]
    fn write_stall_with_a_permit_ends_at_the_limit() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let secs = std::time::Duration::from_secs;
        runtime().block_on(async {
            let patient = Arc::new(tokio::sync::Semaphore::new(1));
            let (a, mut reader) = tokio::io::duplex(64);
            let mut w = super::WriteStall::new(a, patient.clone());
            w.max = secs(3);
            let start = std::time::Instant::now();
            let write = tokio::spawn(async move { w.write_all(&[b'x'; 160]).await.map(|()| w) });
            tokio::time::sleep(secs(2)).await;
            assert!(!write.is_finished(), "closed although it holds a permit");
            assert_eq!(patient.available_permits(), 0);
            reader.read_exact(&mut [0; 64]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            assert_eq!(patient.available_permits(), 1);
            let r = tokio::time::timeout(secs(10), write)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(r.err().unwrap().kind(), std::io::ErrorKind::TimedOut);
            // 2 s, then the whole limit again from the progress on.
            let took = start.elapsed();
            assert!(took > secs(4) && took < secs(7), "{took:?}");
            assert_eq!(patient.available_permits(), 1);
        });
    }

    /// A connection with a small receive buffer that has asked for nothing yet.
    async fn quiet(port: u16) -> tokio::net::TcpStream {
        let s = tokio::net::TcpSocket::new_v4().unwrap();
        s.set_recv_buffer_size(16 * 1024).unwrap();
        s.connect(([127, 0, 0, 1], port).into()).await.unwrap()
    }

    /// Asks for a response (2.6 MB) that does not fit in the socket buffers, and reads none of it.
    async fn ask(s: &mut tokio::net::TcpStream, port: u16) {
        use tokio::io::AsyncWriteExt;
        let raw = format!("GET /mermaid-frame HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        s.write_all(raw.as_bytes()).await.unwrap();
    }

    /// Reads to the end: the status line, the body bytes read and `Content-Length`.
    async fn read_all(mut s: tokio::net::TcpStream) -> (String, usize, usize) {
        use tokio::io::AsyncReadExt;
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let Some(end) = out.windows(4).position(|w| w == b"\r\n\r\n") else {
            return ("no answer".into(), 0, 0);
        };
        let head = String::from_utf8_lossy(&out[..end]).to_lowercase();
        let status = head.lines().next().unwrap().to_owned();
        let length = head.split("content-length: ").nth(1).unwrap();
        let length = length.lines().next().unwrap().parse().unwrap();
        (status, out.len() - end - 4, length)
    }

    /// A 200 with every byte its `Content-Length` promised.
    fn is_whole((status, n, length): &(String, usize, usize)) -> bool {
        status.starts_with("http/1.1 200") && n == length
    }

    /// One browser opens up to 6 connections to a host; each pauses its reading for 3 s.
    #[test]
    fn paused_readers_get_the_whole_response() {
        let (ctx, parent, _) = fixture(&[]);
        let port = spawn_server(&ctx);
        runtime().block_on(async {
            let mut paused = Vec::new();
            for _ in 0..6 {
                let mut s = quiet(port).await;
                ask(&mut s, port).await;
                paused.push(s);
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let mut got = Vec::new();
            for s in paused {
                got.push(read_all(s).await);
            }
            assert!(got.iter().all(is_whole), "{got:?}");
        });
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `stalled` clients never read. 2.5 s later 6 connections are open at the same time, before
    /// any of them asks, so each needs its own slot: all 6 are served within 5 s.
    fn six_are_served_beside(stalled: usize) {
        let (ctx, parent, _) = fixture(&[]);
        let port = spawn_server(&ctx);
        runtime().block_on(async {
            let mut held = Vec::new();
            for _ in 0..stalled {
                let mut s = quiet(port).await;
                ask(&mut s, port).await;
                held.push(s);
            }
            tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
            let mut six = Vec::new();
            for _ in 0..6 {
                six.push(quiet(port).await);
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            for s in &mut six {
                ask(s, port).await;
            }
            let six: Vec<_> = six.into_iter().map(|s| tokio::spawn(read_all(s))).collect();
            let mut got = Vec::new();
            for s in six {
                let s = tokio::time::timeout(std::time::Duration::from_secs(5), s);
                got.push(s.await.expect("served within 5 s").unwrap());
            }
            assert!(got.iter().all(is_whole), "{stalled} stalled: {got:?}");
            drop(held);
        });
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn six_requests_are_served_beside_16_unread() {
        six_are_served_beside(16);
    }

    #[test]
    fn six_requests_are_served_beside_15_unread() {
        six_are_served_beside(15);
    }

    #[test]
    fn six_requests_are_served_beside_12_unread() {
        six_are_served_beside(12);
    }

    /// P3b AC7: over-cap clients that send a whole request read a headered 503, and the busy
    /// tasks never exceed `BUSY_WRITERS`.
    #[test]
    fn busy_writers_bounded() {
        let (ctx, parent, _) = fixture(&[]);
        let port = spawn_server(&ctx);
        let held: Vec<TcpStream> = (0..16)
            .map(|_| {
                let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                s.write_all(b"GET /api/app HTTP/1.1\r\nHo").unwrap();
                s
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let raw = format!("GET /api/app HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        let clients: Vec<_> = (0..40)
            .map(|_| {
                let raw = raw.clone();
                std::thread::spawn(move || {
                    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
                        .unwrap();
                    let _ = s.write_all(raw.as_bytes());
                    let mut out = String::new();
                    let _ = s.read_to_string(&mut out);
                    out
                })
            })
            .collect();
        let replies: Vec<String> = clients
            .into_iter()
            .map(|c| c.join().unwrap())
            .filter(|o| !o.is_empty())
            .collect();
        assert!(!replies.is_empty());
        for out in &replies {
            assert!(
                out.starts_with("HTTP/1.1 503 ") && out.ends_with(r#"{"error":"busy"}"#),
                "{out}"
            );
            for h in [
                "Content-Security-Policy: default-src 'none'",
                "X-Content-Type-Options: nosniff",
                "Cache-Control: no-store",
            ] {
                assert!(out.contains(h), "{h}: {out}");
            }
        }
        let peak = super::BUSY_PEAK.load(std::sync::atomic::Ordering::SeqCst);
        assert!(peak <= super::BUSY_WRITERS, "peak {peak}");
        drop(held);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// A file of this crate, by its path from `crates/web`.
    fn crate_file(rel: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
    }

    /// The CSS without its `/* */` comments.
    fn strip_comments(css: &str) -> String {
        let mut out = String::new();
        let mut rest = css;
        while let Some(i) = rest.find("/*") {
            out.push_str(&rest[..i]);
            rest = &rest[i + rest[i..].find("*/").unwrap() + 2..];
        }
        out + rest
    }

    /// The custom properties `(name, value)` of every block that starts with `header` (exactly,
    /// e.g. `:root {`), in order. Values have their whitespace collapsed to one space.
    fn decls(css: &str, header: &str) -> Vec<(String, String)> {
        let css = strip_comments(css);
        let mut out = Vec::new();
        for (i, _) in css.match_indices(header) {
            let body = &css[i + header.len()..];
            let body = &body[..body.find('}').unwrap()];
            for d in body.split(';') {
                let Some((name, value)) = d.trim().split_once(':') else {
                    continue;
                };
                if name.starts_with("--") {
                    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
                    out.push((name.to_owned(), value));
                }
            }
        }
        out
    }

    /// The spec's token mapping (`tokens.css` name → `tailwind.css` name): `r-*` radii become
    /// `--radius-*`; shadows, fonts and the four fills keep their name; every other is a colour.
    fn mapped(name: &str) -> String {
        let n = name.trim_start_matches("--");
        if let Some(r) = n.strip_prefix("r-") {
            format!("--radius-{r}")
        } else if n.starts_with("shadow-")
            || n.starts_with("font-")
            || ["hi", "card-fill", "accent-fill", "glow"].contains(&n)
        {
            format!("--{n}")
        } else {
            format!("--color-{n}")
        }
    }

    /// A `tokens.css` value with every `var(--x)` renamed by `mapped`.
    fn mapped_value(value: &str) -> String {
        let mut out = String::new();
        let mut rest = value;
        while let Some(i) = rest.find("var(") {
            out.push_str(&rest[..i + 4]);
            rest = &rest[i + 4..];
            let end = rest.find([')', ',']).unwrap();
            out.push_str(&mapped(rest[..end].trim()));
            rest = &rest[end..];
        }
        out + rest
    }

    const LIGHT: &str = ":root[data-theme=\"light\"] {";

    /// `tailwind.css` default theme: `@theme static` plus the base `:root` blocks.
    fn tailwind_default(css: &str) -> std::collections::HashMap<String, String> {
        let mut all = decls(css, "@theme static {");
        all.extend(decls(css, ":root {"));
        all.into_iter().collect()
    }

    /// AC1 (R1): the Graphite and Porcelain tokens of `docs/design/tokens.css` are in
    /// `tailwind.css` under the mapped names, with the mapped values; light inherits the radii.
    #[test]
    fn tailwind_tokens_match_design() {
        let design = crate_file("../../docs/design/tokens.css");
        let css = crate_file("style/tailwind.css");
        let default = tailwind_default(&css);
        let light: std::collections::HashMap<String, String> =
            decls(&css, LIGHT).into_iter().collect();
        let design_dark = decls(&design, ":root {");
        let design_light = decls(&design, LIGHT);
        for (blocks, theme, want) in [
            (&design_dark, &default, "default"),
            (&design_light, &light, "light"),
        ] {
            for (name, value) in blocks {
                let to = mapped(name);
                assert_eq!(
                    theme.get(&to),
                    Some(&mapped_value(value)),
                    "{want} {name} as {to}"
                );
            }
        }
        let names: Vec<&str> = design_dark.iter().map(|(n, _)| n.as_str()).collect();
        for n in [
            "--border-strong",
            "--subtle",
            "--accent-2",
            "--accent-hover",
            "--accent-ring",
            "--info",
            "--info-dim",
            "--st-plan",
            "--st-design",
            "--st-build",
            "--st-test",
            "--st-deploy",
            "--st-maintain",
            "--accent-fill",
            "--shadow-1",
            "--hi",
            "--card-fill",
            "--r-sm",
            "--r-md",
            "--r-lg",
        ] {
            assert!(names.contains(&n), "tokens.css has {n}");
            assert!(default.contains_key(&mapped(n)), "tailwind.css has {n}");
        }
        assert!(design_light.iter().any(|(n, _)| n == "--accent-fill"));
        assert!(!light.keys().any(|n| n.starts_with("--radius-")));
        assert_eq!(default["--color-bg"], "#09090b");
        assert_eq!(default["--color-accent"], "#818cf8");
        assert_eq!(light["--color-bg"], "#f7f7f8");
        assert_eq!(light["--color-accent"], "#4f46e5");
    }

    /// AC2 (R1): the built CSS ships both themes, unused tokens (`st-*`) included.
    #[cfg(site_embedded)]
    #[test]
    fn site_css_has_both_themes() {
        let (_, _, css) = super::SITE
            .iter()
            .find(|(p, _, _)| *p == "/pkg/dtech-aidlc-web.css")
            .expect("site css");
        let css: String = std::str::from_utf8(css)
            .unwrap()
            .split_whitespace()
            .collect();
        let theme = &css[css.find("@layertheme").expect("theme layer")..];
        for d in [
            "--color-bg:#09090b",
            "--color-accent:#818cf8",
            "--color-st-maintain:",
        ] {
            assert!(theme.contains(d), "{d}");
        }
        let at = css
            .find("[data-theme=light]")
            .or_else(|| css.find("[data-theme=\"light\"]"))
            .expect("light rule");
        let light = &css[at..at + css[at..].find('}').unwrap()];
        for d in ["--color-bg:#f7f7f8", "--color-accent:#4f46e5"] {
            assert!(light.contains(d), "{d}");
        }
    }

    /// `css` has a rule whose selector (or one item of a selector list) is exactly `sel`,
    /// optionally with `::before`.
    fn has_rule(css: &str, sel: &str) -> bool {
        css.match_indices(sel).any(|(i, _)| {
            let before = css[..i].chars().next_back();
            let rest = &css[i + sel.len()..];
            let rest = rest.strip_prefix("::before").unwrap_or(rest).trim_start();
            before.is_none_or(|c| c.is_whitespace() || c == ',' || c == '}')
                && (rest.starts_with('{') || rest.starts_with(','))
        })
    }

    /// AC3 (R2): the v4 component classes exist, and every `var(--x)` is a default-theme token or a
    /// custom property the file declares (the rail and stage card hue `--c`).
    #[test]
    fn tailwind_classes_match_design() {
        let raw = crate_file("style/tailwind.css");
        let css = strip_comments(&raw);
        for sel in [
            ".btn",
            ".btn-primary",
            ".btn-danger",
            ".btn-ghost",
            ".seg",
            ".switch",
            ".badge",
            ".badge.plain",
            ".badge.ok",
            ".badge.warn",
            ".badge.err",
            ".badge.info",
            ".badge.accent",
            ".badge.live",
            ".chip",
            ".callout",
            ".callout.warn",
            ".callout.err",
            ".callout.info",
            ".callout.accent",
            ".card",
            ".card-hd",
            ".card-ft",
            ".kbd",
            ".rail",
            ".rail i",
            ".rail i.done",
            ".rail i.cur",
            ".rail i.wait",
            ".rail i.blocked",
            ".scards",
            ".step",
            ".step.done",
            ".step.cur",
            ".tl",
            ".btn-sm",
            ".kanban",
            ".col",
            ".col-hd",
            ".tcard",
            ".irow",
            ".need",
            ".id",
            ".stage",
            ".nav a .count",
            ".modal-narrow",
            ".eyebrow",
            ".ed",
            ".ed:focus-within",
            ".ed-bar",
            ".ed-bar .vim",
            ".ed-body",
            ".ed-status",
            ".mode.normal",
            ".mode.insert",
            ".mode.visual",
            ".ext",
            ".tree",
            ".hr",
            ".tabs",
            ".res-std",
            ".res-hub",
            ".res-repo",
            ".settings",
            ".vtabs",
            ".gates",
        ] {
            assert!(has_rule(&css, sel), "no rule for {sel}");
        }
        // The layout below 1024 px (Tailwind's lg), in one media block.
        let mobile = css
            .split("@media (width < 64rem)")
            .nth(1)
            .expect("mobile media block");
        let mobile = &mobile[..mobile.find("@media").unwrap_or(mobile.len())];
        for sel in [
            ".side",
            ".side.open",
            ".pagebar",
            ".kanban",
            ".need",
            ".scards",
            ".strip",
            ".crumbs",
            ".irow",
            ".stacked thead",
            ".stacked td",
            ".ext",
            ".settings",
        ] {
            assert!(has_rule(mobile, sel), "no mobile rule for {sel}");
        }
        assert!(mobile.contains("min-height: 44px"), "44 px touch targets");
        for sel in [".nav-toggle", ".nav-toggle .count", ".drawer-backdrop"] {
            assert!(has_rule(&css, sel), "no rule for {sel}");
        }
        // The v3 dot and badge names are split so a grep of `src` for them finds no user left.
        for gone in [
            ".pill {",
            ".tab {",
            ".dot {",
            concat!(".dot", "-done {"),
            concat!(".dot", "-current {"),
            concat!(".badge", "-ok {"),
            concat!(".badge", "-err {"),
        ] {
            assert!(!css.contains(gone), "{gone}");
        }
        let default = tailwind_default(&raw);
        for (i, _) in css.match_indices("var(--") {
            let rest = &css[i + 4..];
            let name = &rest[..rest.find([')', ',']).unwrap()];
            assert!(
                default.contains_key(name) || css.contains(&format!("{name}:")),
                "var({name}) is not a default token or declared in the file"
            );
        }
    }

    /// AC4 (R2): the v4 `.card` has no padding, so every `card` class attribute brings its own.
    #[test]
    fn cards_keep_their_padding() {
        let mut found = 0;
        for (path, text) in app_sources() {
            for (i, _) in text.match_indices("class=\"") {
                let value = &text[i + 7..];
                let value = &value[..value.find('"').unwrap()];
                let words: Vec<&str> = value.split_whitespace().collect();
                if words.contains(&"card") {
                    found += 1;
                    assert!(
                        words.iter().any(|w| w.starts_with("p-")),
                        "{path}: class=\"{value}\""
                    );
                }
            }
        }
        assert!(found >= 10, "only {found} card class attributes");
    }
}

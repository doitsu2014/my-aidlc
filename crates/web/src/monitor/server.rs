//! The transport: axum on hyper, HTTP/1.1 only, one request per connection. `guard` applies the
//! `http::check` rules and the security headers to every response; `api` hands `/api` requests
//! to `http::route` on the blocking pool. Limits: 16 connections (then 503 `busy`), an 8 KiB head,
//! 5 s for the head and the body, the `http::max_body` caps.

use super::http::{self, Ctx, Request};
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::Router;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// CFG-010.
const MAX_CONNECTIONS: usize = 16;
/// The deadline for the head, and for the body counted from the accept.
const DEADLINE: Duration = Duration::from_secs(5);
/// hyper's minimum read buffer, which also caps the head.
const MAX_HEAD: usize = 8 * 1024;

/// When the connection was accepted; the body deadline counts from here.
#[derive(Clone, Copy)]
struct Accepted(Instant);

/// The single seam production and the tests both use.
pub(crate) fn router(ctx: Arc<Ctx>) -> Router {
    Router::new().fallback(api).with_state(ctx.clone()).layer(middleware::from_fn_with_state(ctx, guard))
}

/// Every request: the `check` rules, then the security headers on the way out.
async fn guard(State(ctx): State<Arc<Ctx>>, mut req: axum::extract::Request, next: Next) -> axum::response::Response {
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
        headers.push((name.as_str().to_owned(), value.trim_matches(|c| c == ' ' || c == '\t').to_owned()));
    }
    let r = Request {
        method: req.method().as_str().to_owned(),
        path: req.uri().path().to_owned(),
        query: req.uri().query().map(str::to_owned),
        headers,
        body: Vec::new(),
    };
    http::check(&r, ctx.port)?;
    Ok(r)
}

/// Today's headers on every response; the default CSP only where the handler set none.
fn secure(h: &mut HeaderMap) {
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(http::CSP));
    }
}

/// The `/api` adapter (and, through `route` row 8, every other path): reads the body only when
/// `body_len` allows it, then runs `route` off the async workers.
async fn api(State(ctx): State<Arc<Ctx>>, req: axum::extract::Request) -> axum::response::Response {
    let (parts, body) = req.into_parts();
    let Some(mut r) = parts.extensions.get::<Request>().cloned() else {
        return to_axum(http::Response::err(500, "internal_error"));
    };
    if let Some(n) = http::body_len(&r.method, &r.path, &r.headers) {
        let accepted = parts.extensions.get::<Accepted>().map_or_else(Instant::now, |a| a.0);
        match tokio::time::timeout(DEADLINE.saturating_sub(accepted.elapsed()), axum::body::to_bytes(body, n)).await {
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
    *resp.status_mut() = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(r.content_type));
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
        r.body
    )
    .into_bytes()
}

/// Accept loop. Never returns; the process ends on a signal.
pub(crate) async fn serve(listener: std::net::TcpListener, ctx: Arc<Ctx>) -> ! {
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
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    let busy: Arc<[u8]> = busy_bytes().into();
    let app = router(ctx);
    loop {
        let stream = match listener.accept().await {
            Ok((s, _)) => s,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            tokio::spawn(write_busy(stream, busy.clone()));
            continue;
        };
        let accepted = Accepted(Instant::now());
        let svc = TowerToHyperService::new(app.clone());
        let svc = hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
            req.extensions_mut().insert(accepted);
            hyper::service::Service::call(&svc, req)
        });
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

/// Writes the `busy` bytes within 1 s, then closes.
async fn write_busy(stream: tokio::net::TcpStream, bytes: Arc<[u8]>) {
    let write = async {
        let mut sent = 0;
        while sent < bytes.len() {
            if stream.writable().await.is_err() {
                return;
            }
            match stream.try_write(&bytes[sent..]) {
                Ok(n) => sent += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), write).await;
}

#[cfg(test)]
mod tests {
    use super::super::http::tests::{fixture, fixture_hub, spawn_server};
    use std::io::{Read, Write};
    use std::net::TcpStream;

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
        assert!(out.starts_with("HTTP/1.1 503 ") && out.ends_with(r#"{"error":"busy"}"#), "{out}");
        assert!(out.contains("Content-Security-Policy: default-src 'none'"), "{out}");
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

    /// AC4: over a socket, a body over its route's cap is 413 (401 first without a bearer).
    #[test]
    fn oversized_bodies_are_413() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let port = spawn_server(&ctx);
        let put = |path: &str, len: usize, auth: bool| {
            let bearer = if auth { format!("Authorization: Bearer {token}\r\n") } else { String::new() };
            let mut raw = format!("PUT {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n{bearer}Content-Type: application/json\r\nContent-Length: {len}\r\n\r\n").into_bytes();
            raw.resize(raw.len() + len, b'x');
            exchange(port, &raw)
        };
        let out = put("/api/settings/access", 5000, true);
        assert!(out.starts_with("HTTP/1.1 413 ") && out.ends_with(r#"{"error":"body_too_large"}"#), "{out}");
        assert!(put("/api/settings/access", 5000, false).starts_with("HTTP/1.1 401 "));
        let out = put("/api/extensions/hub/template/design", 65537, true);
        assert!(out.starts_with("HTTP/1.1 413 ") && out.ends_with(r#"{"error":"body_too_large"}"#), "{out}");
        std::fs::remove_dir_all(parent).unwrap();
    }
}

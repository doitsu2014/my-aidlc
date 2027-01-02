//! The `/api` adapter: `check` (rows 3–7: bytes, methods, Host, Origin) and `route` (which paths
//! exist, the token, the dispatch to the handlers). Each path has its methods (`allowed`); PUT and
//! POST carry a JSON body capped at 512 KiB (`MAX_BODY`).
//! The transport is `server`. The hub API exists only when serve opened a hub (`Ctx.hub`). Nothing
//! here writes to stdout, and no request is logged.

use dtech_aidlc_core::audit::Via;
use dtech_aidlc_core::keychain::{self, Keychain};
use dtech_aidlc_core::spawn::Tools;
use dtech_aidlc_core::toolbox::Toolbox;
use dtech_aidlc_core::{ai, config, github, home, hub, images, runner, stage_edit, util};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The body cap of every PUT and POST: above the worst JSON form of every advertised text limit
/// (a 64 KiB description of control characters is 384 KiB).
pub(crate) const MAX_BODY: usize = 512 * 1024;

/// How many uploads of an image may run at once.
pub(crate) const UPLOADS: usize = 2;

pub(crate) const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'";

/// Vendored Chart.js 4.6.2, unchanged bytes of `dist/chart.umd.min.js` from `npm pack chart.js@4.6.2`.
/// sha256 3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113.
/// Update by hand at each release: check `npm view chart.js version` and the GitHub advisories, re-vendor with
/// `npm pack chart.js@X` in an empty dir (run nothing from it), then update this comment, the sha256 and the banner
/// in `assets_are_csp_safe`.
pub(crate) const CHART_JS: &str = include_str!("assets/chart.umd.min.js");

/// Vendored Mermaid 13.0.0, unchanged bytes of `dist/mermaid.min.js` from `npm pack mermaid@13.0.0`.
/// sha256 bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5.
/// It runs only inside the sandboxed `/mermaid-frame` document, never in the app page. Update by hand with
/// `crates/web/mermaid/vendor.sh` (edit the version and sha256 there), then update this comment, the sha256
/// in `mermaid_assets_are_pinned` and the notices in `crates/web/mermaid/THIRD_PARTY_NOTICES.txt`.
pub(crate) const MERMAID_JS: &str = include_str!("assets/mermaid.min.js");

/// The first-party glue that drives `mermaid.render` inside the frame and talks to the page by `postMessage`.
pub(crate) const FRAME_JS: &str = include_str!("assets/mermaid-frame.js");

/// Vendored xterm.js: unchanged bytes of `lib/xterm.js` and `css/xterm.css` of `@xterm/xterm` 6.0.0 and of
/// `lib/addon-fit.js` of `@xterm/addon-fit` 0.11.0, from `npm pack`.
/// sha256 14903579ff54664cd72f8e8699e6961a6272c21863ec1c3b118cdc8af5d4a972 (xterm.js),
/// 854a7c0fb70e8b1a083c16797ab827299fb18744f5ad34f227b48337e33293c6 (xterm.css),
/// ba3ea256ce0620a0992a197d6c9baea64823fc93d8da07a9e366ca9943c18527 (xterm-fit.js).
/// They run only inside the sandboxed `/terminal-frame` document. Update by hand with
/// `crates/web/xterm/vendor.sh` (edit the versions and sha256 there), then update this comment and the
/// sha256 in `xterm_assets_are_pinned`.
pub(crate) const XTERM_JS: &str = include_str!("assets/xterm.js");
pub(crate) const XTERM_CSS: &str = include_str!("assets/xterm.css");
pub(crate) const XTERM_FIT_JS: &str = include_str!("assets/xterm-fit.js");

/// The licences of xterm.js; they go with it into the frame document.
pub(crate) const XTERM_NOTICES: &str = include_str!("../../xterm/THIRD_PARTY_NOTICES.txt");

/// The first-party glue between xterm.js and the page.
pub(crate) const TERMINAL_FRAME_JS: &str = include_str!("assets/terminal-frame.js");

/// The first-party script of `/mockup-frame`, which puts a mockup into its inner frame.
pub(crate) const MOCKUP_FRAME_JS: &str = include_str!("assets/mockup-frame.js");

/// The Markdown editor: CodeMirror 6 + @replit/codemirror-vim, built from `crates/web/editor/entry.js`.
/// Pinned: @codemirror/state 6.7.6, view 6.44.3, commands 6.11.2, language 6.13.1, search 6.7.3,
/// lang-markdown 6.5.3, @lezer/highlight 1.2.5, @replit/codemirror-vim 6.4.0; built with esbuild 0.28.2.
/// sha256 aefc7ae11da6e33fc221f7f2c918cbc449f788c66512cb9cfb9d652bbf5213e3.
/// Rebuild by hand: `cd crates/web/editor && npm ci && ./build.sh`, then update this comment. The
/// licence of every bundled package is in `crates/web/editor/THIRD_PARTY_NOTICES.txt`, appended to
/// the bundle as its last comment. The bundle has no `innerHTML`. Loaded only by `MarkdownEditor`.
pub(crate) const EDITOR_JS: &str = include_str!("assets/editor.min.js");

pub struct Response {
    pub(crate) status: u16,
    pub(crate) content_type: &'static str,
    pub(crate) body: Vec<u8>,
    pub(crate) allow: Option<&'static str>,
    pub(crate) www_authenticate: bool,
}

impl Response {
    fn ok(content_type: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status: 200,
            content_type,
            body: body.into(),
            allow: None,
            www_authenticate: false,
        }
    }

    pub(crate) fn err(status: u16, code: &str) -> Response {
        Response {
            status,
            content_type: "application/json",
            body: format!("{{\"error\":\"{code}\"}}").into_bytes(),
            allow: (status == 405).then_some("GET"),
            www_authenticate: status == 401,
        }
    }

    pub(super) fn json(v: serde_json::Value) -> Response {
        Response::ok("application/json", v.to_string())
    }

    /// An error whose body says more than its code.
    fn err_json(status: u16, code: &str, body: serde_json::Value) -> Response {
        let mut r = Response::err(status, code);
        r.body = body.to_string().into_bytes();
        r
    }

    /// `{"error": code, "message": message}` (502 `gh_failed` carries gh's first stderr line).
    pub(super) fn err_msg(status: u16, code: &str, message: &str) -> Response {
        let body = serde_json::json!({"error": code, "message": message});
        Response::err_json(status, code, body)
    }

    /// `{"error":"invalid_field","field":"<f>"}`.
    fn field_err(status: u16, field: &str) -> Response {
        let body = serde_json::json!({"error": "invalid_field", "field": field});
        Response::err_json(status, "invalid_field", body)
    }
}

fn not_allowed(allow: &'static str) -> Response {
    let mut r = Response::err(405, "method_not_allowed");
    r.allow = Some(allow);
    r
}

pub(crate) fn reason(status: u16) -> &'static str {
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
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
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

#[derive(Clone)]
pub(crate) struct Ctx {
    pub(crate) home: PathBuf,
    pub(crate) port: u16,
    /// The hub resolved once at startup; `None` is Mode 1.
    pub(crate) hub: Option<home::Root>,
    /// The external tools and the base env for `gh` calls (Check access, GitHub settings).
    pub(crate) tools: Tools,
    pub(crate) base_env: Vec<(String, String)>,
    /// Settings → Admin → Tools: the tool versions and the one install job of this server.
    pub(crate) toolbox: Arc<Toolbox>,
    /// The Assistant's replies: one at a time.
    #[cfg(unix)]
    pub(crate) replies: Arc<dtech_aidlc_core::assistant_run::Replies>,
    /// Terminal view: one terminal per hub.
    #[cfg(unix)]
    pub(crate) terminal: Arc<super::terminal_service::Service>,
    /// The places of running image uploads (`UPLOADS`).
    pub(crate) uploads: Arc<tokio::sync::Semaphore>,
}

pub(super) fn bad() -> Response {
    Response::err(400, "bad_request")
}

/// One parsed request: header names lowercased, values OWS-trimmed (RFC 9110 space/tab), the
/// body empty unless `body_len` allowed reading it.
#[derive(Clone)]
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
        self.headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

/// The two routes that take one raw image instead of JSON.
pub(crate) fn is_upload(method: &str, path: &str) -> bool {
    method == "POST" && matches!(path, "/api/images/chat" | "/api/images/task")
}

/// Refuses an upload by its `Content-Length`, before its body is read.
pub(crate) fn check_upload_len(r: &Request) -> Result<(), Response> {
    let length = match r.all("content-length")[..] {
        [v] => v.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if length > images::MAX_BYTES as u64 {
        return Err(Response::err_msg(
            413,
            "image_too_large",
            "The image is larger than 5 MiB, the limit for one image.",
        ));
    }
    Ok(())
}

pub(crate) fn uploads_busy() -> Response {
    Response::err_msg(
        429,
        "uploads_busy",
        "Two images are being uploaded. Try again in a moment.",
    )
}

/// `Some(n)` when the request is a PUT or POST with exactly one `Content-Length` in
/// `1..=MAX_BODY`, or up to 5 MiB for an image upload. Everything else is left to `route`, the single place for the rules.
pub(crate) fn body_len(method: &str, path: &str, headers: &[(String, String)]) -> Option<usize> {
    if method != "PUT" && method != "POST" {
        return None;
    }
    let max = if is_upload(method, path) {
        images::MAX_BYTES
    } else {
        MAX_BODY
    };
    let lens: Vec<&str> = headers
        .iter()
        .filter(|(n, _)| n == "content-length")
        .map(|(_, v)| v.as_str())
        .collect();
    match lens[..] {
        [v] => v.parse().ok().filter(|n| (1..=max).contains(n)),
        _ => None,
    }
}

/// Rows 3–7: the byte rule, the method table, Host, Transfer-Encoding, GET body, Origin.
pub(crate) fn check(r: &Request, port: u16) -> Result<(), Response> {
    // Row 3 on each part (the transport may have parsed the head already).
    let bad_byte = |s: &str| {
        s.bytes()
            .any(|b| b >= 0x80 || b == 0x7f || (b < 0x20 && b != b'\t'))
    };
    if bad_byte(&r.method)
        || bad_byte(&r.path)
        || r.query.as_deref().is_some_and(bad_byte)
        || r.headers.iter().any(|(n, v)| bad_byte(n) || bad_byte(v))
    {
        return Err(bad());
    }
    let method = r.method.as_str();
    if method.is_empty()
        || !method
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    {
        return Err(bad());
    }
    if r.headers.iter().any(|(name, _)| {
        name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':')
    }) {
        return Err(bad());
    }
    // Row 4: the method table; anything else is 405 with `Allow`. Only a PUT or POST body is
    // read. An unknown API path has no methods: it is refused last, so that Host and Origin come
    // first there too.
    let allow = allowed(&r.path);
    if let Some(allow) = allow.filter(|a| !a.split(", ").any(|m| m == method)) {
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
        || r.all("sec-fetch-site")
            .iter()
            .any(|v| !matches!(*v, "same-origin" | "none"))
    {
        return Err(Response::err(403, "origin_rejected"));
    }
    // A PUT, POST or DELETE must also carry exactly one Origin, ours.
    if (put || post || method == "DELETE") && origins[..] != [origin.as_str()] {
        return Err(Response::err(403, "origin_rejected"));
    }
    if allow.is_none() {
        return Err(Response::err(404, "not_found"));
    }
    Ok(())
}

/// Whether the path exists and the token is right; the token. The only checks that need no body:
/// `server` asks them before it reads an image.
pub(crate) fn authorize(r: &Request, ctx: &Ctx) -> Result<String, Response> {
    let path = r.path.as_str();
    // Row 8 for /api: exact raw target, no percent-decoding, query only on /api/events, /api/usage,
    // /api/intents/<id>/log (`after=<offset>`) and /api/assistant (`chat=<id>&after=<message>`).
    // Pages and assets are served by `server` (no query, this mode only).
    if !(app_api(path) || ext_api(path) || (ctx.hub.is_some() && hub_api(path))) {
        return Err(Response::err(404, "not_found"));
    }
    // Row 9: exactly one `Authorization: Bearer <token>`, checked against the token file on
    // every request, so a rotate takes effect at once.
    let Ok(token) = home::token(&ctx.home) else {
        return Err(Response::err(503, "token_unavailable"));
    };
    let auth = r.all("authorization");
    let presented = match auth[..] {
        [one] => one.strip_prefix("Bearer "),
        _ => None,
    };
    if !presented.is_some_and(|p| ct_eq(p.as_bytes(), token.as_bytes())) {
        return Err(Response::err(401, "unauthorized"));
    }
    if let Some(h) = ctx.hub.as_ref().filter(|_| hub_api(path)) {
        if !h.path.is_dir() {
            return Err(Response::err(503, "hub_unavailable"));
        }
    }
    Ok(token)
}

/// Row 8 (which paths exist), row 9 (the token) and the dispatch, for a request `check` passed.
pub(crate) fn route(r: &Request, ctx: &Ctx) -> Response {
    let (method, path, query) = (r.method.as_str(), r.path.as_str(), r.query.as_deref());
    let (put, post) = (method == "PUT", method == "POST");
    let token = match authorize(r, ctx) {
        Ok(token) => token,
        Err(refused) => return refused,
    };
    if is_upload(method, path) {
        return match &ctx.hub {
            Some(h) => post_image(h, r),
            None => Response::err(404, "not_found"),
        };
    }
    if put || post {
        let seg = segments(path);
        return match (path, json_body(r)) {
            (_, Err(r)) => r,
            (_, Ok(_)) if matches!(seg[..], ["api", "extensions", "repo", _, _]) => {
                Response::err(403, "repo_layer_read_only")
            }
            (_, Ok(obj)) if matches!(seg[..], ["api", "extensions", "hub", _, _]) => match &ctx.hub
            {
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
            ("/api/settings/ai/models", Ok(obj)) => post_ai_models(ctx, &obj),
            ("/api/settings/ai/login", Ok(obj)) => post_ai_login(ctx, &obj),
            ("/api/settings/agents", Ok(obj)) => put_agents(ctx, &obj),
            ("/api/settings/tools/install", Ok(obj)) => post_tools_install(ctx, &obj),
            ("/api/settings/github/test", Ok(obj)) => post_github_test(ctx, &token, &obj),
            ("/api/settings/github/login", Ok(obj)) if obj.is_empty() => post_login(ctx, &token),
            ("/api/settings/github/login", Ok(_)) => bad(),
            (p, Ok(obj)) => match (&ctx.hub, &seg[..]) {
                (
                    Some(h),
                    ["api", "intents", id, verb @ ("answer" | "back" | "close" | "commit" | "pr" | "ship")],
                ) if hub_api(p) => post_intent_wip(ctx, h, id, verb, &obj),
                (Some(h), ["api", "intents", id, "gate"]) if hub_api(p) => {
                    post_gate(ctx, h, id, &obj)
                }
                (Some(h), ["api", "intents", id, "followup"]) if hub_api(p) => {
                    post_followup(ctx, h, id, &obj)
                }
                (Some(h), ["api", "intents", id, "ci"]) if hub_api(p) => post_ci(ctx, h, id, &obj),
                (Some(h), ["api", "tasks", id, "suggest-title"]) if hub_api(p) => {
                    post_suggest_title(ctx, h, id, &obj)
                }
                (Some(h), ["api", "tasks", id, "delete"]) if hub_api(p) => {
                    post_delete_task(h, id, &obj)
                }
                (Some(h), ["api", "intents", id, "remove"]) if hub_api(p) => {
                    post_remove(h, id, &obj)
                }
                (Some(h), ["api", "intents", id, "artifacts", stage]) if hub_api(p) => {
                    put_artifact(h, id, stage, &obj)
                }
                (Some(h), ["api", "assistant", "terminal", rest @ ..]) if hub_api(p) => {
                    super::terminal::write(ctx, h, rest, &obj)
                }
                (Some(h), ["api", "assistant", rest @ ..]) if hub_api(p) => {
                    super::assistant::write(ctx, h, put, rest, &obj)
                }
                (Some(h), _) if hub_api(p) => post_hub(h, p, &obj),
                _ => Response::err(404, "not_found"),
            },
        };
    }
    if method == "DELETE" {
        return match path {
            "/api/settings/github/login" => delete_login(),
            "/api/settings/ai/login" => {
                Response::json(dtech_aidlc_core::claude_login::cancel().to_json())
            }
            _ => Response::err(404, "not_found"),
        };
    }
    if !matches!(path, "/api/events" | "/api/usage") {
        let takes_query = matches!(
            segments(path)[..],
            ["api", "intents", _, "log"] | ["api", "assistant"]
        );
        if query.is_some() && !takes_query {
            return Response::err(400, "bad_query");
        }
        return match path {
            "/api/settings/access" => get_access(ctx, &token),
            "/api/settings/registry" => get_registry(ctx),
            "/api/app" => get_app(ctx),
            "/api/settings/general" | "/api/settings/repos" | "/api/settings/workflow" => {
                get_hub_settings(ctx, path)
            }
            "/api/settings/github" => get_github(ctx, &token),
            "/api/settings/ai" => get_ai(ctx, &token),
            "/api/settings/agents" => get_agents(ctx),
            "/api/settings/github/login" => get_login(ctx, &token),
            "/api/settings/ai/login" => get_ai_login(ctx),
            "/api/settings/tools" => get_tools(ctx),
            p if ext_api(p) => get_extensions(ctx, p),
            p => match &ctx.hub {
                Some(h) if hub_api(p) => get_hub(ctx, h, p, query),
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
        dtech_aidlc_core::removal::events(&roots, q)
    };
    match result {
        Ok(v) => Response::json(v),
        Err((status, code)) => Response::err(status, code),
    }
}

pub(super) type Obj = serde_json::Map<String, serde_json::Value>;

/// The path's segments after the leading `/`.
fn segments(path: &str) -> Vec<&str> {
    path.split('/').skip(1).collect()
}

/// The method table (D9) as data, so the parity check (`parity::missing`) can read it: route
/// patterns with `*` for one segment, and their `Allow` value.
pub(crate) const METHODS: &[(&str, &str)] = &[
    ("/api/settings/access", "GET, PUT"),
    ("/api/settings/registry", "GET, PUT"),
    ("/api/settings/general", "GET, PUT"),
    ("/api/settings/repos", "GET, PUT"),
    ("/api/settings/workflow", "GET, PUT"),
    ("/api/settings/github", "GET, PUT"),
    ("/api/settings/ai", "GET, PUT"),
    ("/api/settings/ai/test", "POST"),
    ("/api/settings/ai/models", "POST"),
    ("/api/settings/ai/login", "GET, POST, DELETE"),
    ("/api/settings/github/test", "POST"),
    ("/api/tasks", "GET, POST"),
    ("/api/tasks/*", "GET, PUT"),
    ("/api/tasks/*/deletion", "GET"),
    ("/api/tasks/*/delete", "POST"),
    ("/api/settings/agents", "GET, PUT"),
    ("/api/settings/github/login", "GET, POST, DELETE"),
    ("/api/tasks/*/intents", "POST"),
    ("/api/tasks/*/done", "POST"),
    ("/api/tasks/*/suggest-title", "POST"),
    ("/api/intents/*/gate", "POST"),
    ("/api/intents/*/followup", "POST"),
    ("/api/intents/*/ci", "POST"),
    ("/api/intents", "GET"),
    ("/api/intents/*/removal", "GET"),
    ("/api/intents/*/remove", "POST"),
    ("/api/intents/*/commits", "GET"),
    ("/api/intents/*/commits/*/*", "GET"),
    ("/api/intents/*/proof/*", "GET"),
    ("/api/intents/*/proof/*/*", "GET"),
    ("/api/intents/*/artifacts/*", "GET, PUT"),
    ("/api/intents/*/mockups", "GET"),
    ("/api/intents/*/mockups/*", "GET"),
    ("/api/intents/*/retry", "POST"),
    ("/api/intents/*/run", "POST"),
    ("/api/intents/*/pause", "POST"),
    ("/api/intents/*/compact", "POST"),
    ("/api/intents/*/resume", "POST"),
    ("/api/intents/*/answer", "POST"),
    ("/api/intents/*/back", "POST"),
    ("/api/intents/*/close", "POST"),
    ("/api/intents/*/commit", "POST"),
    ("/api/intents/*/pr", "POST"),
    ("/api/intents/*/ship", "POST"),
    ("/api/intents/*/model", "PUT"),
    ("/api/settings/repos/check", "POST"),
    ("/api/extensions/hub/*/*", "PUT"),
    ("/api/extensions/repo/*/*", "PUT"),
    ("/api/assistant", "GET"),
    ("/api/assistant/messages", "POST"),
    ("/api/assistant/stop", "POST"),
    ("/api/assistant/actions/*", "POST"),
    ("/api/assistant/chats/*/delete", "POST"),
    ("/api/assistant/memory", "GET, POST"),
    ("/api/assistant/memory/clear", "POST"),
    ("/api/assistant/memory/*", "PUT"),
    ("/api/assistant/memory/*/delete", "POST"),
    ("/api/assistant/terminal", "GET, PUT"),
    ("/api/assistant/terminal/open", "POST"),
    ("/api/assistant/terminal/close", "POST"),
    ("/api/assistant/terminal/input", "POST"),
    ("/api/assistant/terminal/claude", "POST"),
    ("/api/assistant/terminal/stream", "GET"),
    ("/api/images/chat", "POST"),
    ("/api/images/task", "POST"),
    ("/api/settings/tools", "GET"),
    ("/api/settings/tools/install", "POST"),
];

/// The `Allow` value of `path`: from `METHODS`, or `GET` for pages, assets and the other API paths.
/// `None` is an API path that does not exist, whatever the method.
fn allowed(path: &str) -> Option<&'static str> {
    let segs = segments(path);
    let fits = |pattern: &str| {
        let parts: Vec<&str> = pattern.trim_start_matches('/').split('/').collect();
        parts.len() == segs.len() && parts.iter().zip(&segs).all(|(p, s)| *p == "*" || p == s)
    };
    if let Some((_, allow)) = METHODS.iter().find(|(p, _)| fits(p)) {
        return Some(allow);
    }
    let exists = segs[..1] != ["api"] || app_api(path) || ext_api(path) || hub_api(path);
    exists.then_some("GET")
}

/// The API paths of the app itself, which exist without a hub.
fn app_api(path: &str) -> bool {
    matches!(
        path,
        "/api/events"
            | "/api/usage"
            | "/api/settings/access"
            | "/api/settings/registry"
            | "/api/app"
    )
}

/// `/board`, `/board/task/<id>`, `/board/intent/<id>` with a valid id.
pub(crate) fn board_page(path: &str) -> bool {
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
    let (true, Some(content), Some(revision), Some(dry_run)) = (
        shape(o, &["content", "revision"], &["dry_run"]),
        content,
        revision,
        dry_run,
    ) else {
        return bad();
    };
    if content.len() > extension::CONTENT_MAX {
        return Response::field_err(400, "content");
    }
    match extension::save_hub(&h.path, kind, name, content, revision, dry_run, Via::Board) {
        Ok(v) => Response::json(v),
        Err((status, code, errors)) => {
            let body = serde_json::json!({"error": code, "errors": errors});
            Response::err_json(status, code, body)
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
            let rows = roots
                .into_iter()
                .filter(|r| !r.hub)
                .map(|r| {
                    (
                        r.name,
                        "working-copy".to_owned(),
                        Ok(extension::Source::Dir(r.path)),
                    )
                })
                .collect();
            (None, rows)
        }
    };
    match segments(path)[..] {
        ["api", "extensions", k, n] => extension::detail(k, n, hub, &sources)
            .map_or_else(|| Response::err(404, "not_found"), Response::json),
        _ => Response::json(extension::listing(&sources, hub)),
    }
}

/// The hub API routes (404 in Mode 1), ids checked with `valid_id`.
fn hub_api(path: &str) -> bool {
    match segments(path)[..] {
        ["api", "settings", "general" | "repos" | "workflow" | "github" | "ai" | "agents"]
        | ["api", "settings", "repos", "check"]
        | ["api", "settings", "ai" | "github", "test"]
        | ["api", "settings", "ai", "models" | "login"]
        | ["api", "settings", "github", "login"]
        | ["api", "settings", "tools"]
        | ["api", "settings", "tools", "install"]
        | ["api", "resources"]
        | ["api", "assistant"]
        | ["api", "assistant", "messages" | "stop" | "memory" | "terminal"]
        | ["api", "assistant", "terminal", "open" | "close" | "input" | "claude" | "stream"]
        | ["api", "tasks" | "intents"] => true,
        ["api", "assistant", "actions" | "memory", id]
        | ["api", "assistant", "chats" | "memory", id, "delete"]
        | ["api", "images", id] => util::valid_id(id),
        ["api", "tasks", id]
        | ["api", "tasks", id, "intents" | "done" | "suggest-title" | "deletion" | "delete"]
        | ["api", "intents", id]
        | ["api", "intents", id, "gate" | "retry" | "run" | "pause" | "resume" | "model" | "log"]
        | ["api", "intents", id, "session" | "compact"]
        | ["api", "intents", id, "answer" | "back" | "close" | "commit" | "pr" | "ship"]
        | ["api", "intents", id, "followup" | "ci-failure" | "ci" | "commits"]
        | ["api", "intents", id, "removal" | "remove"]
        | ["api", "intents", id, "commits", _, _] => util::valid_id(id),
        ["api", "intents", id, "proof", stage] => {
            util::valid_id(id) && dtech_aidlc_core::stages::get(stage).is_some()
        }
        ["api", "intents", id, "mockups"] => util::valid_id(id),
        ["api", "intents", id, "mockups", name] => {
            util::valid_id(id) && dtech_aidlc_core::proof::valid_name(name)
        }
        ["api", "intents", id, "proof", stage, name] => {
            util::valid_id(id)
                && dtech_aidlc_core::stages::get(stage).is_some()
                && dtech_aidlc_core::proof::valid_name(name)
        }
        ["api", "intents", id, "artifacts", stage] => util::valid_id(id) && util::valid_id(stage),
        ["api", "intents", id, "extensions", stage] => {
            util::valid_id(id) && dtech_aidlc_core::stages::get(stage).is_some()
        }
        ["api", "extensions", "hub" | "repo", k, n] => {
            dtech_aidlc_core::extension::item_rel(k, n).is_some()
        }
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
    Response::json(
        serde_json::json!({"mode": "hub", "hub": {"root": h.name, "name": name, "description": description}}),
    )
}

/// PUT body rules, in order: Content-Type 415, Content-Length 400/413, length match 400, JSON object 400.
fn json_body(r: &Request) -> Result<Obj, Response> {
    let body = r.body.as_slice();
    if !matches!(
        r.all("content-type")[..],
        ["application/json" | "application/json; charset=utf-8"]
    ) {
        return Err(Response::err(415, "unsupported_media_type"));
    }
    let n = match r.all("content-length")[..] {
        [v] => v.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if n > MAX_BODY {
        return Err(Response::err_msg(
            413,
            "body_too_large",
            "The text is too long for one request (limit 512 KiB).",
        ));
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
    Response::json(
        serde_json::json!({"token_masked": home::masked(token), "port_saved": saved,
        "port_listening": ctx.port, "port_default": home::DEFAULT_PORT}),
    )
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
            v => match v
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n > 0)
            {
                Some(n) => Some(n),
                None => return bad(),
            },
        };
        return match home::set_port(&ctx.home, port, Via::Board) {
            Ok(()) => {
                Response::json(serde_json::json!({"port_saved": port, "restart_required": true}))
            }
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
        return match home::rotate_token(&ctx.home, Via::Board) {
            Ok(t) => Response::json(serde_json::json!({ "token": t })),
            Err(_) => Response::err(503, "token_unavailable"),
        };
    }
    bad()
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

/// Maps a hub setting write result (the setter audited it): `(400, field)` is
/// `invalid_field`, anything else 503.
fn hub_write(r: Result<Vec<hub::Change>, (u16, String)>) -> Option<Response> {
    match r {
        Ok(_) => None,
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
        return Response::field_err(
            400,
            if o["name"].is_string() {
                "description"
            } else {
                "name"
            },
        );
    };
    hub_write(hub::set_general(&h.path, name, description, Via::Board))
        .unwrap_or_else(|| get_hub_settings(ctx, "/api/settings/general"))
}

/// `{gates, max_parallel, stage_timeout}` with full values, and `auto_compact` from newer clients.
fn put_workflow(ctx: &Ctx, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let need = ["gates", "max_parallel", "stage_timeout"];
    if !shape(o, &need, &[config::AUTO_COMPACT]) {
        return bad();
    }
    let body = serde_json::Value::Object(o.clone());
    let saved = hub::set_workflow(&h.path, &body, Via::Board);
    if matches!(&saved, Err((400, field)) if field == config::AUTO_COMPACT) {
        let message = format!("Auto-compact threshold {}", config::AUTO_COMPACT_RULE);
        let body = serde_json::json!({"error": "invalid_field", "field": config::AUTO_COMPACT,
            "message": message});
        return Response::err_json(400, "invalid_field", body);
    }
    hub_write(saved).unwrap_or_else(|| get_hub_settings(ctx, "/api/settings/workflow"))
}

/// Exactly one of `{"add": repo}`, `{"edit": {"name", "repo"}}`, `{"delete": name}`; returns the list.
fn put_repos(ctx: &Ctx, o: &Obj) -> Response {
    use dtech_aidlc_core::repos;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let edit = o
        .get("edit")
        .and_then(|e| e.as_object())
        .filter(|e| keys(e, &["name", "repo"]));
    let r = if keys(o, &["add"]) {
        repos::add_hub(&h.path, &o["add"], Via::Board)
    } else if let (true, Some(e)) = (keys(o, &["edit"]), edit) {
        let Some(name) = e["name"].as_str() else {
            return bad();
        };
        repos::edit_hub(&h.path, name, &e["repo"], Via::Board)
    } else if let (true, Some(name)) = (
        keys(o, &["delete"]),
        o.get("delete").and_then(|v| v.as_str()),
    ) {
        repos::delete_hub(&h.path, name, Via::Board)
    } else {
        return bad();
    };
    match r {
        Ok(_) => get_hub_settings(ctx, "/api/settings/repos"),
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
        // Its size, or an image it names.
        400 if message.starts_with("the description") || message.starts_with("The image") => {
            let body = serde_json::json!({"error": "invalid_field", "field": "description",
                "message": message});
            Response::err_json(400, "invalid_field", body)
        }
        400 => Response::field_err(
            400,
            if message.contains("repo hint") {
                "repo_hints"
            } else if message.contains("task type") {
                "type"
            } else {
                "title"
            },
        ),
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
pub(super) fn shape(o: &Obj, need: &[&str], opt: &[&str]) -> bool {
    need.iter().all(|k| o.contains_key(*k))
        && o.keys()
            .all(|k| need.contains(&k.as_str()) || opt.contains(&k.as_str()))
}

/// An optional string-array field: absent is `Some(None)`, a string array `Some(Some(v))`, anything else `None`.
fn opt_strings(o: &Obj, k: &str) -> Option<Option<Vec<String>>> {
    match o.get(k) {
        None => Some(None),
        Some(v) => v
            .as_array()?
            .iter()
            .map(|s| s.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .map(Some),
    }
}

/// Stores the raw body as an image that waits for its message or task.
fn post_image(h: &home::Root, r: &Request) -> Response {
    if let Err(refused) = check_upload_len(r) {
        return refused;
    }
    if r.all("content-length")[..] != [r.body.len().to_string().as_str()] {
        return bad();
    }
    let name = match r.all("x-image-name")[..] {
        [] => Some(String::new()),
        [encoded] => percent_decode(encoded),
        _ => None,
    };
    let Some(name) = name else { return bad() };
    images::store_draft(&h.path, &name, &r.body, util::now_ms())
        .map_or_else(refused, |image| Response::json(image.to_json()))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        out.push((digit()? * 16 + digit()?) as u8);
    }
    String::from_utf8(out).ok()
}

fn get_image(h: &home::Root, id: &str) -> Response {
    images::read(&h.path, id).map_or_else(refused, |(media_type, bytes)| {
        let content_type = match media_type.as_str() {
            "image/png" => "image/png",
            "image/jpeg" => "image/jpeg",
            _ => "image/webp",
        };
        Response::ok(content_type, bytes)
    })
}

/// GET of a task or intent route. Only reached in hub mode with valid ids (row 8); `query` only
/// on the log route.
fn get_hub(ctx: &Ctx, h: &home::Root, path: &str, query: Option<&str>) -> Response {
    use dtech_aidlc_core::{changes, intent, mockups, proof, removal, stages, task, task_deletion};
    match segments(path)[..] {
        ["api", "resources"] => Response::json(dtech_aidlc_core::host_stats::read(&h.path)),
        ["api", "assistant", "terminal"] => super::terminal::get(ctx),
        ["api", "assistant", ref rest @ ..] => super::assistant::get(ctx, h, rest, query),
        ["api", "images", id] => get_image(h, id),
        ["api", "intents"] => intent::status(&h.path, None).map_or_else(intent_err, Response::json),
        ["api", "intents", id, "removal"] => {
            removal::plan(&h.path, id).map_or_else(refused, Response::json)
        }
        ["api", "tasks", id, "deletion"] => {
            task_deletion::plan(&h.path, id).map_or_else(refused, Response::json)
        }
        ["api", "tasks"] => task::list(&h.path).map_or_else(task_err, Response::json),
        ["api", "tasks", id] => task::detail(&h.path, id).map_or_else(task_err, Response::json),
        ["api", "intents", id] => detail_with_ci(ctx, h, id)
            .map(|live| live.detail)
            .map_or_else(intent_err, Response::json),
        ["api", "intents", id, "commits"] => intent::state(&h.path, id)
            .map(|st| changes::commits(&h.path, &st))
            .map_or_else(intent_err, Response::json),
        ["api", "intents", id, "commits", repo, sha] => {
            let st = match intent::state(&h.path, id) {
                Ok(st) => st,
                Err(e) => return intent_err(e),
            };
            match changes::patch(&h.path, &st, repo, sha) {
                Ok(v) => Response::json(v),
                Err(changes::PatchError::NotFound) => Response::err(404, "not_found"),
                Err(changes::PatchError::Git(e)) => Response::err_msg(500, "git_failed", &e),
            }
        }
        ["api", "intents", id, "proof", stage] => intent::state(&h.path, id)
            .map(|st| proof::list(&h.path, id, &st, stage).json())
            .map_or_else(intent_err, Response::json),
        ["api", "intents", id, "mockups"] => intent::state(&h.path, id)
            .map(|_| mockups::list(&h.path, id))
            .map(|all| serde_json::json!({"mockups": all.iter().map(mockups::Mockup::json).collect::<Vec<_>>()}))
            .map_or_else(intent_err, Response::json),
        ["api", "intents", id, "mockups", name] => mockups::read(&h.path, id, name).map_or_else(
            || Response::err(404, "not_found"),
            |html| Response::json(serde_json::json!({"name": name, "html": html})),
        ),
        ["api", "intents", id, "proof", stage, name] => proof::read(&h.path, id, stage, name)
            .map_or_else(
                || Response::err(404, "not_found"),
                |(kind, bytes)| Response::ok(kind, bytes),
            ),
        ["api", "intents", id, "ci-failure"] => match detail_with_ci(ctx, h, id) {
            Ok(live) => Response::json(dtech_aidlc_core::pr_status::ci_failure(
                &live.detail,
                &h.path,
                &ctx.tools.gh,
                live.env.as_deref(),
            )),
            Err(e) => intent_err(e),
        },
        ["api", "intents", id, "artifacts", stage] if stages::get(stage).is_some() => {
            get_artifact(h, id, stage)
        }
        ["api", "intents", id, "extensions", stage] => {
            intent::stage_extensions(&h.path, id, stage).map_or_else(intent_err, Response::json)
        }
        ["api", "intents", id, "session"] => get_session(h, id),
        ["api", "intents", id, "log"] => {
            let Some(after) = log_after(query) else {
                return Response::err(400, "bad_query");
            };
            runner::live(&h.path, id, after)
                .map_or_else(|(status, code)| Response::err(status, code), Response::json)
        }
        _ => Response::err(404, "not_found"),
    }
}

fn get_session(h: &home::Root, id: &str) -> Response {
    dtech_aidlc_core::session_live::view(&h.path, id, util::now_ms())
        .map_or_else(|(status, code)| Response::err(status, code), Response::json)
}

/// An intent as the page shows it, after the PR read.
struct Live {
    detail: serde_json::Value,
    /// The hub's gh env, when it has one.
    env: Option<Vec<(String, String)>>,
    /// Merged heads an older intent did not record yet; a write records them first.
    merged: Vec<(String, String)>,
}

impl Live {
    /// Records the merged heads, so core does not count shipped work as unpushed.
    fn record_merged(&self, h: &home::Root, id: &str) -> Result<(), String> {
        if self.merged.is_empty() {
            return Ok(());
        }
        dtech_aidlc_core::intent::record_pushed(&h.path, id, &self.merged)
    }
}

/// `intent::detail` with each repo's PR and CI (at most one `gh pr list` per repo per minute from
/// the board) and the situation they give.
fn detail_with_ci(ctx: &Ctx, h: &home::Root, id: &str) -> Result<Live, String> {
    let mut v = dtech_aidlc_core::intent::detail(&h.path, id)?;
    let env = github::hub_env(&h.path, &ctx.home, &ctx.base_env, &kc(ctx));
    dtech_aidlc_core::pr_status::attach(
        &mut v,
        &h.path,
        &ctx.tools.gh,
        env.as_deref().map_err(String::as_str),
        Duration::from_secs(60),
    );
    let merged = dtech_aidlc_core::changes::merged_heads(&h.path, id, &mut v);
    dtech_aidlc_core::situation::attach(&mut v);
    Ok(Live {
        detail: v,
        env: env.ok(),
        merged,
    })
}

/// `{}` → reads the CI from GitHub again and answers the intent.
fn post_ci(ctx: &Ctx, h: &home::Root, id: &str, o: &Obj) -> Response {
    if !o.is_empty() {
        return bad();
    }
    dtech_aidlc_core::pr_status::forget(&h.path);
    detail_with_ci(ctx, h, id)
        .map(|live| live.detail)
        .map_or_else(intent_err, Response::json)
}

/// How long a person waits for a title from the AI.
#[cfg(unix)]
const SUGGEST_LIMIT: Duration = Duration::from_secs(30);

/// `{}` → `{title, source: "ai"|"task", profile?, reason?: {code, message}}`: one AI call for an
/// intent title. Without a usable answer the title comes from the task text, with the reason.
fn post_suggest_title(ctx: &Ctx, h: &home::Root, id: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::{task, telemetry, title_suggest};
    if !o.is_empty() {
        return bad();
    }
    let task = match task::show(&h.path, id) {
        Ok(t) => t,
        Err(e) => return task_err(e),
    };
    let start = util::now_ms();
    let (answer, profile, model) = ask_for_title(ctx, h, &task);
    let title =
        answer.and_then(|text| title_suggest::clean(&text).ok_or(title_suggest::Reason::Unusable));
    let source = if title.is_ok() { "ai" } else { "task" };
    let mut event = serde_json::json!({"event": "title.suggested", "via": "board", "source": source,
        "ms": util::now_ms() - start, "outcome": "ok"});
    if let Some(m) = model {
        event["model"] = m.into();
    }
    let out = match title {
        Ok(title) => serde_json::json!({"title": title, "source": source, "profile": profile}),
        Err(reason) => {
            event["reason"] = reason.code().into();
            serde_json::json!({"title": title_suggest::from_task(&task), "source": source,
                "reason": {"code": reason.code(), "message": reason.message()}})
        }
    };
    if let serde_json::Value::Object(fields) = event {
        telemetry::record(&h.path, fields);
    }
    Response::json(out)
}

/// The model's raw answer or why there is none, then the profile and the model that were asked.
type TitleAnswer = (
    Result<String, dtech_aidlc_core::title_suggest::Reason>,
    Option<String>,
    Option<String>,
);

#[cfg(unix)]
fn ask_for_title(ctx: &Ctx, h: &home::Root, task: &serde_json::Value) -> TitleAnswer {
    use dtech_aidlc_core::{runner_loop, title_suggest};
    let question = runner_loop::Question {
        system: title_suggest::SYSTEM,
        input: title_suggest::prompt(task),
        limit: SUGGEST_LIMIT,
    };
    let asked = runner_loop::ask_once(
        &h.path,
        &ctx.home,
        &ctx.base_env,
        &kc(ctx),
        &ctx.tools,
        question,
    );
    (asked.answer, asked.profile, asked.model)
}

/// Windows has no runner, so no AI call either.
#[cfg(not(unix))]
fn ask_for_title(_: &Ctx, _: &home::Root, _: &serde_json::Value) -> TitleAnswer {
    let reason = dtech_aidlc_core::title_suggest::Reason::Unsupported;
    (Err(reason), None, None)
}

/// `{}` → `removal::remove`: deletes the worktrees of this one intent. A partial failure is a 200
/// with `removed: false`.
fn post_remove(h: &home::Root, id: &str, o: &Obj) -> Response {
    if !o.is_empty() {
        return bad();
    }
    dtech_aidlc_core::removal::remove(&h.path, id, Via::Board).map_or_else(refused, Response::json)
}

/// `{"plan": code, "losses"?: code}` → `task_deletion::delete`. A partial failure is a 200 with
/// `deleted: false`; a refusal carries what the page needs for its next step.
fn post_delete_task(h: &home::Root, id: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::task_deletion::{self, Confirmed};
    if !shape(o, &["plan"], &["losses"]) || !o.values().all(serde_json::Value::is_string) {
        return bad();
    }
    let confirmed = Confirmed {
        plan: o["plan"].as_str().unwrap_or_default(),
        losses: o.get("losses").and_then(serde_json::Value::as_str),
    };
    match task_deletion::delete(&h.path, id, Via::Board, confirmed) {
        Ok(done) => Response::json(done),
        Err(e) => Response::err_json(e.status(), e.code(), e.to_json()),
    }
}

/// A core refusal with its own status, code and message.
pub(super) fn refused(e: dtech_aidlc_core::ask::Refused) -> Response {
    Response::err_msg(e.status, e.code, &e.message)
}

/// `{"title"?: string}` → `task::add_followup`: a child intent in the same task, seeded with the
/// CI failure of this intent's PRs when there is one (`ci-failure.md`, which Plan reads).
fn post_followup(ctx: &Ctx, h: &home::Root, id: &str, o: &Obj) -> Response {
    let title = match o.get("title") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(t)) => Some(t.trim().to_owned()),
        Some(_) => return bad(),
    };
    if !shape(o, &[], &["title"]) {
        return bad();
    }
    let live = match detail_with_ci(ctx, h, id) {
        Ok(x) => x,
        Err(e) => return intent_err(e),
    };
    let failure = dtech_aidlc_core::pr_status::ci_failure(
        &live.detail,
        &h.path,
        &ctx.tools.gh,
        live.env.as_deref(),
    );
    let seed = failure["note"]
        .as_str()
        .map(|n| format!("# CI failure after {id}\n\n{n}\n"));
    let title = title
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("Fix CI failure after {id}"));
    dtech_aidlc_core::task::add_followup(&h.path, "board", id, &title, seed.as_deref()).map_or_else(
        |(status, message)| Response::err_msg(status, "followup_refused", &message),
        Response::json,
    )
}

/// The live log's query: none, or exactly `after=<decimal byte offset>`; `None` for anything else.
fn log_after(query: Option<&str>) -> Option<Option<u64>> {
    let Some(q) = query else {
        return Some(None);
    };
    let n = q.strip_prefix("after=")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok().map(Some)
}

/// `intent::artifact`, with `edit`: whether a person may edit the file now, and what a save does.
fn get_artifact(h: &home::Root, id: &str, stage: &str) -> Response {
    let mut v = match dtech_aidlc_core::intent::artifact(&h.path, id, stage) {
        Ok(v) => v,
        Err(e) => return intent_err(e),
    };
    // Without a status the file can still be read, only not edited.
    v["edit"] = stage_edit::status(&h.path, id, stage)
        .unwrap_or_else(|e| serde_json::json!({"allowed": false, "reason": e.message}));
    Response::json(v)
}

/// `{"text": string, "opened": version, "resets": [stage]}` → `stage_edit::save`.
fn put_artifact(h: &home::Root, id: &str, stage: &str, o: &Obj) -> Response {
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let (true, Some(text), Some(opened), Some(Some(resets))) = (
        shape(o, &["text", "opened", "resets"], &[]),
        s("text"),
        s("opened"),
        opt_strings(o, "resets"),
    ) else {
        return bad();
    };
    let edit = stage_edit::Edit {
        text,
        opened,
        resets: &resets,
    };
    stage_edit::save(&h.path, id, stage, &edit, &util::who(), "board")
        .map_or_else(edit_err, Response::json)
}

/// The refusal, with the file's current text or the stages reset now when the page needs them.
fn edit_err(e: stage_edit::EditError) -> Response {
    let mut body = serde_json::json!({"error": e.code, "message": e.message});
    if let Some(text) = e.text {
        body["opened"] = util::fingerprint(text.as_bytes()).into();
        body["text"] = text.into();
    }
    if let Some(resets) = e.resets {
        body["resets"] = resets.into();
    }
    Response::err_json(e.status, e.code, body)
}

/// `{"model": "<alias|id|default>"}` → `intent::set_model`; an invalid model is 400 on `model`.
fn put_intent_model(h: &home::Root, id: &str, o: &Obj) -> Response {
    let model = o.get("model").and_then(|v| v.as_str());
    let (true, Some(model)) = (shape(o, &["model"], &[]), model) else {
        return bad();
    };
    match dtech_aidlc_core::intent::set_model(&h.path, "board", id, model) {
        Ok(v) => Response::json(v),
        Err(e) if e.starts_with("invalid model") => Response::field_err(400, "model"),
        Err(e) => intent_err(e),
    }
}

/// `{title?, description?, type?, repo_hints?}` (at least one) → `task::update`; the task back.
fn put_task(h: &home::Root, id: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::task;
    let fields = ["title", "description", "type", "repo_hints"];
    if o.is_empty() || !shape(o, &[], &fields) {
        return bad();
    }
    let text = |k: &str| match o.get(k) {
        None => Some(None),
        Some(v) => v.as_str().map(|s| Some(s.to_owned())),
    };
    let (Some(title), Some(description), Some(kind), Some(hints)) = (
        text("title"),
        text("description"),
        text("type"),
        opt_strings(o, "repo_hints"),
    ) else {
        return bad();
    };
    let kind = match kind.as_deref().map(task::TaskType::parse).transpose() {
        Ok(k) => k,
        Err(e) => return task_err(e),
    };
    let edit = task::Edit {
        title,
        description,
        kind,
        hints,
    };
    task::update(&h.path, id, edit).map_or_else(task_err, Response::json)
}

/// PUT or POST of a task, gate, runner or model route. Only reached in hub mode with valid ids
/// (row 8).
fn post_hub(h: &home::Root, path: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::task;
    let title = o.get("title").and_then(|v| v.as_str());
    match segments(path)[..] {
        ["api", "tasks"] => {
            let description = o.get("description").map_or(Some(""), |v| v.as_str());
            let kind = match o.get("type") {
                None => Ok(task::TaskType::default()),
                Some(v) => task::TaskType::parse(v.as_str().unwrap_or_default()),
            };
            match (
                shape(o, &["title"], &["description", "type", "repo_hints"]),
                title,
                description,
                opt_strings(o, "repo_hints"),
            ) {
                (true, Some(t), Some(d), Some(hints)) => kind
                    .and_then(|k| task::new(&h.path, t, d, k, hints.unwrap_or_default()))
                    .map_or_else(task_err, Response::json),
                _ => bad(),
            }
        }
        ["api", "tasks", id, "intents"] => match (
            shape(o, &["title"], &["repo_hints"]),
            title,
            opt_strings(o, "repo_hints"),
        ) {
            (true, Some(t), Some(hints)) => task::add_intent(&h.path, "board", id, t, hints)
                .map_or_else(task_err, Response::json),
            _ => bad(),
        },
        ["api", "tasks", id, "done"] if o.is_empty() => {
            task::done(&h.path, id).map_or_else(task_err, Response::json)
        }
        ["api", "tasks", id] => put_task(h, id, o),
        ["api", "intents", id, "model"] => put_intent_model(h, id, o),
        ["api", "intents", id, "compact"] if o.is_empty() => {
            dtech_aidlc_core::session_live::request_compact(&h.path, id, util::now_ms())
                .map_or_else(refused, |()| get_session(h, id))
        }
        ["api", "intents", id, verb @ ("retry" | "run" | "pause" | "resume")] if o.is_empty() => {
            let f = match verb {
                "retry" => runner::retry,
                "run" => runner::run,
                "pause" => runner::pause,
                _ => runner::resume,
            };
            match f(&h.path, id, util::now_ms()) {
                Ok(_) => Response::json(serde_json::json!({ "runner": runner::view(&h.path, id) })),
                Err((status, code)) => Response::err(status, code),
            }
        }
        _ => bad(),
    }
}

// ---- Settings -> AI (P2c D10) ----

pub(super) fn kc(ctx: &Ctx) -> Keychain {
    Keychain::from_env(&ctx.base_env)
}

/// `ai::view`: keys and secrets masked, plus the unverified-machine warning.
fn get_ai(ctx: &Ctx, _token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    match ai::view(&h.path, &ctx.home, &ctx.base_env, &kc(ctx)) {
        Ok(v) => Response::json(v),
        Err(_) => Response::err(503, "settings_unavailable"),
    }
}

fn ai_err(e: ai::Error) -> Response {
    match e {
        (400, field) => Response::field_err(400, &field),
        (404, _) => Response::err(404, "no_profile"),
        (422, m) => Response::err_msg(400, "value_refused", &m),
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
        ai::set_active(&h.path, s("active").unwrap_or_default(), Via::Board)
    } else if keys(o, &["delete"]) && s("delete").is_some() {
        ai::delete_profile(&h.path, &kc, s("delete").unwrap_or_default(), Via::Board)
    } else if keys(o, &["remove_key"]) && s("remove_key").is_some() {
        ai::remove_key(
            &h.path,
            &kc,
            s("remove_key").unwrap_or_default(),
            Via::Board,
        )
    } else if let (true, Some(k)) = (keys(o, &["key"]), o.get("key").and_then(|v| v.as_object())) {
        let (Some(p), Some(val), true) = (
            k.get("profile").and_then(|v| v.as_str()),
            k.get("value").and_then(|v| v.as_str()),
            keys(k, &["profile", "value"]),
        ) else {
            return bad();
        };
        ai::set_key(&h.path, &kc, p, val, Via::Board)
    } else if let (true, Some(p)) = (
        keys(o, &["profile"]),
        o.get("profile").and_then(|v| v.as_object()),
    ) {
        let Some(name) = p.get("name").and_then(|v| v.as_str()) else {
            return Response::field_err(400, "profile.name");
        };
        let mut fields = p.clone();
        fields.remove("name");
        ai::upsert_profile(
            &h.path,
            name,
            &serde_json::Value::Object(fields),
            Via::Board,
        )
    } else {
        return bad();
    };
    match r {
        Ok(_) => get_ai(ctx, token),
        Err(e) => ai_err(e),
    }
}

/// `{"profile", "try": {key: value}?}`: the probes through the runner's env, or 409 with the runner's block text.
fn post_ai_test(ctx: &Ctx, _token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let Some(p) = o
        .get("profile")
        .and_then(|v| v.as_str())
        .filter(|_| shape(o, &["profile"], &["try"]))
    else {
        return bad();
    };
    let try_value = match o.get("try").map(serde_json::Value::as_object) {
        None => None,
        Some(Some(t)) if t.len() == 1 => t.iter().next().map(|(k, v)| (k.clone(), v.clone())),
        Some(_) => return bad(),
    };
    #[cfg(unix)]
    {
        match dtech_aidlc_core::runner_loop::ai_test(
            &h.path,
            &ctx.home,
            &ctx.base_env,
            &kc(ctx),
            &ctx.tools,
            p,
            try_value,
            dtech_aidlc_core::audit::Via::Board,
        ) {
            Ok(res) => Response::json(
                serde_json::json!({"results": res.iter().map(|r| r.to_json()).collect::<Vec<_>>()}),
            ),
            Err(e) => Response::err_msg(409, "ai_test_blocked", &e),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (h, p, try_value);
        Response::err(501, "not_supported")
    }
}

/// `{profile?, kind?, base_url?, format?, auth?, key?}` → `{"models": [...]}`: the ids the
/// endpoint lists. A key given here is used once and never stored, logged or echoed.
fn post_ai_models(ctx: &Ctx, o: &Obj) -> Response {
    use dtech_aidlc_core::ai_models;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let known = ["profile", "kind", "base_url", "format", "auth", "key"];
    if o.keys().any(|k| !known.contains(&k.as_str())) || o.values().any(|v| !v.is_string()) {
        return bad();
    }
    let req = serde_json::Value::Object(o.clone());
    match ai_models::target(&h.path, &kc(ctx), &req).and_then(|t| ai_models::fetch(&t)) {
        Ok(ids) => Response::json(serde_json::json!({"models": ids})),
        Err((404, _)) => Response::err(404, "no_profile"),
        Err((status, msg)) => Response::err_msg(status, "models_failed", &msg),
    }
}

/// `{"profile"}` starts `claude setup-token` for an `oauth` profile; `{"code"}` sends the code
/// the Claude sign-in page shows. A new start stops a flow that still runs.
fn post_ai_login(ctx: &Ctx, o: &Obj) -> Response {
    use dtech_aidlc_core::claude_login;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let s = |k: &str| o.get(k).and_then(|v| v.as_str()).filter(|_| keys(o, &[k]));
    let r = match (s("profile"), s("code")) {
        (Some(p), None) => {
            claude_login::start(&h.path, &kc(ctx), &ctx.tools.claude, &machine_env(ctx), p)
        }
        (None, Some(c)) => claude_login::submit(c),
        _ => return bad(),
    };
    match r {
        Ok(v) => Response::json(v.to_json()),
        Err((status, msg)) => Response::err_msg(status, "login_failed", &msg),
    }
}

/// `{"tools": [..], "job": ..}`: the version of every listed tool (`gh` and `claude` as the
/// runner resolves them) and the install job.
fn get_tools(ctx: &Ctx) -> Response {
    use dtech_aidlc_core::toolbox::Bins;
    let tools: Vec<serde_json::Value> = ctx
        .toolbox
        .versions(&Bins::from_tools(&ctx.tools))
        .iter()
        .map(|t| t.to_json())
        .collect();
    Response::json(serde_json::json!({"tools": tools, "job": ctx.toolbox.job().to_json()}))
}

/// `{"action": "rust-stable"}` (that key only) → the running job. Only an action of the fixed
/// allowlist runs; nothing from the body reaches a command line.
fn post_tools_install(ctx: &Ctx, o: &Obj) -> Response {
    use dtech_aidlc_core::toolbox::Action;
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let action = o
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|_| keys(o, &["action"]))
        .and_then(Action::parse);
    let Some(action) = action else {
        return Response::field_err(400, "action");
    };
    match ctx.toolbox.start(&h.path, action) {
        Ok(job) => Response::json(job.to_json()),
        Err((status, code)) => Response::err(status, code),
    }
}

/// The Claude sign-in flow; a captured token is stored once, audited.
fn get_ai_login(ctx: &Ctx) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    Response::json(dtech_aidlc_core::claude_login::poll(&h.path, &kc(ctx)).to_json())
}

/// `ai::agents_view`.
fn get_agents(ctx: &Ctx) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    ai::agents_view(&h.path).map_or_else(
        |_| Response::err(503, "settings_unavailable"),
        Response::json,
    )
}

/// `{"agent", "model"}` sets (or with `default`, clears) an agent's model; `{"reload": agent}`
/// writes its effective model to the installed agent files again. Audited; returns the GET body.
fn put_agents(ctx: &Ctx, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let r = match (s("agent"), s("model"), s("reload")) {
        (Some(a), Some(m), None) if keys(o, &["agent", "model"]) => {
            config::set(&h.path, a, m, Via::Board)
        }
        (None, None, Some(a)) if keys(o, &["reload"]) => {
            config::model_for(&h.path, a).and_then(|(m, source)| {
                let m = if source == "default" {
                    "default".to_owned()
                } else {
                    m
                };
                config::set(&h.path, a, &m, Via::Board)
            })
        }
        _ => return bad(),
    };
    match r {
        Ok(_) => get_agents(ctx),
        Err(e) if e.starts_with("unknown agent") => Response::field_err(400, "agent"),
        Err(e) if e.starts_with("invalid model") => Response::field_err(400, "model"),
        Err(_) => Response::err(503, "settings_unavailable"),
    }
}

/// `github::machine_env` for this serve.
fn machine_env(ctx: &Ctx) -> Vec<(String, String)> {
    github::machine_env(&ctx.home, &ctx.base_env)
}

/// A core `(status, message)` error as the response it always was: each status has one code;
/// an empty message is a plain error.
fn core_err((status, message): (u16, String)) -> Response {
    let code = match status {
        400 => "bad_request",
        404 => "no_repo",
        409 => "no_token",
        502 => "gh_failed",
        _ => "settings_unavailable",
    };
    if message.is_empty() {
        Response::err(status, code)
    } else {
        Response::err_msg(status, code, &message)
    }
}

/// `{"name"}`: `repos::check`, then the list.
fn post_repos_check(ctx: &Ctx, _token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let Some(name) = o
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|_| keys(o, &["name"]))
    else {
        return bad();
    };
    match dtech_aidlc_core::repos::check(
        &h.path,
        &ctx.home,
        &ctx.base_env,
        &kc(ctx),
        &ctx.tools.gh,
        name,
        Via::Board,
    ) {
        Ok(_) => get_hub_settings(ctx, "/api/settings/repos"),
        Err(e) => core_err(e),
    }
}

/// `github::view`.
fn get_github(ctx: &Ctx, _token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    Response::json(github::view(
        &h.path,
        &ctx.home,
        &ctx.base_env,
        &kc(ctx),
        &ctx.tools.gh,
        util::now_ms(),
    ))
}

/// `{}` tests the saved token (and stores the result in `github.b`); `{"token"}` tests a pasted
/// one (nothing stored): `github::test`.
fn post_github_test(ctx: &Ctx, _token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let pasted = match o.get("token") {
        None if o.is_empty() => None,
        Some(serde_json::Value::String(t)) if keys(o, &["token"]) && keychain::valid_secret(t) => {
            Some(t.as_str())
        }
        Some(serde_json::Value::String(_)) if keys(o, &["token"]) => {
            return Response::field_err(400, "token")
        }
        _ => return bad(),
    };
    match github::test(
        &h.path,
        &ctx.home,
        &ctx.base_env,
        &kc(ctx),
        &ctx.tools.gh,
        pasted,
    ) {
        Ok(info) => {
            Response::json(serde_json::json!({"login": info.login, "expires_at": info.expires_at}))
        }
        Err(e) => core_err(e),
    }
}

/// Exactly `{"switch": "<login>"}` or `{"logout": "<login>"}` (one audit line, then the new
/// status), or a method B write.
fn put_github(ctx: &Ctx, token: &str, o: &Obj) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    let b_change = if keys(o, &["method"]) {
        Some(
            o["method"]
                .as_str()
                .map_or(Err((400, "method".to_owned())), |m| {
                    github::set_method(&h.path, m, Via::Board)
                }),
        )
    } else if keys(o, &["token"]) {
        Some(
            o["token"]
                .as_str()
                .map_or(Err((400, "token".to_owned())), |t| {
                    github::set_token(&h.path, &kc(ctx), t, Via::Board)
                }),
        )
    } else if keys(o, &["remove_token"]) && o["remove_token"] == true {
        Some(github::remove_token(&h.path, &kc(ctx), Via::Board))
    } else {
        None
    };
    if let Some(r) = b_change {
        return match r {
            Ok(_) => get_github(ctx, token),
            Err((400, f)) => Response::field_err(400, &f),
            Err((503, _)) => Response::err(503, "keychain_unavailable"),
            Err(_) => Response::err(503, "settings_unavailable"),
        };
    }
    let op = ["switch", "logout"].into_iter().find(|k| keys(o, &[k]));
    let Some((op, login)) = op.and_then(|k| o[k].as_str().map(|l| (k, l))) else {
        return bad();
    };
    // The machine accounts: always the method A env (reviewer note 1).
    let (gh, env) = (&ctx.tools.gh, machine_env(ctx));
    let done = if op == "switch" {
        github::switch_account(Some(&h.path), gh, &env, login, Via::Board)
    } else {
        github::logout_account(Some(&h.path), gh, &env, login, Via::Board)
    };
    match done {
        Ok(_) => get_github(ctx, token),
        Err(e) => core_err(e),
    }
}

// ---- Device-code Sign in for method A (P2c D7; the flow is `device_login` in core) ----

/// `device_login::start` with the machine env, detached; 409 while a flow runs or after a cancel.
fn post_login(ctx: &Ctx, _token: &str) -> Response {
    use dtech_aidlc_core::device_login::{self, StartError};
    if ctx.hub.is_none() {
        return Response::err(404, "not_found");
    }
    match device_login::start(&ctx.tools.gh, &machine_env(ctx), true) {
        Ok(v) => Response::json(v.to_json()),
        Err(StartError::Running { code, url }) => {
            let body = serde_json::json!({"error": "sign_in_running", "code": code, "url": url});
            Response::err_json(409, "sign_in_running", body)
        }
        Err(StartError::Cancelled) => Response::err(409, "sign_in_cancelled"),
        Err(StartError::Gh(e)) => Response::err_msg(502, "gh_failed", &e),
    }
}

/// `device_login::poll`: the flow state; a successful sign-in is audited once.
fn get_login(ctx: &Ctx, _token: &str) -> Response {
    let Some(h) = &ctx.hub else {
        return Response::err(404, "not_found");
    };
    Response::json(
        dtech_aidlc_core::device_login::poll(
            Some(&h.path),
            &ctx.tools.gh,
            &machine_env(ctx),
            Via::Board,
        )
        .to_json(),
    )
}

/// `device_login::cancel`.
fn delete_login() -> Response {
    Response::json(dtech_aidlc_core::device_login::cancel().to_json())
}

/// The work-in-progress actions of an intent: `answer` `{answers?, note?}`, `back`
/// `{from, to, reason}`, `close` `{reason}`,
/// `commit` and `pr` `{message?}`, `ship` `{reason, message?}`. A refusal carries its message.
fn post_intent_wip(ctx: &Ctx, h: &home::Root, id: &str, verb: &str, o: &Obj) -> Response {
    use dtech_aidlc_core::ship;
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let opt = |k: &str| match o.get(k) {
        None | Some(serde_json::Value::Null) => Some(None),
        Some(serde_json::Value::String(v)) => Some(Some(v.as_str())),
        Some(_) => None,
    };
    if verb == "answer" {
        let body = serde_json::Value::Object(o.clone());
        return runner::answer(&h.path, id, &body, util::now_ms())
            .map_or_else(refused, Response::json);
    }
    if verb == "back" {
        let (true, Some(from), Some(to), Some(reason)) = (
            shape(o, &["from", "to", "reason"], &[]),
            s("from"),
            s("to"),
            s("reason"),
        ) else {
            return bad();
        };
        return runner::go_back(&h.path, id, from, to, reason, util::now_ms())
            .map_or_else(refused, Response::json);
    }
    if verb == "close" {
        let (true, Some(reason)) = (shape(o, &["reason"], &[]), s("reason")) else {
            return bad();
        };
        // A failed read or write only makes `closed.unpushed` name more; it never stops a close.
        if let Ok(live) = detail_with_ci(ctx, h, id) {
            let _ = live.record_merged(h, id);
        }
        return ship::close(&h.path, id, reason).map_or_else(refused, Response::json);
    }
    let allowed: &[&str] = if verb == "ship" {
        &["reason", "message"]
    } else {
        &["message"]
    };
    let required: &[&str] = if verb == "ship" { &["reason"] } else { &[] };
    let (true, Some(message)) = (shape(o, required, allowed), opt("message")) else {
        return bad();
    };
    let env = match github::hub_env(&h.path, &ctx.home, &ctx.base_env, &kc(ctx)) {
        Ok(e) => e,
        Err(e) => return Response::err_msg(409, "github_unavailable", &e),
    };
    let r = match verb {
        "commit" => ship::commit_push(&h.path, id, message, &env),
        "pr" => ship::open_pr(&h.path, id, message, &ctx.tools.gh, &env),
        _ => match s("reason") {
            Some(reason) => ship::ship_close(&h.path, id, reason, message, &ctx.tools.gh, &env),
            None => return bad(),
        },
    };
    r.map_or_else(refused, Response::json)
}

/// Exactly `stage`, `decision`, a non-empty `revision`, and an optional `reason` (string or null).
/// The same `intent::gate` as `dtech-aidlc approve|reject`, with `via "board"`. Decision `back`
/// also needs `to` (an earlier stage) and a reason: `intent::gate_back`. Approving a deploy whose
/// CI fails or still runs, whose release decision is `not-ready`, or whose commits have no known PR, is an override: it needs a
/// reason, recorded with what it overrode.
fn post_gate(ctx: &Ctx, h: &home::Root, id: &str, o: &Obj) -> Response {
    let s = |k: &str| o.get(k).and_then(|v| v.as_str());
    let reason = match o.get("reason") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(r)) => Some(r.as_str()),
        Some(_) => return bad(),
    };
    if s("decision") == Some("back") {
        let (true, Some(stage), Some(revision), Some(to)) = (
            shape(o, &["stage", "decision", "revision", "to"], &["reason"]),
            s("stage"),
            s("revision").filter(|r| !r.is_empty()),
            s("to"),
        ) else {
            return bad();
        };
        return match dtech_aidlc_core::intent::gate_back(
            &h.path,
            "board",
            id,
            stage,
            revision,
            to,
            reason.unwrap_or(""),
        ) {
            Ok(v) => Response::json(v),
            Err(e) => Response::err_msg(e.status, e.code, &e.message),
        };
    }
    let (true, Some(stage), Some(decision), Some(revision)) = (
        shape(o, &["stage", "decision", "revision"], &["reason"]),
        s("stage"),
        s("decision"),
        s("revision").filter(|r| !r.is_empty()),
    ) else {
        return bad();
    };
    let mut overridden = None;
    if (stage, decision) == ("deploy", "approve") {
        let risks = match detail_with_ci(ctx, h, id) {
            Ok(live)
                if live.detail["stages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|s| s["stage"] == stage && s["status"] == "ready") =>
            {
                if let Err(e) = live.record_merged(h, id) {
                    return Response::err_msg(500, "intent_unavailable", &e);
                }
                dtech_aidlc_core::pr_status::deploy_risks(&live.detail)
            }
            // The gate says why it cannot be approved.
            _ => Vec::new(),
        };
        if !risks.is_empty() {
            let why = reason.map(str::trim).unwrap_or("");
            if why.is_empty() {
                return Response::err_msg(
                    409,
                    "override_reason_required",
                    &format!(
                        "approving this deploy overrides: {}; give a reason",
                        risks.join(", ")
                    ),
                );
            }
            overridden = Some(format!("Override ({}): {why}", risks.join(", ")));
        }
    }
    let reason = overridden.as_deref().or(reason);
    match dtech_aidlc_core::intent::gate(
        &h.path,
        "board",
        id,
        stage,
        decision,
        Some(revision),
        reason,
    ) {
        Ok(v) => Response::json(v),
        Err(e) => Response::err_msg(e.status, e.code, &e.message),
    }
}

/// `{"remove": "<name>"}` drops a missing root and returns the registry.
fn put_registry(ctx: &Ctx, o: &Obj) -> Response {
    let Some(name) = o
        .get("remove")
        .and_then(|v| v.as_str())
        .filter(|_| keys(o, &["remove"]))
    else {
        return bad();
    };
    match home::remove_missing(&ctx.home, name, Via::Board) {
        Ok(roots) => registry_json(&roots),
        Err((status, code)) => Response::err(status, code),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The `allowed()` match before P3b, kept here to prove `METHODS` answers the same (AC28).
    fn old_allowed(path: &str) -> &'static str {
        match segments(path)[..] {
            ["api", "settings", "access" | "registry" | "general" | "repos" | "workflow" | "github" | "ai"] => {
                "GET, PUT"
            }
            ["api", "settings", "ai" | "github", "test"] | ["api", "settings", "ai", "models"] => {
                "POST"
            }
            ["api", "tasks"] => "GET, POST",
            // Deleting moved to its own route, with a confirmed plan.
            ["api", "tasks", _] => "GET, PUT",
            ["api", "tasks", _, "delete"] => "POST",
            ["api", "settings", "agents"] => "GET, PUT",
            ["api", "settings", "github" | "ai", "login"] => "GET, POST, DELETE",
            // `suggest-title` was added with the title suggestion.
            ["api", "tasks", _, "intents" | "done" | "suggest-title"]
            | ["api", "intents", _, "gate" | "retry" | "run" | "pause" | "resume"]
            | ["api", "intents", _, "answer" | "back" | "close" | "commit" | "pr" | "ship"]
            | ["api", "intents", _, "followup" | "ci"]
            // Added with the removal of finished intents.
            | ["api", "intents", _, "remove"]
            // Added with the session panel.
            | ["api", "intents", _, "compact"]
            | ["api", "settings", "repos", "check"] => "POST",
            ["api", "intents", _, "model"] => "PUT",
            // PUT was added with the editor of stage files.
            ["api", "intents", _, "artifacts", _] => "GET, PUT",
            // Added with the Assistant.
            ["api", "assistant", "messages" | "stop"]
            | ["api", "assistant", "actions", _]
            | ["api", "assistant", "memory", "clear"]
            | ["api", "assistant", "chats" | "memory", _, "delete"]
            // Added with the images of messages and tasks.
            | ["api", "images", "chat" | "task"] => "POST",
            // Added with Terminal view.
            ["api", "assistant", "terminal"] => "GET, PUT",
            ["api", "assistant", "terminal", "open" | "close" | "input" | "claude"] => "POST",
            ["api", "assistant", "memory"] => "GET, POST",
            ["api", "assistant", "memory", _] => "PUT",
            ["api", "extensions", "hub" | "repo", _, _] => "PUT",
            // Added with Settings → Admin → Tools.
            ["api", "settings", "tools", "install"] => "POST",
            _ => "GET",
        }
    }

    /// P3b AC28: every path the old arms matched (and near misses) answers the same.
    #[test]
    fn methods_table_matches_old_answers() {
        let mut paths: Vec<String> = METHODS.iter().map(|(p, _)| p.replace('*', "x-1")).collect();
        paths.extend(
            METHODS
                .iter()
                .map(|(p, _)| format!("{}/extra", p.replace('*', "y"))),
        );
        for p in [
            "/",
            "/api",
            "/api/app",
            "/api/settings",
            "/api/settings/agents",
            "/api/settings/ai/x",
            "/api/tasks/t-0001",
            "/api/tasks/t-0001/other",
            "/api/intents/x",
            "/api/intents/x/artifacts/plan",
            "/api/extensions",
            "/api/extensions/agent/n",
            "/api/extensions/hub/a",
            "/api/extensions/other/a/b",
            "/board",
            "/monitor",
            "/api/settings/github/login/x",
            "/api/settings/repos/other",
        ] {
            paths.push(p.into());
        }
        for p in &paths {
            assert_eq!(allowed(p).unwrap_or("GET"), old_allowed(p), "{p}");
        }
    }

    #[test]
    fn allowed_on_an_unknown_api_path_is_none() {
        for unknown in [
            "/api",
            "/api/",
            "/api/made-up",
            "/api/settings/other",
            "/api/extensions/hub/template/../config",
            "/api/tasks/t-0001/other",
        ] {
            assert_eq!(allowed(unknown), None, "{unknown}");
        }
        for known in ["/", "/board", "/api/app", "/api/events", "/api/resources"] {
            assert_eq!(allowed(known), Some("GET"), "{known}");
        }
    }

    /// A foreign page or a wrong host learns nothing more on an unknown path than on a known one.
    #[test]
    fn check_on_an_unknown_api_path_refuses_host_and_origin_first() {
        let request = |host: &str, origin: &str| Request {
            method: "POST".into(),
            path: "/api/made-up".into(),
            query: None,
            headers: vec![
                ("host".into(), host.into()),
                ("origin".into(), origin.into()),
            ],
            body: Vec::new(),
        };
        let (host, origin) = ("127.0.0.1:7420", "http://127.0.0.1:7420");
        let status = |r: Request| check(&r, 7420).unwrap_err().status;

        assert_eq!(status(request("localhost:7420", origin)), 421);
        assert_eq!(status(request(host, "https://invalid.example")), 403);
        assert_eq!(status(request(host, origin)), 404);
    }

    /// P3b AC22: every web write route has a CLI parity row.
    #[test]
    fn parity_no_missing_write_route() {
        assert_eq!(
            dtech_aidlc_core::parity::missing(METHODS, dtech_aidlc_core::parity::ROWS),
            Vec::<String>::new()
        );
    }
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    #[cfg(unix)]
    use std::time::Instant;

    /// A parent temp dir with `home/` and one registered dir per name, plus the created token.
    pub(crate) fn fixture(names: &[&str]) -> (Ctx, PathBuf, String) {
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
            assert_eq!(
                home::register(&home, &parent.join(n), false).unwrap().name,
                *n
            );
        }
        let token = home::token_or_create(&home).unwrap();
        // No test reaches the real keychain (P2c R0).
        let base_env = vec![(
            "DTECH_AIDLC_FAKE_KEYCHAIN".into(),
            parent.join("keychain").display().to_string(),
        )];
        #[cfg(unix)]
        let terminal = super::super::terminal_service::Service::new(&home);
        (
            Ctx {
                home,
                port: 12345,
                hub: None,
                tools: test_tools(&parent),
                base_env,
                toolbox: Arc::new(Toolbox::new(Arc::new(RecordingRunner::default()))),
                #[cfg(unix)]
                replies: Arc::default(),
                #[cfg(unix)]
                terminal,
                uploads: Arc::new(tokio::sync::Semaphore::new(UPLOADS)),
            },
            parent,
            token,
        )
    }

    /// Tools that can never reach a real binary: missing paths inside the test temp dir.
    fn test_tools(dir: &std::path::Path) -> Tools {
        Tools {
            claude: dir.join("missing-claude"),
            gh: dir.join("missing-gh"),
            github_url: format!(
                "{}/remotes/",
                dtech_aidlc_core::util::file_url(dir).trim_end_matches('/')
            ),
        }
    }

    /// The process port for the Tools routes: logs every command; with `ok`, every command
    /// exits 0 with a version line, else none is found. No test runs a real process.
    #[derive(Default)]
    pub(crate) struct RecordingRunner {
        ok: bool,
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl dtech_aidlc_core::toolbox::CommandRunner for RecordingRunner {
        fn run(
            &self,
            program: &std::path::Path,
            args: &[&str],
            _limit: Duration,
        ) -> dtech_aidlc_core::toolbox::CommandOutput {
            use dtech_aidlc_core::toolbox::CommandOutput;
            let line = format!("{} {}", program.display(), args.join(" "));
            self.calls.lock().unwrap().push(line);
            if self.ok {
                CommandOutput::Exited {
                    code: 0,
                    stdout: format!("{} 1.0.0\n", program.display()),
                    stderr: String::new(),
                }
            } else {
                CommandOutput::NotFound
            }
        }
    }

    /// `ctx` with a fresh toolbox over a recording runner, and that runner.
    fn with_runner(mut ctx: Ctx, ok: bool) -> (Ctx, Arc<RecordingRunner>) {
        let runner = Arc::new(RecordingRunner {
            ok,
            ..Default::default()
        });
        ctx.toolbox = Arc::new(Toolbox::new(runner.clone()));
        (ctx, runner)
    }

    /// What a test reads from a reply.
    #[derive(Debug)]
    pub(crate) struct Reply {
        pub(crate) status: u16,
        content_type: String,
        pub(crate) body: String,
        allow: Option<String>,
    }
    /// The test bodies name the reply `Response`, as when they called `route` directly.
    pub(crate) type Response = Reply;

    /// One request through the real router (guard, `/api` adapter, pages), as the strings say.
    pub(crate) fn request(
        ctx: &Ctx,
        method: &str,
        target: &str,
        host: &str,
        extra: &str,
        body: &[u8],
    ) -> Response {
        use tower::ServiceExt;
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(target)
            .header("host", host);
        for line in extra.split("\r\n").filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':').expect("header line");
            // `header` appends, so repeated headers stay repeated.
            req = req.header(name, value.trim_matches(|c| c == ' ' || c == '\t'));
        }
        let req = req
            .body(axum::body::Body::from(body.to_vec()))
            .expect("request");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let resp = super::super::server::router(Arc::new(ctx.clone()))
                .oneshot(req)
                .await
                .unwrap();
            let header = |n: &str| {
                resp.headers()
                    .get(n)
                    .map(|v| v.to_str().unwrap().to_owned())
            };
            let (content_type, allow) =
                (header("content-type").unwrap_or_default(), header("allow"));
            let status = resp.status().as_u16();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            Reply {
                status,
                content_type,
                body: String::from_utf8_lossy(&bytes).into_owned(),
                allow,
            }
        })
    }

    /// Starts `server::serve` for `ctx` on a free port in a background thread; the port.
    pub(crate) fn spawn_server(ctx: &Ctx) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let ctx = Arc::new(Ctx {
            port,
            ..ctx.clone()
        });
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(super::super::server::serve(
                listener,
                ctx,
                std::future::pending(),
            ))
        });
        port
    }

    pub(crate) const ORIGIN: &str = "Origin: http://127.0.0.1:12345\r\n";
    pub(crate) const CT: &str = "Content-Type: application/json\r\n";

    /// A well-formed settings PUT: bearer, Origin, Content-Type and Content-Length.
    pub(crate) fn put(ctx: &Ctx, path: &str, body: &str, token: &str) -> Response {
        let h = format!(
            "Authorization: Bearer {token}\r\n{ORIGIN}{CT}Content-Length: {}\r\n",
            body.len()
        );
        request(ctx, "PUT", path, "127.0.0.1:12345", &h, body.as_bytes())
    }

    fn allow(r: &Response) -> Option<&str> {
        r.allow.as_deref()
    }

    pub(crate) fn get(ctx: &Ctx, target: &str, token: &str) -> Response {
        request(
            ctx,
            "GET",
            target,
            "127.0.0.1:12345",
            &format!("Authorization: Bearer {token}\r\n"),
            b"",
        )
    }

    pub(crate) fn json(r: &Response) -> serde_json::Value {
        serde_json::from_str(&r.body).unwrap()
    }

    #[test]
    fn authenticated_session_queries_preserve_route_protections() {
        let (ctx, parent, token) = fixture(&["a"]);
        let root = parent.join("a");
        let here = home::dir().unwrap();
        for e in [
            serde_json::json!({"v": 1, "session_id": "A_Z-9", "input_tokens": 150}),
            serde_json::json!({"v": 1, "trace_id": "legacy"}),
        ] {
            dtech_aidlc_core::store::record_event(&here, &root, &e).unwrap();
        }
        let request = |method: &str, target: &str, host: &str, extra: &str| {
            request(&ctx, method, target, host, extra, b"")
        };
        let auth = &format!("Authorization: Bearer {token}\r\n");
        let response = request("GET", "/api/events?session=A_Z-9", "127.0.0.1:12345", auth);
        assert_eq!(response.status, 200);
        let body = json(&response);
        assert_eq!(body["events"].as_array().unwrap().len(), 1);
        assert_eq!(body["events"][0]["input_tokens"], 150);
        assert_eq!(body["events"][0]["repo"], "a");
        for (method, target, host, headers, status) in [
            ("GET", "/api/events?session=A", "127.0.0.1:12345", "", 401),
            (
                "GET",
                "/api/events?session=A",
                "127.0.0.1:12345",
                "Authorization: Bearer wrong\r\n",
                401,
            ),
            ("GET", "/api/events?session=A", "localhost:12345", auth, 421),
            (
                "GET",
                "/api/events?session=A",
                "127.0.0.1:12345",
                "Origin: https://invalid.example\r\n",
                403,
            ),
            (
                "POST",
                "/api/events?session=A",
                "127.0.0.1:12345",
                auth,
                405,
            ),
            ("GET", "/other?session=A", "127.0.0.1:12345", auth, 404),
            (
                "GET",
                "/api/events?session=../x",
                "127.0.0.1:12345",
                auth,
                400,
            ),
            (
                "GET",
                "/api/events?session=A&unknown=1",
                "127.0.0.1:12345",
                auth,
                400,
            ),
            ("GET", "/api/usage?x=1", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/usage?trace=../x", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/usage", "127.0.0.1:12345", "", 401),
            ("GET", "/api/usage", "localhost:12345", auth, 421),
            (
                "GET",
                "/api/usage",
                "127.0.0.1:12345",
                "Origin: https://invalid.example\r\n",
                403,
            ),
            ("POST", "/api/usage", "127.0.0.1:12345", auth, 405),
            ("GET", "/api/events?root=../x", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/events?root=nope", "127.0.0.1:12345", auth, 400),
            (
                "GET",
                "/api/events?root=a&root=a",
                "127.0.0.1:12345",
                auth,
                400,
            ),
            ("GET", "/api/events?root=", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/usage?root=../x", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/usage?root=", "127.0.0.1:12345", auth, 400),
            ("GET", "/api/events?root=a", "127.0.0.1:12345", auth, 200),
            ("GET", "/api/usage?root=a", "127.0.0.1:12345", auth, 200),
        ] {
            let r = request(method, target, host, headers);
            assert_eq!(r.status, status, "{method} {target}");
            if status == 405 {
                assert_eq!(allow(&r), Some("GET"), "{method} {target}");
            }
        }
        // Settings write surface (AC14). Body for rows that must be rejected before any write.
        let body = r#"{"port":7500}"#;
        let cl = &format!("Content-Length: {}\r\n", body.len());
        let bad_token = "Authorization: Bearer wrong\r\n";
        let h = |parts: &[&str]| parts.concat();
        let access = "/api/settings/access";
        for (method, target, host, headers, body, status, allowed) in [
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, CT, cl]),
                body,
                403,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, "Origin: http://evil.example\r\n", CT, cl]),
                body,
                403,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, ORIGIN, CT, cl]),
                body,
                403,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[ORIGIN, CT, cl]),
                body,
                401,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[bad_token, ORIGIN, CT, cl]),
                body,
                401,
                None,
            ),
            (
                "PUT",
                access,
                "localhost:12345",
                h(&[auth, ORIGIN, CT, cl]),
                body,
                421,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, "Content-Type: text/plain\r\n", cl]),
                body,
                415,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT]),
                body,
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Content-Length: 0\r\n"]),
                "",
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Content-Length: 524289\r\n"]),
                "",
                413,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, cl, cl]),
                body,
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Content-Length: 99\r\n"]),
                body,
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Transfer-Encoding: chunked\r\n"]),
                body,
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Content-Length: 5\r\n"]),
                "nope!",
                400,
                None,
            ),
            (
                "PUT",
                access,
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, "Content-Length: 2\r\n"]),
                "[]",
                400,
                None,
            ),
            (
                "POST",
                access,
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "DELETE",
                access,
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "PATCH",
                access,
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "POST",
                "/api/settings/registry",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "DELETE",
                "/api/settings/registry",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "PATCH",
                "/api/settings/registry",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                405,
                Some("GET, PUT"),
            ),
            (
                "PUT",
                "/api/events",
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, cl]),
                body,
                405,
                Some("GET"),
            ),
            (
                "PUT",
                "/api/usage",
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, cl]),
                body,
                405,
                Some("GET"),
            ),
            (
                "PUT",
                "/api/settings/other",
                "127.0.0.1:12345",
                h(&[auth, ORIGIN, CT, cl]),
                body,
                404,
                None,
            ),
            (
                "GET",
                "/api/settings/other",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                404,
                None,
            ),
            (
                "GET",
                "/api/settings/access?x=1",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                400,
                None,
            ),
            (
                "GET",
                "/api/settings/registry?x=1",
                "127.0.0.1:12345",
                h(&[auth]),
                "",
                400,
                None,
            ),
            (
                "GET",
                "/api/events",
                "127.0.0.1:12345",
                h(&[auth, "Content-Length: 5\r\n"]),
                "",
                400,
                None,
            ),
        ] {
            let r = self::request(&ctx, method, target, host, &headers, body.as_bytes());
            assert_eq!(r.status, status, "{method} {target} {headers:?}");
            assert_eq!(allow(&r), allowed, "{method} {target}");
        }
        assert_eq!(
            home::saved_port(&ctx.home),
            Ok(None),
            "a rejected PUT saved a port"
        );
        let ok = request("GET", "/api/usage", "127.0.0.1:12345", auth);
        assert_eq!(ok.status, 200);
        assert_eq!(json(&ok), serde_json::json!({"usage":[],"skipped":[]}));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn missing_root_is_listed_and_all_repos_still_ok() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        dtech_aidlc_core::store::record_event(
            &home::dir().unwrap(),
            &parent.join("a"),
            &serde_json::json!({"v":1,"ts":"t","event":"e"}),
        )
        .unwrap();
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let ev = get(&ctx, "/api/events", &token);
        assert_eq!(ev.status, 200);
        let v = json(&ev);
        assert_eq!(
            (
                v["events"].as_array().unwrap().len(),
                &v["events"][0]["repo"]
            ),
            (1, &serde_json::json!("a"))
        );
        assert_eq!(v["skipped"], serde_json::json!(["m"]));
        let us = get(&ctx, "/api/usage", &token);
        assert_eq!(us.status, 200);
        assert_eq!(json(&us)["skipped"], serde_json::json!(["m"]));
        let reg = get(&ctx, "/api/settings/registry", &token);
        assert_eq!(reg.status, 200);
        let roots = json(&reg)["roots"].clone();
        assert_eq!(
            (&roots[1]["name"], &roots[1]["status"]),
            (&serde_json::json!("m"), &serde_json::json!("missing"))
        );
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
        let root = parent.join("r");
        std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
        let before = listing(&root);
        for t in ["/api/events", "/api/usage", "/api/events?root=r"] {
            assert_eq!(get(&ctx, t, &token).status, 200, "{t}");
        }
        assert_eq!(listing(&root), before);
        assert!(!root.join(".dtech-aidlc/telemetry").exists());
        for p in listing(&parent)
            .iter()
            .filter(|p| !p.starts_with(&ctx.home))
        {
            let n = p.to_string_lossy();
            assert!(
                ![".db", ".db-wal", ".db-shm"].iter().any(|x| n.ends_with(x)),
                "{n}"
            );
        }
        for e in std::fs::read_dir(&ctx.home).unwrap() {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                n == "token" || n.starts_with(dtech_aidlc_core::db::FILE),
                "{n}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn rotate_invalidates_old_token_at_once() {
        let (ctx, parent, t1) = fixture(&["a"]);
        assert_eq!(get(&ctx, "/api/events", &t1).status, 200);
        let t2 = home::rotate_token(&ctx.home, dtech_aidlc_core::audit::Via::Cli).unwrap();
        assert_eq!(get(&ctx, "/api/events", &t1).status, 401);
        assert_eq!(get(&ctx, "/api/events", &t2).status, 200);
        // The same through the settings PUT (AC12).
        let r = put(
            &ctx,
            "/api/settings/access",
            &format!(r#"{{"rotate":true,"current":"{t2}"}}"#),
            &t2,
        );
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
        let db = dtech_aidlc_core::db::path(&ctx.home);
        for x in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{x}", db.display()));
        }
        std::fs::write(&db, "garbage").unwrap();
        assert_eq!(get(&ctx, "/api/events", &token).status, 503);
        std::fs::remove_file(&db).unwrap();
        let ok = get(&ctx, "/api/events", &token);
        assert_eq!(ok.status, 200);
        assert_eq!(json(&ok)["events"], serde_json::json!([]));
        std::fs::write(ctx.home.join("token"), "corrupt\n").unwrap();
        assert_eq!(get(&ctx, "/api/events", &token).status, 503);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn settings_put_writes_files() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let saved = || home::saved_port(&ctx.home).unwrap();
        let access = "/api/settings/access";
        let r = put(&ctx, access, r#"{"port":7500}"#, &token);
        assert_eq!(
            (r.status, json(&r)),
            (
                200,
                serde_json::json!({"port_saved": 7500, "restart_required": true})
            )
        );
        assert_eq!(saved(), Some(7500));
        let r = put(&ctx, access, r#"{"port":null}"#, &token);
        assert_eq!(
            (r.status, json(&r)),
            (
                200,
                serde_json::json!({"port_saved": null, "restart_required": true})
            )
        );
        assert_eq!(saved(), None);
        for bad in [
            r#"{"port":0}"#,
            r#"{"port":7500,"x":1}"#,
            r#"{"port":70000}"#,
            r#"{"port":"7500"}"#,
            r#"{"port":75.5}"#,
            r#"{}"#,
            r#"{"rotate":false,"current":"x"}"#,
            r#"{"rotate":true}"#,
            r#"{"rotate":true,"current":"x","y":1}"#,
        ] {
            assert_eq!(put(&ctx, access, bad, &token).status, 400, "{bad}");
        }
        assert_eq!(saved(), None);
        let r = put(&ctx, access, r#"{"rotate":true,"current":"wrong"}"#, &token);
        assert_eq!(
            (r.status, json(&r)),
            (403, serde_json::json!({"error": "confirm_failed"}))
        );
        assert_eq!(home::token(&ctx.home).unwrap(), token);
        let reg = "/api/settings/registry";
        assert_eq!(put(&ctx, reg, r#"{"remove":"a"}"#, &token).status, 409);
        assert_eq!(put(&ctx, reg, r#"{"remove":"nope"}"#, &token).status, 400);
        assert_eq!(
            put(&ctx, reg, r#"{"remove":"m","x":1}"#, &token).status,
            400
        );
        assert_eq!(put(&ctx, reg, r#"{"port":1}"#, &token).status, 400);
        let r = put(&ctx, reg, r#"{"remove":"m"}"#, &token);
        assert_eq!(r.status, 200);
        assert_eq!(json(&r)["roots"].as_array().unwrap().len(), 1);
        assert_eq!(json(&r)["roots"][0]["name"], "a");
        let roots = home::roots(&ctx.home).unwrap();
        assert_eq!(
            roots.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn settings_get_shapes() {
        let (ctx, parent, token) = fixture(&["a", "m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        let paths: Vec<_> = home::roots(&ctx.home)
            .unwrap()
            .into_iter()
            .map(|r| r.path.to_string_lossy().into_owned())
            .collect();
        let r = get(&ctx, "/api/settings/registry", &token);
        assert_eq!(r.status, 200);
        assert_eq!(
            json(&r),
            serde_json::json!({"roots": [
            {"name": "a", "path": paths[0], "status": "ok"},
            {"name": "m", "path": paths[1], "status": "missing"}]})
        );
        let r = get(&ctx, "/api/settings/access", &token);
        assert_eq!(r.status, 200);
        let v = json(&r);
        let masked = v["token_masked"].as_str().unwrap();
        assert!(
            masked.ends_with(&token[28..]) && !masked.contains(&token),
            "{masked}"
        );
        assert_eq!(
            (&v["port_saved"], &v["port_listening"], &v["port_default"]),
            (
                &serde_json::Value::Null,
                &serde_json::json!(12345),
                &serde_json::json!(7420)
            )
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn invalid_app_json_is_503() {
        let (ctx, parent, token) = fixture(&[]);
        std::fs::write(ctx.home.join("app.json"), "garbage").unwrap();
        assert_eq!(get(&ctx, "/api/settings/access", &token).status, 503);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The server reads a PUT body that arrives after the head, over a real socket.
    #[test]
    fn put_body_is_read_over_a_socket() {
        let (ctx, parent, token) = fixture(&[]);
        let port = spawn_server(&ctx);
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
    pub(crate) fn fixture_hub(names: &[&str]) -> (Ctx, PathBuf, String) {
        let (mut ctx, parent, token) = fixture(names);
        dtech_aidlc_core::hub::init(
            &ctx.home,
            &parent.join("payments-hub"),
            Some("Payments Hub"),
        )
        .unwrap();
        ctx.hub = home::roots(&ctx.home).unwrap().into_iter().find(|r| r.hub);
        (ctx, parent, token)
    }

    /// A POST with bearer, Origin, Content-Type and Content-Length.
    pub(crate) fn post(ctx: &Ctx, path: &str, body: &str, token: &str) -> Response {
        let h = format!(
            "Authorization: Bearer {token}\r\n{ORIGIN}{CT}Content-Length: {}\r\n",
            body.len()
        );
        request(ctx, "POST", path, "127.0.0.1:12345", &h, body.as_bytes())
    }

    const INSTALL: &str = "/api/settings/tools/install";

    /// AC-C5 (R10, R12): only the allowlisted action, as the only key, is accepted; nothing runs
    /// for a refused body.
    #[test]
    fn tools_install_rejects_unknown_action_and_extra_keys() {
        let (ctx, _, token) = fixture_hub(&[]);
        let (ctx, runner) = with_runner(ctx, true);
        for body in [
            r#"{"action":"gh"}"#,
            r#"{"action":"rust-stable","args":"x"}"#,
            r#"{"action":"rust-stable; rm -rf /"}"#,
            r#"{"action":1}"#,
            r#"{}"#,
        ] {
            let r = post(&ctx, INSTALL, body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": "action"})
                ),
                "{body}"
            );
        }
        assert!(runner.calls.lock().unwrap().is_empty());
        assert_eq!(ctx.toolbox.job(), dtech_aidlc_core::toolbox::Job::Idle);
    }

    /// AC-C6 (R12; signal 5): no token, a wrong token or a foreign Origin is refused before
    /// anything runs; the job stays idle.
    #[test]
    fn tools_install_needs_token_and_origin() {
        let (ctx, _, token) = fixture_hub(&[]);
        let (ctx, runner) = with_runner(ctx, true);
        let body = r#"{"action":"rust-stable"}"#;
        let send = |extra: String| {
            request(
                &ctx,
                "POST",
                INSTALL,
                "127.0.0.1:12345",
                &extra,
                body.as_bytes(),
            )
        };
        let len = format!("Content-Length: {}\r\n", body.len());
        let r = send(format!("{ORIGIN}{CT}{len}"));
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (401, "unauthorized".into())
        );
        let r = send(format!("Authorization: Bearer wrong\r\n{ORIGIN}{CT}{len}"));
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (401, "unauthorized".into())
        );
        let r = send(format!(
            "Authorization: Bearer {token}\r\nOrigin: http://evil.example\r\n{CT}{len}"
        ));
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (403, "origin_rejected".into())
        );
        let r = request(
            &ctx,
            "GET",
            "/api/settings/tools",
            "127.0.0.1:12345",
            "",
            b"",
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (401, "unauthorized".into())
        );
        assert!(runner.calls.lock().unwrap().is_empty());
        assert_eq!(ctx.toolbox.job(), dtech_aidlc_core::toolbox::Job::Idle);
    }

    /// AC-C9 (R12): the Tools routes are hub-only.
    #[test]
    fn tools_routes_are_404_in_mode1() {
        let (ctx, _, token) = fixture(&[]);
        let (ctx, runner) = with_runner(ctx, true);
        assert_eq!(get(&ctx, "/api/settings/tools", &token).status, 404);
        assert_eq!(
            post(&ctx, INSTALL, r#"{"action":"rust-stable"}"#, &token).status,
            404
        );
        assert!(runner.calls.lock().unwrap().is_empty());
    }

    /// R12: the six tools in order, `gh`/`claude` from the runner's paths, and the idle job.
    #[test]
    fn get_tools_lists_six_tools_and_job() {
        let (ctx, _, token) = fixture_hub(&[]);
        let r = get(&ctx, "/api/settings/tools", &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        let ids: Vec<&str> = v["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["gh", "claude", "node", "npm", "rustc", "cargo"]);
        assert_eq!(v["tools"][0]["path"], ctx.tools.gh.display().to_string());
        assert_eq!(
            v["tools"][1]["path"],
            ctx.tools.claude.display().to_string()
        );
        assert_eq!(v["tools"][0]["status"], "not_installed");
        assert_eq!(v["job"], serde_json::json!({"state": "idle"}));
    }

    /// The spec's 409 `not_managed`: without `rustup` the install is refused, nothing else runs.
    #[test]
    fn tools_install_without_rustup_is_409_not_managed() {
        let (ctx, _, token) = fixture_hub(&[]);
        let (ctx, runner) = with_runner(ctx, false);
        let r = post(&ctx, INSTALL, r#"{"action":"rust-stable"}"#, &token);
        assert_eq!(
            (r.status, json(&r)),
            (409, serde_json::json!({"error": "not_managed"}))
        );
        assert_eq!(*runner.calls.lock().unwrap(), ["rustup --version"]);
        assert_eq!(ctx.toolbox.job(), dtech_aidlc_core::toolbox::Job::Idle);
    }

    /// R11, R12: a valid install answers the running job; it then finishes and the GET shows it.
    #[test]
    fn tools_install_runs_the_fixed_steps_and_reports_the_job() {
        let (ctx, _, token) = fixture_hub(&[]);
        let (ctx, runner) = with_runner(ctx, true);
        let r = post(&ctx, INSTALL, r#"{"action":"rust-stable"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        assert_eq!(
            (&v["state"], &v["action"], &v["steps"]),
            (&"running".into(), &"rust-stable".into(), &2.into())
        );
        let t = std::time::Instant::now();
        while matches!(
            ctx.toolbox.job(),
            dtech_aidlc_core::toolbox::Job::Running { .. }
        ) {
            assert!(t.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            json(&get(&ctx, "/api/settings/tools", &token))["job"]["state"],
            "succeeded"
        );
        let calls = runner.calls.lock().unwrap().clone();
        assert!(
            calls.contains(&"rustup default stable".to_owned()),
            "{calls:?}"
        );
        assert!(calls
            .iter()
            .all(|c| !c.starts_with("sh ") && !c.starts_with("bash ")));
    }

    #[test]
    fn board_routes_hub_vs_mode1() {
        let (hub, parent, token) = fixture_hub(&[]);
        for (t, root) in [
            ("/board", "view-board"),
            ("/board/task/t-0001", "view-task"),
            ("/board/intent/x", "view-intent"),
        ] {
            let r = request(&hub, "GET", t, "127.0.0.1:12345", "", b"");
            assert_eq!(
                (r.status, r.content_type.as_str()),
                (200, "text/html; charset=utf-8"),
                "{t}"
            );
            assert!(r.body.contains(&format!("id=\"{root}\"")), "{t}");
        }
        for t in [
            "/board/task/BAD..",
            "/board/task/",
            "/board/intent/x/y",
            "/board?x=1",
            "/board/other/x",
        ] {
            assert_eq!(
                request(&hub, "GET", t, "127.0.0.1:12345", "", b"").status,
                404,
                "{t}"
            );
        }
        let js = request(&hub, "GET", "/chart.umd.min.js", "127.0.0.1:12345", "", b"");
        assert_eq!(
            (js.status, js.content_type.as_str()),
            (200, "text/javascript; charset=utf-8")
        );
        // The POST check order on a hub route: 403, 401, 415, 413, 400, then the (not yet built) handler.
        let gate = "/api/intents/x/gate";
        let b = r#"{"stage":"deploy"}"#;
        let cl = format!("Content-Length: {}\r\n", b.len());
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (headers, body, status) in [
            ([auth.as_str(), CT, &cl].concat(), b, 403),
            (
                [&auth, "Origin: http://evil.example\r\n", CT, &cl].concat(),
                b,
                403,
            ),
            ([ORIGIN, CT, &cl].concat(), b, 401),
            (
                [&auth, ORIGIN, "Content-Type: text/plain\r\n", &cl].concat(),
                b,
                415,
            ),
            (
                [&auth, ORIGIN, CT, "Content-Length: 524289\r\n"].concat(),
                "",
                413,
            ),
            (
                [&auth, ORIGIN, CT, "Content-Length: 5\r\n"].concat(),
                "nope!",
                400,
            ),
            ([&auth, ORIGIN, CT, &cl, &cl].concat(), b, 400),
        ] {
            assert_eq!(
                request(
                    &hub,
                    "POST",
                    gate,
                    "127.0.0.1:12345",
                    &headers,
                    body.as_bytes()
                )
                .status,
                status,
                "{headers:?}"
            );
        }
        assert_eq!(
            request(
                &hub,
                "POST",
                gate,
                "localhost:12345",
                &[&auth, ORIGIN, CT, &cl].concat(),
                b.as_bytes()
            )
            .status,
            421
        );
        for (m, p, allowed) in [
            ("GET", gate, "POST"),
            ("PUT", gate, "POST"),
            ("DELETE", "/api/tasks", "GET, POST"),
            ("POST", "/api/tasks/t-0001", "GET, PUT"),
            ("DELETE", "/api/tasks/t-0001", "GET, PUT"),
            ("POST", "/api/tasks/t-0001/deletion", "GET"),
            ("GET", "/api/tasks/t-0001/delete", "POST"),
            ("POST", "/api/settings/general", "GET, PUT"),
            ("GET", "/api/tasks/t-0001/done", "POST"),
            ("GET", "/api/intents/x/retry", "POST"),
            ("PUT", "/api/intents/x/run", "POST"),
            ("GET", "/api/settings/repos/check", "POST"),
            ("POST", "/api/settings/github", "GET, PUT"),
            ("POST", "/api/settings/ai", "GET, PUT"),
            ("GET", "/api/settings/ai/test", "POST"),
            ("POST", "/api/settings/agents", "GET, PUT"),
            ("GET", "/api/intents/x/pause", "POST"),
            ("GET", "/api/intents/x/compact", "POST"),
            ("PUT", "/api/intents/x/resume", "POST"),
            ("GET", "/api/settings/github/test", "POST"),
        ] {
            let r = get_or(&hub, m, p, &token);
            assert_eq!((r.status, allow(&r)), (405, Some(allowed)), "{m} {p}");
        }
        // Mode 1: the board pages and the hub API are 404, well-formed writes included.
        let (m1, parent1, t1) = fixture(&[]);
        for t in ["/board", "/board/task/t-0001", "/board/intent/x"] {
            assert_eq!(
                request(&m1, "GET", t, "127.0.0.1:12345", "", b"").status,
                404,
                "{t}"
            );
        }
        for t in [
            "/api/tasks",
            "/api/tasks/t-0001",
            "/api/intents/x",
            "/api/intents/x/artifacts/plan",
            "/api/settings/general",
            "/api/settings/repos",
            "/api/settings/workflow",
            "/api/settings/github",
            "/api/settings/ai",
            "/api/settings/agents",
        ] {
            assert_eq!(get(&m1, t, &t1).status, 404, "{t}");
        }
        assert_eq!(
            put(&m1, "/api/settings/ai", r#"{"active":"machine"}"#, &t1).status,
            404
        );
        assert_eq!(
            post(
                &m1,
                "/api/settings/ai/test",
                r#"{"profile":"machine"}"#,
                &t1
            )
            .status,
            404
        );
        assert_eq!(
            post(&m1, "/api/settings/github/test", "{}", &t1).status,
            404
        );
        for t in ["/api/intents/x/retry", "/api/intents/x/run"] {
            assert_eq!(post(&m1, t, "{}", &t1).status, 404, "{t}");
        }
        assert_eq!(
            post(&m1, "/api/settings/repos/check", r#"{"name":"a"}"#, &t1).status,
            404
        );
        assert_eq!(
            put(&m1, "/api/settings/github", r#"{"switch":"a"}"#, &t1).status,
            404
        );
        assert_eq!(
            post(
                &m1,
                gate,
                r#"{"stage":"deploy","decision":"approve","revision":"r"}"#,
                &t1
            )
            .status,
            404
        );
        assert_eq!(post(&m1, "/api/tasks", r#"{"title":"x"}"#, &t1).status, 404);
        assert_eq!(
            put(
                &m1,
                "/api/settings/general",
                r#"{"name":"x","description":""}"#,
                &t1
            )
            .status,
            404
        );
        let r = get(&m1, gate, &t1);
        assert_eq!((r.status, allow(&r)), (405, Some("POST")));
        let r = get(&m1, "/api/app", &t1);
        assert_eq!(
            (r.status, json(&r)),
            (200, serde_json::json!({"mode": "repo"}))
        );
        assert_eq!(
            request(&m1, "GET", "/chart.umd.min.js", "127.0.0.1:12345", "", b"").status,
            200
        );
        assert!(
            !sidebar(&request(&m1, "GET", "/monitor", "127.0.0.1:12345", "", b"").body)
                .contains("/board")
        );
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// A bodiless request with any method, bearer and Origin set.
    fn get_or(ctx: &Ctx, method: &str, target: &str, token: &str) -> Response {
        request(
            ctx,
            method,
            target,
            "127.0.0.1:12345",
            &format!("Authorization: Bearer {token}\r\n{ORIGIN}"),
            b"",
        )
    }

    #[test]
    fn api_app_root_is_registry_name() {
        let (ctx, parent, token) = fixture_hub(&["a"]);
        let r = get(&ctx, "/api/app", &token);
        assert_eq!(
            (r.status, json(&r)),
            (
                200,
                serde_json::json!({"mode": "hub",
            "hub": {"root": "payments-hub", "name": "Payments Hub", "description": ""}})
            )
        );
        assert_eq!(get(&ctx, "/api/app", "wrong").status, 401);
        assert_eq!(get(&ctx, "/api/app?x=1", &token).status, 400);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The server reads a POST body that arrives after the head, over a real socket.
    #[test]
    fn post_body_is_read_over_a_socket() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let port = spawn_server(&ctx);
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
        assert!(
            out.starts_with("HTTP/1.1 200 ") && out.contains("\"t-0001\""),
            "{out}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// An upload through the router; the body is raw.
    fn upload(ctx: &Ctx, path: &str, name: &str, bytes: &[u8], token: &str) -> Response {
        let h = format!(
            "Authorization: Bearer {token}\r\n{ORIGIN}Content-Type: text/plain\r\nX-Image-Name: {name}\r\nContent-Length: {}\r\n",
            bytes.len()
        );
        request(ctx, "POST", path, "127.0.0.1:12345", &h, bytes)
    }

    /// The smallest PNG `images::inspect` takes, with `extra` bytes of picture data.
    pub(crate) fn png(width: u32, height: u32, extra: usize) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
        header.extend([8, 2, 0, 0, 0]);
        for (kind, data) in [
            (b"IHDR", header),
            (b"IDAT", vec![0xfe; extra]),
            (b"IEND", vec![]),
        ] {
            out.extend((data.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(&data);
            out.extend([0; 4]);
        }
        out
    }

    /// AC8: the stored file equals the raw body, and only the hub's page can read it.
    #[test]
    fn upload_stores_the_raw_bytes() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let room = images::MAX_BYTES - png(1, 1, 0).len();
        for (path, extra) in [("/api/images/chat", 9), ("/api/images/task", room)] {
            let bytes = png(30, 20, extra);
            let r = upload(&ctx, path, "L%E1%BB%97i%20A.png", &bytes, &token);
            assert_eq!(r.status, 200, "{}", r.body);
            let got = json(&r);
            assert_eq!(got["name"], "Lỗi A.png");
            assert_eq!(
                (&got["type"], &got["width"], &got["height"], &got["bytes"]),
                (
                    &"image/png".into(),
                    &30.into(),
                    &20.into(),
                    &bytes.len().into()
                )
            );
            let id = got["id"].as_str().unwrap();
            let hub = &ctx.hub.as_ref().unwrap().path;
            assert_eq!(images::read(hub, id).unwrap().1, bytes);
            let route = format!("/api/images/{id}");
            let shown = get(&ctx, &route, &token);
            assert_eq!(
                (shown.status, shown.content_type.as_str()),
                (200, "image/png")
            );
            assert_eq!(get(&ctx, &route, "wrong").status, 401);
        }
        assert_eq!(get(&ctx, "/api/images/0123", &token).status, 404);
        assert_eq!(get(&ctx, "/api/images/chat", &token).status, 405);
        let mode1 = Ctx {
            hub: None,
            ..ctx.clone()
        };
        let refused = upload(&mode1, "/api/images/chat", "a", &png(1, 1, 1), &token);
        assert_eq!(refused.status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC7: each file is refused by name with its limit, and nothing is stored.
    #[test]
    fn upload_refuses_bad_images_and_keeps_nothing() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let whole = png(1, 1, 50);
        let room = images::MAX_BYTES - png(1, 1, 0).len();
        for (bytes, status, why) in [
            (b"<svg xmlns='x'/>".to_vec(), 400, "PNG, JPEG or WebP"),
            (b"GIF89a....".to_vec(), 400, "PNG, JPEG or WebP"),
            (b"<html></html>".to_vec(), 400, "PNG, JPEG or WebP"),
            (whole[..40].to_vec(), 400, "not a complete image"),
            (png(2_001, 1, 1), 400, "2,000 pixels"),
            (png(1, 1, room + 1), 413, "5 MiB"),
        ] {
            let r = upload(&ctx, "/api/images/chat", "bad.png", &bytes, &token);
            assert_eq!(r.status, status, "{}", r.body);
            let message = json(&r)["message"].as_str().unwrap().to_owned();
            assert!(message.contains(why), "{message}");
            // Over the limit the name is not known yet: the head alone is refused.
            assert!(
                status == 413 || message.starts_with("bad.png "),
                "{message}"
            );
        }
        let hub = dtech_aidlc_core::db::key(&ctx.hub.as_ref().unwrap().path);
        let folder = images_folder(&hub);
        let drafts = home::dir().unwrap().join("images").join(folder);
        let left = std::fs::read_dir(drafts.join("drafts"));
        assert_eq!(left.map_or(0, Iterator::count), 0);
        std::fs::remove_dir_all(parent).unwrap();
    }

    fn images_folder(hub: &str) -> String {
        util::fingerprint(hub.as_bytes()).replace(':', "-")
    }

    /// AC7: the page can say which image of a description was refused.
    #[test]
    fn task_with_an_unknown_image_names_it() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let body = r#"{"title":"T","description":"![shot](hub-image:0123)"}"#;
        let r = post(&ctx, "/api/tasks", body, &token);
        assert_eq!((r.status, &json(&r)["field"]), (400, &"description".into()));
        let message = json(&r)["message"].as_str().unwrap().to_owned();
        assert!(message.contains("The image shot"), "{message}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC8: the larger limit is on the two upload routes only.
    #[test]
    fn other_routes_keep_512_kib() {
        let head = |n: usize| vec![("content-length".to_owned(), n.to_string())];
        for (path, _) in METHODS {
            let path = path.replace('*', "x");
            let max = if path.starts_with("/api/images/") {
                images::MAX_BYTES
            } else {
                MAX_BODY
            };
            assert_eq!(body_len("POST", &path, &head(max)), Some(max), "{path}");
            assert_eq!(body_len("POST", &path, &head(max + 1)), None, "{path}");
        }
        let (ctx, parent, token) = fixture_hub(&[]);
        let over = "x".repeat(MAX_BODY + 1);
        let r = post(&ctx, "/api/assistant/messages", &over, &token);
        assert_eq!(r.status, 413);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn get_with_body_still_400() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for t in ["/api/app", "/board", "/api/tasks"] {
            assert_eq!(
                request(
                    &ctx,
                    "GET",
                    t,
                    "127.0.0.1:12345",
                    &format!("{auth}Content-Length: 5\r\n"),
                    b""
                )
                .status,
                400,
                "{t}"
            );
        }
        assert_eq!(
            request(
                &ctx,
                "GET",
                "/api/app",
                "127.0.0.1:12345",
                &format!("{auth}Content-Length: 0\r\n"),
                b""
            )
            .status,
            200
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn registry_rows_kind() {
        let (ctx, parent, token) = fixture_hub(&["a"]);
        let rows = json(&get(&ctx, "/api/settings/registry", &token))["roots"].clone();
        let a = rows[0].as_object().unwrap();
        assert_eq!(a.keys().collect::<Vec<_>>(), ["name", "path", "status"]);
        let h = &rows[1];
        assert_eq!(
            (&h["name"], &h["kind"], &h["hub_name"], &h["description"]),
            (
                &serde_json::json!("payments-hub"),
                &serde_json::json!("hub"),
                &serde_json::json!("Payments Hub"),
                &serde_json::json!("")
            )
        );
        // An unreadable hub config leaves out the two config fields.
        std::fs::write(
            parent.join("payments-hub/.dtech-aidlc/config.json"),
            "garbage",
        )
        .unwrap();
        let h = json(&get(&ctx, "/api/settings/registry", &token))["roots"][1].clone();
        assert_eq!(
            h,
            serde_json::json!({"name": "payments-hub", "path": h["path"], "status": "ok", "kind": "hub"})
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn hub_folder_missing_is_503() {
        let (ctx, parent, token) = fixture_hub(&[]);
        std::fs::remove_dir_all(parent.join("payments-hub")).unwrap();
        for t in ["/api/tasks", "/api/intents/x", "/api/settings/general"] {
            let r = get(&ctx, t, &token);
            assert_eq!(
                (r.status, json(&r)),
                (503, serde_json::json!({"error": "hub_unavailable"})),
                "{t}"
            );
        }
        assert_eq!(get(&ctx, "/api/tasks", "wrong").status, 401);
        let app = get(&ctx, "/api/app", &token);
        assert_eq!(
            (app.status, &json(&app)["hub"]["name"]),
            (200, &serde_json::json!("payments-hub"))
        );
        assert_eq!(get(&ctx, "/api/events", &token).status, 200);
        assert_eq!(
            request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").status,
            200
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Every `log` line of `scope`, oldest first.
    pub(crate) fn audit_of(
        scope: dtech_aidlc_core::audit::Scope,
        log: &str,
    ) -> Vec<serde_json::Value> {
        let mut v = dtech_aidlc_core::audit::tail(scope, log, 10_000);
        v.reverse();
        v
    }

    /// The same lines as text, one per line.
    pub(crate) fn audit_text(scope: dtech_aidlc_core::audit::Scope, log: &str) -> String {
        audit_of(scope, log)
            .iter()
            .map(|l| format!("{l}\n"))
            .collect()
    }

    fn audit_lines(ctx: &Ctx) -> Vec<serde_json::Value> {
        let hub = &ctx.hub.as_ref().unwrap().path;
        audit_of(dtech_aidlc_core::audit::Scope::Hub(hub), "settings")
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
            (
                Box::new(|v: &mut serde_json::Value| v["gates"]["build"] = "auto".into())
                    as Box<dyn Fn(&mut serde_json::Value)>,
                "gates.build",
            ),
            (Box::new(|v| v["max_parallel"] = 0.into()), "max_parallel"),
            (
                Box::new(|v| v["stage_timeout"] = "30".into()),
                "stage_timeout",
            ),
            (
                Box::new(|v| {
                    v["gates"].as_object_mut().unwrap().remove("test");
                }),
                "gates",
            ),
        ] {
            let r = put(&ctx, wf, &workflow_body(&ctx, &token, f), &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": field})
                ),
                "{field}"
            );
        }
        assert_eq!(
            put(&ctx, wf, r#"{"gates":{},"max_parallel":1}"#, &token).status,
            400
        );
        assert_eq!(cfg(), before);
        assert!(audit_lines(&ctx).is_empty());
        let r = put(
            &ctx,
            wf,
            &workflow_body(&ctx, &token, |v| v["max_parallel"] = 4.into()),
            &token,
        );
        assert_eq!(
            (r.status, &json(&r)["max_parallel"]),
            (200, &serde_json::json!(4))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC6: the three-key form leaves the threshold, the four-key form sets it, and a wrong one is
    /// refused with the range.
    #[test]
    fn workflow_put_auto_compact() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let wf = "/api/settings/workflow";
        let set = |value: serde_json::Value| {
            let body = workflow_body(&ctx, &token, |v| v["auto_compact"] = value.clone());
            put(&ctx, wf, &body, &token)
        };
        assert_eq!(json(&get(&ctx, wf, &token))["auto_compact"], "auto");
        let r = set(150_000.into());
        assert_eq!(
            (r.status, &json(&r)["auto_compact"]),
            (200, &150_000.into())
        );
        let three = workflow_body(&ctx, &token, |v| {
            v.as_object_mut().unwrap().remove("auto_compact");
        });
        let r = put(&ctx, wf, &three, &token);
        assert_eq!(
            (r.status, &json(&r)["auto_compact"]),
            (200, &150_000.into())
        );
        for wrong in [
            serde_json::json!(99_999),
            1_000_001.into(),
            1.5.into(),
            "much".into(),
        ] {
            let r = set(wrong.clone());
            assert_eq!(r.status, 400, "{wrong}");
            let message = json(&r)["message"].as_str().unwrap().to_owned();
            assert!(message.contains("100000 to 1000000"), "{message}");
        }
        let extra = workflow_body(&ctx, &token, |v| v["other"] = 1.into());
        assert_eq!(put(&ctx, wf, &extra, &token).status, 400);
        assert_eq!(json(&get(&ctx, wf, &token))["auto_compact"], 150_000);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn general_put_and_api_app() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let g = "/api/settings/general";
        assert_eq!(
            json(&get(&ctx, g, &token)),
            serde_json::json!({"name": "Payments Hub", "description": ""})
        );
        let r = put(&ctx, g, r#"{"name":"Pay Hub","description":"d"}"#, &token);
        assert_eq!(
            (r.status, json(&r)),
            (
                200,
                serde_json::json!({"name": "Pay Hub", "description": "d"})
            )
        );
        assert_eq!(
            json(&get(&ctx, "/api/app", &token))["hub"]["name"],
            "Pay Hub"
        );
        let row = json(&get(&ctx, "/api/settings/registry", &token))["roots"][0].clone();
        assert_eq!(
            (&row["kind"], &row["hub_name"], &row["description"]),
            (
                &serde_json::json!("hub"),
                &serde_json::json!("Pay Hub"),
                &serde_json::json!("d")
            )
        );
        let long = "x".repeat(81);
        for body in [
            r#"{"name":"","description":"d"}"#.to_owned(),
            format!(r#"{{"name":"{long}","description":"d"}}"#),
            r#"{"name":1,"description":"d"}"#.to_owned(),
        ] {
            let r = put(&ctx, g, &body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": "name"})
                ),
                "{body}"
            );
        }
        assert_eq!(put(&ctx, g, r#"{"name":"x"}"#, &token).status, 400);
        assert_eq!(
            put(&ctx, g, r#"{"name":"x","description":"d","y":1}"#, &token).status,
            400
        );
        assert_eq!(
            json(&get(&ctx, "/api/app", &token))["hub"]["name"],
            "Pay Hub"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn hub_settings_404_in_mode1() {
        let (ctx, parent, token) = fixture(&["a"]);
        for g in ["general", "repos", "workflow"] {
            let p = format!("/api/settings/{g}");
            assert_eq!(get(&ctx, &p, &token).status, 404, "{p}");
            assert_eq!(
                put(&ctx, &p, r#"{"delete":"a"}"#, &token).status,
                404,
                "{p}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn audit_three_lines_then_rotate() {
        let (ctx, parent, token) = fixture_hub(&["m"]);
        std::fs::remove_dir_all(parent.join("m")).unwrap();
        assert_eq!(
            put(
                &ctx,
                "/api/settings/general",
                r#"{"name":"Pay Hub","description":""}"#,
                &token
            )
            .status,
            200
        );
        let add = r#"{"add":{"name":"payments-api","github":"acme/pay","description":"API"}}"#;
        assert_eq!(put(&ctx, "/api/settings/repos", add, &token).status, 200);
        let body = workflow_body(&ctx, &token, |v| v["gates"]["deploy"] = "delegated".into());
        assert_eq!(
            put(&ctx, "/api/settings/workflow", &body, &token).status,
            200
        );
        // Writes that change nothing append nothing.
        assert_eq!(
            put(&ctx, "/api/settings/workflow", &body, &token).status,
            200
        );
        assert_eq!(
            put(
                &ctx,
                "/api/settings/general",
                r#"{"name":"Pay Hub","description":""}"#,
                &token
            )
            .status,
            200
        );
        let lines = audit_lines(&ctx);
        assert_eq!(
            lines
                .iter()
                .map(|l| l["key"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["name", "payments-api", "gates.deploy"]
        );
        for l in &lines {
            let mut k: Vec<_> = l.as_object().unwrap().keys().map(String::as_str).collect();
            k.sort();
            assert_eq!(k, ["actor", "at", "group", "key", "new", "old", "via"]);
            assert_eq!(
                (&l["actor"], &l["via"]),
                (&serde_json::json!("local"), &serde_json::json!("board"))
            );
        }
        assert_eq!(
            (&lines[0]["group"], &lines[0]["old"], &lines[0]["new"]),
            (
                &serde_json::json!("general"),
                &serde_json::json!("Payments Hub"),
                &serde_json::json!("Pay Hub")
            )
        );
        assert_eq!(
            (
                &lines[1]["group"],
                &lines[1]["old"],
                &lines[1]["new"]["github"]
            ),
            (
                &serde_json::json!("repos"),
                &serde_json::Value::Null,
                &serde_json::json!("acme/pay")
            )
        );
        assert_eq!(
            (&lines[2]["group"], &lines[2]["old"], &lines[2]["new"]),
            (
                &serde_json::json!("workflow"),
                &serde_json::json!("human"),
                &serde_json::json!("delegated")
            )
        );
        // Port, registry and token writes are machine-level: audited in the home file only (P3b R6).
        assert_eq!(
            put(&ctx, "/api/settings/access", r#"{"port":7500}"#, &token).status,
            200
        );
        assert_eq!(
            put(&ctx, "/api/settings/registry", r#"{"remove":"m"}"#, &token).status,
            200
        );
        let r = put(
            &ctx,
            "/api/settings/access",
            &format!(r#"{{"rotate":true,"current":"{token}"}}"#),
            &token,
        );
        let new = json(&r)["token"].as_str().unwrap().to_owned();
        assert_eq!(audit_lines(&ctx).len(), 3);
        let machine = audit_of(
            dtech_aidlc_core::audit::Scope::Machine(&ctx.home),
            "settings",
        );
        let rows: Vec<(&str, &str)> = machine
            .iter()
            .map(|l| (l["group"].as_str().unwrap(), l["key"].as_str().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [("access", "port"), ("registry", "m"), ("access", "token")]
        );
        assert_eq!(
            (&machine[2]["old"], &machine[2]["new"], &machine[2]["via"]),
            (
                &serde_json::Value::Null,
                &serde_json::json!("token rotated"),
                &serde_json::json!("board")
            )
        );
        let home_text = audit_text(
            dtech_aidlc_core::audit::Scope::Machine(&ctx.home),
            "settings",
        );
        assert!(!home_text.contains(&token) && !home_text.contains(&new));
        let hub = parent.join("payments-hub");
        let text = audit_text(dtech_aidlc_core::audit::Scope::Hub(&hub), "settings");
        assert!(!text.contains(&token) && !text.contains(&new));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_rows_not_checked() {
        let (ctx, parent, token) = fixture_hub(&[]);
        assert_eq!(
            json(&get(&ctx, "/api/settings/repos", &token)),
            serde_json::json!({"repos": []})
        );
        for (n, g) in [("a", "acme/a"), ("b", "acme/b")] {
            let body = format!(r#"{{"add":{{"name":"{n}","github":"{g}","description":"d"}}}}"#);
            assert_eq!(put(&ctx, "/api/settings/repos", &body, &token).status, 200);
        }
        let rows = json(&get(&ctx, "/api/settings/repos", &token))["repos"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert!(rows
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["access"] == "not-checked"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_put_with_access_is_400() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let r = "/api/settings/repos";
        let file = hub_path(&ctx).join(".dtech-aidlc/repos.json");
        assert_eq!(
            put(
                &ctx,
                r,
                r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#,
                &token
            )
            .status,
            200
        );
        let before = std::fs::read(&file).unwrap();
        for body in [
            r#"{"add":{"name":"b","github":"acme/b","description":"d","access":"push"}}"#,
            r#"{"edit":{"name":"a","repo":{"name":"a","github":"acme/a","description":"d","access":"push"}}}"#,
        ] {
            let resp = put(&ctx, r, body, &token);
            assert_eq!(
                (resp.status, json(&resp)["error"].clone()),
                (400, serde_json::json!("bad_request")),
                "{body}"
            );
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(
            json(&get(&ctx, r, &token))["repos"][0]["access"],
            "not-checked"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn repos_put_shapes() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let r = "/api/settings/repos";
        let names = |resp: &Response| {
            json(resp)["repos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let a = put(
            &ctx,
            r,
            r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#,
            &token,
        );
        assert_eq!((a.status, names(&a)), (200, vec!["a".to_owned()]));
        let e = put(
            &ctx,
            r,
            r#"{"edit":{"name":"a","repo":{"name":"a2","github":"https://github.com/acme/a.git","description":"d2"}}}"#,
            &token,
        );
        assert_eq!((e.status, names(&e)), (200, vec!["a2".to_owned()]));
        assert_eq!(json(&e)["repos"][0]["github"], "acme/a");
        for (body, status, field) in [
            (
                r#"{"edit":{"name":"nope","repo":{"name":"x","github":"acme/x","description":"d"}}}"#,
                404,
                None,
            ),
            (r#"{"delete":"nope"}"#, 404, None),
            (
                r#"{"add":{"name":"b","github":"acme","description":"d"}}"#,
                400,
                Some("github"),
            ),
            (
                r#"{"add":{"name":"b","github":"ACME/A","description":"d"}}"#,
                400,
                Some("github"),
            ),
            (
                r#"{"add":{"name":"b","github":"acme/b","description":""}}"#,
                400,
                Some("description"),
            ),
            (
                r#"{"add":{"name":"b","github":"acme/b","description":"d","x":1}}"#,
                400,
                None,
            ),
            (
                r#"{"add":{"name":"b","github":"acme/b","description":"d"},"delete":"a2"}"#,
                400,
                None,
            ),
            (r#"{"edit":{"name":"a2"}}"#, 400, None),
            (r#"{"delete":1}"#, 400, None),
            (r#"{}"#, 400, None),
        ] {
            let resp = put(&ctx, r, body, &token);
            assert_eq!(resp.status, status, "{body}");
            if let Some(f) = field {
                assert_eq!(
                    json(&resp),
                    serde_json::json!({"error": "invalid_field", "field": f}),
                    "{body}"
                );
            }
        }
        let d = put(&ctx, r, r#"{"delete":"a2"}"#, &token);
        assert_eq!((d.status, names(&d)), (200, Vec::<String>::new()));
        let keys: Vec<_> = audit_lines(&ctx)
            .iter()
            .map(|l| l["key"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(keys, ["a", "a2", "a2"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    use dtech_aidlc_core::{intent, ship, stages};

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
        if stage == "design" && (hub_mode || intent::state(hub, id).unwrap().get("repos").is_some())
        {
            text += "\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n";
            // The one repo a Design report needs when the hub has none (P2c R7).
            if dtech_aidlc_core::repos::load_hub(hub).unwrap().is_empty() {
                dtech_aidlc_core::repos::add_hub(
                    hub,
                    &serde_json::json!({"name": "app", "github": "acme/app", "description": "App"}),
                    dtech_aidlc_core::audit::Via::Cli,
                )
                .unwrap();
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
        let id = intent::start(&hub, "cli", title, None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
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

    /// A deploy whose `review.md` says `not-ready`, reported; returns `(id, revision)`.
    fn not_ready_deploy(ctx: &Ctx, title: &str) -> (String, String) {
        let hub = hub_path(ctx);
        let id = intent_at(ctx, title, "deploy");
        let p = intent::intent_dir(&hub, &id).join("review.md");
        let text = std::fs::read_to_string(&p).unwrap().replace(
            "Content for Release decision.",
            "not-ready — the DB tests never ran.",
        );
        std::fs::write(&p, text).unwrap();
        let rev = intent::report(&hub, "cli", Some(&id), "deploy").unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        (id, rev)
    }

    /// Approving a `not-ready` deploy is an override: refused without a reason, recorded with one.
    #[test]
    fn gate_deploy_override_needs_reason() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let (id, rev) = not_ready_deploy(&ctx, "override");
        let gate = format!("/api/intents/{id}/gate");
        assert_eq!(
            json(&get(&ctx, &format!("/api/intents/{id}"), &token))["release_decision"],
            "not-ready"
        );
        let before = st_bytes(&ctx, &id);
        let r = post(
            &ctx,
            &gate,
            &gate_body("deploy", "approve", &rev, None),
            &token,
        );
        assert_eq!(r.status, 409);
        assert_eq!(json(&r)["error"], "override_reason_required");
        assert!(json(&r)["message"]
            .as_str()
            .unwrap()
            .contains("release decision not-ready"));
        assert_eq!(st_bytes(&ctx, &id), before, "a refusal changes nothing");
        let r = post(
            &ctx,
            &gate,
            &gate_body("deploy", "approve", &rev, Some("known gap, tracked")),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let v = st(&ctx, &id);
        assert_eq!(v["stages"]["deploy"]["status"], "approved");
        assert_eq!(
            v["history"].as_array().unwrap().last().unwrap()["reason"],
            "Override (commits not pushed, pull request status unknown, release decision not-ready): known gap, tracked"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The report of a stage as the editor opens it.
    fn opened(ctx: &Ctx, token: &str, path: &str) -> serde_json::Value {
        json(&get(ctx, path, token))
    }

    fn edit_body(text: &str, from: &serde_json::Value) -> String {
        serde_json::json!({"text": text, "opened": from["opened"], "resets": from["edit"]["resets"]})
            .to_string()
    }

    /// AC31, and the save that goes through.
    #[test]
    fn put_artifact_names_each_missing_part() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let templates = hub.join(".dtech-aidlc/templates");
        std::fs::create_dir_all(&templates).unwrap();
        std::fs::write(templates.join("design.md"), "## Our rules\nWhat applies.\n").unwrap();
        let id = intent::start(&hub, "cli", "edit", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        pass(&hub, &id, "plan");
        write_art(&hub, &id, "design");
        let file = intent::intent_dir(&hub, &id).join("spec.md");
        let whole = std::fs::read_to_string(&file).unwrap() + "\n## Our rules\nNone.\n";
        std::fs::write(&file, &whole).unwrap();
        intent::report(&hub, "cli", Some(&id), "design").unwrap();
        let path = format!("/api/intents/{id}/artifacts/design");
        let from = opened(&ctx, &token, &path);
        assert_eq!(from["edit"]["allowed"], true, "{from}");
        let before = st_bytes(&ctx, &id);
        for (gone, named) in [
            ("## Requirements\n", "## Requirements"),
            ("## Our rules\n", "## Our rules"),
            ("## Affected repos\n", "## Affected repos"),
            ("| app | test | 1 |", "Affected repos"),
        ] {
            let text = whole.replace(gone, "");
            assert_ne!(text, whole, "{gone}");
            let r = put(&ctx, &path, &edit_body(&text, &from), &token);
            let v = json(&r);
            assert_eq!((r.status, &v["error"]), (400, &"incomplete".into()), "{v}");
            assert!(v["message"].as_str().unwrap().contains(named), "{v}");
        }
        for bad in [
            serde_json::json!({"text": whole, "opened": from["opened"]}),
            serde_json::json!({"text": 1, "opened": from["opened"], "resets": []}),
            serde_json::json!({"text": whole, "opened": from["opened"], "resets": "plan"}),
            serde_json::json!({"text": whole, "opened": from["opened"], "resets": [], "x": 1}),
        ] {
            let r = put(&ctx, &path, &bad.to_string(), &token);
            assert_eq!(r.status, 400, "{bad}");
        }
        assert_eq!(st_bytes(&ctx, &id), before);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), whole);

        let text = whole.replace("None.", "One rule.");
        let r = put(&ctx, &path, &edit_body(&text, &from), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let now = opened(&ctx, &token, &path);
        assert_eq!(
            (&now["text"], &now["opened"], &now["revision"]),
            (&text.into(), &json(&r)["revision"], &json(&r)["revision"])
        );
        for missing in [
            format!("/api/intents/{id}/artifacts/ship"),
            "/api/intents/nope/artifacts/plan".into(),
        ] {
            let r = put(&ctx, &missing, &edit_body("x", &from), &token);
            assert_eq!(r.status, 404, "{missing}: {}", r.body);
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC32
    #[test]
    fn put_artifact_refused_while_a_session_runs() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent_at(&ctx, "running", "plan");
        let path = format!("/api/intents/{id}/artifacts/plan");
        let from = opened(&ctx, &token, &path);
        runner::enqueue(&hub, &id, 1).unwrap();
        runner::update(&hub, &id, |run| -> Result<runner::Run, ()> {
            let mut run = run.unwrap();
            run.state = "running".into();
            Ok(run)
        })
        .unwrap()
        .unwrap();
        let before = st_bytes(&ctx, &id);

        let shown = opened(&ctx, &token, &path);
        let text = format!("{}\nMore.\n", from["text"].as_str().unwrap());
        let r = put(&ctx, &path, &edit_body(&text, &from), &token);

        assert_eq!(shown["edit"]["allowed"], false);
        let v = json(&r);
        assert_eq!(
            (r.status, &v["error"], &v["message"]),
            (409, &"edit_not_allowed".into(), &shown["edit"]["reason"])
        );
        assert!(v["message"].as_str().unwrap().contains("Pause the intent"));
        assert_eq!(st_bytes(&ctx, &id), before);
        assert_eq!(opened(&ctx, &token, &path)["text"], from["text"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn get_artifact_without_an_edit_status_still_shows_the_text() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent_at(&ctx, "unreadable", "plan");
        let path = format!("/api/intents/{id}/artifacts/plan");
        let before = opened(&ctx, &token, &path);
        runner::enqueue(&hub, &id, 1).unwrap();
        dtech_aidlc_core::db::open_default()
            .unwrap()
            .execute(
                "UPDATE runner SET json = 'broken' WHERE hub = ?1 AND intent = ?2",
                [&dtech_aidlc_core::db::key(&hub), &id],
            )
            .unwrap();

        let r = get(&ctx, &path, &token);

        assert_eq!(r.status, 200);
        let v = json(&r);
        assert!(v["text"].is_string());
        assert_eq!(v["text"], before["text"]);
        assert_eq!(v["edit"]["allowed"], false);
        let reason = v["edit"]["reason"].as_str().unwrap();
        assert!(reason.contains("runner state"), "{reason}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC32: the page can show both versions.
    #[test]
    fn put_artifact_over_a_changed_file_returns_its_text() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent_at(&ctx, "changed", "design");
        let path = format!("/api/intents/{id}/artifacts/plan");
        let from = opened(&ctx, &token, &path);
        assert_eq!(from["edit"]["resets"], serde_json::json!(["design"]));
        let before = st_bytes(&ctx, &id);
        let mine = format!("{}\nMine.\n", from["text"].as_str().unwrap());

        let mut other = from.clone();
        other["edit"]["resets"] = serde_json::json!([]);
        let r = put(&ctx, &path, &edit_body(&mine, &other), &token);
        assert_eq!(
            (r.status, &json(&r)["error"], &json(&r)["resets"]),
            (
                409,
                &"resets_changed".into(),
                &serde_json::json!(["design"])
            )
        );

        let file = intent::intent_dir(&hub, &id).join("intent.md");
        std::fs::write(&file, "Theirs.\n").unwrap();
        let r = put(&ctx, &path, &edit_body(&mine, &from), &token);

        assert_eq!(
            (r.status, &json(&r)["error"], &json(&r)["text"]),
            (409, &"file_changed".into(), &"Theirs.\n".into())
        );
        assert_eq!(st_bytes(&ctx, &id), before);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Theirs.\n");
        assert_eq!(json(&r)["opened"], opened(&ctx, &token, &path)["opened"]);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The board's "go back": bound to the gate's revision, to an earlier stage, with a reason.
    #[test]
    fn gate_back_from_board() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let (id, rev) = not_ready_deploy(&ctx, "back");
        let gate = format!("/api/intents/{id}/gate");
        let body = |to: &str, rev: &str, reason: Option<&str>| {
            let mut v = serde_json::json!({"stage": "deploy", "decision": "back", "revision": rev, "to": to});
            if let Some(r) = reason {
                v["reason"] = r.into();
            }
            v.to_string()
        };
        let before = st_bytes(&ctx, &id);
        for (b, status, code) in [
            (body("build", &rev, None), 400, "reason_required"),
            (body("build", &rev, Some(" ")), 400, "reason_required"),
            (body("deploy", &rev, Some("x")), 400, "bad_back_stage"),
            (body("maintain", &rev, Some("x")), 400, "bad_back_stage"),
            (body("nope", &rev, Some("x")), 400, "unknown_stage"),
            (
                body("build", "fnv1a64:0:0", Some("x")),
                409,
                "stale_revision",
            ),
        ] {
            let r = post(&ctx, &gate, &b, &token);
            assert_eq!(
                (r.status, json(&r)["error"].clone()),
                (status, code.into()),
                "{b}"
            );
        }
        let missing_to = serde_json::json!({"stage": "deploy", "decision": "back", "revision": rev, "reason": "x"});
        assert_eq!(
            post(&ctx, &gate, &missing_to.to_string(), &token).status,
            400
        );
        assert_eq!(st_bytes(&ctx, &id), before, "refusals change nothing");
        let r = post(
            &ctx,
            &gate,
            &body("build", &rev, Some("CI failed: rust")),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let v = st(&ctx, &id);
        assert_eq!(v["stage"], "build");
        assert_eq!(v["stages"]["build"]["note"], "back: CI failed: rust");
        assert_eq!(v["stages"]["deploy"]["status"], "pending");
        let h = v["history"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            (
                &h["action"],
                &h["stage"],
                &h["from"],
                &h["revision"],
                &h["via"]
            ),
            (
                &"back".into(),
                &"build".into(),
                &"deploy".into(),
                &rev.clone().into(),
                &"board".into()
            )
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Go back while a session's questions wait on a stage with no report: no revision to bind to.
    /// The questions close, the reason is kept, and the runner queues the intent.
    #[test]
    fn back_closes_questions_and_queues() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent_at(&ctx, "stuck build", "design");
        intent::approve(&hub, &id, "design", None).unwrap();
        let q = serde_json::json!({"questions": [{"text": "How?", "options": ["A"]}]});
        dtech_aidlc_core::ask::ask(&hub, "cli", &id, &q).unwrap();
        let set = |state: &str| {
            runner::enqueue(&hub, &id, 1).unwrap();
            runner::update(&hub, &id, |cur| -> Result<runner::Run, ()> {
                let mut r = cur.unwrap();
                r.state = state.into();
                Ok(r)
            })
            .unwrap()
            .unwrap();
        };
        let path = format!("/api/intents/{id}/back");
        let body = |from: &str, to: &str, reason: &str| {
            serde_json::json!({"from": from, "to": to, "reason": reason}).to_string()
        };
        let before = st_bytes(&ctx, &id);
        set("running");
        let r = post(&ctx, &path, &body("build", "design", "x"), &token);
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "session_running".into())
        );
        set("needs_input");
        for (b, status, code) in [
            (body("build", "design", " "), 400, "reason_required"),
            (body("build", "build", "x"), 400, "bad_back_stage"),
            (body("build", "test", "x"), 400, "bad_back_stage"),
            (body("build", "nope", "x"), 400, "unknown_stage"),
            (body("test", "design", "x"), 409, "stage_moved"),
        ] {
            let r = post(&ctx, &path, &b, &token);
            assert_eq!(
                (r.status, json(&r)["error"].clone()),
                (status, code.into()),
                "{b}"
            );
        }
        assert_eq!(st_bytes(&ctx, &id), before, "refusals change nothing");
        assert!(dtech_aidlc_core::ask::pending(&hub, &id).is_some());

        let r = post(&ctx, &path, &body("build", "design", "keep #84"), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = st(&ctx, &id);
        assert_eq!(v["stage"], "design");
        assert_eq!(v["stages"]["design"]["note"], "back: keep #84");
        assert_eq!(
            v["history"].as_array().unwrap().last().unwrap()["via"],
            "board"
        );
        assert!(dtech_aidlc_core::ask::pending(&hub, &id).is_none());
        let answers = dtech_aidlc_core::ask::view(&hub, &id)["answers"].to_string();
        assert!(answers.contains("back to design") && answers.contains("keep #84"));
        assert_eq!(runner::load(&hub, &id).unwrap().unwrap().state, "queued");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC18: the gate route status table; every non-200 row leaves every state unchanged.
    #[test]
    fn gate_status_table() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "gate table", "deploy");
        let rev = st(&ctx, &id)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(st(&ctx, &id)["stages"]["deploy"]["policy"], "human");
        // Current stage pending: Test approved, Deploy not reported.
        let pending = intent_at(&ctx, "gate pending", "test");
        intent::approve(&hub_path(&ctx), &pending, "test", None).unwrap();
        // A delegated stage (Test, by default) that is ready.
        let deleg = intent_at(&ctx, "gate delegated", "test");
        let deleg_rev = st(&ctx, &deleg)["stages"]["test"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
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
            (
                "no auth",
                raw("POST", &gate, h, [ORIGIN, CT, &cl(&ok)].concat(), &ok),
                401,
                None,
            ),
            (
                "wrong token",
                raw(
                    "POST",
                    &gate,
                    h,
                    ["Authorization: Bearer nope\r\n", ORIGIN, CT, &cl(&ok)].concat(),
                    &ok,
                ),
                401,
                None,
            ),
            (
                "evil origin",
                raw(
                    "POST",
                    &gate,
                    h,
                    [&auth, "Origin: http://evil.example\r\n", CT, &cl(&ok)].concat(),
                    &ok,
                ),
                403,
                None,
            ),
            (
                "no origin",
                raw("POST", &gate, h, [&auth, CT, &cl(&ok)].concat(), &ok),
                403,
                None,
            ),
            (
                "bad host",
                raw(
                    "POST",
                    &gate,
                    "localhost:12345",
                    [&auth, ORIGIN, CT, &cl(&ok)].concat(),
                    &ok,
                ),
                421,
                None,
            ),
            (
                "retry no auth",
                raw(
                    "POST",
                    &format!("/api/intents/{id}/retry"),
                    h,
                    [ORIGIN, CT, &cl("{}")].concat(),
                    "{}",
                ),
                401,
                None,
            ),
            (
                "retry bad host",
                raw(
                    "POST",
                    &format!("/api/intents/{id}/retry"),
                    "localhost:12345",
                    [&auth, ORIGIN, CT, &cl("{}")].concat(),
                    "{}",
                ),
                421,
                None,
            ),
            (
                "run GET",
                get_or(&ctx, "GET", &format!("/api/intents/{id}/run"), &token),
                405,
                None,
            ),
            (
                "ai no auth",
                raw(
                    "PUT",
                    "/api/settings/ai",
                    h,
                    [ORIGIN, CT, &cl("{}")].concat(),
                    "{}",
                ),
                401,
                None,
            ),
            (
                "ai test bad host",
                raw(
                    "POST",
                    "/api/settings/ai/test",
                    "localhost:12345",
                    [&auth, ORIGIN, CT, &cl("{}")].concat(),
                    "{}",
                ),
                421,
                None,
            ),
            ("GET", get_or(&ctx, "GET", &gate, &token), 405, None),
            ("PUT", get_or(&ctx, "PUT", &gate, &token), 405, None),
            (
                "text/plain",
                raw(
                    "POST",
                    &gate,
                    h,
                    [&auth, ORIGIN, "Content-Type: text/plain\r\n", &cl(&ok)].concat(),
                    &ok,
                ),
                415,
                None,
            ),
            (
                "over the cap",
                raw(
                    "POST",
                    &gate,
                    h,
                    [&auth, ORIGIN, CT, "Content-Length: 524289\r\n"].concat(),
                    "",
                ),
                413,
                None,
            ),
            ("nope!", post(&ctx, &gate, "nope!", &token), 400, None),
            ("[]", post(&ctx, &gate, "[]", &token), 400, None),
            (
                "unknown key",
                post(
                    &ctx,
                    &gate,
                    r#"{"stage":"deploy","decision":"approve","revision":"r","x":1}"#,
                    &token,
                ),
                400,
                None,
            ),
            (
                "ship",
                post(
                    &ctx,
                    &gate,
                    &gate_body("ship", "approve", &rev, None),
                    &token,
                ),
                400,
                Some("unknown_stage"),
            ),
            (
                "maybe",
                post(
                    &ctx,
                    &gate,
                    &gate_body("deploy", "maybe", &rev, None),
                    &token,
                ),
                400,
                Some("bad_decision"),
            ),
            (
                "no revision",
                post(
                    &ctx,
                    &gate,
                    r#"{"stage":"deploy","decision":"approve"}"#,
                    &token,
                ),
                400,
                None,
            ),
            (
                "empty revision",
                post(
                    &ctx,
                    &gate,
                    &gate_body("deploy", "approve", "", None),
                    &token,
                ),
                400,
                None,
            ),
            (
                "revision number",
                post(
                    &ctx,
                    &gate,
                    r#"{"stage":"deploy","decision":"approve","revision":1}"#,
                    &token,
                ),
                400,
                None,
            ),
            (
                "reason number",
                post(
                    &ctx,
                    &gate,
                    &format!(
                        r#"{{"stage":"deploy","decision":"approve","revision":"{rev}","reason":1}}"#
                    ),
                    &token,
                ),
                400,
                None,
            ),
            (
                "no intent",
                post(&ctx, "/api/intents/nope/gate", &ok, &token),
                404,
                Some("no_intent"),
            ),
            (
                "not current",
                post(
                    &ctx,
                    &gate,
                    &gate_body("design", "approve", &rev, None),
                    &token,
                ),
                409,
                Some("not_current_stage"),
            ),
            (
                "not ready",
                post(
                    &ctx,
                    &format!("/api/intents/{pending}/gate"),
                    &gate_body("deploy", "approve", "r", None),
                    &token,
                ),
                409,
                Some("not_ready"),
            ),
            (
                "delegated",
                post(
                    &ctx,
                    &format!("/api/intents/{deleg}/gate"),
                    &gate_body("test", "approve", &deleg_rev, None),
                    &token,
                ),
                409,
                Some("policy_delegated"),
            ),
            (
                "stale",
                post(
                    &ctx,
                    &gate,
                    &gate_body("deploy", "approve", "fnv1a64:0:0", Some("ok")),
                    &token,
                ),
                409,
                Some("stale_revision"),
            ),
        ];
        for (name, r, status, code) in rows {
            assert_eq!(r.status, status, "{name}: {}", r.body);
            if status == 405 {
                assert_eq!(allow(&r), Some("POST"), "{name}");
            }
            if let Some(c) = code {
                assert_eq!(json(&r)["error"], c, "{name}");
            }
            assert!(!r.body.contains(&token), "{name}");
            assert_eq!(snapshot(), before, "{name} changed state");
        }
        let r = post(&ctx, &gate, &ok, &token);
        assert_eq!(
            (r.status, &json(&r)["revision"]),
            (200, &serde_json::json!(rev)),
            "{}",
            r.body
        );
        assert_eq!(st(&ctx, &id)["stages"]["deploy"]["status"], "approved");
        std::fs::remove_dir_all(parent).unwrap();
    }

    const OVERRIDE_OK: &str = "Override (commits not pushed, pull request status unknown): ok";

    /// AC16: the board history entry, and a blank reject reason is refused without a change.
    #[test]
    fn board_approve_history() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "history", "deploy");
        let rev = st(&ctx, &id)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let gate = format!("/api/intents/{id}/gate");
        let before = st_bytes(&ctx, &id);
        let r = post(
            &ctx,
            &gate,
            &gate_body("deploy", "reject", &rev, Some("  ")),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (400, "reason_required".into())
        );
        let r = post(
            &ctx,
            &gate,
            &gate_body("deploy", "reject", &rev, None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (400, "reason_required".into())
        );
        assert_eq!(st_bytes(&ctx, &id), before);
        assert_eq!(
            post(
                &ctx,
                &gate,
                &gate_body("deploy", "approve", &rev, Some("ok")),
                &token
            )
            .status,
            200
        );
        let s = st(&ctx, &id);
        let last = s["history"].as_array().unwrap().last().unwrap().clone();
        for (k, v) in [
            ("decision", "approve"),
            ("actor", "local"),
            ("via", "board"),
            ("origin", "app"),
            // The fixture has no clone: git cannot tell, so the approval is an override.
            ("reason", OVERRIDE_OK),
            ("note", OVERRIDE_OK),
        ] {
            assert_eq!(last[k], v, "{k}");
        }
        assert_eq!(last["revision"], rev.as_str());
        assert!(last["at"].is_string());
        assert_eq!(
            (
                &s["stages"]["deploy"]["origin"],
                &s["stages"]["deploy"]["policy"]
            ),
            (&serde_json::json!("app"), &serde_json::json!("human"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC17: an artifact edited after report makes the loaded revision stale.
    #[test]
    fn stale_revision_board() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "stale", "design");
        let r1 = st(&ctx, &id)["stages"]["design"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let spec = intent::intent_dir(&hub_path(&ctx), &id).join("spec.md");
        std::fs::write(
            &spec,
            std::fs::read_to_string(&spec).unwrap() + "\nedited\n",
        )
        .unwrap();
        let before = st_bytes(&ctx, &id);
        let r = post(
            &ctx,
            &format!("/api/intents/{id}/gate"),
            &gate_body("design", "approve", &r1, None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "stale_revision".into())
        );
        assert_eq!(st_bytes(&ctx, &id), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC14 board half: a hub extension edited after report makes the loaded revision stale.
    #[test]
    fn stale_revision_on_ext_change() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "ext stale", "design");
        let r1 = st(&ctx, &id)["stages"]["design"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(st(&ctx, &id)["stages"]["design"]["extensions"]["revision"].is_string());
        let tpl = hub_path(&ctx).join(".dtech-aidlc/templates/design.md");
        std::fs::create_dir_all(tpl.parent().unwrap()).unwrap();
        std::fs::write(&tpl, "## Extra\nx\n").unwrap();
        let before = st_bytes(&ctx, &id);
        let r = post(
            &ctx,
            &format!("/api/intents/{id}/gate"),
            &gate_body("design", "approve", &r1, None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "stale_revision".into())
        );
        assert_eq!(st_bytes(&ctx, &id), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC9 board half: a policy change never alters a stage that already opened.
    #[test]
    fn snapshot_vs_board() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let x = intent_at(&ctx, "before change", "deploy");
        let body = workflow_body(&ctx, &token, |v| v["gates"]["deploy"] = "delegated".into());
        assert_eq!(
            put(&ctx, "/api/settings/workflow", &body, &token).status,
            200
        );
        let rows = json(&get(&ctx, &format!("/api/intents/{x}"), &token))["stages"].clone();
        assert_eq!(rows[4]["stage"], "deploy");
        assert_eq!(rows[4]["policy"], "human");
        let y = intent_at(&ctx, "after change", "deploy");
        assert_eq!(st(&ctx, &y)["stages"]["deploy"]["policy"], "delegated");
        let yrev = st(&ctx, &y)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let r = post(
            &ctx,
            &format!("/api/intents/{y}/gate"),
            &gate_body("deploy", "approve", &yrev, Some("ok")),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "policy_delegated".into())
        );
        let xrev = rows[4]["revision"].as_str().unwrap().to_owned();
        let r = post(
            &ctx,
            &format!("/api/intents/{x}/gate"),
            &gate_body("deploy", "approve", &xrev, Some("ok")),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let e = &st(&ctx, &x)["stages"]["deploy"];
        assert_eq!(
            (&e["status"], &e["policy"]),
            (&serde_json::json!("approved"), &serde_json::json!("human"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC13: six rows with policy and revision; Build posts `review_revision` (git-backed hub).
    #[test]
    fn intent_rows_and_build_revision() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-C",
                ])
                .arg(dtech_aidlc_core::util::git_path(&hub))
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        std::fs::write(hub.join("README"), "hub\n").unwrap();
        git(&["add", "README"]);
        git(&["commit", "-q", "-m", "init"]);
        let id = intent::start(&hub, "cli", "build rows", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        pass(&hub, &id, "plan");
        let body = workflow_body(&ctx, &token, |v| v["gates"]["build"] = "human".into());
        assert_eq!(
            put(&ctx, "/api/settings/workflow", &body, &token).status,
            200
        );
        pass(&hub, &id, "design");
        // P2c R7: a plain hub intent builds in the frozen repo's worktree (a `file://` remote).
        let seed = parent.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "-m", "seed"],
        ] {
            let ok = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-C",
                ])
                .arg(dtech_aidlc_core::util::git_path(&seed))
                .args(args)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        let bare = parent.join("remotes/acme/app.git");
        let ok = std::process::Command::new("git")
            .args(["clone", "-q", "--bare"])
            .arg(dtech_aidlc_core::util::git_path(&seed))
            .arg(dtech_aidlc_core::util::git_path(&bare))
            .status()
            .unwrap();
        assert!(ok.success());
        let frozen = dtech_aidlc_core::worktree::frozen(&hub, &st(&ctx, &id)).unwrap();
        dtech_aidlc_core::worktree::prepare(&hub, &id, &frozen, &ctx.tools.github_url, &[])
            .unwrap();
        write_art(&hub, &id, "build");
        let plan_rev = intent::report(&hub, "cli", Some(&id), "build").unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        intent::agent_review(&hub, &id, "build", "plan-accept", &plan_rev, None).unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/worktrees")
                .join(&id)
                .join("app/feature.txt"),
            "implemented\n",
        )
        .unwrap();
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
        assert_eq!(
            build_rev,
            s["stages"]["build"]["review_revision"].as_str().unwrap()
        );
        assert!(build_rev.starts_with("build:"), "{build_rev}");
        assert_eq!(
            (&rows[5]["policy"], &rows[5]["revision"]),
            (&serde_json::Value::Null, &serde_json::Value::Null)
        );
        // The artifact viewer: text, path and the same revision; a missing file is null.
        let a = json(&get(
            &ctx,
            &format!("/api/intents/{id}/artifacts/build"),
            &token,
        ));
        assert_eq!(
            (&a["stage"], &a["revision"]),
            (&serde_json::json!("build"), &serde_json::json!(build_rev))
        );
        assert!(a["text"].as_str().unwrap().starts_with("# build"));
        assert_eq!(a["path"], format!(".dtech-aidlc/intents/{id}/plan.md"));
        assert_eq!(
            json(&get(
                &ctx,
                &format!("/api/intents/{id}/artifacts/maintain"),
                &token
            ))["text"],
            serde_json::Value::Null
        );
        assert_eq!(
            get(&ctx, &format!("/api/intents/{id}/artifacts/ship"), &token).status,
            404
        );
        let r = get(&ctx, "/api/intents/nope/artifacts/plan", &token);
        assert_eq!(
            (r.status, json(&r)),
            (404, serde_json::json!({"error": "no_intent"}))
        );
        let r = get(&ctx, "/api/intents/nope", &token);
        assert_eq!(
            (r.status, json(&r)),
            (404, serde_json::json!({"error": "no_intent"}))
        );
        let r = post(
            &ctx,
            &format!("/api/intents/{id}/gate"),
            &gate_body("build", "approve", &build_rev, None),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(st(&ctx, &id)["stages"]["build"]["status"], "approved");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `POST /api/tasks` takes an optional `type` (default `feature`); list and detail return it.
    #[test]
    fn tasks_api_type() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let created = |body: &str| {
            let r = post(&ctx, "/api/tasks", body, &token);
            assert_eq!(r.status, 200, "{}", r.body);
            json(&r)["type"].clone()
        };
        assert_eq!(created(r#"{"title":"Crash","type":"bug"}"#), "bug");
        assert_eq!(created(r#"{"title":"Login"}"#), "feature");
        for body in [
            r#"{"title":"x","type":"epic"}"#,
            r#"{"title":"x","type":1}"#,
        ] {
            let r = post(&ctx, "/api/tasks", body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": "type"})
                ),
                "{body}"
            );
        }

        let list = json(&get(&ctx, "/api/tasks", &token));
        let detail = json(&get(&ctx, "/api/tasks/t-0001", &token));

        let types: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].clone())
            .collect();
        assert_eq!(
            types,
            [serde_json::json!("bug"), serde_json::json!("feature")]
        );
        assert_eq!(detail["type"], "bug");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `PUT /api/tasks/<id>` edits, `POST .../delete` removes (closing open intents), pause and
    /// resume hold and queue a managed intent.
    #[test]
    fn task_edit_delete_and_pause_api() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        assert_eq!(
            post(&ctx, "/api/tasks", r#"{"title":"A"}"#, &token).status,
            200
        );
        let r = put(
            &ctx,
            "/api/tasks/t-0001",
            r#"{"title":"B","type":"bug","description":"d"}"#,
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            (
                &json(&r)["title"],
                &json(&r)["type"],
                &json(&r)["description"]
            ),
            (
                &serde_json::json!("B"),
                &serde_json::json!("bug"),
                &serde_json::json!("d")
            )
        );
        for (body, code) in [
            ("{}", 400),
            (r#"{"x":1}"#, 400),
            (r#"{"title":2}"#, 400),
            (r#"{"title":" "}"#, 400),
            (r#"{"type":"epic"}"#, 400),
        ] {
            assert_eq!(
                put(&ctx, "/api/tasks/t-0001", body, &token).status,
                code,
                "{body}"
            );
        }
        assert_eq!(
            put(&ctx, "/api/tasks/t-0009", r#"{"title":"x"}"#, &token).status,
            404
        );
        let r = post(
            &ctx,
            "/api/tasks/t-0001/intents",
            r#"{"title":"One"}"#,
            &token,
        );
        let id = json(&r)["id"].as_str().unwrap().to_owned();
        let act = |verb: &str| post(&ctx, &format!("/api/intents/{id}/{verb}"), "{}", &token);
        assert_eq!(act("resume").status, 409);
        let r = act("pause");
        assert_eq!(
            (r.status, &json(&r)["runner"]["state"]),
            (200, &serde_json::json!("paused"))
        );
        assert_eq!(act("pause").status, 409);
        let r = act("resume");
        assert_eq!(
            (r.status, &json(&r)["runner"]["state"]),
            (200, &serde_json::json!("queued"))
        );
        let r = delete_task(&ctx, "t-0001", None, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(json(&r)["closed"], serde_json::json!([id.clone()]));
        assert_eq!(intent::current_of(&hub, &id), Ok(intent::CLOSED));
        assert_eq!(get(&ctx, "/api/tasks/t-0001", &token).status, 404);
        let gone = post(&ctx, "/api/tasks/t-0001/delete", r#"{"plan":"x"}"#, &token);
        assert_eq!(
            (gone.status, &json(&gone)["error"]),
            (404, &"no_task".into())
        );
        assert_eq!(
            json(&get(&ctx, "/api/tasks", &token)),
            serde_json::json!([])
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `PUT /api/settings/agents` sets, clears and reloads an agent's model.
    #[test]
    fn agents_put() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let row = |v: &serde_json::Value| {
            v["agents"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["agent"] == "dtech-aidlc-builder")
                .cloned()
                .unwrap()
        };
        let body = r#"{"agent":"dtech-aidlc-builder","model":"haiku"}"#;
        let r = put(&ctx, "/api/settings/agents", body, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            (&row(&json(&r))["model"], &row(&json(&r))["source"]),
            (&serde_json::json!("haiku"), &serde_json::json!("config"))
        );
        let r = put(
            &ctx,
            "/api/settings/agents",
            r#"{"reload":"dtech-aidlc-builder"}"#,
            &token,
        );
        assert_eq!(
            (r.status, &row(&json(&r))["model"]),
            (200, &serde_json::json!("haiku"))
        );
        let body = r#"{"agent":"dtech-aidlc-builder","model":"default"}"#;
        let r = put(&ctx, "/api/settings/agents", body, &token);
        assert_eq!(row(&json(&r))["source"], "default");
        for (body, field) in [
            (r#"{"agent":"nope","model":"opus"}"#, "agent"),
            (r#"{"agent":"dtech-aidlc-builder","model":"gpt"}"#, "model"),
            (r#"{"reload":"nope"}"#, "agent"),
        ] {
            let r = put(&ctx, "/api/settings/agents", body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": field})
                ),
                "{body}"
            );
        }
        for body in ["{}", r#"{"agent":"a"}"#, r#"{"reload":"a","agent":"b"}"#] {
            assert_eq!(
                put(&ctx, "/api/settings/agents", body, &token).status,
                400,
                "{body}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC6 HTTP half and the task route errors.
    #[test]
    fn tasks_api() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let add = r#"{"add":{"name":"payments-api","github":"acme/pay","description":"API"}}"#;
        assert_eq!(put(&ctx, "/api/settings/repos", add, &token).status, 200);
        let r = post(
            &ctx,
            "/api/tasks",
            r#"{"title":"Refunds","repo_hints":["payments-api"]}"#,
            &token,
        );
        assert_eq!(
            (r.status, &json(&r)["id"], &json(&r)["status"]),
            (200, &serde_json::json!("t-0001"), &serde_json::json!("New"))
        );
        for (body, field) in [
            (r#"{"title":"  "}"#, "title"),
            (r#"{"title":"x","repo_hints":["nope"]}"#, "repo_hints"),
        ] {
            let r = post(&ctx, "/api/tasks", body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (
                    400,
                    serde_json::json!({"error": "invalid_field", "field": field})
                ),
                "{body}"
            );
        }
        for body in [
            r#"{"title":1}"#,
            r#"{"title":"x","y":1}"#,
            r#"{"title":"x","repo_hints":"a"}"#,
            r#"{"description":"d"}"#,
            r#"{"title":"x","description":2}"#,
        ] {
            assert_eq!(
                json(&post(&ctx, "/api/tasks", body, &token)),
                serde_json::json!({"error": "bad_request"}),
                "{body}"
            );
        }
        let start = |t: &str, title: &str| {
            let r = post(
                &ctx,
                &format!("/api/tasks/{t}/intents"),
                &format!(r#"{{"title":"{title}"}}"#),
                &token,
            );
            assert_eq!(r.status, 200, "{}", r.body);
            json(&r)["id"].as_str().unwrap().to_owned()
        };
        let a = start("t-0001", "One");
        let b = start("t-0001", "Two");
        assert_eq!(
            st(&ctx, &a)["repo_hints"],
            serde_json::json!(["payments-api"])
        );
        for s in ["plan", "design", "build", "test"] {
            pass(&hub, &a, s);
        }
        for s in ["deploy", "maintain"] {
            intent::skip(&hub, &a, s, "not needed").unwrap();
        }
        pass(&hub, &b, "plan");
        let list = || json(&get(&ctx, "/api/tasks", &token))[0].clone();
        assert_eq!(
            (&list()["suggest_done"], &list()["status"]),
            (&serde_json::json!(false), &serde_json::json!("Active"))
        );
        intent::close(&hub, &b, "dropped").unwrap();
        assert_eq!(
            (&list()["suggest_done"], &list()["status"]),
            (&serde_json::json!(true), &serde_json::json!("Active"))
        );
        let t = json(&get(&ctx, "/api/tasks/t-0001", &token));
        let detail = t["intents_detail"].as_array().unwrap();
        assert_eq!(detail.len(), 2);
        assert_eq!(
            detail[0],
            serde_json::json!({"id": a, "title": "One", "stage": "done", "status": "done",
            "repos": [{"name": "payments-api", "why": "test", "deploy_order": 1, "branch": format!("aidlc/{a}")}], "runner": "queued", "runner_reason": null, "runner_block": null,
                "situation": {"kind": "finished", "stage": "done"}})
        );
        assert_eq!(
            (&detail[1]["stage"], &detail[1]["status"]),
            (&serde_json::json!("closed"), &serde_json::json!("closed"))
        );
        let rows = list()["intents_detail"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 2);
        for row in rows.as_array().unwrap() {
            let keys = row.as_object().unwrap();
            for k in ["stage", "status", "repos", "runner"] {
                assert!(keys.contains_key(k), "{k} missing in {row}");
            }
        }
        assert_eq!(rows, t["intents_detail"]);
        assert_eq!(
            post(&ctx, "/api/tasks", r#"{"title":"Twin"}"#, &token).status,
            200
        );
        let r = post(&ctx, "/api/tasks/t-0002/done", "{}", &token);
        assert_eq!(
            (r.status, &json(&r)["status"]),
            (200, &serde_json::json!("Done"))
        );
        assert_eq!(
            post(&ctx, "/api/tasks/t-0002/done", r#"{"x":1}"#, &token).status,
            400
        );
        let r = post(
            &ctx,
            "/api/tasks/t-0002/intents",
            r#"{"title":"Late"}"#,
            &token,
        );
        assert_eq!(
            (r.status, json(&r)),
            (409, serde_json::json!({"error": "task_done"}))
        );
        let r = post(
            &ctx,
            "/api/tasks/t-0002/intents",
            r#"{"title":"Late","repo_hints":[],"x":1}"#,
            &token,
        );
        assert_eq!(r.status, 400);
        for (method, path) in [
            ("GET", "/api/tasks/t-0009"),
            ("POST", "/api/tasks/t-0009/done"),
            ("POST", "/api/tasks/t-0009/intents"),
        ] {
            let r = if method == "GET" {
                get(&ctx, path, &token)
            } else {
                post(
                    &ctx,
                    path,
                    if path.ends_with("done") {
                        "{}"
                    } else {
                        r#"{"title":"x"}"#
                    },
                    &token,
                )
            };
            assert_eq!(
                (r.status, json(&r)),
                (404, serde_json::json!({"error": "no_task"})),
                "{path}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn ct_eq_table() {
        for (a, b, want) in [
            ("abc", "abc", true),
            ("abc", "abd", false),
            ("abc", "abcd", false),
            ("", "", true),
            ("", "a", false),
        ] {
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
        for t in [
            "/",
            "/monitor",
            "/settings",
            "/app.js",
            "/app.css",
            "/api/events",
            "/api/usage",
            "/api/settings/access",
            "/api/settings/registry",
            "/nope",
            "/api/settings/access?x=1",
        ] {
            bodies.push(get(&ctx, t, &token).body);
            bodies.push(get(&ctx, t, "wrong").body);
        }
        bodies.push(put(&ctx, "/api/settings/access", r#"{"port":7500}"#, &token).body);
        bodies.push(put(&ctx, "/api/settings/registry", r#"{"remove":"a"}"#, &token).body);
        bodies.push(
            put(
                &ctx,
                "/api/settings/access",
                r#"{"rotate":true,"current":"wrong"}"#,
                &token,
            )
            .body,
        );
        // Every hub route, GET and POST/PUT, valid and invalid (AC20).
        let (hctx, hparent, htoken) = fixture_hub(&[]);
        let id = intent_at(&hctx, "token check", "deploy");
        let rev = st(&hctx, &id)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut hub_bodies = vec![];
        for (path, body) in [
            ("/api/tasks", r#"{"title":"T"}"#),
            ("/api/tasks", r#"{"title":""}"#),
            ("/api/tasks", "nope"),
            ("/api/tasks/t-0001/intents", r#"{"title":"I"}"#),
            ("/api/tasks/t-0001/intents", r#"{"x":1}"#),
            ("/api/tasks/t-0001/done", "{}"),
            ("/api/tasks/t-0009/done", "{}"),
            (
                &format!("/api/intents/{id}/gate"),
                &gate_body("deploy", "approve", "stale", None),
            ),
            (&format!("/api/intents/{id}/gate"), r#"{"stage":"deploy"}"#),
            (
                &format!("/api/intents/{id}/gate"),
                &gate_body("deploy", "approve", &rev, Some("ok")),
            ),
        ] {
            hub_bodies.push(post(&hctx, path, body, &htoken).body);
            hub_bodies.push(post(&hctx, path, body, "wrong").body);
        }
        for (path, body) in [
            ("/api/settings/general", r#"{"name":"N","description":""}"#),
            ("/api/settings/general", r#"{"name":""}"#),
            (
                "/api/settings/repos",
                r#"{"add":{"name":"a","github":"acme/a","description":"d"}}"#,
            ),
            ("/api/settings/repos", "{}"),
            ("/api/settings/workflow", r#"{"gates":{}}"#),
        ] {
            hub_bodies.push(put(&hctx, path, body, &htoken).body);
        }
        for t in [
            "/board",
            "/board/task/t-0001",
            &format!("/board/intent/{id}"),
            "/hub.js",
            "/api/app",
            "/api/tasks",
            "/api/tasks/t-0001",
            &format!("/api/intents/{id}"),
            &format!("/api/intents/{id}/artifacts/deploy"),
            "/api/intents/nope",
            "/api/settings/general",
            "/api/settings/repos",
            "/api/settings/workflow",
        ] {
            hub_bodies.push(get(&hctx, t, &htoken).body);
            hub_bodies.push(get(&hctx, t, "wrong").body);
        }
        for b in &hub_bodies {
            assert!(
                !b.contains(&htoken),
                "token leaked: {}",
                &b[..b.len().min(200)]
            );
        }
        std::fs::remove_dir_all(hparent).unwrap();
        for b in &bodies {
            assert!(
                !b.contains(&token),
                "token leaked: {}",
                &b[..b.len().min(200)]
            );
        }
        let r = put(
            &ctx,
            "/api/settings/access",
            &format!(r#"{{"rotate":true,"current":"{token}"}}"#),
            &token,
        );
        let new = json(&r)["token"].as_str().unwrap().to_owned();
        assert!(r.body.contains(&new));
        let after = get(&ctx, "/api/settings/access", &new).body;
        assert!(!after.contains(&new));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC10: the vendored Mermaid is the pinned release, and neither script can evaluate strings or write markup.
    #[test]
    fn mermaid_assets_are_pinned() {
        use sha2::{Digest, Sha256};
        let digest: String = Sha256::digest(MERMAID_JS.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        assert_eq!(
            digest,
            "bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5"
        );
        assert!(
            include_str!("http.rs").matches(&digest).count() >= 2,
            "the doc comment records the sha256"
        );
        for banned in ["eval(", "new Function", "</script", "<!--"] {
            assert!(!MERMAID_JS.contains(banned), "mermaid.min.js: {banned}");
        }
        for banned in [
            "innerHTML",
            "eval(",
            "new Function",
            "document.write",
            "fetch(",
        ] {
            assert!(!FRAME_JS.contains(banned), "mermaid-frame.js: {banned}");
        }
        for required in ["securityLevel:'strict'", "event.source !== window.parent"] {
            assert!(FRAME_JS.contains(required), "mermaid-frame.js: {required}");
        }
    }

    /// The vendored xterm.js is the pinned release, and the frame's own script opens, copies and loads nothing.
    #[test]
    fn xterm_assets_are_pinned() {
        use sha2::{Digest, Sha256};
        for (name, text, pinned) in [
            (
                "xterm.js",
                XTERM_JS,
                "14903579ff54664cd72f8e8699e6961a6272c21863ec1c3b118cdc8af5d4a972",
            ),
            (
                "xterm.css",
                XTERM_CSS,
                "854a7c0fb70e8b1a083c16797ab827299fb18744f5ad34f227b48337e33293c6",
            ),
            (
                "xterm-fit.js",
                XTERM_FIT_JS,
                "ba3ea256ce0620a0992a197d6c9baea64823fc93d8da07a9e366ca9943c18527",
            ),
        ] {
            let digest: String = Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(digest, pinned, "{name}");
            let recorded = include_str!("http.rs").matches(pinned).count();
            assert!(
                recorded >= 2,
                "the doc comment records the sha256 of {name}"
            );
            let vendor = include_str!("../../xterm/vendor.sh");
            assert!(vendor.contains(pinned), "vendor.sh pins {name}");
            for banned in ["eval(", "new Function", "</script", "</style", "<!--"] {
                assert!(!text.contains(banned), "{name}: {banned}");
            }
        }
        for banned in [
            "innerHTML",
            "eval(",
            "new Function",
            "document.write",
            "</script",
            "fetch(",
            "window.open",
            "clipboard.",
            ".focus(",
            "onTitleChange",
        ] {
            assert!(
                !TERMINAL_FRAME_JS.contains(banned),
                "terminal-frame.js: {banned}"
            );
        }
        for required in [
            "event.source !== window.parent",
            "IGNORED_COMMANDS = [0, 1, 2, 8, 52]",
        ] {
            assert!(
                TERMINAL_FRAME_JS.contains(required),
                "terminal-frame.js: {required}"
            );
        }
        assert!(XTERM_NOTICES.contains("The xterm.js authors") && !XTERM_NOTICES.contains("--"));
    }

    /// The vendored Chart.js: exact banner and its own ban list (pages and the UI source are checked
    /// by `server::tests::pages_are_csp_safe` and `app_sources_are_csp_safe`).
    #[test]
    fn assets_are_csp_safe() {
        // Vendored Chart.js: exact version banner, its own ban list, one https string. `.style.` is allowed
        // here only (CSSOM writes pass `style-src 'self'`).
        let banner = "/*!\n * Chart.js v4.6.2\n * https://www.chartjs.org\n * (c) 2026 Chart.js Contributors\n * Released under the MIT License\n */";
        let normalized_chart = CHART_JS.replace("\r\n", "\n");
        assert!(
            normalized_chart.starts_with(banner),
            "chart.umd.min.js is not Chart.js v4.6.2"
        );
        let body = &normalized_chart[banner.len()..];
        for b in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "new Function",
            "style=",
            "http://",
            "url(",
            "@import",
        ] {
            assert!(!body.contains(b), "chart.umd.min.js contains {b}");
        }
        assert!(
            !body
                .replace("https://github.com/kurkle/color#readme", "")
                .contains("https://"),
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
        assert!(ok
            .body
            .replace("\r\n", "\n")
            .starts_with("/*!\n * Chart.js v4.6.2"));
        assert_eq!(get("/chart.umd.min.js?x=1").status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The pinned versions of the editor bundle, as `crates/web/editor/package.json` and the banner list them.
    const EDITOR_PINS: [&str; 8] = [
        "@codemirror/commands@6.11.2",
        "@codemirror/lang-markdown@6.5.3",
        "@codemirror/language@6.13.1",
        "@codemirror/search@6.7.3",
        "@codemirror/state@6.7.6",
        "@codemirror/view@6.44.3",
        "@lezer/highlight@1.2.5",
        "@replit/codemirror-vim@6.4.0",
    ];

    /// `/editor.min.js` is served like `/chart.umd.min.js` (no auth, no query) and carries the pin
    /// banner and the licence notice of every bundled package, direct and transitive.
    #[test]
    fn editor_js_is_served() {
        let (ctx, parent, _) = fixture(&[]);
        let get = |target: &str| request(&ctx, "GET", target, "127.0.0.1:12345", "", b"");
        let ok = get("/editor.min.js");
        assert_eq!(ok.status, 200);
        assert_eq!(ok.content_type, "text/javascript; charset=utf-8");
        assert_eq!(ok.body, EDITOR_JS);
        let banner = format!(
            "/* dtech-aidlc editor bundle: CodeMirror 6 + @replit/codemirror-vim. Pinned: {}. Built with esbuild 0.28.2.",
            EDITOR_PINS.join(" ")
        );
        assert!(ok.body.starts_with(&banner), "editor.min.js banner");
        assert_eq!(get("/editor.min.js?x=1").status, 404);
        std::fs::remove_dir_all(parent).unwrap();

        let notices = include_str!("../../editor/THIRD_PARTY_NOTICES.txt");
        assert!(EDITOR_JS.contains(notices), "notices not appended");
        assert!(notices.contains("Permission is hereby granted"));
        let transitive = [
            "@lezer/common@",
            "@lezer/markdown@",
            "style-mod@",
            "w3c-keyname@",
            "crelt@",
        ];
        for name in EDITOR_PINS.iter().copied().chain(transitive) {
            assert!(
                notices.contains(&format!("== {name}")),
                "no notice for {name}"
            );
        }
    }

    /// A page names `/editor.min.js` only in the nonce'd loader, which imports it on demand; no page
    /// loads it with a `<script src>`.
    #[test]
    fn monitor_loads_editor_only_via_loader() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        std::fs::remove_dir_all(parent).unwrap();
        assert_eq!(page.matches("/editor.min.js").count(), 1, "{page}");
        assert!(!page.contains("src=\"/editor.min.js\""));
        let at = page.find("/editor.min.js").unwrap();
        let open = page[..at].rfind("<script").unwrap();
        assert!(
            page[open..].starts_with("<script nonce="),
            "{}",
            &page[open..at]
        );
        assert!(!page[open..at].contains("</script>"));
        assert!(page[open..at].ends_with(
            crate::app::editor::LOADER_JS
                .split("/editor.min.js")
                .next()
                .unwrap()
        ));
    }

    /// AC4: the first render (SSR) is the accessible plain editor: the textarea carries the id, the
    /// shadow host waits hidden and without an id, and the switch and status line are in place.
    #[test]
    fn markdown_editor_ssr() {
        use crate::app::{editor::MarkdownEditor, render, Mode};
        use leptos::prelude::*;
        let html = render(Mode::Hub, || {
            let value = RwSignal::new(String::new());
            view! { <MarkdownEditor label="Description" value id="X" placeholder="P"/> }
        });
        let tag = |needle: &str| {
            let at = html
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} in {html}"));
            let open = html[..at].rfind('<').unwrap();
            html[open..at + html[at..].find('>').unwrap()].to_owned()
        };
        let textarea = tag("<textarea");
        for a in [
            "id=\"X\"",
            "placeholder=\"P\"",
            "aria-label=\"Description\"",
        ] {
            assert!(textarea.contains(a), "{a} in {textarea}");
        }
        let switch = tag("role=\"switch\"");
        assert!(
            switch.contains("aria-checked=\"false\"") && switch.contains("aria-label=\"Vim mode\""),
            "{switch}"
        );
        assert!(html.contains(">Plain<"), "{html}");
        assert_eq!(html.matches("aria-live=\"polite\"").count(), 1);
        let host = tag("<div data-dtech-editor");
        assert!(host.contains("hidden") && !host.contains("id="), "{host}");
        assert_eq!(html.matches("id=\"X\"").count(), 1);
        assert!(!html.contains("style="));
    }

    /// R5: the owner's `:w` / `:q` callbacks run from a zero timeout, never inside the bundle's ex
    /// handler (closing a modal unmounts the editor, which destroys the view).
    #[test]
    fn editor_defers_owner_callbacks() {
        let src = include_str!("../app/editor.rs");
        let src = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
        let runs: Vec<&str> = src.lines().filter(|l| l.contains(".run(")).collect();
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!(runs.iter().all(|l| l.contains("set_timeout(")), "{runs:?}");
        assert!(runs.iter().any(|l| l.contains(".run(())")), "{runs:?}");
        assert!(runs.iter().any(|l| l.contains(".run(force)")), "{runs:?}");
    }

    /// AC7: the gate reason `MarkdownEditor` gets neither ex callback, so no Vim command can approve
    /// or reject.
    #[test]
    fn gate_reason_call_has_no_callbacks() {
        let src = include_str!("../app/intent_status.rs");
        let panel = &src[src.find("fn FormPanel(").unwrap()..];
        let call = &panel[panel.find("<MarkdownEditor").unwrap()..];
        let call = &call[..call.find("/>").unwrap()];
        assert!(call.contains("id=editor_id(form)"), "{call}");
        assert!(
            !call.contains("on_write") && !call.contains("on_quit"),
            "{call}"
        );
    }

    /// The editor bundle never evaluates strings, writes markup as HTML text or touches storage.
    #[test]
    fn editor_js_is_csp_safe() {
        for b in [
            "eval(",
            "new Function",
            "document.write",
            "insertAdjacentHTML",
            "localStorage",
            "sessionStorage",
        ] {
            assert!(!EDITOR_JS.contains(b), "editor.min.js contains {b}");
        }
    }

    /// The Intents table has the four usage columns and the page loads `/api/usage`.
    #[test]
    fn intents_table_shows_usage() {
        assert!(MONITOR_RS.contains("\"/api/usage{query}\""));
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        let start = page.find("id=\"intents\"").unwrap();
        let table = &page[start..start + page[start..].find("</tr>").unwrap()];
        assert_eq!(
            table.matches("<th ").count() + table.matches("<th>").count(),
            10,
            "{table}"
        );
        for h in ["Input", "Output", "Cache read", "Cache write"] {
            assert!(table.contains(&format!(">{h}</th>")), "{h}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }
    const MONITOR_RS: &str = include_str!("../app/monitor.rs");

    /// The opening tag of the element whose attributes contain `attr`, and its class words
    /// without the `ui` marker.
    fn tag_with<'a>(html: &'a str, attr: &str) -> (&'a str, Vec<&'a str>) {
        let at = html
            .find(attr)
            .unwrap_or_else(|| panic!("no {attr}: {html}"));
        let start = html[..=at].rfind('<').unwrap();
        let tag = &html[start..at + html[at..].find('>').unwrap()];
        let words = tag
            .find("class=\"")
            .map(|i| tag[i + 7..].split('"').next().unwrap_or(""))
            .unwrap_or("")
            .split_whitespace()
            .filter(|w| *w != "ui")
            .collect();
        (tag, words)
    }

    #[test]
    fn monitor_page_has_every_br_mon_01_panel() {
        for (ctx, parent, _) in [fixture(&[]), fixture_hub(&[])] {
            let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
            for id in [
                "tiles",
                "spark-sessions",
                "spark-ms",
                "spark-tokens",
                "spark-errors",
                "chart",
                "agents",
                "sessions",
                "sessions-q",
                "intents",
                "events",
                "trace",
                "f-outcome",
                "f-event",
                "f-agent",
                "f-text",
                "f-clear",
                "count",
                "timeline",
                "auto",
                "theme-dark",
                "theme-light",
                "updated",
                "cap",
            ] {
                assert!(page.contains(&format!("id=\"{id}\"")), "{id}: {page}");
            }
            let at = page.find("id=\"tiles\"").unwrap();
            let tiles = &page[at..at + page[at..].find("</section>").unwrap()];
            for label in ["Sessions", "Agent time", "Tokens", "Errors"] {
                assert!(tiles.contains(&format!(">{label}<")), "{label}: {tiles}");
            }
            std::fs::remove_dir_all(parent).unwrap();
        }
    }

    #[test]
    fn monitor_events_filter_bar_labels_and_count() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        for (id, label) in [
            ("trace", "Intent"),
            ("f-outcome", "Outcome"),
            ("f-event", "Event"),
            ("f-agent", "Agent"),
        ] {
            let (tag, _) = tag_with(&page, &format!("id=\"{id}\""));
            assert!(tag.contains(&format!("aria-label=\"{label}\"")), "{tag}");
            let at = page.find(tag).unwrap();
            assert!(
                page[at..].contains(&format!(">{label}: all</option>")),
                "{id}"
            );
        }
        let (clear, _) = tag_with(&page, "id=\"f-clear\"");
        let at = page.find(clear).unwrap() + clear.len();
        assert!(page[at..].starts_with(">Clear<"), "{clear}");
        assert!(page.contains("Showing 0 of 0 events"), "{page}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn monitor_sessions_tab_is_last_and_says_when_it_is_empty() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        let sessions = page.find("id=\"sessions\"").unwrap();
        assert!(sessions > page.find("id=\"events\"").unwrap(), "{page}");
        let card = &page[sessions..sessions + page[sessions..].find("</section>").unwrap()];
        assert!(card.contains("id=\"sessions-q\""), "{card}");
        assert!(card.contains(">Sessions<"), "{card}");
        assert!(card.contains("No sessions in this range"), "{card}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn monitor_empty_states_render_hidden() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        let block = |id: &str, end: &str| {
            let (tag, _) = tag_with(&page, &format!("id=\"{id}\""));
            assert!(tag.contains("hidden"), "{tag}");
            let at = page.find(tag).unwrap();
            page[at..at + page[at..].find(end).unwrap()].to_owned()
        };
        let empty = block("range-empty", "</button>");
        assert!(empty.contains("No events in this range"), "{empty}");
        let (show_all, _) = tag_with(&empty, "id=\"show-all\"");
        assert!(empty.ends_with(&format!("{show_all}>Show All")), "{empty}");
        let none = block("no-repos", "</section>");
        for want in [
            "No repos registered",
            "Run this in a repo to start collecting telemetry:",
            ">dtech-aidlc install</code>",
        ] {
            assert!(none.contains(want), "{want}: {none}");
        }
        let (_, code) = tag_with(&none, "<code");
        assert_eq!(code, ["chip"], "{none}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn monitor_toolbar_is_seg_switch_and_refresh() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        let start = page.find("id=\"pagebar\"").unwrap();
        let bar = &page[start..start + page[start..].find("</header>").unwrap()];
        let (seg_tag, words) = tag_with(bar, "aria-label=\"Range\"");
        assert!(words.contains(&"seg"), "{seg_tag}");
        assert!(seg_tag.contains("role=\"group\""), "{seg_tag}");
        let seg_at = bar.find(seg_tag).unwrap();
        let seg = &bar[seg_at..seg_at + bar[seg_at..].find("</div>").unwrap()];
        for b in ["7d", "30d", "90d", "All"] {
            assert!(seg.contains(&format!(">{b}</button>")), "{b}: {seg}");
        }
        assert_eq!(seg.matches("aria-pressed=\"true\"").count(), 1, "{seg}");
        let (pressed, _) = tag_with(seg, "aria-pressed=\"true\"");
        let after = &seg[seg.find(pressed).unwrap() + pressed.len()..];
        assert!(after.starts_with(">30d<"), "{seg}");
        let (auto, words) = tag_with(bar, "id=\"auto\"");
        assert!(auto.contains("role=\"switch\""), "{auto}");
        assert!(auto.contains("aria-checked=\"true\""), "{auto}");
        assert!(words.contains(&"switch") && words.contains(&"on"), "{auto}");
        let at = |id: &str| bar.find(&format!("id=\"{id}\"")).unwrap_or(usize::MAX);
        assert!(
            at("auto") < at("updated") && at("updated") < at("refresh"),
            "{bar}"
        );
        assert!(at("refresh") < usize::MAX, "{bar}");
        let (cap, _) = tag_with(&page, "id=\"cap\"");
        assert!(cap.contains("hidden"), "{cap}");
        assert!(
            page.contains("Latest 5000 events only, older data may be missing."),
            "{page}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn pages_and_sidebar_nav() {
        let (ctx, parent, _) = fixture(&[]);
        for t in ["/", "/monitor", "/settings"] {
            let r = request(&ctx, "GET", t, "127.0.0.1:12345", "", b"");
            assert_eq!(
                (r.status, r.content_type.as_str()),
                (200, "text/html; charset=utf-8"),
                "{t}"
            );
        }
        assert_eq!(
            request(&ctx, "GET", "/monitor?x=1", "127.0.0.1:12345", "", b"").status,
            404
        );
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        let bar = sidebar(&page);
        assert!(bar.contains("href=\"/monitor\"") && bar.contains("href=\"/settings\""));
        assert!(!page.contains("href=\"/board") && !page.contains("id=\"side\""));
        // The repo filter is Monitor's: in its page bar, and on no other page.
        assert!(!bar.contains("id=\"repo\""), "{bar}");
        let settings = request(&ctx, "GET", "/settings", "127.0.0.1:12345", "", b"").body;
        assert!(!settings.contains("id=\"repo\""), "{settings}");
        let head = &page[page.find("id=\"pagebar\"").unwrap()..];
        let sel = head
            .find("<select id=\"repo\"")
            .expect("#repo inside #pagebar");
        assert!(sel < head.find("</header>").unwrap(), "{head}");
        let first = &head[sel..][head[sel..].find("<option").unwrap()..];
        assert!(
            first.starts_with("<option value=\"\"")
                && first[..first.find("</option>").unwrap()].ends_with(">All repos"),
            "{first}"
        );
        // P2d: the Extensions view is a page in both modes (`/extensions` only without a hub).
        let r = request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!(
            (r.status, r.content_type.as_str()),
            (200, "text/html; charset=utf-8")
        );
        std::fs::remove_dir_all(parent).unwrap();
        let (hub, parent, _) = fixture_hub(&[]);
        let r = request(&hub, "GET", "/board/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!(
            (r.status, r.content_type.as_str()),
            (200, "text/html; charset=utf-8")
        );
        assert_eq!(
            request(&hub, "GET", "/extensions", "127.0.0.1:12345", "", b"").status,
            404
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The server render (filter "All repos") has both Repo headers; `format::event_columns` and
    /// `intent_columns` drop them for one repo (unit test in `app::format`).
    #[test]
    fn repo_column_only_under_all_repos() {
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/monitor", "127.0.0.1:12345", "", b"").body;
        for (table, id) in [
            ("id=\"intents\"", "intents-repo"),
            ("id=\"events\"", "events-repo"),
        ] {
            let start = page.find(table).unwrap();
            let head = page[start..].split("</tr>").next().unwrap();
            assert!(
                head.contains(&format!("<th id=\"{id}\"")) && head.contains(">Repo</th>"),
                "{head}"
            );
        }
        assert!(
            MONITOR_RS.contains("intent_columns(&repo.get())")
                && MONITOR_RS.contains("event_columns(&repo.get())")
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Mode 1 Settings: the Access and Registry panels (each rendered as the selected tab) hold the
    /// access ids and none of the hub groups.
    #[test]
    fn settings_view_is_mode1_subset() {
        use crate::app::{render, settings::SettingsView, Mode};
        let view: String = (0..2)
            .map(|i| {
                render(
                    Mode::Repo,
                    move || leptos::prelude::view! { <SettingsView initial=i/> },
                )
            })
            .collect();
        for id in [
            "token-masked",
            "port",
            "rotate-current",
            "rotate-new",
            "registry",
            "copy-access",
            "copy-new",
        ] {
            assert!(view.contains(&format!("id=\"{id}\"")), "{id}");
        }
        assert!(view.contains("restart required"));
        for banned in ["GitHub", "AI profile", "Workflow", "Hub name", "Repos.json"] {
            assert!(!view.contains(banned), "{banned}");
        }
    }

    /// AC7 (R6): hub Settings is one tablist of 9 tabs with exactly one panel and one selected tab.
    /// AC12 (R12), AC-C10 (R13): the section list is one vertical tablist grouped Machine, Hub,
    /// Integrations, with Tools under Machine; Mode 1 shows only Machine without Tools.
    #[test]
    fn settings_v4_section_list() {
        let (hub, parent, _) = fixture_hub(&[]);
        let page = request(&hub, "GET", "/settings", "127.0.0.1:12345", "", b"").body;
        assert!(page.contains("aria-orientation=\"vertical\""), "{page}");
        let at = |s: &str| page.find(s).unwrap_or_else(|| panic!("{s} in {page}"));
        assert!(at(">Machine<") < at(">Hub<") && at(">Hub<") < at(">Integrations<"));
        assert!(at("id=\"tab-tools\"") < at(">Hub<"), "{page}");
        assert!(!page.contains(">Admin<"), "{page}");
        assert!(page.contains(">AI profiles<"), "{page}");
        assert_eq!(page.matches("role=\"presentation\"").count(), 3, "{page}");
        std::fs::remove_dir_all(parent).unwrap();
        let (m1, parent, _) = fixture(&[]);
        let page = request(&m1, "GET", "/settings", "127.0.0.1:12345", "", b"").body;
        assert!(page.contains(">Machine<"), "{page}");
        assert!(
            !page.contains("Integrations") && !page.contains("Workflow"),
            "{page}"
        );
        assert!(!page.contains(">Tools<"), "{page}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC13 (R13): the UI default gate policy cannot drift from core's.
    #[test]
    fn settings_default_gates_match_core() {
        let core = dtech_aidlc_core::config::DEFAULT_GATES.map(|(_, mode)| mode);
        assert_eq!(crate::app::settings::DEFAULT_GATES, core);
        let stages = dtech_aidlc_core::config::DEFAULT_GATES.map(|(stage, _)| stage);
        assert_eq!(stages, crate::app::format::STAGES);
    }

    /// AC13 (R13, AC-P6-08): the default policy renders six stage switches, the AC-P6-08 sentence
    /// in its own element, and no save bar while nothing changed.
    #[test]
    fn workflow_form_ssr() {
        use crate::app::{render, settings::WorkflowForm, Mode};
        use leptos::prelude::*;
        let w = serde_json::json!({
            "gates": {"plan": "delegated", "design": "delegated", "build": "delegated",
                "test": "delegated", "deploy": "human", "maintain": "human"},
            "max_parallel": 4, "stage_timeout": "45m"
        });
        let html = render(Mode::Hub, move || view! { <WorkflowForm w/> });
        assert_eq!(html.matches("role=\"switch\"").count(), 6, "{html}");
        assert_eq!(html.matches("aria-checked=\"true\"").count(), 2, "{html}");
        for stage in ["deploy", "maintain"] {
            let name = format!("aria-label=\"{stage}: a person approves\"");
            let switch = html.split("<button").find(|b| b.contains(&name)).unwrap();
            assert!(switch.contains("aria-checked=\"true\""), "{switch}");
        }
        let at = html.find("id=\"policy-preview\"").expect("policy-preview");
        let text = &html[at..];
        let text = &text[text.find('>').unwrap() + 1..];
        assert!(
            text.starts_with(
                "Runs go Plan → Test unattended, then wait for you at Deploy and Maintain<"
            ),
            "{text}"
        );
        assert!(
            html.contains("2 human gates per intent (default)."),
            "{html}"
        );
        assert!(!html.contains("Unsaved changes"), "{html}");
        assert!(!html.contains("role=\"tab"), "{html}");
    }

    /// AC32 (R5): a changed form offers Discard and Save; an unchanged one says nothing.
    #[test]
    fn workflow_change_shows_discard_and_save() {
        use crate::app::{render, settings::SaveBar, Mode};
        use leptos::prelude::*;
        let bar = |dirty: bool| {
            render(Mode::Hub, move || {
                let nothing = Callback::new(|()| ());
                view! { <SaveBar dirty=Signal::stored(dirty) discard=nothing save=nothing/> }
            })
        };
        let html = bar(true);
        for s in ["Unsaved changes", ">Discard<", ">Save<"] {
            assert!(html.contains(s), "{s} in {html}");
        }
        assert!(!bar(false).contains("Unsaved changes"));
    }

    #[test]
    fn settings_has_one_tabpanel() {
        let (hub, parent, _) = fixture_hub(&[]);
        let page = request(&hub, "GET", "/settings", "127.0.0.1:12345", "", b"").body;
        assert_eq!(page.matches("role=\"tablist\"").count(), 1);
        assert_eq!(page.matches("role=\"tab\"").count(), 9);
        assert_eq!(page.matches("role=\"tabpanel\"").count(), 1);
        assert_eq!(page.matches("aria-selected=\"true\"").count(), 1);
        std::fs::remove_dir_all(parent).unwrap();
        let (m1, parent, _) = fixture(&[]);
        let page = request(&m1, "GET", "/settings", "127.0.0.1:12345", "", b"").body;
        assert_eq!(page.matches("role=\"tab\"").count(), 2);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The token goes only into the Authorization header: never a link except the same-origin
    /// fragment links built by `Session::link`, and never a title, status line, log or storage.
    /// Its signal is read only in `client.rs`: to build the bearer (`req`), to copy it
    /// (`copy_token`), to build those links (`link`) and to replace it after a rotate
    /// (`replace_token`); pages never contain it.
    /// Browser storage is allowed only in `theme.rs`, which cannot reach the session and writes
    /// two fixed keys.
    #[test]
    fn token_stays_in_the_header() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let name = e.file_name().into_string().unwrap();
            for b in ["console", "leptos::logging", "log!"] {
                assert!(!text.contains(b), "{name} contains {b}");
            }
            if name != "theme.rs" {
                for b in [
                    "local_storage",
                    "session_storage",
                    "localStorage",
                    "sessionStorage",
                ] {
                    assert!(!text.contains(b), "{name} contains {b}");
                }
            }
            if name != "client.rs" {
                assert!(!text.contains(".token."), "{name} reads the token signal");
            }
        }
        let theme = std::fs::read_to_string(dir.join("theme.rs")).unwrap();
        for b in [
            "session_storage",
            "sessionStorage",
            "use_session",
            "Session",
            ".token",
            "token",
            "bearer",
            "Bearer",
            "client::",
        ] {
            assert!(!theme.contains(b), "theme.rs contains {b}");
        }
        for line in theme.lines().filter(|l| {
            [
                "local_storage",
                "localStorage",
                "set_item",
                "get_item",
                "getItem",
            ]
            .iter()
            .any(|s| l.contains(s))
        }) {
            assert!(
                line.contains("THEME_KEY")
                    || line.contains("VIM_KEY")
                    || line.contains("'dtech-aidlc.theme'"),
                "theme.rs storage line without a fixed key: {line}"
            );
        }
        assert_eq!(theme.matches("set_item(").count(), 2);
        assert_eq!(theme.matches("get_item(").count(), 1);
        assert_eq!(theme.matches("\"dtech-aidlc.theme\"").count(), 1);
        assert_eq!(theme.matches("\"dtech-aidlc.vim\"").count(), 1);
        use crate::app::theme::{PRE_HYDRATE_JS, THEME_KEY};
        assert!(PRE_HYDRATE_JS.contains(&format!("'{THEME_KEY}'")));
        let client = std::fs::read_to_string(dir.join("client.rs")).unwrap();
        let reads: Vec<&str> = client
            .lines()
            .filter(|l| {
                l.contains("token.get") || l.contains("token.with") || l.contains("token.read")
            })
            .map(str::trim)
            .collect();
        assert_eq!(
            reads,
            [
                "format!(\"Bearer {}\", self.token.get_untracked())",
                "copy_text(&self.token.get_untracked());",
                "token_link(path, &self.token.get_untracked(), anchor)",
            ]
        );
        assert!(client.contains("self.token.set(token.to_owned());"));
        // Pages fetched with a valid bearer never echo it.
        let (ctx, parent, token) = fixture(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for t in ["/", "/monitor", "/settings", "/extensions"] {
            assert!(
                !request(&ctx, "GET", t, "127.0.0.1:12345", &auth, b"")
                    .body
                    .contains(&token),
                "{t}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
        let (hub, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for t in [
            "/board",
            "/board/task/t-0001",
            "/board/intent/a",
            "/board/extensions",
            "/settings",
        ] {
            assert!(
                !request(&hub, "GET", t, "127.0.0.1:12345", &auth, b"")
                    .body
                    .contains(&token),
                "{t}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    const STALE_TEXT: &str =
        "The artifact changed since this page loaded. Reload to review the new revision.";
    const BOARD_RS: &str = include_str!("../app/board.rs");
    const STATUS_RS: &str = include_str!("../app/intent_status.rs");
    const STATE_RS: &str = include_str!("../app/intent_state.rs");
    const CLIENT_RS: &str = include_str!("../app/client.rs");
    const SIDEBAR_RS: &str = include_str!("../app/sidebar.rs");
    const APP_MOD_RS: &str = include_str!("../app/mod.rs");
    const SETTINGS_RS: &str = include_str!("../app/settings.rs");

    /// Board/settings/sidebar source markers; no `inner_html`.
    #[test]
    fn hub_js_strings() {
        let has = |src: &str, needles: &[&str]| {
            for s in needles {
                assert!(src.contains(s), "missing {s}");
            }
        };
        has(
            BOARD_RS,
            &[
                "\"New\"",
                "\"Active\"",
                "\"Done\"",
                "Done is final.",
                "waiting for Design",
                "/api/usage",
                "Affected repos: chosen at Design",
                "\"AI profile\"",
                "\"ext: hub · \"",
                "\"ext: repo · \"",
                "/extensions/",
                "fn Brief",
                "<Modal title=title open",
                "Add a repo in Settings → Repos",
                "session.link(\"/settings\", \"hub-repos\")",
                "fn RepoBanner",
                "card callout warn",
            ],
        );
        has(
            STATUS_RS,
            &[
                "Your decision is bound to revision ",
                "cx.send(form)",
                "Reload to review",
            ],
        );
        has(
            STATE_RS,
            &[
                "format!(\"/api/intents/{id}/{route}\")",
                "\"stale_revision\"",
                "Press::Send(route, body) => self.post(route, body, true)",
            ],
        );
        // One place decides the route and the body: no component builds a decision itself.
        for src in [BOARD_RS, STATUS_RS, STATE_RS] {
            let src = &src[..src.find("#[cfg(all(test").unwrap_or(src.len())];
            for own in ["/gate", "\"gate\"", "\"back\"", "\"decision\":"] {
                assert!(!src.contains(own), "{own}");
            }
        }
        has(
            SETTINGS_RS,
            &[
                "\"/api/settings/repos/check\"",
                "\"/api/settings/github\"",
                "id=\"hub-github\"",
                "Check access",
                "\"not-checked\"",
                "\"/api/settings/github/test\"",
                "remove_token",
                "\"/api/settings/github/login\"",
                "fn AiPanel",
                "fn AgentsPanel",
                "\"/api/settings/ai\"",
                "\"/api/settings/ai/models\"",
                "\"/api/settings/ai/login\"",
                "fn ClaudeSignIn",
                "id=\"hub-ai\"",
                "id=\"hub-agents\"",
            ],
        );
        has(
            SIDEBAR_RS,
            &[
                "set_document_title(&format!(\"{name} · dtech-aidlc\"))",
                "h[\"name\"].as_str()",
            ],
        );
        has(
            MONITOR_RS,
            &[
                "hub_root.as_deref() == Some(row_repo.as_str())",
                "<NavLink href=format!(\"/board/intent/{id}\")>",
                "r[\"hub_name\"]",
            ],
        );
        assert!(CLIENT_RS.contains(STALE_TEXT));
        assert!(CLIENT_RS.contains("&format!(\"{path}{hash}\")"));
        assert!(APP_MOD_RS.contains("&format!(\"/board{hash}\")"));
        assert!(APP_MOD_RS.contains("role=\"dialog\" aria-modal=\"true\""));
        assert!(!BOARD_RS.contains("inner_html") && !SETTINGS_RS.contains("inner_html"));
        assert!(!STATUS_RS.contains("inner_html"));
        assert!(!include_str!("../app/changes.rs").contains("inner_html"));
        let cards = include_str!("../app/stage_cards.rs");
        assert!(cards.contains("<Brief id") && !cards.contains("inner_html"));
    }

    /// AC12: the Board link is rendered only in a hub: none in Mode 1, exactly one in hub mode.
    #[test]
    fn hub_js_hub_mode_only() {
        let (m1, parent1, _) = fixture(&[]);
        let (hub, parent2, _) = fixture_hub(&[]);
        let board_links = |ctx: &Ctx| {
            sidebar(&request(ctx, "GET", "/settings", "127.0.0.1:12345", "", b"").body)
                .matches("href=\"/board\"")
                .count()
        };
        assert_eq!(board_links(&m1), 0);
        assert_eq!(board_links(&hub), 1);
        std::fs::remove_dir_all(parent1).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// The server-rendered `<aside id="sidebar">` of a page.
    pub(crate) fn sidebar(page: &str) -> &str {
        let at = page.find("id=\"sidebar\"").expect("#sidebar");
        &page[at..at + page[at..].find("</aside>").unwrap()]
    }

    /// AC2 (board half): a gate on a missing intent is 404 and records no event.
    #[test]
    fn gate_on_missing_intent_records_nothing() {
        let (ctx, parent, token) = fixture_hub(&[]);
        intent::start(&hub_path(&ctx), "cli", "real", None).unwrap();
        let roots = home::roots(&ctx.home).unwrap();
        let count = || {
            dtech_aidlc_core::telemetry::query(&roots, "limit=5000").unwrap()["events"]
                .as_array()
                .unwrap()
                .len()
        };
        let n = count();
        assert!(n > 0);
        let r = post(
            &ctx,
            "/api/intents/nope/gate",
            &gate_body("plan", "approve", "r", None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (404, serde_json::json!("no_intent")),
            "{}",
            r.body
        );
        assert_eq!(count(), n);
        let ev = json(&get(&ctx, "/api/events?limit=5000", &token));
        assert!(ev["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["trace_id"] != "nope"));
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
        std::fs::write(
            dtech_aidlc_core::repos::path(&hub_path(&ctx)),
            format!(r#"{{"repos":[{}]}}"#, rows.join(",")),
        )
        .unwrap();
        let gh = parent.join("fakebin/gh");
        std::fs::create_dir_all(gh.parent().unwrap()).unwrap();
        let text = include_str!("../../../../tests/fixtures/fake-gh.sh")
            .replace("__DIR__", &parent.display().to_string());
        std::fs::write(&gh, text).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        ctx.tools.gh = gh;
        assert!(ctx.tools.gh.starts_with(&parent) && ctx.tools.claude.starts_with(&parent));
        ctx.base_env.extend([
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("DTECH_AIDLC_HOME".into(), ctx.home.display().to_string()),
        ]);
        (ctx, parent, token)
    }

    #[cfg(unix)]
    fn gh_log(parent: &std::path::Path) -> String {
        std::fs::read_to_string(parent.join("gh.log")).unwrap_or_default()
    }

    /// A plain hub intent with a runner entry in `state`.
    fn managed(ctx: &Ctx, title: &str, state: &str) -> String {
        let hub = hub_path(ctx);
        let id = intent::start(&hub, "cli", title, None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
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
        assert_eq!(
            request(&ctx, "POST", &p, h, &[ORIGIN, CT, cl].concat(), b"{}").status,
            401
        );
        assert_eq!(
            request(
                &ctx,
                "POST",
                &p,
                h,
                &[&auth, "Origin: http://evil\r\n", CT, cl].concat(),
                b"{}"
            )
            .status,
            403
        );
        assert_eq!(
            request(
                &ctx,
                "POST",
                &p,
                "localhost:12345",
                &[&auth, ORIGIN, CT, cl].concat(),
                b"{}"
            )
            .status,
            421
        );
        assert_eq!(post(&ctx, &p, r#"{"x":1}"#, &token).status, 400);
        assert_eq!(
            core_runner::load(&hub_path(&ctx), &id)
                .unwrap()
                .unwrap()
                .state,
            "blocked"
        );
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!(
            (r.status, json(&r)["runner"]["state"].clone()),
            (200, serde_json::json!("queued")),
            "{}",
            r.body
        );
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!(
            (r.status, json(&r)),
            (409, serde_json::json!({"error": "not_blocked"}))
        );
        let r = post(&ctx, "/api/intents/nope/retry", "{}", &token);
        assert_eq!(
            (r.status, json(&r)),
            (404, serde_json::json!({"error": "no_intent"}))
        );
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(post(&m1, &p, "{}", &t1).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// AC7: Run puts an unmanaged intent under the runner once.
    #[test]
    fn run_route() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent::start(&hub_path(&ctx), "cli", "plain", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let p = format!("/api/intents/{id}/run");
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!(
            (r.status, json(&r)["runner"]["state"].clone()),
            (200, serde_json::json!("queued")),
            "{}",
            r.body
        );
        let r = post(&ctx, &p, "{}", &token);
        assert_eq!(
            (r.status, json(&r)),
            (409, serde_json::json!({"error": "already_managed"}))
        );
        assert_eq!(
            post(&ctx, "/api/intents/nope/run", "{}", &token).status,
            404
        );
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
        std::fs::write(
            &claude,
            include_str!("../../../../tests/fixtures/fake-claude.sh")
                .replace("__DIR__", &parent.display().to_string()),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(parent.join("fake.mode"), "exit1").unwrap();
        ctx.tools.claude = claude;
        assert!(ctx.tools.claude.starts_with(&parent) && ctx.tools.gh.starts_with(&parent));
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "fails", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        core_runner::run(&hub, &id, 1).unwrap();
        let env = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("DTECH_AIDLC_HOME".into(), ctx.home.display().to_string()),
        ];
        let mut r = dtech_aidlc_core::runner_loop::Runner::new(
            hub.clone(),
            ctx.home.clone(),
            ctx.tools.clone(),
            env,
        );
        let calls = || {
            std::fs::read_dir(parent.join("calls"))
                .map(|d| d.count())
                .unwrap_or(0)
        };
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
        assert_eq!(
            post(&ctx, &format!("/api/intents/{id}/retry"), "{}", &token).status,
            200
        );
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
        let plain = intent::start(&hub, "cli", "unmanaged", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            json(&get(&ctx, &format!("/api/intents/{plain}"), &token))["runner"],
            serde_json::Value::Null
        );
        let id = managed(&ctx, "with log", "queued");
        let dir = intent::intent_dir(&hub, &id);
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        std::fs::write(dir.join("runs/plan-1.log"), "first\nsecond\nlast line\n").unwrap();
        core_runner::update(&hub, &id, |cur| -> Result<Run, ()> {
            let mut r = cur.unwrap();
            (r.state, r.pid, r.retries, r.spawns) = ("blocked".into(), Some(4242), 2, 3);
            (r.reason, r.log, r.started_at) = (
                Some("session exited 1 without reporting".into()),
                Some("runs/plan-1.log".into()),
                Some(5),
            );
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let run = &v["runner"];
        assert!(
            run["log_tail"].as_str().unwrap().ends_with("last line"),
            "{run}"
        );
        assert_eq!(
            (
                &run["state"],
                &run["stage"],
                &run["pid"],
                &run["retries"],
                &run["spawns"]
            ),
            (
                &serde_json::json!("blocked"),
                &serde_json::json!("plan"),
                &serde_json::json!(4242),
                &serde_json::json!(2),
                &serde_json::json!(3)
            )
        );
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
        dtech_aidlc_core::task::new(
            &hub,
            "T",
            "",
            dtech_aidlc_core::task::TaskType::Feature,
            vec![],
        )
        .unwrap();
        let id = dtech_aidlc_core::task::add_intent(&hub, "cli", "t-0001", "freeze", None).unwrap()
            ["id"]
            .as_str()
            .unwrap()
            .to_owned();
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
            assert_eq!(
                (&r["pr"], &r["ci"]),
                (&serde_json::Value::Null, &serde_json::Value::Null)
            );
        }
        let t = json(&get(&ctx, "/api/tasks/t-0001", &token));
        assert_eq!(t["intents_detail"][0]["runner"], "queued");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P3b AC24: a frozen repo with a PR shows it and its CI; one without shows null fields.
    #[cfg(unix)]
    #[test]
    fn intent_detail_has_pr_rows() {
        let (ctx, parent, token) = fixture_gh();
        let hub = hub_path(&ctx);
        std::fs::write(dtech_aidlc_core::repos::path(&hub), r#"{"repos":[{"name":"a","github":"acme/a","description":"A"},{"name":"b","github":"acme/b","description":"B"}]}"#).unwrap();
        let pr = r#"[{"number":12,"url":"https://github.com/acme/a/pull/12","state":"OPEN","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]}]"#;
        std::fs::write(parent.join("gh.pr.acme-a"), pr).unwrap();
        dtech_aidlc_core::task::new(
            &hub,
            "T",
            "",
            dtech_aidlc_core::task::TaskType::Feature,
            vec![],
        )
        .unwrap();
        let id = dtech_aidlc_core::task::add_intent(&hub, "cli", "t-0001", "pr", None).unwrap()
            ["id"]
            .as_str()
            .unwrap()
            .to_owned();
        pass(&hub, &id, "plan");
        pass(&hub, &id, "design");
        let r = get(&ctx, &format!("/api/intents/{id}"), &token);
        assert_eq!(r.status, 200);
        let branch = format!("aidlc/{id}");
        let rows: Vec<serde_json::Value> = json(&r)["repos"].as_array().unwrap().iter()
            .map(|r| serde_json::json!({"name": r["name"], "branch": r["branch"], "pr": r["pr"], "ci": r["ci"], "pr_error": r["pr_error"]})).collect();
        assert_eq!(
            rows,
            [
                serde_json::json!({"name": "a", "branch": branch, "pr": {"number": 12, "url": "https://github.com/acme/a/pull/12", "state": "open", "head": null}, "ci": "pass", "pr_error": null}),
                serde_json::json!({"name": "b", "branch": branch, "pr": null, "ci": null, "pr_error": null}),
            ]
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC18: Check access maps gh's answer; a gh failure writes nothing; plain repo edits never call gh.
    #[cfg(unix)]
    #[test]
    fn repos_check_table() {
        let (ctx, parent, token) = fixture_gh();
        let c = "/api/settings/repos/check";
        assert_eq!(
            put(
                &ctx,
                "/api/settings/repos",
                r#"{"add":{"name":"e","github":"acme/e","description":"E"}}"#,
                &token
            )
            .status,
            200
        );
        assert_eq!(
            put(
                &ctx,
                "/api/settings/repos",
                r#"{"edit":{"name":"e","repo":{"name":"e","github":"acme/e","description":"E2"}}}"#,
                &token
            )
            .status,
            200
        );
        assert_eq!(gh_log(&parent), "");
        let before = audit_lines(&ctx).len();
        let row = |r: &Response, n: &str| {
            json(r)["repos"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == n)
                .unwrap()
                .clone()
        };
        let r = post(&ctx, c, r#"{"name":"a"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            (&row(&r, "a")["access"], &row(&r, "a")["default_branch"]),
            (&serde_json::json!("push"), &serde_json::json!("main"))
        );
        let r = post(&ctx, c, r#"{"name":"b"}"#, &token);
        assert_eq!(row(&r, "b")["access"], "read-only");
        let r = post(&ctx, c, r#"{"name":"c"}"#, &token);
        assert_eq!(row(&r, "c")["access"], "not-found");
        let file = dtech_aidlc_core::repos::path(&hub_path(&ctx));
        let stored = std::fs::read(&file).unwrap();
        let n = audit_lines(&ctx).len();
        let r = post(&ctx, c, r#"{"name":"d"}"#, &token);
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (502, serde_json::json!("gh_failed")),
            "{}",
            r.body
        );
        assert!(json(&r)["message"]
            .as_str()
            .unwrap()
            .contains("not logged in"));
        assert_eq!(std::fs::read(&file).unwrap(), stored);
        assert_eq!(audit_lines(&ctx).len(), n);
        // a, b: access + default_branch; c: access.
        let lines = &audit_lines(&ctx)[before..];
        assert_eq!(
            lines
                .iter()
                .map(|l| l["key"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "a.access",
                "a.default_branch",
                "b.access",
                "b.default_branch",
                "c.access"
            ]
        );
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
        assert_eq!(
            v["a"]["accounts"],
            serde_json::json!([{"login": "alice", "active": true}, {"login": "bob", "active": false}])
        );
        assert!(!v.to_string().contains("gho_"));
        let r = put(&ctx, g, r#"{"switch":"bob"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(gh_log(&parent)
            .lines()
            .any(|l| l == "auth switch --hostname github.com --user bob"));
        assert_eq!(audit_lines(&ctx).len(), 1);
        let r = put(&ctx, g, r#"{"logout":"bob"}"#, &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(gh_log(&parent)
            .lines()
            .any(|l| l == "auth logout --hostname github.com --user bob"));
        let lines = audit_lines(&ctx);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l["group"] == "github"));
        assert_eq!(lines[0]["key"], "account");
        assert_eq!(
            (&lines[1]["key"], &lines[1]["old"], &lines[1]["new"]),
            (
                &serde_json::json!("account.logout"),
                &serde_json::json!("bob"),
                &serde_json::Value::Null
            )
        );
        let text = audit_text(
            dtech_aidlc_core::audit::Scope::Hub(&hub_path(&ctx)),
            "settings",
        );
        assert!(!text.contains("gho_") && !text.contains("token"), "{text}");
        let log = gh_log(&parent);
        for body in [
            r#"{"merge":"x"}"#,
            r#"{"switch":"bad login!"}"#,
            r#"{"switch":"a","logout":"b"}"#,
            r#"{"switch":1}"#,
        ] {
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
        let id = dtech_aidlc_core::config::hub_id(&hub_path(ctx), false)
            .unwrap()
            .unwrap();
        parent.join("keychain").join(util::hex(
            format!("dtech-aidlc-hub/{id}/ai/corp\ndtech-aidlc").as_bytes(),
        ))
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
        assert_eq!(
            std::fs::read_to_string(corp_item(&ctx, &parent)).unwrap(),
            AI_SECRET
        );
        let r = get(&ctx, a, &token);
        assert!(!r.body.contains("SECRET"), "{}", r.body);
        let v = json(&r);
        let corp = v["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "corp")
            .unwrap()
            .clone();
        assert_eq!(
            (&corp["key"], &v["keychain"]),
            (
                &serde_json::json!("****1234"),
                &serde_json::json!("fake (test)")
            )
        );
        assert_eq!(put(&ctx, a, r#"{"remove_key":"corp"}"#, &token).status, 200);
        assert!(!corp_item(&ctx, &parent).exists());
        assert_eq!(put(&ctx, a, &key_body("bad"), &token).status, 400);
        assert_eq!(
            put(&ctx, a, r#"{"remove_key":"ghost"}"#, &token).status,
            404
        );
        assert_eq!(
            put(&ctx, a, r#"{"active":"corp","delete":"corp"}"#, &token).status,
            400
        );
        let mut missing = ctx;
        missing.base_env = vec![("DTECH_AIDLC_FAKE_KEYCHAIN".into(), "missing".into())];
        let r = put(&missing, a, &key_body(AI_SECRET), &token);
        assert_eq!(
            (r.status, json(&r)["error"].as_str()),
            (503, Some("keychain_unavailable"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC18: AI writes need the token, our Origin and our Host; Mode 1 is 404.
    #[test]
    fn ai_route_guards() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (m, p, b) in [
            ("PUT", "/api/settings/ai", r#"{"active":"machine"}"#),
            ("POST", "/api/settings/ai/test", r#"{"profile":"machine"}"#),
        ] {
            let cl = format!("Content-Length: {}\r\n", b.len());
            let h = "127.0.0.1:12345";
            assert_eq!(
                request(&ctx, m, p, h, &[ORIGIN, CT, &cl].concat(), b.as_bytes()).status,
                401,
                "{p}"
            );
            assert_eq!(
                request(
                    &ctx,
                    m,
                    p,
                    h,
                    &[&auth, "Origin: http://evil\r\n", CT, &cl].concat(),
                    b.as_bytes()
                )
                .status,
                403,
                "{p}"
            );
            assert_eq!(
                request(
                    &ctx,
                    m,
                    p,
                    "localhost:12345",
                    &[&auth, ORIGIN, CT, &cl].concat(),
                    b.as_bytes()
                )
                .status,
                421,
                "{p}"
            );
        }
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(
            put(&m1, "/api/settings/ai", r#"{"active":"machine"}"#, &t1).status,
            404
        );
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent1).unwrap();
    }

    /// Fetch models and Sign in with Claude refuse bad bodies and wrong profiles before any
    /// network call or spawn.
    #[test]
    fn ai_models_and_login_guards() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let models = "/api/settings/ai/models";
        let login = "/api/settings/ai/login";
        assert_eq!(post(&ctx, models, r#"{"bogus":"x"}"#, &token).status, 400);
        assert_eq!(post(&ctx, models, r#"{"key":1}"#, &token).status, 400);
        assert_eq!(
            post(&ctx, models, r#"{"profile":"ghost"}"#, &token).status,
            404
        );
        // The machine profile has no model list; a key in the body is never echoed.
        let r = post(
            &ctx,
            models,
            r#"{"kind":"machine","key":"sk-test-SECRET-1234"}"#,
            &token,
        );
        assert_eq!(r.status, 400);
        assert!(!r.body.contains("SECRET"), "{}", r.body);
        let r = post(
            &ctx,
            models,
            r#"{"kind":"endpoint","format":"openai","base_url":"http://10.0.0.1/v1","key":"sk-test-SECRET-1234"}"#,
            &token,
        );
        assert_eq!(r.status, 400, "{}", r.body);
        assert_eq!(
            post(&ctx, login, r#"{"profile":"machine"}"#, &token).status,
            400
        );
        assert_eq!(
            post(&ctx, login, r#"{"profile":"ghost"}"#, &token).status,
            404
        );
        assert_eq!(
            post(&ctx, login, r#"{"profile":"a","code":"b"}"#, &token).status,
            400
        );
        assert_eq!(post(&ctx, login, r#"{"code":"abc"}"#, &token).status, 409);
        let auth = format!("Authorization: Bearer {token}\r\n");
        let g = request(&ctx, "GET", login, "127.0.0.1:12345", &auth, b"");
        assert_eq!(
            (g.status, g.body.contains("\"idle\"")),
            (200, true),
            "{}",
            g.body
        );
        let (m1, parent1, t1) = fixture(&[]);
        assert_eq!(post(&m1, models, r#"{"kind":"apikey"}"#, &t1).status, 404);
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
            (
                key_body("sk-test-SECRET-5678"),
                ("corp.key", j("set"), j("replaced")),
            ),
            (
                r#"{"remove_key":"corp"}"#.into(),
                ("corp.key", j("set"), j("removed")),
            ),
            (
                alias.to_string(),
                ("corp.models.sonnet", j("gw-sonnet"), j("gw-sonnet-2")),
            ),
            (
                r#"{"active":"corp"}"#.into(),
                ("active", j("machine"), j("corp")),
            ),
            (
                r#"{"active":"machine"}"#.into(),
                ("active", j("corp"), j("machine")),
            ),
            (
                r#"{"delete":"corp"}"#.into(),
                ("corp", j("endpoint"), n.clone()),
            ),
        ];
        for (body, (key, old, new)) in steps {
            let before = audit_lines(&ctx).len();
            let r = put(&ctx, a, &body, &token);
            assert_eq!(r.status, 200, "{body}: {}", r.body);
            let lines = &audit_lines(&ctx)[before..];
            assert_eq!(lines.len(), 1, "{body}");
            assert_eq!(
                (
                    &lines[0]["group"],
                    &lines[0]["key"],
                    &lines[0]["old"],
                    &lines[0]["new"]
                ),
                (&j("ai"), &j(key), &old, &new),
                "{body}"
            );
        }
        let text = audit_text(
            dtech_aidlc_core::audit::Scope::Hub(&hub_path(&ctx)),
            "settings",
        );
        assert!(!text.contains("SECRET"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC16: the masked env preview, the unverified-machine warning, and resolved agent models.
    #[test]
    fn ai_get_preview_and_warn() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let a = "/api/settings/ai";
        let v = json(&get(&ctx, a, &token));
        assert_eq!(
            (&v["active"], &v["warn_machine_unverified"]),
            (&serde_json::json!("machine"), &serde_json::json!(true))
        );
        assert_eq!(v["env_preview"], serde_json::json!([]));
        put(&ctx, a, &corp_body(), &token);
        put(&ctx, a, r#"{"active":"corp"}"#, &token);
        let v = json(&get(&ctx, a, &token));
        assert_eq!(v["env_preview"], serde_json::Value::Null);
        assert!(
            v["env_error"]
                .as_str()
                .unwrap()
                .contains("AI profile corp: no key set"),
            "{v}"
        );
        put(&ctx, a, &key_body(AI_SECRET), &token);
        let r = get(&ctx, a, &token);
        assert!(!r.body.contains("SECRET"));
        let v = json(&r);
        let preview = v["env_preview"].as_array().unwrap();
        assert!(
            preview.contains(&serde_json::json!(["ANTHROPIC_AUTH_TOKEN", "****1234"])),
            "{v}"
        );
        assert!(
            preview.contains(&serde_json::json!([
                "ANTHROPIC_BASE_URL",
                "https://gw.example"
            ])),
            "{v}"
        );
        assert_eq!(v["warn_machine_unverified"], false);
        let g = json(&get(&ctx, "/api/settings/agents", &token));
        let rows = g["agents"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        assert!(
            rows.iter()
                .all(|r| r["resolved"].is_string() && r["resolved_source"].is_string()),
            "{g}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC15: saving a profile, the active profile or a key starts no process.
    #[test]
    fn ai_put_never_spawns() {
        let (ctx, parent, token) = fixture_hub(&[]);
        for b in [
            corp_body(),
            key_body(AI_SECRET),
            r#"{"active":"corp"}"#.into(),
        ] {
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
        let id = intent::start(&hub, "cli", "ai record", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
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

    /// Live log: auth like every /api route, 404 for an unknown intent, `after` offsets, and the
    /// query rule (only `after=<digits>`, only on this route).
    #[test]
    fn intent_log_offsets_auth_and_query_rule() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "live log", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = format!("/api/intents/{id}/log");
        assert_eq!(
            json(&get(&ctx, &path, &token)),
            serde_json::json!({"log": null, "state": null, "from": 0, "next": 0, "text": ""})
        );
        runner::enqueue(&hub, &id, 1).unwrap();
        runner::update(&hub, &id, |cur| -> Result<runner::Run, ()> {
            let mut r = cur.unwrap();
            r.state = "running".into();
            r.log = Some("runs/plan-1.log".into());
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let runs = intent::intent_dir(&hub, &id).join("runs");
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(runs.join("plan-1.log"), "thinking: a\n→ Bash: ls\n").unwrap();
        let all = json(&get(&ctx, &path, &token));
        assert_eq!(
            (
                &all["log"],
                &all["state"],
                &all["from"],
                &all["next"],
                &all["text"]
            ),
            (
                &serde_json::json!("runs/plan-1.log"),
                &serde_json::json!("running"),
                &serde_json::json!(0),
                &serde_json::json!(25),
                &serde_json::json!("thinking: a\n→ Bash: ls\n")
            )
        );
        let rest = json(&get(&ctx, &format!("{path}?after=12"), &token));
        assert_eq!(
            (&rest["from"], &rest["text"]),
            (&serde_json::json!(12), &serde_json::json!("→ Bash: ls\n"))
        );
        let idle = json(&get(&ctx, &format!("{path}?after=25"), &token));
        assert_eq!(
            (&idle["next"], &idle["text"]),
            (&serde_json::json!(25), &serde_json::json!(""))
        );
        for q in [
            "after=",
            "after=-1",
            "after=+1",
            "after=1&x=2",
            "x=1",
            "after=99999999999999999999999",
        ] {
            let r = get(&ctx, &format!("{path}?{q}"), &token);
            assert_eq!(
                (r.status, json(&r)["error"].clone()),
                (400, serde_json::json!("bad_query")),
                "{q}"
            );
        }
        assert_eq!(
            get(&ctx, &format!("/api/intents/{id}?after=1"), &token).status,
            400
        );
        assert_eq!(get(&ctx, &path, "wrong").status, 401);
        assert_eq!(get(&ctx, "/api/intents/nope-1/log", &token).status, 404);
        assert_eq!(get(&ctx, "/api/intents/../log", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC17: the numbers of the machine, for a signed-in reader of a hub only.
    #[test]
    fn resources_have_a_part_for_each_number() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let stats = json(&get(&ctx, "/api/resources", &token));
        for part in ["host", "cpu", "memory", "disk", "gpus"] {
            assert!(stats.get(part).is_some(), "{part}: {stats}");
        }
        assert!(stats["disk"]["total"].as_u64() > Some(0), "{stats}");
        assert_eq!(get(&ctx, "/api/resources", "wrong").status, 401);
        std::fs::remove_dir_all(parent).unwrap();
        let (repo, parent, token) = fixture(&[]);
        assert_eq!(get(&repo, "/api/resources", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC4, AC8: every refusal has its reason and changes neither the request nor the run; an
    /// accepted request is open once.
    #[test]
    fn intent_compact_requests_once_or_says_why_not() {
        use dtech_aidlc_core::session_live;
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "compact", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = format!("/api/intents/{id}/compact");
        let rows = || {
            (
                session_live::load(&hub, &id).unwrap(),
                runner::load(&hub, &id).unwrap(),
            )
        };
        let refused = |why: &str| {
            let before = rows();
            let shown = json(&get(&ctx, &format!("/api/intents/{id}/session"), &token));
            assert!(
                shown["compact_reason"].as_str().unwrap().contains(why),
                "{shown}"
            );
            let r = post(&ctx, &path, "{}", &token);
            assert_eq!(r.status, 409, "{why}");
            assert!(json(&r)["message"].as_str().unwrap().contains(why));
            assert_eq!(rows(), before, "{why}");
        };
        refused("No hub session");

        runner::enqueue(&hub, &id, 1).unwrap();
        runner::update(&hub, &id, |cur| -> Result<runner::Run, ()> {
            let mut r = cur.unwrap();
            r.state = "running".into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let set = |tokens: u64, extra: serde_json::Value| {
            session_live::update(&hub, &id, |row| {
                row.view = serde_json::json!({"state": "running", "started_at": 1, "agents": [
                    {"id": "main", "name": "Main session", "tokens": tokens, "window": 1_000_000}]});
                for (k, v) in extra.as_object().unwrap() {
                    row.view[k] = v.clone();
                }
            })
            .unwrap();
        };
        set(90_000, serde_json::json!({"finishing": true}));
        refused("finishing");
        set(90_000, serde_json::json!({"rejects": true}));
        refused("does not accept");
        set(39_999, serde_json::json!({}));
        refused("40,000");

        set(90_000, serde_json::json!({}));
        assert_eq!(post(&ctx, &path, r#"{"x":1}"#, &token).status, 400);
        assert_eq!(post(&ctx, &path, "{}", "wrong").status, 401);
        let run = runner::load(&hub, &id).unwrap();
        let r = post(&ctx, &path, "{}", &token);
        assert_eq!(r.status, 200);
        assert_eq!(json(&r)["request"]["state"], "requested");
        assert_eq!(runner::load(&hub, &id).unwrap(), run);
        refused("already requested");

        let later = util::now_ms() + 60_000;
        set(90_000, serde_json::json!({"started_at": later}));
        let shown = json(&get(&ctx, &format!("/api/intents/{id}/session"), &token));
        assert!(shown["request"].is_null(), "an earlier session's: {shown}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC1, AC2, AC8: the route gives each agent's newest token sum while the runner ticks, with
    /// unknown numbers as null, and says why when no hub session runs.
    #[cfg(unix)]
    #[test]
    fn intent_session_shows_growing_transcripts_and_the_reason_without_one() {
        use dtech_aidlc_core::runner_loop::Runner;
        use std::time::{Duration, Instant};
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "session view", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = format!("/api/intents/{id}/session");
        let none = json(&get(&ctx, &path, &token));
        assert!(none["session"].is_null());
        for word in ["terminal", "/context", "/status", "/compact"] {
            assert!(none["reason"].as_str().unwrap().contains(word), "{none}");
        }

        // A fake `claude` that names two subagents and then works until its stdin closes.
        let claude = parent.join("claude-session");
        let task = |id: &str, background: bool| {
            serde_json::json!({"type": "system", "subtype": "task_started", "task_id": id,
                "task_type": "local_agent", "is_backgrounded": background})
        };
        let changed = serde_json::json!({"type": "system", "subtype": "background_tasks_changed",
            "tasks": [{"task_id": "bg", "task_type": "local_agent"}]});
        std::fs::write(
            &claude,
            format!(
                "#!/bin/sh\necho '{}'\necho '{}'\necho '{changed}'\ncat > /dev/null\n",
                task("fg", false),
                task("bg", true)
            ),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let user_home = parent.join("userhome");
        let env = vec![
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("HOME".to_owned(), user_home.display().to_string()),
            (
                "DTECH_AIDLC_FAKE_KEYCHAIN".to_owned(),
                parent.join("keychain").display().to_string(),
            ),
        ];
        let tools = dtech_aidlc_core::spawn::Tools {
            claude,
            gh: parent.join("missing-gh"),
            github_url: "file:///nowhere/".into(),
        };
        let mut runner_loop = Runner::new(hub.clone(), ctx.home.clone(), tools, env);
        runner::enqueue(&hub, &id, 1).unwrap();
        runner_loop.tick(util::now_ms());
        let session = runner::load(&hub, &id).unwrap().unwrap().session.unwrap();
        let project = user_home.join(".claude/projects/p");
        let subagents = project.join(&session).join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let grow = |file: std::path::PathBuf, message: &str, usage: serde_json::Value| {
            let row = serde_json::json!({"type": "assistant",
                "message": {"id": message, "model": "claude-x", "usage": usage}});
            let old = std::fs::read_to_string(&file).unwrap_or_default();
            std::fs::write(file, format!("{old}{row}\n")).unwrap();
        };
        let usage = |n: u64| {
            serde_json::json!({"input_tokens": n, "cache_read_input_tokens": 10,
                "cache_creation_input_tokens": 1})
        };
        let mut tokens_become = |want: serde_json::Value| {
            let t = Instant::now();
            loop {
                runner_loop.tick(util::now_ms());
                let v = json(&get(&ctx, &path, &token));
                let agents = v["session"]["agents"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let got: Vec<_> = agents
                    .iter()
                    .map(|a| serde_json::json!([a["id"], a["tokens"], a["window"]]))
                    .collect();
                if serde_json::Value::from(got.clone()) == want {
                    return v;
                }
                assert!(t.elapsed() < Duration::from_secs(10), "{got:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let main = project.join(format!("{session}.jsonl"));
        grow(main.clone(), "m1", usage(100));
        grow(subagents.join("agent-fg.jsonl"), "f1", usage(200));
        grow(
            subagents.join("agent-bg.jsonl"),
            "b1",
            serde_json::json!({}),
        );
        let v = tokens_become(serde_json::json!([
            ["main", 111, null],
            ["bg", null, null],
            ["fg", 211, null]
        ]));
        assert!(v["reason"].is_null(), "{v}");
        assert!(v["session"]["agents"][0]["elapsed_ms"].is_i64(), "{v}");

        grow(main, "m2", usage(500));
        grow(subagents.join("agent-bg.jsonl"), "b2", usage(300));
        tokens_become(serde_json::json!([
            ["main", 511, null],
            ["bg", 311, null],
            ["fg", 211, null]
        ]));

        runner_loop.shutdown();
        let ended = json(&get(&ctx, &path, &token));
        assert_eq!(ended["session"]["state"], "ended");
        assert!(ended["reason"].is_string());
        assert_eq!(get(&ctx, &path, "wrong").status, 401);
        assert_eq!(get(&ctx, "/api/intents/nope-1/session", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Model: PUT only, the body shape and model checked (400), stored in the intent and shown by
    /// the intent view, `default` clears it, an unknown intent is 404.
    #[test]
    fn intent_model_put_validates_and_persists() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "model", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = format!("/api/intents/{id}/model");
        for bad_body in [r#"{}"#, r#"{"model":1}"#, r#"{"model":"opus","x":1}"#] {
            assert_eq!(put(&ctx, &path, bad_body, &token).status, 400, "{bad_body}");
        }
        let r = put(&ctx, &path, r#"{"model":"not a model"}"#, &token);
        assert_eq!(
            (r.status, json(&r)["field"].clone()),
            (400, serde_json::json!("model"))
        );
        let r = put(&ctx, &path, r#"{"model":"sonnet"}"#, &token);
        assert_eq!(json(&r), serde_json::json!({"id": id, "model": "sonnet"}));
        assert_eq!(intent::state(&hub, &id).unwrap()["model"], "sonnet");
        assert_eq!(
            json(&get(&ctx, &format!("/api/intents/{id}"), &token))["model"],
            "sonnet"
        );
        assert_eq!(
            put(&ctx, &path, r#"{"model":"default"}"#, &token).status,
            200
        );
        assert!(intent::state(&hub, &id).unwrap().get("model").is_none());
        assert_eq!(
            put(
                &ctx,
                "/api/intents/nope-1/model",
                r#"{"model":"opus"}"#,
                &token
            )
            .status,
            404
        );
        assert_eq!(put(&ctx, &path, r#"{"model":"opus"}"#, "wrong").status, 401);
        let g = get(&ctx, &path, &token);
        assert_eq!((g.status, allow(&g)), (405, Some("PUT")));
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- P2c: GitHub method B ----

    #[cfg(unix)]
    const PAT: &str = "github_pat_TEST_SECRET_9876";

    #[cfg(unix)]
    fn pat_item(ctx: &Ctx, parent: &std::path::Path) -> PathBuf {
        let id = dtech_aidlc_core::config::hub_id(&hub_path(ctx), false)
            .unwrap()
            .unwrap();
        parent.join("keychain").join(util::hex(
            format!("dtech-aidlc-hub/{id}\ngithub-pat").as_bytes(),
        ))
    }

    #[cfg(unix)]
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
        let r = put(
            &ctx,
            g,
            &serde_json::json!({"token": PAT}).to_string(),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(!r.body.contains("TEST_SECRET"));
        assert_eq!(
            std::fs::read_to_string(pat_item(&ctx, &parent)).unwrap(),
            PAT
        );
        let v = json(&get(&ctx, g, &token));
        assert_eq!(
            (&v["method"], &v["b"]["set"], &v["b"]["last4"]),
            (
                &serde_json::json!("B"),
                &serde_json::json!(true),
                &serde_json::json!("****9876")
            )
        );
        assert_eq!(
            put(
                &ctx,
                g,
                &serde_json::json!({"token": "github_pat_TEST_SECRET_0000"}).to_string(),
                &token
            )
            .status,
            200
        );
        assert_eq!(put(&ctx, g, r#"{"remove_token":true}"#, &token).status, 200);
        assert!(!pat_item(&ctx, &parent).exists());
        assert_eq!(put(&ctx, g, r#"{"token":"bad token"}"#, &token).status, 400);
        assert_eq!(put(&ctx, g, r#"{"method":"C"}"#, &token).status, 400);
        let lines = &audit_lines(&ctx)[before..];
        let got: Vec<(String, serde_json::Value, serde_json::Value)> = lines
            .iter()
            .map(|l| {
                (
                    l["key"].as_str().unwrap().to_owned(),
                    l["old"].clone(),
                    l["new"].clone(),
                )
            })
            .collect();
        let j = |s: &str| serde_json::json!(s);
        assert_eq!(
            got,
            vec![
                ("method".into(), j("A"), j("B")),
                ("token".into(), serde_json::Value::Null, j("set")),
                ("token".into(), j("set"), j("replaced")),
                ("token".into(), j("set"), j("removed"))
            ]
        );
        let text = audit_text(
            dtech_aidlc_core::audit::Scope::Hub(&hub_path(&ctx)),
            "settings",
        );
        assert!(!text.contains("TEST_SECRET"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `YYYY-MM-DD HH:MM:SS UTC`, as GitHub sends the expiry header, `days` from now plus a minute.
    #[cfg(unix)]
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
        put(
            &ctx,
            g,
            &serde_json::json!({"token": PAT}).to_string(),
            &token,
        );
        for (days, warn) in [(Some(5), true), (Some(30), false), (None, false)] {
            match days {
                Some(d) => std::fs::write(parent.join("gh.expiry"), expiry_in(d)).unwrap(),
                None => {
                    let _ = std::fs::remove_file(parent.join("gh.expiry"));
                }
            }
            let r = post(&ctx, "/api/settings/github/test", "{}", &token);
            assert_eq!(r.status, 200, "{}", r.body);
            assert_eq!(json(&r)["login"], "botuser");
            let b = json(&get(&ctx, g, &token))["b"].clone();
            assert_eq!(
                (&b["expires_in_days"], &b["warn"]),
                (&serde_json::json!(days), &serde_json::json!(warn)),
                "{b}"
            );
            assert_eq!(b["expires_at"].is_null(), days.is_none());
            assert_eq!(b["login"], "botuser");
        }
        // A pasted token is tested but not stored.
        std::fs::write(parent.join("gh.token"), "github_pat_TEST_SECRET_1111").unwrap();
        let r = post(
            &ctx,
            "/api/settings/github/test",
            r#"{"token":"github_pat_TEST_SECRET_1111"}"#,
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            std::fs::read_to_string(pat_item(&ctx, &parent)).unwrap(),
            PAT
        );
        let r = post(&ctx, "/api/settings/github/test", "{}", &token);
        assert_eq!(
            (r.status, json(&r)["message"].as_str()),
            (502, Some("token rejected (401)"))
        );
        assert!(
            !std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/config.json"))
                .unwrap()
                .contains("TEST_SECRET")
        );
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
        assert_eq!(
            (r.status, json(&r)["error"].as_str()),
            (409, Some("no_token"))
        );
        assert_eq!((gh_log(&parent), gh_env_log(&parent)), (log, env_log));
        put(
            &ctx,
            g,
            &serde_json::json!({"token": PAT}).to_string(),
            &token,
        );
        assert_eq!(
            post(&ctx, "/api/settings/repos/check", r#"{"name":"a"}"#, &token).status,
            200
        );
        let last = gh_env_log(&parent).lines().last().unwrap().to_owned();
        assert_eq!(
            last,
            format!(
                "GH_TOKEN-set:yes GH_CONFIG_DIR:{}",
                hub_path(&ctx).join(".dtech-aidlc/gh-b").display()
            )
        );
        // Switch and sign out stay on the machine login.
        assert_eq!(put(&ctx, g, r#"{"switch":"bob"}"#, &token).status, 200);
        assert!(
            gh_env_log(&parent)
                .lines()
                .last()
                .unwrap()
                .starts_with("GH_TOKEN-set:no"),
            "{}",
            gh_env_log(&parent)
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The GitHub B writes are guarded like every write.
    #[test]
    fn github_b_route_guards() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let auth = format!("Authorization: Bearer {token}\r\n");
        for (m, p, b) in [
            ("PUT", "/api/settings/github", r#"{"method":"B"}"#),
            ("POST", "/api/settings/github/test", "{}"),
        ] {
            let cl = format!("Content-Length: {}\r\n", b.len());
            let h = "127.0.0.1:12345";
            assert_eq!(
                request(&ctx, m, p, h, &[ORIGIN, CT, &cl].concat(), b.as_bytes()).status,
                401,
                "{p}"
            );
            assert_eq!(
                request(
                    &ctx,
                    m,
                    p,
                    h,
                    &[&auth, "Origin: http://evil\r\n", CT, &cl].concat(),
                    b.as_bytes()
                )
                .status,
                403,
                "{p}"
            );
            assert_eq!(
                request(
                    &ctx,
                    m,
                    p,
                    "localhost:12345",
                    &[&auth, ORIGIN, CT, &cl].concat(),
                    b.as_bytes()
                )
                .status,
                421,
                "{p}"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC24, in one test because the flow is process-wide: start, 409 while waiting, done with one
    /// `account` audit line, a failed login, the timeout, cancel; gh never outlives a case.
    /// The login statics are process-wide: the login tests run one at a time.
    #[cfg(unix)]
    static SIGN_IN_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    #[test]
    fn github_device_login_flow() {
        let _g = SIGN_IN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let fake = parent.join("fakebin/gh").display().to_string();
        let none_left = || {
            let o = std::process::Command::new("pgrep")
                .args(["-f", &fake])
                .output()
                .unwrap();
            assert!(
                String::from_utf8_lossy(&o.stdout).trim().is_empty(),
                "gh still running: {}",
                String::from_utf8_lossy(&o.stdout)
            );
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
        assert_eq!(
            request(
                &ctx,
                "POST",
                l,
                "127.0.0.1:12345",
                &[ORIGIN, CT, cl].concat(),
                b"{}"
            )
            .status,
            401
        );
        let auth = format!("Authorization: Bearer {token}\r\n");
        assert_eq!(
            request(
                &ctx,
                "POST",
                l,
                "127.0.0.1:12345",
                &[&auth, "Origin: http://evil\r\n", CT, cl].concat(),
                b"{}"
            )
            .status,
            403
        );
        assert_eq!(
            request(&ctx, "DELETE", l, "127.0.0.1:12345", &auth, b"").status,
            403
        );
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        // 1. Success: waiting, 409, done, one audit line alice -> bob.
        let before = audit_lines(&ctx).len();
        let v = json(&post(&ctx, l, "{}", &token));
        assert_eq!(
            (&v["state"], &v["code"], &v["url"]),
            (
                &serde_json::json!("waiting"),
                &serde_json::json!("AB12-CD34"),
                &serde_json::json!("https://github.com/login/device")
            )
        );
        let r = post(&ctx, l, "{}", &token);
        assert_eq!(
            (
                r.status,
                json(&r)["error"].as_str(),
                json(&r)["code"].as_str()
            ),
            (409, Some("sign_in_running"), Some("AB12-CD34"))
        );
        wait_for("done");
        wait_for("done");
        let lines = &audit_lines(&ctx)[before..];
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            (&lines[0]["key"], &lines[0]["old"], &lines[0]["new"]),
            (
                &serde_json::json!("account"),
                &serde_json::json!("alice"),
                &serde_json::json!("bob")
            )
        );
        none_left();
        // 2. gh exits 1.
        std::fs::remove_file(parent.join("gh.active")).unwrap();
        std::fs::write(parent.join("gh.login.exit"), "1").unwrap();
        assert_eq!(post(&ctx, l, "{}", &token).status, 200);
        let v = wait_for("error");
        assert_eq!(v["message"], "fake: login failed");
        none_left();
        // 3. The timeout leg lives in core (`device_login_timeout_kills_gh`) with the timeout logic.
        // 4. Cancel (gh waits, so the flow is still running).
        std::fs::write(parent.join("gh.login.exit"), "0").unwrap();
        std::fs::write(parent.join("gh.login.delay"), "10").unwrap();
        assert_eq!(post(&ctx, l, "{}", &token).status, 200);
        let r = request(
            &ctx,
            "DELETE",
            l,
            "127.0.0.1:12345",
            &[&auth, ORIGIN].concat(),
            b"",
        );
        assert_eq!((r.status, json(&r)["state"].as_str()), (200, Some("idle")));
        none_left();
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        assert_eq!(audit_lines(&ctx).len(), before + 1);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn ai_test_takes_one_value_to_try() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let test = |body: &str| post(&ctx, "/api/settings/ai/test", body, &token);
        for bad in [
            r#"{"profile":"machine","try":{}}"#,
            r#"{"profile":"machine","try":"max"}"#,
            r#"{"profile":"machine","try":{"reasoning":"max","top_p":1}}"#,
            r#"{"profile":"machine","value":1}"#,
        ] {
            assert_eq!(test(bad).status, 400, "{bad}");
        }
        #[cfg(unix)]
        {
            // Refused before any call.
            let r = test(r#"{"profile":"machine","try":{"reasoning":"extreme"}}"#);
            assert_eq!(r.status, 409);
            assert!(json(&r)["message"].as_str().unwrap().contains("xhigh"));
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC23: the page saves the profile without its marks, and a refusal is a sentence.
    #[test]
    fn page_save_keeps_image_marks() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let save = |body: &str| put(&ctx, "/api/settings/ai", body, &token);
        let marks = || {
            let cfg = dtech_aidlc_core::config::load(&hub).unwrap();
            cfg["ai"]["profiles"]["p"]["image_marks"].clone()
        };
        let r = save(r#"{"profile":{"name":"p","kind":"machine","image_marks":{"opus":"no"}}}"#);
        assert_eq!(r.status, 200, "{}", r.body);
        let row = |r: &Response| json(r)["profiles"][1].clone();
        assert_eq!(row(&r)["images"][1]["model"], "opus", "{}", r.body);
        assert_eq!(row(&r)["images"][1]["source"], "person");
        let stored = marks();
        let r = save(r#"{"profile":{"name":"p","kind":"machine","reasoning":"max"}}"#);
        assert_eq!((r.status, marks()), (200, stored));
        assert_eq!(row(&r)["options"], serde_json::json!({"reasoning": "max"}));
        let r = save(r#"{"profile":{"name":"p","kind":"machine","temperature":1}}"#);
        assert_eq!(r.status, 400);
        assert!(json(&r)["message"].as_str().unwrap().contains("not known"));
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
        let secrets = [
            "ghp_TESTSECRET0000000000001",
            "sk-TESTSECRET000000000002",
            "bt-TESTSECRET0000000003",
        ];
        github::set_method(&hub, "B", dtech_aidlc_core::audit::Via::Cli).unwrap();
        github::set_token(&hub, &kc, secrets[0], dtech_aidlc_core::audit::Via::Cli).unwrap();
        ai::upsert_profile(
            &hub,
            "apikey",
            &serde_json::json!({"kind": "apikey"}),
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
        let ep = serde_json::json!({"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}});
        ai::upsert_profile(&hub, "corpb", &ep, dtech_aidlc_core::audit::Via::Cli).unwrap();
        ai::set_key(
            &hub,
            &kc,
            "apikey",
            secrets[1],
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
        ai::set_key(
            &hub,
            &kc,
            "corpb",
            secrets[2],
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
        let claude = parent.join("fakebin/fake-claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(
            &claude,
            include_str!("../../../../tests/fixtures/fake-claude.sh")
                .replace("__DIR__", &parent.display().to_string()),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(parent.join("fake.mode"), "probe-env").unwrap();
        ctx.tools.claude = claude;
        assert!(ctx.tools.claude.starts_with(&parent) && ctx.tools.gh.starts_with(&parent));
        ctx.base_env.push(("PATH".into(), "/usr/bin:/bin".into()));
        let mut bodies = String::new();
        for p in ["apikey", "corpb"] {
            let r = post(
                &ctx,
                "/api/settings/ai/test",
                &format!(r#"{{"profile":"{p}"}}"#),
                &token,
            );
            assert!(
                r.status == 200 && r.body.contains("GH_TOKEN=…0001"),
                "{p}: {} {}",
                r.status,
                r.body
            );
            bodies += &r.body;
        }
        for s in secrets {
            assert!(!bodies.contains(s), "{s} in: {bodies}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `(response, elapsed)` of one call.
    #[cfg(unix)]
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
        let _g = SIGN_IN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let delete = || {
            request(
                &ctx,
                "DELETE",
                l,
                "127.0.0.1:12345",
                &[&auth, ORIGIN].concat(),
                b"",
            )
        };
        delete();
        std::fs::write(parent.join("gh.login.predelay"), "1").unwrap();
        std::thread::scope(|s| {
            let a = s.spawn(|| post(&ctx, l, "{}", &token));
            std::thread::sleep(Duration::from_millis(300));
            let (r, e) = timed(|| get(&ctx, l, &token));
            assert!(
                e < Duration::from_secs(1),
                "GET login took {e:?}: {}",
                r.body
            );
            assert_eq!(json(&r)["state"], "idle");
            assert!(!a.is_finished());
            let (r, e) = timed(|| get(&ctx, "/api/settings/github", &token));
            assert!(
                e < Duration::from_secs(1) && r.status == 200,
                "GET github took {e:?}: {}",
                r.body
            );
            assert!(!a.is_finished());
            let (r, e) = timed(|| post(&ctx, l, "{}", &token));
            assert!(
                e < Duration::from_secs(1),
                "second POST took {e:?}: {}",
                r.body
            );
            assert_eq!(
                (r.status, json(&r)["error"].as_str()),
                (409, Some("sign_in_running"))
            );
            assert!(!a.is_finished());
            let r = a.join().unwrap();
            assert_eq!(
                (r.status, json(&r)["code"].as_str()),
                (200, Some("AB12-CD34")),
                "{}",
                r.body
            );
        });
        assert_eq!(delete().status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC5b: a DELETE while the start is in flight cancels it; gh is killed before it ends.
    #[cfg(unix)]
    #[test]
    fn login_delete_cancels_start() {
        let _g = SIGN_IN_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, parent, token) = fixture_gh();
        let l = "/api/settings/github/login";
        let auth = format!("Authorization: Bearer {token}\r\n");
        let delete = || {
            request(
                &ctx,
                "DELETE",
                l,
                "127.0.0.1:12345",
                &[&auth, ORIGIN].concat(),
                b"",
            )
        };
        delete();
        for (f, v) in [
            ("gh.login.predelay", "2"),
            ("gh.login.delay", "1"),
            ("gh.login.exit", "0"),
        ] {
            std::fs::write(parent.join(f), v).unwrap();
        }
        std::thread::scope(|s| {
            let a = s.spawn(|| post(&ctx, l, "{}", &token));
            std::thread::sleep(Duration::from_millis(300));
            let (r, e) = timed(delete);
            assert!(
                e < Duration::from_secs(1) && r.status == 200,
                "DELETE took {e:?}: {} {}",
                r.status,
                r.body
            );
            let r = a.join().unwrap();
            assert_eq!(
                (r.status, json(&r)["error"].as_str()),
                (409, Some("sign_in_cancelled")),
                "{}",
                r.body
            );
        });
        assert_eq!(json(&get(&ctx, l, &token))["state"], "idle");
        let t = Instant::now();
        while parent.join("gh.active").exists() {
            assert!(t.elapsed() < Duration::from_secs(2), "gh still signing in");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(delete().status, 200);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// `git -c user… -C <dir> <args>`, asserted; trimmed stdout.
    fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
        let args: Vec<String> = args
            .iter()
            .map(|a| a.strip_prefix(r"\\?\").unwrap_or(a).replace('\\', "/"))
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-C",
            ])
            .arg(dtech_aidlc_core::util::git_path(dir))
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// Hub repos with `file://` remotes (`remotes/acme/<name>.git`) holding `files`, and their base
    /// clones under `<hub>/.dtech-aidlc/repos/`. Returns each repo's `origin/main` sha.
    fn ext_repos(
        ctx: &Ctx,
        parent: &std::path::Path,
        repos: &[(&str, &[(&str, &str)])],
    ) -> Vec<String> {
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
            git_in(
                parent,
                &[
                    "clone",
                    "-q",
                    "--bare",
                    &dtech_aidlc_core::util::git_path(&seed).to_string_lossy(),
                    &dtech_aidlc_core::util::git_path(&bare).to_string_lossy(),
                ],
            );
            dtech_aidlc_core::repos::add_hub(&hub, &serde_json::json!({"name": name, "github": format!("acme/{name}"), "description": "r"}), dtech_aidlc_core::audit::Via::Cli).unwrap();
            let r = dtech_aidlc_core::repos::load_hub(&hub)
                .unwrap()
                .into_iter()
                .find(|r| r.name == *name)
                .unwrap();
            let clone =
                dtech_aidlc_core::worktree::ensure_clone(&hub, &r, &ctx.tools.github_url, &[])
                    .unwrap();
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
        hub_file(
            &ctx,
            ".dtech-aidlc/templates/design.md",
            "## Hub notes\nh\n",
        );
        hub_file(&ctx, ".dtech-aidlc/templates/plan.md", "## Extra\nh\n");
        let shas = ext_repos(
            &ctx,
            &parent,
            &[
                (
                    "a",
                    &[(".dtech-aidlc/templates/design.md", "## A notes\na\n")],
                ),
                (
                    "b",
                    &[
                        (
                            ".dtech-aidlc/agents/dtech-aidlc-designer.md",
                            "Be careful.\n",
                        ),
                        (".dtech-aidlc/templates/plan.md", "## extra\nb\n"),
                    ],
                ),
            ],
        );
        let r = get(&ctx, "/api/extensions", &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        assert_eq!(v["mode"], "hub");
        assert_eq!(
            v["repos"],
            serde_json::json!([
                {"name": "a", "source": "origin/main", "base": shas[0], "error": null},
                {"name": "b", "source": "origin/main", "base": shas[1], "error": null},
            ])
        );
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.iter().filter(|i| i["kind"] == "agent").count(), 7);
        assert_eq!(items.iter().filter(|i| i["kind"] == "template").count(), 6);
        let item = |k: &str, n: &str| {
            items
                .iter()
                .find(|i| i["kind"] == k && i["name"] == n)
                .unwrap()
                .clone()
        };
        let design = item("template", "design");
        assert_eq!(
            (
                &design["hub"]["present"],
                &design["repos"]["a"]["present"],
                &design["repos"]["b"]["present"]
            ),
            (&true.into(), &true.into(), &false.into())
        );
        assert_eq!(design["conflict"], false);
        assert_eq!(
            item("template", "plan")["conflict"],
            true,
            "hub ## Extra vs repo b ## extra"
        );
        assert_eq!(
            item("agent", "dtech-aidlc-designer")["repos"]["b"]["present"],
            true
        );
        assert_eq!(
            item("agent", "dtech-aidlc-designer")["hub"]["present"],
            false
        );
        assert_eq!(v["audit"], serde_json::json!([]));
        let d = json(&get(&ctx, "/api/extensions/template/design", &token));
        assert_eq!(
            (&d["kind"], &d["name"], &d["path"]),
            (
                &"template".into(),
                &"design".into(),
                &".dtech-aidlc/templates/design.md".into()
            )
        );
        assert!(d["standard"].as_str().unwrap().contains("## "), "{d}");
        assert_eq!(d["hub"]["text"], "## Hub notes\nh\n");
        assert_eq!(
            (
                &d["repos"][0]["source"],
                &d["repos"][0]["base"],
                &d["repos"][0]["text"]
            ),
            (
                &"origin/main".into(),
                &shas[0].clone().into(),
                &"## A notes\na\n".into()
            )
        );
        assert_eq!(d["errors"], serde_json::json!([]));
        let pa = d["preview"]["a"].as_str().unwrap();
        assert!(
            pa.contains("<!-- hub layer · ")
                && pa.contains("Hub notes")
                && pa.contains(&format!("<!-- repo layer · a @ {} · ", &shas[0][..7]))
                && pa.contains("A notes"),
            "{pa}"
        );
        assert!(!d["preview"]["-"].as_str().unwrap().contains("A notes"));
        let d = json(&get(&ctx, "/api/extensions/template/plan", &token));
        assert!(
            d["errors"][0]
                .as_str()
                .unwrap()
                .starts_with("duplicate template heading: ## Extra"),
            "{d}"
        );
        assert_eq!(get(&ctx, "/api/extensions/agent/evil", &token).status, 404);
        assert_eq!(
            get(&ctx, "/api/extensions/skill/design", &token).status,
            404
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC17 (GET half): Mode 1 lists the registered roots from their working copy.
    #[test]
    fn extensions_mode1_read_only() {
        let (ctx, parent, token) = fixture(&["p"]);
        std::fs::create_dir_all(parent.join("p/.dtech-aidlc/templates")).unwrap();
        std::fs::write(
            parent.join("p/.dtech-aidlc/templates/design.md"),
            "## P notes\np\n",
        )
        .unwrap();
        let r = request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"");
        assert_eq!(
            (r.status, r.content_type.as_str()),
            (200, "text/html; charset=utf-8")
        );
        assert_eq!(
            request(&ctx, "GET", "/board/extensions", "127.0.0.1:12345", "", b"").status,
            404
        );
        let v = json(&get(&ctx, "/api/extensions", &token));
        assert_eq!(
            (&v["mode"], &v["hub"]),
            (&"repo".into(), &serde_json::Value::Null)
        );
        assert_eq!(
            v["repos"],
            serde_json::json!([{"name": "p", "source": "working-copy", "base": null, "error": null}])
        );
        let design = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == "design")
            .unwrap()
            .clone();
        assert_eq!(
            (&design["hub"], &design["repos"]["p"]["present"]),
            (&serde_json::Value::Null, &true.into())
        );
        let d = json(&get(&ctx, "/api/extensions/template/design", &token));
        assert!(
            d["preview"]["p"].as_str().unwrap().contains("P notes"),
            "{d}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC21: approved stage rows carry the recorded revisions; the badge route previews them.
    #[test]
    fn intent_stage_extensions_route() {
        let (ctx, parent, token) = fixture_hub(&[]);
        hub_file(
            &ctx,
            ".dtech-aidlc/agents/dtech-aidlc-planner.md",
            "Plan carefully.\n",
        );
        let id = intent_at(&ctx, "badges", "design");
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        let rows = v["stages"].as_array().unwrap();
        let plan = rows.iter().find(|r| r["stage"] == "plan").unwrap();
        assert!(
            plan["extensions"]["hub"].is_string() && plan["extensions"]["repo"].is_null(),
            "{plan}"
        );
        assert_eq!(plan["ext_stale"], serde_json::Value::Null);
        let test = rows.iter().find(|r| r["stage"] == "test").unwrap();
        assert_eq!(
            (&test["extensions"], &test["ext_stale"]),
            (&serde_json::Value::Null, &serde_json::Value::Null)
        );
        let r = get(&ctx, &format!("/api/intents/{id}/extensions/plan"), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let b = json(&r);
        assert!(
            b["current"]["preview"]
                .as_str()
                .unwrap()
                .contains("Plan carefully."),
            "{b}"
        );
        assert_eq!(b["changed"], false);
        assert_eq!(
            get(&ctx, &format!("/api/intents/{id}/extensions/nope"), &token).status,
            404
        );
        assert_eq!(
            get(&ctx, "/api/intents/missing-id/extensions/plan", &token).status,
            404
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC13f (http half): an invalid hub template still lets the intent page load.
    #[test]
    fn intent_get_extension_error() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let hub = hub_path(&ctx);
        let id = intent::start(&hub, "cli", "bad ext", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let std_heading = stages::get("plan").unwrap().headings()[0];
        hub_file(
            &ctx,
            ".dtech-aidlc/templates/plan.md",
            &format!("## {}\nx\n", std_heading.to_lowercase()),
        );
        let r = get(&ctx, &format!("/api/intents/{id}"), &token);
        assert_eq!(r.status, 200, "{}", r.body);
        let e = json(&r)["extension_error"].as_str().unwrap().to_owned();
        assert!(
            e.starts_with("extensions invalid:") && e.contains("templates/plan.md"),
            "{e}"
        );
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
        listing(&hub_path(ctx).join(".dtech-aidlc"))
            .into_iter()
            .map(|p| {
                let b = if p.is_file() {
                    Some(std::fs::read(&p).unwrap())
                } else {
                    None
                };
                (p, b)
            })
            .collect()
    }

    fn ext_audit(ctx: &Ctx) -> Vec<serde_json::Value> {
        audit_of(
            dtech_aidlc_core::audit::Scope::Hub(&hub_path(ctx)),
            "extensions",
        )
    }

    /// One raw request over a real socket to a hub server; the whole reply.
    fn over_socket(
        ctx: &Ctx,
        _parent: &std::path::Path,
        path: &str,
        body: &str,
        token: &str,
    ) -> String {
        let port = spawn_server(ctx);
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
        let r = request(
            &ctx,
            "PUT",
            DESIGN_PUT,
            "127.0.0.1:12345",
            &format!("{ORIGIN}{CT}{len}"),
            body.as_bytes(),
        );
        assert_eq!(
            (r.status, json(&r)),
            (401, serde_json::json!({"error": "unauthorized"}))
        );
        let auth = format!("Authorization: Bearer {token}\r\n");
        let r = request(
            &ctx,
            "PUT",
            DESIGN_PUT,
            "127.0.0.1:12345",
            &format!("{auth}Origin: http://evil.example\r\n{CT}{len}"),
            body.as_bytes(),
        );
        assert_eq!(
            (r.status, json(&r)),
            (403, serde_json::json!({"error": "origin_rejected"}))
        );
        let r = request(
            &ctx,
            "PUT",
            DESIGN_PUT,
            "localhost:12345",
            &format!("{auth}{ORIGIN}{CT}{len}"),
            body.as_bytes(),
        );
        assert_eq!(
            (r.status, json(&r)),
            (421, serde_json::json!({"error": "host_rejected"}))
        );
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
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("preamble\n## Extra\nx\n", Some(&rev), None),
            &token,
        );
        assert_eq!(r.status, 400, "{}", r.body);
        let v = json(&r);
        assert_eq!(v["error"], "extension_invalid");
        assert!(
            v["errors"][0]
                .as_str()
                .unwrap()
                .contains("content before its first ## heading"),
            "{v}"
        );
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## x\n", Some(&rev), Some(true)),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["errors"].as_array().unwrap().is_empty()),
            (200, false),
            "empty section, dry run"
        );
        for body in [
            r###"{"content":"## A\nx\n"}"###,
            r#"{"content":1,"revision":null}"#,
            r#"{"content":"x","revision":1}"#,
            r#"{"content":"x","revision":null,"dry_run":"yes"}"#,
            r#"{"content":"x","revision":null,"extra":1}"#,
        ] {
            let r = put(&ctx, DESIGN_PUT, body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (400, serde_json::json!({"error": "bad_request"})),
                "{body}"
            );
        }
        assert_eq!(hub_tree(&ctx), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19c and AC18: a dry run writes nothing; the real PUT writes, audits once, and
    /// `GET /api/extensions` shows that revision first.
    #[test]
    fn ext_put_writes_and_audits() {
        let (ctx, parent, token) = fixture_hub(&[]);
        ext_repos(
            &ctx,
            &parent,
            &[(
                "a",
                &[(".dtech-aidlc/templates/design.md", "## Extra\na\n")],
            )],
        );
        let before = hub_tree(&ctx);
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## EXTRA\nh\n", None, Some(true)),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        assert!(
            v["errors"][0]
                .as_str()
                .unwrap()
                .starts_with("duplicate template heading: ## EXTRA in hub "),
            "{v}"
        );
        assert_eq!(hub_tree(&ctx), before, "dry run writes nothing");
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## Hub only\nh\n", None, Some(true)),
            &token,
        );
        let v = json(&r);
        assert_eq!((r.status, &v["errors"]), (200, &serde_json::json!([])));
        assert!(
            v["preview"]["a"].as_str().unwrap().contains("Hub only"),
            "{v}"
        );
        assert_eq!(hub_tree(&ctx), before);
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## Hub only\nh\n", None, None),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let v = json(&r);
        let rev = dtech_aidlc_core::util::fingerprint(b"## Hub only\nh\n");
        assert_eq!(
            (
                &v["layer"],
                &v["kind"],
                &v["name"],
                &v["path"],
                &v["revision"]
            ),
            (
                &"hub".into(),
                &"template".into(),
                &"design".into(),
                &".dtech-aidlc/templates/design.md".into(),
                &rev.clone().into()
            )
        );
        assert_eq!(
            std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/templates/design.md"))
                .unwrap(),
            "## Hub only\nh\n"
        );
        let audit = ext_audit(&ctx);
        assert_eq!(audit.len(), 1);
        let mut keys: Vec<&str> = audit[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            ["actor", "at", "kind", "layer", "name", "revision", "via"]
        );
        assert_eq!(
            (
                &audit[0]["layer"],
                &audit[0]["actor"],
                &audit[0]["revision"]
            ),
            (&"hub".into(), &"local".into(), &rev.clone().into())
        );
        assert_eq!(audit[0]["via"], "board");
        assert_eq!(
            json(&get(&ctx, "/api/extensions", &token))["audit"][0]["revision"],
            rev.as_str()
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19d: the repo layer is read-only here; the base clone and a worktree stay clean.
    #[test]
    fn ext_put_repo_refused() {
        let (ctx, parent, token) = fixture_hub(&[]);
        ext_repos(&ctx, &parent, &[("a", &[])]);
        let clone = hub_path(&ctx).join(".dtech-aidlc/repos/a");
        let wt = hub_path(&ctx).join(".dtech-aidlc/worktrees/x/a");
        git_in(
            &clone,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "aidlc/x",
                wt.to_str().unwrap(),
            ],
        );
        let before = hub_tree(&ctx);
        let r = put(
            &ctx,
            "/api/extensions/repo/template/design",
            &ext_body("## Extra\nx\n", None, None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)),
            (403, serde_json::json!({"error": "repo_layer_read_only"}))
        );
        assert_eq!(git_in(&clone, &["status", "--porcelain"]), "");
        assert_eq!(git_in(&wt, &["status", "--porcelain"]), "");
        assert_eq!(hub_tree(&ctx), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19e: unknown names, encoded slashes and extra segments never reach the disk; a
    /// symlinked `templates` dir is refused. P2d AC17 PUT half: Mode 1 has no PUT route.
    #[cfg(unix)]
    #[test]
    fn ext_put_paths() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let before = hub_tree(&ctx);
        let body = ext_body("## Extra\nx\n", None, None);
        for p in [
            "/api/extensions/hub/skill/x",
            "/api/extensions/hub/agent/evil",
            "/api/extensions/hub/agent/..%2F..%2Fconfig",
        ] {
            let r = put(&ctx, p, &body, &token);
            assert_eq!(
                (r.status, json(&r)),
                (404, serde_json::json!({"error": "not_found"})),
                "{p}"
            );
        }
        let r = put(
            &ctx,
            "/api/extensions/hub/template/../config",
            &body,
            &token,
        );
        assert_eq!(
            (r.status, json(&r)),
            (404, serde_json::json!({"error": "not_found"}))
        );
        assert_eq!(hub_tree(&ctx), before);
        assert!(ext_audit(&ctx).is_empty());
        #[cfg(unix)]
        {
            let outside = parent.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, hub_path(&ctx).join(".dtech-aidlc/templates"))
                .unwrap();
            let r = put(&ctx, DESIGN_PUT, &body, &token);
            assert_eq!(r.status, 409, "{}", r.body);
            assert_eq!(json(&r)["error"], "extension_unsafe");
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
            assert!(ext_audit(&ctx).is_empty());
            // A symlinked target file is refused too.
            std::fs::remove_file(hub_path(&ctx).join(".dtech-aidlc/templates")).unwrap();
            hub_file(&ctx, ".dtech-aidlc/notes.md", "n\n");
            std::fs::create_dir_all(hub_path(&ctx).join(".dtech-aidlc/agents")).unwrap();
            std::os::unix::fs::symlink(
                hub_path(&ctx).join(".dtech-aidlc/notes.md"),
                hub_path(&ctx).join(".dtech-aidlc/agents/dtech-aidlc-planner.md"),
            )
            .unwrap();
            let rev = dtech_aidlc_core::util::fingerprint(b"n\n");
            let r = put(
                &ctx,
                "/api/extensions/hub/agent/dtech-aidlc-planner",
                &ext_body("Be brief.\n", Some(&rev), None),
                &token,
            );
            assert_eq!(
                (r.status, json(&r)["error"].clone()),
                (409, "extension_unsafe".into()),
                "{}",
                r.body
            );
            assert_eq!(
                std::fs::read_to_string(hub_path(&ctx).join(".dtech-aidlc/notes.md")).unwrap(),
                "n\n"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
        // Mode 1: 404, nothing written.
        let (m1, parent, token) = fixture(&["p"]);
        let before = listing(&parent);
        let r = put(
            &m1,
            "/api/extensions/hub/agent/dtech-aidlc-planner",
            &body,
            &token,
        );
        assert_eq!(
            (r.status, json(&r)),
            (404, serde_json::json!({"error": "not_found"}))
        );
        assert_eq!(listing(&parent), before);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d AC19f: the 32 KiB content cap, a stale revision,
    /// and an empty content that deletes and audits `revision: null`.
    #[test]
    fn ext_put_caps_and_revision() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let before = hub_tree(&ctx);
        let big = ext_body(
            &format!("## Extra\n{}\n", "x".repeat(33 * 1024)),
            None,
            None,
        );
        let out = over_socket(&ctx, &parent, DESIGN_PUT, &big, &token);
        assert!(
            out.starts_with("HTTP/1.1 400 ")
                && out.contains(r#"{"error":"invalid_field","field":"content"}"#),
            "{out}"
        );
        assert_eq!(hub_tree(&ctx), before);
        // A 20 KiB content is read in full over the socket and saved.
        let ok = format!("## Extra\n{}\n", "y".repeat(20 * 1024));
        let out = over_socket(
            &ctx,
            &parent,
            DESIGN_PUT,
            &ext_body(&ok, None, None),
            &token,
        );
        assert!(
            out.starts_with("HTTP/1.1 200 "),
            "{}",
            &out[..out.len().min(300)]
        );
        let rev = dtech_aidlc_core::util::fingerprint(ok.as_bytes());
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## Other\nz\n", None, None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "stale_revision".into())
        );
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("## Other\nz\n", Some("fnv1a64:0000000000000000:1"), None),
            &token,
        );
        assert_eq!(
            (r.status, json(&r)["error"].clone()),
            (409, "stale_revision".into())
        );
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body("  \n", Some(&rev), None),
            &token,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(json(&r)["revision"], serde_json::Value::Null);
        assert!(!hub_path(&ctx)
            .join(".dtech-aidlc/templates/design.md")
            .exists());
        let audit = ext_audit(&ctx);
        assert_eq!(
            (audit.len(), &audit[1]["revision"]),
            (2, &serde_json::Value::Null)
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// P2d D8: the client bundle is served from `/pkg` (no query), and the Extensions view root is
    /// rendered at `/extensions` (Mode 1) and `/board/extensions` (hub).
    #[test]
    fn ext_js_served_and_csp_safe() {
        let (ctx, parent, _) = fixture(&[]);
        #[cfg(site_embedded)]
        {
            let r = request(
                &ctx,
                "GET",
                "/pkg/dtech-aidlc-web.js",
                "127.0.0.1:12345",
                "",
                b"",
            );
            assert_eq!(
                (r.status, r.content_type.as_str()),
                (200, "text/javascript; charset=utf-8")
            );
        }
        assert_eq!(
            request(&ctx, "GET", "/pkg/x.js?x=1", "127.0.0.1:12345", "", b"").status,
            404
        );
        assert!(
            request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"")
                .body
                .contains("<main id=\"view-extensions\"")
        );
        let (hub, parent2, _) = fixture_hub(&[]);
        assert!(
            request(&hub, "GET", "/board/extensions", "127.0.0.1:12345", "", b"")
                .body
                .contains("<main id=\"view-extensions\"")
        );
        std::fs::remove_dir_all(parent).unwrap();
        std::fs::remove_dir_all(parent2).unwrap();
    }

    /// AC11 (R11): the toolbar holds the layer context and the wizard; the tree groups the items
    /// with counts, marks the selection with `aria-current` and flags a conflict.
    #[test]
    fn ext_page_v4_tree() {
        use crate::app::{extensions::ExtensionsPage, render, Mode};
        use leptos::prelude::*;
        let page = |mode, conflict: bool| {
            render(mode, move || {
                let (mut list, detail) = ext_fixture();
                list["items"][1]["conflict"] = serde_json::json!(conflict);
                let (selected, saved, reload) = (
                    RwSignal::new(("template".to_owned(), "design".to_owned())),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <ExtensionsPage list detail selected saved reload/> }
            })
        };
        let hub = page(Mode::Hub, true);
        for s in [
            ">Agents 1<",
            ">Templates 1<",
            "Hub layer",
            "class=\"tree",
            "badge warn plain",
            ">conflict<",
        ] {
            assert!(hub.contains(s), "{s} in {hub}");
        }
        assert!(hub.find(">Agents 1<") < hub.find(">Templates 1<"));
        assert_eq!(hub.matches("aria-current=\"true\"").count(), 1, "{hub}");
        let current = &hub[hub.find("aria-current=\"true\"").unwrap()..];
        let current = &current[..current.find("</button>").unwrap()];
        assert!(current.contains(">design<"), "{current}");
        let m1 = page(Mode::Repo, false);
        assert!(
            m1.contains(">Agents 1<") && m1.contains(">Templates 1<"),
            "{m1}"
        );
        assert!(
            !m1.contains("conflict") && !m1.contains("id=\"ext-tab-hub\""),
            "{m1}"
        );
    }

    /// AC32 (R5): a file whose layers conflict is marked in the list and in the phone's select.
    #[test]
    fn ext_conflict_is_marked_in_list_and_select() {
        use crate::app::{extensions::ExtensionsPage, render, Mode};
        use leptos::prelude::*;
        let html = render(Mode::Hub, || {
            let (mut list, detail) = ext_fixture();
            list["items"][0]["conflict"] = serde_json::json!(true);
            let (selected, saved, reload) = (
                RwSignal::new(("template".to_owned(), "design".to_owned())),
                RwSignal::new(String::new()),
                RwSignal::new(0),
            );
            view! { <ExtensionsPage list detail selected saved reload/> }
        });
        assert_eq!(html.matches(">conflict</span>").count(), 1, "{html}");
        assert!(html.contains(">design · H · conflict</option>"), "{html}");
        assert!(html.contains(">dtech-aidlc-designer</option>"), "{html}");
    }

    /// AC32, R5: the Standard and Hub tabs show the hub's resolved brief, the Repo tab the chosen
    /// repo's; the chosen repo stays while the tab changes, and only the Repo tab offers it.
    #[test]
    fn ext_brief_follows_the_tab_and_keeps_the_repo() {
        use crate::app::{
            extensions::{ExtensionsPage, Place},
            render, Mode,
        };
        use leptos::prelude::*;
        let page = |layer: &'static str| {
            render(Mode::Hub, move || {
                let (mut list, mut detail) = ext_fixture();
                list["repos"] = serde_json::json!([{"name": "a"}, {"name": "b"}]);
                detail["preview"] =
                    serde_json::json!({"-": "hub brief", "a": "brief of a", "b": "brief of b"});
                let (selected, saved, reload) = (
                    RwSignal::new(("template".to_owned(), "design".to_owned())),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                let place = Place::new(Mode::Hub);
                place.repo.set("b".to_owned());
                place.layer.set(layer);
                view! { <ExtensionsPage list detail selected saved reload place/> }
            })
        };
        for (layer, brief, hides_repo) in [
            ("standard", ">hub brief</span>", true),
            ("hub", ">hub brief</span>", true),
            ("repo", ">brief of b</span>", false),
        ] {
            let html = page(layer);
            assert!(html.contains(brief), "{layer}: {html}");
            assert!(html.contains("R repo (b)"), "{layer}: {html}");
            let select = html.find("id=\"ext-repo\"").expect("the repo select");
            // The tag around the select's own row.
            let pane = html[..select].rsplit("<div").nth(1).unwrap();
            let pane = &pane[..pane.find('>').unwrap()];
            assert_eq!(pane.contains("hidden"), hides_repo, "{layer}: {pane}");
        }
    }

    /// AC11/AC16 (R11): the editor card shows the layer tabs, path, rev chip and validation footer
    /// in a hub; Mode 1 selects the read-only Repo tab with a Copy path button and nothing to save.
    #[test]
    fn ext_page_v4_editor_card() {
        use crate::app::{extensions::ExtensionsPage, render, Mode};
        use leptos::prelude::*;
        let page = |mode| {
            render(mode, || {
                let (list, detail) = ext_fixture();
                let (selected, saved, reload) = (
                    RwSignal::new(("template".to_owned(), "design".to_owned())),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <ExtensionsPage list detail selected saved reload/> }
            })
        };
        let hub = page(Mode::Hub);
        for s in [
            "role=\"tablist\"",
            ">Standard<",
            ">Hub<",
            ">Repo<",
            "aria-label=\"Hub layer, editable\"",
            "aria-label=\"Repo layer, read-only\"",
            ".dtech-aidlc/templates/design.md",
            "class=\"chip",
            ">rev 0123456789<",
            "Save hub layer",
            "No validation errors",
            "class=\"badge ok",
        ] {
            assert!(hub.contains(s), "{s} in {hub}");
        }
        let selected_tab = &hub[..hub.find("aria-selected=\"true\"").unwrap()];
        assert!(
            selected_tab.rfind("id=\"ext-tab-hub\"")
                > selected_tab.rfind("id=\"ext-tab-standard\""),
            "the Hub tab starts selected: {hub}"
        );
        let m1 = page(Mode::Repo);
        for s in [
            "read-only in Mode 1",
            ">Copy path<",
            "aria-label=\"Copy path .dtech-aidlc/templates/design.md\"",
            "in the repo and commit",
            ">Repo<",
        ] {
            assert!(m1.contains(s), "{s} in {m1}");
        }
        assert!(
            !m1.contains("id=\"ext-tab-hub\"") && !m1.contains("Save hub layer"),
            "{m1}"
        );
    }

    /// R6: with validation errors `:w` saves nothing and the status line names the first error.
    #[test]
    fn ext_write_refusal_names_first_error() {
        use crate::app::extensions::write_refusal;
        assert_eq!(write_refusal(&[]), None);
        assert_eq!(
            write_refusal(&["bad key\nmore".into()]).as_deref(),
            Some("E: bad key")
        );
        assert_eq!(
            write_refusal(&["a".into(), "b".into(), "c".into()]).as_deref(),
            Some("E: a (+2 more)")
        );
    }

    /// Q4 (a): a marker line opens a hub segment that ends after the selected item's hub text.
    #[test]
    fn segments_marker_opens_a_segment() {
        use crate::app::extensions::{segments, Source};
        assert_eq!(
            segments("S\n<!-- hub layer · r1 -->\nH", true, "S", &["H"]),
            vec![
                (Source::Standard, "S".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r1 -->\nH".to_owned())
            ]
        );
    }

    /// Q4 (b): a hub block then a repo block give Hub then Repo segments.
    #[test]
    fn segments_hub_then_repo() {
        use crate::app::extensions::{segments, Source};
        let p = "S\n<!-- hub layer · r -->\nH\n<!-- repo layer · a @ abc1234 · r -->\nR";
        assert_eq!(
            segments(p, true, "S", &["H", "R"]),
            vec![
                (Source::Standard, "S".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r -->\nH".to_owned()),
                (
                    Source::Repo,
                    "\n<!-- repo layer · a @ abc1234 · r -->\nR".to_owned()
                )
            ]
        );
    }

    /// Q4 (c): with a template selected, the agent's block ends where the template's standard
    /// text starts, and the template's own block is matched from the end.
    #[test]
    fn segments_template_selected_agent_block_ends_at_standard() {
        use crate::app::extensions::{segments, Source};
        let p = "AS\n<!-- hub layer · r -->\nAH\nTS\n<!-- hub layer · r -->\nTH";
        assert_eq!(
            segments(p, false, "TS", &["TH"]),
            vec![
                (Source::Standard, "AS".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r -->\nAH\n".to_owned()),
                (Source::Standard, "TS".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r -->\nTH".to_owned())
            ]
        );
    }

    /// Q4 (d): no marker, no highlight.
    #[test]
    fn segments_no_marker_is_all_standard() {
        use crate::app::extensions::{segments, Source};
        assert_eq!(
            segments("plain brief", true, "plain", &["x"]),
            vec![(Source::Standard, "plain brief".to_owned())]
        );
        assert_eq!(segments("", false, "", &[]), vec![]);
    }

    /// Q4 (e): the highlight follows the draft the preview was built from, and a stale draft
    /// never lets the hub accent run over the template's standard text.
    #[test]
    fn segments_stale_layer_never_spills() {
        use crate::app::extensions::{segments, Source};
        let p = "A\n<!-- hub layer · r -->\nH2T\n<!-- hub layer · r -->\nX";
        let fresh = segments(p, true, "A", &["H2"]);
        assert_eq!(
            fresh[..3],
            [
                (Source::Standard, "A".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r -->\nH2".to_owned()),
                (Source::Standard, "T".to_owned())
            ]
        );
        let stale = segments(p, true, "A", &["H1"]);
        assert_eq!(
            stale[..3],
            [
                (Source::Standard, "A".to_owned()),
                (Source::Hub, "\n<!-- hub layer · r -->".to_owned()),
                (Source::Standard, "\nH2T".to_owned())
            ]
        );
        // The template's own block (not selected) still reads as a hub addition.
        assert_eq!(
            stale[3],
            (Source::Hub, "\n<!-- hub layer · r -->\nX".to_owned())
        );
        // Nothing is lost or repeated.
        assert_eq!(stale.iter().map(|s| s.1.as_str()).collect::<String>(), p);
        assert_eq!(fresh.iter().map(|s| s.1.as_str()).collect::<String>(), p);
    }

    /// Q4 (f): the preview map keeps the exact draft the dry run sent, so the highlight compares
    /// a preview with the text it was built from.
    #[test]
    fn ext_dry_run_keeps_sent_draft() {
        let start = EXTENSIONS_RS.find("let schedule = move ||").unwrap();
        let dry = &EXTENSIONS_RS[start..];
        let dry = &dry[..dry.find("DEBOUNCE,").unwrap()];
        assert_eq!(dry.matches("draft.get_untracked()").count(), 1, "{dry}");
        assert!(dry.contains("let sent = draft.get_untracked();"), "{dry}");
        assert!(
            dry.contains("put_ext(session, &k, &n, &sent, &rev, true)"),
            "{dry}"
        );
        assert!(dry.contains("(p, sent)"), "{dry}");
    }

    /// AC11 (R11): the resolved pane marks hub additions in a hub and repo additions in Mode 1,
    /// with the standard text dimmed; Audit is a hub-only toggle, not a tab.
    #[test]
    fn ext_page_v4_resolved_pane() {
        use crate::app::{extensions::ExtensionsPage, render, Mode};
        use leptos::prelude::*;
        let page = |mode| {
            render(mode, || {
                let (list, mut detail) = ext_fixture();
                detail["preview"] = serde_json::json!({
                    "-": "## Std\n<!-- hub layer · fnv1a64:0123456789abcdef:8 -->\n## Extra",
                    "a": "## Std\n<!-- repo layer · a @ abcdef1 · fnv1a64:1 -->\nrepo text"});
                detail["repos"] = serde_json::json!([{"name": "a", "text": "repo text"}]);
                let (selected, saved, reload) = (
                    RwSignal::new(("template".to_owned(), "design".to_owned())),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <ExtensionsPage list detail selected saved reload/> }
            })
        };
        let hub = page(Mode::Hub);
        for s in [
            "class=\"res-std",
            ">## Std</span>",
            "class=\"res-hub",
            "## Extra</span>",
            ">Resolved brief<",
            ">Audit<",
        ] {
            assert!(hub.contains(s), "{s} in {hub}");
        }
        assert!(!hub.contains("res-repo"), "{hub}");
        let m1 = page(Mode::Repo);
        assert!(
            m1.contains("class=\"res-repo") && m1.contains("repo text</span>"),
            "{m1}"
        );
        assert!(!m1.contains(">Audit<") && !m1.contains("res-hub"), "{m1}");
    }

    /// AC10 (R10): the only textarea left in Extensions and the Board is `MarkdownEditor`'s own
    /// (the Board's test module, which asserts the rendered `<textarea`, is not production code).
    #[test]
    fn no_textarea_outside_editor() {
        for (name, src) in [
            ("extensions.rs", EXTENSIONS_RS),
            ("board.rs", include_str!("../app/board.rs")),
        ] {
            let code = &src[..src.find("#[cfg(all(test").unwrap_or(src.len())];
            assert!(!code.contains("<textarea"), "{name}");
            assert!(code.matches("<MarkdownEditor").count() >= 2, "{name}");
        }
    }

    /// AC16 (R16): the wizard's close button has an accessible name, and each target
    /// is a `MarkdownEditor` with the ex flags of its layer (R6).
    #[test]
    fn wizard_close_has_aria_label() {
        use crate::app::{extensions::Wizard, render, Mode};
        use leptos::prelude::*;
        let wizard = |layer: &'static str| {
            render(Mode::Hub, move || {
                let (list, detail) = ext_fixture();
                let details = vec![("template/design".to_owned(), detail)];
                let (open, saved, reload) = (
                    RwSignal::new(true),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <Wizard list repo="a".to_owned() details open saved reload initial_type="template" initial_layer=layer/> }
            })
        };
        let hub = wizard("hub");
        assert!(hub.contains(">Close</button>"), "{hub}");
        assert!(
            hub.contains("data-ex=\"wq\"") && hub.contains("callout info"),
            "{hub}"
        );
        let repo = wizard("repo");
        assert!(
            repo.contains("data-ex=\"q\"") && !repo.contains("data-ex=\"wq\""),
            "{repo}"
        );
    }

    /// The extensions fixture: one listing and the selected item's detail.
    fn ext_fixture() -> (serde_json::Value, serde_json::Value) {
        let list = serde_json::json!({"hub": {"path": "/h"}, "repos": [{"name": "a", "source": "origin/main", "base": "abcdef123"}],
            "items": [{"kind": "template", "name": "design", "hub": {"present": true}, "repos": {"a": {"present": false}}},
                      {"kind": "agent", "name": "dtech-aidlc-designer", "hub": {"present": false}, "repos": {}}], "audit": []});
        let detail = serde_json::json!({"kind": "template", "name": "design", "path": ".dtech-aidlc/templates/design.md", "standard": "## Std",
            "hub": {"text": "## Extra", "revision": "fnv1a64:0123456789abcdef:8"}, "repos": [{"name": "a", "text": null}], "preview": {"-": "brief"}, "errors": []});
        (list, detail)
    }
    const EXTENSIONS_RS: &str = include_str!("../app/extensions.rs");

    /// P2d AC17: Save and the PUT exist only in hub mode, through one helper; Mode 1 says read-only.
    #[test]
    fn ext_js_mode_gates_save() {
        use crate::app::{extensions::ExtensionsPage, render, Mode};
        use leptos::prelude::*;
        let page = |mode| {
            render(mode, || {
                let (list, detail) = ext_fixture();
                let (selected, saved, reload) = (
                    RwSignal::new(("template".to_owned(), "design".to_owned())),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <ExtensionsPage list detail selected saved reload/> }
            })
        };
        let m1 = page(Mode::Repo);
        assert!(
            m1.contains("read-only in Mode 1") && !m1.contains("Save hub layer"),
            "{m1}"
        );
        let hub = page(Mode::Hub);
        assert!(
            hub.contains("Save hub layer") && !hub.contains("read-only in Mode 1"),
            "{hub}"
        );
        // The page bar offers the wizard in a hub only.
        let (ctx, parent, _) = fixture_hub(&[]);
        let page = request(&ctx, "GET", "/board/extensions", "127.0.0.1:12345", "", b"").body;
        assert!(page.contains("Expand wizard"), "{page}");
        std::fs::remove_dir_all(parent).unwrap();
        let (ctx, parent, _) = fixture(&[]);
        let page = request(&ctx, "GET", "/extensions", "127.0.0.1:12345", "", b"").body;
        assert!(
            page.contains("view-extensions") && !page.contains("Expand wizard"),
            "{page}"
        );
        std::fs::remove_dir_all(parent).unwrap();
        // One write path: the only "PUT" is in `put_ext`, called by the dry run, Save and the wizard.
        assert_eq!(EXTENSIONS_RS.matches("\"PUT\"").count(), 1);
        let put_fn = EXTENSIONS_RS.find("async fn put_ext(").unwrap();
        let put_lit = EXTENSIONS_RS.find("\"PUT\"").unwrap();
        let put_end = EXTENSIONS_RS[put_fn..]
            .find("\r\n}\r\n")
            .or_else(|| EXTENSIONS_RS[put_fn..].find("\n}\n"))
            .or_else(|| EXTENSIONS_RS[put_fn..].find("\n}"))
            .unwrap();
        assert!(put_lit > put_fn && put_lit < put_fn + put_end);
        assert_eq!(
            EXTENSIONS_RS.matches("put_ext(").count(),
            4,
            "definition + dry run + save + wizard save"
        );
        assert!(
            EXTENSIONS_RS.contains("const DEBOUNCE: Duration = Duration::from_millis(300);")
                && EXTENSIONS_RS.contains("set_timeout(")
        );
        assert!(EXTENSIONS_RS.contains("Saved · rev "));
        // Wizard: one put_ext on Save, Copy suggestion only for the repo layer.
        let wizard = |kind: &'static str, layer: &'static str| {
            render(Mode::Hub, move || {
                let (list, detail) = ext_fixture();
                let agent = serde_json::json!({"kind": "agent", "name": "dtech-aidlc-designer", "path": ".dtech-aidlc/agents/dtech-aidlc-designer.md",
                    "hub": null, "repos": [{"name": "a", "text": "repo text"}]});
                let details = vec![
                    ("template/design".to_owned(), detail),
                    ("agent/dtech-aidlc-designer".to_owned(), agent),
                ];
                let (open, saved, reload) = (
                    RwSignal::new(true),
                    RwSignal::new(String::new()),
                    RwSignal::new(0),
                );
                view! { <crate::app::extensions::Wizard list repo="a".to_owned() details open saved reload initial_type=kind initial_layer=layer/> }
            })
        };
        let hub_w = wizard("agent", "hub");
        assert!(
            hub_w.contains("Agent instruction")
                && hub_w.contains("Save hub layer")
                && !hub_w.contains("Copy suggestion")
        );
        let repo = wizard("both", "repo");
        assert!(repo.contains("Copy suggestion") && !repo.contains("Save hub layer"));
        let wiz = &EXTENSIONS_RS[EXTENSIONS_RS.find("pub fn Wizard(").unwrap()..];
        assert_eq!(wiz.matches("put_ext(").count(), 1);
    }

    // ---- Changes, situation, proof and the Deploy gate over real worktrees ----

    #[cfg(unix)]
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// `intent_at` over repos a (with a worktree, one commit of Build on its branch) and b (no
    /// clone); returns the id and the worktree.
    #[cfg(unix)]
    fn worked(ctx: &Ctx, upto: &str) -> (String, PathBuf) {
        let hub = hub_path(ctx);
        std::fs::write(dtech_aidlc_core::repos::path(&hub), r#"{"repos":[{"name":"a","github":"acme/a","description":"A"},{"name":"b","github":"acme/b","description":"B"}]}"#).unwrap();
        let id = intent_at(ctx, "Work", upto);
        let clone = hub.join(".dtech-aidlc/repos/a");
        std::fs::create_dir_all(&clone).unwrap();
        git(&clone, &["init", "-q", "-b", "main"]);
        std::fs::write(clone.join("a.txt"), "one\n").unwrap();
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-q", "-m", "base"]);
        let base = git(&clone, &["rev-parse", "HEAD"]);
        git(&clone, &["remote", "add", "origin", "/nowhere"]);
        git(&clone, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            &clone,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        let wt = hub.join(".dtech-aidlc/worktrees").join(&id).join("a");
        let branch = format!("aidlc/{id}");
        git(
            &clone,
            &["worktree", "add", "-q", "-b", &branch, wt.to_str().unwrap()],
        );
        std::fs::write(wt.join("a.txt"), "two\n").unwrap();
        std::fs::write(wt.join("new.txt"), "new\n").unwrap();
        git(&wt, &["add", "-A"]);
        let message = dtech_aidlc_core::changes::with_trailers("add new", &id, "build");
        git(&wt, &["commit", "-q", "-m", &message]);
        edit_state(ctx, &id, |st| st["repos"][0]["base"] = base.into());
        intent::report(&hub, "cli", Some(&id), upto).unwrap();
        (id, wt)
    }

    #[cfg(unix)]
    fn edit_state(ctx: &Ctx, id: &str, f: impl FnOnce(&mut serde_json::Value)) {
        let mut v = st(ctx, id);
        f(&mut v);
        let p = intent::intent_dir(&hub_path(ctx), id).join("state.json");
        std::fs::write(p, v.to_string()).unwrap();
    }

    /// The PR of acme/a the fake gh reports.
    #[cfg(unix)]
    fn set_pr(parent: &std::path::Path, state: &str, head: &str, conclusion: &str) {
        let pr = serde_json::json!([{"number": 12, "url": "https://github.com/acme/a/pull/12",
            "state": state, "headRefOid": head,
            "statusCheckRollup": [{"name": "ci", "status": "COMPLETED", "conclusion": conclusion}]}]);
        std::fs::write(parent.join("gh.pr.acme-a"), pr.to_string()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn commits_are_grouped_and_survive_worktree_removal() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "test");
        std::fs::write(wt.join("late.txt"), "x").unwrap();
        let p = format!("/api/intents/{id}/commits");
        let v = json(&get(&ctx, &p, &token));
        let a = &v["repos"][0];
        assert_eq!(
            (&a["name"], &a["branch"], &a["uncommitted"], &a["unpushed"]),
            (
                &"a".into(),
                &format!("aidlc/{id}").into(),
                &1.into(),
                &1.into()
            )
        );
        let c = &a["commits"][0];
        assert_eq!(
            (&c["subject"], &c["stage"]),
            (&"add new".into(), &"build".into())
        );
        assert_eq!(
            c["files"],
            serde_json::json!([{"path": "a.txt", "added": 1, "deleted": 1}, {"path": "new.txt", "added": 1, "deleted": 0}])
        );
        std::fs::remove_dir_all(&wt).unwrap();
        let after = json(&get(&ctx, &p, &token));
        assert_eq!(after["repos"][0]["commits"], a["commits"]);
        assert_eq!(get(&ctx, "/api/intents/nope/commits", &token).status, 404);
        assert_eq!(get(&ctx, &p, "wrong").status, 401);
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- Suggesting an intent title ----

    /// A hub with one task and a `claude` that logs each call and then runs `body`.
    #[cfg(unix)]
    fn suggesting(body: &str) -> (Ctx, PathBuf, String, String) {
        use dtech_aidlc_core::task;
        let (mut ctx, parent, token) = fixture_hub(&[]);
        let claude = parent.join("fake-claude");
        // Another process writes it: see `write_script` in core.
        let written = std::process::Command::new("sh")
            .args(["-c", r#"printf %s "$1" > "$0" && chmod 755 "$0""#])
            .arg(&claude)
            .arg(format!(
                "#!/bin/sh\necho x >> '{}'\n{body}\n",
                parent.join("claude.calls").display()
            ))
            .status()
            .unwrap();
        assert!(written.success());
        ctx.tools.claude = claude;
        ctx.base_env.push(("PATH".into(), "/usr/bin:/bin".into()));
        let t = task::new(
            &hub_path(&ctx),
            "Clean up the orders page",
            "Hide cancelled orders.",
            task::TaskType::Feature,
            vec![],
        )
        .unwrap();
        let id = t["id"].as_str().unwrap().to_owned();
        (ctx, parent, token, id)
    }

    #[cfg(unix)]
    fn claude_calls(parent: &std::path::Path) -> usize {
        std::fs::read_to_string(parent.join("claude.calls")).map_or(0, |t| t.lines().count())
    }

    /// The hub's `title.suggested` events, oldest first.
    #[cfg(unix)]
    fn suggested_events(ctx: &Ctx, token: &str) -> Vec<serde_json::Value> {
        let events = json(&get(ctx, "/api/events", token));
        let events = events["events"].as_array().unwrap().iter();
        events
            .filter(|e| e["event"] == "title.suggested")
            .cloned()
            .collect()
    }

    /// AC33: one click is one call, and its answer is a title that fits the form.
    #[cfg(unix)]
    #[test]
    fn suggest_route_makes_one_call_and_returns_a_title() {
        let (ctx, parent, token, id) =
            suggesting(r#"echo '{"is_error":false,"result":"Title: \"Hide cancelled orders\""}'"#);
        let route = format!("/api/tasks/{id}/suggest-title");
        let r = post(&ctx, &route, "{}", &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            json(&r),
            serde_json::json!({"title": "Hide cancelled orders", "source": "ai", "profile": "machine"})
        );
        assert_eq!(claude_calls(&parent), 1);
        let events = suggested_events(&ctx, &token);
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!(
            (&e["source"], &e["outcome"], &e["model"], &e["via"]),
            (&"ai".into(), &"ok".into(), &"haiku".into(), &"board".into())
        );
        assert!(e["ms"].is_u64() && e.get("trace_id").is_none(), "{e}");
        assert!(!e.to_string().contains("orders"), "no text: {e}");

        // Nothing else calls the model.
        assert_eq!(post(&ctx, &route, r#"{"a":1}"#, &token).status, 400);
        assert_eq!(post(&ctx, &route, "{}", "wrong").status, 401);
        let r = post(&ctx, "/api/tasks/t-9999/suggest-title", "{}", &token);
        assert_eq!(r.status, 404);
        assert_eq!(get(&ctx, &format!("/api/tasks/{id}"), &token).status, 200);
        assert_eq!(claude_calls(&parent), 1);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC36: without a usable answer the title comes from the task, with the reason, and the event
    /// has the reason but is no error.
    #[cfg(unix)]
    #[test]
    fn suggest_route_falls_back_and_says_why() {
        let cases = [
            (
                "echo 'API Error: 500 overloaded' >&2; exit 1",
                "failed",
                "API Error: 500 overloaded",
            ),
            (
                r#"printf '%s' '{"is_error":false,"result":"One\nTwo"}'"#,
                "unusable",
                "not a usable title",
            ),
        ];
        for (body, code, message) in cases {
            let (ctx, parent, token, id) = suggesting(body);
            let r = post(
                &ctx,
                &format!("/api/tasks/{id}/suggest-title"),
                "{}",
                &token,
            );
            let v = json(&r);
            assert_eq!(r.status, 200, "{v}");
            assert_eq!(v["title"], "Clean up the orders page");
            assert_eq!(
                (&v["source"], &v["reason"]["code"]),
                (&"task".into(), &code.into())
            );
            assert!(
                v["reason"]["message"].as_str().unwrap().contains(message),
                "{v}"
            );
            let events = suggested_events(&ctx, &token);
            assert_eq!(
                (&events[0]["reason"], &events[0]["outcome"]),
                (&code.into(), &"ok".into())
            );
            std::fs::remove_dir_all(parent).unwrap();
        }

        let (ctx, parent, token, id) = suggesting("exit 0");
        let hub = hub_path(&ctx);
        let keyed = serde_json::json!({"kind": "apikey"});
        ai::upsert_profile(&hub, "keyed", &keyed, Via::Cli).unwrap();
        ai::set_active(&hub, "keyed", Via::Cli).unwrap();
        let v = json(&post(
            &ctx,
            &format!("/api/tasks/{id}/suggest-title"),
            "{}",
            &token,
        ));
        assert_eq!(v["reason"]["code"], "profile", "{v}");
        assert!(v["reason"]["message"]
            .as_str()
            .unwrap()
            .contains("no key set"));
        assert_eq!(claude_calls(&parent), 0, "nothing was asked");
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- Removing a finished intent ----

    /// `worked`, closed, with a clean worktree and an ignored folder in it.
    #[cfg(unix)]
    fn closed_with_worktree(ctx: &Ctx) -> (String, PathBuf) {
        let (id, wt) = worked(ctx, "test");
        std::fs::write(
            hub_path(ctx).join(".dtech-aidlc/repos/a/.git/info/exclude"),
            "target/\n",
        )
        .unwrap();
        std::fs::create_dir_all(wt.join("target")).unwrap();
        std::fs::write(wt.join("target/out.bin"), "x").unwrap();
        ship::close(&hub_path(ctx), &id, "not needed").unwrap();
        (id, wt)
    }

    /// AC6: after a removal the intent page still has its commits and artifacts, and says who
    /// removed it and when.
    #[cfg(unix)]
    #[test]
    fn intent_page_opens_after_removal() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = closed_with_worktree(&ctx);
        let list = json(&get(&ctx, "/api/intents", &token));
        assert_eq!(list["intents"][0]["id"], id.as_str(), "{list}");
        assert_eq!(list["intents"][0]["status"], "closed");
        let plan = json(&get(&ctx, &format!("/api/intents/{id}/removal"), &token));
        assert_eq!(plan["refused"], serde_json::Value::Null, "{plan}");
        assert_eq!(plan["worktrees"][0]["repo"], "a");
        assert_eq!(
            plan["worktrees"][0]["ignored"],
            serde_json::json!(["target/"])
        );
        assert!(wt.is_dir(), "the plan deletes nothing");
        let commits = format!("/api/intents/{id}/commits");
        let before = json(&get(&ctx, &commits, &token));

        let r = post(&ctx, &format!("/api/intents/{id}/remove"), "{}", &token);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            json(&r),
            serde_json::json!({"id": id, "removed": true, "repos": [{"name": "a", "removed": true}]})
        );
        assert!(!wt.exists());

        let page = get(&ctx, &format!("/api/intents/{id}"), &token);
        assert_eq!(page.status, 200, "{}", page.body);
        let removal = &json(&page)["removal"];
        assert_eq!(removal["by"], dtech_aidlc_core::util::who());
        assert!(removal["at"].as_str().is_some_and(|t| t.ends_with('Z')));
        assert_eq!(
            json(&get(&ctx, &commits, &token))["repos"][0]["commits"],
            before["repos"][0]["commits"]
        );
        let art = get(&ctx, &format!("/api/intents/{id}/artifacts/plan"), &token);
        assert!(art.body.contains("Content for"), "{}", art.body);
        let v = json(&get(&ctx, "/api/events", &token));
        assert!(
            v["removed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["id"] == id.as_str()),
            "{}",
            v["removed"]
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC7: an open intent, an unknown one, and changed files each answer their reason.
    #[cfg(unix)]
    #[test]
    fn remove_route_refuses_with_reason() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "test");
        let route = format!("/api/intents/{id}/remove");
        let r = post(&ctx, &route, "{}", &token);
        let v = json(&r);
        assert_eq!((r.status, &v["error"]), (409, &"intent_open".into()), "{v}");
        assert!(v["message"].as_str().unwrap().contains("test"), "{v}");
        let plan = get(&ctx, &format!("/api/intents/{id}/removal"), &token);
        assert_eq!(
            (plan.status, &json(&plan)["refused"]["code"]),
            (200, &"intent_open".into())
        );

        ship::close(&hub_path(&ctx), &id, "not needed").unwrap();
        std::fs::write(wt.join("late.txt"), "x").unwrap();
        let v = json(&post(&ctx, &route, "{}", &token));
        assert_eq!(v["error"], "uncommitted_files", "{v}");
        assert!(v["message"].as_str().unwrap().contains("late.txt"), "{v}");

        let r = post(&ctx, "/api/intents/nope/remove", "{}", &token);
        assert_eq!((r.status, &json(&r)["error"]), (404, &"no_intent".into()));
        assert_eq!(post(&ctx, &route, r#"{"force":true}"#, &token).status, 400);
        assert!(wt.join("late.txt").is_file());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// Confirms the plan of the task as the hub shows it now, with the code of the losses.
    fn delete_task(ctx: &Ctx, id: &str, losses: Option<&str>, token: &str) -> Response {
        let plan = json(&get(ctx, &format!("/api/tasks/{id}/deletion"), token));
        let mut body = serde_json::json!({"plan": plan["plan"]});
        if let Some(code) = losses {
            body["losses"] = code.into();
        }
        let route = format!("/api/tasks/{id}/delete");
        post(ctx, &route, &body.to_string(), token)
    }

    /// Task t-0001 with one open intent and its worktree, next to a finished intent of no task.
    /// Returns the open intent, its worktree and the other worktree.
    #[cfg(unix)]
    fn task_with_worktree(ctx: &Ctx, token: &str) -> (String, PathBuf, PathBuf) {
        let (_, other) = closed_with_worktree(ctx);
        assert_eq!(
            post(ctx, "/api/tasks", r#"{"title":"A"}"#, token).status,
            200
        );
        let made = post(
            ctx,
            "/api/tasks/t-0001/intents",
            r#"{"title":"One"}"#,
            token,
        );
        let id = json(&made)["id"].as_str().unwrap().to_owned();
        let hub = hub_path(ctx);
        let wt = hub.join(".dtech-aidlc/worktrees").join(&id).join("a");
        let branch = format!("aidlc/{id}");
        git(
            &hub.join(".dtech-aidlc/repos/a"),
            &["worktree", "add", "-q", "-b", &branch, wt.to_str().unwrap()],
        );
        std::fs::create_dir_all(wt.join("target")).unwrap();
        std::fs::write(wt.join("target/out.bin"), "x").unwrap();
        (id, wt, other)
    }

    /// AC1: the task and its worktree go; its intent, the branch and another worktree stay.
    #[cfg(unix)]
    #[test]
    fn deleting_a_task_deletes_its_worktrees_and_keeps_its_intents() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt, other) = task_with_worktree(&ctx, &token);
        let plan = json(&get(&ctx, "/api/tasks/t-0001/deletion", &token));
        assert_eq!(plan["intents"][0]["id"], id.as_str(), "{plan}");
        assert_eq!(
            plan["intents"][0]["worktrees"][0]["ignored"],
            serde_json::json!(["target/"])
        );
        assert!(
            wt.join("target/out.bin").is_file(),
            "the plan deletes nothing"
        );

        let r = delete_task(&ctx, "t-0001", None, &token);
        assert_eq!((r.status, &json(&r)["deleted"]), (200, &true.into()));
        assert!(!wt.exists() && other.is_dir());
        assert_eq!(get(&ctx, "/api/tasks/t-0001", &token).status, 404);
        assert_eq!(get(&ctx, &format!("/api/intents/{id}"), &token).status, 200);
        let clone = hub_path(&ctx).join(".dtech-aidlc/repos/a");
        assert!(!git(&clone, &["worktree", "list"]).contains(&id));
        assert!(git(&clone, &["branch", "--list"]).contains(&id));
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC6: unsaved work answers 409 with everything the page needs, and deletes nothing.
    #[cfg(unix)]
    #[test]
    fn unsaved_work_in_a_task_needs_its_code() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt, _) = task_with_worktree(&ctx, &token);
        std::fs::write(wt.join("late.txt"), "x").unwrap();
        for losses in [None, Some("wrong")] {
            let r = delete_task(&ctx, "t-0001", losses, &token);
            let v = json(&r);
            assert_eq!(
                (r.status, &v["error"]),
                (409, &"unsaved_work".into()),
                "{v}"
            );
            assert_eq!(v["changed"], losses.is_some(), "{v}");
            let lost = &v["plan"]["intents"][0]["losses"][0];
            assert_eq!(
                (&lost["repo"], &lost["files"]),
                (&"a".into(), &serde_json::json!(["late.txt"]))
            );
            assert!(wt.join("late.txt").is_file());
            assert_eq!(get(&ctx, "/api/tasks/t-0001", &token).status, 200);
        }
        let r = post(
            &ctx,
            "/api/tasks/t-0001/delete",
            r#"{"plan":"wrong"}"#,
            &token,
        );
        let v = json(&r);
        assert_eq!((r.status, &v["error"]), (409, &"plan_changed".into()));
        assert_eq!(v["plan"]["intents"][0]["id"], id.as_str());

        let asked = json(&delete_task(&ctx, "t-0001", None, &token));
        let code = asked["losses_code"].as_str().unwrap();
        let r = delete_task(&ctx, "t-0001", Some(code), &token);
        assert_eq!((r.status, &json(&r)["deleted"]), (200, &true.into()));
        assert!(!wt.exists());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC26: only a caller with the token and the board's origin, and only the exact body.
    #[cfg(unix)]
    #[test]
    fn task_deletion_routes_need_token_origin_hub_and_the_exact_body() {
        let (ctx, parent, token) = fixture_gh();
        let (_, wt, _) = task_with_worktree(&ctx, &token);
        let (plan, route) = ("/api/tasks/t-0001/deletion", "/api/tasks/t-0001/delete");
        let code = json(&get(&ctx, plan, &token))["plan"].clone();
        let body = serde_json::json!({ "plan": code }).to_string();
        assert_eq!(get(&ctx, plan, "wrong").status, 401);
        assert_eq!(post(&ctx, route, &body, "wrong").status, 401);
        for origin in ["", "Origin: http://evil.example\r\n"] {
            let length = body.len();
            let h = format!(
                "Authorization: Bearer {token}\r\n{origin}{CT}Content-Length: {length}\r\n"
            );
            let r = request(&ctx, "POST", route, "127.0.0.1:12345", &h, body.as_bytes());
            assert_eq!(r.status, 403, "{origin:?}");
        }
        for wrong in [
            "{}",
            r#"{"losses":"x"}"#,
            r#"{"plan":1}"#,
            r#"{"plan":null}"#,
            r#"{"plan":"x","losses":1}"#,
            r#"{"plan":"x","losses":null}"#,
            r#"{"plan":"x","force":"yes"}"#,
        ] {
            assert_eq!(post(&ctx, route, wrong, &token).status, 400, "{wrong}");
        }
        assert_eq!(get(&ctx, "/api/tasks/t-0009/deletion", &token).status, 404);
        let mode1 = Ctx {
            hub: None,
            ..ctx.clone()
        };
        assert_eq!(get(&mode1, plan, &token).status, 404);
        assert_eq!(post(&mode1, route, &body, &token).status, 404);
        assert!(wt.is_dir());
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC24: the same guards as every write, and no such route outside a hub.
    #[cfg(unix)]
    #[test]
    fn removal_routes_need_token_origin_and_hub() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = closed_with_worktree(&ctx);
        let route = format!("/api/intents/{id}/remove");
        let gets = [
            "/api/intents".to_owned(),
            format!("/api/intents/{id}/removal"),
        ];
        for p in &gets {
            assert_eq!(get(&ctx, p, "wrong").status, 401, "{p}");
        }
        assert_eq!(post(&ctx, &route, "{}", "wrong").status, 401);
        for origin in ["", "Origin: http://evil.example\r\n"] {
            let h = format!("Authorization: Bearer {token}\r\n{origin}{CT}Content-Length: 2\r\n");
            let r = request(&ctx, "POST", &route, "127.0.0.1:12345", &h, b"{}");
            assert_eq!(r.status, 403, "{origin:?}");
        }
        let r = get(&ctx, &route, &token);
        assert_eq!((r.status, allow(&r)), (405, Some("POST")));
        assert!(wt.join("target/out.bin").is_file(), "nothing was deleted");

        let mode1 = Ctx {
            hub: None,
            ..ctx.clone()
        };
        for p in &gets {
            assert_eq!(get(&mode1, p, &token).status, 404, "{p}");
        }
        assert_eq!(post(&mode1, &route, "{}", &token).status, 404);
        assert!(wt.is_dir());
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn commits_error_in_one_repo_keeps_the_others() {
        let (ctx, parent, token) = fixture_gh();
        let (id, _) = worked(&ctx, "test");
        let v = json(&get(&ctx, &format!("/api/intents/{id}/commits"), &token));
        assert_eq!(v["repos"][0]["commits"].as_array().unwrap().len(), 1);
        assert_eq!(v["repos"][1]["commits"], serde_json::json!([]));
        assert!(
            v["repos"][1]["error"].as_str().unwrap().contains("missing"),
            "{v}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn patch_returns_changed_lines_of_this_intent_only() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "test");
        let sha = git(&wt, &["rev-parse", "HEAD"]);
        let p = |repo: &str, sha: &str| {
            get(
                &ctx,
                &format!("/api/intents/{id}/commits/{repo}/{sha}"),
                &token,
            )
        };
        let v = json(&p("a", &sha));
        assert_eq!(v["files"].as_array().unwrap().len(), 2, "{v}");
        let text = v["files"][0]["patch"].as_str().unwrap();
        assert!(text.contains("-one\n+two"), "{text}");
        let base = git(&wt, &["rev-parse", "HEAD^"]);
        for (repo, sha) in [
            ("a", base.as_str()),
            ("a", "HEAD"),
            ("a", "--all"),
            ("c", &sha),
            ("..", &sha),
        ] {
            assert_eq!(p(repo, sha).status, 404, "{repo} {sha}");
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn situation_follows_pr_state() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "deploy");
        let head = git(&wt, &["rev-parse", "HEAD"]);
        let kind = || {
            dtech_aidlc_core::pr_status::forget(&hub_path(&ctx));
            json(&get(&ctx, &format!("/api/intents/{id}"), &token))["situation"]["kind"].clone()
        };
        assert_eq!(kind(), "no_pr");
        for (state, conclusion, want) in [
            ("OPEN", "FAILURE", "ci_failed"),
            ("OPEN", "SUCCESS", "waiting_approval"),
            ("MERGED", "FAILURE", "ci_failed_after_merge"),
        ] {
            set_pr(&parent, state, &head, conclusion);
            assert_eq!(kind(), want, "{state} {conclusion}");
        }
        std::fs::write(parent.join("gh.pr.fail"), "").unwrap();
        assert_eq!(kind(), "ci_unknown");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ci_reload_returns_new_result_and_time() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "deploy");
        let head = git(&wt, &["rev-parse", "HEAD"]);
        set_pr(&parent, "OPEN", &head, "FAILURE");
        let p = format!("/api/intents/{id}");
        let row = |r: &Response| json(r)["repos"][0].clone();
        let first = row(&get(&ctx, &p, &token));
        assert_eq!(first["ci"], "fail");
        set_pr(&parent, "OPEN", &head, "SUCCESS");
        assert_eq!(row(&get(&ctx, &p, &token))["ci"], "fail", "cached");
        std::thread::sleep(Duration::from_millis(5));
        let r = post(&ctx, &format!("{p}/ci"), "{}", &token);
        assert_eq!((r.status, &row(&r)["ci"]), (200, &"pass".into()));
        assert!(
            row(&r)["checked_at"].as_str() > first["checked_at"].as_str(),
            "{r:?}"
        );
        assert_eq!(json(&r)["situation"]["kind"], "waiting_approval");
        assert_eq!(
            post(&ctx, &format!("{p}/ci"), r#"{"x":1}"#, &token).status,
            400
        );
        assert_eq!(post(&ctx, "/api/intents/nope/ci", "{}", &token).status, 404);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The Deploy approval with `reason`, on the current revision.
    #[cfg(unix)]
    fn approve_deploy(ctx: &Ctx, id: &str, token: &str, reason: Option<&str>) -> Response {
        let rev = st(ctx, id)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = gate_body("deploy", "approve", &rev, reason);
        post(ctx, &format!("/api/intents/{id}/gate"), &body, token)
    }

    /// Repo b has no clone, so the tests of one risk take it out of the intent.
    #[cfg(unix)]
    fn only_a(ctx: &Ctx, id: &str) {
        edit_state(ctx, id, |st| {
            st["repos"].as_array_mut().unwrap().truncate(1);
        });
        intent::report(&hub_path(ctx), "cli", Some(id), "deploy").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn gate_deploy_without_pr_needs_reason() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "deploy");
        only_a(&ctx, &id);
        // Pushed, and still nothing to review: no pull request.
        let head = git(&wt, &["rev-parse", "HEAD"]);
        edit_state(&ctx, &id, |st| st["repos"][0]["pushed"] = head.into());
        let r = approve_deploy(&ctx, &id, &token, None);
        assert_eq!(
            (r.status, json(&r)["message"].clone()),
            (
                409,
                "approving this deploy overrides: no pull request; give a reason".into()
            ),
            "{r:?}"
        );
        let r = approve_deploy(&ctx, &id, &token, Some("shipped by hand"));
        assert_eq!(r.status, 200, "{r:?}");
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn gate_deploy_with_unreadable_pr_needs_reason() {
        let (ctx, parent, token) = fixture_gh();
        let (id, _) = worked(&ctx, "deploy");
        only_a(&ctx, &id);
        std::fs::write(parent.join("gh.pr.fail"), "").unwrap();
        let r = approve_deploy(&ctx, &id, &token, None);
        assert_eq!(
            (r.status, json(&r)["message"].clone()), (409, "approving this deploy overrides: commits not pushed, pull request status unknown; give a reason".into()),
            "{r:?}"
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// An intent from before `pushed`: the merged PR's head proves the work is shipped.
    #[cfg(unix)]
    #[test]
    fn gate_deploy_merged_pr_without_pushed_field_asks_nothing() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "deploy");
        only_a(&ctx, &id);
        let head = git(&wt, &["rev-parse", "HEAD"]);
        set_pr(&parent, "MERGED", &head, "SUCCESS");
        let r = approve_deploy(&ctx, &id, &token, None);
        assert_eq!(r.status, 200, "{r:?}");
        assert_eq!(st(&ctx, &id)["repos"][0]["pushed"], head);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn gate_after_a_file_change_names_the_file() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "deploy");
        std::fs::write(wt.join("late.txt"), "x").unwrap();
        let r = approve_deploy(&ctx, &id, &token, Some("ok"));
        let v = json(&r);
        assert_eq!(
            (r.status, &v["error"]),
            (409, &"changed_after_report".into())
        );
        assert!(
            v["message"].as_str().unwrap().contains("a: late.txt"),
            "{v}"
        );
        assert_eq!(st(&ctx, &id)["stages"]["deploy"]["status"], "ready");
        std::fs::remove_dir_all(parent).unwrap();
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[cfg(unix)]
    #[test]
    fn proof_route_serves_png_after_worktree_removal() {
        let (ctx, parent, token) = fixture_gh();
        let (id, wt) = worked(&ctx, "test");
        let hub = hub_path(&ctx);
        dtech_aidlc_core::proof::prepare(&hub, &id, "test").unwrap();
        std::fs::write(
            dtech_aidlc_core::proof::dir(&hub, &id, "test").join("page.png"),
            PNG,
        )
        .unwrap();
        std::fs::remove_dir_all(wt).unwrap();
        let v = json(&get(&ctx, &format!("/api/intents/{id}"), &token));
        assert_eq!(
            v["stages"][3]["proof"]["images"],
            serde_json::json!({"current": 1, "older": 0, "too_large": 0, "stopped": false})
        );
        let r = get(
            &ctx,
            &format!("/api/intents/{id}/proof/test/page.png"),
            &token,
        );
        assert_eq!(
            (r.status, r.content_type, r.body),
            (
                200,
                "image/png".into(),
                String::from_utf8_lossy(PNG).into_owned()
            )
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn proof_route_refuses_all_but_real_images() {
        let (ctx, parent, token) = fixture_gh();
        let (id, _) = worked(&ctx, "test");
        let hub = hub_path(&ctx);
        dtech_aidlc_core::proof::prepare(&hub, &id, "test").unwrap();
        let dir = dtech_aidlc_core::proof::dir(&hub, &id, "test");
        std::fs::write(dir.join("ok.png"), PNG).unwrap();
        std::fs::write(dir.join("x.svg"), "<svg/>").unwrap();
        std::fs::write(dir.join("text.png"), "hello").unwrap();
        std::fs::write(
            dir.join("big.png"),
            [PNG, &vec![0; 5 * 1024 * 1024]].concat(),
        )
        .unwrap();
        std::fs::write(hub.join("secret.png"), PNG).unwrap();
        std::os::unix::fs::symlink(hub.join("secret.png"), dir.join("link.png")).unwrap();
        let at = |stage: &str, name: &str| {
            get(
                &ctx,
                &format!("/api/intents/{id}/proof/{stage}/{name}"),
                &token,
            )
            .status
        };
        assert_eq!(at("test", "ok.png"), 200);
        for name in [
            "x.svg",
            "text.png",
            "big.png",
            "link.png",
            "none.png",
            "..",
            "%2e%2e",
            ".gitignore",
            "a%2fb.png",
        ] {
            assert_eq!(at("test", name), 404, "{name}");
        }
        assert_eq!(at("nope", "ok.png"), 404);
        assert_eq!(at("build", "ok.png"), 404);
        let path = format!("/api/intents/{id}/proof/test/ok.png");
        assert_eq!(get(&ctx, &path, "wrong").status, 401);
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// AC27: the gallery's list gives a key for each file, and only a key or a plain name is read.
    #[cfg(unix)]
    #[test]
    fn proof_by_key_never_takes_a_path() {
        let (ctx, parent, token) = fixture_gh();
        let (id, _) = worked(&ctx, "test");
        let hub = hub_path(&ctx);
        dtech_aidlc_core::proof::prepare(&hub, &id, "test").unwrap();
        let dir = dtech_aidlc_core::proof::dir(&hub, &id, "test");
        std::fs::create_dir(dir.join("phone")).unwrap();
        std::fs::write(dir.join("phone/a b.png"), PNG).unwrap();
        std::fs::write(hub.join("secret.png"), PNG).unwrap();
        let base = format!("/api/intents/{id}/proof/test");

        let list = json(&get(&ctx, &base, &token));

        assert_eq!(list["current"][0]["path"], "phone/a b.png", "{list}");
        let key = list["current"][0]["key"].as_str().unwrap();
        let r = get(&ctx, &format!("{base}/{key}"), &token);
        assert_eq!((r.status, r.content_type), (200, "image/png".into()));
        for name in [
            "phone/a%20b.png",
            "phone%2fa%20b.png",
            "phone",
            "..%2f..%2f..%2fsecret.png",
            "0000000000000000",
        ] {
            assert_eq!(get(&ctx, &format!("{base}/{name}"), &token).status, 404);
        }
        let of_build = format!("/api/intents/{id}/proof/build/{key}");
        assert_eq!(get(&ctx, &of_build, &token).status, 404);
        assert_eq!(get(&ctx, &base, "wrong").status, 401);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn mockups_are_listed_and_read_by_name() {
        let (ctx, parent, token) = fixture_gh();
        let (id, _) = worked(&ctx, "test");
        let dir = dtech_aidlc_core::intent::intent_dir(&hub_path(&ctx), &id).join("mockups");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("page.html"), "<h1>Page</h1>").unwrap();
        let base = format!("/api/intents/{id}/mockups");

        let list = json(&get(&ctx, &base, &token));
        let page = json(&get(&ctx, &format!("{base}/page.html"), &token));

        assert_eq!(list["mockups"][0]["name"], "page.html");
        assert_eq!(page["html"], "<h1>Page</h1>");
        for (path, wanted) in [
            (format!("{base}/state.json"), 404),
            (format!("{base}/..%2fstate.json"), 404),
            ("/api/intents/none/mockups".to_owned(), 404),
        ] {
            assert_eq!(get(&ctx, &path, &token).status, wanted, "{path}");
        }
        assert_eq!(get(&ctx, &base, "wrong").status, 401);
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn proof_screenshots_stay_out_of_hub_git() {
        let (ctx, parent, _) = fixture_gh();
        let (id, _) = worked(&ctx, "test");
        let hub = hub_path(&ctx);
        git(&hub, &["init", "-q"]);
        dtech_aidlc_core::proof::prepare(&hub, &id, "test").unwrap();
        std::fs::write(
            dtech_aidlc_core::proof::dir(&hub, &id, "test").join("page.png"),
            PNG,
        )
        .unwrap();
        assert!(!git(&hub, &["status", "--porcelain", "-uall"]).contains("proof"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    // ---- Limits (S5) ----

    #[test]
    fn task_description_limits_round_trip_and_name_themselves() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let max = dtech_aidlc_core::task::DESCRIPTION_MAX;
        // Three bytes each in UTF-8, and the worst case for JSON: a control character is 6.
        for text in ["\u{1ec7}".repeat(max / 3), "\u{1}".repeat(max)] {
            let body = serde_json::json!({"title": "T", "description": text}).to_string();
            let r = post(&ctx, "/api/tasks", &body, &token);
            assert_eq!(r.status, 200, "{}", json(&r)["message"]);
            let id = json(&r)["id"].as_str().unwrap().to_owned();
            let back = json(&get(&ctx, &format!("/api/tasks/{id}"), &token));
            assert_eq!(back["description"], text.as_str());
            // An edit at the limit, of the characters JSON and a form could change.
            let edited = "\"q\"\r\n\\n\n".repeat(max / 8);
            assert_eq!(edited.len(), max);
            let body = serde_json::json!({ "description": edited }).to_string();
            let r = put(&ctx, &format!("/api/tasks/{id}"), &body, &token);
            assert_eq!(r.status, 200, "{}", json(&r)["message"]);
            let back = json(&get(&ctx, &format!("/api/tasks/{id}"), &token));
            assert_eq!(back["description"], edited.as_str());
        }
        let over =
            serde_json::json!({"title": "T", "description": "x".repeat(max + 1)}).to_string();
        let edit = serde_json::json!({"description": "x".repeat(max + 1)}).to_string();
        let new = post(&ctx, "/api/tasks", &over, &token);
        for r in [new, put(&ctx, "/api/tasks/t-0001", &edit, &token)] {
            let v = json(&r);
            assert_eq!((r.status, &v["field"]), (400, &"description".into()), "{v}");
            assert_eq!(
                v["message"],
                "the description is 65,537 bytes; the limit is 65,536 bytes (64 KiB)"
            );
        }
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn body_over_cap_is_413_and_names_the_limit() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let r = post(&ctx, "/api/tasks", &"x".repeat(MAX_BODY + 1), &token);
        assert_eq!(r.status, 413);
        assert_eq!(
            json(&r)["message"],
            "The text is too long for one request (limit 512 KiB)."
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    /// The longest text each form allows, in the widest JSON form, is judged by its own rule.
    #[test]
    fn advertised_limits_never_413() {
        let (ctx, parent, token) = fixture_hub(&[]);
        let id = intent_at(&ctx, "Limits", "deploy");
        let wide = |n: usize| "\u{1}".repeat(n);
        let answers: serde_json::Map<String, serde_json::Value> = (0..8)
            .map(|i| (format!("q{i}"), serde_json::json!({"text": wide(2000)})))
            .collect();
        let posts = [
            (
                "answer",
                serde_json::json!({"turn": 1, "answers": answers, "note": wide(8000)}),
            ),
            (
                "gate",
                serde_json::json!({"stage": "deploy", "decision": "reject", "revision": "r", "reason": wide(2000)}),
            ),
            (
                "back",
                serde_json::json!({"to": "plan", "reason": wide(2000)}),
            ),
            ("close", serde_json::json!({"reason": wide(2000)})),
        ];
        for (route, body) in posts {
            let r = post(
                &ctx,
                &format!("/api/intents/{id}/{route}"),
                &body.to_string(),
                &token,
            );
            assert!(![404, 413].contains(&r.status), "{route}: {}", r.status);
        }
        let r = put(
            &ctx,
            DESIGN_PUT,
            &ext_body(&wide(32 * 1024), None, None),
            &token,
        );
        assert!(![404, 413].contains(&r.status), "extension: {}", r.status);
        std::fs::remove_dir_all(parent).unwrap();
    }
}

//! A local proxy so `claude -p` (Anthropic Messages only) can use an `endpoint` AI profile with
//! `"format": "openai"` (Chat Completions). One process-wide listener on 127.0.0.1; each
//! (hub, profile) gets a random route token that the session sends as its Anthropic key. The
//! real key is read from the keychain per request and never leaves this process except upstream.
//! Sessions started by this process lose the proxy when it exits.

use crate::ai_http::{self, Upstream};
use crate::keychain::Keychain;
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const HEAD_CAP: usize = 64 * 1024;
const BODY_CAP: usize = 32 * 1024 * 1024;
const UPSTREAM_SECS: u64 = 600;

#[derive(Clone)]
struct Route {
    token: String,
    root: PathBuf,
    kc: Keychain,
    profile: String,
}

/// Where a route's requests go: the chat completions URL, the key, the model ids the profile
/// maps, and the one a stray Claude model id is sent as.
struct Target {
    url: String,
    key: String,
    mapped: Vec<String>,
    fallback: Option<String>,
}

/// The model to ask upstream for: a `claude-*` id the profile does not map (Claude Code's own
/// default, say for a background task) becomes the profile's fallback model.
fn upstream_model(requested: &str, t: &Target) -> String {
    match &t.fallback {
        Some(f) if requested.starts_with("claude-") && !t.mapped.iter().any(|m| m == requested) => {
            f.clone()
        }
        _ => requested.to_owned(),
    }
}

type Resolve = fn(&Route) -> Result<Target, String>;
type Call = fn(&str, &[(String, String)], &[u8]) -> Result<Upstream, String>;

struct Server {
    port: u16,
    routes: Mutex<Vec<Route>>,
    resolve: Resolve,
    call: Call,
}

static PROXY: OnceLock<Result<Arc<Server>, String>> = OnceLock::new();

/// Starts the proxy once and registers (or reuses) the route of `root` + `profile`:
/// `(base_url, route_token)` for `ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN`.
pub fn route(root: &Path, kc: &Keychain, profile: &str) -> Result<(String, String), String> {
    let server = PROXY
        .get_or_init(|| start(resolve_profile, call_upstream))
        .clone()?;
    let token = server.register(root, kc, profile)?;
    Ok((format!("http://127.0.0.1:{}", server.port), token))
}

fn start(resolve: Resolve, call: Call) -> Result<Arc<Server>, String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("cannot start the AI proxy: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("cannot start the AI proxy: {e}"))?
        .port();
    let server = Arc::new(Server {
        port,
        routes: Mutex::new(Vec::new()),
        resolve,
        call,
    });
    let s = server.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || s.serve(conn));
        }
    });
    Ok(server)
}

fn resolve_profile(r: &Route) -> Result<Target, String> {
    let ai = crate::ai::load(&r.root)?;
    let p = ai
        .profiles
        .iter()
        .find(|p| p.name == r.profile)
        .ok_or_else(|| format!("AI profile {} does not exist", r.profile))?;
    let base = p
        .base_url
        .as_deref()
        .ok_or_else(|| format!("AI profile {} has no base_url", r.profile))?;
    let key = crate::ai::key(&r.root, &r.kc, &r.profile)?
        .ok_or_else(|| format!("AI profile {}: no key set", r.profile))?;
    let mapped: Vec<String> = p.models.iter().map(|(_, m)| m.clone()).collect();
    let fallback = p
        .default_model
        .as_deref()
        .map(|d| p.mapped(d).unwrap_or(d).to_owned())
        .or_else(|| p.mapped("sonnet").map(str::to_owned))
        .or_else(|| mapped.first().cloned());
    Ok(Target {
        url: format!("{}/chat/completions", base.trim_end_matches('/')),
        key,
        mapped,
        fallback,
    })
}

fn call_upstream(url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Upstream, String> {
    ai_http::send("POST", url, headers, Some(body), UPSTREAM_SECS)
}

fn new_token(bytes: usize) -> Result<String, String> {
    let mut b = vec![0u8; bytes];
    crate::util::os_random(&mut b).map_err(|e| format!("no random source: {e}"))?;
    Ok(crate::util::hex(&b))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---- HTTP/1.1 server (one request per connection) ----

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(r: &mut impl BufRead) -> Result<Request, String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let n = r.read_until(b'\n', &mut head).map_err(|e| e.to_string())?;
        if n == 0 || head.len() > HEAD_CAP {
            return Err("bad request head".into());
        }
    }
    let text = String::from_utf8(head).map_err(|_| "bad request head".to_owned())?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default().to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let mut req = Request {
        method,
        path,
        headers,
        body: Vec::new(),
    };
    if req
        .header("transfer-encoding")
        .is_some_and(|t| t.eq_ignore_ascii_case("chunked"))
    {
        req.body = read_chunked(r)?;
    } else if let Some(n) = req.header("content-length") {
        let n: usize = n.parse().map_err(|_| "bad content-length".to_owned())?;
        if n > BODY_CAP {
            return Err("body too large".into());
        }
        req.body = vec![0; n];
        r.read_exact(&mut req.body).map_err(|e| e.to_string())?;
    }
    Ok(req)
}

fn read_chunked(r: &mut impl BufRead) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    loop {
        let mut size = String::new();
        r.read_line(&mut size).map_err(|e| e.to_string())?;
        let hex = size.trim().split(';').next().unwrap_or_default();
        let n = usize::from_str_radix(hex, 16).map_err(|_| "bad chunk size".to_owned())?;
        if body.len() + n > BODY_CAP {
            return Err("body too large".into());
        }
        let mut chunk = vec![0; n + 2];
        if n == 0 {
            // Trailers end with an empty line.
            loop {
                let mut l = String::new();
                if r.read_line(&mut l).map_err(|e| e.to_string())? == 0 || l.trim().is_empty() {
                    return Ok(body);
                }
            }
        }
        r.read_exact(&mut chunk).map_err(|e| e.to_string())?;
        body.extend_from_slice(&chunk[..n]);
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Status",
    }
}

fn write_json(w: &mut impl Write, status: u16, v: &Value) {
    let body = v.to_string();
    let _ = write!(
        w,
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        reason(status),
        body.len()
    );
    let _ = w.flush();
}

/// The Anthropic error type of an HTTP status.
fn error_type(status: u16) -> &'static str {
    match status {
        400 | 413 | 422 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        429 => "rate_limit_error",
        529 | 503 => "overloaded_error",
        _ => "api_error",
    }
}

fn error_body(status: u16, message: &str) -> Value {
    json!({"type": "error", "error": {"type": error_type(status), "message": message}})
}

fn write_event(w: &mut impl Write, ev: &Value) -> std::io::Result<()> {
    let t = ev["type"].as_str().unwrap_or("message");
    write!(w, "event: {t}\ndata: {ev}\n\n")?;
    w.flush()
}

impl Server {
    fn register(&self, root: &Path, kc: &Keychain, profile: &str) -> Result<String, String> {
        let mut routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = routes
            .iter_mut()
            .find(|r| r.root == root && r.profile == profile)
        {
            r.kc = kc.clone();
            return Ok(r.token.clone());
        }
        let token = new_token(32)?;
        routes.push(Route {
            token: token.clone(),
            root: root.to_path_buf(),
            kc: kc.clone(),
            profile: profile.to_owned(),
        });
        Ok(token)
    }

    fn find(&self, presented: &str) -> Option<Route> {
        let routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        routes
            .iter()
            .find(|r| ct_eq(r.token.as_bytes(), presented.as_bytes()))
            .cloned()
    }

    /// Answers one request, then closes gracefully (a plain drop may reset the connection
    /// before the client has read the response).
    fn serve(&self, conn: TcpStream) {
        let Ok(mut out) = conn.try_clone() else {
            return;
        };
        let mut input = std::io::BufReader::new(conn);
        self.answer(&mut input, &mut out);
        let _ = out.shutdown(Shutdown::Write);
        let _ = out.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = std::io::copy(&mut input, &mut std::io::sink());
    }

    fn answer(&self, input: &mut impl BufRead, out: &mut TcpStream) {
        let req = match read_request(input) {
            Ok(r) => r,
            Err(e) => return write_json(out, 400, &error_body(400, &e)),
        };
        let presented = req
            .header("authorization")
            .and_then(|a| a.strip_prefix("Bearer "))
            .or_else(|| req.header("x-api-key"))
            .unwrap_or_default();
        let Some(route) = self.find(presented) else {
            return write_json(out, 401, &error_body(401, "invalid proxy token"));
        };
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/v1/messages") => self.messages(&route, &req.body, out),
            ("POST", "/v1/messages/count_tokens") => {
                write_json(out, 200, &json!({"input_tokens": req.body.len() / 4}))
            }
            _ => write_json(
                out,
                404,
                &error_body(404, &format!("{} {} is not served", req.method, req.path)),
            ),
        }
    }

    fn messages(&self, route: &Route, body: &[u8], out: &mut TcpStream) {
        let Ok(areq) = serde_json::from_slice::<Value>(body) else {
            return write_json(out, 400, &error_body(400, "the body is not JSON"));
        };
        let target = match (self.resolve)(route) {
            Ok(t) => t,
            Err(e) => return write_json(out, 500, &error_body(500, &e)),
        };
        let secrets = [target.key.clone()];
        let mask = |s: &str| crate::util::mask_secrets(s, &secrets);
        let stream = areq["stream"] == true;
        let model = areq["model"].as_str().unwrap_or_default().to_owned();
        let mut oreq = to_openai(&areq);
        oreq["model"] = json!(upstream_model(&model, &target));
        let mut headers = vec![
            ("Authorization".to_owned(), format!("Bearer {}", target.key)),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ];
        if stream {
            headers.push(("Accept".into(), "text/event-stream".into()));
        }
        let mut up = match (self.call)(&target.url, &headers, oreq.to_string().as_bytes()) {
            Ok(u) => u,
            Err(e) => return write_json(out, 502, &error_body(502, &mask(&e))),
        };
        if !(200..300).contains(&up.status) {
            let status = up.status;
            let text = up.read_all().unwrap_or_default();
            let msg = upstream_message(&text);
            return write_json(out, status, &error_body(status, &mask(&msg)));
        }
        if !stream {
            let text = match up.read_all() {
                Ok(t) => t,
                Err(e) => return write_json(out, 502, &error_body(502, &mask(&e))),
            };
            return match serde_json::from_slice::<Value>(&text) {
                Ok(v) => write_json(out, 200, &from_openai(&v, &model)),
                Err(_) => write_json(out, 502, &error_body(502, &mask(&upstream_message(&text)))),
            };
        }
        let _ = Self::relay(&mut up, &model, out);
    }

    /// Writes the SSE head, then the translated events as upstream lines arrive.
    fn relay(up: &mut Upstream, model: &str, out: &mut TcpStream) -> std::io::Result<()> {
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
        )?;
        let mut st = StreamState::new(model, &message_id());
        for ev in st.start() {
            write_event(out, &ev)?;
        }
        let mut line = String::new();
        loop {
            line.clear();
            if up.body().read_line(&mut line)? == 0 {
                break;
            }
            for ev in st.on_line(&line) {
                write_event(out, &ev)?;
            }
        }
        for ev in st.finish() {
            write_event(out, &ev)?;
        }
        Ok(())
    }
}

/// `error.message` of an upstream error body, else its first 300 characters.
fn upstream_message(text: &[u8]) -> String {
    let v: Value = serde_json::from_slice(text).unwrap_or(Value::Null);
    v["error"]["message"]
        .as_str()
        .or_else(|| v["error"].as_str())
        .or_else(|| v["message"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| String::from_utf8_lossy(text).chars().take(300).collect())
}

fn message_id() -> String {
    format!(
        "msg_{}",
        new_token(12).unwrap_or_else(|_| crate::util::now_ms().to_string())
    )
}

// ---- Translation: Anthropic Messages request → OpenAI Chat Completions request ----

/// Text of a `system` value or a `tool_result` content: a string, or text blocks joined.
fn plain_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn image_part(b: &Value) -> Option<Value> {
    let s = &b["source"];
    let url = match s["type"].as_str()? {
        "base64" => format!(
            "data:{};base64,{}",
            s["media_type"].as_str()?,
            s["data"].as_str()?
        ),
        "url" => s["url"].as_str()?.to_owned(),
        _ => return None,
    };
    Some(json!({"type": "image_url", "image_url": {"url": url}}))
}

/// One Anthropic user message: tool results as `tool` messages first, then the rest. A `tool`
/// message holds only text, so the images of a result go first into the user message after it.
fn user_messages(content: &[Value], out: &mut Vec<Value>) {
    let of_results = content.iter().filter(|b| b["type"] == "tool_result");
    let mut parts: Vec<Value> = of_results
        .filter_map(|b| b["content"].as_array())
        .flatten()
        .filter(|b| b["type"] == "image")
        .filter_map(image_part)
        .collect();
    for b in content {
        match b["type"].as_str() {
            Some("tool_result") => {
                let text = plain_text(&b["content"]);
                let text = if b["is_error"] == true {
                    format!("Error: {text}")
                } else {
                    text
                };
                out.push(
                    json!({"role": "tool", "tool_call_id": b["tool_use_id"], "content": text}),
                );
            }
            Some("text") => parts.push(json!({"type": "text", "text": b["text"]})),
            Some("image") => parts.extend(image_part(b)),
            _ => {}
        }
    }
    if parts.is_empty() {
        return;
    }
    let content = if parts.iter().all(|p| p["type"] == "text") {
        Value::String(
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    } else {
        Value::Array(parts)
    };
    out.push(json!({"role": "user", "content": content}));
}

fn assistant_message(content: &[Value]) -> Value {
    let text: String = content
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    let calls: Vec<Value> = content
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| {
            json!({"id": b["id"], "type": "function",
                "function": {"name": b["name"], "arguments": b["input"].to_string()}})
        })
        .collect();
    let mut m = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { Value::String(text) }});
    if !calls.is_empty() {
        m["tool_calls"] = Value::Array(calls);
    }
    m
}

fn tool_choice(c: &Value) -> Option<Value> {
    Some(match c["type"].as_str()? {
        "auto" => json!("auto"),
        "any" => json!("required"),
        "none" => json!("none"),
        "tool" => json!({"type": "function", "function": {"name": c["name"]}}),
        _ => return None,
    })
}

/// The Chat Completions body of an Anthropic Messages body.
fn to_openai(req: &Value) -> Value {
    let mut messages = Vec::new();
    let system = plain_text(&req["system"]);
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }
    for m in req["messages"].as_array().into_iter().flatten() {
        let blocks = match &m["content"] {
            Value::String(s) => vec![json!({"type": "text", "text": s})],
            Value::Array(a) => a.clone(),
            _ => Vec::new(),
        };
        if m["role"] == "assistant" {
            messages.push(assistant_message(&blocks));
        } else {
            user_messages(&blocks, &mut messages);
        }
    }
    let mut o = Map::new();
    o.insert("model".into(), req["model"].clone());
    o.insert("messages".into(), Value::Array(messages));
    let tools: Vec<Value> = req["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t.get("input_schema").is_some())
        .map(|t| {
            json!({"type": "function", "function": {"name": t["name"],
                "description": t["description"].as_str().unwrap_or_default(), "parameters": t["input_schema"]}})
        })
        .collect();
    if !tools.is_empty() {
        o.insert("tools".into(), Value::Array(tools));
        if let Some(c) = tool_choice(&req["tool_choice"]) {
            o.insert("tool_choice".into(), c);
        }
    }
    for (from, to) in [
        ("max_tokens", "max_tokens"),
        ("temperature", "temperature"),
        ("top_p", "top_p"),
        ("stop_sequences", "stop"),
    ] {
        if let Some(v) = req.get(from).filter(|v| !v.is_null()) {
            o.insert(to.into(), v.clone());
        }
    }
    if let Some(level) = req["output_config"]["effort"].as_str() {
        o.insert("reasoning_effort".into(), json!(level));
    }
    // Only what a profile sets. Claude Code's own `enabled` and `adaptive` are forms of the
    // Anthropic format, which another server could refuse.
    if req["thinking"]["type"] == "disabled" {
        o.insert("thinking".into(), json!({"type": "disabled"}));
    }
    if req["stream"] == true {
        o.insert("stream".into(), json!(true));
        o.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Value::Object(o)
}

// ---- Translation: OpenAI response → Anthropic response ----

fn stop_reason(finish: &str) -> &'static str {
    match finish {
        "length" => "max_tokens",
        "tool_calls" | "function_call" => "tool_use",
        _ => "end_turn",
    }
}

fn parsed_args(args: &Value) -> Value {
    args.as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// The Anthropic message of a non-streamed Chat Completions response.
fn from_openai(resp: &Value, model: &str) -> Value {
    let msg = &resp["choices"][0]["message"];
    let mut content = Vec::new();
    if let Some(t) = msg["content"].as_str().filter(|t| !t.is_empty()) {
        content.push(json!({"type": "text", "text": t}));
    }
    for c in msg["tool_calls"].as_array().into_iter().flatten() {
        content.push(
            json!({"type": "tool_use", "id": c["id"], "name": c["function"]["name"],
            "input": parsed_args(&c["function"]["arguments"])}),
        );
    }
    let finish = resp["choices"][0]["finish_reason"]
        .as_str()
        .unwrap_or("stop");
    json!({"id": message_id(), "type": "message", "role": "assistant", "model": model,
        "content": content, "stop_reason": stop_reason(finish), "stop_sequence": null,
        "usage": {"input_tokens": resp["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
                  "output_tokens": resp["usage"]["completion_tokens"].as_u64().unwrap_or(0)}})
}

/// The open content block of a stream.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Text,
    Tool(u64),
}

/// OpenAI stream chunks → Anthropic stream events.
struct StreamState {
    model: String,
    id: String,
    open: Option<Open>,
    index: u64,
    stop: Option<&'static str>,
    input_tokens: u64,
    output_tokens: u64,
}

impl StreamState {
    fn new(model: &str, id: &str) -> StreamState {
        StreamState {
            model: model.to_owned(),
            id: id.to_owned(),
            open: None,
            index: 0,
            stop: None,
            input_tokens: 0,
            output_tokens: 0,
        }
    }

    fn start(&self) -> Vec<Value> {
        vec![
            json!({"type": "message_start", "message": {"id": self.id, "type": "message", "role": "assistant",
                "model": self.model, "content": [], "stop_reason": null, "stop_sequence": null,
                "usage": {"input_tokens": 0, "output_tokens": 0}}}),
            json!({"type": "ping"}),
        ]
    }

    fn close(&mut self, out: &mut Vec<Value>) {
        if self.open.take().is_some() {
            out.push(json!({"type": "content_block_stop", "index": self.index}));
            self.index += 1;
        }
    }

    /// Opens `want` unless it is already open, closing the previous block first.
    fn ensure(&mut self, want: Open, block: Value, out: &mut Vec<Value>) {
        if self.open == Some(want) {
            return;
        }
        self.close(out);
        out.push(
            json!({"type": "content_block_start", "index": self.index, "content_block": block}),
        );
        self.open = Some(want);
    }

    /// One upstream SSE line.
    fn on_line(&mut self, line: &str) -> Vec<Value> {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            return Vec::new();
        };
        if data == "[DONE]" {
            return Vec::new();
        }
        match serde_json::from_str::<Value>(data) {
            Ok(v) => self.on_chunk(&v),
            Err(_) => Vec::new(),
        }
    }

    fn on_chunk(&mut self, v: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(e) = v.get("error") {
            let msg = e["message"].as_str().unwrap_or("upstream error");
            out.push(json!({"type": "error", "error": {"type": "api_error", "message": msg}}));
            return out;
        }
        if let Some(u) = v["usage"].as_object() {
            self.input_tokens = u
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(self.input_tokens);
            self.output_tokens = u
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(self.output_tokens);
        }
        let choice = &v["choices"][0];
        let delta = &choice["delta"];
        if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.ensure(Open::Text, json!({"type": "text", "text": ""}), &mut out);
            out.push(json!({"type": "content_block_delta", "index": self.index,
                "delta": {"type": "text_delta", "text": t}}));
        }
        for tc in delta["tool_calls"].as_array().into_iter().flatten() {
            let i = tc["index"].as_u64().unwrap_or(0);
            let id = tc["id"]
                .as_str()
                .map_or_else(|| format!("toolu_{i}_{}", self.id), str::to_owned);
            let block = json!({"type": "tool_use", "id": id,
                "name": tc["function"]["name"].as_str().unwrap_or_default(), "input": {}});
            self.ensure(Open::Tool(i), block, &mut out);
            if let Some(a) = tc["function"]["arguments"]
                .as_str()
                .filter(|a| !a.is_empty())
            {
                out.push(json!({"type": "content_block_delta", "index": self.index,
                    "delta": {"type": "input_json_delta", "partial_json": a}}));
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            self.stop = Some(stop_reason(f));
        }
        out
    }

    fn finish(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        self.close(&mut out);
        out.push(json!({"type": "message_delta",
            "delta": {"stop_reason": self.stop.unwrap_or("end_turn"), "stop_sequence": null},
            "usage": {"input_tokens": self.input_tokens, "output_tokens": self.output_tokens}}));
        out.push(json!({"type": "message_stop"}));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn request_translation() {
        let a = json!({
            "model": "gpt-x", "max_tokens": 100, "stream": true, "stop_sequences": ["END"],
            "system": [{"type": "text", "text": "be brief", "cache_control": {"type": "ephemeral"}}],
            "thinking": {"type": "enabled"}, "metadata": {"user_id": "u"},
            "tools": [{"name": "Read", "description": "read a file", "input_schema": {"type": "object"}},
                      {"type": "web_search_20250305", "name": "web_search"}],
            "tool_choice": {"type": "any"},
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": "hmm"},
                    {"type": "text", "text": "reading"},
                    {"type": "tool_use", "id": "t1", "name": "Read", "input": {"path": "a"}}]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "data"}]},
                    {"type": "tool_result", "tool_use_id": "t2", "content": "boom", "is_error": true},
                    {"type": "text", "text": "and this"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAA"}}]}
            ]
        });
        assert_eq!(
            to_openai(&a),
            json!({
                "model": "gpt-x",
                "messages": [
                    {"role": "system", "content": "be brief"},
                    {"role": "user", "content": "hi"},
                    {"role": "assistant", "content": "reading", "tool_calls": [
                        {"id": "t1", "type": "function", "function": {"name": "Read", "arguments": "{\"path\":\"a\"}"}}]},
                    {"role": "tool", "tool_call_id": "t1", "content": "data"},
                    {"role": "tool", "tool_call_id": "t2", "content": "Error: boom"},
                    {"role": "user", "content": [
                        {"type": "text", "text": "and this"},
                        {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAA"}}]}
                ],
                "tools": [{"type": "function", "function": {"name": "Read", "description": "read a file", "parameters": {"type": "object"}}}],
                "tool_choice": "required",
                "max_tokens": 100,
                "stop": ["END"],
                "stream": true,
                "stream_options": {"include_usage": true}
            })
        );
    }

    /// AC24
    #[test]
    fn tool_result_image_and_level_are_translated() {
        let image = |data: &str| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}});
        let url = |data: &str| json!({"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{data}")}});
        let request = json!({
            "model": "m", "output_config": {"effort": "max"}, "thinking": {"type": "disabled"},
            "messages": [{"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "a.png"}, image("AAA")]},
                {"type": "tool_result", "tool_use_id": "t2", "content": [image("BBB")]},
                {"type": "text", "text": "next"}]}]
        });
        assert_eq!(
            to_openai(&request),
            json!({
                "model": "m",
                "messages": [
                    {"role": "tool", "tool_call_id": "t1", "content": "a.png"},
                    {"role": "tool", "tool_call_id": "t2", "content": ""},
                    {"role": "user", "content": [url("AAA"), url("BBB"), {"type": "text", "text": "next"}]}
                ],
                "reasoning_effort": "max",
                "thinking": {"type": "disabled"}
            })
        );
    }

    #[test]
    fn tool_choice_table() {
        for (a, o) in [
            (json!({"type": "auto"}), json!("auto")),
            (json!({"type": "none"}), json!("none")),
            (
                json!({"type": "tool", "name": "X"}),
                json!({"type": "function", "function": {"name": "X"}}),
            ),
        ] {
            assert_eq!(tool_choice(&a), Some(o));
        }
        assert_eq!(tool_choice(&Value::Null), None);
    }

    #[test]
    fn response_translation() {
        let r = json!({"choices": [{"finish_reason": "tool_calls", "message": {"content": "ok",
            "tool_calls": [{"id": "c1", "function": {"name": "Bash", "arguments": "{\"cmd\":\"ls\"}"}},
                           {"id": "c2", "function": {"name": "Bad", "arguments": "not json"}}]}}],
            "usage": {"prompt_tokens": 7, "completion_tokens": 3}});
        let mut a = from_openai(&r, "m1");
        assert!(a["id"].as_str().unwrap().starts_with("msg_"));
        a["id"] = json!("x");
        assert_eq!(
            a,
            json!({"id": "x", "type": "message", "role": "assistant", "model": "m1",
                "content": [{"type": "text", "text": "ok"},
                    {"type": "tool_use", "id": "c1", "name": "Bash", "input": {"cmd": "ls"}},
                    {"type": "tool_use", "id": "c2", "name": "Bad", "input": {}}],
                "stop_reason": "tool_use", "stop_sequence": null,
                "usage": {"input_tokens": 7, "output_tokens": 3}})
        );
        let len = from_openai(
            &json!({"choices": [{"finish_reason": "length", "message": {"content": ""}}]}),
            "m",
        );
        assert_eq!(len["stop_reason"], "max_tokens");
        assert_eq!(len["content"], json!([]));
    }

    const SSE: &str = "\
data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}

: keep-alive
data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think\"}}]}
data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}
data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"Read\",\"arguments\":\"\"}}]}}]}
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"p\\\":\"}}]}}]}
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"1}\"}}]}}]}
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"c2\",\"function\":{\"name\":\"Ls\",\"arguments\":\"{}\"}}]}}]}
data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":5}}
data: [DONE]
";

    fn stream_events(sse: &str) -> Vec<Value> {
        let mut st = StreamState::new("m1", "msg_1");
        let mut evs = st.start();
        for line in sse.lines() {
            evs.extend(st.on_line(line));
        }
        evs.extend(st.finish());
        evs
    }

    #[test]
    fn stream_translation() {
        assert_eq!(
            stream_events(SSE),
            vec![
                json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant",
                    "model": "m1", "content": [], "stop_reason": null, "stop_sequence": null,
                    "usage": {"input_tokens": 0, "output_tokens": 0}}}),
                json!({"type": "ping"}),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hel"}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "lo"}}),
                json!({"type": "content_block_stop", "index": 0}),
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "c1", "name": "Read", "input": {}}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "{\"p\":"}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "1}"}}),
                json!({"type": "content_block_stop", "index": 1}),
                json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "c2", "name": "Ls", "input": {}}}),
                json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{}"}}),
                json!({"type": "content_block_stop", "index": 2}),
                json!({"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": null},
                    "usage": {"input_tokens": 11, "output_tokens": 5}}),
                json!({"type": "message_stop"}),
            ]
        );
    }

    #[test]
    fn chunked_body_reads() {
        let mut r = std::io::Cursor::new(b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n".to_vec());
        assert_eq!(read_chunked(&mut r).unwrap(), b"Wikipedia");
    }

    // ---- End to end against a fake upstream (no network, no curl) ----

    fn fake_resolve(r: &Route) -> Result<Target, String> {
        Ok(Target {
            url: format!("https://up.test/{}/chat/completions", r.profile),
            key: "sk-real-upstream-key-1234".into(),
            mapped: vec![],
            fallback: None,
        })
    }

    #[test]
    fn stray_claude_model_falls_back() {
        let t = Target {
            url: String::new(),
            key: String::new(),
            mapped: vec!["gpt-5".into(), "claude-proxy-x".into()],
            fallback: Some("gpt-5".into()),
        };
        assert_eq!(upstream_model("claude-haiku-5-5", &t), "gpt-5");
        assert_eq!(upstream_model("claude-proxy-x", &t), "claude-proxy-x");
        assert_eq!(upstream_model("gpt-5-mini", &t), "gpt-5-mini");
        let none = Target {
            fallback: None,
            ..t
        };
        assert_eq!(
            upstream_model("claude-haiku-5-5", &none),
            "claude-haiku-5-5"
        );
    }

    /// Checks the upstream call, then answers per requested `model`.
    fn fake_call(url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Upstream, String> {
        assert_eq!(url, "https://up.test/corp/chat/completions");
        assert!(headers.contains(&(
            "Authorization".into(),
            "Bearer sk-real-upstream-key-1234".into()
        )));
        let req: Value = serde_json::from_slice(body).unwrap();
        Ok(match req["model"].as_str().unwrap() {
            "plain" => Upstream::fixed(
                200,
                json!({"choices": [{"finish_reason": "stop", "message": {"content": "pong"}}],
                    "usage": {"prompt_tokens": 2, "completion_tokens": 1}})
                .to_string()
                .as_bytes(),
            ),
            "stream" => Upstream::fixed(200, SSE.as_bytes()),
            _ => Upstream::fixed(
                401,
                br#"{"error":{"message":"bad key sk-real-upstream-key-1234"}}"#,
            ),
        })
    }

    fn post(port: u16, path: &str, auth: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: x\r\nx-api-key: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let status = resp[9..12].parse().unwrap();
        let body = resp.split_once("\r\n\r\n").unwrap().1.to_owned();
        (status, body)
    }

    #[test]
    fn proxy_end_to_end() {
        let server = start(fake_resolve, fake_call).unwrap();
        let kc = Keychain::Missing("none".into());
        let root = Path::new("/hub");
        let token = server.register(root, &kc, "corp").unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(server.register(root, &kc, "corp").unwrap(), token);
        let p = server.port;

        let (s, b) = post(p, "/v1/messages", "wrong", "{}");
        assert_eq!((s, error_type(s)), (401, "authentication_error"));
        assert!(b.contains("authentication_error"));

        let (s, b) = post(
            p,
            "/v1/messages?beta=true",
            &token,
            r#"{"model":"plain","messages":[{"role":"user","content":"ping"}]}"#,
        );
        assert_eq!(s, 200);
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["content"], json!([{"type": "text", "text": "pong"}]));
        assert_eq!(v["usage"], json!({"input_tokens": 2, "output_tokens": 1}));

        let (s, b) = post(
            p,
            "/v1/messages",
            &token,
            r#"{"model":"stream","stream":true,"messages":[]}"#,
        );
        assert_eq!(s, 200);
        let events: Vec<&str> = b
            .lines()
            .filter_map(|l| l.strip_prefix("event: "))
            .collect();
        assert_eq!(events.first(), Some(&"message_start"));
        assert_eq!(events.last(), Some(&"message_stop"));
        assert_eq!(events.len(), stream_events(SSE).len());

        let (s, b) = post(
            p,
            "/v1/messages",
            &token,
            r#"{"model":"other","messages":[]}"#,
        );
        assert_eq!(s, 401);
        assert!(b.contains("bad key …1234"), "{b}");
        assert!(!b.contains("sk-real-upstream-key-1234"));

        let (s, b) = post(p, "/v1/messages/count_tokens", &token, "12345678");
        assert_eq!((s, b.as_str()), (200, r#"{"input_tokens":2}"#));

        let (s, _) = post(p, "/v1/models", &token, "");
        assert_eq!(s, 404);
    }

    /// The real `curl` (on CI and dev machines) through `ai_http::send`: config quoting, the
    /// header on stdin and the response head parse.
    #[test]
    fn curl_round_trip() {
        let server = start(fake_resolve, fake_call).unwrap();
        let token = server
            .register(
                Path::new("/hub2"),
                &Keychain::Missing("none".into()),
                "corp",
            )
            .unwrap();
        let body = "{\"q\":\"a \\\"quoted\\\" \\\\ value\",\"x\":\"@file\"}";
        let mut up = ai_http::send(
            "POST",
            &format!("http://127.0.0.1:{}/v1/messages/count_tokens", server.port),
            &[("x-api-key".into(), token)],
            Some(body.as_bytes()),
            10,
        )
        .unwrap();
        assert_eq!(up.status, 200);
        assert!(up
            .headers
            .contains(&("content-type".into(), "application/json".into())));
        let mut text = String::new();
        up.body().read_to_string(&mut text).unwrap();
        assert_eq!(text, format!("{{\"input_tokens\":{}}}", body.len() / 4));
    }
}

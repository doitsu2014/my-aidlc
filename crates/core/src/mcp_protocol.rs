//! JSON-RPC 2.0 over stdio for the MCP server: framing (FN-010), per-request era
//! dispatch (FN-011) and the serve loop (FN-012). Hand-rolled on purpose (ADR-001); the
//! `(method, params) -> Result<Value, Value>` boundary keeps an SDK swap contained.

use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};

/// Per-line cap (CFG-006).
pub const MAX_LINE_BYTES: usize = 1 << 20;

/// What the protocol layer needs from the tool adapter. Generic over the adapter's
/// context so this module does not depend on `tools.rs` (IF-005, ToolContext).
pub struct ToolHost<C> {
    pub list: fn() -> Value,
    /// `None` means unknown tool. `Ok`/`Err` carry structuredContent objects.
    pub call: fn(&C, &str, &Value) -> Option<Result<Value, Value>>,
    /// Called once per error reply, after it was written and flushed (FN-030). The code is
    /// a fixed name, so no frame text can reach an observer.
    pub on_error: fn(&C, &'static str),
}

const LEGACY: &[&str] = &["2025-11-25", "2025-06-18"]; // newest first
const MODERN: &[&str] = &["2026-07-28"];
const PV: &str = "io.modelcontextprotocol/protocolVersion";
const CAPS: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

enum Frame {
    Eof,
    Line(String),
    Oversized,
    BadUtf8,
}

/// FN-010: one bounded line. Blank lines are skipped; a trailing `\r` is stripped; an
/// oversized line is drained to its newline so the session continues. I/O errors end it.
fn read_frame<R: BufRead>(r: &mut R) -> Frame {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        // room for MAX_LINE_BYTES of content plus an optional CR and the LF
        let cap = MAX_LINE_BYTES as u64 + 2;
        let n = match (&mut *r).take(cap).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return Frame::Eof,
            Ok(n) => n as u64,
        };
        let newline = buf.last() == Some(&b'\n');
        if newline {
            buf.pop();
        }
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
        if buf.len() > MAX_LINE_BYTES || (!newline && n == cap) {
            // drain the remainder of the line without keeping it
            let mut more = newline;
            while !more {
                buf.clear();
                match (&mut *r).take(cap).read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => more = buf.last() == Some(&b'\n'),
                }
            }
            return Frame::Oversized;
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        return match String::from_utf8(std::mem::take(&mut buf)) {
            Ok(line) => Frame::Line(line),
            Err(_) => Frame::BadUtf8,
        };
    }
}

fn error(code: i64, message: &str, data: Option<Value>) -> Value {
    let mut e = json!({"code": code, "message": message});
    if let Some(d) = data {
        e["data"] = d;
    }
    e
}

fn frame_error(id: Value, e: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": e})
}

fn server_info() -> Value {
    json!({"name": "dtech-aidlc-mcp", "version": env!("CARGO_PKG_VERSION")})
}

fn tool_result(r: Result<Value, Value>) -> Value {
    let (v, is_error) = match r {
        Ok(v) => (v, false),
        Err(v) => (v, true),
    };
    json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": is_error})
}

/// The era-independent handlers: `(method, params) -> Result<Value, Value>`.
fn call_method<C>(
    host: &ToolHost<C>,
    ctx: &C,
    method: &str,
    params: &Value,
) -> Result<Value, Value> {
    match method {
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": (host.list)()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Err(error(-32602, "tools/call requires a string name", None));
            };
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            if !args.is_object() {
                return Err(error(-32602, "arguments must be an object", None));
            }
            match (host.call)(ctx, name, args) {
                None => Err(error(-32602, &format!("Unknown tool: {name}"), None)),
                Some(r) => Ok(tool_result(r)),
            }
        }
        _ => Err(error(-32601, &format!("Method not found: {method}"), None)),
    }
}

/// FN-011: per-request era detection (ADR-005 rule 4) and modern result stamping.
fn dispatch<C>(
    initialized: &mut bool,
    host: &ToolHost<C>,
    ctx: &C,
    method: &str,
    params: &Value,
) -> Result<Value, Value> {
    if method == "initialize" {
        let Some(asked) = params.get("protocolVersion").and_then(Value::as_str) else {
            return Err(error(
                -32602,
                "initialize requires a string protocolVersion",
                None,
            ));
        };
        let v = LEGACY
            .iter()
            .find(|x| **x == asked)
            .copied()
            .unwrap_or(LEGACY[0]);
        *initialized = true;
        return Ok(
            json!({"protocolVersion": v, "capabilities": {"tools": {}}, "serverInfo": server_info()}),
        );
    }
    let meta = match params.get("_meta") {
        None => None,
        Some(m) if m.is_object() => Some(m),
        Some(_) => return Err(error(-32602, "_meta must be an object", None)),
    };
    let Some(version) = meta.and_then(|m| m.get(PV)) else {
        // legacy era (key absent)
        return match method {
            "ping" => Ok(json!({})),
            _ if !*initialized => Err(error(
                -32602,
                "Send initialize (supported: 2025-11-25, 2025-06-18) or include _meta io.modelcontextprotocol/protocolVersion and io.modelcontextprotocol/clientCapabilities (supported: 2026-07-28)",
                None,
            )),
            "tools/list" | "tools/call" => call_method(host, ctx, method, params),
            _ => Err(error(-32601, &format!("Method not found: {method}"), None)),
        };
    };
    // modern era (key present): validate _meta before touching the method
    let version = match (version.as_str(), meta.and_then(|m| m.get(CAPS))) {
        (Some(v), Some(c)) if c.is_object() => v,
        _ => {
            return Err(error(
                -32602,
                "request _meta must carry io.modelcontextprotocol/protocolVersion (string) and io.modelcontextprotocol/clientCapabilities (object)",
                Some(json!({"supported": MODERN})),
            ))
        }
    };
    if !MODERN.contains(&version) {
        return Err(error(
            -32022,
            "Unsupported protocol version",
            Some(json!({"supported": MODERN, "requested": version})),
        ));
    }
    let mut out = match method {
        "server/discover" => json!({"supportedVersions": MODERN, "capabilities": {"tools": {}}}),
        "tools/list" | "tools/call" => call_method(host, ctx, method, params)?,
        _ => return Err(error(-32601, &format!("Method not found: {method}"), None)),
    };
    if method != "tools/call" {
        out["ttlMs"] = json!(0);
        out["cacheScope"] = json!("private");
    }
    out["resultType"] = json!("complete");
    out["_meta"] = json!({ SERVER_INFO_KEY: server_info() });
    Ok(out)
}

/// Validate the envelope and answer one parsed message; `None` for notifications.
fn handle<C>(initialized: &mut bool, host: &ToolHost<C>, ctx: &C, msg: &Value) -> Option<Value> {
    let invalid = |id: Value| Some(frame_error(id, error(-32600, "Invalid request", None)));
    let Some(obj) = msg.as_object() else {
        return invalid(Value::Null);
    };
    // FN-011: echo a valid id verbatim, even when the envelope is otherwise invalid.
    let id = match obj.get("id") {
        None => None,
        Some(id) if id.is_string() || id.is_number() => Some(id.clone()),
        Some(_) => return invalid(Value::Null),
    };
    if obj.get("jsonrpc") != Some(&json!("2.0")) {
        return invalid(id.unwrap_or(Value::Null));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return invalid(id.unwrap_or(Value::Null));
    };
    // Notifications are never answered and never validated (ADR-005 rule 4e).
    let id = id?;
    let params = match obj.get("params") {
        None => json!({}),
        Some(p) if p.is_object() => p.clone(),
        Some(_) => {
            return Some(frame_error(
                id,
                error(-32602, "params must be an object", None),
            ))
        }
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch(initialized, host, ctx, method, &params)
    }))
    .unwrap_or_else(|_| Err(error(-32603, "Internal error", None)));
    Some(match r {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => frame_error(id, e),
    })
}

/// IF-015 protocol code names, the only error text an observer ever sees.
fn error_code_name(code: i64) -> &'static str {
    match code {
        -32700 => "parse_error",
        -32600 => "invalid_request",
        -32601 => "method_not_found",
        -32602 => "invalid_params",
        -32022 => "unsupported_protocol_version",
        -32603 => "internal_error",
        _ => "protocol_error",
    }
}

/// FN-012: serve until EOF (returns 0) or a stdout write error (returns 1). The only
/// stdout writer: one compact line plus flush per response.
pub fn serve<R: BufRead, W: Write, C>(
    mut input: R,
    mut output: W,
    host: &ToolHost<C>,
    ctx: &C,
) -> i32 {
    let mut initialized = false;
    loop {
        let frame = read_frame(&mut input);
        let oversized = matches!(frame, Frame::Oversized);
        let reply = match frame {
            Frame::Eof => return 0,
            Frame::Oversized => Some(frame_error(
                Value::Null,
                error(
                    -32600,
                    &format!("Invalid request: line exceeds {MAX_LINE_BYTES} bytes"),
                    None,
                ),
            )),
            Frame::BadUtf8 => Some(frame_error(Value::Null, error(-32700, "Parse error", None))),
            Frame::Line(l) => match serde_json::from_str::<Value>(&l) {
                Ok(msg) => handle(&mut initialized, host, ctx, &msg),
                Err(_) => Some(frame_error(Value::Null, error(-32700, "Parse error", None))),
            },
        };
        if let Some(v) = reply {
            if writeln!(output, "{v}")
                .and_then(|_| output.flush())
                .is_err()
            {
                return 1;
            }
            if let Some(code) = v.pointer("/error/code").and_then(Value::as_i64) {
                let name = if oversized {
                    "line_too_long"
                } else {
                    error_code_name(code)
                };
                (host.on_error)(ctx, name);
            }
        }
    }
}

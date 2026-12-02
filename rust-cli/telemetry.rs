//! Telemetry: one JSON line per workflow operation, written by the core library for both the
//! CLI and the MCP server, into `.dtech-aidlc/telemetry/events-<date>.jsonl`.
//! Trace = intent (`trace_id`), span = stage (`span_id` = `<intent>/<stage>`).
//! Events hold ids, names and timings only, never titles, notes or file content, so there is
//! nothing to redact. `DTECH_AIDLC_TELEMETRY=off` turns it off. A write failure never fails
//! the operation.

use crate::util;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 31;
const MAX_EVENTS: usize = 5000;

pub fn dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("telemetry")
}

pub fn enabled() -> bool {
    std::env::var("DTECH_AIDLC_TELEMETRY").map_or(true, |v| v != "off")
}

// ponytail: one file per day, never pruned. Add pruning when the folder grows enough to matter.
pub fn record(root: &Path, fields: Map<String, Value>) {
    if !enabled() {
        return;
    }
    let d = dir(root);
    // Never follow a symlinked state folder out of the project.
    for p in [root.join(".dtech-aidlc"), d.clone()] {
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return;
        }
    }
    if std::fs::create_dir_all(&d).is_err() {
        return;
    }
    let ignore = d.join(".gitignore");
    let ms = util::now_ms();
    let ts = util::iso(ms);
    let file = d.join(format!("events-{}.jsonl", &ts[..10]));
    for p in [&ignore, &file] {
        if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
            return;
        }
    }
    if !ignore.exists() {
        let _ = std::fs::write(&ignore, "*\n");
    }
    let mut m = Map::new();
    m.insert("v".into(), json!(1));
    m.insert("ts".into(), json!(ts));
    m.extend(fields);
    let line = Value::Object(m).to_string() + "\n";
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

/// Read events for the monitor. Query: `trace=<intent id>`, `session=<session id>`,
/// `limit=<1..=5000>` (default 1000). Filters are ANDed before the event limit.
/// Returns the newest `limit` events, oldest first. Errors are `(http status, code)`.
pub fn query(root: &Path, q: &str) -> Result<Value, (u16, &'static str)> {
    let mut trace = None;
    let mut session = None;
    let mut limit = 1000usize;
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some(("trace", v)) if util::valid_id(v) => trace = Some(v),
            Some(("session", v)) if crate::session_usage::valid_session_id(v) => session = Some(v),
            Some(("limit", v)) => {
                limit = v
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_EVENTS).contains(n))
                    .ok_or((400, "bad_query"))?
            }
            _ => return Err((400, "bad_query")),
        }
    }
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir(root)) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("events-") && n.ends_with(".jsonl"))
            })
            .collect(),
        Err(_) => vec![],
    };
    files.sort();
    let mut events = Vec::new();
    for f in &files[files.len().saturating_sub(MAX_FILES)..] {
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        for line in text.lines() {
            let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if trace.is_some_and(|t| v["trace_id"] != t) || session.is_some_and(|s| v["session_id"] != s) {
                continue;
            }
            events.push(v);
        }
    }
    let keep_from = events.len().saturating_sub(limit);
    Ok(json!({ "events": events.split_off(keep_from) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_rejects_unknown_keys_and_bad_values() {
        let root = std::env::temp_dir().join("dtech-aidlc-no-such-project");
        assert_eq!(query(&root, "").unwrap(), json!({"events": []}));
        for bad in ["x=1", "limit=0", "limit=99999", "trace=../x", "trace"] {
            assert_eq!(query(&root, bad).unwrap_err(), (400, "bad_query"), "{bad}");
        }
    }
}

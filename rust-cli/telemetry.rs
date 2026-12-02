//! Telemetry: one event per workflow operation, written by the core library for both the
//! CLI and the MCP server, into the SQLite store `.dtech-aidlc/telemetry/telemetry.db`
//! (see `store`). Old `events-<date>.jsonl` files are imported once and left in place.
//! Trace = intent (`trace_id`), span = stage (`span_id` = `<intent>/<stage>`).
//! Events hold ids, names and timings only, never titles, notes or file content, so there is
//! nothing to redact. `DTECH_AIDLC_TELEMETRY=off` turns it off. A write failure never fails
//! the operation.

use crate::{store, util};
use rusqlite::params_from_iter;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const MAX_EVENTS: usize = 5000;

pub fn dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("telemetry")
}

pub fn enabled() -> bool {
    std::env::var("DTECH_AIDLC_TELEMETRY").map_or(true, |v| v != "off")
}

/// Add the version and time to an event's fields.
pub fn stamp(fields: Map<String, Value>) -> Value {
    let mut m = Map::new();
    m.insert("v".into(), json!(1));
    m.insert("ts".into(), json!(util::iso(util::now_ms())));
    m.extend(fields);
    Value::Object(m)
}

pub fn record(root: &Path, fields: Map<String, Value>) {
    if enabled() {
        let _ = store::record_event(root, &stamp(fields));
    }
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
    let unavailable = |_| (503, "store_unavailable");
    let Some(c) = store::open_existing(root).map_err(|_| (503, "store_unavailable"))? else {
        return Ok(json!({ "events": [] }));
    };
    let mut args: Vec<String> = vec![];
    let mut sql = String::from("SELECT json FROM events WHERE 1=1");
    for (col, v) in [("trace_id", trace), ("session_id", session)] {
        if let Some(v) = v {
            args.push(v.to_owned());
            sql += &format!(" AND {col} = ?{}", args.len());
        }
    }
    args.push(limit.to_string());
    sql += &format!(" ORDER BY id DESC LIMIT CAST(?{} AS INTEGER)", args.len());
    let mut stmt = c.prepare(&sql).map_err(unavailable)?;
    let rows = stmt
        .query_map(params_from_iter(args.iter()), |r| r.get::<_, String>(0))
        .map_err(unavailable)?;
    let mut events = Vec::new();
    for r in rows {
        let text = r.map_err(unavailable)?;
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            events.push(v);
        }
    }
    events.reverse();
    Ok(json!({ "events": events }))
}

/// Usage per owner (an intent id, `(unattributed)` or `(shared)`) from `usage_turns`.
/// Query: `trace=<intent id>` only. A total is `null` when every row is unknown, never 0.
/// `status`: `available` when every row is, `unavailable` when no count of any row is known,
/// else `partial` (the totals add the known counts only).
pub fn usage(root: &Path, q: &str) -> Result<Value, (u16, &'static str)> {
    let mut trace = None;
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some(("trace", v)) if util::valid_id(v) => trace = Some(v),
            _ => return Err((400, "bad_query")),
        }
    }
    let unavailable = |_| (503, "store_unavailable");
    let Some(c) = store::open_existing(root).map_err(|_| (503, "store_unavailable"))? else {
        return Ok(json!({ "usage": [] }));
    };
    let mut stmt = c
        .prepare(
            "SELECT owner, SUM(input_tokens), SUM(output_tokens), SUM(cache_read_input_tokens),
                    SUM(cache_creation_input_tokens), COUNT(*), SUM(status='available'),
                    COUNT(DISTINCT session_id),
                    COUNT(input_tokens)+COUNT(output_tokens)+COUNT(cache_read_input_tokens)+COUNT(cache_creation_input_tokens)
             FROM usage_turns WHERE (?1 IS NULL OR owner = ?1) GROUP BY owner ORDER BY owner",
        )
        .map_err(unavailable)?;
    let rows = stmt
        .query_map([trace], |r| {
            let (turns, ok, known): (i64, i64, i64) = (r.get(5)?, r.get(6)?, r.get(8)?);
            let status = if ok == turns { "available" } else if known == 0 { "unavailable" } else { "partial" };
            Ok(json!({"owner": r.get::<_, String>(0)?,
                "input_tokens": r.get::<_, Option<i64>>(1)?, "output_tokens": r.get::<_, Option<i64>>(2)?,
                "cache_read_input_tokens": r.get::<_, Option<i64>>(3)?,
                "cache_creation_input_tokens": r.get::<_, Option<i64>>(4)?,
                "status": status, "turns": turns, "sessions": r.get::<_, i64>(7)?}))
        })
        .map_err(unavailable)?;
    let usage = rows.collect::<Result<Vec<_>, _>>().map_err(unavailable)?;
    Ok(json!({ "usage": usage }))
}

/// Report for one intent: its usage totals, sessions, event and error counts.
/// A total is `null` (unknown) when no row has a count. Errors are plain messages for the CLI.
pub fn usage_report(root: &Path, id: &str) -> Result<Value, String> {
    if !util::valid_id(id) || !crate::intent::intent_dir(root, id).is_dir() {
        return Err(format!("no such intent: {id}"));
    }
    let fail = |e: &dyn std::fmt::Display| format!("telemetry store unavailable: {e}");
    let mut out = usage(root, &format!("trace={id}")).map_err(|(_, c)| fail(&c))?["usage"][0].clone();
    if out.is_null() {
        out = json!({"input_tokens": null, "output_tokens": null, "cache_read_input_tokens": null,
            "cache_creation_input_tokens": null, "status": "unavailable", "turns": 0, "sessions": 0});
    }
    let mut sessions = vec![];
    let (mut events, mut errors) = (0i64, 0i64);
    if let Some(c) = store::open_existing(root).map_err(|e| fail(&e))? {
        (events, errors) = c
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(outcome='error'),0) FROM events WHERE trace_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| fail(&e))?;
        let mut st = c
            .prepare(
                "SELECT session_id, COUNT(*), SUM(input_tokens), SUM(output_tokens),
                        SUM(cache_read_input_tokens), SUM(cache_creation_input_tokens)
                 FROM usage_turns WHERE owner = ?1 GROUP BY session_id ORDER BY MIN(ts), session_id",
            )
            .map_err(|e| fail(&e))?;
        let rows = st
            .query_map([id], |r| {
                let sid: String = r.get(0)?;
                Ok(json!({"session": sid.chars().take(8).collect::<String>(), "turns": r.get::<_, i64>(1)?,
                    "input_tokens": r.get::<_, Option<i64>>(2)?, "output_tokens": r.get::<_, Option<i64>>(3)?,
                    "cache_read_input_tokens": r.get::<_, Option<i64>>(4)?,
                    "cache_creation_input_tokens": r.get::<_, Option<i64>>(5)?}))
            })
            .map_err(|e| fail(&e))?;
        sessions = rows.collect::<Result<Vec<_>, _>>().map_err(|e| fail(&e))?;
    }
    let mut v = json!({"id": id});
    for k in ["input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "status", "turns"] {
        v[k] = out[k].clone();
    }
    v["sessions"] = Value::Array(sessions);
    v["events"] = json!(events);
    v["errors"] = json!(errors);
    Ok(v)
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


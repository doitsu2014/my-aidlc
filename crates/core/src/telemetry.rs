//! Telemetry: one event per workflow operation, written by the core library for both the
//! CLI and the MCP server into the machine database (`db`, see `store`), keyed by root.
//! Trace = intent (`trace_id`), span = stage (`span_id` = `<intent>/<stage>`).
//! Events hold ids, names and timings only, never titles, notes or file content, so there is
//! nothing to redact. `DTECH_AIDLC_TELEMETRY=off` turns it off. A write failure never fails
//! the operation.

use crate::{db, home, store, util};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Value};
use std::path::Path;

const MAX_EVENTS: usize = 5000;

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
    if !enabled() {
        return;
    }
    if let Ok(home) = home::dir() {
        let _ = store::record_event(&home, root, &stamp(fields));
    }
}

type Fail = (u16, &'static str);

pub(crate) const UNAVAILABLE: Fail = (503, "store_unavailable");

fn open() -> Result<Connection, Fail> {
    db::open_default().map_err(|_| UNAVAILABLE)
}
/// Rows per root name, plus the skipped names.
type PerRoot = (Vec<(String, Vec<Value>)>, Vec<String>);

/// Validates one `root=<name>`: at most once, a valid id, a registered name.
fn set_root<'a>(root: &mut Option<&'a str>, v: &'a str, roots: &[home::Root]) -> Result<(), Fail> {
    if root.is_some() || !util::valid_id(v) || !roots.iter().any(|r| r.name == v) {
        return Err((400, "bad_query"));
    }
    *root = Some(v);
    Ok(())
}

/// Runs `one` on each selected root and tags its rows with `"repo"`. Missing roots, and under
/// "All repos" (no `root=`) roots whose read fails, go to `skipped`. Lists keep registry order.
fn per_root(
    roots: &[home::Root],
    sel: Option<&str>,
    one: impl Fn(&Path) -> Result<Vec<Value>, Fail>,
) -> Result<PerRoot, Fail> {
    let (mut lists, mut skipped) = (Vec::new(), Vec::new());
    for r in roots.iter().filter(|r| sel.is_none_or(|s| s == r.name)) {
        if home::status(r) == "missing" {
            skipped.push(r.name.clone());
            continue;
        }
        match one(&r.path) {
            Ok(mut rows) => {
                for row in &mut rows {
                    if let Some(o) = row.as_object_mut() {
                        o.insert("repo".into(), json!(r.name));
                    }
                }
                lists.push((r.name.clone(), rows));
            }
            Err(e) if sel.is_some() => return Err(e),
            Err(_) => skipped.push(r.name.clone()),
        }
    }
    Ok((lists, skipped))
}

/// Read events for the monitor. Query: `trace=<intent id>`, `session=<session id>`,
/// `limit=<1..=5000>` (default 1000), `root=<registered name>`. Filters are ANDed before the
/// event limit. Returns the newest `limit` events over the selected roots, oldest first, each
/// with `"repo"`, plus `"skipped"` root names. Errors are `(http status, code)`; a database that
/// cannot be opened is 503 `store_unavailable`.
pub fn query(roots: &[home::Root], q: &str) -> Result<Value, Fail> {
    query_with(&open()?, roots, q)
}

/// [`query`] on the given connection.
pub fn query_with(c: &Connection, roots: &[home::Root], q: &str) -> Result<Value, Fail> {
    let mut trace = None;
    let mut session = None;
    let mut root = None;
    let mut limit = 1000usize;
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some(("trace", v)) if util::valid_id(v) => trace = Some(v),
            Some(("session", v)) if crate::session_usage::valid_session_id(v) => session = Some(v),
            Some(("root", v)) => set_root(&mut root, v, roots)?,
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
    let (lists, skipped) = per_root(roots, root, |p| query_one(c, p, trace, session, limit))?;
    // k-way merge by `ts` (missing = ""), ties to the earlier root, so each root's own order
    // is kept (legacy rows may lack or share `ts`).
    let ts = |v: &Value| v.get("ts").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut heads: Vec<_> = lists
        .into_iter()
        .map(|(_, l)| l.into_iter().peekable())
        .collect();
    let mut events = Vec::new();
    loop {
        let mut best: Option<(usize, String)> = None;
        for (i, h) in heads.iter_mut().enumerate() {
            if let Some(t) = h.peek().map(ts) {
                if best.as_ref().is_none_or(|(_, b)| t < *b) {
                    best = Some((i, t));
                }
            }
        }
        let Some((i, _)) = best else { break };
        events.extend(heads[i].next());
    }
    events.drain(..events.len().saturating_sub(limit));
    Ok(json!({ "events": events, "skipped": skipped }))
}

/// One root's newest `limit` events, oldest first.
fn query_one(
    c: &Connection,
    root: &Path,
    trace: Option<&str>,
    session: Option<&str>,
    limit: usize,
) -> Result<Vec<Value>, Fail> {
    let unavailable = |_| UNAVAILABLE;
    let mut args: Vec<String> = vec![db::key(root)];
    let mut sql = String::from("SELECT json FROM events WHERE root = ?1");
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
    Ok(events)
}

/// Usage per (repo, owner); an owner is an intent id, `(unattributed)` or `(shared)`, from
/// `usage_turns`. Query: `trace=<intent id>`, `root=<registered name>`. Rows are never summed
/// across repos: roots sorted by name, owners sorted within each. A total is `null` when every
/// row is unknown, never 0. `status`: `available` when every row is, `unavailable` when no count
/// of any row is known, else `partial` (the totals add the known counts only).
pub fn usage(roots: &[home::Root], q: &str) -> Result<Value, Fail> {
    usage_with(&open()?, roots, q)
}

/// [`usage`] on the given connection.
pub fn usage_with(c: &Connection, roots: &[home::Root], q: &str) -> Result<Value, Fail> {
    let mut trace = None;
    let mut root = None;
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some(("trace", v)) if util::valid_id(v) => trace = Some(v),
            Some(("root", v)) => set_root(&mut root, v, roots)?,
            _ => return Err((400, "bad_query")),
        }
    }
    let (mut lists, skipped) = per_root(roots, root, |p| usage_one(c, p, trace))?;
    lists.sort_by(|a, b| a.0.cmp(&b.0));
    let usage: Vec<Value> = lists.into_iter().flat_map(|(_, l)| l).collect();
    Ok(json!({ "usage": usage, "skipped": skipped }))
}

fn usage_one(c: &Connection, root: &Path, trace: Option<&str>) -> Result<Vec<Value>, Fail> {
    let unavailable = |_| UNAVAILABLE;
    let mut stmt = c
        .prepare(
            "SELECT owner, SUM(input_tokens), SUM(output_tokens), SUM(cache_read_input_tokens),
                    SUM(cache_creation_input_tokens), COUNT(*), SUM(status='available'),
                    COUNT(DISTINCT session_id),
                    COUNT(input_tokens)+COUNT(output_tokens)+COUNT(cache_read_input_tokens)+COUNT(cache_creation_input_tokens)
             FROM usage_turns WHERE root = ?2 AND (?1 IS NULL OR owner = ?1)
             GROUP BY owner ORDER BY owner",
        )
        .map_err(unavailable)?;
    let rows = stmt
        .query_map(rusqlite::params![trace, db::key(root)], |r| {
            let (turns, ok, known): (i64, i64, i64) = (r.get(5)?, r.get(6)?, r.get(8)?);
            let status = if ok == turns { "available" } else if known == 0 { "unavailable" } else { "partial" };
            Ok(json!({"owner": r.get::<_, String>(0)?,
                "input_tokens": r.get::<_, Option<i64>>(1)?, "output_tokens": r.get::<_, Option<i64>>(2)?,
                "cache_read_input_tokens": r.get::<_, Option<i64>>(3)?,
                "cache_creation_input_tokens": r.get::<_, Option<i64>>(4)?,
                "status": status, "turns": turns, "sessions": r.get::<_, i64>(7)?}))
        })
        .map_err(unavailable)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(unavailable)
}

/// Report for one intent: its usage totals, sessions, event and error counts.
/// A total is `null` (unknown) when no row has a count. Errors are plain messages for the CLI.
pub fn usage_report(root: &Path, id: &str) -> Result<Value, String> {
    if !util::valid_id(id) || !crate::intent::intent_dir(root, id).is_dir() {
        return Err(format!("no such intent: {id}"));
    }
    let fail = |e: &dyn std::fmt::Display| format!("telemetry store unavailable: {e}");
    let c = db::open_default().map_err(|e| fail(&e))?;
    let key = db::key(root);
    let mut out = usage_one(&c, root, Some(id))
        .map_err(|(_, c)| fail(&c))?
        .into_iter()
        .next()
        .unwrap_or(Value::Null);
    if out.is_null() {
        out = json!({"input_tokens": null, "output_tokens": null, "cache_read_input_tokens": null,
            "cache_creation_input_tokens": null, "status": "unavailable", "turns": 0, "sessions": 0});
    }
    let (events, errors): (i64, i64) = c
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(outcome='error'),0) FROM events
             WHERE root = ?2 AND trace_id = ?1",
            [id, &key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| fail(&e))?;
    let mut st = c
        .prepare(
            "SELECT session_id, COUNT(*), SUM(input_tokens), SUM(output_tokens),
                    SUM(cache_read_input_tokens), SUM(cache_creation_input_tokens)
             FROM usage_turns WHERE root = ?2 AND owner = ?1
             GROUP BY session_id ORDER BY MIN(ts), session_id",
        )
        .map_err(|e| fail(&e))?;
    let rows = st
        .query_map([id, &key], |r| {
            let sid: String = r.get(0)?;
            Ok(json!({"session": sid.chars().take(8).collect::<String>(), "turns": r.get::<_, i64>(1)?,
                "input_tokens": r.get::<_, Option<i64>>(2)?, "output_tokens": r.get::<_, Option<i64>>(3)?,
                "cache_read_input_tokens": r.get::<_, Option<i64>>(4)?,
                "cache_creation_input_tokens": r.get::<_, Option<i64>>(5)?}))
        })
        .map_err(|e| fail(&e))?;
    let sessions = rows.collect::<Result<Vec<_>, _>>().map_err(|e| fail(&e))?;
    let mut v = json!({"id": id});
    for k in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "status",
        "turns",
    ] {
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
        let path = std::env::temp_dir().join("dtech-aidlc-no-such-project");
        let roots = [home::Root {
            name: "a".into(),
            path,
            hub: false,
        }];
        assert_eq!(
            query(&roots, "").unwrap(),
            json!({"events": [], "skipped": ["a"]})
        );
        let bad = [
            "x=1",
            "limit=0",
            "limit=99999",
            "trace=../x",
            "trace",
            "root=../x",
            "root=",
            "root=nope",
            "root=a&root=a",
        ];
        for bad in bad {
            assert_eq!(query(&roots, bad).unwrap_err(), (400, "bad_query"), "{bad}");
        }
    }
}

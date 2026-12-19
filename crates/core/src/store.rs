//! Telemetry writes into the machine database (`db`): `events` and `usage_turns`, every row
//! keyed by its root (`db::key`). Each write is one IMMEDIATE transaction with a 2 s busy
//! timeout (the hook limit is 5 s); the caller drops the event on failure.

use crate::db;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

type Res<T> = Result<T, String>;

/// `db::open(home)` with the telemetry busy timeout.
fn open(home: &Path) -> Res<Connection> {
    let c = db::open(home)?;
    db::busy_wait(&c, Duration::from_secs(2)).map_err(db::s)?;
    Ok(c)
}

pub(crate) fn insert_event(c: &Connection, root: &str, v: &Value) -> rusqlite::Result<()> {
    let st = |k: &str| v[k].as_str();
    c.prepare_cached(
        "INSERT INTO events(root,ts,event,trace_id,span_id,session_id,stage,agent,model,via,origin,outcome,ms,json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
    )?
    .execute(params![
        root,
        st("ts"),
        st("event"),
        st("trace_id"),
        st("span_id"),
        st("session_id"),
        st("stage"),
        st("agent"),
        st("model"),
        st("via"),
        st("origin"),
        st("outcome"),
        v["ms"].as_i64(),
        v.to_string()
    ])?;
    Ok(())
}

/// Insert one event of `root` into `home`'s database. The caller ignores the error: telemetry
/// never fails an operation.
pub fn record_event(home: &Path, root: &Path, event: &Value) -> Res<()> {
    let mut c = open(home)?;
    // IMMEDIATE takes the write lock first, so the busy timeout applies. A plain INSERT
    // upgrades a read lock, and two writers can then fail at once with no retry.
    let tx = db::immediate(&mut c).map_err(db::s)?;
    insert_event(&tx, &db::key(root), event).map_err(db::s)?;
    tx.commit().map_err(db::s)
}

/// One transaction per snapshot: the `session.usage` event, then the session's usage rows
/// replace the older ones of the same root (a newer snapshot never adds to an older one).
pub fn record_session(
    home: &Path,
    root: &Path,
    event: &Value,
    session: &str,
    rows: &[crate::session_usage::UsageRow],
) -> Res<()> {
    let key = db::key(root);
    let mut c = open(home)?;
    let tx = db::immediate(&mut c).map_err(db::s)?;
    insert_event(&tx, &key, event).map_err(db::s)?;
    tx.execute(
        "DELETE FROM usage_turns WHERE root = ?1 AND session_id = ?2",
        params![key, session],
    )
    .map_err(db::s)?;
    {
        let mut st = tx
            .prepare(
                "INSERT INTO usage_turns(root,session_id,source,turn,owner,ts,input_tokens,output_tokens,
                 cache_read_input_tokens,cache_creation_input_tokens,status,reason)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .map_err(db::s)?;
        for r in rows {
            let n = |i: usize| r.counts[i].map(|v| v as i64);
            st.execute(params![
                key,
                r.session,
                r.source,
                r.turn as i64,
                r.owner,
                r.ts,
                n(0),
                n(1),
                n(2),
                n(3),
                r.status,
                r.reason
            ])
            .map_err(db::s)?;
        }
    }
    tx.commit().map_err(db::s)
}

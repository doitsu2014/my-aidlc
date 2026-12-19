//! Telemetry writes into the machine database (`db`): `events` and `usage_turns`, every row
//! keyed by its root (`db::key`). Each write is one IMMEDIATE transaction, retried while the
//! database is busy for at most 2 s in all (the hook limit is 5 s); the caller drops the event
//! on failure. A process keeps one connection for its telemetry writes: opening the database is
//! the costly, contended part (WAL index setup), while a write holds the lock for well under a
//! millisecond.

use crate::db;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Res<T> = Result<T, String>;

/// The longest a telemetry write waits for the database.
const BUSY: Duration = Duration::from_secs(2);

/// This process's telemetry connection: the database file it opened, that file's identity, and
/// the connection.
static CONN: Mutex<Option<(PathBuf, Option<u64>, Connection)>> = Mutex::new(None);

/// The file's identity (inode) where the platform has one: a database replaced at the same path
/// is not the cached one. Elsewhere (Windows) an open file cannot be deleted or replaced.
fn file_id(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).ok().map(|m| m.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Runs `write` in one IMMEDIATE transaction on `home`'s database and commits it. A busy error
/// (another process holds the lock, also where SQLite returns it without waiting, as it can
/// on Windows) rolls back and retries the whole transaction until `BUSY` has passed. The
/// connection is kept for the next write to the same database file; any other error drops it.
fn write(home: &Path, write: impl Fn(&Connection) -> rusqlite::Result<()>) -> Res<()> {
    let start = Instant::now();
    let mut slot = CONN.lock().unwrap_or_else(|e| e.into_inner());
    let path = db::path(home);
    let same = |p: &PathBuf, id: &Option<u64>| {
        *p == path
            && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && *id == file_id(&path)
    };
    if !matches!(&*slot, Some((p, id, _)) if same(p, id)) {
        *slot = None;
        let c = db::open(home)?;
        *slot = Some((path.clone(), file_id(&path), c));
    }
    let Some((_, _, c)) = slot.as_mut() else {
        unreachable!("set above")
    };
    let r = transact(c, start, &write);
    if r.is_err() {
        *slot = None;
    }
    r
}

/// The IMMEDIATE transaction of `write`, retried while busy until `BUSY` has passed since `start`.
fn transact(
    c: &mut Connection,
    start: Instant,
    write: &impl Fn(&Connection) -> rusqlite::Result<()>,
) -> Res<()> {
    loop {
        let left = BUSY.saturating_sub(start.elapsed());
        db::busy_wait(c, left).map_err(db::s)?;
        let r = db::immediate(c).and_then(|tx| {
            write(&tx)?;
            tx.commit()
        });
        match r {
            Err(e) if busy(&e) && start.elapsed() < BUSY => {
                // 1-16 ms, different per process and attempt, so waiting writers do not retry
                // in step with each other.
                let n = std::process::id() ^ start.elapsed().subsec_nanos();
                std::thread::sleep(Duration::from_millis(1 + u64::from(n % 16)));
            }
            r => return r.map_err(db::s),
        }
    }
}

fn busy(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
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
    // IMMEDIATE takes the write lock first, so the busy timeout applies. A plain INSERT
    // upgrades a read lock, and two writers can then fail at once with no retry.
    let key = db::key(root);
    write(home, |tx| insert_event(tx, &key, event))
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
    write(home, |tx| {
        insert_event(tx, &key, event)?;
        tx.execute(
            "DELETE FROM usage_turns WHERE root = ?1 AND session_id = ?2",
            params![key, session],
        )?;
        let mut st = tx.prepare(
            "INSERT INTO usage_turns(root,session_id,source,turn,owner,ts,input_tokens,output_tokens,
             cache_read_input_tokens,cache_creation_input_tokens,status,reason)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        )?;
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
            ])?;
        }
        Ok(())
    })
}

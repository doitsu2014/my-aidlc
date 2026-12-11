//! SQLite store for telemetry: `.dtech-aidlc/telemetry/telemetry.db`.
//! One file in WAL mode, 2 s busy timeout (the hook limit is 5 s).
//! Old `events-*.jsonl` files are imported once on the first open and are never changed.

use rusqlite::{params, Connection};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

type Res<T> = Result<T, String>;

// Serialize telemetry writes within a process. SQLite still protects against external
// processes, while this avoids Windows connection/WAL races and keeps stage commands bounded.
fn write_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events(
  id INTEGER PRIMARY KEY, ts TEXT, event TEXT, trace_id TEXT, span_id TEXT, session_id TEXT,
  stage TEXT, agent TEXT, model TEXT, via TEXT, origin TEXT, outcome TEXT, ms INTEGER, json TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_trace ON events(trace_id);
CREATE INDEX IF NOT EXISTS events_session ON events(session_id);
CREATE TABLE IF NOT EXISTS usage_turns(
  session_id TEXT NOT NULL, source TEXT NOT NULL, turn INTEGER NOT NULL, owner TEXT NOT NULL, ts TEXT,
  input_tokens INTEGER, output_tokens INTEGER, cache_read_input_tokens INTEGER,
  cache_creation_input_tokens INTEGER, status TEXT, reason TEXT,
  PRIMARY KEY(session_id, source, turn));
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT);
PRAGMA user_version = 1;";

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

pub fn db_path(root: &Path) -> PathBuf {
    crate::telemetry::dir(root).join("telemetry.db")
}

fn legacy_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(crate::telemetry::dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("events-") && n.ends_with(".jsonl"))
        })
        .collect();
    files.sort();
    files
}

/// Never follow a symlinked state folder, ignore file or database out of the project.
fn check_links(root: &Path) -> Res<()> {
    let d = crate::telemetry::dir(root);
    for p in [root.join(".dtech-aidlc"), d.clone(), d.join(".gitignore"), db_path(root)] {
        if is_symlink(&p) {
            return Err("symlink in the telemetry path".into());
        }
    }
    Ok(())
}

/// Create the folder, `.gitignore` and the database; run the one-time import.
pub fn open(root: &Path) -> Res<Connection> {
    check_links(root)?;
    let d = crate::telemetry::dir(root);
    std::fs::create_dir_all(&d).map_err(s)?;
    check_links(root)?;
    let ignore = d.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, "*\n").map_err(s)?;
    }
    let c = Connection::open(db_path(root)).map_err(s)?;
    c.busy_timeout(std::time::Duration::from_millis(2000)).map_err(s)?;
    // WAL: readers never wait on a writer, and no journal file is deleted per write (Windows).
    // Persistent; a no-op once set. On failure the default journal still works.
    let _ = c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()));
    let ready = |c: &Connection| {
        c.query_row("SELECT 1 FROM meta WHERE key='jsonl_imported'", [], |_| Ok(()))
            .is_ok()
    };
    if !ready(&c) {
        // One writer creates the schema and imports; a second process waits, then sees `ready`.
        c.execute_batch("BEGIN IMMEDIATE").map_err(s)?;
        let done = (|| -> Res<()> {
            if !ready(&c) {
                c.execute_batch(SCHEMA).map_err(s)?;
                import_legacy(root, &c)?;
                c.execute("INSERT INTO meta(key, value) VALUES('jsonl_imported', '1')", [])
                    .map_err(s)?;
            }
            Ok(())
        })();
        match done {
            Ok(()) => c.execute_batch("COMMIT").map_err(s)?,
            Err(e) => {
                let _ = c.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
    }
    Ok(c)
}

/// `None` when no database and no legacy file exists, so a read on a fresh folder creates nothing.
pub fn open_existing(root: &Path) -> Res<Option<Connection>> {
    check_links(root)?;
    if db_path(root).exists() || !legacy_files(root).is_empty() {
        return open(root).map(Some);
    }
    Ok(None)
}

fn import_legacy(root: &Path, c: &Connection) -> Res<()> {
    for f in legacy_files(root) {
        if is_symlink(&f) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for line in text.lines() {
            if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(line) {
                insert_event(c, &v).map_err(s)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn insert_event(c: &Connection, v: &Value) -> rusqlite::Result<()> {
    let st = |k: &str| v[k].as_str();
    c.prepare_cached(
        "INSERT INTO events(ts,event,trace_id,span_id,session_id,stage,agent,model,via,origin,outcome,ms,json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
    )?
    .execute(params![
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

/// Insert one event. The caller ignores the error: telemetry never fails an operation.
pub fn record_event(root: &Path, event: &Value) -> Res<()> {
    // Serialize in-process writers; SQLite still protects against writers from other processes.
    let _guard = write_lock().lock().map_err(|_| "telemetry write lock poisoned".to_owned())?;
    // Windows can report a transient lock while a connection is opening and switching the
    // database to WAL. Retry once because telemetry callers intentionally ignore write errors.
    for attempt in 0..=1 {
        let result = (|| {
            let c = open(root)?;
            // IMMEDIATE takes the write lock first, so the busy timeout applies. A plain INSERT
            // upgrades a read lock, and two writers can then fail at once with no retry.
            c.execute_batch("BEGIN IMMEDIATE").map_err(s)?;
            match insert_event(&c, event) {
                Ok(()) => c.execute_batch("COMMIT").map_err(s),
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(s(e))
                }
            }
        })();
        match result {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 1 && e.to_ascii_lowercase().contains("locked") => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// One transaction per snapshot: the `session.usage` event, then the session's usage rows
/// replace the older ones (a newer snapshot never adds to an older one).
pub fn record_session(root: &Path, event: &Value, session: &str, rows: &[crate::session_usage::UsageRow]) -> Res<()> {
    let c = open(root)?;
    c.execute_batch("BEGIN IMMEDIATE").map_err(s)?;
    let done = (|| -> rusqlite::Result<()> {
        insert_event(&c, event)?;
        c.execute("DELETE FROM usage_turns WHERE session_id = ?1", params![session])?;
        let mut st = c.prepare(
            "INSERT INTO usage_turns(session_id,source,turn,owner,ts,input_tokens,output_tokens,
             cache_read_input_tokens,cache_creation_input_tokens,status,reason)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        )?;
        for r in rows {
            let n = |i: usize| r.counts[i].map(|v| v as i64);
            st.execute(params![r.session, r.source, r.turn as i64, r.owner, r.ts, n(0), n(1), n(2), n(3), r.status, r.reason])?;
        }
        Ok(())
    })();
    match done {
        Ok(()) => c.execute_batch("COMMIT").map_err(s),
        Err(e) => {
            let _ = c.execute_batch("ROLLBACK");
            Err(s(e))
        }
    }
}

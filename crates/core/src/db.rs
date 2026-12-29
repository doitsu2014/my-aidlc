//! The machine database `<home>/dtech-aidlc.db`: one SQLite file (WAL, `0600` on Unix) for all
//! machine-local state. It holds the registry, the saved port, the settings and extensions
//! audits, hub tasks, runner state, live session views, the Assistant's chats, its host control and
//! host commands, AI test results, and the telemetry of every root. Rows of a
//! root are keyed by its canonical path ([`key`]). The first open imports the old files once
//! (`registry.json`, `app.json`, `settings-audit.jsonl`, and per registered root its `tasks/`,
//! `runner.json`, `ai-tests.json`, audits and `telemetry/`; see `migrate`) and renames them to
//! `<name>.migrated`. A symlinked database file is refused.

use crate::{home, migrate, util};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const FILE: &str = "dtech-aidlc.db";

/// Every object uses `IF NOT EXISTS`, so running it again is a no-op.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS imported_roots(path TEXT PRIMARY KEY, at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS roots(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL UNIQUE, hub INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS app(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, log TEXT NOT NULL,
  json TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tasks(hub TEXT NOT NULL, id TEXT NOT NULL, n INTEGER, json TEXT NOT NULL,
  PRIMARY KEY(hub, id));
CREATE TABLE IF NOT EXISTS runner(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
CREATE TABLE IF NOT EXISTS ai_tests(hub TEXT NOT NULL, profile TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, profile));
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, root TEXT NOT NULL, ts TEXT, event TEXT,
  trace_id TEXT, span_id TEXT, session_id TEXT, stage TEXT, agent TEXT, model TEXT, via TEXT,
  origin TEXT, outcome TEXT, ms INTEGER, json TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_root ON events(root);
CREATE INDEX IF NOT EXISTS events_trace ON events(root, trace_id);
CREATE INDEX IF NOT EXISTS events_session ON events(root, session_id);
CREATE TABLE IF NOT EXISTS usage_turns(root TEXT NOT NULL, session_id TEXT NOT NULL,
  source TEXT NOT NULL, turn INTEGER NOT NULL, owner TEXT NOT NULL, ts TEXT, input_tokens INTEGER,
  output_tokens INTEGER, cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER,
  status TEXT, reason TEXT, PRIMARY KEY(root, session_id, source, turn));
CREATE TABLE IF NOT EXISTS session_live(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
CREATE TABLE IF NOT EXISTS assistant_chats(hub TEXT NOT NULL, id TEXT NOT NULL, title TEXT NOT NULL,
  created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
  PRIMARY KEY(hub, id));
CREATE TABLE IF NOT EXISTS assistant_messages(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, role TEXT NOT NULL, state TEXT NOT NULL, text TEXT NOT NULL,
  at_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS assistant_messages_chat ON assistant_messages(hub, chat);
CREATE TABLE IF NOT EXISTS assistant_actions(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, state TEXT NOT NULL, at_ms INTEGER NOT NULL, json TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS assistant_actions_chat ON assistant_actions(hub, chat);
CREATE TABLE IF NOT EXISTS assistant_memory(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT, state TEXT NOT NULL, text TEXT NOT NULL, at_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS images(id TEXT PRIMARY KEY, hub TEXT NOT NULL, kind TEXT NOT NULL,
  owner TEXT NOT NULL, name TEXT NOT NULL, type TEXT NOT NULL, bytes INTEGER NOT NULL,
  width INTEGER NOT NULL, height INTEGER NOT NULL, at_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS images_owner ON images(hub, kind, owner);
CREATE TABLE IF NOT EXISTS message_images(message INTEGER NOT NULL, image TEXT NOT NULL,
  position INTEGER NOT NULL, PRIMARY KEY(message, position));
CREATE TABLE IF NOT EXISTS image_sessions(hub TEXT NOT NULL, task TEXT NOT NULL,
  session TEXT NOT NULL, config TEXT NOT NULL, tmp TEXT NOT NULL,
  PRIMARY KEY(hub, task, session));
CREATE TABLE IF NOT EXISTS host_control(hub TEXT PRIMARY KEY, is_on INTEGER NOT NULL,
  folders TEXT NOT NULL, \"by\" TEXT NOT NULL, at_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS host_runs(action INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, marker INTEGER NOT NULL, state TEXT NOT NULL, started_ms INTEGER NOT NULL,
  ended_ms INTEGER, exit INTEGER, output TEXT NOT NULL, cut INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS host_runs_hub ON host_runs(hub, chat);
PRAGMA user_version = 4;";

/// The version [`SCHEMA`] writes. It only ever adds objects, so an older program still opens the file.
const VERSION: i64 = 4;

/// Serializes opening in this process: concurrent `PRAGMA journal_mode=WAL` calls can race
/// during setup on Windows. Held for the whole of [`open`]; nothing inside re-enters it.
static OPEN_LOCK: Mutex<()> = Mutex::new(());

pub fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// A root's row key: its canonical path, else the path as given.
pub fn key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `open(&home::dir()?)`: the machine database for root-scoped state.
pub fn open_default() -> Result<Connection, String> {
    open(&home::dir()?)
}

/// Opens (creating it) the database in `home` and runs the pending one-time imports.
/// Every error names the full path of the file it concerns.
pub fn open(home: &Path) -> Result<Connection, String> {
    let _g = OPEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    home::ensure_dir(home)?;
    let p = path(home);
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(fail(&"is a symlink; refusing to open it"));
    }
    let mut c = Connection::open(&p).map_err(|e| fail(&e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| fail(&e))?;
    }
    busy_wait(&c, Duration::from_secs(5)).map_err(|e| fail(&e))?;
    // WAL: readers never wait on a writer. Persistent, a no-op once set; on a filesystem
    // without WAL support the default journal still works.
    let _ = c.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()));
    // In WAL mode NORMAL syncs at checkpoints, not on every commit: still never corrupt, and a
    // power loss can only drop the newest commits. FULL fsyncs every commit, which on Windows
    // is slow enough that concurrent writers ran out of their busy timeout.
    let _ = c.execute_batch("PRAGMA synchronous=NORMAL");
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| fail(&e))?;
    if version < VERSION {
        let tx = immediate(&mut c).map_err(|e| fail(&e))?;
        tx.execute_batch(SCHEMA).map_err(|e| fail(&e))?;
        tx.commit().map_err(|e| fail(&e))?;
    }
    if !imported(&c).map_err(|e| fail(&e))? {
        let tx = immediate(&mut c).map_err(|e| fail(&e))?;
        let renames = if imported(&tx).map_err(|e| fail(&e))? {
            Vec::new()
        } else {
            // An `Err` drops `tx`, which rolls back: nothing is imported, no file is renamed.
            let renames = migrate::machine(home, &tx)?;
            tx.execute(
                "INSERT INTO meta(key, value) VALUES('machine_imported', ?1)",
                [util::now_iso()],
            )
            .map_err(|e| fail(&e))?;
            renames
        };
        tx.commit().map_err(|e| fail(&e))?;
        migrate::rename_all(&renames);
    }
    migrate::pending_roots(&mut c).map_err(|e| fail(&e))?;
    Ok(c)
}

/// Waits up to `limit` for a lock another connection holds.
#[cfg(not(windows))]
pub(crate) fn busy_wait(c: &Connection, limit: Duration) -> rusqlite::Result<()> {
    c.busy_timeout(limit)
}

/// Waits up to `limit` for a lock another connection holds, retrying every 1-2 ms. SQLite's own
/// busy timeout sleeps 1-100 ms per retry, and on Windows a sleep lasts at least a timer tick:
/// with several writer processes one of them often ran out of time. The limit is per thread
/// (the last one set applies to the thread's connections).
#[cfg(windows)]
pub(crate) fn busy_wait(c: &Connection, limit: Duration) -> rusqlite::Result<()> {
    win_busy::LIMIT.with(|b| b.set((limit, None)));
    c.busy_handler(Some(win_busy::on_busy))
}

#[cfg(windows)]
mod win_busy {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    thread_local! {
        /// The wait limit of this thread's connections, and when the current wait began.
        pub(super) static LIMIT: Cell<(Duration, Option<Instant>)> =
            const { Cell::new((Duration::ZERO, None)) };
    }

    pub(super) fn on_busy(count: i32) -> bool {
        let now = Instant::now();
        let (limit, start) = LIMIT.with(|b| {
            let (limit, start) = b.get();
            let start = if count == 0 {
                now
            } else {
                start.unwrap_or(now)
            };
            b.set((limit, Some(start)));
            (limit, start)
        });
        if now.duration_since(start) >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(if count < 100 { 1 } else { 2 }));
        true
    }
}

/// `BEGIN IMMEDIATE`: takes the write lock first, so the busy timeout applies to it.
pub(crate) fn immediate(c: &mut Connection) -> rusqlite::Result<rusqlite::Transaction<'_>> {
    c.transaction_with_behavior(TransactionBehavior::Immediate)
}

fn imported(c: &Connection) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT 1 FROM meta WHERE key = 'machine_imported'",
        [],
        |_| Ok(()),
    )
    .optional()
    .map(|r| r.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_version_1_file_adds_tables_and_keeps_rows() {
        let home = std::env::temp_dir().join(format!("dtech-aidlc-db-v1-{}", util::uniq()));
        drop(open(&home).unwrap());
        let old = Connection::open(path(&home)).unwrap();
        old.execute_batch(
            "DROP TABLE session_live; DROP TABLE assistant_chats; DROP TABLE assistant_messages;
             DROP TABLE assistant_actions; DROP TABLE assistant_memory;
             INSERT INTO runner(hub, intent, json) VALUES('h', 'i', '{}');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(old);

        let c = open(&home).unwrap();

        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("PRAGMA user_version"), VERSION);
        assert_eq!(count("SELECT COUNT(*) FROM runner"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM session_live"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM assistant_memory"), 0);
    }

    /// AC2: a file of 2.42.1 gets the two new tables, empty: nothing turns host control on.
    #[test]
    fn version_3_file_opens_with_host_control_off() {
        let home = std::env::temp_dir().join(format!("dtech-aidlc-db-v3-{}", util::uniq()));
        drop(open(&home).unwrap());
        let old = Connection::open(path(&home)).unwrap();
        old.execute_batch(
            "DROP TABLE host_control; DROP TABLE host_runs;
             INSERT INTO assistant_actions(hub, chat, state, at_ms, json)
             VALUES('h', 'c', 'done', 1, '{}');
             PRAGMA user_version = 3;",
        )
        .unwrap();
        drop(old);

        let c = open(&home).unwrap();

        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("PRAGMA user_version"), VERSION);
        assert_eq!(count("SELECT COUNT(*) FROM host_control"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM host_runs"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM assistant_actions"), 1);
    }
}

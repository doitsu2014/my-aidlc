//! The one-time import of the old state files into the machine database (`db::open`).
//! Machine files are imported in the caller's transaction; an invalid `registry.json` or
//! `app.json` is an error naming its full path, and nothing is imported. Each registered root
//! whose folder exists is imported once, in its own transaction; an invalid hub file is
//! reported (stderr and a machine audit row, group `migration`) and kept. Imported files are
//! renamed to `<name>.migrated` after the commit, never deleted. Nothing here opens the database
//! again: it writes on the transaction it is given.

use crate::{db, home::Root, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Imports `registry.json`, `app.json` and `settings-audit.jsonl` of `home`. Returns the files to
/// rename once the transaction commits.
pub(crate) fn machine(home: &Path, tx: &Connection) -> Result<Vec<PathBuf>, String> {
    let mut done = Vec::new();
    let reg = home.join("registry.json");
    if let Some(text) = read(&reg)? {
        for r in registry(&reg, &text)? {
            tx.execute(
                "INSERT INTO roots(path, name, hub) VALUES(?1, ?2, ?3)",
                params![r.path.to_string_lossy(), r.name, r.hub],
            )
            .map_err(|e| format!("{}: {e}", reg.display()))?;
        }
        done.push(reg);
    }
    let app = home.join("app.json");
    if let Some(text) = read(&app)? {
        if let Some(port) = port(&app, &text)? {
            tx.execute(
                "INSERT INTO app(key, value) VALUES('port', ?1)",
                [port.to_string()],
            )
            .map_err(|e| format!("{}: {e}", app.display()))?;
        }
        done.push(app);
    }
    let audit = home.join("settings-audit.jsonl");
    if lines(tx, &audit, "machine", "settings")? {
        done.push(audit);
    }
    Ok(done)
}

/// The file's text; a missing file is `None`.
fn read(p: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(p) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: cannot read: {e}", p.display())),
    }
}

/// `{"roots": [{"path", "name", "kind"?}]}`; every error names the full path.
fn registry(p: &Path, text: &str) -> Result<Vec<Root>, String> {
    let f = p.display();
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return Err(format!("{f}: not a JSON object"));
    };
    let Some(Value::Array(items)) = obj.get("roots") else {
        return Err(format!("{f}: \"roots\" must be an array"));
    };
    let (mut names, mut paths) = (HashSet::new(), HashSet::new());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(o) = item.as_object() else {
            return Err(format!("{f}: each root must be an object"));
        };
        let field = |k: &str| {
            o.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{f}: root \"{k}\" must be a non-empty string"))
        };
        let (path, name) = (field("path")?, field("name")?);
        if !util::valid_id(name) {
            return Err(format!("{f}: invalid root name {name}"));
        }
        if !names.insert(name.to_owned()) {
            return Err(format!("{f}: duplicate name {name}"));
        }
        if !paths.insert(path.to_owned()) {
            return Err(format!("{f}: duplicate path {path}"));
        }
        let hub = match o.get("kind") {
            None => false,
            Some(Value::String(k)) if k == "repo" => false,
            Some(Value::String(k)) if k == "hub" => true,
            Some(v) => return Err(format!("{f}: invalid kind {v}")),
        };
        out.push(Root {
            name: name.into(),
            path: path.into(),
            hub,
        });
    }
    Ok(out)
}

/// `{"port": 1..=65535}` or `{}`.
fn port(p: &Path, text: &str) -> Result<Option<u16>, String> {
    let bad = || format!("{}: must be {{}} or {{\"port\": 1..65535}}", p.display());
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return Err(bad());
    };
    if obj.keys().any(|k| k != "port") {
        return Err(bad());
    }
    match obj.get("port") {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(bad),
    }
}

/// One audit row per JSON object line of `p`; other lines are skipped. `false` when there is
/// no readable file (nothing to rename).
fn lines(tx: &Connection, p: &Path, scope: &str, log: &str) -> Result<bool, String> {
    let Ok(text) = std::fs::read_to_string(p) else {
        return Ok(false);
    };
    for line in text.lines() {
        if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(line) {
            tx.execute(
                "INSERT INTO audit(scope, log, json) VALUES(?1, ?2, ?3)",
                params![scope, log, v.to_string()],
            )
            .map_err(db::s)?;
        }
    }
    Ok(true)
}

/// Imports each registered root that is not imported yet and whose folder exists, one
/// transaction per root, then renames its imported files.
pub(crate) fn pending_roots(c: &mut Connection) -> Result<(), String> {
    let pending: Vec<String> = {
        let mut st = c
            .prepare(
                "SELECT path FROM roots WHERE path NOT IN (SELECT path FROM imported_roots)
                 ORDER BY id",
            )
            .map_err(db::s)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(db::s)?;
        rows.collect::<Result<_, _>>().map_err(db::s)?
    };
    for path in pending {
        let dir = PathBuf::from(&path);
        if !dir.is_dir() {
            continue;
        }
        let tx = db::immediate(c).map_err(db::s)?;
        let seen = tx
            .query_row(
                "SELECT 1 FROM imported_roots WHERE path = ?1",
                [&path],
                |_| Ok(()),
            )
            .optional()
            .map_err(db::s)?;
        if seen.is_some() {
            continue;
        }
        let renames = root(&tx, &dir)?;
        tx.execute(
            "INSERT INTO imported_roots(path, at) VALUES(?1, ?2)",
            params![path, util::now_iso()],
        )
        .map_err(db::s)?;
        tx.commit().map_err(db::s)?;
        rename_all(&renames);
    }
    Ok(())
}

/// Imports one root's old files; returns the files and folders to rename.
fn root(tx: &Connection, root: &Path) -> Result<Vec<PathBuf>, String> {
    let key = db::key(root);
    let dot = root.join(".dtech-aidlc");
    let mut done = Vec::new();
    for (file, log) in [
        ("settings-audit.jsonl", "settings"),
        ("extensions-audit.jsonl", "extensions"),
    ] {
        let p = dot.join(file);
        if lines(tx, &p, &key, log)? {
            done.push(p);
        }
    }
    let tasks = dot.join("tasks");
    if tasks.is_dir() {
        import_tasks(tx, &key, &tasks)?;
        done.push(tasks);
    }
    done.extend(import_runner(tx, &key, &dot.join("intents"))?);
    let ai = dot.join("ai-tests.json");
    if let Ok(text) = std::fs::read_to_string(&ai) {
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => {
                for (profile, v) in m {
                    tx.execute(
                        "INSERT INTO ai_tests(hub, profile, json) VALUES(?1, ?2, ?3)",
                        params![key, profile, v.to_string()],
                    )
                    .map_err(db::s)?;
                }
            }
            _ => report_invalid(tx, &ai, "not a JSON object")?,
        }
        done.push(ai);
    }
    let tel = dot.join("telemetry");
    if tel.is_dir() {
        let old = tel.join("telemetry.db");
        if old.is_file() {
            // A savepoint, so an unreadable database adds no partial rows.
            tx.execute_batch("SAVEPOINT telemetry").map_err(db::s)?;
            match copy_telemetry(tx, &key, &old) {
                Ok(()) => tx.execute_batch("RELEASE telemetry").map_err(db::s)?,
                Err(e) => {
                    tx.execute_batch("ROLLBACK TO telemetry; RELEASE telemetry")
                        .map_err(db::s)?;
                    report_invalid(tx, &old, &e)?;
                }
            }
        } else {
            import_jsonl(tx, &key, &tel)?;
        }
        done.push(tel);
    }
    Ok(done)
}

/// Copies an old `telemetry.db`: `events` in `id` order and `usage_turns`, each row with `root`.
/// A separate connection (ATTACH is not allowed in a transaction), closed before the rename.
fn copy_telemetry(tx: &Connection, key: &str, old: &Path) -> Result<(), String> {
    use rusqlite::OpenFlags;
    let src = Connection::open_with_flags(old, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db::s)?;
    let mut st = src
        .prepare("SELECT json FROM events ORDER BY id")
        .map_err(db::s)?;
    let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(db::s)?;
    for text in rows {
        // A row the old reader could not parse was never shown; it stays in the kept file.
        let Ok(v) = serde_json::from_str::<Value>(&text.map_err(db::s)?) else {
            continue;
        };
        crate::store::insert_event(tx, key, &v).map_err(db::s)?;
    }
    let mut st = src
        .prepare(
            "SELECT session_id, source, turn, owner, ts, input_tokens, output_tokens,
                    cache_read_input_tokens, cache_creation_input_tokens, status, reason
             FROM usage_turns",
        )
        .map_err(db::s)?;
    let mut rows = st.query([]).map_err(db::s)?;
    let mut ins = tx
        .prepare(
            "INSERT OR REPLACE INTO usage_turns(root, session_id, source, turn, owner, ts,
               input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens,
               status, reason)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )
        .map_err(db::s)?;
    while let Some(r) = rows.next().map_err(db::s)? {
        let v = |i: usize| r.get::<_, rusqlite::types::Value>(i);
        ins.execute(params![
            key,
            v(0).map_err(db::s)?,
            v(1).map_err(db::s)?,
            v(2).map_err(db::s)?,
            v(3).map_err(db::s)?,
            v(4).map_err(db::s)?,
            v(5).map_err(db::s)?,
            v(6).map_err(db::s)?,
            v(7).map_err(db::s)?,
            v(8).map_err(db::s)?,
            v(9).map_err(db::s)?,
            v(10).map_err(db::s)?
        ])
        .map_err(db::s)?;
    }
    Ok(())
}

/// The old `events-*.jsonl` files (no `telemetry.db` yet), in name order; symlinks and lines
/// that are not JSON objects are skipped.
fn import_jsonl(tx: &Connection, key: &str, dir: &Path) -> Result<(), String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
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
    for f in files {
        if std::fs::symlink_metadata(&f).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for line in text.lines() {
            if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(line) {
                crate::store::insert_event(tx, key, &v).map_err(db::s)?;
            }
        }
    }
    Ok(())
}

/// `intents/<id>/runner.json`, one row each; returns the files read.
fn import_runner(tx: &Connection, key: &str, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut done = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let f = e.path().join("runner.json");
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let run = serde_json::from_str::<Value>(&text)
            .map_err(|e| e.to_string())
            .and_then(|v| crate::runner::Run::from_json(&v));
        match run {
            Ok(r) if util::valid_id(&id) => {
                tx.execute(
                    "INSERT INTO runner(hub, intent, json) VALUES(?1, ?2, ?3)",
                    params![key, id, r.to_json().to_string()],
                )
                .map_err(db::s)?;
            }
            _ => report_invalid(tx, &f, "not a valid runner state")?,
        }
        done.push(f);
    }
    Ok(done)
}

/// `tasks/<id>/task.json`, one row each; the id is the folder name. A folder without a
/// `task.json` is skipped, as `task list` skipped it.
fn import_tasks(tx: &Connection, key: &str, dir: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(db::s)?.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let f = e.path().join("task.json");
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(v) if v.is_object() && util::valid_id(&id) => {
                tx.execute(
                    "INSERT INTO tasks(hub, id, n, json) VALUES(?1, ?2, ?3, ?4)",
                    params![key, id, crate::task::number(&id), v.to_string()],
                )
                .map_err(db::s)?;
            }
            _ => report_invalid(tx, &f, "not a valid task")?,
        }
    }
    Ok(())
}

/// An invalid old file is kept (its rename preserves it) and reported: on stderr and as a
/// machine audit row, written on `tx` (never through a second connection).
fn report_invalid(tx: &Connection, p: &Path, why: &str) -> Result<(), String> {
    let full = p.display().to_string();
    eprintln!("dtech-aidlc: {full}: invalid, kept ({why})");
    let line = json!({"group": "migration", "key": full, "old": null, "new": "invalid, kept",
                      "actor": "local", "via": "migration", "at": util::now_iso()});
    tx.execute(
        "INSERT INTO audit(scope, log, json) VALUES('machine', 'settings', ?1)",
        [line.to_string()],
    )
    .map_err(db::s)?;
    Ok(())
}

/// Renames each imported file or folder to `<name>.migrated` (`.migrated.<n>` when that
/// exists, so an older one is never replaced). A failure is reported, not fatal: the import
/// is already committed.
pub(crate) fn rename_all(paths: &[PathBuf]) {
    for p in paths {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let mut to = p.with_file_name(format!("{name}.migrated"));
        let mut n = 2;
        while std::fs::symlink_metadata(&to).is_ok() {
            to = p.with_file_name(format!("{name}.migrated.{n}"));
            n += 1;
        }
        if let Err(e) = std::fs::rename(p, &to) {
            eprintln!("dtech-aidlc: cannot rename {}: {e}", p.display());
        }
    }
}

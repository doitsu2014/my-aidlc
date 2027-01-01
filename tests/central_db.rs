//! The machine database `<home>/dtech-aidlc.db`: the one-time migration of the old files, the
//! refusals that keep data, and the closed lock gaps proven across real processes. The
//! multi-process tests re-run this test binary as N children (`child`), each with an explicit
//! `DTECH_AIDLC_HOME`, released together by a `go` file.

mod common;

use common::tmp;
use dtech_aidlc_core::audit::{self, Scope};
use dtech_aidlc_core::keychain::Keychain;
use dtech_aidlc_core::{ai, db, extension, home, runner, store, task, telemetry};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RESULT: &str = "CENTRAL_DB_RESULT ";

/// The child side: returns at once unless `CENTRAL_DB_CHILD` is set. It runs one op from
/// `CENTRAL_DB_ARGS` under its own `DTECH_AIDLC_HOME`, after the `go` barrier, and prints
/// `{out, ms}` (ms from `go`).
#[test]
fn child() {
    if std::env::var_os("CENTRAL_DB_CHILD").is_none() {
        return;
    }
    let a: Value = serde_json::from_str(&std::env::var("CENTRAL_DB_ARGS").unwrap()).unwrap();
    let dir = PathBuf::from(a["dir"].as_str().unwrap());
    std::fs::write(dir.join(format!("ready-{}", a["i"])), "").unwrap();
    while !dir.join("go").exists() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let t0 = Instant::now();
    let out = op(&a);
    println!(
        "{RESULT}{}",
        json!({"out": out, "ms": t0.elapsed().as_millis() as u64})
    );
}

fn op(a: &Value) -> Value {
    let home = home::dir().unwrap();
    let path = |k: &str| PathBuf::from(a[k].as_str().unwrap());
    match a["op"].as_str().unwrap() {
        "register" => json!(home::register(&home, &path("path"), false).unwrap().name),
        "runner_bump" => {
            for _ in 0..a["n"].as_u64().unwrap() {
                runner::update(&path("hub"), "x", |cur| -> Result<runner::Run, ()> {
                    let mut r = cur.unwrap();
                    r.spawns += 1;
                    Ok(r)
                })
                .unwrap()
                .unwrap();
            }
            Value::Null
        }
        "record_test" => {
            let v = json!({"at": "now", "results": [{"model": "default", "status": "ok"}]});
            ai::record_test(&path("hub"), a["profile"].as_str().unwrap(), &v).unwrap();
            Value::Null
        }
        "record_event" => {
            for i in 0..a["n"].as_u64().unwrap() {
                let e = json!({"v": 1, "event": "load", "i": i});
                store::record_event(&home, &path("root"), &e).unwrap();
            }
            Value::Null
        }
        "telemetry" => {
            let roots = home::roots(&home).unwrap();
            json!({
                "query": telemetry::query(&roots, "limit=5000").unwrap(),
                "usage": telemetry::usage(&roots, "").unwrap(),
            })
        }
        "task_new" => {
            let ids: Vec<Value> = (0..a["n"].as_u64().unwrap())
                .map(|_| {
                    task::new(&path("hub"), "t", "", task::TaskType::Feature, vec![]).unwrap()["id"]
                        .clone()
                })
                .collect();
            json!(ids)
        }
        "dump" => {
            let hub = path("hub");
            json!({
                "roots": home::roots(&home).unwrap().iter().map(|r| json!([r.name, r.path, r.hub])).collect::<Vec<_>>(),
                "settings": audit::tail(Scope::Hub(&hub), "settings", 100),
                "extensions": extension::listing(&extension::hub_sources(&hub), Some(&hub))["audit"],
                "tasks": task::list(&hub).unwrap(),
                "runner": runner::view(&hub, "x"),
                "ai": last_tests(&hub, &home),
            })
        }
        o => panic!("unknown op {o}"),
    }
}

/// `{profile: last_test}` as `ai::status` shows it.
fn last_tests(hub: &Path, home: &Path) -> Value {
    let v = ai::status(hub, &Keychain::Fake(home.join("keychain"))).unwrap();
    let mut out = serde_json::Map::new();
    for p in v["profiles"].as_array().unwrap() {
        out.insert(p["name"].as_str().unwrap().into(), p["last_test"].clone());
    }
    Value::Object(out)
}

/// Adds machine profiles `names` to `hub`'s config.
fn profiles(hub: &Path, names: &[&str]) {
    for n in names {
        ai::upsert_profile(hub, n, &json!({"kind": "machine"}), audit::Via::Cli).unwrap();
    }
}

/// Runs `ops` as children of this test binary on `home`, released together; returns each
/// child's `{out, ms}` in order.
fn children(home: &Path, ops: &[Value]) -> Vec<Value> {
    let dir = tmp();
    let kids: Vec<_> = ops
        .iter()
        .enumerate()
        .map(|(i, op)| {
            let mut a = op.clone();
            a["i"] = json!(i);
            a["dir"] = json!(dir);
            Command::new(std::env::current_exe().unwrap())
                .args(["child", "--exact", "--nocapture", "--test-threads=1"])
                .env("CENTRAL_DB_CHILD", "1")
                .env("CENTRAL_DB_ARGS", a.to_string())
                .env("DTECH_AIDLC_HOME", home)
                .env("HOME", home.join("user"))
                .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let start = Instant::now();
    while (0..ops.len()).any(|i| !dir.join(format!("ready-{i}")).exists()) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "children not ready"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(dir.join("go"), "").unwrap();
    kids.into_iter()
        .map(|k| {
            let out = k.wait_with_output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success(),
                "child failed: {stdout}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let line = stdout
                .lines()
                .find_map(|l| l.split_once(RESULT).map(|(_, r)| r))
                .unwrap_or_else(|| panic!("no result: {stdout}"));
            serde_json::from_str(line).unwrap()
        })
        .collect()
}

/// One child's op output.
fn one(home: &Path, op: Value) -> Value {
    children(home, &[op]).remove(0)["out"].take()
}

/// The CLI in `cwd` with `DTECH_AIDLC_HOME=home` and `HOME=user`: (ok, stdout, stderr).
fn cli_in(home: &Path, user: &Path, cwd: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(args)
        .current_dir(cwd)
        .env("DTECH_AIDLC_HOME", home)
        .env("HOME", user)
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// The CLI on `home` from its parent folder.
fn cli(home: &Path, args: &[&str]) -> (bool, String, String) {
    cli_in(home, &home.join("user"), home.parent().unwrap(), args)
}

fn json_out(home: &Path, args: &[&str]) -> Value {
    let (ok, out, err) = cli(home, args);
    assert!(ok, "{args:?}: {err}");
    serde_json::from_str(&out).unwrap()
}

/// One value of `sql` on `home`'s database.
fn scalar(home: &Path, sql: &str) -> Option<String> {
    use rusqlite::OptionalExtension;
    let c = rusqlite::Connection::open(db::path(home)).unwrap();
    c.query_row(sql, [], |r| r.get::<_, rusqlite::types::Value>(0))
        .optional()
        .unwrap()
        .map(|v| match v {
            rusqlite::types::Value::Integer(n) => n.to_string(),
            rusqlite::types::Value::Text(t) => t,
            v => format!("{v:?}"),
        })
}

fn count(home: &Path, table: &str) -> usize {
    scalar(home, &format!("SELECT COUNT(*) FROM {table}"))
        .unwrap()
        .parse()
        .unwrap()
}

fn migrated(p: &Path) -> PathBuf {
    let name = p.file_name().unwrap().to_string_lossy();
    p.with_file_name(format!("{name}.migrated"))
}

/// A machine home with `registry.json` listing `roots` (path, kind) in order.
fn registry(home: &Path, roots: &[(&Path, &str)]) {
    std::fs::create_dir_all(home).unwrap();
    let rows: Vec<Value> = roots
        .iter()
        .map(|(p, kind)| {
            let name = p.file_name().unwrap().to_string_lossy();
            json!({"path": p, "name": name, "kind": kind})
        })
        .collect();
    std::fs::write(
        home.join("registry.json"),
        json!({ "roots": rows }).to_string(),
    )
    .unwrap();
}

/// A hub folder (config and `.dtech-aidlc`) made through a throwaway home.
fn hub_dir(parent: &Path, name: &str) -> PathBuf {
    let hub = parent.join(name);
    dtech_aidlc_core::hub::init(&parent.join("scratch-home"), &hub, Some("Hub")).unwrap();
    hub.canonicalize().unwrap()
}

fn write_lines(p: &Path, lines: &[Value]) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(p, text).unwrap();
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// AC1: the database is `$DTECH_AIDLC_HOME/dtech-aidlc.db`, 0600, and `~/.dtech-aidlc` is never
/// created.
#[test]
fn home_path_db_mode_and_no_user_home() {
    let t = tmp();
    let (home, user, repo) = (t.join("T"), t.join("H"), t.join("repo"));
    for d in [&home, &user, &repo] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (ok, _, err) = cli_in(&home, &user, &repo, &["install"]);
    assert!(ok, "{err}");
    let (ok, out, err) = cli_in(&home, &user, &repo, &["registry", "--json"]);
    assert!(ok, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["roots"][0]["path"], json!(repo));
    assert!(db::path(&home).is_file());
    #[cfg(unix)]
    assert_eq!(mode(&db::path(&home)), 0o600);
    assert!(!user.join(".dtech-aidlc").exists());
}

/// AC2: a symlinked database is refused, and its target is untouched.
#[cfg(unix)]
#[test]
fn symlinked_db_is_refused() {
    let home = tmp().join("T");
    std::fs::create_dir_all(&home).unwrap();
    let target = home.parent().unwrap().join("elsewhere.bin");
    std::fs::write(&target, b"not yours").unwrap();
    std::os::unix::fs::symlink(&target, db::path(&home)).unwrap();
    let (ok, _, err) = cli(&home, &["registry"]);
    assert!(!ok);
    assert!(
        err.contains(&db::path(&home).display().to_string()),
        "{err}"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"not yours");
}

/// AC3: the registry, the port and the machine audit are imported once and renamed.
#[test]
fn machine_files_migrate() {
    let t = tmp();
    let home = t.join("T");
    let (repo, hub) = (t.join("repo"), hub_dir(&t, "hub"));
    std::fs::create_dir_all(&repo).unwrap();
    registry(&home, &[(&repo, "repo"), (&hub, "hub")]);
    std::fs::write(home.join("app.json"), r#"{"port": 7555}"#).unwrap();
    let lines: Vec<Value> = (1..=3)
        .map(|i| json!({"group": "access", "key": format!("k{i}"), "old": null, "new": "set", "actor": "local", "via": "cli", "at": "x"}))
        .collect();
    write_lines(&home.join("settings-audit.jsonl"), &lines);
    let v = json_out(&home, &["registry", "--json"]);
    let rows: Vec<(Value, Value, Value)> = v["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["name"].clone(), r["path"].clone(), r["kind"].clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (json!("repo"), json!(repo), json!("repo")),
            (json!("hub"), json!(hub), json!("hub"))
        ]
    );
    assert_eq!(json_out(&home, &["port", "--json"]), json!({"port": 7555}));
    let mut want = lines.clone();
    want.reverse();
    assert_eq!(audit::tail(Scope::Machine(&home), "settings", 10), want);
    for f in ["registry.json", "app.json", "settings-audit.jsonl"] {
        assert!(migrated(&home.join(f)).is_file(), "{f}");
        assert!(!home.join(f).exists(), "{f}");
    }
}

/// AC7: an invalid `registry.json` or `app.json` stops every command, names its path, and is
/// kept as it is; once fixed, the next command migrates it.
#[test]
fn invalid_registry_and_app_block_and_keep() {
    for (file, bad, good) in [
        ("registry.json", "not json", r#"{"roots":[]}"#),
        ("app.json", r#"{"port": 0}"#, r#"{"port": 7556}"#),
    ] {
        let home = tmp().join("T");
        std::fs::create_dir_all(&home).unwrap();
        let p = home.join(file);
        std::fs::write(&p, bad).unwrap();
        let (ok, _, err) = cli(&home, &["registry"]);
        assert!(!ok, "{file}");
        assert!(err.contains(&p.display().to_string()), "{file}: {err}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), bad);
        assert!(!migrated(&p).exists());
        assert_eq!(count(&home, "roots"), 0);
        assert_eq!(
            scalar(
                &home,
                "SELECT value FROM meta WHERE key = 'machine_imported'"
            ),
            None
        );
        std::fs::write(&p, good).unwrap();
        let (ok, _, err) = cli(&home, &["registry"]);
        assert!(ok, "{file}: {err}");
        assert!(migrated(&p).is_file() && !p.exists(), "{file}");
    }
}

/// AC9: 8 processes registering at once never lose a root, and names stay unique. 20 rounds.
#[test]
fn concurrent_register_keeps_all() {
    for round in 0..20 {
        let t = tmp();
        let home = t.join("T");
        // Same folder name everywhere, so every register races on the name suffix too.
        let ops: Vec<Value> = (0..8)
            .map(|i| {
                let d = t.join(i.to_string()).join("repo");
                std::fs::create_dir_all(&d).unwrap();
                json!({"op": "register", "path": d})
            })
            .collect();
        children(&home, &ops);
        let roots = home::roots(&home).unwrap();
        let mut names: Vec<&str> = roots.iter().map(|r| r.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!((roots.len(), names.len()), (8, 8), "round {round}");
    }
}

/// AC4 (hub files): a registered hub's settings and extensions audits are imported, read back
/// newest first through the public APIs, and renamed.
#[test]
fn hub_files_migrate() {
    let t = tmp();
    let home = t.join("T");
    let hub = hub_dir(&t, "hub");
    registry(&home, &[(&hub, "hub")]);
    let dot = hub.join(".dtech-aidlc");
    // `hub::init` above audited into another home; start this hub's files from the fixture.
    let settings: Vec<Value> = (1..=2)
        .map(|i| json!({"group": "general", "key": format!("s{i}"), "old": null, "new": "x", "actor": "local", "via": "board", "at": "x"}))
        .collect();
    let exts: Vec<Value> = (1..=2)
        .map(|i| json!({"layer": "hub", "kind": "agent", "name": format!("a{i}"), "revision": null, "actor": "local", "via": "board", "at": "x"}))
        .collect();
    write_lines(&dot.join("settings-audit.jsonl"), &settings);
    write_lines(&dot.join("extensions-audit.jsonl"), &exts);
    let run = json!({"state": "blocked", "stage": "build", "queued_at": 1, "started_at": 2, "pid": null,
        "spawns": 3, "retries": 1, "reason": "why", "log": null, "exit": 1, "timeout_ms": 60000, "ident": null,
        "ai": {"build": {"profile": "corp", "model": "gw-sonnet", "model_source": "default_model", "at": "x"}}});
    std::fs::create_dir_all(dot.join("intents/x")).unwrap();
    std::fs::write(dot.join("intents/x/runner.json"), run.to_string()).unwrap();
    profiles(&hub, &["corp1", "corp2"]);
    let tests = json!({
        "corp1": {"at": "a", "results": [{"model": "m1", "status": "ok", "ms": 5, "detail": "x"}]},
        "corp2": {"at": "b", "results": [{"model": "m2", "status": "error", "ms": 6, "detail": "y"}]},
    });
    std::fs::write(dot.join("ai-tests.json"), tests.to_string()).unwrap();
    let tasks = json!([fixture_task("t-0001"), fixture_task("t-0002")]);
    for t in tasks.as_array().unwrap() {
        write_task(&hub, t["id"].as_str().unwrap(), &t.to_string());
    }
    json_out(&home, &["registry", "--json"]);
    let (ok, out, err) = cli_in(&home, &home.join("user"), &hub, &["task", "list", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(bare_tasks(serde_json::from_str(&out).unwrap()), tasks);
    assert!(dot.join("tasks.migrated/t-0001/task.json").is_file());
    assert!(!dot.join("tasks").exists());
    let v = one(&home, json!({"op": "dump", "hub": hub}));
    let newest_first = |l: &[Value]| l.iter().rev().cloned().collect::<Vec<_>>();
    assert_eq!(v["settings"], json!(newest_first(&settings)));
    assert_eq!(v["extensions"], json!(newest_first(&exts)));
    for p in ["corp1", "corp2"] {
        assert_eq!(v["ai"][p], tests[p], "{p}");
    }
    let view = &v["runner"];
    for k in ["state", "stage", "pid", "retries", "spawns", "reason", "ai"] {
        assert_eq!(view[k], run[k], "{k}");
    }
    for f in [
        "settings-audit.jsonl",
        "extensions-audit.jsonl",
        "intents/x/runner.json",
        "ai-tests.json",
    ] {
        assert!(migrated(&dot.join(f)).is_file(), "{f}");
        assert!(!dot.join(f).exists(), "{f}");
    }
}

fn ids(tasks: &Value) -> Vec<String> {
    tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

/// `task list` without `suggest_done` and `intents_detail`, which the list adds.
fn bare_tasks(mut tasks: Value) -> Value {
    for t in tasks.as_array_mut().unwrap() {
        let t = t.as_object_mut().unwrap();
        t.remove("suggest_done");
        t.remove("intents_detail");
    }
    tasks
}

fn write_task(hub: &Path, id: &str, text: &str) -> PathBuf {
    let f = hub.join(".dtech-aidlc/tasks").join(id).join("task.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, text).unwrap();
    f
}

fn fixture_task(id: &str) -> Value {
    json!({"id": id, "title": format!("Task {id}"), "description": "", "status": "New", "repo_hints": [], "intents": []})
}

/// AC11 (tasks): 4 processes × 10 `task::new` on one hub get 40 distinct ids, t-0001..t-0040.
/// 20 rounds.
#[test]
fn concurrent_task_ids_unique() {
    for round in 0..20 {
        let t = tmp();
        let (home, hub) = (t.join("T"), t.join("hub"));
        std::fs::create_dir_all(&hub).unwrap();
        let ops = vec![json!({"op": "task_new", "hub": hub, "n": 10}); 4];
        children(&home, &ops);
        let got = ids(&one(&home, json!({"op": "dump", "hub": hub}))["tasks"]);
        let want: Vec<String> = (1..=40).map(|n| format!("t-{n:04}")).collect();
        assert_eq!(got, want, "round {round}");
    }
}

/// AC8: an invalid `task.json` is reported with its full path and kept; the valid one imports.
#[test]
fn invalid_task_is_reported_and_kept() {
    let t = tmp();
    let home = t.join("T");
    let hub = hub_dir(&t, "hub");
    registry(&home, &[(&hub, "hub")]);
    write_task(&hub, "t-0001", &fixture_task("t-0001").to_string());
    let bad = write_task(&hub, "t-0002", "not json");
    let (ok, _, err) = cli(&home, &["registry"]);
    assert!(ok, "{err}");
    let full = bad.display().to_string();
    assert!(err.contains(&full), "{err}");
    let (ok, out, err) = cli_in(&home, &t.join("H"), &hub, &["task", "list", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(ids(&serde_json::from_str(&out).unwrap()), ["t-0001"]);
    let rows = audit::tail(Scope::Machine(&home), "settings", 10);
    assert!(
        rows.iter()
            .any(|r| r["group"] == "migration" && r["key"] == json!(full)),
        "{rows:?}"
    );
    let kept = hub.join(".dtech-aidlc/tasks.migrated/t-0002/task.json");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "not json");
}

const TABLES: [&str; 10] = [
    "meta",
    "imported_roots",
    "roots",
    "app",
    "audit",
    "tasks",
    "runner",
    "ai_tests",
    "events",
    "usage_turns",
];

/// AC6: a second command imports nothing; a re-created `registry.json` or task file at an old
/// path is ignored once imported.
#[test]
fn second_open_imports_nothing() {
    let t = tmp();
    let home = t.join("T");
    let (repo, hub) = (t.join("repo"), hub_dir(&t, "hub"));
    std::fs::create_dir_all(&repo).unwrap();
    registry(&home, &[(&repo, "repo"), (&hub, "hub")]);
    std::fs::write(home.join("app.json"), r#"{"port": 7557}"#).unwrap();
    write_task(&hub, "t-0001", &fixture_task("t-0001").to_string());
    write_lines(
        &hub.join(".dtech-aidlc/settings-audit.jsonl"),
        &[json!({"group": "general", "key": "name"})],
    );
    let list = |hub: &Path| {
        let (ok, out, err) = cli_in(&home, &t.join("H"), hub, &["task", "list", "--json"]);
        assert!(ok, "{err}");
        ids(&serde_json::from_str(&out).unwrap())
    };
    assert_eq!(list(&hub), ["t-0001"]);
    let counts = || TABLES.map(|tb| count(&home, tb));
    let first = counts();
    json_out(&home, &["registry", "--json"]);
    assert_eq!(counts(), first);
    let third = t.join("third");
    std::fs::create_dir_all(&third).unwrap();
    registry(&home, &[(&repo, "repo"), (&hub, "hub"), (&third, "repo")]);
    write_task(&hub, "t-0099", &fixture_task("t-0099").to_string());
    let v = json_out(&home, &["registry", "--json"]);
    assert_eq!(v["roots"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(list(&hub), ["t-0001"]);
    assert_eq!(counts(), first);
}

/// AC40: a database of 2.41.0 gets the image tables; its rows stay as they were.
#[test]
fn version_2_database_opens_and_keeps_its_rows() {
    let t = tmp();
    let home = t.join("T");
    drop(db::open(&home).unwrap());
    let old = rusqlite::Connection::open(db::path(&home)).unwrap();
    old.execute_batch(
        "DROP TABLE images; DROP TABLE message_images; DROP TABLE image_sessions;
         INSERT INTO tasks(hub, id, n, json) VALUES('h', 't-0001', 1, '{\"title\":\"Old\"}');
         INSERT INTO assistant_messages(hub, chat, role, state, text, at_ms)
           VALUES('h', 'c', 'person', 'done', 'Hi', 1);
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(old);

    drop(db::open(&home).unwrap());

    let one = |sql: &str| scalar(&home, sql).unwrap();
    assert_eq!(one("PRAGMA user_version"), "5");
    assert_eq!(one("SELECT json FROM tasks"), r#"{"title":"Old"}"#);
    assert_eq!(one("SELECT text FROM assistant_messages"), "Hi");
    for table in ["images", "message_images", "image_sessions"] {
        assert_eq!(count(&home, table), 0, "{table}");
    }
}

/// Every row of the tables 2.41.0 had, except the telemetry of the commands themselves.
fn rows(home: &Path) -> Vec<String> {
    let tables = TABLES.iter().filter(|t| **t != "events");
    let chats = ["session_live", "assistant_chats", "assistant_messages"];
    rows_of(home, &tables.copied().chain(chats).collect::<Vec<_>>())
}

/// Every row of these tables.
fn rows_of(home: &Path, tables: &[&str]) -> Vec<String> {
    let c = rusqlite::Connection::open(db::path(home)).unwrap();
    let mut out = vec![];
    for table in tables {
        let mut all = c.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = all.column_count();
        let mut found = all.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values = (0..columns).map(|i| row.get::<_, rusqlite::types::Value>(i).unwrap());
            out.push(format!("{table}: {:?}", values.collect::<Vec<_>>()));
        }
    }
    out
}

/// What a program of an older version left: its database and the files of its hub.
struct Left {
    intent: &'static str,
    database: &'static str,
    config: &'static str,
    state: &'static str,
    text: &'static str,
}

const LEFT_BY_2_41_0: Left = Left {
    intent: "old-intent",
    database: include_str!("fixtures/hub-2.41.0/database.sql"),
    config: include_str!("fixtures/hub-2.41.0/config.json"),
    state: include_str!("fixtures/hub-2.41.0/state.json"),
    text: include_str!("fixtures/hub-2.41.0/intent.md"),
};

const LEFT_BY_2_43_0: Left = Left {
    intent: "local-intent",
    database: include_str!("fixtures/hub-2.43.0/database.sql"),
    config: include_str!("fixtures/hub-2.43.0/config.json"),
    state: include_str!("fixtures/hub-2.43.0/state.json"),
    text: include_str!("fixtures/hub-2.43.0/intent.md"),
};

/// Puts it into `<t>/T` and `<t>/hub`. Returns the home and the hub; nothing has opened them yet.
fn put(t: &Path, left: &Left) -> (PathBuf, PathBuf) {
    let (home, hub) = (t.join("T"), t.join("hub"));
    let intent = hub.join(".dtech-aidlc/intents").join(left.intent);
    std::fs::create_dir_all(&intent).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let hub = hub.canonicalize().unwrap();
    for (path, text) in [
        (hub.join(".dtech-aidlc/config.json"), left.config),
        (intent.join("state.json"), left.state),
        (intent.join("intent.md"), left.text),
    ] {
        std::fs::write(path, text).unwrap();
    }
    let old = rusqlite::Connection::open(db::path(&home)).unwrap();
    old.execute_batch(&left.database.replace("{HUB}", &db::key(&hub)))
        .unwrap();
    (home, hub)
}

/// The names of all tables, without opening the file as the program does.
fn table_names(home: &Path) -> Vec<String> {
    let c = rusqlite::Connection::open(db::path(home)).unwrap();
    let mut all = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let names = all.query_map([], |r| r.get(0)).unwrap();
    names.map(Result::unwrap).collect()
}

#[test]
fn open_database_of_2_41_0_keeps_everything_and_adds_the_session_tables() {
    let t = tmp();
    let (home, _) = put(&t, &LEFT_BY_2_41_0);
    let before: Vec<(String, Vec<String>)> = table_names(&home)
        .into_iter()
        .map(|table| (table.clone(), rows_of(&home, &[&table])))
        .collect();

    drop(db::open(&home).unwrap());

    for (table, was) in before {
        assert_eq!(rows_of(&home, &[&table]), was, "{table}");
    }
    assert_eq!(count(&home, "assistant_sessions"), 0);
    assert_eq!(count(&home, "assistant_deliveries"), 0);
    assert_eq!(scalar(&home, "PRAGMA user_version").unwrap(), "5");
}

/// AC21: tasks, intents, settings, chats and every audit line stay, also those about commands.
#[test]
fn open_database_of_2_43_0_drops_two_tables_and_keeps_audit_lines() {
    let t = tmp();
    let (home, hub) = put(&t, &LEFT_BY_2_43_0);
    let was_there = table_names(&home);
    let (dropped, changed) = (["host_control", "host_runs"], "assistant_actions");
    for table in dropped {
        assert!(count(&home, table) > 0, "{table}");
    }
    let kept: Vec<&str> = was_there
        .iter()
        .map(String::as_str)
        .filter(|name| !dropped.contains(name) && *name != changed)
        .collect();
    let (files, before) = (files_under(&hub), rows_of(&home, &kept));

    drop(db::open(&home).unwrap());

    assert_eq!(rows_of(&home, &kept), before);
    assert!(table_names(&home)
        .iter()
        .all(|n| !dropped.contains(&n.as_str())));
    let host = "SELECT COUNT(*) FROM audit WHERE log = 'host'";
    assert_eq!(scalar(&home, host).unwrap(), "4");
    let index = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'host_runs_hub'";
    assert_eq!(scalar(&home, index).unwrap(), "0");
    for args in [
        &["status", "local-intent", "--json"][..],
        &["task", "show", "t-0001", "--json"],
        &["settings", "general", "--json"],
    ] {
        let (ok, out, err) = cli_in(&home, &t.join("H"), &hub, args);
        assert!(
            ok && ["Local", "Sample hub"].iter().any(|w| out.contains(w)),
            "{args:?}: {out} {err}"
        );
    }
    assert!(files_under(&hub) == files, "a file of the hub was changed");
}

#[test]
fn open_twice_changes_nothing() {
    for left in [LEFT_BY_2_41_0, LEFT_BY_2_43_0] {
        let t = tmp();
        let (home, _) = put(&t, &left);
        drop(db::open(&home).unwrap());
        let names = table_names(&home);
        let all: Vec<&str> = names.iter().map(String::as_str).collect();
        let before = rows_of(&home, &all);

        drop(db::open(&home).unwrap());

        assert_eq!(table_names(&home), names);
        assert_eq!(rows_of(&home, &all), before);
    }
}

/// AC22: the two open proposals, one of them of a kind that is gone.
#[test]
fn open_expires_open_proposals_and_keeps_proposed_memory() {
    let t = tmp();
    let (home, _) = put(&t, &LEFT_BY_2_43_0);
    let states = || {
        rows_by(
            &home,
            "SELECT id || ' ' || state FROM assistant_actions ORDER BY id",
        )
    };
    let memory = || {
        rows_by(
            &home,
            "SELECT text || ': ' || state FROM assistant_memory ORDER BY id",
        )
    };
    assert_eq!(states(), ["1 done", "2 open", "3 done", "4 done", "5 open"]);

    drop(db::open(&home).unwrap());

    assert_eq!(
        states(),
        ["1 done", "2 expired", "3 done", "4 done", "5 expired"]
    );
    assert_eq!(
        memory(),
        [
            "Saved sample entry: saved",
            "Proposed sample entry: proposed"
        ]
    );
}

/// The one text column of a query.
fn rows_by(home: &Path, sql: &str) -> Vec<String> {
    let c = rusqlite::Connection::open(db::path(home)).unwrap();
    let mut all = c.prepare(sql).unwrap();
    let found = all.query_map([], |r| r.get(0)).unwrap();
    found.map(Result::unwrap).collect()
}

/// AC40: the config, database and intent in `fixtures/hub-2.41.0` were written by that program.
/// All of them load, and reading changes no file and no row.
#[test]
fn hub_of_2_41_0_opens_and_nothing_is_rewritten() {
    let t = tmp();
    let (home, hub) = put(&t, &LEFT_BY_2_41_0);
    let (files, stored) = (files_under(&hub), rows(&home));
    assert_eq!(files.len(), 3);
    assert!(stored.len() >= 7, "{stored:?}");

    let read = |args: &[&str]| -> Value {
        let (ok, out, err) = cli_in(&home, &t.join("H"), &hub, args);
        assert!(ok, "{args:?}: {err}");
        serde_json::from_str(&out).unwrap()
    };
    let status = read(&["status", "old-intent", "--json"]);
    assert_eq!(status["stage"], "design", "{status}");
    let next = read(&["next", "old-intent", "--json"]);
    assert_eq!(next["agent"], "dtech-aidlc-designer", "{next}");
    let task = &read(&["task", "list", "--json"])[0];
    assert_eq!(task["title"], "Old task");
    assert!(
        task["intents_detail"].to_string().contains("queued"),
        "{task}"
    );
    assert_eq!(read(&["ai", "status", "--json"])["active"], "corp");
    let dump = one(&home, json!({"op": "dump", "hub": hub}));
    assert_eq!(dump["settings"].as_array().unwrap().len(), 2, "{dump}");

    assert_eq!(scalar(&home, "PRAGMA user_version").unwrap(), "5");
    assert_eq!(rows(&home), stored);
    assert!(files_under(&hub) == files, "a file of the hub was changed");
}

/// AC18: removing a deleted hub from the registry keeps its tasks; registering the same path
/// again shows them.
#[test]
fn removed_root_keeps_rows() {
    let t = tmp();
    let (home, user, hub) = (t.join("T"), t.join("H"), t.join("hub"));
    let (ok, _, err) = cli_in(&home, &user, &t, &["init", "--hub", hub.to_str().unwrap()]);
    assert!(ok, "{err}");
    for title in ["One", "Two"] {
        let (ok, _, err) = cli_in(&home, &user, &hub, &["task", "new", title]);
        assert!(ok, "{err}");
    }
    let tasks = |key: &str| -> usize {
        let c = rusqlite::Connection::open(db::path(&home)).unwrap();
        c.query_row("SELECT COUNT(*) FROM tasks WHERE hub = ?1", [key], |r| {
            r.get(0)
        })
        .unwrap()
    };
    let key = hub.to_string_lossy().into_owned();
    std::fs::remove_dir_all(&hub).unwrap();
    let (ok, _, err) = cli(&home, &["registry", "remove", "hub"]);
    assert!(ok, "{err}");
    assert_eq!(tasks(&key), 2);
    std::fs::create_dir_all(&hub).unwrap();
    let (ok, _, err) = cli_in(&home, &user, &t, &["init", "--hub", hub.to_str().unwrap()]);
    assert!(ok, "{err}");
    let (ok, out, err) = cli_in(&home, &user, &hub, &["task", "list", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(
        ids(&serde_json::from_str(&out).unwrap()),
        ["t-0001", "t-0002"]
    );
}

/// AC10: 4 processes × 25 `runner::update` on one intent lose no update. 20 rounds.
#[test]
fn concurrent_runner_updates_sum() {
    for round in 0..20 {
        let t = tmp();
        let (home, hub) = (t.join("T"), t.join("hub"));
        std::fs::create_dir_all(&hub).unwrap();
        let v = json!({"state": "queued", "stage": "plan", "queued_at": 1});
        let run = runner::Run::from_json(&v).unwrap();
        db::open(&home)
            .unwrap()
            .execute(
                "INSERT INTO runner(hub, intent, json) VALUES(?1, 'x', ?2)",
                [db::key(&hub), run.to_json().to_string()],
            )
            .unwrap();
        let ops = vec![json!({"op": "runner_bump", "hub": hub, "n": 25}); 4];
        children(&home, &ops);
        let v = one(&home, json!({"op": "dump", "hub": hub}));
        assert_eq!(v["runner"]["spawns"], 100, "round {round}");
    }
}

/// AC11 (AI tests): 4 processes each storing one profile's result keep all 4. 20 rounds.
#[test]
fn concurrent_ai_tests_keep_all() {
    let names = ["p0", "p1", "p2", "p3"];
    for round in 0..20 {
        let t = tmp();
        let home = t.join("T");
        let hub = hub_dir(&t, "hub");
        profiles(&hub, &names);
        let ops: Vec<Value> = names
            .iter()
            .map(|p| json!({"op": "record_test", "hub": hub, "profile": p}))
            .collect();
        children(&home, &ops);
        let v = one(&home, json!({"op": "dump", "hub": hub}));
        for p in names {
            assert!(v["ai"][p].is_object(), "round {round} {p}: {v}");
        }
    }
}

/// AC12: 8 processes × 100 events on 8 roots store all 800, each in under 5 s.
const WRITERS_MS: u64 = 5_000;
#[test]
fn concurrent_telemetry_writers() {
    let t = tmp();
    let home = t.join("T");
    let roots: Vec<PathBuf> = (0..8)
        .map(|i| {
            let r = t.join(format!("r{i}"));
            std::fs::create_dir_all(&r).unwrap();
            r
        })
        .collect();
    let ops: Vec<Value> = roots
        .iter()
        .map(|r| json!({"op": "record_event", "root": r, "n": 100}))
        .collect();
    for (i, r) in children(&home, &ops).iter().enumerate() {
        assert!(r["ms"].as_u64().unwrap() < WRITERS_MS, "child {i}: {r}");
    }
    let c = db::open(&home).unwrap();
    let mut total = 0;
    for (i, r) in roots.iter().enumerate() {
        let one = vec![home::Root {
            name: format!("r{i}"),
            path: r.clone(),
            hub: false,
        }];
        let v = telemetry::query_with(&c, &one, "limit=5000").unwrap();
        let n = v["events"].as_array().unwrap().len();
        assert_eq!(n, 100, "r{i}");
        total += n;
    }
    assert_eq!(total, 800);
}

/// The old per-root `telemetry.db` schema (2.19.0).
const OLD_SCHEMA: &str = "
CREATE TABLE events(id INTEGER PRIMARY KEY, ts TEXT, event TEXT, trace_id TEXT, span_id TEXT,
  session_id TEXT, stage TEXT, agent TEXT, model TEXT, via TEXT, origin TEXT, outcome TEXT,
  ms INTEGER, json TEXT NOT NULL);
CREATE TABLE usage_turns(session_id TEXT NOT NULL, source TEXT NOT NULL, turn INTEGER NOT NULL,
  owner TEXT NOT NULL, ts TEXT, input_tokens INTEGER, output_tokens INTEGER,
  cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER, status TEXT, reason TEXT,
  PRIMARY KEY(session_id, source, turn));
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
INSERT INTO meta VALUES('jsonl_imported', '1');
PRAGMA user_version = 1;";

/// An old `telemetry.db` in `root` with `events` (ids out of `ts` order) and usage rows.
fn old_telemetry(root: &Path, events: usize, usage: &[(&str, i64, i64)]) {
    let dir = root.join(".dtech-aidlc/telemetry");
    std::fs::create_dir_all(&dir).unwrap();
    let c = rusqlite::Connection::open(dir.join("telemetry.db")).unwrap();
    c.execute_batch(OLD_SCHEMA).unwrap();
    for i in 0..events {
        let e = json!({"v": 1, "ts": format!("2026-01-01T00:00:{:02}.000Z", (i * 7) % 10), "event": "e", "i": i});
        c.execute(
            "INSERT INTO events(id, ts, event, json) VALUES(?1, ?2, 'e', ?3)",
            rusqlite::params![i as i64 + 1, e["ts"].as_str(), e.to_string()],
        )
        .unwrap();
    }
    for (turn, (owner, input, output)) in usage.iter().enumerate() {
        c.execute(
            "INSERT INTO usage_turns VALUES('S', 'main', ?1, ?2, 't', ?3, ?4, 0, 0, 'available', 'x')",
            rusqlite::params![turn as i64, owner, input, output],
        )
        .unwrap();
    }
}

/// `{owner: (input, output, turns)}`.
type Sums = std::collections::BTreeMap<String, (i64, i64, i64)>;

/// [`Sums`] computed from an old `telemetry.db` with rusqlite.
fn old_sums(root: &Path) -> Sums {
    let c = rusqlite::Connection::open(root.join(".dtech-aidlc/telemetry/telemetry.db")).unwrap();
    let mut st = c
        .prepare("SELECT owner, SUM(input_tokens), SUM(output_tokens), COUNT(*) FROM usage_turns GROUP BY owner")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// AC5: two old `telemetry.db` files and one root with only `events-*.jsonl` are imported with
/// their counts, per-root order and usage sums, and the folders renamed.
#[test]
fn telemetry_migrates() {
    let t = tmp();
    let home = t.join("T");
    let (repo, third) = (t.join("repo"), t.join("third"));
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&third).unwrap();
    let hub = hub_dir(&t, "hub");
    old_telemetry(
        &repo,
        5,
        &[("alpha", 10, 1), ("alpha", 5, 2), ("(shared)", 7, 7)],
    );
    old_telemetry(&hub, 3, &[("beta", 4, 4)]);
    let jsonl: Vec<Value> = (0..4)
        .map(|i| json!({"v": 1, "event": "old", "i": i}))
        .collect();
    std::fs::create_dir_all(third.join(".dtech-aidlc/telemetry")).unwrap();
    write_lines(
        &third.join(".dtech-aidlc/telemetry/events-2026-01-01.jsonl"),
        &jsonl,
    );
    let want: Vec<(&str, Sums)> = vec![("repo", old_sums(&repo)), ("hub", old_sums(&hub))];
    registry(&home, &[(&repo, "repo"), (&hub, "hub"), (&third, "repo")]);
    json_out(&home, &["registry", "--json"]);
    let v = one(&home, json!({"op": "telemetry"}));
    for (name, n) in [("repo", 5), ("hub", 3), ("third", 4)] {
        let order: Vec<i64> = v["query"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["repo"] == name)
            .map(|e| e["i"].as_i64().unwrap())
            .collect();
        assert_eq!(order, (0..n).collect::<Vec<_>>(), "{name}");
    }
    for (name, sums) in want {
        let got: Sums = v["usage"]["usage"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|u| u["repo"] == name)
            .map(|u| {
                let n = |k: &str| u[k].as_i64().unwrap();
                (
                    u["owner"].as_str().unwrap().to_owned(),
                    (n("input_tokens"), n("output_tokens"), n("turns")),
                )
            })
            .collect();
        assert_eq!(got, sums, "{name}");
    }
    for r in [&repo, &hub, &third] {
        assert!(r.join(".dtech-aidlc/telemetry.migrated").is_dir());
        assert!(!r.join(".dtech-aidlc/telemetry").exists());
    }
}

/// AC13: with telemetry off, `start` and the hook store nothing, and `monitor` still reads.
#[test]
fn telemetry_off_writes_nothing() {
    let t = tmp();
    let (home, user, repo) = (t.join("T"), t.join("H"), t.join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    let (ok, _, err) = cli_in(&home, &user, &repo, &["install"]);
    assert!(ok, "{err}");
    let before = (count(&home, "events"), count(&home, "usage_turns"));
    let run = |args: &[&str], stdin: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
            .args(args)
            .current_dir(&repo)
            .env("DTECH_AIDLC_HOME", &home)
            .env("HOME", &user)
            .env("DTECH_AIDLC_TELEMETRY", "off")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        let _ = c.stdin.take().unwrap().write_all(stdin.as_bytes());
        let out = c.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["start", "x"], "");
    let transcript = t.join("A.jsonl");
    std::fs::write(&transcript, "").unwrap();
    let envelope = json!({"session_id": "A", "cwd": repo, "transcript_path": transcript, "hook_event_name": "Stop"});
    run(
        &["telemetry", "collect-session", "--hook"],
        &envelope.to_string(),
    );
    assert_eq!(
        (count(&home, "events"), count(&home, "usage_turns")),
        before
    );
    run(&["monitor", "--json"], "");
}

/// Every file under `dir` with its bytes (compared in full, which is stricter than a hash).
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
    out.sort();
    out
}

fn cli_stdin(home: &Path, cwd: &Path, args: &[&str], stdin: &str) -> (bool, String) {
    use std::io::Write;
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(args)
        .current_dir(cwd)
        .env("DTECH_AIDLC_HOME", home)
        .env("HOME", home.join("user"))
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// AC14: the files that stay files keep their paths (and bytes, where nothing changes them), no
/// old state file comes back, the token stays 0600, and no secret reaches the database.
#[test]
fn out_of_scope_files_unchanged() {
    const AI_KEY: &str = "sk-test-SECRET-5678";
    const PAT: &str = "github_pat_TEST_SECRET_9877";
    let t = tmp();
    let (home, user, hub, repo) = (t.join("T"), t.join("H"), t.join("hub"), t.join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    let ok = |cwd: &Path, args: &[&str]| -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let (ok, out, err) = cli_in(&home, &user, cwd, &args);
        assert!(ok, "{args:?}: {err}");
        serde_json::from_str(&out).unwrap_or(Value::Null)
    };
    ok(&t, &["init", "--hub", hub.to_str().unwrap()]);
    ok(&repo, &["install"]);
    let hub = hub.canonicalize().unwrap();
    let dot = hub.join(".dtech-aidlc");
    common::add_fixture_repo(&hub);
    std::fs::create_dir_all(dot.join("agents")).unwrap();
    std::fs::create_dir_all(dot.join("templates")).unwrap();
    std::fs::write(dot.join("agents/dtech-aidlc-designer.md"), "Agent note.\n").unwrap();
    std::fs::write(dot.join("templates/design.md"), "## Extra\ny\n").unwrap();
    let id = ok(&hub, &["start", "Out of scope"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    common::write_artifact(&hub, &id, "plan");
    // Recorded: config.json, repos.json, every state.json, the intent markdown, agents/**,
    // templates/** (hub), and the repo's config.json.
    let recorded: Vec<(PathBuf, Vec<u8>)> = files_under(&dot)
        .into_iter()
        .chain(files_under(&repo.join(".dtech-aidlc")))
        .filter(|(p, _)| {
            let n = p.file_name().unwrap().to_string_lossy();
            n == "config.json" || n == "repos.json" || n == "state.json" || n.ends_with(".md")
        })
        .collect();
    assert!(recorded.len() >= 7, "{recorded:?}");
    ok(&hub, &["report", &id, "plan"]);
    ok(&hub, &["approve", &id, "plan"]);
    ok(&hub, &["task", "new", "Scope"]);
    ok(&hub, &["intent", "run", &id]);
    let profile = r#"{"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}}"#;
    for (args, input) in [
        (vec!["ai", "profile", "set", "corp"], profile),
        (vec!["ai", "set-key", "corp"], AI_KEY),
        (vec!["github", "set-token"], PAT),
    ] {
        let (ok, err) = cli_stdin(&home, &hub, &args, input);
        assert!(ok, "{args:?}: {err}");
    }
    let (ok, _, err) = cli_in(&home, &user, &hub, &["token", "show"]);
    assert!(ok, "{err}");
    // Changed by the commands: the hub config (AI profile), the intent's state.
    let changes = |p: &Path| {
        let n = p.file_name().unwrap().to_string_lossy();
        n == "state.json" || p == dot.join("config.json")
    };
    for (p, bytes) in &recorded {
        assert!(p.is_file(), "{} is gone", p.display());
        if !changes(p) {
            assert_eq!(&std::fs::read(p).unwrap(), bytes, "{}", p.display());
        }
    }
    assert!(!dot.join("tasks").exists());
    for (p, _) in files_under(&hub).iter().chain(files_under(&repo).iter()) {
        let n = p.file_name().unwrap().to_string_lossy();
        assert!(
            ![
                "runner.json",
                "ai-tests.json",
                "settings-audit.jsonl",
                "extensions-audit.jsonl"
            ]
            .contains(&n.as_ref())
                && !n.ends_with("telemetry.db"),
            "{}",
            p.display()
        );
    }
    #[cfg(unix)]
    assert_eq!(mode(&home.join("token")), 0o600);
    for x in ["", "-wal", "-shm"] {
        let f = PathBuf::from(format!("{}{x}", db::path(&home).display()));
        let Ok(bytes) = std::fs::read(&f) else {
            continue;
        };
        for secret in [AI_KEY, PAT] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{} holds {secret}",
                f.display()
            );
        }
    }
}

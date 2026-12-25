//! Every operation leaves one event: trace = intent, span = intent/stage, no free text.
//! In-process writes go to the in-process home (`here()`, `target/test-home`); a spawned CLI
//! writes to `test_home(root)`. Each read names the home its data was written to.
mod common;
use common::*;
use dtech_aidlc_core::{db, home, intent, telemetry};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The in-process home.
fn here() -> PathBuf {
    home::dir().unwrap()
}

fn events(home: &Path, root: &Path) -> Vec<Value> {
    query_home(home, root, "limit=5000").unwrap()["events"]
        .as_array()
        .unwrap()
        .clone()
}

/// The root's telemetry folder of old versions; nothing creates it any more.
fn old_dir(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("telemetry")
}

#[test]
fn operations_emit_trace_and_span_with_agent_and_model() {
    let root = tmp();
    let id = intent::start(&root, "cli", "Secret customer name ACME", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "mcp", Some(&id), "plan").unwrap();
    intent::approve(&root, &id, "plan", Some("private note")).unwrap();
    let _ = intent::approve(&root, &id, "design", None); // fails: not reported

    let ev = events(&here(), &root);
    let names: Vec<&str> = ev.iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "intent.started",
            "stage.reported",
            "gate.approved",
            "gate.approved"
        ]
    );
    let reported = &ev[1];
    assert_eq!(reported["trace_id"], id.as_str());
    assert_eq!(reported["span_id"], format!("{id}/plan"));
    assert_eq!(reported["agent"], "dtech-aidlc-planner");
    assert_eq!(reported["model"], "opus");
    assert_eq!(reported["via"], "mcp");
    assert_eq!(ev[3]["outcome"], "error");
    // ids only: titles and notes never reach telemetry (the rows of this root; the shared
    // test database holds other tests' rows too)
    let raw = Value::from(ev).to_string();
    assert!(!raw.contains("ACME") && !raw.contains("private note"));
    assert!(!old_dir(&root).exists());
}

#[test]
fn session_filters_preserve_snapshots_legacy_order_and_limits() {
    use serde_json::json;
    let root = tmp();
    let dir = old_dir(&root);
    std::fs::create_dir_all(&dir).unwrap();
    let rows = [
        json!({"v":1,"trace_id":"existing","event":"legacy"}),
        json!({"v":1,"session_id":"A_Z-9","trace_id":"existing","ts":"same","input_tokens":10}),
        json!({"v":1,"session_id":"B","trace_id":"existing"}),
        json!({"v":1,"session_id":"A_Z-9","ts":"same","input_tokens":null,"usage_status":"unavailable"}),
    ];
    std::fs::write(
        dir.join("events-2026-01-01.jsonl"),
        rows.iter().map(|v| format!("{v}\n")).collect::<String>(),
    )
    .unwrap();
    let many = (0..5100)
        .map(|i| format!("{}\n", json!({"session_id":"A","i":i})))
        .collect::<String>();
    std::fs::write(dir.join("events-2026-01-02.jsonl"), many).unwrap();
    // the import runs once, on the first open after the root is registered, so both files are
    // written first; a home of its own
    let h = tmp().join("home");
    home::register(&h, &root, false).unwrap();
    let query = |root: &Path, q: &str| query_home(&h, root, q);
    assert_eq!(
        query(&root, "trace=existing").unwrap()["events"],
        json!([rows[0], rows[1], rows[2]])
    );
    let v = query(&root, "session=A_Z-9").unwrap();
    assert_eq!(v["events"], json!([rows[1], rows[3]]));
    assert_eq!(
        query(&root, "trace=existing&session=A_Z-9&limit=1").unwrap()["events"],
        json!([rows[1]])
    );
    assert_eq!(
        query(&root, "session=A_Z-9&limit=1").unwrap()["events"],
        json!([rows[3]])
    );
    for id in ["absent".to_owned(), "x".repeat(128)] {
        assert_eq!(
            query(&root, &format!("session={id}")).unwrap()["events"],
            json!([])
        );
    }
    for q in [
        "session=".to_owned(),
        "session=../x".to_owned(),
        "session=a.b".to_owned(),
        "session=é".to_owned(),
        format!("session={}", "x".repeat(129)),
        "session=A&unknown=x".to_owned(),
        "trace=A_Z-9".to_owned(),
    ] {
        assert_eq!(query(&root, &q).unwrap_err(), (400, "bad_query"), "{q}");
    }
    let default = query(&root, "session=A").unwrap();
    assert_eq!(default["events"].as_array().unwrap().len(), 1000);
    assert_eq!(default["events"][0]["i"], 4100);
    let max = query(&root, "session=A&limit=5000").unwrap();
    assert_eq!(max["events"].as_array().unwrap().len(), 5000);
    assert_eq!(max["events"][0]["i"], 100);
}

#[test]
fn query_reads_sqlite_and_keeps_contract() {
    let root = tmp();
    for i in 0..6 {
        let mut f = serde_json::Map::new();
        f.insert("event".into(), serde_json::json!("e"));
        f.insert("i".into(), serde_json::json!(i));
        f.insert(
            "trace_id".into(),
            serde_json::json!(if i % 2 == 0 { "even" } else { "odd" }),
        );
        f.insert(
            "session_id".into(),
            serde_json::json!(if i < 3 { "S1" } else { "S2" }),
        );
        telemetry::record(&root, f);
    }
    let query = |root: &Path, q: &str| query_home(&here(), root, q);
    let all = query(&root, "limit=5000").unwrap();
    let idx: Vec<i64> = all["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["i"].as_i64().unwrap())
        .collect();
    assert_eq!(idx, [0, 1, 2, 3, 4, 5]);
    assert_eq!(all["events"][0]["v"], 1);
    assert!(all["events"][0]["ts"].is_string());
    // filters AND before the limit; newest rows, oldest first
    let v = query(&root, "trace=even&session=S1").unwrap();
    assert_eq!(v["events"].as_array().unwrap().len(), 2);
    let v = query(&root, "trace=even&limit=2").unwrap();
    assert_eq!(v["events"][0]["i"], 2);
    assert_eq!(v["events"][1]["i"], 4);
    let v = query(&root, "session=S2&limit=1").unwrap();
    assert_eq!(v["events"][0]["i"], 5);
    assert_eq!(
        query(&root, "").unwrap()["events"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    for bad in ["x=1", "limit=0", "limit=99999", "trace=../x", "trace"] {
        assert_eq!(query(&root, bad).unwrap_err(), (400, "bad_query"), "{bad}");
    }
    // nothing is written under the root
    assert!(!old_dir(&root).exists());
}

#[test]
fn writes_go_to_sqlite_not_jsonl() {
    let root = tmp();
    intent::start(&root, "cli", "x", None).unwrap();
    let names: Vec<String> = db(&here())
        .prepare("SELECT event FROM events WHERE root = ?1 ORDER BY id")
        .unwrap()
        .query_map([db::key(&root)], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(names, ["intent.started"]);
    assert!(!old_dir(&root).exists());
}

#[test]
fn a_fresh_folder_reads_empty_and_creates_nothing() {
    let root = tmp();
    assert_eq!(
        query_home(&here(), &root, "").unwrap()["events"],
        serde_json::json!([])
    );
    assert!(!old_dir(&root).exists());
}

#[test]
fn telemetry_off_creates_no_folder() {
    // runs the CLI so the env var does not leak into other tests
    let root = tmp();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(["start", "x"])
        .current_dir(&root)
        .env("DTECH_AIDLC_HOME", test_home(&root))
        .env("DTECH_AIDLC_TELEMETRY", "off")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!old_dir(&root).exists());
    assert_eq!(events(&test_home(&root), &root), Vec::<Value>::new());
}

#[test]
fn concurrent_writers_do_not_lose_events() {
    let root = tmp();
    let hs: Vec<_> = (0..2)
        .map(|g| {
            let root = root.clone();
            std::thread::spawn(move || {
                for i in 0..50 {
                    let mut f = serde_json::Map::new();
                    f.insert("event".into(), serde_json::json!("w"));
                    f.insert("g".into(), serde_json::json!(g));
                    f.insert("i".into(), serde_json::json!(i));
                    telemetry::record(&root, f);
                }
            })
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let n: i64 = db(&here())
        .query_row(
            "SELECT COUNT(*) FROM events WHERE root = ?1",
            [db::key(&root)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 100);
}

#[test]
fn store_failures_never_fail_a_stage_command() {
    // a directory where the database file should be (the CLI's own home)
    let root = tmp();
    std::fs::create_dir_all(test_home(&root).join(db::FILE)).unwrap();
    let out = cli(&root, &["start", "still works"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // a lock held longer than the busy timeout (2 s), on the CLI's home, not the shared one
    let root = tmp();
    let h = test_home(&root);
    drop(db::open(&h).unwrap());
    let c = db(&h);
    c.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let t = std::time::Instant::now();
    let out = cli(&root, &["start", "locked"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
    c.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn query_filters_by_trace_and_limits() {
    let root = tmp();
    let a = intent::start(&root, "cli", "a", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::start(&root, "cli", "b", None).unwrap();
    intent::next(&root, "cli", Some(&a)).unwrap();
    let only_a = query_home(&here(), &root, &format!("trace={a}")).unwrap();
    assert_eq!(only_a["events"].as_array().unwrap().len(), 2);
    let last = query_home(&here(), &root, "limit=1").unwrap();
    assert_eq!(last["events"][0]["event"], "stage.next");
}

#[test]
fn gates_record_via_and_the_new_events_without_notes() {
    let root = tmp();
    let id = intent::start(&root, "cli", "gates", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "mcp", Some(&id), "plan").unwrap();
    intent::approve(&root, &id, "plan", None).unwrap(); // typed: via cli
    write_artifact(&root, &id, "design");
    intent::report(&root, "mcp", Some(&id), "design").unwrap();
    intent::decide(&root, &id, "approve", Some("design"), None).unwrap(); // via ask
    write_artifact(&root, &id, "build");
    intent::decide(&root, &id, "plan-accept", None, None).unwrap();
    intent::decide(&root, &id, "back", Some("design"), Some("secret back note")).unwrap();

    let ev = events(&here(), &root);
    let find = |name: &str| {
        ev.iter()
            .find(|e| e["event"] == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let approvals: Vec<&Value> = ev
        .iter()
        .filter(|e| e["event"] == "gate.approved")
        .collect();
    assert_eq!(
        (approvals[0]["via"].as_str(), approvals[1]["via"].as_str()),
        (Some("cli"), Some("ask"))
    );
    assert_eq!(find("plan.accepted")["via"], "ask");
    assert_eq!(find("plan.accepted")["stage"], "build");
    assert_eq!(find("gate.back")["via"], "ask");
    let raw = Value::from(ev.clone()).to_string();
    assert!(!raw.contains("secret back note"));
}

fn db(home: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(db::path(home)).unwrap()
}
fn count(c: &rusqlite::Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// A registered root's old `events-*.jsonl` are imported once, on the first open, and kept as
/// `telemetry.migrated/`; a file written later at the old path is never imported.
#[test]
fn legacy_jsonl_is_imported_once_and_kept() {
    let root = tmp();
    let dir = old_dir(&root);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("events-2026-12-02.jsonl");
    std::fs::write(&file, "{\"v\":1,\"event\":\"a\",\"trace_id\":\"t\"}\nnot json\n{\"v\":1,\"event\":\"b\",\"ms\":5}\n").unwrap();
    let before = std::fs::read(&file).unwrap();
    let h = tmp().join("home");
    home::register(&h, &root, false).unwrap();
    for _ in 0..2 {
        drop(db::open(&h).unwrap());
    }
    // a file that appears after the import is not imported
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("events-2026-12-03.jsonl"),
        "{\"v\":1,\"event\":\"late\"}\n",
    )
    .unwrap();
    drop(db::open(&h).unwrap());
    let c = db(&h);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM events"), 2);
    assert_eq!(count(&c, "SELECT COUNT(*) FROM imported_roots"), 1);
    assert_eq!(count(&c, "PRAGMA user_version"), 2);
    let names: Vec<String> = c
        .prepare("SELECT event FROM events WHERE root = ?1 ORDER BY id")
        .unwrap()
        .query_map([db::key(&root)], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(count(&c, "SELECT ms FROM events WHERE event='b'"), 5);
    let kept = root.join(".dtech-aidlc/telemetry.migrated/events-2026-12-02.jsonl");
    assert_eq!(
        std::fs::read(kept).unwrap(),
        before,
        "legacy file must stay untouched"
    );
}

/// One usage row of `root` in `home`'s database.
fn put_usage(
    home: &Path,
    root: &Path,
    owner: &str,
    session: &str,
    turn: i64,
    counts: [Option<i64>; 4],
    status: &str,
) {
    db::open(home).unwrap().execute(
        "INSERT INTO usage_turns(root,session_id,source,turn,owner,ts,input_tokens,output_tokens,cache_read_input_tokens,cache_creation_input_tokens,status,reason) VALUES(?9,?1,'main',?2,?3,'t',?4,?5,?6,?7,?8,'x')",
        rusqlite::params![session, turn, owner, counts[0], counts[1], counts[2], counts[3], status, db::key(root)],
    ).unwrap();
}
fn owner_usage(home: &Path, root: &Path, q: &str, owner: &str) -> Option<Value> {
    usage_home(home, root, q).unwrap()["usage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["owner"] == owner)
        .cloned()
}

#[test]
fn unknown_stays_unknown() {
    let root = tmp();
    put_usage(&here(), &root, "alpha", "S", 0, [None; 4], "unavailable");
    put_usage(
        &here(),
        &root,
        "beta",
        "S",
        1,
        [Some(0), Some(0), Some(0), Some(0)],
        "available",
    );
    let a = owner_usage(&here(), &root, "", "alpha").unwrap();
    for k in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ] {
        assert!(a[k].is_null(), "{k} must be null, never 0");
    }
    assert_eq!(
        (
            a["status"].as_str(),
            a["turns"].as_i64(),
            a["sessions"].as_i64()
        ),
        (Some("unavailable"), Some(1), Some(1))
    );
    // a known zero stays 0
    assert_eq!(
        owner_usage(&here(), &root, "", "beta").unwrap()["input_tokens"],
        0
    );
    // the unknown row is no zero in the database
    let zeros: i64 = db(&here()).query_row(
        "SELECT COUNT(*) FROM usage_turns WHERE root = ?1 AND status!='available' AND (input_tokens=0 OR output_tokens=0)",
        [db::key(&root)], |r| r.get(0)).unwrap();
    assert_eq!(zeros, 0);
}

#[test]
fn partial_status_for_mixed_rows() {
    let root = tmp();
    put_usage(
        &here(),
        &root,
        "alpha",
        "S",
        0,
        [Some(10), Some(1), Some(2), Some(3)],
        "available",
    );
    put_usage(
        &here(),
        &root,
        "alpha",
        "S",
        1,
        [Some(5), Some(1), Some(1), Some(1)],
        "available",
    );
    put_usage(&here(), &root, "alpha", "T", 0, [None; 4], "unavailable");
    put_usage(
        &here(),
        &root,
        "beta",
        "S",
        2,
        [Some(1), None, Some(1), Some(1)],
        "partial",
    );
    let a = owner_usage(&here(), &root, "trace=alpha", "alpha").unwrap();
    assert_eq!(
        (
            a["status"].as_str(),
            a["input_tokens"].as_i64(),
            a["turns"].as_i64(),
            a["sessions"].as_i64()
        ),
        (Some("partial"), Some(15), Some(3), Some(2))
    );
    assert!(
        owner_usage(&here(), &root, "trace=alpha", "beta").is_none(),
        "trace= returns one owner"
    );
    let b = owner_usage(&here(), &root, "", "beta").unwrap();
    assert_eq!(
        (b["status"].as_str(), b["output_tokens"].is_null()),
        (Some("partial"), true)
    );
}

#[test]
fn usage_query_keeps_the_guards() {
    let root = tmp();
    let usage = |q: &str| usage_home(&here(), &root, q);
    assert_eq!(usage("").unwrap(), serde_json::json!({"usage": []}));
    assert!(!old_dir(&root).exists());
    for bad in ["x=1", "session=A", "trace=../x", "trace", "trace=a&limit=1"] {
        assert_eq!(usage(bad).unwrap_err(), (400, "bad_query"), "{bad}");
    }
}

fn cli(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(args)
        .current_dir(root)
        .env("DTECH_AIDLC_HOME", test_home(root))
        .output()
        .unwrap()
}

#[test]
fn usage_report_matches_api_and_sql() {
    let root = tmp();
    let id = intent::start(&root, "cli", "report", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The CLI reads its own home: every row it reports on is written there.
    let th = test_home(&root);
    assert!(!cli(&root, &["approve", &id, "plan"]).status.success()); // one error event
    put_usage(
        &th,
        &root,
        &id,
        "S1234567890",
        0,
        [Some(10), Some(2), Some(30), Some(4)],
        "available",
    );
    put_usage(
        &th,
        &root,
        &id,
        "S1234567890",
        1,
        [Some(5), Some(1), Some(0), Some(0)],
        "available",
    );
    put_usage(
        &th,
        &root,
        "(unattributed)",
        "S1234567890",
        2,
        [Some(99), Some(99), Some(99), Some(99)],
        "available",
    );
    let out = cli(&root, &["usage", &id, "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let api = owner_usage(&th, &root, &format!("trace={id}"), &id).unwrap();
    let sql: (i64, i64, i64, i64) = db(&th).query_row(
        "SELECT SUM(input_tokens),SUM(output_tokens),SUM(cache_read_input_tokens),SUM(cache_creation_input_tokens) FROM usage_turns WHERE owner=?1 AND root=?2",
        [&id, &db::key(&root)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
    assert_eq!(sql, (15, 3, 30, 4));
    for (k, n) in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .zip([15, 3, 30, 4])
    {
        assert_eq!(
            (&v[*k], &api[*k]),
            (&Value::from(n), &Value::from(n)),
            "{k}"
        );
    }
    let ev = query_home(&th, &root, &format!("trace={id}")).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(v["events"], ev.len());
    assert_eq!(
        v["errors"],
        ev.iter().filter(|e| e["outcome"] == "error").count()
    );
    assert!(v["errors"].as_i64().unwrap() >= 1);
    assert_eq!(
        (v["id"].as_str(), v["status"].as_str(), v["turns"].as_i64()),
        (Some(id.as_str()), Some("available"), Some(2))
    );
    assert_eq!(v["sessions"][0]["session"], "S1234567");
    assert_eq!(v["sessions"][0]["turns"], 2);
    assert_eq!(v["sessions"][0]["input_tokens"], 15);
    // bad id and missing intent
    for bad in ["../x", "nope"] {
        let out = cli(&root, &["usage", bad]);
        assert_eq!(out.status.code(), Some(1), "{bad}");
    }
}

#[test]
fn usage_text_says_unknown_never_zero() {
    let root = tmp();
    let id = intent::start(&root, "cli", "unknown", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    put_usage(
        &test_home(&root),
        &root,
        &id,
        "S",
        0,
        [None; 4],
        "unavailable",
    );
    let text = String::from_utf8(cli(&root, &["usage", &id]).stdout).unwrap();
    for k in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ] {
        assert!(text.contains(&format!("{k}: unknown")), "{text}");
    }
    let v: Value = serde_json::from_slice(&cli(&root, &["usage", &id, "--json"]).stdout).unwrap();
    assert!(v["input_tokens"].is_null());
    // an intent with no usage rows at all is unknown too
    let id2 = intent::start(&root, "cli", "empty", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let v: Value = serde_json::from_slice(&cli(&root, &["usage", &id2, "--json"]).stdout).unwrap();
    assert!(v["input_tokens"].is_null());
    assert_eq!(
        (v["status"].as_str(), v["turns"].as_i64()),
        (Some("unavailable"), Some(0))
    );
}

fn two_roots() -> (std::path::PathBuf, Vec<dtech_aidlc_core::home::Root>) {
    let t = tmp();
    let roots: Vec<_> = ["a", "b"]
        .iter()
        .map(|n| {
            std::fs::create_dir_all(t.join(n)).unwrap();
            dtech_aidlc_core::home::Root {
                name: (*n).into(),
                path: t.join(n),
                hub: false,
            }
        })
        .collect();
    (t, roots)
}

#[test]
fn query_merges_roots_with_repo_name() {
    let (_t, roots) = two_roots();
    // interleaved: a1 b2 a3 b4
    for (i, r) in [0usize, 1, 0, 1].iter().enumerate() {
        let e = serde_json::json!({"v": 1, "ts": format!("2026-12-16T00:00:0{i}.000Z"), "event": "e", "i": i});
        dtech_aidlc_core::store::record_event(&here(), &roots[*r].path, &e).unwrap();
    }
    let v = telemetry::query(&roots, "").unwrap();
    let got: Vec<(i64, &str)> = v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["i"].as_i64().unwrap(), e["repo"].as_str().unwrap()))
        .collect();
    assert_eq!(got, [(0, "a"), (1, "b"), (2, "a"), (3, "b")]);
    assert_eq!(v["skipped"], serde_json::json!([]));
    let a = telemetry::query(&roots, "root=a").unwrap();
    assert!(a["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["repo"] == "a"));
    assert_eq!(a["events"].as_array().unwrap().len(), 2);
    let last = telemetry::query(&roots, "limit=1").unwrap();
    assert_eq!(last["events"].as_array().unwrap().len(), 1);
    assert_eq!(
        (
            last["events"][0]["i"].as_i64(),
            last["events"][0]["repo"].as_str()
        ),
        (Some(3), Some("b"))
    );
}

#[test]
fn usage_same_trace_in_two_repos_is_one_row_per_repo() {
    let (_t, roots) = two_roots();
    put_usage(
        &here(),
        &roots[0].path,
        "same-id",
        "S",
        0,
        [Some(10), Some(1), Some(0), Some(0)],
        "available",
    );
    put_usage(
        &here(),
        &roots[1].path,
        "same-id",
        "S",
        0,
        [Some(7), Some(2), Some(0), Some(0)],
        "available",
    );
    let v = telemetry::usage(&roots, "trace=same-id").unwrap();
    let rows = v["usage"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0]["repo"].as_str(),
            rows[0]["owner"].as_str(),
            rows[0]["input_tokens"].as_i64()
        ),
        (Some("a"), Some("same-id"), Some(10))
    );
    assert_eq!(
        (
            rows[1]["repo"].as_str(),
            rows[1]["owner"].as_str(),
            rows[1]["input_tokens"].as_i64()
        ),
        (Some("b"), Some("same-id"), Some(7))
    );
}

#[test]
fn missing_root_is_skipped() {
    let (_t, roots) = two_roots();
    put_usage(
        &here(),
        &roots[0].path,
        "x",
        "S",
        0,
        [Some(1), Some(1), Some(1), Some(1)],
        "available",
    );
    std::fs::remove_dir_all(&roots[1].path).unwrap();
    let v = telemetry::usage(&roots, "").unwrap();
    assert_eq!(v["usage"].as_array().unwrap().len(), 1);
    assert_eq!(v["skipped"], serde_json::json!(["b"]));
    let v = telemetry::query(&roots, "root=b").unwrap();
    assert_eq!(v, serde_json::json!({"events": [], "skipped": ["b"]}));
    let v = telemetry::usage(&roots, "root=b").unwrap();
    assert_eq!(v, serde_json::json!({"usage": [], "skipped": ["b"]}));
}

/// AC2 (Mode 1): a command naming a missing intent fails and records no event; an error on an
/// existing intent still records one.
#[test]
fn missing_intent_records_no_event() {
    let root = tmp();
    let id = intent::start(&root, "cli", "real", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The in-process `start` event is in the in-process home; the CLI writes to its own.
    let th = test_home(&root);
    let n = events(&th, &root).len();
    for args in [
        vec!["next", "nope"],
        vec!["report", "nope", "plan"],
        vec!["approve", "nope", "plan"],
        vec!["reject", "nope", "plan", "--note", "x"],
        vec!["back", "nope", "plan", "--note", "x"],
        vec!["skip", "nope", "plan", "--reason", "x"],
        vec!["close", "nope", "--reason", "x"],
        vec!["decide", "nope", "approve", "plan"],
        vec!["review", "nope", "plan", "approve", "r"],
    ] {
        assert!(!cli(&root, &args).status.success(), "{args:?}");
        assert_eq!(events(&th, &root).len(), n, "{args:?}");
    }
    assert!(events(&th, &root).iter().all(|e| e["trace_id"] != "nope"));
    assert!(!cli(&root, &["reject", &id, "plan", "--note", "x"])
        .status
        .success());
    assert_eq!(events(&th, &root).len(), n + 1);
}

//! Constructed synthetic fixtures only. Real transcripts are checked by hand (see CHANGELOG 2.0.8).
mod common;
use common::*;
use dtech_aidlc_core::db;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Synthetic {
    root: PathBuf,
    config: PathBuf,
    source: PathBuf,
}
impl Synthetic {
    fn new() -> Self {
        let root = tmp();
        let config = root.join("synthetic-config");
        let source = config.join("projects/custom-project/A.jsonl");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "").unwrap();
        Self {
            root,
            config,
            source,
        }
    }
    fn envelope(&self) -> Value {
        json!({"session_id":"A","cwd":self.root,"transcript_path":self.source,"hook_event_name":"Stop",
            "last_assistant_message":"PRIVATE_CONTENT","title":"PRIVATE_TITLE","reason":"PRIVATE_REASON","unknown":"PRIVATE_UNKNOWN"})
    }
    fn rows(&self, rows: &[Value]) {
        std::fs::write(
            &self.source,
            rows.iter().map(|v| format!("{v}\n")).collect::<String>(),
        )
        .unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
        c.args(args)
            .current_dir(&self.root)
            .env("CLAUDE_CONFIG_DIR", &self.config)
            .env("HOME", self.root.join("synthetic-home"))
            .env("DTECH_AIDLC_HOME", test_home(&self.root))
            .env("DTECH_AIDLC_TELEMETRY", "on")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    fn run(&self, args: &[&str], input: &[u8]) -> Output {
        run_input(self.command(args), input)
    }
    fn collect(&self) -> Value {
        let out = self.run(
            &["telemetry", "collect-session", "--json"],
            self.envelope().to_string().as_bytes(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
        serde_json::from_slice(&out.stdout).unwrap()
    }
    /// Same project and config, another session id (own transcript file, own envelope).
    fn rows_as(&self, id: &str, rows: &[Value]) {
        let path = self
            .config
            .join(format!("projects/custom-project/{id}.jsonl"));
        let text: String = rows
            .iter()
            .map(|v| {
                let mut v = v.clone();
                v["sessionId"] = json!(id);
                format!("{v}\n")
            })
            .collect();
        std::fs::write(path, text).unwrap();
    }
    fn collect_as(&self, id: &str) {
        let env = json!({"session_id":id,"cwd":self.root,"hook_event_name":"Stop",
            "transcript_path":self.config.join(format!("projects/custom-project/{id}.jsonl"))});
        let out = self.run(
            &["telemetry", "collect-session", "--json"],
            env.to_string().as_bytes(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    /// The home every collect in this file writes to (the CLI's).
    fn home(&self) -> PathBuf {
        test_home(&self.root)
    }
    fn events(&self) -> Vec<Value> {
        query_home(&self.home(), &self.root, "session=A").unwrap()["events"]
            .as_array()
            .unwrap()
            .clone()
    }
}
impl Drop for Synthetic {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn run_input(mut command: Command, input: &[u8]) -> Output {
    let mut child = command.spawn().unwrap();
    // A rejected envelope can close stdin early; this is not a harness failure.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}
fn response(id: &str, input: u64, output: u64, read: u64, creation: u64) -> Value {
    json!({"type":"assistant","sessionId":"A","message":{"id":id,"model":"synthetic-model",
        "content":[{"type":"text","text":"PRIVATE_CONTENT"}],"usage":{"input_tokens":input,"output_tokens":output,
        "cache_read_input_tokens":read,"cache_creation_input_tokens":creation}}})
}
fn assert_silent(out: &Output) {
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
    assert!(out.stderr.is_empty());
}
fn assert_counts(v: &Value, expected: [u64; 4]) {
    for (k, n) in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .zip(expected)
    {
        assert_eq!(v[*k], n, "{k}");
    }
}

#[test]
fn synthetic_ac1_duplicates_resumes_isolation_and_privacy() {
    let f = Synthetic::new();
    let first = response("r1", 100, 20, 300, 40);
    let second = response("r2", 50, 10, 200, 0);
    let mut foreign = first.clone();
    foreign["sessionId"] = json!("B");
    let mut side = response("side", 99999, 99999, 99999, 99999);
    side["isSidechain"] = json!(true);
    let child = f.source.parent().unwrap().join("subagents/child.jsonl");
    std::fs::create_dir_all(child.parent().unwrap()).unwrap();
    std::fs::write(
        child,
        format!("{}\n", response("child", 99999, 99999, 99999, 99999)),
    )
    .unwrap();
    f.rows(&[
        response("r1", 100, 5, 300, 40),
        first.clone(),
        first.clone(),
        second.clone(),
        foreign,
        side,
    ]);
    for _ in 0..2 {
        assert_counts(&f.collect(), [150, 30, 500, 40]);
    }
    let out = f.run(
        &["telemetry", "collect-session", "--hook"],
        f.envelope().to_string().as_bytes(),
    );
    assert_silent(&out);
    let events = f.events();
    assert_eq!(events.len(), 3);
    for event in events {
        assert_counts(&event, [150, 30, 500, 40]);
        assert_eq!(event["v"], 1);
        assert_eq!(event["via"], "cli");
        assert_eq!(event["usage_record_count"], 2);
        assert_eq!(event["outcome"], "ok");
        let mut keys: Vec<_> = event
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "checkpoint",
                "event",
                "input_tokens",
                "ms",
                "origin",
                "outcome",
                "output_tokens",
                "session_id",
                "ts",
                "usage_kind",
                "usage_reason",
                "usage_record_count",
                "usage_scope",
                "usage_source",
                "usage_status",
                "v",
                "via"
            ]
        );
        let raw = event.to_string();
        for secret in ["PRIVATE_", "synthetic-model", f.root.to_str().unwrap()] {
            assert!(!raw.contains(secret));
        }
    }
    // Start with one response, then retained resume, then graceful end. Each process rescans.
    f.rows(std::slice::from_ref(&first));
    assert_counts(&f.collect(), [100, 20, 300, 40]);
    f.rows(&[first, second, response("retry", 1, 2, 3, 4)]);
    assert_counts(&f.collect(), [151, 32, 503, 44]);
    let mut end = f.envelope();
    end["hook_event_name"] = json!("SessionEnd");
    assert_silent(&f.run(
        &["telemetry", "collect-session", "--hook"],
        end.to_string().as_bytes(),
    ));
    let events = f.events();
    assert_eq!(events[3]["checkpoint"], "turn");
    assert_eq!(events[4]["checkpoint"], "turn");
    assert_eq!(events[5]["checkpoint"], "session_end");
    assert_counts(&events[5], [151, 32, 503, 44]);
    // Source history loss lowers the next replacement; never reuses an older count.
    f.rows(&[]);
    let unavailable = f.collect();
    assert_eq!(unavailable["usage_status"], "unavailable");
    assert!(f.events().last().unwrap()["input_tokens"].is_null());
    let b = f.source.with_file_name("B.jsonl");
    let mut row = response("new", 7, 8, 9, 0);
    row["sessionId"] = json!("B");
    std::fs::write(&b, format!("{row}\n")).unwrap();
    let mut env = f.envelope();
    env["session_id"] = json!("B");
    env["transcript_path"] = json!(b);
    let out = f.run(
        &["telemetry", "collect-session", "--json"],
        env.to_string().as_bytes(),
    );
    assert!(out.status.success());
    assert_counts(
        &serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        [7, 8, 9, 0],
    );
}

#[test]
fn cli_hook_errors_are_silent_and_explicit_errors_are_sanitized() {
    let f = Synthetic::new();
    let mut invalid = vec![
        b"not-json PRIVATE_SECRET".to_vec(),
        b"[]".to_vec(),
        vec![b' '; 65537],
    ];
    for (key, val) in [
        ("session_id", json!("../PRIVATE_SECRET")),
        ("cwd", json!("/PRIVATE_SECRET")),
        ("hook_event_name", json!("PRIVATE_SECRET")),
        ("transcript_path", json!("/PRIVATE_SECRET")),
    ] {
        let mut env = f.envelope();
        env[key] = val;
        invalid.push(env.to_string().into_bytes());
    }
    for input in invalid {
        assert_silent(&f.run(&["telemetry", "collect-session", "--hook"], &input));
        let out = f.run(&["telemetry", "collect-session", "--json"], &input);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!err.contains("PRIVATE_") && !err.contains(f.root.to_str().unwrap()));
    }
    for flags in [
        vec!["--hook", "--json"],
        vec!["--hook", "--PRIVATE_SECRET"],
        vec!["--hook", "--port"],
        vec!["--hook", "--port", "123"],
        vec!["--hook", "extra"],
        vec!["--hook=PRIVATE_SECRET"],
    ] {
        let mut args = vec!["telemetry", "collect-session"];
        args.extend(flags);
        assert_silent(&f.run(&args, b"{}"));
    }
    for flags in [
        vec!["--PRIVATE_SECRET"],
        vec!["extra"],
        vec!["--port", "123"],
    ] {
        let mut args = vec!["telemetry", "collect-session"];
        args.extend(flags);
        let out = f.run(&args, b"{}");
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("PRIVATE_"));
    }
    assert!(query_home(&f.home(), &f.root, "").unwrap()["events"]
        .as_array()
        .unwrap()
        .is_empty());
    let out = f.run(&["status", "--hook"], b"");
    assert!(!out.status.success());
    assert!(!out.stderr.is_empty());
    let env = f.envelope().to_string();
    let exact = format!("{env}{}", " ".repeat(65536 - env.len()));
    let out = f.run(
        &["telemetry", "collect-session", "--json"],
        exact.as_bytes(),
    );
    assert!(out.status.success());
    let human = f.run(&["telemetry", "collect-session"], env.as_bytes());
    assert!(human.status.success());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("input_tokens: null"));
}

#[test]
fn safe_missing_source_and_failed_storage_are_observations_not_validation_errors() {
    let f = Synthetic::new();
    std::fs::remove_file(&f.source).unwrap();
    let v = f.collect();
    assert_eq!(v["usage_status"], "unavailable");
    assert_eq!(v["usage_reason"], "source_unavailable");
    assert!(v["input_tokens"].is_null());
    f.rows(&[response("r", 0, 0, 0, 0)]);
    assert_counts(&f.collect(), [0; 4]);
    // A directory where the database file should be: storing fails, collecting does not.
    let file = db::path(&f.home());
    for x in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{x}", file.display()));
    }
    std::fs::create_dir(&file).unwrap();
    assert_silent(&f.run(
        &["telemetry", "collect-session", "--hook"],
        f.envelope().to_string().as_bytes(),
    ));
    assert_counts(&f.collect(), [0; 4]);
    assert!(file.is_dir());
}

#[test]
fn envelope_and_default_config_validation() {
    let f = Synthetic::new();
    for id in ["A_Z-9".to_owned(), "x".repeat(128)] {
        let mut env = f.envelope();
        env["session_id"] = json!(id);
        env["transcript_path"] = json!(f.source.with_file_name(format!("{id}.jsonl")));
        let out = f.run(
            &["telemetry", "collect-session", "--json"],
            env.to_string().as_bytes(),
        );
        assert!(out.status.success());
    }
    for id in ["".to_owned(), "é".to_owned(), "x".repeat(129)] {
        let mut env = f.envelope();
        env["session_id"] = json!(id);
        assert!(!f
            .run(
                &["telemetry", "collect-session", "--json"],
                env.to_string().as_bytes()
            )
            .status
            .success());
    }
    for path in [
        f.source.with_file_name("B.jsonl"),
        f.source.join("child"),
        f.source.parent().unwrap().join("subagents/A.jsonl"),
    ] {
        let mut env = f.envelope();
        env["transcript_path"] = json!(path);
        assert!(!f
            .run(
                &["telemetry", "collect-session", "--json"],
                env.to_string().as_bytes()
            )
            .status
            .success());
    }
    let default = f
        .root
        .join("synthetic-home/.claude/projects/another-custom/A.jsonl");
    std::fs::create_dir_all(default.parent().unwrap()).unwrap();
    std::fs::write(&default, format!("{}\n", response("r", 1, 2, 3, 4))).unwrap();
    let mut env = f.envelope();
    env["transcript_path"] = json!(default);
    let mut command = f.command(&["telemetry", "collect-session", "--json"]);
    command.env_remove("CLAUDE_CONFIG_DIR");
    let out = run_input(command, env.to_string().as_bytes());
    assert!(out.status.success());
    assert_counts(
        &serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        [1, 2, 3, 4],
    );
}

#[cfg(unix)]
#[test]
fn symlinks_nonregular_sources_and_unreadable_sources() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let f = Synthetic::new();
    let external = tmp();
    let sentinel = external.join("PRIVATE_PATH");
    std::fs::write(&sentinel, "PRIVATE_SECRET").unwrap();
    std::fs::remove_file(&f.source).unwrap();
    symlink(&sentinel, &f.source).unwrap();
    let out = f.run(
        &["telemetry", "collect-session", "--json"],
        f.envelope().to_string().as_bytes(),
    );
    assert!(!out.status.success());
    assert_silent(&f.run(
        &["telemetry", "collect-session", "--hook"],
        f.envelope().to_string().as_bytes(),
    ));
    assert!(nothing_stored(&f));
    assert_eq!(
        std::fs::read_to_string(&sentinel).unwrap(),
        "PRIVATE_SECRET"
    );
    std::fs::remove_file(&f.source).unwrap();
    std::fs::create_dir(&f.source).unwrap();
    assert!(!f
        .run(
            &["telemetry", "collect-session", "--json"],
            f.envelope().to_string().as_bytes()
        )
        .status
        .success());
    std::fs::remove_dir(&f.source).unwrap();
    f.rows(&[response("r", 1, 2, 3, 4)]);
    std::fs::set_permissions(&f.source, std::fs::Permissions::from_mode(0o0)).unwrap();
    let v = f.collect();
    std::fs::set_permissions(&f.source, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(v["usage_reason"], "source_unavailable");
    std::fs::remove_dir_all(external).unwrap();
}

#[cfg(unix)]
#[test]
fn opt_out_precedes_any_source_access_with_bounded_fifo_trap() {
    let f = Synthetic::new();
    std::fs::remove_file(&f.source).unwrap();
    // Opening a FIFO for reading blocks without a writer. Disabled collection must not touch it.
    assert!(Command::new("mkfifo")
        .arg(&f.source)
        .status()
        .unwrap()
        .success());
    for hook in [false, true] {
        let args = if hook {
            vec!["telemetry", "collect-session", "--hook"]
        } else {
            vec!["telemetry", "collect-session", "--json"]
        };
        let mut command = f.command(&args);
        command.env("DTECH_AIDLC_TELEMETRY", "off");
        let mut child = command.spawn().unwrap();
        // The disabled process exits before consuming stdin, so a closed pipe is expected.
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(f.envelope().to_string().as_bytes());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() > deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("disabled collector accessed FIFO");
            }
            std::thread::yield_now();
        }
        let out = child.wait_with_output().unwrap();
        if hook {
            assert_silent(&out);
        } else {
            assert!(out.status.success());
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                json!({"disabled":true})
            );
        }
    }
    assert!(nothing_stored(&f));
}

#[test]
fn synthetic_collection_limits_and_component_validation_reach_persisted_events() {
    let f = Synthetic::new();
    for bad in [
        Value::Null,
        json!(-1),
        json!(1.25),
        json!("3"),
        json!(true),
        serde_json::from_str("18446744073709551616").unwrap(),
    ] {
        let mut row = response("r", 1, 2, 3, 4);
        row["message"]["usage"]["output_tokens"] = bad;
        f.rows(&[row]);
        let v = f.collect();
        assert_eq!(v["usage_reason"], "invalid_usage");
        assert!(v["output_tokens"].is_null());
        assert_eq!(v["input_tokens"], 1);
        assert!(f.events().last().unwrap()["output_tokens"].is_null());
    }
    f.rows(&[response("r", 1, 2, 3, 4)]);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&f.source)
        .unwrap();
    file.write_all(&vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    file.write_all(b"\n").unwrap();
    drop(file);
    let v = f.collect();
    assert_eq!(v["usage_reason"], "collection_limit");
    assert!(v["input_tokens"].is_null());
    assert_eq!(f.events().last().unwrap()["outcome"], "error");
    // Hook stdout remains empty for the same incomplete observation.
    assert_silent(&f.run(
        &["telemetry", "collect-session", "--hook"],
        f.envelope().to_string().as_bytes(),
    ));
}

#[test]
fn malformed_and_partial_sources_remain_visible() {
    let f = Synthetic::new();
    let mut row = response("r", 1, 2, 3, 4);
    row["message"]["usage"]
        .as_object_mut()
        .unwrap()
        .remove("cache_read_input_tokens");
    f.rows(&[row]);
    let v = f.collect();
    assert_eq!(v["usage_status"], "partial");
    assert_eq!(v["usage_reason"], "missing_fields");
    assert_eq!(v["input_tokens"], 1);
    assert!(v["cache_read_input_tokens"].is_null());
    std::fs::OpenOptions::new()
        .append(true)
        .open(&f.source)
        .unwrap()
        .write_all(b"{truncated")
        .unwrap();
    let v = f.collect();
    assert_eq!(v["usage_reason"], "malformed_transcript");
    assert_eq!(v["outcome"], Value::Null);
    let events = f.events();
    assert_eq!(events.last().unwrap()["outcome"], "error");
    assert!(events.last().unwrap()["input_tokens"].is_null());
}

// ---- per-intent usage rows (steps 5 to 7) ----
fn user_row(text: &str) -> Value {
    json!({"type":"user","sessionId":"A","message":{"role":"user","content":text}})
}
fn slash_row(args: &str) -> Value {
    user_row(&format!(
        "<command-name>/dtech-aidlc-design</command-name>\n<command-args>{args}</command-args>"
    ))
}
/// The CLI's database; its home is this fixture's own, so every row is this root's.
fn db(f: &Synthetic) -> rusqlite::Connection {
    rusqlite::Connection::open(db::path(&f.home())).unwrap()
}
/// No event and no usage row of the root were stored.
#[allow(dead_code)]
fn nothing_stored(f: &Synthetic) -> bool {
    let empty = |v: Value, k: &str| v[k].as_array().is_some_and(|a| a.is_empty());
    empty(query_home(&f.home(), &f.root, "").unwrap(), "events")
        && empty(usage_home(&f.home(), &f.root, "").unwrap(), "usage")
}
/// Whether `text` is anywhere in the bytes of the CLI's database files.
fn db_holds(f: &Synthetic, text: &str) -> bool {
    ["", "-wal", "-shm"].iter().any(|x| {
        std::fs::read(format!("{}{x}", db::path(&f.home()).display()))
            .is_ok_and(|b| String::from_utf8_lossy(&b).contains(text))
    })
}
fn make_intents(f: &Synthetic, names: &[&str]) {
    for n in names {
        std::fs::create_dir_all(f.root.join(".dtech-aidlc/intents").join(n)).unwrap();
    }
}
fn subagent(f: &Synthetic, name: &str, prompt: &str, usage: [u64; 4]) {
    let dir = f.source.parent().unwrap().join("A/subagents");
    std::fs::create_dir_all(&dir).unwrap();
    let mut r = response("s", usage[0], usage[1], usage[2], usage[3]);
    r["isSidechain"] = json!(true);
    let mut p = user_row(prompt);
    p["isSidechain"] = json!(true);
    std::fs::write(dir.join(name), format!("{p}\n{r}\n")).unwrap();
}
fn usage_rows(f: &Synthetic) -> Vec<(String, String, i64, String, Option<i64>)> {
    db(f).prepare("SELECT session_id, source, turn, owner, input_tokens FROM usage_turns ORDER BY source, turn").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap().map(Result::unwrap).collect()
}

fn at(mut row: Value, ts: &str) -> Value {
    row["timestamp"] = json!(ts);
    row
}
/// Every column of every row, as SQL literals (`NULL` stays distinct from text).
fn usage_dump(f: &Synthetic) -> Vec<Vec<String>> {
    let cols = [
        "session_id",
        "source",
        "turn",
        "owner",
        "ts",
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "status",
        "reason",
    ];
    let sql = format!(
        "SELECT {} FROM usage_turns ORDER BY session_id, source, turn",
        cols.iter()
            .map(|c| format!("quote({c})"))
            .collect::<Vec<_>>()
            .join(",")
    );
    db(f)
        .prepare(&sql)
        .unwrap()
        .query_map([], |r| {
            (0..cols.len()).map(|i| r.get::<_, String>(i)).collect()
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}
fn main_ts(f: &Synthetic) -> Vec<Option<String>> {
    db(f)
        .prepare("SELECT ts FROM usage_turns WHERE session_id='A' AND source='main' ORDER BY turn")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}
#[test]
fn owner_rows_sum_to_session_total() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha", "beta"]);
    f.rows(&[
        slash_row("alpha"),
        response("r1", 100, 20, 300, 40),
        user_row("more"),
        response("r2", 50, 10, 200, 0),
        slash_row("beta"),
        response("r3", 7, 1, 2, 3),
    ]);
    let snap = f.collect();
    let c = db(&f);
    for (i, k) in [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .enumerate()
    {
        let sum: i64 = c
            .query_row(
                &format!("SELECT SUM({k}) FROM usage_turns WHERE session_id='A' AND source='main'"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        let event: i64 = c.query_row(&format!("SELECT json_extract(json,'$.{k}') FROM events WHERE session_id='A' ORDER BY id DESC LIMIT 1"), [], |r| r.get(0)).unwrap();
        assert_eq!(sum, event, "{k} row sum vs event");
        assert_eq!(Value::from(sum), snap[*k], "{i}");
    }
    let owners: Vec<String> = usage_rows(&f).into_iter().map(|r| r.3).collect();
    assert_eq!(owners, ["alpha", "alpha", "beta"]);
}

#[test]
fn snapshots_replace_and_reruns_are_idempotent() {
    const T0: &str = "2020-01-01T00:00:00.000Z";
    let f = Synthetic::new();
    make_intents(&f, &["alpha"]);
    let mut seen = vec![];
    for total in [100u64, 150, 180] {
        f.rows(&[
            at(slash_row("alpha"), T0),
            at(response("r1", total, 1, 1, 1), "2020-01-01T00:00:01.000Z"),
        ]);
        f.collect();
        let sum: i64 = db(&f)
            .query_row(
                "SELECT SUM(input_tokens) FROM usage_turns WHERE session_id='A' AND source='main'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        seen.push(sum);
    }
    assert_eq!(seen, [100, 150, 180]);
    let before = usage_dump(&f);
    assert!(!before.is_empty());
    assert!(
        before.iter().all(|r| r[4] == format!("'{T0}'")),
        "ts is the transcript time: {before:?}"
    );
    f.collect();
    assert_eq!(
        usage_dump(&f),
        before,
        "a rerun changes no column, ts included"
    );
    // events still keep every snapshot
    assert_eq!(f.events().len(), 4);
}

#[test]
fn turn_ts_comes_from_the_transcript() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha"]);
    let rows = |extra: Option<Value>| {
        let mut v = vec![
            // turn 0: no user time; the later row is listed first, the earlier row wins
            slash_row("alpha"),
            at(response("r1", 1, 1, 1, 1), "2020-01-01T00:00:09.000Z"),
            at(response("r2", 1, 1, 1, 1), "2020-01-01T00:00:07.000Z"),
            // turn 1: the user row time is the smallest
            at(user_row("more"), "2020-01-01T00:00:20.000Z"),
            at(response("r3", 1, 1, 1, 1), "2020-01-01T00:00:21.000Z"),
        ];
        v.extend(extra); // grows turn 1
        v.extend([
            // turn 2: no timestamp at all
            user_row("no time"),
            response("r4", 1, 1, 1, 1),
            // turn 3: bad values, one with an injection and private text
            at(user_row("bad"), "x'; PRIVATE_"),
            at(response("r5", 1, 1, 1, 1), "x'; DROP"),
        ]);
        v
    };
    f.rows(&rows(None));
    f.collect();
    let ts = main_ts(&f);
    assert_eq!(
        ts,
        [
            Some("2020-01-01T00:00:07.000Z"),
            Some("2020-01-01T00:00:20.000Z"),
            None,
            None
        ]
        .map(|x| x.map(str::to_owned)),
        "{ts:?}"
    );
    // turn 1 grows between snapshots: its ts stays
    f.rows(&rows(Some(at(
        response("r6", 5, 5, 5, 5),
        "2020-01-01T00:00:55.000Z",
    ))));
    f.collect();
    assert_eq!(main_ts(&f), ts, "a grown turn keeps its ts");
    // a subagent row gets the smallest time of its file
    let dir = f.source.parent().unwrap().join("A/subagents");
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = response("s", 1, 1, 1, 1);
    s["isSidechain"] = json!(true);
    let mut p = user_row("alpha");
    p["isSidechain"] = json!(true);
    std::fs::write(
        dir.join("agent-t.jsonl"),
        format!(
            "{}\n{}\n",
            at(p, "2020-01-01T00:00:40.000Z"),
            at(s, "2020-01-01T00:00:30.000Z")
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("agent-u.jsonl"),
        format!("{}\n", response("s", 1, 1, 1, 1)),
    )
    .unwrap();
    f.collect();
    let sub: Vec<(String, Option<String>)> = db(&f)
        .prepare("SELECT source, ts FROM usage_turns WHERE source LIKE 'agent-%' ORDER BY source")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        sub,
        [
            (
                "agent-t".to_owned(),
                Some("2020-01-01T00:00:30.000Z".to_owned())
            ),
            ("agent-u".to_owned(), None)
        ]
    );
    // an unreadable (missing) transcript stores NULL
    f.collect_as("B");
    let missing: Vec<Option<String>> = db(&f)
        .prepare("SELECT ts FROM usage_turns WHERE session_id='B'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(missing, [None]);
    // the overflow row stores NULL
    for i in 0..256 {
        subagent(&f, &format!("agent-n{i:03}.jsonl"), "no id", [1, 1, 1, 1]);
    }
    f.collect();
    let overflow: Vec<Option<String>> = db(&f)
        .prepare("SELECT ts FROM usage_turns WHERE source='subagents-overflow'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(overflow, [None]);
    // every stored time is a fixture time or NULL: nothing comes from the run clock
    let all: Vec<Option<String>> = db(&f)
        .prepare("SELECT ts FROM usage_turns")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        all.iter()
            .flatten()
            .all(|t| t.starts_with("2020-01-01T00:00:")),
        "{all:?}"
    );
    assert!(!db_holds(&f, "PRIVATE_"));
}

#[test]
fn usage_session_order_survives_a_rerun() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha"]);
    let rows = |day: &str| {
        [
            at(slash_row("alpha"), &format!("2020-01-{day}T00:00:00.000Z")),
            at(
                response("r1", 10, 1, 1, 1),
                &format!("2020-01-{day}T00:00:01.000Z"),
            ),
        ]
    };
    f.rows(&rows("01"));
    f.rows_as("B", &rows("02"));
    f.collect();
    f.collect_as("B");
    let order = |f: &Synthetic| -> Vec<String> {
        let out = f.run(&["usage", "alpha", "--json"], b"");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["session"].as_str().unwrap().to_owned())
            .collect()
    };
    let before = order(&f);
    assert_eq!(before, ["A", "B"]);
    f.collect();
    assert_eq!(
        order(&f),
        before,
        "a rerun on the first session keeps the order"
    );
}

#[test]
fn private_text_never_reaches_the_database() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha"]);
    f.rows(&[
        user_row("PRIVATE_CONTENT alpha"),
        slash_row("alpha PRIVATE_CONTENT"),
        response("r1", 1, 1, 1, 1),
    ]);
    f.collect();
    assert!(!db_holds(&f, "PRIVATE_"));
}

#[test]
fn subagent_files_are_counted_by_prompt_id() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha", "beta"]);
    f.rows(&[slash_row("alpha"), response("r1", 1000, 1, 1, 1)]);
    subagent(&f, "agent-x1.jsonl", "please do alpha work", [10, 2, 30, 4]);
    subagent(&f, "agent-x2.jsonl", "no intent named", [5, 1, 0, 0]);
    subagent(&f, "agent-x3.jsonl", "alpha and beta", [7, 7, 7, 7]);
    let snap = f.collect();
    assert_eq!(snap["input_tokens"], 1000, "main total has no double count");
    let rows = usage_rows(&f);
    let sub: Vec<_> = rows
        .iter()
        .filter(|r| r.1 != "main")
        .map(|r| (r.1.as_str(), r.3.as_str(), r.4))
        .collect();
    assert_eq!(
        sub,
        [
            ("agent-x1", "alpha", Some(10)),
            ("agent-x2", "(unattributed)", Some(5)),
            ("agent-x3", "(shared)", Some(7))
        ]
    );
    f.collect();
    assert_eq!(usage_rows(&f), rows, "a second run gives the same rows");
}

#[test]
fn subagent_guards_and_cap() {
    let f = Synthetic::new();
    make_intents(&f, &["alpha"]);
    f.rows(&[response("r1", 1, 1, 1, 1)]);
    subagent(&f, "agent-ok.jsonl", "alpha", [1, 1, 1, 1]);
    subagent(&f, "child.jsonl", "alpha", [99, 99, 99, 99]);
    #[cfg(unix)]
    {
        let dir = f.source.parent().unwrap().join("A/subagents");
        let outside = f.root.join("outside.jsonl");
        std::fs::write(&outside, format!("{}\n", response("s", 99, 99, 99, 99))).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("agent-link.jsonl")).unwrap();
    }
    f.collect();
    let sources: Vec<String> = usage_rows(&f).into_iter().map(|r| r.1).collect();
    assert_eq!(sources, ["agent-ok", "main"]);
    for i in 0..256 {
        subagent(&f, &format!("agent-n{i:03}.jsonl"), "no id", [1, 1, 1, 1]);
    }
    f.collect();
    let rows = db(&f).prepare("SELECT input_tokens, status, reason FROM usage_turns WHERE source='subagents-overflow'").unwrap()
        .query_map([], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).unwrap().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(
        rows,
        [(
            None,
            "unavailable".to_owned(),
            "collection_limit".to_owned()
        )]
    );
}

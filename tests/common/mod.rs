#![allow(dead_code)]
//! Shared test helpers: a fresh project folder and complete artifacts.

use dtech_aidlc_core::{home, intent, stages, telemetry};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A new empty folder under the OS temp dir (canonical, so paths compare cleanly).
pub fn tmp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "dtech-aidlc-test-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
}

/// Write a complete artifact (every required section has content) for `stage`.
pub fn write_artifact(root: &Path, id: &str, stage: &str) {
    let s = stages::get(stage).unwrap();
    let mut text = format!("# {stage}\n");
    for h in s.headings() {
        text += &format!("\n## {h}\nContent for {h}.\n");
    }
    // Hub intents (and any state with `repos`) need an Affected repos table at Design.
    let hub = dtech_aidlc_core::config::hub_mode(root).unwrap_or(false);
    if stage == "design" && (hub || state(root, id).get("repos").is_some()) {
        text += "\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n";
        for r in dtech_aidlc_core::repos::load_hub(root).unwrap() {
            text += &format!("| {} | test | 1 |\n", r.name);
        }
    }
    std::fs::write(intent::intent_dir(root, id).join(s.artifact), text).unwrap();
}

/// The one repo hub fixtures need for a Design report (P2c R7): `app` → `acme/app`. `repos::add_hub` requires a description.
pub fn add_fixture_repo(root: &Path) {
    dtech_aidlc_core::repos::add_hub(
        root,
        &serde_json::json!({"name": "app", "github": "acme/app", "description": "App"}),
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
}

pub fn state(root: &Path, id: &str) -> Value {
    let p = intent::intent_dir(root, id).join("state.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Write, report and approve one stage through the library.
pub fn pass_stage(root: &Path, id: &str, stage: &str) {
    write_artifact(root, id, stage);
    intent::report(root, "cli", Some(id), stage).unwrap();
    // A deploy without a remote is approved with a note.
    let note = (stage == "deploy").then_some("no remote");
    intent::approve(root, id, stage, note).unwrap();
}

pub fn read(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The `DTECH_AIDLC_HOME` for spawns on `root`: a sibling temp dir, never the real home.
pub fn test_home(root: &Path) -> PathBuf {
    let name = root.file_name().unwrap().to_string_lossy();
    root.parent().unwrap().join(format!("{name}.home"))
}

/// Run the MCP server on `root` with the given JSON-RPC lines; returns one reply per request.
pub fn mcp(root: &Path, lines: &[Value]) -> Vec<Value> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc-mcp"))
        .args(["--project", root.to_str().unwrap()])
        .env("DTECH_AIDLC_HOME", test_home(root))
        .env(
            "DTECH_AIDLC_FAKE_KEYCHAIN",
            test_home(root).join("keychain"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = String::new();
    for l in lines {
        input += &format!("{l}\n");
    }
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

pub fn init() -> Value {
    serde_json::json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})
}

pub fn call(id: u64, tool: &str, args: Value) -> Value {
    serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}})
}

/// Run the CLI in `root`; returns (exit ok, stdout, stderr).
pub fn cli(root: &Path, args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(args)
        .current_dir(root)
        .env("DTECH_AIDLC_HOME", test_home(root))
        .env(
            "DTECH_AIDLC_FAKE_KEYCHAIN",
            test_home(root).join("keychain"),
        )
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// `root` as the single registered root `r`.
pub fn one(root: &Path) -> Vec<home::Root> {
    vec![home::Root {
        name: "r".into(),
        path: root.to_path_buf(),
        hub: false,
    }]
}

/// Asserts every row is tagged `repo: "r"` and nothing is skipped, then strips both, so the
/// single-root assertions stay as they were.
fn strip(v: Result<Value, (u16, &'static str)>, key: &str) -> Result<Value, (u16, &'static str)> {
    let mut v = v?;
    assert_eq!(v["skipped"], serde_json::json!([]));
    v.as_object_mut().unwrap().remove("skipped");
    for row in v[key].as_array_mut().unwrap() {
        assert_eq!(
            row.as_object_mut().unwrap().remove("repo"),
            Some(Value::from("r"))
        );
    }
    Ok(v)
}

/// `telemetry::query` for `root` alone, on `home`'s database (the home the data was written to).
pub fn query_home(home: &Path, root: &Path, q: &str) -> Result<Value, (u16, &'static str)> {
    let c = dtech_aidlc_core::db::open(home).unwrap();
    strip(telemetry::query_with(&c, &one(root), q), "events")
}

/// `telemetry::usage` for `root` alone, on `home`'s database.
pub fn usage_home(home: &Path, root: &Path, q: &str) -> Result<Value, (u16, &'static str)> {
    let c = dtech_aidlc_core::db::open(home).unwrap();
    strip(telemetry::usage_with(&c, &one(root), q), "usage")
}

/// Column 0 of every row of `sql` on `<home>/dtech-aidlc.db`, parsed as JSON. Reads a spawned
/// child's database, which the in-process API (on `target/test-home`) never sees.
pub fn db_json(home: &Path, sql: &str, args: &[&str]) -> Vec<Value> {
    let c = rusqlite::Connection::open(home.join("dtech-aidlc.db")).unwrap();
    let mut st = c.prepare(sql).unwrap();
    let rows = st
        .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))
        .unwrap();
    rows.map(|t| serde_json::from_str(&t.unwrap()).unwrap())
        .collect()
}

/// The audit lines of `scope` (`machine` or a hub's `db::key`) and `log` in `home`'s
/// database, oldest first.
pub fn audit_lines(home: &Path, scope: &str, log: &str) -> Vec<Value> {
    db_json(
        home,
        "SELECT json FROM audit WHERE scope = ?1 AND log = ?2 ORDER BY id",
        &[scope, log],
    )
}

/// A complete 2x2 PNG as far as the hub reads it, with `extra` made-up bytes.
pub fn png(extra: usize) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let header = vec![0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0];
    for (kind, data) in [
        (b"IHDR", header),
        (b"IDAT", vec![7; extra]),
        (b"IEND", vec![]),
    ] {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(&data);
        out.extend([0; 4]);
    }
    out
}

/// A task of `hub` with one image in its description, in this process's home.
pub fn task_with_image(hub: &Path, title: &str) -> String {
    use dtech_aidlc_core::{images, task};
    let image = images::store_draft(hub, "a.png", &png(9), 1).unwrap();
    let text = format!("![a.png](hub-image:{})", image.id);
    let t = task::new(hub, title, &text, task::TaskType::Feature, vec![]).unwrap();
    t["id"].as_str().unwrap().to_owned()
}

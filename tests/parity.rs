#![cfg(unix)]
//! P3b R9/R10: the CLI does every board write through the same core function. Each spawn gets
//! its own temp home and hub, the fake keychain and the fake gh; never a real account.
mod common;

use dtech_aidlc_core::{hub, intent, parity, runner};
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PAT: &str = "github_pat_TEST_SECRET_9877";

/// A temp dir with `home/`, a registered hub `hub/` and the fake gh at `gh`.
struct Fx {
    dir: PathBuf,
    home: PathBuf,
    hub: PathBuf,
}

fn fixture() -> Fx {
    let dir = common::tmp();
    let home = dir.join("home");
    hub::init(&home, &dir.join("hub"), Some("Hub")).unwrap();
    let gh = dir.join("gh");
    std::fs::write(
        &gh,
        include_str!("fixtures/fake-gh.sh").replace("__DIR__", &dir.display().to_string()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    Fx {
        hub: dir.join("hub").canonicalize().unwrap(),
        dir,
        home,
    }
}

fn command(fx: &Fx, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.args(args)
        .current_dir(&fx.dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", fx.dir.join("userhome"))
        .env("DTECH_AIDLC_HOME", &fx.home)
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", fx.dir.join("keychain"))
        .env("DTECH_AIDLC_GH", fx.dir.join("gh"))
        .env("DTECH_AIDLC_CLAUDE", "/usr/bin/false");
    c
}

/// `(exit code, stdout, stderr)`, with `stdin` written and closed.
fn cli_in(fx: &Fx, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = command(fx, args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let written = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    // A program that refuses its arguments may have ended before this, without reading.
    if let Err(e) = written {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn cli(fx: &Fx, args: &[&str]) -> (i32, String, String) {
    cli_in(fx, args, "")
}

fn json_of(out: &str) -> Value {
    serde_json::from_str(out).unwrap_or_else(|e| panic!("{e}: {out}"))
}

fn config(fx: &Fx) -> Value {
    serde_json::from_str(&std::fs::read_to_string(fx.hub.join(".dtech-aidlc/config.json")).unwrap())
        .unwrap()
}

/// The hub's `log` audit lines in the CLI's database, as text, oldest first.
fn hub_audit(fx: &Fx, log: &str) -> String {
    let key = dtech_aidlc_core::db::key(&fx.hub);
    common::audit_lines(&fx.home, &key, log)
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}

fn audit_vias(fx: &Fx) -> Vec<String> {
    hub_audit(fx, "settings")
        .lines()
        .map(|l| json_of(l)["via"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn settings_general_sets_name() {
    let fx = fixture();
    let (code, out, err) = cli(&fx, &["settings", "general", "--name", "Pay", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out), json!({"name": "Pay", "description": ""}));
    assert_eq!(config(&fx)["name"], "Pay");
    assert_eq!(audit_vias(&fx), ["cli"]);
    assert_eq!(cli(&fx, &["settings", "general", "--json"]).1, out);
    assert_eq!(cli(&fx, &["settings", "general", "--gates", "x=y"]).0, 2);
    assert_eq!(
        cli(&fx, &["settings", "general", "--name", "", "--json"]).0,
        1
    );
}

#[test]
fn settings_workflow_merges_partial() {
    let fx = fixture();
    let before = config(&fx);
    let (code, out, err) = cli(
        &fx,
        &["settings", "workflow", "--max-parallel", "2", "--json"],
    );
    assert_eq!(code, 0, "{err}");
    let w = json_of(&out);
    assert_eq!(
        (&w["max_parallel"], &w["gates"], &w["stage_timeout"]),
        (&json!(2), &before["gates"], &before["stage_timeout"])
    );
    let (code, out, _) = cli(
        &fx,
        &[
            "settings",
            "workflow",
            "--gates",
            "deploy=delegated",
            "--json",
        ],
    );
    assert_eq!(
        (
            code,
            &json_of(&out)["gates"]["deploy"],
            &json_of(&out)["max_parallel"]
        ),
        (0, &json!("delegated"), &json!(2))
    );
    assert_eq!(config(&fx)["gates"]["deploy"], "delegated");
    assert_eq!(
        cli(&fx, &["settings", "workflow", "--max-parallel", "x"]).0,
        2
    );
    assert_eq!(
        cli(&fx, &["settings", "workflow", "--stage-timeout", "30"]).0,
        1
    );
}

#[test]
fn repos_add_edit_delete() {
    let fx = fixture();
    let repos = || -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(fx.hub.join(".dtech-aidlc/repos.json")).unwrap(),
        )
        .unwrap()
    };
    let (code, _, err) = cli(
        &fx,
        &[
            "repos",
            "add",
            "a",
            "--github",
            "acme/a",
            "--description",
            "A",
            "--default-branch",
            "main",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        repos()["repos"][0],
        json!({"name": "a", "github": "acme/a", "description": "A", "default_branch": "main"})
    );
    let (code, out, err) = cli(
        &fx,
        &["repos", "edit", "a", "--description", "A2", "--json"],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (
            &json_of(&out)[0]["description"],
            &json_of(&out)[0]["github"]
        ),
        (&json!("A2"), &json!("acme/a"))
    );
    assert_eq!(repos()["repos"][0]["description"], "A2");
    assert_eq!(
        cli(&fx, &["repos", "add", "b", "--description", "B"]).0,
        2,
        "no --github"
    );
    assert_eq!(
        cli(&fx, &["repos", "add", "b", "--github", "acme/b"]).0,
        2,
        "no --description"
    );
    assert_eq!(
        cli(
            &fx,
            &[
                "repos",
                "add",
                "a",
                "--github",
                "acme/x",
                "--description",
                "X"
            ]
        )
        .0,
        1,
        "duplicate name"
    );
    assert_eq!(cli(&fx, &["repos", "delete", "a"]).0, 0);
    assert_eq!(repos()["repos"], json!([]));
    assert_eq!(cli(&fx, &["repos", "delete", "a"]).0, 1);
    assert_eq!(audit_vias(&fx), ["cli", "cli", "cli"]);
}

#[test]
fn repos_check_push() {
    let fx = fixture();
    assert_eq!(
        cli(
            &fx,
            &[
                "repos",
                "add",
                "a",
                "--github",
                "acme/a",
                "--description",
                "A"
            ]
        )
        .0,
        0
    );
    let (code, out, err) = cli(&fx, &["repos", "check", "a", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (
            &json_of(&out)[0]["access"],
            &json_of(&out)[0]["default_branch"]
        ),
        (&json!("push"), &json!("main"))
    );
    assert!(std::fs::read_to_string(fx.dir.join("gh.log"))
        .unwrap()
        .contains("repo view acme/a"));
    let (code, _, err) = cli(&fx, &["repos", "check", "nope"]);
    assert_eq!(code, 1, "{err}");
}

#[test]
fn ai_profile_set_and_delete() {
    let fx = fixture();
    let corp = r#"{"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer", "models": {"sonnet": "gw-sonnet"}}"#;
    let (code, _, err) = cli_in(&fx, &["ai", "profile", "set", "corp"], corp);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        config(&fx)["ai"]["profiles"]["corp"]["base_url"],
        "https://gw.example"
    );
    assert_eq!(cli_in(&fx, &["ai", "profile", "set", "bad"], "[1]").0, 1);
    assert_eq!(cli(&fx, &["ai", "profile", "delete", "corp"]).0, 0);
    assert!(config(&fx)["ai"]["profiles"].get("corp").is_none());
    assert_eq!(cli(&fx, &["ai", "profile", "delete", "corp"]).0, 1);
    assert_eq!(cli(&fx, &["ai", "profile"]).0, 2);
    let (code, out, _) = cli(&fx, &["ai", "status", "--json"]);
    assert_eq!(
        (code, json_of(&out)["warn_machine_unverified"].clone()),
        (0, json!(true))
    );
}

#[test]
fn ai_profile_sets_and_tests_the_new_keys() {
    let fx = fixture();
    let set = |p: &str| cli_in(&fx, &["ai", "profile", "set", "p"], p);
    assert_eq!(set(r#"{"kind": "machine"}"#).0, 0);
    let claude = fx.dir.join("claude");
    let answers = "#!/bin/sh\ncat > /dev/null\necho '{\"type\":\"result\",\"is_error\":false,\"result\":\"OK\"}'\n";
    std::fs::write(&claude, answers).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let test = |given: &str| {
        let args = ["ai", "test", "p", "--try", given, "--json"];
        let out = command(&fx, &args)
            .env("DTECH_AIDLC_CLAUDE", &claude)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = test("reasoning=max");
    assert_eq!(code, 0, "{err}");
    let results = json_of(&out)["results"].clone();
    assert_eq!(results[0]["tried"]["value"], "accepted", "{results}");
    assert_eq!(results[0]["picture"]["value"], "no", "{results}");
    assert!(test("max_output_tokens=1").2.contains("1,000 to 128,000"));
    assert_eq!(test("speed=9").0, 1);
    assert_eq!(test("reasoning").0, 1);
    let (code, _, err) =
        set(r#"{"kind": "machine", "reasoning": "max", "max_output_tokens": 64000}"#);
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = cli(&fx, &["ai", "status", "--json"]);
    let status = json_of(&out);
    let row = status["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "p");
    assert_eq!(
        row.unwrap()["options"],
        json!({"reasoning": "max", "max_output_tokens": 64000})
    );
}

/// AC23: a save that does not name a mark keeps it.
#[test]
fn cli_save_keeps_image_marks() {
    let fx = fixture();
    let set = |p: &str| cli_in(&fx, &["ai", "profile", "set", "p"], p);
    let marks = || config(&fx)["ai"]["profiles"]["p"]["image_marks"].clone();
    let (code, _, err) = set(r#"{"kind": "machine", "image_marks": {"m": "no"}}"#);
    assert_eq!(code, 0, "{err}");
    let stored = marks();
    assert_eq!(stored["m"]["value"], "no");
    assert_eq!(set(r#"{"kind": "machine", "reasoning": "max"}"#).0, 0);
    assert_eq!(marks(), stored);
    assert!(hub_audit(&fx, "settings").contains("p.image_marks.m"));
    let (code, _, err) = set(r#"{"kind": "machine", "temperature": 1}"#);
    assert_eq!(code, 1);
    assert!(err.contains("not known to work with"), "{err}");
}

#[test]
fn github_switch_changes_active() {
    let fx = fixture();
    let (code, _, err) = cli(&fx, &["github", "switch", "bob"]);
    assert_eq!(code, 0, "{err}");
    assert!(std::fs::read_to_string(fx.dir.join("gh.log"))
        .unwrap()
        .lines()
        .any(|l| l.starts_with("auth switch --hostname github.com --user bob")));
    let audit = hub_audit(&fx, "settings");
    assert!(
        audit.contains(r#""key":"account""#) && audit.contains(r#""via":"cli""#),
        "{audit}"
    );
    assert_eq!(cli(&fx, &["github", "switch"]).0, 2);
    assert_eq!(cli(&fx, &["github", "switch", "a_b"]).0, 1);
}

#[test]
fn github_test_stdin_token() {
    let fx = fixture();
    std::fs::write(fx.dir.join("gh.token"), PAT).unwrap();
    let (code, out, err) = cli_in(
        &fx,
        &["github", "test", "--stdin", "--json"],
        &format!("{PAT}\n"),
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out)["login"], "botuser");
    assert!(
        config(&fx).get("github").is_none(),
        "a pasted token stored its check"
    );
    assert_eq!(cli(&fx, &["github", "test"]).0, 1, "no saved token");
    assert!(!out.contains(PAT) && !err.contains(PAT));
}

#[test]
fn extensions_list_show_save() {
    let fx = fixture();
    let file = fx.hub.join(".dtech-aidlc/agents/dtech-aidlc-designer.md");
    let (code, _, err) = cli_in(
        &fx,
        &[
            "extensions",
            "save",
            "agent",
            "dtech-aidlc-designer",
            "--revision",
            "none",
            "--dry-run",
            "--json",
        ],
        "Agent note.\n",
    );
    assert_eq!(code, 0, "{err}");
    assert!(!file.exists(), "--dry-run wrote");
    let (code, out, err) = cli_in(
        &fx,
        &[
            "extensions",
            "save",
            "agent",
            "dtech-aidlc-designer",
            "--revision",
            "none",
            "--json",
        ],
        "Agent note.\n",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Agent note.\n");
    let rev = json_of(&out)["revision"].as_str().unwrap().to_owned();
    assert_eq!(
        cli_in(
            &fx,
            &[
                "extensions",
                "save",
                "agent",
                "dtech-aidlc-designer",
                "--revision",
                "none"
            ],
            "x\n"
        )
        .0,
        1,
        "stale revision"
    );
    assert_eq!(
        cli_in(
            &fx,
            &["extensions", "save", "agent", "dtech-aidlc-designer"],
            "x\n"
        )
        .0,
        2,
        "no --revision"
    );
    assert_eq!(cli(&fx, &["extensions", "list", "--json"]).0, 0);
    let (code, out, _) = cli(
        &fx,
        &[
            "extensions",
            "show",
            "agent",
            "dtech-aidlc-designer",
            "--json",
        ],
    );
    assert_eq!(code, 0);
    assert!(out.contains(&rev), "{out}");
    let ext = hub_audit(&fx, "extensions");
    assert_eq!(ext.lines().count(), 1);
    assert!(ext.contains(r#""via":"cli""#));
    let big = "x".repeat(dtech_aidlc_core::extension::CONTENT_MAX + 1);
    assert_eq!(
        cli_in(
            &fx,
            &[
                "extensions",
                "save",
                "agent",
                "dtech-aidlc-designer",
                "--revision",
                &rev
            ],
            &big
        )
        .0,
        2
    );
}

#[test]
fn intent_retry_and_run() {
    let fx = fixture();
    let id = intent::start(&fx.hub, "cli", "Run me", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The CLI keeps runner state in its own home's database; read and change it there.
    let key = dtech_aidlc_core::db::key(&fx.hub);
    let load = || {
        let rows = common::db_json(
            &fx.home,
            "SELECT json FROM runner WHERE hub = ?1 AND intent = ?2",
            &[&key, &id],
        );
        runner::Run::from_json(&rows[0]).unwrap()
    };
    let (code, out, err) = cli(&fx, &["intent", "run", &id, "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out)["runner"]["state"], "queued");
    assert_eq!(load().state, "queued");
    assert_eq!(cli(&fx, &["intent", "retry", &id]).0, 1, "not blocked");
    rusqlite::Connection::open(dtech_aidlc_core::db::path(&fx.home))
        .unwrap()
        .execute(
            "UPDATE runner SET json = json_set(json, '$.state', 'blocked')
             WHERE hub = ?1 AND intent = ?2",
            [&key, &id],
        )
        .unwrap();
    assert_eq!(cli(&fx, &["intent", "retry", &id]).0, 0);
    let r = load();
    assert_eq!((r.state.as_str(), r.retries), ("queued", 1));
    assert_eq!(cli(&fx, &["intent", "run", "nope-1"]).0, 1);
}

#[test]
fn session_shows_the_reason_without_a_hub_session() {
    let fx = fixture();
    let id = intent::start(&fx.hub, "cli", "Look", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, out) = cli_at(&fx, &fx.hub, &["session", &id, "--json"]);
    assert_eq!(code, 0, "{out}");
    let v = json_of(&out);
    assert!(v["session"].is_null() && v["reason"].is_string(), "{v}");
    assert_eq!(cli_at(&fx, &fx.hub, &["session", "nope-1"]).0, 1);
}

#[test]
fn session_compact_requests_once_and_says_why_not() {
    let fx = fixture();
    let id = intent::start(&fx.hub, "cli", "Compact me", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let compact = || {
        let o = command(&fx, &["session", &id, "--compact", "--json"])
            .current_dir(&fx.hub)
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (o.status.code().unwrap(), text(&o.stdout), text(&o.stderr))
    };
    let (code, _, err) = compact();
    assert!(code == 1 && err.contains("No hub session"), "{err}");

    // The CLI reads its own home's database: a running session with a full context.
    assert_eq!(cli(&fx, &["intent", "run", &id]).0, 0);
    let key = dtech_aidlc_core::db::key(&fx.hub);
    let db = rusqlite::Connection::open(dtech_aidlc_core::db::path(&fx.home)).unwrap();
    db.execute(
        "UPDATE runner SET json = json_set(json, '$.state', 'running')
         WHERE hub = ?1 AND intent = ?2",
        [&key, &id],
    )
    .unwrap();
    let main = json!({"id": "main", "tokens": 90_000, "window": 1_000_000});
    let row = json!({"view": {"state": "running", "started_at": 1, "agents": [main]}});
    db.execute(
        "INSERT INTO session_live(hub, intent, json) VALUES(?1, ?2, ?3)",
        [&key, &id, &row.to_string()],
    )
    .unwrap();

    let (code, out, err) = compact();
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out)["request"]["state"], "requested", "{out}");
    let (code, _, err) = compact();
    assert!(code == 1 && err.contains("already requested"), "{err}");
}

#[test]
fn intent_answer_queues_and_wip_needs_repos() {
    let fx = fixture();
    let id = intent::start(&fx.hub, "cli", "Ask me", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let key = dtech_aidlc_core::db::key(&fx.hub);
    assert_eq!(cli(&fx, &["intent", "run", &id]).0, 0);
    dtech_aidlc_core::ask::ask(
        &fx.hub,
        "cli",
        &id,
        &json!({"questions": [{"id": "env", "text": "Install cc?", "options": ["Yes", "No"]}]}),
    )
    .unwrap();
    rusqlite::Connection::open(dtech_aidlc_core::db::path(&fx.home))
        .unwrap()
        .execute(
            "UPDATE runner SET json = json_set(json, '$.state', 'needs_input')
             WHERE hub = ?1 AND intent = ?2",
            [&key, &id],
        )
        .unwrap();
    let (code, _, err) = cli_in(&fx, &["intent", "answer", &id], r#"{"answers": {}}"#);
    assert_eq!(code, 1, "every question needs an answer: {err}");
    let body = r#"{"answers": {"env": {"choices": ["Yes"]}}, "note": "CI has it"}"#;
    let (code, out, err) = cli_in(&fx, &["intent", "answer", &id, "--json"], body);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out)["runner"]["state"], "queued");
    let answers =
        std::fs::read_to_string(fx.hub.join(format!(".dtech-aidlc/intents/{id}/answers.md")))
            .unwrap();
    assert!(
        answers.contains("**A:** Yes") && answers.contains("CI has it"),
        "{answers}"
    );
    // Commit, PR and ship need the repos Design freezes.
    for verb in ["commit", "pr"] {
        let (code, _, err) = cli(&fx, &["intent", verb, &id]);
        assert_eq!(code, 1, "{verb}");
        assert!(err.contains("approve Design first"), "{verb}: {err}");
    }
    assert_eq!(
        cli(&fx, &["intent", "ship", &id]).0,
        2,
        "ship needs --reason"
    );
}

#[test]
fn intent_model_sets_and_clears() {
    let fx = fixture();
    let id = intent::start(&fx.hub, "cli", "Model me", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let model = || intent::state(&fx.hub, &id).unwrap()["model"].clone();
    let (code, out, err) = cli(&fx, &["intent", "model", &id, "opus", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(json_of(&out), json!({"id": id, "model": "opus"}));
    assert_eq!(model(), json!("opus"));
    let history = intent::state(&fx.hub, &id).unwrap()["history"].clone();
    let last = history.as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (&last["action"], &last["via"]),
        (&json!("model"), &json!("cli"))
    );
    assert_eq!(cli(&fx, &["intent", "model", &id, "not a model"]).0, 2);
    assert_eq!(cli(&fx, &["intent", "model", "nope-1", "opus"]).0, 1);
    assert_eq!(cli(&fx, &["intent", "model", &id, "default"]).0, 0);
    assert_eq!(model(), Value::Null);
}

#[test]
fn registry_remove_missing_root() {
    let fx = fixture();
    let gone = fx.dir.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let root =
        dtech_aidlc_core::home::register(&fx.home, &gone.canonicalize().unwrap(), false).unwrap();
    std::fs::remove_dir_all(&gone).unwrap();
    assert_eq!(
        cli(&fx, &["registry", "remove", "hub"]).0,
        1,
        "present roots stay"
    );
    let (code, out, err) = cli(&fx, &["registry", "remove", &root.name, "--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(!out.contains(&root.name), "{out}");
    let reg = dtech_aidlc_core::home::roots(&fx.home).unwrap();
    assert!(reg.iter().all(|r| r.name != root.name), "{reg:?}");
    let audit: String = common::audit_lines(&fx.home, "machine", "settings")
        .iter()
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(
        audit.contains(r#""group":"registry""#) && audit.contains(r#""via":"cli""#),
        "{audit}"
    );
}

#[test]
fn port_set_and_default() {
    let fx = fixture();
    let app = || dtech_aidlc_core::home::saved_port(&fx.home).unwrap();
    assert_eq!(cli(&fx, &["port", "7500"]).0, 0);
    assert_eq!(app(), Some(7500));
    let (code, out, _) = cli(&fx, &["port", "--json"]);
    assert_eq!((code, json_of(&out)), (0, json!({"port": 7500})));
    assert_eq!(cli(&fx, &["port", "default"]).0, 0);
    assert_eq!(app(), None);
    assert_eq!(cli(&fx, &["port", "0"]).0, 2);
    assert_eq!(cli(&fx, &["port", "70000"]).0, 2);
}

/// P3b AC22: every parity row's CLI command is in `help`.
#[test]
fn help_lists_parity_rows() {
    let fx = fixture();
    let (code, out, _) = cli(&fx, &["help"]);
    assert_eq!(code, 0);
    for r in parity::ROWS.iter().filter(|r| r.cli != "none") {
        assert!(
            out.contains(&format!("dtech-aidlc {}", r.cli)),
            "help lacks `{}` ({} {})",
            r.cli,
            r.method,
            r.route
        );
    }
}

/// Whether the fake gh of the last sign-in still runs (a zombie does not count, nor another
/// process that has since been given its pid).
fn gh_alive(fx: &Fx) -> bool {
    let pid = std::fs::read_to_string(fx.dir.join("gh.login.pid"))
        .unwrap()
        .trim()
        .to_owned();
    let o = Command::new("ps")
        .args(["-o", "stat=", "-o", "args=", "-p", &pid])
        .output()
        .unwrap();
    let line = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    !line.is_empty() && !line.starts_with('Z') && line.contains("auth login")
}

/// Runs `github login --device` to its end; a newline goes to stdin after the code line when
/// `cancel`. `(exit code, stdout)`.
fn device(fx: &Fx, extra: &[&str], envs: &[(&str, &str)], cancel: bool) -> (i32, String) {
    let mut args = vec!["github", "login", "--device"];
    args.extend_from_slice(extra);
    let mut c = command(fx, &args);
    c.envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if cancel {
        let t = Instant::now();
        while !fx.dir.join("gh.login.pid").exists() {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
        stdin.write_all(b"\n").unwrap();
    }
    let t = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "login --device did not end"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(stdin);
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

/// P3b AC20: success, expiry and cancel, each leaving no gh behind; `--json` prints the view.
#[test]
fn github_login_device() {
    let fx = fixture();
    let (code, out) = device(&fx, &[], &[], false);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Open https://github.com/login/device and enter code AB12-CD34"),
        "{out}"
    );
    assert!(
        out.contains("Waiting for GitHub (press Enter to cancel)")
            && out.contains("signed in as bob"),
        "{out}"
    );
    assert!(!gh_alive(&fx));
    let audit = hub_audit(&fx, "settings");
    assert!(
        audit.contains(r#""key":"account""#) && audit.contains(r#""via":"cli""#),
        "{audit}"
    );

    std::fs::write(fx.dir.join("gh.login.delay"), "5").unwrap();
    let (code, out) = device(&fx, &[], &[("DTECH_AIDLC_LOGIN_TIMEOUT_MS", "1500")], false);
    assert_eq!(
        (code, out.trim_end().ends_with("expired")),
        (1, true),
        "{out}"
    );
    assert!(!gh_alive(&fx), "gh survived the expiry");

    std::fs::write(fx.dir.join("gh.login.delay"), "10").unwrap();
    let (code, out) = device(&fx, &[], &[], true);
    assert_eq!(
        (code, out.trim_end().ends_with("cancelled")),
        (1, true),
        "{out}"
    );
    assert!(!gh_alive(&fx), "gh survived the cancel");

    std::fs::write(fx.dir.join("gh.login.delay"), "1").unwrap();
    let (code, out) = device(&fx, &["--json"], &[], false);
    assert_eq!(code, 0, "{out}");
    assert_eq!(json_of(out.trim())["state"], "done");
}

/// `(exit code, stdout)` of the CLI run in `dir` with the fake gh first on PATH.
fn cli_at(fx: &Fx, dir: &std::path::Path, args: &[&str]) -> (i32, String) {
    let o = command(fx, args)
        .current_dir(dir)
        .env("PATH", format!("{}:/usr/bin:/bin", fx.dir.display()))
        .output()
        .unwrap();
    assert!(o.status.success() || !o.stderr.is_empty());
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

/// The AC24 fixture: a hub intent with frozen repos `a` (PR 12, open, CI pass) and `b` (no PR).
fn pr_fixture(fx: &Fx) -> String {
    for n in ["a", "b"] {
        dtech_aidlc_core::repos::add_hub(
            &fx.hub,
            &json!({"name": n, "github": format!("acme/{n}"), "description": n}),
            dtech_aidlc_core::audit::Via::Cli,
        )
        .unwrap();
    }
    let pr = r#"[{"number":12,"url":"https://github.com/acme/a/pull/12","state":"OPEN","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]}]"#;
    std::fs::write(fx.dir.join("gh.pr.acme-a"), pr).unwrap();
    dtech_aidlc_core::task::new(
        &fx.hub,
        "T",
        "",
        dtech_aidlc_core::task::TaskType::Feature,
        vec![],
    )
    .unwrap();
    let id = dtech_aidlc_core::task::add_intent(&fx.hub, "cli", "t-0001", "pr", None).unwrap()
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    common::pass_stage(&fx.hub, &id, "plan");
    common::pass_stage(&fx.hub, &id, "design");
    id
}

/// P3b AC25: `status <id>` in a hub shows each frozen repo's PR and CI, live.
#[test]
fn status_hub_shows_pr_rows() {
    let fx = fixture();
    let id = pr_fixture(&fx);
    let branch = format!("aidlc/{id}");
    let (code, out) = cli_at(&fx, &fx.hub, &["status", &id]);
    assert_eq!(code, 0, "{out}");
    let line = |name: &str| {
        out.lines()
            .find(|l| l.trim_start().starts_with(&format!("{name}  ")))
            .unwrap_or_else(|| panic!("no {name} row: {out}"))
            .to_owned()
    };
    let a = line("a");
    for want in [
        branch.as_str(),
        "PR #12 open",
        "https://github.com/acme/a/pull/12",
        "CI pass",
    ] {
        assert!(a.contains(want), "{a}");
    }
    let b = line("b");
    assert!(b.contains("no PR") && b.contains(&branch), "{b}");
    let (code, out) = cli_at(&fx, &fx.hub, &["status", &id, "--json"]);
    assert_eq!(code, 0);
    let rows: Vec<Value> = json_of(&out)["repos"].as_array().unwrap().iter()
        .map(|r| json!({"name": r["name"], "branch": r["branch"], "pr": r["pr"], "ci": r["ci"], "pr_error": r["pr_error"]})).collect();
    assert_eq!(
        rows,
        [
            json!({"name": "a", "branch": branch, "pr": {"number": 12, "url": "https://github.com/acme/a/pull/12", "state": "open", "head": null}, "ci": "pass", "pr_error": null}),
            json!({"name": "b", "branch": branch, "pr": null, "ci": null, "pr_error": null}),
        ]
    );
    let calls = std::fs::read_to_string(fx.dir.join("gh.log"))
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("pr list"))
        .count();
    assert_eq!(
        calls, 4,
        "the CLI reads live (max_age 0): two repos, two runs"
    );
}

/// P3b AC26: in Mode 1, `status <id> --json` is the 2.18.0 output and runs no gh.
#[test]
fn status_mode1_unchanged() {
    let fx = fixture();
    let repo = fx.dir.join("repo");
    std::fs::create_dir_all(repo.join(".dtech-aidlc")).unwrap();
    let repo = repo.canonicalize().unwrap();
    let id = intent::start(&repo, "cli", "Mode one", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, out) = cli_at(&fx, &repo, &["status", &id, "--json"]);
    assert_eq!(code, 0, "{out}");
    let want = serde_json::to_string_pretty(&intent::status(&repo, Some(&id)).unwrap()).unwrap();
    assert_eq!(out.trim_end(), want);
    let v = json_of(&out);
    for k in ["runner", "pr", "pr_error"] {
        assert!(v.get(k).is_none(), "{k} added");
    }
    assert!(!fx.dir.join("gh.log").exists(), "gh ran in Mode 1");
}

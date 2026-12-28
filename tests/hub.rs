//! Hub behaviour through the real CLI: gate policy against agent review, gates, tasks.
mod common;
use common::*;
use dtech_aidlc_core::{hub, intent};
use serde_json::json;
use std::path::{Path, PathBuf};

/// A hub at `root` (registered in the test home) whose workflow sets `design` explicitly.
fn hub_with_design(design: &str) -> PathBuf {
    let root = tmp();
    let (ok, _, err) = cli(&root, &["init", "--hub", "."]);
    assert!(ok, "{err}");
    let mut w = hub::workflow(&root).unwrap();
    w["gates"]["design"] = json!(design);
    hub::set_workflow(&root, &w, dtech_aidlc_core::audit::Via::Cli).unwrap();
    add_fixture_repo(&root);
    root
}

fn state_bytes(root: &Path, id: &str) -> Vec<u8> {
    std::fs::read(intent::intent_dir(root, id).join("state.json")).unwrap()
}

/// An intent at Design `ready`; returns `(id, revision)`.
fn at_design_ready(root: &Path) -> (String, String) {
    let id = intent::start(root, "cli", "hub intent", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(root, &id, "plan");
    write_artifact(root, &id, "design");
    intent::report(root, "cli", Some(&id), "design").unwrap();
    let rev = intent::next(root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, rev)
}

#[test]
fn agent_review_refused_on_human() {
    let root = hub_with_design("human");
    let (id, rev) = at_design_ready(&root);
    assert_eq!(state(&root, &id)["stages"]["design"]["policy"], "human");
    let before = state_bytes(&root, &id);
    for args in [
        vec!["review", &id, "design", "approve", &rev],
        vec!["review", &id, "design", "reject", &rev, "--note", "x"],
    ] {
        let (ok, _, err) = cli(&root, &args);
        assert!(!ok);
        assert!(
            err.contains("needs a human decision (gate policy human)"),
            "{err}"
        );
        assert_eq!(state_bytes(&root, &id), before);
    }
    assert_eq!(state(&root, &id)["stages"]["design"]["status"], "ready");
    let (ok, _, err) = cli(&root, &["approve", &id, "design"]);
    assert!(ok, "{err}");
    assert_eq!(state(&root, &id)["stages"]["design"]["status"], "approved");

    let root = hub_with_design("delegated");
    let (id, rev) = at_design_ready(&root);
    let (ok, _, err) = cli(&root, &["review", &id, "design", "approve", &rev]);
    assert!(ok, "{err}");
    let e = &state(&root, &id)["stages"]["design"];
    assert_eq!(
        (e["status"].clone(), e["policy"].clone()),
        (json!("approved"), json!("delegated"))
    );
}

#[test]
fn loop_skill_stops_on_human_policy() {
    let text = include_str!("../assets/commands/dtech-aidlc-loop.md");
    assert!(text.contains("needs a human decision (gate policy human)"));
}

/// A Mode 1 intent at Design `ready`; returns `(root, id, revision)`.
fn mode1_at_design() -> (PathBuf, String, String) {
    let root = tmp();
    let (id, rev) = at_design_ready(&root);
    (root, id, rev)
}

#[test]
fn cli_revision_check() {
    let (root, id, r1) = mode1_at_design();
    let spec = intent::intent_dir(&root, &id).join("spec.md");
    std::fs::write(
        &spec,
        std::fs::read_to_string(&spec).unwrap() + "\nedited\n",
    )
    .unwrap();
    let before = state_bytes(&root, &id);
    let (ok, _, err) = cli(&root, &["approve", &id, "design", "--revision", &r1]);
    assert!(!ok);
    assert!(
        err.contains("the artifact changed since this revision"),
        "{err}"
    );
    assert_eq!(state_bytes(&root, &id), before);
    let (ok, _, err) = cli(&root, &["approve", &id, "design"]);
    assert!(ok, "{err}");
    assert_eq!(state(&root, &id)["stages"]["design"]["status"], "approved");
}

#[test]
fn cli_reject_without_note_unchanged() {
    let (root, id, _) = mode1_at_design();
    let (ok, _, err) = cli(&root, &["reject", &id, "design"]);
    assert!(!ok);
    assert_eq!(err, "dtech-aidlc: reject needs --note \"what to change\"\n");
}

#[test]
fn approve_json_gains_only_revision() {
    let keys = |out: &str| {
        let v: serde_json::Value = serde_json::from_str(out).unwrap();
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    let (root, id, _) = mode1_at_design();
    let (ok, out, err) = cli(&root, &["approve", &id, "design", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(
        keys(&out),
        ["action", "id", "next", "revision", "stage", "status"]
    );
    let (ok, out, err) = cli(
        &root,
        &["reject", &id, "design", "--note", "redo", "--json"],
    );
    assert!(ok, "{err}");
    assert_eq!(
        keys(&out),
        ["action", "id", "reset", "revision", "stage", "status"]
    );
    let (root, id, _) = mode1_at_design();
    let (ok, out, _) = cli(&root, &["approve", &id, "design"]);
    assert!(ok && !out.contains("revision:"), "{out}");
    let (ok, out, _) = cli(&root, &["reject", &id, "design", "--note", "redo"]);
    assert!(ok && !out.contains("revision:"), "{out}");
}

/// A hub at a fresh temp dir with repos `payments-api` and `ledger`.
fn hub_with_repos() -> PathBuf {
    let root = tmp();
    let (ok, _, err) = cli(&root, &["init", "--hub", "."]);
    assert!(ok, "{err}");
    std::fs::write(
        dtech_aidlc_core::repos::path(&root),
        r#"{"repos":[{"name":"payments-api","github":"acme/payments-api","description":"API"},{"name":"ledger","github":"acme/ledger","description":"Ledger"}]}"#,
    )
    .unwrap();
    root
}

fn ok_json(root: &Path, args: &[&str]) -> serde_json::Value {
    let mut args = args.to_vec();
    args.push("--json");
    let (ok, out, err) = cli(root, &args);
    assert!(ok, "{args:?}: {err}");
    serde_json::from_str(&out).unwrap()
}

/// The task rows `id` of the hub in the CLI's database (`test_home`).
fn task_rows(root: &Path, id: &str) -> Vec<serde_json::Value> {
    let key = dtech_aidlc_core::db::key(root);
    db_json(
        &test_home(root),
        "SELECT json FROM tasks WHERE hub = ?1 AND id = ?2",
        &[&key, id],
    )
}

fn task_file(root: &Path, id: &str) -> serde_json::Value {
    task_rows(root, id).remove(0)
}

#[test]
fn task_new_list_show() {
    let root = hub_with_repos();
    ok_json(
        &root,
        &["task", "new", "Refunds", "--hints", "payments-api"],
    );
    assert_eq!(
        task_file(&root, "t-0001"),
        json!({"id":"t-0001","title":"Refunds","description":"","type":"feature","status":"New","repo_hints":["payments-api"],"intents":[]})
    );
    let sub = root.join("a").join("b");
    std::fs::create_dir_all(&sub).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(["task", "new", "Ledger", "--description", "d", "--json"])
        .current_dir(&sub)
        .env("DTECH_AIDLC_HOME", test_home(&root))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(task_file(&root, "t-0002")["description"], "d");
    let list = ok_json(&root, &["task", "list"]);
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["t-0001", "t-0002"]);
    assert_eq!(list[0]["suggest_done"], false);
    let show = ok_json(&root, &["task", "show", "t-0001"]);
    assert_eq!(
        (show["title"].clone(), show["status"].clone()),
        (json!("Refunds"), json!("New"))
    );
    let (ok, _, err) = cli(&root, &["task", "new", ""]);
    assert!(!ok && err.contains("a title is required"), "{err}");
    // Windows caps a whole command line at 32,767 characters; the core test covers the limit there.
    #[cfg(unix)]
    {
        let long = "x".repeat(65_537);
        let (ok, _, err) = cli(&root, &["task", "new", "X", "--description", &long]);
        assert!(
            !ok && err.contains("the limit is 65,536 bytes (64 KiB)"),
            "{err}"
        );
    }
    let (ok, _, err) = cli(&root, &["task", "new", "X", "--hints", "nope"]);
    assert!(
        !ok && err.contains("nope") && err.contains("repos.json"),
        "{err}"
    );
    let (ok, _, err) = cli(&root, &["task", "new", "X", "--type", "epic"]);
    assert!(!ok && err.contains("unknown task type epic"), "{err}");
    assert!(task_rows(&root, "t-0003").is_empty());
    ok_json(&root, &["task", "new", "Crash", "--type", "bug"]);
    assert_eq!(task_file(&root, "t-0003")["type"], "bug");
    let outside = tmp();
    let (ok, _, err) = cli(&outside, &["task", "list"]);
    assert!(!ok && err.contains("not a hub"), "{err}");
}

#[test]
fn start_under_task() {
    let root = hub_with_repos();
    ok_json(
        &root,
        &["task", "new", "Refunds", "--hints", "payments-api"],
    );
    let id = ok_json(&root, &["start", "Refund API", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let st = state(&root, &id);
    assert_eq!(
        (
            st["task"].clone(),
            st["repo_hints"].clone(),
            st["repos"].clone()
        ),
        (json!("t-0001"), json!(["payments-api"]), json!([]))
    );
    let t = task_file(&root, "t-0001");
    assert_eq!(
        (t["status"].clone(), t["intents"].clone()),
        (json!("Active"), json!([id]))
    );
    assert_eq!(
        ok_json(&root, &["task", "list"])[0]["intents_detail"][0]["id"],
        json!(id)
    );
    let other = ok_json(
        &root,
        &[
            "start",
            "Ledger entries",
            "--task",
            "t-0001",
            "--hints",
            "ledger",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(state(&root, &other)["repo_hints"], json!(["ledger"]));
    assert_eq!(ok_json(&root, &["status", &id])["task"], "t-0001");
    let plain = ok_json(&root, &["start", "Plain"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let st = state(&root, &plain);
    assert!(["task", "repo_hints", "repos"]
        .iter()
        .all(|k| st.get(k).is_none()));
    let (ok, _, err) = cli(&root, &["start", "x", "--hints", "ledger"]);
    assert!(!ok && err.contains("--hints needs --task"), "{err}");
    ok_json(&root, &["task", "done", "t-0001"]);
    let (ok, _, err) = cli(&root, &["start", "Late", "--task", "t-0001"]);
    assert!(!ok && err.contains("Done"), "{err}");
}

#[test]
fn task_done_cli_and_suggest() {
    let root = hub_with_repos();
    ok_json(&root, &["task", "new", "Refunds"]);
    let a = ok_json(&root, &["start", "One", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = ok_json(&root, &["start", "Two", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build", "test"] {
        pass_stage(&root, &a, s);
    }
    for s in ["deploy", "maintain"] {
        ok_json(&root, &["skip", &a, s, "--reason", "not needed"]);
    }
    for s in ["plan", "design", "build"] {
        pass_stage(&root, &b, s);
    }
    assert_eq!(
        ok_json(&root, &["task", "show", "t-0001"])["suggest_done"],
        false
    );
    ok_json(&root, &["close", &b, "--reason", "dropped"]);
    let list = ok_json(&root, &["task", "list"]);
    assert_eq!(
        (list[0]["suggest_done"].clone(), list[0]["status"].clone()),
        (json!(true), json!("Active"))
    );
    assert_eq!(
        ok_json(&root, &["task", "done", "t-0001"])["status"],
        "Done"
    );
    assert_eq!(task_file(&root, "t-0001")["status"], "Done");
    assert_eq!(
        ok_json(&root, &["task", "done", "t-0001"])["status"],
        "Done"
    );

    ok_json(&root, &["task", "new", "Only closed"]);
    let c = ok_json(&root, &["start", "Three", "--task", "t-0002"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok_json(&root, &["close", &c, "--reason", "dropped"]);
    assert_eq!(
        ok_json(&root, &["task", "show", "t-0002"])["suggest_done"],
        false
    );
}

/// Run the CLI in `dir` with the shared `home` and `DTECH_AIDLC_ACTOR=tester`.
fn cli_as_tester(dir: &Path, home: &Path, args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(args)
        .current_dir(dir)
        .env("DTECH_AIDLC_HOME", home)
        .env("DTECH_AIDLC_ACTOR", "tester")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// A spawned `dtech-aidlc-web --hub <name>` (built next to the CLI by `cargo test -p dtech-aidlc-web`;
/// CI runs these tests in the site job, after it); killed on drop, so a failed assert leaves no process.
struct Server {
    child: std::process::Child,
    port: u16,
    lines: std::sync::mpsc::Receiver<String>,
    startup: String,
}

impl Server {
    fn start(home: &Path, hub_name: &str) -> Server {
        use std::io::BufRead;
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let web = Path::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
            .with_file_name(format!("dtech-aidlc-web{}", std::env::consts::EXE_SUFFIX));
        let mut child = std::process::Command::new(web)
            .args(["--port", &port.to_string(), "--hub", hub_name])
            .current_dir(home)
            .env("DTECH_AIDLC_HOME", home)
            .env("DTECH_AIDLC_ACTOR", "tester")
            // The runner can never reach a real binary from a test serve.
            .env("DTECH_AIDLC_CLAUDE", home.join("missing-claude"))
            .env("DTECH_AIDLC_GH", home.join("missing-gh"))
            .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let err = child.stderr.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        });
        let mut s = Server {
            child,
            port,
            lines,
            startup: String::new(),
        };
        s.startup = s
            .lines
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("no startup line in time");
        s
    }

    /// One request; returns (status, body).
    fn send(&self, token: &str, method: &str, path: &str, body: &str) -> (u16, String) {
        use std::io::{Read, Write};
        let p = self.port;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", p)).unwrap();
        write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nOrigin: http://127.0.0.1:{p}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let status = out[9..12].parse().unwrap();
        (status, out.split_once("\r\n\r\n").unwrap().1.to_owned())
    }

    /// Kills the server and returns every stderr line after the startup line.
    fn stop(mut self) -> Vec<String> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The reader thread ends at the killed child's EOF, which closes the channel.
        std::mem::replace(&mut self.lines, std::sync::mpsc::channel().1)
            .iter()
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn copy_dir(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// Two registered hubs `a` and `b` in one temp home.
fn two_hubs() -> (PathBuf, PathBuf, PathBuf) {
    let parent = tmp();
    let home = parent.join("home");
    let (a, b) = (parent.join("a"), parent.join("b"));
    for h in [&a, &b] {
        std::fs::create_dir_all(h).unwrap();
        let (ok, _, err) = cli_as_tester(&parent, &home, &["init", "--hub", h.to_str().unwrap()]);
        assert!(ok, "{err}");
        add_fixture_repo(h);
    }
    (home, a, b)
}

/// AC15: the same decision through the CLI (hub a) and the board (hub b), on byte-identical
/// intents, gives equal state except `at`, `via` and `origin`.
#[test]
#[cfg_attr(
    windows,
    ignore = "needs dtech-aidlc-web, which CI does not build on Windows"
)]
fn cli_and_board_decisions_are_equivalent() {
    let (home, a, b) = two_hubs();
    let id = intent::start(&a, "cli", "Refund flow", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build", "test"] {
        pass_stage(&a, &id, s);
    }
    write_artifact(&a, &id, "deploy");
    intent::report(&a, "cli", Some(&id), "deploy").unwrap();
    assert_eq!(state(&a, &id)["stages"]["deploy"]["policy"], "human");
    let template = a.parent().unwrap().join("template");
    copy_dir(&intent::intent_dir(&a, &id), &template);
    let server = Server::start(&home, "b");
    let token = std::fs::read_to_string(home.join("token"))
        .unwrap()
        .trim()
        .to_owned();
    let strip = |mut st: serde_json::Value| {
        let last = st["history"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()
            .as_object_mut()
            .unwrap();
        for k in ["at", "via", "origin"] {
            last.remove(k);
        }
        let deploy = st["stages"]["deploy"].as_object_mut().unwrap();
        for k in ["at", "via", "origin"] {
            deploy.remove(k);
        }
        // The board records what the approval overrides before the same reason.
        let prefix = "Override (commits not pushed, pull request status unknown): ";
        serde_json::from_str::<serde_json::Value>(&st.to_string().replace(prefix, "")).unwrap()
    };
    for (decision, reason) in [("approve", "ok"), ("reject", "redo")] {
        for h in [&a, &b] {
            copy_dir(&template, &intent::intent_dir(h, &id));
        }
        assert_eq!(state_bytes(&a, &id), state_bytes(&b, &id));
        let rev = state(&a, &id)["stages"]["deploy"]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let (ok, _, err) = cli_as_tester(
            &a,
            &home,
            &[
                decision,
                &id,
                "deploy",
                "--revision",
                &rev,
                "--note",
                reason,
            ],
        );
        assert!(ok, "{decision}: {err}");
        let body =
            json!({"stage": "deploy", "decision": decision, "revision": rev, "reason": reason})
                .to_string();
        let (status, out) = server.send(&token, "POST", &format!("/api/intents/{id}/gate"), &body);
        assert_eq!(status, 200, "{decision}: {out}");
        let (sa, sb) = (state(&a, &id), state(&b, &id));
        let (la, lb) = (
            sa["history"].as_array().unwrap().last().unwrap(),
            sb["history"].as_array().unwrap().last().unwrap(),
        );
        assert_eq!((&la["by"], &lb["by"]), (&json!("tester"), &json!("tester")));
        assert_eq!(
            (&la["via"], &lb["via"], &lb["origin"]),
            (&json!("cli"), &json!("board"), &json!("app"))
        );
        assert!(
            matches!(la["origin"].as_str(), Some("terminal" | "claude-session")),
            "{la}"
        );
        assert_eq!(
            (&la["decision"], &la["reason"]),
            (&json!(decision), &json!(reason))
        );
        if decision == "approve" {
            let (ea, eb) = (&sa["stages"]["deploy"], &sb["stages"]["deploy"]);
            assert_eq!(
                (&ea["by"], &eb["by"], &eb["origin"]),
                (&json!("tester"), &json!("tester"), &json!("app"))
            );
            assert!(
                matches!(ea["origin"].as_str(), Some("terminal" | "claude-session")),
                "{ea}"
            );
        }
        assert_eq!(strip(sa), strip(sb), "{decision}");
    }
    let rest = server.stop();
    assert!(rest.iter().all(|l| !l.contains(&token)), "{rest:?}");
}

/// The version badge on the served page shows the version `dtech-aidlc --version` prints.
#[test]
#[cfg_attr(
    windows,
    ignore = "needs dtech-aidlc-web, which CI does not build on Windows"
)]
fn app_version_badge_matches_cli_version() {
    let (home, a, _b) = two_hubs();
    let server = Server::start(&home, "b");
    let token = std::fs::read_to_string(home.join("token"))
        .unwrap()
        .trim()
        .to_owned();
    let (status, page) = server.send(&token, "GET", "/", "");
    assert_eq!(status, 200, "{page}");
    let at = page
        .find("id=\"app-version\"")
        .expect("version badge in the page");
    let tag = &page[at..];
    let badge = tag[tag.find('>').unwrap() + 1..tag.find("</span>").unwrap()].replace("<!>", "");
    let (ok, out, err) = cli(&a, &["--version"]);
    assert!(ok, "{err}");
    let version = out
        .strip_prefix("dtech-aidlc ")
        .unwrap_or_else(|| panic!("unexpected --version output: {out:?}"))
        .trim();
    assert_eq!(badge, format!("v{version}"));
    server.stop();
}

/// AC11/R17: the token is only in the startup line; never in another stderr line or the audit file,
/// also when an audit append fails and is reported on stderr.
#[test]
#[cfg_attr(
    windows,
    ignore = "needs dtech-aidlc-web, which CI does not build on Windows"
)]
fn serve_stderr_and_audit_never_hold_token() {
    let (home, _, b) = two_hubs();
    let server = Server::start(&home, "b");
    let old = std::fs::read_to_string(home.join("token"))
        .unwrap()
        .trim()
        .to_owned();
    assert_eq!(
        server.startup.matches(&old).count(),
        1,
        "{}",
        server.startup
    );
    let general = |t: &str, name: &str| {
        server.send(
            t,
            "PUT",
            "/api/settings/general",
            &json!({"name": name, "description": ""}).to_string(),
        )
    };
    assert_eq!(general(&old, "Pay Hub").0, 200);
    let (status, out) = server.send(
        &old,
        "PUT",
        "/api/settings/access",
        &json!({"rotate": true, "current": old}).to_string(),
    );
    assert_eq!(status, 200, "{out}");
    let new = serde_json::from_str::<serde_json::Value>(&out).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let as_text = |lines: Vec<serde_json::Value>| -> String {
        lines.iter().map(|l| format!("{l}\n")).collect()
    };
    let key = dtech_aidlc_core::db::key(&b);
    let text = as_text(audit_lines(&home, &key, "settings"));
    // The board wrote one line.
    assert_eq!(
        text.lines()
            .filter(|l| l.contains(r#""via":"board""#))
            .count(),
        1,
        "{text}"
    );
    // P3b R6: the rotation is audited in the machine rows.
    let machine = as_text(audit_lines(&home, "machine", "settings"));
    assert_eq!(machine.lines().count(), 1, "{machine}");
    for t in [&text, &machine] {
        assert!(!t.contains(&old) && !t.contains(&new), "{t}");
    }
    // A failing append is reported on stderr, without values.
    rusqlite::Connection::open(dtech_aidlc_core::db::path(&home))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON audit BEGIN SELECT RAISE(ABORT, 'x'); END",
        )
        .unwrap();
    assert_eq!(general(&new, "Pay Hub 2").0, 200);
    let rest = server.stop();
    assert!(
        rest.iter()
            .any(|l| l.contains("audit: append failed for general")),
        "{rest:?}"
    );
    for l in &rest {
        assert!(
            !l.contains(&old) && !l.contains(&new) && !l.contains("Pay Hub"),
            "{l}"
        );
    }
}

/// R1: `--json` output of the task commands, captured from 2.15.0 before the text change;
/// `type` added with task types, `runner_reason` with the runner's questions, `runner_block`
/// with the blocked-intent explanation.
#[test]
fn task_json_unchanged() {
    let root = hub_with_repos();
    let (ok, out, err) = cli(&root, &["task", "new", "X", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(out, "{\n  \"id\": \"t-0001\",\n  \"title\": \"X\",\n  \"description\": \"\",\n  \"type\": \"feature\",\n  \"status\": \"New\",\n  \"repo_hints\": [],\n  \"intents\": []\n}\n");
    let id = ok_json(&root, &["start", "I", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (ok, out, err) = cli(&root, &["task", "list", "--json"]);
    assert!(ok, "{err}");
    let want = "[\n  {\n    \"id\": \"t-0001\",\n    \"title\": \"X\",\n    \"description\": \"\",\n    \"type\": \"feature\",\n    \"status\": \"Active\",\n    \"repo_hints\": [],\n    \"intents\": [\n      \"ID\"\n    ],\n    \"suggest_done\": false,\n    \"intents_detail\": [\n      {\n        \"id\": \"ID\",\n        \"title\": \"I\",\n        \"stage\": \"plan\",\n        \"status\": \"pending\",\n        \"repos\": [],\n        \"runner\": \"queued\",\n        \"runner_reason\": null,\n        \"runner_block\": null,\n        \"situation\": {\n          \"kind\": \"queued\",\n          \"stage\": \"plan\"\n        }\n      }\n    ]\n  }\n]\n";
    assert_eq!(out, want.replace("ID", &id));
    let (ok, out, err) = cli(&root, &["task", "show", "t-0001", "--json"]);
    assert!(ok, "{err}");
    let want = "{\n  \"id\": \"t-0001\",\n  \"title\": \"X\",\n  \"description\": \"\",\n  \"type\": \"feature\",\n  \"status\": \"Active\",\n  \"repo_hints\": [],\n  \"intents\": [\n    \"ID\"\n  ],\n  \"suggest_done\": false\n}\n";
    assert_eq!(out, want.replace("ID", &id));
}

/// R3/D5: intents started under a task are queued for the runner; plain `start` is not managed.
#[test]
fn task_intents_auto_queue() {
    let root = hub_with_repos();
    ok_json(
        &root,
        &["task", "new", "Refunds", "--hints", "payments-api"],
    );
    let a = ok_json(&root, &["start", "A", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let runner = |id: &str| {
        let key = dtech_aidlc_core::db::key(&root);
        db_json(
            &test_home(&root),
            "SELECT json FROM runner WHERE hub = ?1 AND intent = ?2",
            &[&key, id],
        )
    };
    let run = runner(&a).remove(0);
    assert_eq!(
        (
            run["state"].clone(),
            run["stage"].clone(),
            run["spawns"].clone()
        ),
        (json!("queued"), json!("plan"), json!(0))
    );
    let b = ok_json(&root, &["start", "B"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(runner(&b).is_empty());
}

/// The CLI in `dir`, with the test home of `hub` and `DTECH_AIDLC_ROOT` when given.
fn cli_root_env(
    dir: &Path,
    hub: &Path,
    root_env: Option<&str>,
    args: &[&str],
) -> (bool, String, String) {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.args(args)
        .current_dir(dir)
        .env("DTECH_AIDLC_HOME", test_home(hub))
        .env_remove("DTECH_AIDLC_ROOT");
    if let Some(r) = root_env {
        c.env("DTECH_AIDLC_ROOT", r);
    }
    let out = c.output().unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// R9: `DTECH_AIDLC_ROOT` points the CLI at the hub from any folder.
#[test]
fn root_env_reaches_hub() {
    let root = hub_with_repos();
    ok_json(
        &root,
        &["task", "new", "Refunds", "--hints", "payments-api"],
    );
    let id = ok_json(&root, &["start", "A", "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let dir = intent::intent_dir(&root, &id);
    let (ok, out, err) = cli_root_env(
        &dir,
        &root,
        Some(root.to_str().unwrap()),
        &["next", &id, "--json"],
    );
    assert!(ok, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["id"],
        id.as_str()
    );
    let (ok, _, _) = cli_root_env(&dir, &root, None, &["next", &id, "--json"]);
    assert!(!ok);
}

#[test]
fn root_env_not_a_hub() {
    let root = hub_with_repos();
    let other = tmp();
    let x = other.join("x");
    std::fs::create_dir_all(&x).unwrap();
    for p in [x.clone(), other.join("missing")] {
        let (ok, _, err) = cli_root_env(&root, &root, Some(p.to_str().unwrap()), &["status"]);
        assert!(
            !ok && err.contains("is not a registered hub"),
            "{p:?}: {err}"
        );
    }
    // A folder inside the hub is not the hub itself.
    let sub = root.join(".dtech-aidlc");
    let (ok, _, err) = cli_root_env(&root, &root, Some(sub.to_str().unwrap()), &["status"]);
    assert!(!ok && err.contains("is not a registered hub"), "{err}");
}

/// Sets `gates.design` on a hub.
fn set_design_gate(root: &Path, policy: &str) {
    let mut w = hub::workflow(root).unwrap();
    w["gates"]["design"] = json!(policy);
    hub::set_workflow(root, &w, dtech_aidlc_core::audit::Via::Cli).unwrap();
}

/// A new task intent under `t-0001` (created when missing), with Plan approved.
fn task_intent_at_design(root: &Path, title: &str) -> String {
    if task_rows(root, "t-0001").is_empty() {
        ok_json(root, &["task", "new", "Refunds", "--hints", "payments-api"]);
    }
    let id = ok_json(root, &["start", title, "--task", "t-0001"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(root, &id, "plan");
    id
}

/// A complete spec.md whose Affected repos table has `rows` (`None`: no section at all).
fn write_spec(root: &Path, id: &str, rows: Option<&str>) {
    let mut text = "# design\n".to_owned();
    for h in dtech_aidlc_core::stages::get("design").unwrap().headings() {
        text += &format!("\n## {h}\nContent for {h}.\n");
    }
    if let Some(rows) = rows {
        text +=
            &format!("\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n{rows}");
    }
    std::fs::write(intent::intent_dir(root, id).join("spec.md"), text).unwrap();
}

const TWO_ROWS: &str = "| ledger | entries | 2 |\n| `payments-api` | refund endpoint | 1 |\n";

/// AC13: a hub task intent's Design brief carries the task, the repos and the Affected repos section.
#[test]
fn design_brief_has_affected_repos() {
    let root = hub_with_repos();
    let id = task_intent_at_design(&root, "Refund API");
    let b = ok_json(&root, &["next", &id]);
    let headings = b["headings"].as_array().unwrap();
    assert_eq!(headings.last().unwrap(), "Affected repos");
    assert_eq!(
        headings.len(),
        dtech_aidlc_core::stages::get("design")
            .unwrap()
            .headings()
            .len()
            + 1
    );
    assert!(b["template"]
        .as_str()
        .unwrap()
        .contains("| Repo | Why | Deploy order |"));
    assert_eq!(
        b["task"],
        json!({"id": "t-0001", "title": "Refunds", "description": "", "repo_hints": ["payments-api"]})
    );
    assert_eq!(
        b["repos"],
        json!([
            {"name": "payments-api", "description": "API", "github": "acme/payments-api", "access": "not-checked", "clone": null},
            {"name": "ledger", "description": "Ledger", "github": "acme/ledger", "access": "not-checked", "clone": null},
        ])
    );
}

/// The Design brief of `id` with the template checked and removed.
fn design_brief_without_template(root: &Path, id: &str, title: &str) -> serde_json::Value {
    let mut b = ok_json(root, &["next", id]);
    let s = dtech_aidlc_core::stages::get("design").unwrap();
    assert_eq!(b["template"], s.template.replace("{{title}}", title));
    assert_eq!(b["headings"], json!(s.headings()));
    b.as_object_mut().unwrap().remove("template");
    b
}

/// AC13: Mode 1 intents keep the 2.15.0 Design brief.
#[test]
fn mode1_next_unchanged() {
    let keys = [
        "action",
        "agent",
        "agent_extension",
        "command",
        "headings",
        "id",
        "inputs",
        "model",
        "model_source",
        "note",
        "output",
        "review_revision",
        "revision",
        "stage",
        "stale",
        "status",
        "title",
    ];
    let root = tmp();
    let id = intent::start(&root, "cli", "Mode one", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    let b = design_brief_without_template(&root, &id, "Mode one");
    let mut k: Vec<&str> = b.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort();
    assert_eq!(k, keys);
    // Captured from 2.15.0.
    assert_eq!(
        b,
        json!({
            "id": "mode-one", "title": "Mode one", "stage": "design", "status": "pending",
            "agent": "dtech-aidlc-designer", "model": "opus", "model_source": "default", "command": "/dtech-aidlc-design",
            "inputs": [".dtech-aidlc/intents/mode-one/intent.md"], "output": ".dtech-aidlc/intents/mode-one/spec.md",
            "revision": null, "review_revision": null,
            "headings": dtech_aidlc_core::stages::get("design").unwrap().headings(),
            "agent_extension": null, "note": null, "stale": [],
            "action": "Run /dtech-aidlc-design mode-one: the dtech-aidlc-designer subagent writes .dtech-aidlc/intents/mode-one/spec.md, then call report for mode-one design.",
        })
    );
}

/// P2c R7: a plain hub intent's Design report needs the table; approve freezes it.
#[test]
fn plain_hub_design_report_needs_repos() {
    let root = hub_with_design("human");
    let id = intent::start(&root, "cli", "Plain", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    let s = dtech_aidlc_core::stages::get("design").unwrap();
    let mut text = "# design\n".to_owned();
    for h in s.headings() {
        text += &format!("\n## {h}\nContent for {h}.\n");
    }
    std::fs::write(intent::intent_dir(&root, &id).join(s.artifact), &text).unwrap();
    let e = intent::report(&root, "cli", Some(&id), "design").unwrap_err();
    assert!(e.contains("Affected repos"), "{e}");
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    intent::approve(&root, &id, "design", None).unwrap();
    let st = state(&root, &id);
    let names: Vec<&str> = st["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["app"]);
}

/// AC14: Design report on a hub task intent checks the Affected repos table.
#[test]
fn design_report_checks_section() {
    let root = hub_with_repos();
    let id = task_intent_at_design(&root, "Refund API");
    let report = |root: &Path| cli(root, &["report", &id, "design"]);
    write_spec(&root, &id, None);
    let (ok, _, err) = report(&root);
    assert!(!ok && err.contains("Affected repos"), "{err}");
    write_spec(&root, &id, Some("| ghost | x | 1 |\n"));
    let (ok, _, err) = report(&root);
    assert!(
        !ok && err.contains("spec.md: Affected repos: unknown repo ghost"),
        "{err}"
    );
    dtech_aidlc_core::repos::set_access(&root, "ledger", "read-only", None).unwrap();
    write_spec(&root, &id, Some(TWO_ROWS));
    let (ok, _, err) = report(&root);
    assert!(
        !ok && err.contains("repo ledger: access is read-only"),
        "{err}"
    );
    assert_eq!(state(&root, &id)["stages"]["design"]["status"], "pending");
    dtech_aidlc_core::repos::set_access(&root, "ledger", "push", None).unwrap();
    let (ok, _, err) = report(&root);
    assert!(ok, "{err}");
    assert_eq!(state(&root, &id)["stages"]["design"]["status"], "ready");
}

/// The frozen repos for `TWO_ROWS`.
fn frozen(id: &str) -> serde_json::Value {
    let b = format!("aidlc/{id}");
    json!([
        {"name": "payments-api", "why": "refund endpoint", "deploy_order": 1, "branch": b},
        {"name": "ledger", "why": "entries", "deploy_order": 2, "branch": b},
    ])
}

/// A task intent with `TWO_ROWS` reported at Design; returns `(id, review revision)`.
fn reported_design(root: &Path, title: &str) -> (String, String) {
    let id = task_intent_at_design(root, title);
    write_spec(root, &id, Some(TWO_ROWS));
    let (ok, _, err) = cli(root, &["report", &id, "design"]);
    assert!(ok, "{err}");
    let rev = ok_json(root, &["next", &id])["review_revision"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, rev)
}

/// Drops `ledger` from the hub's repos.json.
fn drop_ledger(root: &Path) {
    std::fs::write(
        dtech_aidlc_core::repos::path(root),
        r#"{"repos":[{"name":"payments-api","github":"acme/payments-api","description":"API"}]}"#,
    )
    .unwrap();
}

/// AC15: a Design approve (agent review or board) freezes the Affected repos; a bad table refuses it.
#[test]
fn freeze_on_agent_review_and_board() {
    let root = hub_with_repos();
    set_design_gate(&root, "delegated");
    let (id, rev) = reported_design(&root, "Refund API");
    let (ok, _, err) = cli(&root, &["review", &id, "design", "approve", &rev]);
    assert!(ok, "{err}");
    let st = state(&root, &id);
    assert_eq!(
        (st["repos"].clone(), st["repos_revision"].clone()),
        (frozen(&id), json!(rev))
    );
    let (bad, rev2) = reported_design(&root, "Refund UI");
    drop_ledger(&root);
    let before = state_bytes(&root, &bad);
    let (ok, _, err) = cli(&root, &["review", &bad, "design", "approve", &rev2]);
    assert!(!ok && err.contains("unknown repo ledger"), "{err}");
    assert_eq!(state_bytes(&root, &bad), before);

    let root = hub_with_repos();
    set_design_gate(&root, "human");
    let (id, rev) = reported_design(&root, "Refund API");
    intent::gate(&root, "board", &id, "design", "approve", Some(&rev), None).unwrap();
    let st = state(&root, &id);
    assert_eq!(
        (st["repos"].clone(), st["repos_revision"].clone()),
        (frozen(&id), json!(rev))
    );
    let (bad, rev2) = reported_design(&root, "Refund UI");
    drop_ledger(&root);
    let before = state_bytes(&root, &bad);
    let e = intent::gate(&root, "board", &bad, "design", "approve", Some(&rev2), None).unwrap_err();
    assert_eq!((e.status, e.code), (409, "affected_repos_invalid"));
    assert!(e.message.contains("unknown repo ledger"), "{}", e.message);
    assert_eq!(state_bytes(&root, &bad), before);
}

/// AC17 (stale half): going back to Design marks a hub task intent's spec stale.
#[test]
fn back_marks_design_stale() {
    let root = hub_with_repos();
    let id = task_intent_at_design(&root, "Refund API");
    pass_stage(&root, &id, "design");
    intent::back(&root, &id, "design", "add the ledger").unwrap();
    assert_eq!(state(&root, &id)["stages"]["design"]["stale"], true);
    let plain = intent::start(&root, "cli", "Plain", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &plain, "plan");
    pass_stage(&root, &plain, "design");
    intent::back(&root, &plain, "design", "redo").unwrap();
    assert_eq!(state(&root, &plain)["stages"]["design"]["stale"], true);
}

/// P2d AC6: `task new`, `start` and `start --task` in a hub with no repos warn on stderr; stdout,
/// the exit code and the `--json` keys stay as in a hub with one repo. No warning with a repo or
/// in Mode 1.
#[test]
fn empty_hub_warns_on_stderr() {
    let warn = "Add a repo in Settings → Repos";
    let hub = |with_repo: bool| {
        let root = tmp();
        let (ok, _, err) = cli(&root, &["init", "--hub", "."]);
        assert!(ok, "{err}");
        std::fs::write(dtech_aidlc_core::repos::path(&root), r#"{"repos":[]}"#).unwrap();
        if with_repo {
            add_fixture_repo(&root);
        }
        root
    };
    let (empty, full) = (hub(false), hub(true));
    let keys = |out: &str| -> Vec<String> {
        let v: serde_json::Value =
            serde_json::from_str(out).unwrap_or_else(|e| panic!("{e}: {out}"));
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    for json in [false, true] {
        for cmd in [
            &["task", "new", "T"][..],
            &["start", "X"],
            &["start", "Y", "--task", "t-0001"],
        ] {
            let mut args = cmd.to_vec();
            if json {
                args.push("--json");
            }
            let (ok, out_e, err) = cli(&empty, &args);
            assert!(ok && err.contains(warn), "{args:?}: {err}");
            let (ok, out_f, err_f) = cli(&full, &args);
            assert!(ok && !err_f.contains("warning"), "{args:?}: {err_f}");
            if json {
                assert_eq!(keys(&out_e), keys(&out_f), "{args:?}");
            }
        }
    }
    let mode1 = tmp();
    let (ok, _, err) = cli(&mode1, &["start", "Z"]);
    assert!(ok && !err.contains("warning"), "{err}");
}

/// One runner per hub: while a process holds the hub's runner lock, a second lock fails and
/// `dtech-aidlc hub run` refuses instead of spawning sessions for the same queue.
#[cfg(unix)]
#[test]
fn hub_run_refuses_a_locked_hub() {
    use dtech_aidlc_core::runner_loop;
    let (home, a, _) = two_hubs();
    let held = runner_loop::lock(&a).unwrap();
    assert!(runner_loop::lock(&a).is_err());
    let (ok, _, err) = cli_as_tester(&a, &home, &["hub", "run", "--hub", "a"]);
    assert!(
        !ok && err.contains("another process already runs this hub's queue"),
        "{err}"
    );
    // Not re-locked after drop: a parallel test's fork can hold the descriptor until its exec.
    drop(held);
}

/// AC14: the images of a chat and a task are nowhere in the hub's folder.
#[cfg(unix)]
#[test]
fn images_never_appear_in_hub_git() {
    use dtech_aidlc_core::{assistant, images};
    let dir = tmp();
    let hub = dir.join("hub");
    dtech_aidlc_core::hub::init(&dir.join("home"), &hub, Some("Hub")).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&hub)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-q"]);
    let status = || git(&["status", "--porcelain", "--ignored", "-uall"]);
    let before = status();

    let task = common::task_with_image(&hub, "T");
    images::store_draft(&hub, "draft.png", &common::png(5), 1).unwrap();
    assistant::new_chat(&hub, "C", 1).unwrap();

    assert_eq!(status(), before);
    let stored = images::of_task(&hub, &task).unwrap()[0].path(&hub).unwrap();
    assert!(stored.is_file() && !stored.starts_with(&hub));
}

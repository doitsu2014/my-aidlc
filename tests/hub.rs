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
    hub::set_workflow(&root, &w).unwrap();
    root
}

fn state_bytes(root: &Path, id: &str) -> Vec<u8> {
    std::fs::read(intent::intent_dir(root, id).join("state.json")).unwrap()
}

/// An intent at Design `ready`; returns `(id, revision)`.
fn at_design_ready(root: &Path) -> (String, String) {
    let id = intent::start(root, "cli", "hub intent", None).unwrap()["id"].as_str().unwrap().to_owned();
    pass_stage(root, &id, "plan");
    write_artifact(root, &id, "design");
    intent::report(root, "cli", Some(&id), "design").unwrap();
    let rev = intent::next(root, "cli", Some(&id)).unwrap()["revision"].as_str().unwrap().to_owned();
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
        assert!(err.contains("needs a human decision (gate policy human)"), "{err}");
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
    assert_eq!((e["status"].clone(), e["policy"].clone()), (json!("approved"), json!("delegated")));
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
    std::fs::write(&spec, std::fs::read_to_string(&spec).unwrap() + "\nedited\n").unwrap();
    let before = state_bytes(&root, &id);
    let (ok, _, err) = cli(&root, &["approve", &id, "design", "--revision", &r1]);
    assert!(!ok);
    assert!(err.contains("the artifact changed since this revision"), "{err}");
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
    assert_eq!(keys(&out), ["action", "id", "next", "revision", "stage", "status"]);
    let (ok, out, err) = cli(&root, &["reject", &id, "design", "--note", "redo", "--json"]);
    assert!(ok, "{err}");
    assert_eq!(keys(&out), ["action", "id", "reset", "revision", "stage", "status"]);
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

fn task_file(root: &Path, id: &str) -> serde_json::Value {
    serde_json::from_str(&read(root, &format!(".dtech-aidlc/tasks/{id}/task.json"))).unwrap()
}

#[test]
fn task_new_list_show() {
    let root = hub_with_repos();
    ok_json(&root, &["task", "new", "Refunds", "--hints", "payments-api"]);
    assert_eq!(
        task_file(&root, "t-0001"),
        json!({"id":"t-0001","title":"Refunds","description":"","status":"New","repo_hints":["payments-api"],"intents":[]})
    );
    let sub = root.join("a").join("b");
    std::fs::create_dir_all(&sub).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(["task", "new", "Ledger", "--description", "d", "--json"])
        .current_dir(&sub)
        .env("DTECH_AIDLC_HOME", test_home(&root))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(task_file(&root, "t-0002")["description"], "d");
    let list = ok_json(&root, &["task", "list"]);
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["t-0001", "t-0002"]);
    assert_eq!(list[0]["suggest_done"], false);
    let show = ok_json(&root, &["task", "show", "t-0001"]);
    assert_eq!((show["title"].clone(), show["status"].clone()), (json!("Refunds"), json!("New")));
    let (ok, _, err) = cli(&root, &["task", "new", ""]);
    assert!(!ok && err.contains("a title is required"), "{err}");
    let (ok, _, err) = cli(&root, &["task", "new", "X", "--hints", "nope"]);
    assert!(!ok && err.contains("nope") && err.contains("repos.json"), "{err}");
    assert!(!root.join(".dtech-aidlc/tasks/t-0003").exists());
    let outside = tmp();
    let (ok, _, err) = cli(&outside, &["task", "list"]);
    assert!(!ok && err.contains("not a hub"), "{err}");
}

#[test]
fn start_under_task() {
    let root = hub_with_repos();
    ok_json(&root, &["task", "new", "Refunds", "--hints", "payments-api"]);
    let id = ok_json(&root, &["start", "Refund API", "--task", "t-0001"])["id"].as_str().unwrap().to_owned();
    let st = state(&root, &id);
    assert_eq!((st["task"].clone(), st["repo_hints"].clone(), st["repos"].clone()), (json!("t-0001"), json!(["payments-api"]), json!([])));
    let t = task_file(&root, "t-0001");
    assert_eq!((t["status"].clone(), t["intents"].clone()), (json!("Active"), json!([id])));
    let other = ok_json(&root, &["start", "Ledger entries", "--task", "t-0001", "--hints", "ledger"])["id"].as_str().unwrap().to_owned();
    assert_eq!(state(&root, &other)["repo_hints"], json!(["ledger"]));
    assert_eq!(ok_json(&root, &["status", &id])["task"], "t-0001");
    let plain = ok_json(&root, &["start", "Plain"])["id"].as_str().unwrap().to_owned();
    let st = state(&root, &plain);
    assert!(["task", "repo_hints", "repos"].iter().all(|k| st.get(k).is_none()));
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
    let a = ok_json(&root, &["start", "One", "--task", "t-0001"])["id"].as_str().unwrap().to_owned();
    let b = ok_json(&root, &["start", "Two", "--task", "t-0001"])["id"].as_str().unwrap().to_owned();
    for s in ["plan", "design", "build", "test"] {
        pass_stage(&root, &a, s);
    }
    for s in ["deploy", "maintain"] {
        ok_json(&root, &["skip", &a, s, "--reason", "not needed"]);
    }
    for s in ["plan", "design", "build"] {
        pass_stage(&root, &b, s);
    }
    assert_eq!(ok_json(&root, &["task", "show", "t-0001"])["suggest_done"], false);
    ok_json(&root, &["close", &b, "--reason", "dropped"]);
    let list = ok_json(&root, &["task", "list"]);
    assert_eq!((list[0]["suggest_done"].clone(), list[0]["status"].clone()), (json!(true), json!("Active")));
    assert_eq!(ok_json(&root, &["task", "done", "t-0001"])["status"], "Done");
    assert_eq!(task_file(&root, "t-0001")["status"], "Done");
    assert_eq!(ok_json(&root, &["task", "done", "t-0001"])["status"], "Done");

    ok_json(&root, &["task", "new", "Only closed"]);
    let c = ok_json(&root, &["start", "Three", "--task", "t-0002"])["id"].as_str().unwrap().to_owned();
    ok_json(&root, &["close", &c, "--reason", "dropped"]);
    assert_eq!(ok_json(&root, &["task", "show", "t-0002"])["suggest_done"], false);
}

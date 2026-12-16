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

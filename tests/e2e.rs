//! The whole loop through the CLI binary, and again through MCP: same resulting state.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const STAGES: [&str; 6] = ["plan", "design", "build", "test", "deploy", "maintain"];

/// The parts of state.json that must match: stage, statuses, history actions.
fn shape(root: &Path, id: &str) -> Value {
    let st = state(root, id);
    let statuses: Vec<Value> = STAGES.iter().map(|s| st["stages"][s]["status"].clone()).collect();
    let actions: Vec<Value> = st["history"].as_array().unwrap().iter().map(|h| json!([h["action"], h["stage"]])).collect();
    json!({"stage": st["stage"], "statuses": statuses, "actions": actions})
}

#[test]
fn loop_via_cli_and_via_mcp_end_in_the_same_state() {
    let cli_root = tmp();
    let (ok, out, err) = cli(&cli_root, &["start", "E2E", "loop", "--json"]);
    assert!(ok, "{err}");
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"].as_str().unwrap().into();
    for s in STAGES {
        let (ok, out, _) = cli(&cli_root, &["next", &id]);
        assert!(ok && out.contains(&format!("stage: {s}")), "{out}");
        write_artifact(&cli_root, &id, s);
        assert!(cli(&cli_root, &["report", &id, s]).0);
        let (ok, out, err) = cli(&cli_root, &["approve", &id, s]);
        assert!(ok, "{err}");
        assert!(out.contains("→"), "{out}");
    }

    let mcp_root = tmp();
    mcp(&mcp_root, &[init(), call(1, "start", json!({"title": "E2E loop"}))]);
    for s in STAGES {
        let r = mcp(&mcp_root, &[init(), call(1, "next", json!({"id": id}))]);
        assert_eq!(r[1]["result"]["structuredContent"]["stage"], s);
        write_artifact(&mcp_root, &id, s);
        let r = mcp(&mcp_root, &[init(), call(2, "report", json!({"id": id, "stage": s}))]);
        assert_eq!(r[1]["result"]["isError"], false, "{r:?}");
        assert!(cli(&mcp_root, &["approve", &id, s]).0); // gates stay on the CLI
    }

    assert_eq!(shape(&cli_root, &id), shape(&mcp_root, &id));
    assert_eq!(state(&cli_root, &id)["stage"], "done");
    let (_, out, _) = cli(&cli_root, &["status"]);
    assert!(out.contains(&id) && out.contains("done"), "{out}");
}

#[test]
fn cli_errors_go_to_stderr_with_a_nonzero_exit() {
    let root = tmp();
    let (ok, _, err) = cli(&root, &["approve", "nope", "plan"]);
    assert!(!ok && err.contains("no intent nope"), "{err}");
    let (ok, _, err) = cli(&root, &["reject", "x", "plan"]);
    assert!(!ok && err.contains("--note"), "{err}");
    let (ok, _, err) = cli(&root, &["start", "x", "--note", "y"]);
    assert!(!ok && err.contains("does not apply"), "{err}");
    let (ok, out, _) = cli(&root, &["help"]);
    assert!(ok && out.contains("Gates (people only)"));
}

#[test]
fn install_then_config_via_cli() {
    let root = tmp();
    assert!(cli(&root, &["install"]).0);
    let (ok, _, err) = cli(&root, &["config", "model", "dtech-aidlc-operator", "haiku"]);
    assert!(ok, "{err}");
    assert!(read(&root, ".claude/agents/dtech-aidlc-operator.md").contains("\nmodel: haiku\n"));
    let (_, out, _) = cli(&root, &["config", "model"]);
    assert!(out.contains("dtech-aidlc-operator") && out.contains("haiku"), "{out}");
}

#[test]
fn decide_and_back_through_the_cli() {
    let root = tmp();
    let (_, out, _) = cli(&root, &["start", "decide", "flow", "--json"]);
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"].as_str().unwrap().into();
    for s in ["plan", "design"] {
        write_artifact(&root, &id, s);
        assert!(cli(&root, &["report", &id, s]).0);
        let (ok, _, err) = cli(&root, &["decide", &id, "approve", s]);
        assert!(ok, "{err}");
    }
    assert_eq!(state(&root, &id)["history"][2]["via"], "ask");
    let (ok, _, err) = cli(&root, &["back", &id, "design"]);
    assert!(!ok && err.contains("--note"), "{err}");
    let (ok, _, err) = cli(&root, &["back", &id, "design", "--note", "spec gap"]);
    assert!(ok, "{err}");
    assert_eq!(state(&root, &id)["stage"], "design");
    let (ok, _, err) = cli(&root, &["decide", &id, "frob", "design"]);
    assert!(!ok && err.contains("plan-accept"), "{err}");
    let (ok, _, err) = cli(&root, &["decide", &id, "reject", "design"]);
    assert!(!ok && err.contains("note"), "{err}");
    let (ok, _, err) = cli(&root, &["decide", &id, "close", "--note", "done"]);
    assert!(ok, "{err}");
    assert_eq!(state(&root, &id)["stage"], "closed");
    let (_, out, _) = cli(&root, &["help"]);
    assert!(out.contains("back ") && out.contains("decide"));
}

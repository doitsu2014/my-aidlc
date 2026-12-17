//! The whole loop through the CLI binary, and again through MCP: same resulting state.
mod common;
use common::*;
use dtech_aidlc_core::intent;
use serde_json::{json, Value};
use std::path::Path;

const STAGES: [&str; 6] = ["plan", "design", "build", "test", "deploy", "maintain"];

/// The parts of state.json that must match: stage, statuses, history actions.
fn shape(root: &Path, id: &str) -> Value {
    let st = state(root, id);
    let statuses: Vec<Value> = STAGES
        .iter()
        .map(|s| st["stages"][s]["status"].clone())
        .collect();
    let actions: Vec<Value> = st["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| json!([h["action"], h["stage"]]))
        .collect();
    json!({"stage": st["stage"], "statuses": statuses, "actions": actions})
}

// Simulates artifacts and human CLI decisions; this does not execute the model-driven command.
#[test]
fn human_decisions_through_test_leave_later_work_unstarted() {
    let root = tmp();
    let (ok, out, err) = cli(&root, &["start", "Test boundary", "--json"]);
    assert!(ok, "{err}");
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .into();
    for stage in ["plan", "design", "build", "test"] {
        let brief: Value = serde_json::from_str(&cli(&root, &["next", &id, "--json"]).1).unwrap();
        assert_eq!(brief["stage"], stage);
        write_artifact(&root, &id, stage);
        if stage == "build" {
            assert!(cli(&root, &["decide", &id, "plan-accept"]).0);
            assert_eq!(state(&root, &id)["stage"], "build");
        }
        assert!(cli(&root, &["report", &id, stage]).0);
        assert_eq!(
            serde_json::from_str::<Value>(&cli(&root, &["next", &id, "--json"]).1).unwrap()
                ["status"],
            "ready"
        );
        assert!(cli(&root, &["approve", &id, stage]).0);
    }
    let st = state(&root, &id);
    assert_eq!(st["stage"], "deploy");
    assert_eq!(st["stages"]["deploy"]["status"], "pending");
    assert!(!intent::intent_dir(&root, &id).join("review.md").exists());
    assert!(!intent::intent_dir(&root, &id).join("maintain.md").exists());
}

#[test]
fn loop_via_cli_and_via_mcp_end_in_the_same_state() {
    let cli_root = tmp();
    let (ok, out, err) = cli(&cli_root, &["start", "E2E", "loop", "--json"]);
    assert!(ok, "{err}");
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .into();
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
    mcp(
        &mcp_root,
        &[init(), call(1, "start", json!({"title": "E2E loop"}))],
    );
    for s in STAGES {
        let r = mcp(&mcp_root, &[init(), call(1, "next", json!({"id": id}))]);
        assert_eq!(r[1]["result"]["structuredContent"]["stage"], s);
        write_artifact(&mcp_root, &id, s);
        let r = mcp(
            &mcp_root,
            &[init(), call(2, "report", json!({"id": id, "stage": s}))],
        );
        assert_eq!(r[1]["result"]["isError"], false, "{r:?}");
        assert!(cli(&mcp_root, &["approve", &id, s]).0); // gates stay on the CLI
    }

    assert_eq!(shape(&cli_root, &id), shape(&mcp_root, &id));
    assert_eq!(state(&cli_root, &id)["stage"], "done");
    let (_, out, _) = cli(&cli_root, &["status"]);
    assert!(out.contains(&id) && out.contains("done"), "{out}");
}

#[test]
fn project_designer_extensions_produce_grounded_mockup_contract_in_isolation() {
    let root = tmp();
    let other = tmp();
    let agent = "When useful, create mockups/design-preview.html under this intent directory; never overwrite. Use local-only HTML and illustrative data. In `## Screen designs`, map every screen and interaction to requirement IDs and system paths, or explicitly state when evidence is missing.";
    std::fs::create_dir_all(root.join(".dtech-aidlc/agents")).unwrap();
    std::fs::create_dir_all(root.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(
        root.join(".dtech-aidlc/agents/dtech-aidlc-designer.md"),
        agent,
    )
    .unwrap();
    std::fs::write(
        root.join(".dtech-aidlc/templates/design.md"),
        "## Screen designs\nMap each screen to requirements and system paths or identify missing evidence.\n",
    )
    .unwrap();
    let (ok, out, err) = cli(&root, &["start", "Mockup example", "--json"]);
    assert!(ok, "{err}");
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .into();
    // Advance to design so the opt-in example is exercised at its intended stage.
    write_artifact(&root, &id, "plan");
    assert!(cli(&root, &["report", &id, "plan"]).0);
    assert!(cli(&root, &["approve", &id, "plan"]).0);
    let (ok, brief, err) = cli(&root, &["next", &id, "--json"]);
    assert!(ok, "{err}");
    let brief: Value = serde_json::from_str(&brief).unwrap();
    assert!(brief["headings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h == "Screen designs"));
    assert_eq!(
        brief["agent_extension"],
        ".dtech-aidlc/agents/dtech-aidlc-designer.md"
    );
    assert!(
        !cli(&other, &["next", &id]).0,
        "other project must not see this intent or its extensions"
    );

    let artifact = "# Design\n\n## Requirements\nR1: display status.\n\n## Design\nDesign overview.\n\n## Diagrams\nNo diagrams.\n\n## Acceptance criteria\nStatus is displayed.\n\n## Risks\nEvidence may be incomplete.\n\n## Skills applied\nNone.\n\n## Screen designs\n- Status screen — requirement R1; system evidence: `src/status.rs`. [Preview](mockups/design-preview.html)\n- Export interaction — requirement R2; system evidence missing. [Preview](mockups/design-preview.html)\n";
    let dir = intent::intent_dir(&root, &id);
    std::fs::create_dir_all(dir.join("mockups")).unwrap();
    std::fs::write(dir.join("spec.md"), artifact).unwrap();
    std::fs::write(
        dir.join("mockups/design-preview.html"),
        "<!doctype html><meta charset=\"utf-8\"><title>Illustrative status</title><h1>Example status</h1><p>Illustrative data only</p>",
    )
    .unwrap();
    let spec = read(&root, &format!(".dtech-aidlc/intents/{id}/spec.md"));
    assert!(spec.contains("[Preview](mockups/design-preview.html)"));
    assert!(spec.contains("requirement R1") && spec.contains("src/status.rs"));
    assert!(spec.contains("requirement R2") && spec.contains("evidence missing"));
    assert!(read(
        &root,
        &format!(".dtech-aidlc/intents/{id}/mockups/design-preview.html")
    )
    .contains("Illustrative data only"));
    let (ok, _, err) = cli(&root, &["report", &id, "design"]);
    assert!(ok, "{err}");

    assert!(cli(&root, &["install"]).0);
    assert!(read(&root, ".claude/agents/dtech-aidlc-designer.md").contains("designer"));
    assert!(!root.join(".claude/agents/designer.md").exists());
    assert!(!other.join(".dtech-aidlc/intents").exists());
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
    assert!(
        out.contains("dtech-aidlc-operator") && out.contains("haiku"),
        "{out}"
    );
}

#[test]
fn decide_and_back_through_the_cli() {
    let root = tmp();
    let (_, out, _) = cli(&root, &["start", "decide", "flow", "--json"]);
    let id: String = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .into();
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

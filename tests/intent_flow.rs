//! State machine: start, next, report, approve, reject, skip, parent links.
mod common;
use common::*;
use dtech_aidlc_core::intent;

#[test]
fn interruption_and_human_gates_remain_observable() {
    let root = tmp();
    let id = intent::start(&root, "cli", "resume safely", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(intent::report(&root, "cli", Some(&id), "plan").is_err());
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["stage"],
        "plan"
    );
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["status"],
        "ready"
    );
    assert!(intent::approve(&root, &id, "design", None).is_err());
    intent::approve(&root, &id, "plan", None).unwrap();
    let resumed = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(resumed["stage"], "design");
    assert_eq!(state(&root, &id)["stages"]["plan"]["status"], "approved");
}

#[test]
fn agent_review_is_revision_bound_attributed_and_rejects_stale_evidence() {
    let root = tmp();
    let id = intent::start(&root, "cli", "agent review", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    let revision = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(intent::agent_review(&root, &id, "plan", "approve", "missing", None).is_err());
    std::fs::write(
        intent::intent_dir(&root, &id).join("intent.md"),
        "changed revision",
    )
    .unwrap();
    assert!(
        intent::agent_review(&root, &id, "plan", "approve", &revision, None)
            .unwrap_err()
            .contains("stale")
    );
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    let revision = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(
        &root,
        &id,
        "plan",
        "approve",
        &revision,
        Some("Reviewed independently"),
    )
    .unwrap();
    let st = state(&root, &id);
    assert_eq!(st["stages"]["plan"]["status"], "approved");
    assert_eq!(st["stages"]["plan"]["via"], "agent-review");
    assert_eq!(st["stages"]["plan"]["by"], "delegated-agent-reviewer");
    assert_eq!(st["stages"]["plan"]["revision"], revision);
    assert_eq!(st["stages"]["plan"]["identity_authenticated"], false);
    assert_eq!(
        st["history"].as_array().unwrap().last().unwrap()["via"],
        "agent-review"
    );
}

#[test]
fn build_plan_accept_requires_current_reported_revision() {
    let root = tmp();
    let id = intent::start(&root, "cli", "plan acceptance", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    let r = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(&root, &id, "plan", "approve", &r, None).unwrap();
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    let r = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(&root, &id, "design", "approve", &r, None).unwrap();
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["stage"],
        "build"
    );
    write_artifact(&root, &id, "build");
    assert!(intent::agent_review(&root, &id, "build", "plan-accept", "", None).is_err());
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    let revision = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::write(
        intent::intent_dir(&root, &id).join("plan.md"),
        "updated plan",
    )
    .unwrap();
    assert!(
        intent::agent_review(&root, &id, "build", "plan-accept", &revision, None)
            .unwrap_err()
            .contains("stale")
    );
}

#[test]
fn build_gate_evidence_covers_plan_and_repository_implementation_revision() {
    let root = tmp();
    let run = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "test@example.invalid"]);
    run(&["config", "user.name", "Test"]);
    std::fs::write(root.join("src.rs"), "baseline\n").unwrap();
    run(&["add", "src.rs"]);
    run(&["commit", "-qm", "baseline"]);

    let id = intent::start(&root, "cli", "implementation review", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    let rev = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(&root, &id, "plan", "approve", &rev, None).unwrap();
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    let rev = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(&root, &id, "design", "approve", &rev, None).unwrap();
    write_artifact(&root, &id, "build");
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    let plan_revision = intent::next(&root, "cli", Some(&id)).unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        intent::agent_review(&root, &id, "build", "approve", &plan_revision, None)
            .unwrap_err()
            .contains("not complete")
    );
    intent::agent_review(&root, &id, "build", "plan-accept", &plan_revision, None).unwrap();
    // Pass 2 is due: the brief says so, not "ready for review", so a respawned session does not
    // review and plan-accept the same plan again.
    let pass2 = intent::next(&root, "cli", Some(&id)).unwrap()["action"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        pass2.contains("Run Build pass 2")
            && pass2.contains(&plan_revision)
            && !pass2.contains("ready for review"),
        "{pass2}"
    );
    std::fs::write(root.join("src.rs"), "implemented\n").unwrap();
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    let report = intent::next(&root, "cli", Some(&id)).unwrap();
    assert!(report["action"]
        .as_str()
        .unwrap()
        .contains("ready for review"));
    let combined = report["review_revision"].as_str().unwrap().to_owned();
    assert!(combined.starts_with("build:"));
    assert_ne!(combined, plan_revision);
    assert!(
        intent::agent_review(&root, &id, "build", "approve", &plan_revision, None)
            .unwrap_err()
            .contains("stale")
    );
    std::fs::write(root.join("src.rs"), "post-report change\n").unwrap();
    assert!(
        intent::agent_review(&root, &id, "build", "approve", &combined, None)
            .unwrap_err()
            .contains("stale")
    );
    // Revising the plan after acceptance drops acceptance until the new plan is accepted again.
    std::fs::write(
        intent::intent_dir(&root, &id).join("plan.md"),
        std::fs::read_to_string(intent::intent_dir(&root, &id).join("plan.md")).unwrap()
            + "\nrevised step\n",
    )
    .unwrap();
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    let revised = intent::next(&root, "cli", Some(&id)).unwrap()["review_revision"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(revised.starts_with("plan:"));
    assert!(
        intent::agent_review(&root, &id, "build", "approve", &revised, None)
            .unwrap_err()
            .contains("not complete")
    );
    intent::agent_review(&root, &id, "build", "plan-accept", &revised, None).unwrap();
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    let current_brief = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(current_brief["stage"], "build");
    let current = current_brief["review_revision"]
        .as_str()
        .unwrap()
        .to_owned();
    intent::agent_review(
        &root,
        &id,
        "build",
        "approve",
        &current,
        Some("Reviewed code and plan"),
    )
    .unwrap();
    assert_eq!(state(&root, &id)["stages"]["build"]["revision"], current);
    let history = state(&root, &id)["history"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(history["action"], "approve");
    assert_eq!(history["revision"], current);
    std::fs::write(root.join("src.rs"), "post-review change\n").unwrap();
    assert!(intent::agent_review(&root, &id, "build", "approve", &current, None).is_err());
}

#[test]
fn extensions_are_project_scoped_and_report_reads_them_fresh() {
    let root = tmp();
    let id = intent::start(&root, "cli", "extension", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::create_dir_all(root.join(".dtech-aidlc/agents")).unwrap();
    std::fs::create_dir_all(root.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(
        root.join(".dtech-aidlc/agents/dtech-aidlc-planner.md"),
        "knowledge",
    )
    .unwrap();
    std::fs::write(
        root.join(".dtech-aidlc/templates/plan.md"),
        "## Extra\nGuidance",
    )
    .unwrap();
    let b = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(
        b["agent_extension"],
        ".dtech-aidlc/agents/dtech-aidlc-planner.md"
    );
    assert!(b["inputs"].as_array().unwrap().contains(&serde_json::json!(
        ".dtech-aidlc/agents/dtech-aidlc-planner.md"
    )));
    assert!(b["template"].as_str().unwrap().contains("## Extra"));
    assert_eq!(b["headings"][5], "Extra");
    let p = intent::intent_dir(&root, &id).join("intent.md");
    std::fs::write(
        &p,
        format!("{}\n## Extra\nContent", b["template"].as_str().unwrap()),
    )
    .unwrap();
    std::fs::write(
        root.join(".dtech-aidlc/templates/plan.md"),
        "## New\nGuidance",
    )
    .unwrap();
    assert!(intent::report(&root, "cli", Some(&id), "plan")
        .unwrap_err()
        .contains("New"));
}

#[test]
fn extension_file_errors_are_visible() {
    let root = tmp();
    let id = intent::start(&root, "cli", "bad extension", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let dir = root.join(".dtech-aidlc/agents");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dtech-aidlc-planner.md");
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(intent::next(&root, "cli", Some(&id))
        .unwrap_err()
        .contains("not valid UTF-8"));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(intent::next(&root, "cli", Some(&id))
        .unwrap_err()
        .contains("cannot read"));
}

#[cfg(unix)]
#[test]
fn escaping_extension_symlink_is_rejected() {
    use std::os::unix::fs::symlink;
    let root = tmp();
    let id = intent::start(&root, "cli", "escaping symlink", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let outside = tmp();
    let target = outside.join("knowledge.md");
    std::fs::write(&target, "outside").unwrap();
    let dir = root.join(".dtech-aidlc/agents");
    std::fs::create_dir_all(&dir).unwrap();
    symlink(&target, dir.join("dtech-aidlc-planner.md")).unwrap();
    assert!(intent::next(&root, "cli", Some(&id))
        .unwrap_err()
        .contains("escapes project root"));
}

#[test]
fn all_six_stages_compose_their_matching_extension() {
    let root = tmp();
    let id = intent::start(&root, "cli", "six stage extensions", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let stages = ["plan", "design", "build", "test", "deploy", "maintain"];
    let agents = [
        "planner", "designer", "builder", "tester", "releaser", "operator",
    ];
    for (index, stage) in stages.iter().enumerate() {
        let agent_path = format!(".dtech-aidlc/agents/dtech-aidlc-{}.md", agents[index]);
        let template_path = root.join(format!(".dtech-aidlc/templates/{stage}.md"));
        std::fs::create_dir_all(template_path.parent().unwrap()).unwrap();
        std::fs::write(template_path, format!("## Addition {stage}\nGuidance")).unwrap();
        let agent_file = root.join(&agent_path);
        std::fs::create_dir_all(agent_file.parent().unwrap()).unwrap();
        std::fs::write(&agent_file, "knowledge").unwrap();
        let brief = intent::next(&root, "cli", Some(&id)).unwrap();
        assert_eq!(brief["stage"], *stage);
        assert_eq!(brief["agent_extension"], agent_path);
        assert!(brief["inputs"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(agent_path)));
        assert_eq!(
            brief["headings"].as_array().unwrap().last().unwrap(),
            &format!("Addition {stage}")
        );
        let content: String = brief["headings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| format!("\n## {}\ncontent", h.as_str().unwrap()))
            .collect();
        let artifact = match *stage {
            "plan" => "intent.md",
            "design" => "spec.md",
            "build" => "plan.md",
            "test" => "test-report.md",
            "deploy" => "review.md",
            _ => "maintain.md",
        };
        std::fs::write(intent::intent_dir(&root, &id).join(artifact), content).unwrap();
        intent::report(&root, "cli", Some(&id), stage).unwrap();
        if index < stages.len() - 1 {
            intent::approve(&root, &id, stage, None).unwrap();
        }
    }
}

const GOLDEN_NEXT: &str = r##"{
  "id": "golden-one",
  "title": "Golden one",
  "stage": "design",
  "status": "pending",
  "agent": "dtech-aidlc-designer",
  "model": "opus",
  "model_source": "default",
  "command": "/dtech-aidlc-design",
  "inputs": [
    ".dtech-aidlc/intents/golden-one/intent.md",
    ".dtech-aidlc/agents/dtech-aidlc-designer.md"
  ],
  "output": ".dtech-aidlc/intents/golden-one/spec.md",
  "revision": null,
  "review_revision": null,
  "headings": [
    "Requirements",
    "Design",
    "Diagrams",
    "Acceptance criteria",
    "Risks",
    "Skills applied",
    "Rollout"
  ],
  "agent_extension": ".dtech-aidlc/agents/dtech-aidlc-designer.md",
  "note": null,
  "stale": [],
  "template": "# Spec: Golden one\n\n## Requirements\n<!-- R1, R2, ... Each traces to the intent's Problem or Outcome. -->\n\n## Design\n<!-- Modules, files, interfaces, data changes. Fit the existing code. -->\n\n## Diagrams\n<!-- Mermaid code blocks. A flowchart for actors and goals (Mermaid has no use case diagram);\n     sequence for each new or changed flow. Add class / ER / state only when the design changes them.\n     If none fit, write \"none\" and why. -->\n\n## Acceptance criteria\n<!-- AC1 (R1): Given / When / Then, or command + expected result. -->\n\n## Risks\n<!-- Security, data, compatibility. Mark regulated / critical items. -->\n\n## Skills applied\n<!-- Skill names (and versions if known), or \"none\". -->\n\n## Rollout\nHow it ships.\n",
  "action": "Run /dtech-aidlc-design golden-one: the dtech-aidlc-designer subagent writes .dtech-aidlc/intents/golden-one/spec.md, then call report for golden-one design."
}
"##;
const GOLDEN_NEXT_BAD: &str = r##"dtech-aidlc: extension is not valid UTF-8: .dtech-aidlc/agents/dtech-aidlc-designer.md
"##;
const GOLDEN_REPORT_BAD: &str = r##"dtech-aidlc: template extension has content before its first ## heading
"##;

/// P2d AC9: the Mode 1 extension brief and errors, captured on 2.17.0 (before `core::extension`
/// existed) through the binary. The resolver must keep them byte-identical.
#[test]
fn mode1_extension_golden() {
    let root = tmp();
    let (ok, _, err) = cli(&root, &["start", "Golden one"]);
    assert!(ok, "{err}");
    let id = "golden-one";
    pass_stage(&root, id, "plan");
    let ext = root.join(".dtech-aidlc");
    std::fs::create_dir_all(ext.join("agents")).unwrap();
    std::fs::create_dir_all(ext.join("templates")).unwrap();
    let agent = ext.join("agents/dtech-aidlc-designer.md");
    let template = ext.join("templates/design.md");
    std::fs::write(&agent, "Prefer tables.\n").unwrap();
    std::fs::write(&template, "## Rollout\nHow it ships.\n").unwrap();
    let shown = |t: &str| t.replace(&root.display().to_string(), "<ROOT>");
    let spec = || {
        let s = dtech_aidlc_core::stages::get("design").unwrap();
        let mut text = "# design\n".to_owned();
        for h in s.headings().iter().copied().chain(["Rollout"]) {
            text += &format!("\n## {h}\nContent for {h}.\n");
        }
        std::fs::write(intent::intent_dir(&root, id).join("spec.md"), text).unwrap();
    };
    let no_extensions_key = |root: &std::path::Path| {
        let text =
            std::fs::read_to_string(intent::intent_dir(root, id).join("state.json")).unwrap();
        assert!(!text.contains("\"extensions\""), "{text}");
    };
    // 1. Both files valid: the brief.
    let (ok, out, err) = cli(&root, &["next", id, "--json"]);
    assert!(ok, "{err}");
    assert_eq!(shown(&out), GOLDEN_NEXT);
    // 2. Both files bad: `next` shows the agent error only, `report` the template error only.
    std::fs::write(&agent, [0xff, 0xfe]).unwrap();
    std::fs::write(&template, "preamble\n## Rollout\nx\n").unwrap();
    let (ok, _, err) = cli(&root, &["next", id, "--json"]);
    assert!(!ok);
    assert_eq!(shown(&err), GOLDEN_NEXT_BAD);
    spec();
    let (ok, _, err) = cli(&root, &["report", id, "design"]);
    assert!(!ok);
    assert_eq!(shown(&err), GOLDEN_REPORT_BAD);
    // 3. Only the agent file bad: `report` reads only the template and succeeds.
    std::fs::write(&template, "## Rollout\nHow it ships.\n").unwrap();
    let (ok, _, err) = cli(&root, &["report", id, "design"]);
    assert!(ok, "{err}");
    let st = state(&root, id);
    assert!(st["stages"]["design"].get("extensions").is_none(), "{st}");
    // 4. Both valid: no `extensions` key anywhere in state.json.
    std::fs::write(&agent, "Prefer tables.\n").unwrap();
    let (ok, _, err) = cli(&root, &["report", id, "design"]);
    assert!(ok, "{err}");
    no_extensions_key(&root);
}

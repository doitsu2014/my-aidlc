//! State machine: start, next, report, approve, reject, skip, parent links.
mod common;
use common::*;
use dtech_aidlc::intent;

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
    assert!(b["template"].as_str().unwrap().contains("## Extra"));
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
fn start_creates_a_flat_intent_at_plan() {
    let root = tmp();
    let r = intent::start(&root, "cli", "Thêm phân trang cho API", None).unwrap();
    let id = r["id"].as_str().unwrap();
    assert_eq!(id, "them-phan-trang-cho-api");
    let st = state(&root, id);
    assert_eq!(st["stage"], "plan");
    for s in ["plan", "design", "build", "test", "deploy", "maintain"] {
        assert_eq!(st["stages"][s]["status"], "pending", "{s}");
    }
    // the same title again gets a new id
    let r2 = intent::start(&root, "cli", "Thêm phân trang cho API", None).unwrap();
    assert_eq!(r2["id"], "them-phan-trang-cho-api-2");
}

#[test]
fn full_loop_reaches_done_and_seeds_a_child() {
    let root = tmp();
    let id = intent::start(&root, "cli", "loop", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build", "test", "deploy", "maintain"] {
        assert_eq!(intent::next(&root, "cli", Some(&id)).unwrap()["stage"], s);
        pass_stage(&root, &id, s);
    }
    assert_eq!(state(&root, &id)["stage"], "done");
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["stage"],
        "done"
    );

    let child = intent::start(&root, "cli", "follow up", Some(&id)).unwrap();
    let cid = child["id"].as_str().unwrap();
    assert_eq!(state(&root, cid)["parent"], id.as_str());
    // the parent's maintain.md is an input of the child's plan stage
    let brief = intent::next(&root, "cli", Some(cid)).unwrap();
    let inputs = brief["inputs"].as_array().unwrap();
    assert!(
        inputs
            .iter()
            .any(|i| i.as_str().unwrap().ends_with(&format!("{id}/maintain.md"))),
        "{inputs:?}"
    );
}

#[test]
fn approve_needs_a_reported_artifact_at_the_current_stage() {
    let root = tmp();
    let id = intent::start(&root, "cli", "gate", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let e = intent::approve(&root, &id, "plan", None).unwrap_err();
    assert!(e.contains("reported first"), "{e}");
    let e = intent::approve(&root, &id, "design", None).unwrap_err();
    assert!(e.contains("at stage plan"), "{e}");
    let e = intent::report(&root, "cli", Some(&id), "plan").unwrap_err();
    assert!(e.contains("does not exist"), "{e}");
}

#[test]
fn reject_sends_the_stage_and_every_later_one_back() {
    let root = tmp();
    let id = intent::start(&root, "cli", "rework", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build"] {
        pass_stage(&root, &id, s);
    }
    write_artifact(&root, &id, "test");
    intent::report(&root, "cli", Some(&id), "test").unwrap();

    let r = intent::reject(&root, &id, "design", "missing error cases").unwrap();
    assert_eq!(r["reset"], serde_json::json!(["build", "test"]));
    let st = state(&root, &id);
    assert_eq!(st["stage"], "design");
    assert_eq!(
        st["stages"]["design"]["note"],
        "rejected: missing error cases"
    );
    for s in ["build", "test"] {
        assert_eq!(st["stages"][s]["status"], "pending");
    }
    assert_eq!(st["stages"]["plan"]["status"], "approved");
    // the artifact stays for the agent to revise, and the note reaches the brief
    assert!(intent::intent_dir(&root, &id).join("spec.md").is_file());
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["note"],
        "rejected: missing error cases"
    );
}

#[test]
fn reject_and_skip_validate_their_input() {
    let root = tmp();
    let id = intent::start(&root, "cli", "checks", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(intent::reject(&root, &id, "plan", "  ")
        .unwrap_err()
        .contains("note"));
    assert!(intent::reject(&root, &id, "plan", "x")
        .unwrap_err()
        .contains("nothing to reject"));
    assert!(intent::reject(&root, &id, "deploy", "x")
        .unwrap_err()
        .contains("not reached"));
    assert!(intent::skip(&root, &id, "plan", "")
        .unwrap_err()
        .contains("reason"));
    assert!(intent::skip(&root, &id, "test", "x")
        .unwrap_err()
        .contains("at stage plan"));
    assert!(intent::approve(&root, &id, "nope", None)
        .unwrap_err()
        .contains("unknown stage"));
    assert!(intent::status(&root, Some("../etc"))
        .unwrap_err()
        .contains("invalid intent id"));
}

#[test]
fn skip_moves_on_and_records_the_reason() {
    let root = tmp();
    let id = intent::start(&root, "cli", "hotfix", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    let r = intent::skip(&root, &id, "design", "one-line fix, spec in the intent").unwrap();
    assert_eq!(r["next"], "build");
    let st = state(&root, &id);
    assert_eq!(st["stages"]["design"]["status"], "skipped");
    assert_eq!(
        st["stages"]["design"]["reason"],
        "one-line fix, spec in the intent"
    );
    let actions: Vec<&str> = st["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["start", "report", "approve", "skip"]);
}

#[test]
fn id_is_optional_only_when_one_intent_is_open() {
    let root = tmp();
    assert!(intent::next(&root, "cli", None)
        .unwrap_err()
        .contains("no open intent"));
    let a = intent::start(&root, "cli", "a", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(intent::next(&root, "cli", None).unwrap()["id"], a.as_str());
    intent::start(&root, "cli", "b", None).unwrap();
    assert!(intent::next(&root, "cli", None)
        .unwrap_err()
        .contains("several open intents"));
    assert_eq!(
        intent::status(&root, None).unwrap()["intents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn an_intent_folder_holds_at_most_seven_files() {
    let root = tmp();
    let id = intent::start(&root, "cli", "count", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build", "test", "deploy", "maintain"] {
        pass_stage(&root, &id, s);
    }
    let n = std::fs::read_dir(intent::intent_dir(&root, &id))
        .unwrap()
        .count();
    assert_eq!(n, 7);
}

#[test]
fn close_ends_the_intent_at_any_stage_and_blocks_more_gates() {
    let root = tmp();
    let id = intent::start(&root, "cli", "dropped", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    assert!(intent::close(&root, &id, " ")
        .unwrap_err()
        .contains("reason"));
    let r = intent::close(&root, &id, "no longer needed").unwrap();
    assert_eq!(r["at_stage"], "design");
    let st = state(&root, &id);
    assert_eq!(st["stage"], "closed");
    assert_eq!(st["closed"]["reason"], "no longer needed");
    assert_eq!(st["stages"]["plan"]["status"], "approved"); // stage history stays
    assert_eq!(
        st["history"].as_array().unwrap().last().unwrap()["action"],
        "close"
    );
    assert!(intent::close(&root, &id, "again")
        .unwrap_err()
        .contains("already closed"));
    assert!(intent::reject(&root, &id, "plan", "x")
        .unwrap_err()
        .contains("closed"));
    assert!(intent::skip(&root, &id, "design", "x")
        .unwrap_err()
        .contains("closed"));
    assert_eq!(
        intent::next(&root, "cli", Some(&id)).unwrap()["stage"],
        "closed"
    );
    // a closed intent is not open: next without an id ignores it
    assert!(intent::next(&root, "cli", None)
        .unwrap_err()
        .contains("no open intent"));
    let list = intent::status(&root, None).unwrap();
    assert_eq!(list["intents"][0]["status"], "closed");
}

/// An intent at test with plan.md and test-report.md on disk (build reported, test reported).
fn intent_at_test(root: &std::path::Path, title: &str) -> String {
    let id = intent::start(root, "cli", title, None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design", "build"] {
        pass_stage(root, &id, s);
    }
    write_artifact(root, &id, "test");
    intent::report(root, "cli", Some(&id), "test").unwrap();
    id
}

#[test]
fn back_sends_an_earlier_stage_back() {
    let root = tmp();
    let id = intent::start(&root, "cli", "back", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design"] {
        pass_stage(&root, &id, s);
    }
    assert_eq!(state(&root, &id)["stage"], "build");
    intent::back(&root, &id, "design", "spec misses errors").unwrap();
    let st = state(&root, &id);
    assert_eq!(st["stage"], "design");
    assert_eq!(st["stages"]["design"]["status"], "pending");
    assert_eq!(st["stages"]["design"]["note"], "back: spec misses errors");
    for s in ["build", "test", "deploy", "maintain"] {
        assert_eq!(st["stages"][s]["status"], "pending", "{s}");
    }
    let last = st["history"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["action"], "back");
    assert_eq!(last["stage"], "design");
    assert_eq!(last["note"], "spec misses errors");
    assert_eq!(last["via"], "cli");
}

#[test]
fn back_rejects_bad_input() {
    let root = tmp();
    let id = intent::start(&root, "cli", "bad", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for s in ["plan", "design"] {
        pass_stage(&root, &id, s);
    }
    let fails = |stage: &str, note: &str, want: &str| {
        let before = state(&root, &id);
        let e = intent::back(&root, &id, stage, note).unwrap_err();
        assert!(e.contains(want), "{e}");
        assert_eq!(state(&root, &id), before);
    };
    fails("build", "x", "use reject");
    fails("test", "x", "not reached");
    fails("design", "  ", "needs a note");
    fails("nope", "x", "unknown stage");
    intent::close(&root, &id, "done").unwrap();
    fails("design", "x", "closed");
}

#[test]
fn reject_and_back_mark_the_same_stale_stages() {
    for use_back in [false, true] {
        let root = tmp();
        let id = intent_at_test(&root, "stale");
        // design is approved, so `back` is valid; at test the open stage is test
        if use_back {
            intent::back(&root, &id, "design", "x").unwrap();
        } else {
            intent::reject(&root, &id, "design", "x").unwrap();
        }
        let st = state(&root, &id);
        assert_eq!(st["stages"]["build"]["stale"], true, "back={use_back}");
        assert_eq!(st["stages"]["test"]["stale"], true, "back={use_back}");
        for s in ["design", "deploy", "maintain"] {
            assert!(
                st["stages"][s].get("stale").is_none(),
                "{s} back={use_back}"
            );
        }
        assert_eq!(st["stages"]["build"]["status"], "pending");
    }
}

#[test]
fn next_lists_stale_artifacts_and_report_clears_them() {
    let root = tmp();
    let id = intent_at_test(&root, "stale brief");
    intent::back(&root, &id, "design", "rework").unwrap();
    pass_stage(&root, &id, "design");
    let dir = intent::intent_dir(&root, &id);
    let plan = dtech_aidlc::util::rel(&root, &dir.join("plan.md"));
    let report = dtech_aidlc::util::rel(&root, &dir.join("test-report.md"));

    let b = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(b["stage"], "build");
    let stale: Vec<&str> = b["stale"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(stale, [plan.as_str(), report.as_str()]);
    let action = b["action"].as_str().unwrap();
    assert!(
        action.contains("Stale, rewrite") && action.contains(&plan) && action.contains(&report),
        "{action}"
    );
    let rows = intent::status(&root, Some(&id)).unwrap();
    assert_eq!(rows["stages"][2]["note"], "stale");

    // reporting build clears its mark; the test stage stays stale
    intent::report(&root, "cli", Some(&id), "build").unwrap();
    assert!(state(&root, &id)["stages"]["build"].get("stale").is_none());
    let b = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(b["stale"], serde_json::json!([report]));
    let tail = b["action"]
        .as_str()
        .unwrap()
        .split("Stale,")
        .nth(1)
        .unwrap();
    assert!(tail.contains(&report) && !tail.contains(&plan), "{tail}");
    // a brief with nothing stale has an empty list and no extra sentence
    let id2 = intent::start(&root, "cli", "clean", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = intent::next(&root, "cli", Some(&id2)).unwrap();
    assert_eq!(b["stale"], serde_json::json!([]));
    assert!(!b["action"].as_str().unwrap().contains("Stale"));
}

#[test]
fn decide_runs_gates_with_via_ask_and_typed_gates_keep_via_cli() {
    let root = tmp();
    let id = intent::start(&root, "cli", "decide", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "cli", Some(&id), "plan").unwrap();
    intent::decide(&root, &id, "approve", Some("plan"), None).unwrap();
    pass_stage(&root, &id, "design"); // typed approve
    let st = state(&root, &id);
    assert_eq!(st["stages"]["plan"]["status"], "approved");
    let via = |action: &str, stage: &str| {
        st["history"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| {
                h["action"] == action
                    && h["stage"] == stage
                    && h["via"] != "mcp"
                    && (action != "report")
            })
            .map(|h| h["via"].clone())
    };
    assert_eq!(via("approve", "plan"), Some("ask".into()));
    assert_eq!(via("approve", "design"), Some("cli".into()));

    // other actions, all via ask
    intent::decide(&root, &id, "back", Some("design"), Some("redo")).unwrap();
    assert_eq!(state(&root, &id)["stages"]["design"]["note"], "back: redo");
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    intent::decide(&root, &id, "reject", Some("design"), Some("again")).unwrap();
    intent::decide(&root, &id, "skip", Some("design"), Some("tiny")).unwrap();
    intent::decide(&root, &id, "close", None, Some("stop")).unwrap();
    let st = state(&root, &id);
    assert_eq!(st["stage"], "closed");
    for h in st["history"].as_array().unwrap().iter().skip(5) {
        if ["back", "reject", "skip", "close"].contains(&h["action"].as_str().unwrap()) {
            assert_eq!(h["via"], "ask", "{h}");
        }
    }
}

#[test]
fn decide_rejects_bad_input() {
    let root = tmp();
    let id = intent::start(&root, "cli", "bad decide", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    let before = state(&root, &id);
    let e = intent::decide(&root, &id, "frob", Some("design"), None).unwrap_err();
    for a in ["approve", "reject", "back", "skip", "close", "plan-accept"] {
        assert!(e.contains(a), "{e}");
    }
    assert!(intent::decide(&root, &id, "reject", Some("design"), None)
        .unwrap_err()
        .contains("note"));
    assert!(intent::decide(&root, &id, "reject", None, Some("x"))
        .unwrap_err()
        .contains("needs a stage"));
    assert!(intent::decide(&root, &id, "close", None, None)
        .unwrap_err()
        .contains("reason"));
    assert_eq!(state(&root, &id), before);
}

#[test]
fn plan_accept_is_a_history_entry_only() {
    let root = tmp();
    let id = intent::start(&root, "cli", "plan accept", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    pass_stage(&root, &id, "plan");
    pass_stage(&root, &id, "design");
    // at build with no plan.md
    assert!(intent::decide(&root, &id, "plan-accept", None, None)
        .unwrap_err()
        .contains("plan.md"));
    write_artifact(&root, &id, "build");
    let before = state(&root, &id)["stages"].clone();
    intent::decide(&root, &id, "plan-accept", None, None).unwrap();
    let st = state(&root, &id);
    assert_eq!(st["stages"], before);
    assert_eq!(st["stage"], "build");
    let last = st["history"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (
            last["action"].as_str(),
            last["stage"].as_str(),
            last["via"].as_str()
        ),
        (Some("plan-accept"), Some("build"), Some("ask"))
    );
    // not at build
    let id2 = intent::start(&root, "cli", "early", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(intent::decide(&root, &id2, "plan-accept", None, None)
        .unwrap_err()
        .contains("build"));
}

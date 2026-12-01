//! State machine: start, next, report, approve, reject, skip, parent links.
mod common;
use common::*;
use dtech_aidlc::intent;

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
    let id = intent::start(&root, "cli", "loop", None).unwrap()["id"].as_str().unwrap().to_owned();
    for s in ["plan", "design", "build", "test", "deploy", "maintain"] {
        assert_eq!(intent::next(&root, "cli", Some(&id)).unwrap()["stage"], s);
        pass_stage(&root, &id, s);
    }
    assert_eq!(state(&root, &id)["stage"], "done");
    assert_eq!(intent::next(&root, "cli", Some(&id)).unwrap()["stage"], "done");

    let child = intent::start(&root, "cli", "follow up", Some(&id)).unwrap();
    let cid = child["id"].as_str().unwrap();
    assert_eq!(state(&root, cid)["parent"], id.as_str());
    // the parent's maintain.md is an input of the child's plan stage
    let brief = intent::next(&root, "cli", Some(cid)).unwrap();
    let inputs = brief["inputs"].as_array().unwrap();
    assert!(inputs.iter().any(|i| i.as_str().unwrap().ends_with(&format!("{id}/maintain.md"))), "{inputs:?}");
}

#[test]
fn approve_needs_a_reported_artifact_at_the_current_stage() {
    let root = tmp();
    let id = intent::start(&root, "cli", "gate", None).unwrap()["id"].as_str().unwrap().to_owned();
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
    let id = intent::start(&root, "cli", "rework", None).unwrap()["id"].as_str().unwrap().to_owned();
    for s in ["plan", "design", "build"] {
        pass_stage(&root, &id, s);
    }
    write_artifact(&root, &id, "test");
    intent::report(&root, "cli", Some(&id), "test").unwrap();

    let r = intent::reject(&root, &id, "design", "missing error cases").unwrap();
    assert_eq!(r["reset"], serde_json::json!(["build", "test"]));
    let st = state(&root, &id);
    assert_eq!(st["stage"], "design");
    assert_eq!(st["stages"]["design"]["note"], "rejected: missing error cases");
    for s in ["build", "test"] {
        assert_eq!(st["stages"][s]["status"], "pending");
    }
    assert_eq!(st["stages"]["plan"]["status"], "approved");
    // the artifact stays for the agent to revise, and the note reaches the brief
    assert!(intent::intent_dir(&root, &id).join("spec.md").is_file());
    assert_eq!(intent::next(&root, "cli", Some(&id)).unwrap()["note"], "rejected: missing error cases");
}

#[test]
fn reject_and_skip_validate_their_input() {
    let root = tmp();
    let id = intent::start(&root, "cli", "checks", None).unwrap()["id"].as_str().unwrap().to_owned();
    assert!(intent::reject(&root, &id, "plan", "  ").unwrap_err().contains("note"));
    assert!(intent::reject(&root, &id, "plan", "x").unwrap_err().contains("nothing to reject"));
    assert!(intent::reject(&root, &id, "deploy", "x").unwrap_err().contains("not reached"));
    assert!(intent::skip(&root, &id, "plan", "").unwrap_err().contains("reason"));
    assert!(intent::skip(&root, &id, "test", "x").unwrap_err().contains("at stage plan"));
    assert!(intent::approve(&root, &id, "nope", None).unwrap_err().contains("unknown stage"));
    assert!(intent::status(&root, Some("../etc")).unwrap_err().contains("invalid intent id"));
}

#[test]
fn skip_moves_on_and_records_the_reason() {
    let root = tmp();
    let id = intent::start(&root, "cli", "hotfix", None).unwrap()["id"].as_str().unwrap().to_owned();
    pass_stage(&root, &id, "plan");
    let r = intent::skip(&root, &id, "design", "one-line fix, spec in the intent").unwrap();
    assert_eq!(r["next"], "build");
    let st = state(&root, &id);
    assert_eq!(st["stages"]["design"]["status"], "skipped");
    assert_eq!(st["stages"]["design"]["reason"], "one-line fix, spec in the intent");
    let actions: Vec<&str> = st["history"].as_array().unwrap().iter().map(|h| h["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["start", "report", "approve", "skip"]);
}

#[test]
fn id_is_optional_only_when_one_intent_is_open() {
    let root = tmp();
    assert!(intent::next(&root, "cli", None).unwrap_err().contains("no open intent"));
    let a = intent::start(&root, "cli", "a", None).unwrap()["id"].as_str().unwrap().to_owned();
    assert_eq!(intent::next(&root, "cli", None).unwrap()["id"], a.as_str());
    intent::start(&root, "cli", "b", None).unwrap();
    assert!(intent::next(&root, "cli", None).unwrap_err().contains("several open intents"));
    assert_eq!(intent::status(&root, None).unwrap()["intents"].as_array().unwrap().len(), 2);
}

#[test]
fn an_intent_folder_holds_at_most_seven_files() {
    let root = tmp();
    let id = intent::start(&root, "cli", "count", None).unwrap()["id"].as_str().unwrap().to_owned();
    for s in ["plan", "design", "build", "test", "deploy", "maintain"] {
        pass_stage(&root, &id, s);
    }
    let n = std::fs::read_dir(intent::intent_dir(&root, &id)).unwrap().count();
    assert_eq!(n, 7);
}

#[test]
fn close_ends_the_intent_at_any_stage_and_blocks_more_gates() {
    let root = tmp();
    let id = intent::start(&root, "cli", "dropped", None).unwrap()["id"].as_str().unwrap().to_owned();
    pass_stage(&root, &id, "plan");
    assert!(intent::close(&root, &id, " ").unwrap_err().contains("reason"));
    let r = intent::close(&root, &id, "no longer needed").unwrap();
    assert_eq!(r["at_stage"], "design");
    let st = state(&root, &id);
    assert_eq!(st["stage"], "closed");
    assert_eq!(st["closed"]["reason"], "no longer needed");
    assert_eq!(st["stages"]["plan"]["status"], "approved"); // stage history stays
    assert_eq!(st["history"].as_array().unwrap().last().unwrap()["action"], "close");
    assert!(intent::close(&root, &id, "again").unwrap_err().contains("already closed"));
    assert!(intent::reject(&root, &id, "plan", "x").unwrap_err().contains("closed"));
    assert!(intent::skip(&root, &id, "design", "x").unwrap_err().contains("closed"));
    assert_eq!(intent::next(&root, "cli", Some(&id)).unwrap()["stage"], "closed");
    // a closed intent is not open: next without an id ignores it
    assert!(intent::next(&root, "cli", None).unwrap_err().contains("no open intent"));
    let list = intent::status(&root, None).unwrap();
    assert_eq!(list["intents"][0]["status"], "closed");
}

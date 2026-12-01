//! Every operation leaves one event: trace = intent, span = intent/stage, no free text.
mod common;
use common::*;
use dtech_aidlc::{intent, telemetry};
use serde_json::Value;

fn events(root: &std::path::Path) -> Vec<Value> {
    telemetry::query(root, "limit=5000").unwrap()["events"].as_array().unwrap().clone()
}

#[test]
fn operations_emit_trace_and_span_with_agent_and_model() {
    let root = tmp();
    let id = intent::start(&root, "cli", "Secret customer name ACME", None).unwrap()["id"].as_str().unwrap().to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "mcp", Some(&id), "plan").unwrap();
    intent::approve(&root, &id, "plan", Some("private note")).unwrap();
    let _ = intent::approve(&root, &id, "design", None); // fails: not reported

    let ev = events(&root);
    let names: Vec<&str> = ev.iter().map(|e| e["event"].as_str().unwrap()).collect();
    assert_eq!(names, ["intent.started", "stage.reported", "gate.approved", "gate.approved"]);
    let reported = &ev[1];
    assert_eq!(reported["trace_id"], id.as_str());
    assert_eq!(reported["span_id"], format!("{id}/plan"));
    assert_eq!(reported["agent"], "dtech-aidlc-planner");
    assert_eq!(reported["model"], "sonnet");
    assert_eq!(reported["via"], "mcp");
    assert_eq!(ev[3]["outcome"], "error");
    // ids only: titles and notes never reach telemetry
    let raw = std::fs::read_dir(telemetry::dir(&root)).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap()).collect::<String>();
    assert!(!raw.contains("ACME") && !raw.contains("private note"));
    assert_eq!(read(&root, ".dtech-aidlc/telemetry/.gitignore"), "*\n");
}

#[test]
fn query_filters_by_trace_and_limits() {
    let root = tmp();
    let a = intent::start(&root, "cli", "a", None).unwrap()["id"].as_str().unwrap().to_owned();
    intent::start(&root, "cli", "b", None).unwrap();
    intent::next(&root, "cli", Some(&a)).unwrap();
    let only_a = telemetry::query(&root, &format!("trace={a}")).unwrap();
    assert_eq!(only_a["events"].as_array().unwrap().len(), 2);
    let last = telemetry::query(&root, "limit=1").unwrap();
    assert_eq!(last["events"][0]["event"], "stage.next");
}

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
    assert_eq!(reported["model"], "opus");
    assert_eq!(reported["via"], "mcp");
    assert_eq!(ev[3]["outcome"], "error");
    // ids only: titles and notes never reach telemetry
    let raw = std::fs::read_dir(telemetry::dir(&root)).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap()).collect::<String>();
    assert!(!raw.contains("ACME") && !raw.contains("private note"));
    assert_eq!(read(&root, ".dtech-aidlc/telemetry/.gitignore"), "*\n");
}

#[cfg(unix)]
#[test]
fn writer_rejects_symlink_destinations_including_dangling_links() {
    use std::os::unix::fs::symlink;
    for target_exists in [false,true] {
        for destination in [".dtech-aidlc", ".dtech-aidlc/telemetry", ".dtech-aidlc/telemetry/.gitignore", "daily"] {
            let root=tmp(); let outside=tmp(); let sentinel=outside.join("sentinel");
            if target_exists { std::fs::write(&sentinel,"unchanged").unwrap(); }
            let dest=if destination=="daily" {
                let date=dtech_aidlc::util::iso(dtech_aidlc::util::now_ms());
                root.join(format!(".dtech-aidlc/telemetry/events-{}.jsonl",&date[..10]))
            } else { root.join(destination) };
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            symlink(&sentinel,&dest).unwrap();
            telemetry::record(&root,serde_json::json!({"event":"synthetic"}).as_object().unwrap().clone());
            if target_exists { assert_eq!(std::fs::read_to_string(&sentinel).unwrap(),"unchanged"); }
            else { assert!(!sentinel.exists()); }
        }
    }
}

#[test]
fn session_filters_preserve_snapshots_legacy_order_and_limits() {
    use serde_json::json;
    let root=tmp(); let dir=telemetry::dir(&root); std::fs::create_dir_all(&dir).unwrap();
    let rows=[json!({"v":1,"trace_id":"existing","event":"legacy"}),
        json!({"v":1,"session_id":"A_Z-9","trace_id":"existing","ts":"same","input_tokens":10}),
        json!({"v":1,"session_id":"B","trace_id":"existing"}),
        json!({"v":1,"session_id":"A_Z-9","ts":"same","input_tokens":null,"usage_status":"unavailable"})];
    std::fs::write(dir.join("events-2026-01-01.jsonl"),rows.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    assert_eq!(events(&root),rows);
    let v=telemetry::query(&root,"session=A_Z-9").unwrap(); assert_eq!(v["events"],json!([rows[1],rows[3]]));
    assert_eq!(telemetry::query(&root,"trace=existing&session=A_Z-9&limit=1").unwrap()["events"],json!([rows[1]]));
    assert_eq!(telemetry::query(&root,"session=A_Z-9&limit=1").unwrap()["events"],json!([rows[3]]));
    for id in ["absent".to_owned(),"x".repeat(128)] {assert_eq!(telemetry::query(&root,&format!("session={id}")).unwrap()["events"],json!([]));}
    for q in ["session=".to_owned(),"session=../x".to_owned(),"session=a.b".to_owned(),"session=é".to_owned(),format!("session={}","x".repeat(129)),"session=A&unknown=x".to_owned(),"trace=A_Z-9".to_owned()] {
        assert_eq!(telemetry::query(&root,&q).unwrap_err(),(400,"bad_query"),"{q}");
    }
    let many=(0..5100).map(|i| format!("{}\n",json!({"session_id":"A","i":i}))).collect::<String>();
    std::fs::write(dir.join("events-2026-01-02.jsonl"),many).unwrap();
    let default=telemetry::query(&root,"session=A").unwrap(); assert_eq!(default["events"].as_array().unwrap().len(),1000); assert_eq!(default["events"][0]["i"],4100);
    let max=telemetry::query(&root,"session=A&limit=5000").unwrap(); assert_eq!(max["events"].as_array().unwrap().len(),5000); assert_eq!(max["events"][0]["i"],100);
}

#[test]
fn session_query_keeps_newest_31_files_in_file_order() {
    let root=tmp(); let dir=telemetry::dir(&root); std::fs::create_dir_all(&dir).unwrap();
    for i in 0..33 {
        std::fs::write(dir.join(format!("events-{i:03}.jsonl")),format!("{}\n",serde_json::json!({"session_id":"A","i":i,"ts":"tie"}))).unwrap();
    }
    let v=telemetry::query(&root,"session=A").unwrap(); assert_eq!(v["events"].as_array().unwrap().len(),31);
    assert_eq!(v["events"][0]["i"],2); assert_eq!(v["events"][30]["i"],32);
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

#[test]
fn gates_record_via_and_the_new_events_without_notes() {
    let root = tmp();
    let id = intent::start(&root, "cli", "gates", None).unwrap()["id"].as_str().unwrap().to_owned();
    write_artifact(&root, &id, "plan");
    intent::report(&root, "mcp", Some(&id), "plan").unwrap();
    intent::approve(&root, &id, "plan", None).unwrap(); // typed: via cli
    write_artifact(&root, &id, "design");
    intent::report(&root, "mcp", Some(&id), "design").unwrap();
    intent::decide(&root, &id, "approve", Some("design"), None).unwrap(); // via ask
    write_artifact(&root, &id, "build");
    intent::decide(&root, &id, "plan-accept", None, None).unwrap();
    intent::decide(&root, &id, "back", Some("design"), Some("secret back note")).unwrap();

    let ev = events(&root);
    let find = |name: &str| ev.iter().find(|e| e["event"] == name).unwrap_or_else(|| panic!("{name}"));
    let approvals: Vec<&Value> = ev.iter().filter(|e| e["event"] == "gate.approved").collect();
    assert_eq!((approvals[0]["via"].as_str(), approvals[1]["via"].as_str()), (Some("cli"), Some("ask")));
    assert_eq!(find("plan.accepted")["via"], "ask");
    assert_eq!(find("plan.accepted")["stage"], "build");
    assert_eq!(find("gate.back")["via"], "ask");
    let raw = std::fs::read_dir(telemetry::dir(&root)).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap()).collect::<String>();
    assert!(!raw.contains("secret back note"));
}

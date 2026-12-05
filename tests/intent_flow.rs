//! State machine: start, next, report, approve, reject, skip, parent links.
mod common;
use common::*;
use dtech_aidlc::intent;

#[test]
fn extensions_are_project_scoped_and_report_reads_them_fresh() {
    let root = tmp();
    let id = intent::start(&root, "cli", "extension", None).unwrap()["id"].as_str().unwrap().to_owned();
    std::fs::create_dir_all(root.join(".dtech-aidlc/agents")).unwrap();
    std::fs::create_dir_all(root.join(".dtech-aidlc/templates")).unwrap();
    std::fs::write(root.join(".dtech-aidlc/agents/dtech-aidlc-planner.md"), "knowledge").unwrap();
    std::fs::write(root.join(".dtech-aidlc/templates/plan.md"), "## Extra\nGuidance").unwrap();
    let b = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(b["agent_extension"], ".dtech-aidlc/agents/dtech-aidlc-planner.md");
    assert!(b["inputs"].as_array().unwrap().contains(&serde_json::json!(".dtech-aidlc/agents/dtech-aidlc-planner.md")));
    assert!(b["template"].as_str().unwrap().contains("## Extra"));
    assert_eq!(b["headings"][5], "Extra");
    let p = intent::intent_dir(&root, &id).join("intent.md");
    std::fs::write(&p, format!("{}\n## Extra\nContent", b["template"].as_str().unwrap())).unwrap();
    std::fs::write(root.join(".dtech-aidlc/templates/plan.md"), "## New\nGuidance").unwrap();
    assert!(intent::report(&root, "cli", Some(&id), "plan").unwrap_err().contains("New"));
}

#[test]
fn extension_file_errors_are_visible() {
    let root = tmp();
    let id = intent::start(&root, "cli", "bad extension", None).unwrap()["id"].as_str().unwrap().to_owned();
    let dir = root.join(".dtech-aidlc/agents");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dtech-aidlc-planner.md");
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(intent::next(&root, "cli", Some(&id)).unwrap_err().contains("not valid UTF-8"));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(intent::next(&root, "cli", Some(&id)).unwrap_err().contains("cannot read"));
}

#[cfg(unix)]
#[test]
fn escaping_extension_symlink_is_rejected() {
    use std::os::unix::fs::symlink;
    let root = tmp();
    let id = intent::start(&root, "cli", "escaping symlink", None).unwrap()["id"].as_str().unwrap().to_owned();
    let outside = tmp();
    let target = outside.join("knowledge.md");
    std::fs::write(&target, "outside").unwrap();
    let dir = root.join(".dtech-aidlc/agents");
    std::fs::create_dir_all(&dir).unwrap();
    symlink(&target, dir.join("dtech-aidlc-planner.md")).unwrap();
    assert!(intent::next(&root, "cli", Some(&id)).unwrap_err().contains("escapes project root"));
}

#[test]
fn all_six_stages_compose_their_matching_extension() {
    let root = tmp();
    let id = intent::start(&root, "cli", "six stage extensions", None).unwrap()["id"].as_str().unwrap().to_owned();
    let stages = ["plan", "design", "build", "test", "deploy", "maintain"];
    let agents = ["planner", "designer", "builder", "tester", "releaser", "operator"];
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
        assert!(brief["inputs"].as_array().unwrap().contains(&serde_json::json!(agent_path)));
        assert_eq!(brief["headings"].as_array().unwrap().last().unwrap(), &format!("Addition {stage}"));
        let content: String = brief["headings"].as_array().unwrap().iter().map(|h| format!("\n## {}\ncontent", h.as_str().unwrap())).collect();
        let artifact = match *stage { "plan"=>"intent.md", "design"=>"spec.md", "build"=>"plan.md", "test"=>"test-report.md", "deploy"=>"review.md", _=>"maintain.md" };
        std::fs::write(intent::intent_dir(&root, &id).join(artifact), content).unwrap();
        intent::report(&root, "cli", Some(&id), stage).unwrap();
        if index < stages.len() - 1 { intent::approve(&root, &id, stage, None).unwrap(); }
    }
}


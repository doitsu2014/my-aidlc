//! `report` names every missing or empty section of the artifact.
mod common;
use common::*;
use dtech_aidlc_core::intent;

#[test]
fn template_extension_validation_rejects_malformed_or_duplicate_sections() {
    let standard = ["Problem", "Outcome"];
    for fragment in [
        "# title\n## Extra\nx",
        "prose\n## Extra\nx",
        "## Problem\nx",
        "## Extra\n<!-- hint -->",
        "## Extra\nx\n## extra\ny",
    ] {
        assert!(
            dtech_aidlc_core::artifact::extension_headings(fragment, &standard).is_err(),
            "{fragment}"
        );
    }
    assert_eq!(
        dtech_aidlc_core::artifact::extension_headings(
            "## Extra\ntext\n### nested\nmore",
            &standard
        )
        .unwrap(),
        ["Extra"]
    );
}

#[test]
fn report_on_the_raw_template_lists_every_empty_section() {
    let root = tmp();
    let id = intent::start(&root, "cli", "tmpl", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let brief = intent::next(&root, "cli", Some(&id)).unwrap();
    std::fs::write(
        root.join(brief["output"].as_str().unwrap()),
        brief["template"].as_str().unwrap(),
    )
    .unwrap();
    let e = intent::report(&root, "cli", Some(&id), "plan").unwrap_err();
    for h in [
        "Problem",
        "Who",
        "Outcome",
        "Signals of success",
        "Out of scope",
    ] {
        assert!(e.contains(&format!("empty section: ## {h}")), "{e}");
    }
    assert_eq!(state(&root, &id)["stages"]["plan"]["status"], "pending");
}

#[test]
fn report_names_a_missing_section_and_passes_once_fixed() {
    let root = tmp();
    let id = intent::start(&root, "cli", "fix", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = intent::intent_dir(&root, &id).join("intent.md");
    std::fs::write(
        &path,
        "# x\n## Problem\na\n## Who\nb\n## Outcome\nc\n## Out of scope\nd\n",
    )
    .unwrap();
    let e = intent::report(&root, "cli", Some(&id), "plan").unwrap_err();
    assert!(
        e.ends_with("- missing section: ## Signals of success"),
        "{e}"
    );
    std::fs::write(&path, "# x\n## Problem\na\n## Who\nb\n## Outcome\nc\n## Signals of success\np95 < 200ms\n## Out of scope\nd\n").unwrap();
    assert_eq!(
        intent::report(&root, "cli", Some(&id), "plan").unwrap()["status"],
        "ready"
    );
}

#[test]
fn the_brief_carries_headings_and_a_titled_template() {
    let root = tmp();
    let id = intent::start(&root, "cli", "Brief title", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = intent::next(&root, "cli", Some(&id)).unwrap();
    assert_eq!(b["agent"], "dtech-aidlc-planner");
    assert_eq!(b["command"], "/dtech-aidlc-plan");
    assert_eq!(b["output"], format!(".dtech-aidlc/intents/{id}/intent.md"));
    assert!(b["template"]
        .as_str()
        .unwrap()
        .starts_with("# Intent: Brief title"));
    assert_eq!(b["headings"].as_array().unwrap().len(), 5);
}

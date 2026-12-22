//! Model per agent.
mod common;
use common::*;
use dtech_aidlc_core::{config, install};

#[test]
fn defaults_come_from_the_agent_prompts() {
    let root = tmp();
    let rows = config::list(&root).unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[6]["agent"], "dtech-aidlc-loop-manager");
    assert_eq!(rows[1]["agent"], "dtech-aidlc-designer");
    assert_eq!(rows[1]["model"], "opus");
    assert!(rows.iter().all(|r| r["source"] == "default"));
}

#[test]
fn set_inherit_full_id_and_default() {
    let root = tmp();
    config::set(
        &root,
        "dtech-aidlc-tester",
        "haiku",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    assert_eq!(
        config::model_for(&root, "dtech-aidlc-tester").unwrap(),
        ("haiku".into(), "config")
    );
    config::set(
        &root,
        "dtech-aidlc-builder",
        "inherit",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    config::set(
        &root,
        "dtech-aidlc-designer",
        "claude-opus-5-5",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    assert_eq!(
        config::model_for(&root, "dtech-aidlc-designer").unwrap().0,
        "claude-opus-5-5"
    );
    config::set(
        &root,
        "dtech-aidlc-tester",
        "default",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    assert_eq!(
        config::model_for(&root, "dtech-aidlc-tester").unwrap(),
        ("sonnet".into(), "default")
    );
}

#[test]
fn bad_agent_model_or_file_is_an_error() {
    let root = tmp();
    assert!(config::set(
        &root,
        "aidlc-builder",
        "opus",
        dtech_aidlc_core::audit::Via::Cli
    )
    .unwrap_err()
    .contains("unknown agent"));
    assert!(config::set(
        &root,
        "dtech-aidlc-builder",
        "gpt-4",
        dtech_aidlc_core::audit::Via::Cli
    )
    .unwrap_err()
    .contains("invalid model"));
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(
        config::path(&root),
        r#"{"agents": {"dtech-aidlc-builder": "turbo"}}"#,
    )
    .unwrap();
    assert!(config::list(&root).unwrap_err().contains("invalid model"));
    std::fs::write(config::path(&root), "[1]").unwrap();
    assert!(config::list(&root)
        .unwrap_err()
        .contains("not a JSON object"));
}

#[test]
fn set_rewrites_the_installed_agent_file() {
    let root = tmp();
    install::install(&root, "claude").unwrap();
    let r = config::set(
        &root,
        "dtech-aidlc-builder",
        "opus",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    assert_eq!(
        r["updated"],
        serde_json::json!([".claude/agents/dtech-aidlc-builder.md"])
    );
    assert!(read(&root, ".claude/agents/dtech-aidlc-builder.md").contains("\nmodel: opus\n"));
}

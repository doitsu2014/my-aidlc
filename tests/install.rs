//! Claude Code install: agents, commands, deny rules, MCP server; safe to rerun.
mod common;
use common::*;
use dtech_aidlc_core::{config, install, stages};
use serde_json::{json, Value};

/// AC27: an agent may delete neither an intent's worktrees nor a task's.
#[test]
fn install_denies_the_commands_that_delete_worktrees() {
    let root = tmp();
    install::install(&root, "claude").unwrap();
    let settings: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    for rule in ["close", "intent remove", "task delete"] {
        assert!(deny.contains(&json!(format!("Bash(dtech-aidlc {rule}:*)"))));
    }
}

#[test]
fn install_writes_every_file_with_the_configured_model() {
    let root = tmp();
    config::set(
        &root,
        "dtech-aidlc-tester",
        "haiku",
        dtech_aidlc_core::audit::Via::Cli,
    )
    .unwrap();
    let r = install::install(&root, "claude").unwrap();
    assert_eq!(r["written"].as_array().unwrap().len(), 7 + 9 + 2);
    for a in [
        "planner",
        "designer",
        "builder",
        "tester",
        "releaser",
        "operator",
        "loop-manager",
    ] {
        let t = read(&root, &format!(".claude/agents/dtech-aidlc-{a}.md"));
        assert!(
            t.lines()
                .take(2)
                .eq(["---", &format!("name: dtech-aidlc-{a}")]),
            "{a}"
        );
    }
    assert!(read(&root, ".claude/agents/dtech-aidlc-tester.md").contains("\nmodel: haiku\n"));
    for a in [
        "planner",
        "designer",
        "builder",
        "tester",
        "releaser",
        "operator",
        "loop-manager",
    ] {
        let installed = read(&root, &format!(".claude/agents/dtech-aidlc-{a}.md"));
        assert!(
            installed.contains("agent_extension"),
            "{a} prompt lacks extension handling"
        );
        assert!(
            installed.contains("human approval gates"),
            "{a} prompt lacks precedence"
        );
    }
    let designer = read(&root, ".claude/agents/dtech-aidlc-designer.md");
    assert!(designer.contains("current intent directory"));
    assert!(designer.contains("Link each supporting artifact from the spec"));
    for c in ["plan", "design", "build", "test", "deploy", "maintain"] {
        let command = read(&root, &format!(".claude/commands/dtech-aidlc-{c}.md"));
        assert!(
            command.contains("agent_extension"),
            "{c} command lacks extension propagation"
        );
        assert!(
            command.contains("composed template"),
            "{c} command lacks composed template propagation"
        );
        assert!(
            command.to_lowercase().contains("require it to read"),
            "{c} command lacks read requirement"
        );
    }
    assert!(read(&root, ".claude/agents/dtech-aidlc-designer.md").contains("\nmodel: opus\n"));
    for c in [
        "plan", "design", "build", "test", "deploy", "maintain", "status",
    ] {
        assert!(
            root.join(format!(".claude/commands/dtech-aidlc-{c}.md"))
                .is_file(),
            "{c}"
        );
    }
    let settings: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(settings["permissions"]["deny"], json!(install::DENY));
    for e in ["Stop", "SessionEnd"] {
        assert_eq!(
            settings["hooks"][e][0]["hooks"][0]["command"],
            install::HOOK,
            "{e}"
        );
    }
    let mcp: Value = serde_json::from_str(&read(&root, ".mcp.json")).unwrap();
    assert_eq!(
        mcp["mcpServers"]["dtech-aidlc"]["command"],
        "dtech-aidlc-mcp"
    );
}

#[test]
fn agents_mention_inline_extensions() {
    // P2d D9: hub briefs carry layer text inline; repo text comes from the base commit.
    let root = tmp();
    install::install(&root, "claude").unwrap();
    for a in [
        "planner",
        "designer",
        "builder",
        "tester",
        "releaser",
        "operator",
        "loop-manager",
    ] {
        let t = read(&root, &format!(".claude/agents/dtech-aidlc-{a}.md"));
        assert!(
            t.contains("`extensions.layers`") && t.contains("base commit"),
            "{a}"
        );
    }
    assert!(read(&root, ".claude/agents/dtech-aidlc-loop-manager.md")
        .contains("`agent_extension` and `extensions`"));
    assert!(read(&root, ".claude/commands/dtech-aidlc-loop.md")
        .contains("`agent_extension` and `extensions`"));
    let expand = read(&root, ".claude/commands/dtech-aidlc-expand.md");
    assert!(
        expand.contains("/board/extensions")
            && expand.contains("standard → hub → repo")
            && expand.contains("no automatic winner")
    );
}

#[test]
fn loop_command_installs_and_refreshes_without_changing_extensions() {
    let root = tmp();
    let path = ".claude/commands/dtech-aidlc-loop.md";
    let embedded = stages::COMMANDS
        .iter()
        .find(|(name, _)| *name == "dtech-aidlc-loop")
        .unwrap()
        .1;
    install::install(&root, "claude").unwrap();
    assert_eq!(read(&root, path), embedded);
    let existing = read(&root, ".claude/commands/dtech-aidlc-build.md");
    let extension = root.join(".dtech-aidlc/agents/dtech-aidlc-builder.md");
    std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
    std::fs::write(&extension, "Existing extension\n").unwrap();
    std::fs::write(root.join(path), "old command").unwrap();
    install::install(&root, "claude").unwrap();
    assert_eq!(read(&root, path), embedded);
    assert_eq!(
        read(&root, ".claude/commands/dtech-aidlc-build.md"),
        existing
    );
    assert_eq!(
        std::fs::read_to_string(extension).unwrap(),
        "Existing extension\n"
    );
}

#[test]
fn loop_text_names_the_state_lock() {
    let root = tmp();
    install::install(&root, "claude").unwrap();
    for rel in [
        ".claude/commands/dtech-aidlc-loop.md",
        ".claude/agents/dtech-aidlc-loop-manager.md",
    ] {
        let text = read(&root, rel);
        assert!(!text.contains("no per-intent lock"), "{rel}");
        for part in [
            "Each write of the state is locked, but the work of a stage is not.",
            "review the file as it is, never rewrite it first",
            "`task.images`",
        ] {
            assert!(text.contains(part), "{rel}: {part}");
        }
    }
}

#[test]
fn expand_command_installs_and_refreshes_without_changing_extensions() {
    let root = tmp();
    let command_path = ".claude/commands/dtech-aidlc-expand.md";
    let embedded = stages::COMMANDS
        .iter()
        .find(|(name, _)| *name == "dtech-aidlc-expand")
        .unwrap()
        .1;
    install::install(&root, "claude").unwrap();
    let installed = read(&root, command_path);
    assert_eq!(installed, embedded);
    assert!(stages::frontmatter(&installed)
        .unwrap()
        .contains("description:"));
    assert!(installed.contains("guidance only"));

    for (path, content) in [
        (
            ".dtech-aidlc/agents/dtech-aidlc-designer.md",
            "Existing agent instructions\n",
        ),
        (
            ".dtech-aidlc/templates/design.md",
            "## Existing section\nKeep this guidance.\n",
        ),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    std::fs::write(root.join(command_path), "old built-in command").unwrap();
    install::install(&root, "claude").unwrap();
    assert_eq!(read(&root, command_path), embedded);
    assert_eq!(
        read(&root, ".dtech-aidlc/agents/dtech-aidlc-designer.md"),
        "Existing agent instructions\n"
    );
    assert_eq!(
        read(&root, ".dtech-aidlc/templates/design.md"),
        "## Existing section\nKeep this guidance.\n"
    );
}

#[test]
fn rerun_keeps_user_settings_and_writes_nothing_new() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let before = json!({"model":"opus","permissions":{"deny":["Read(.env)"],"allow":["Bash(make:*)"],"ask":["Bash(deploy:*)"]},
        "hooks":{"Stop":[{"hooks":[{"type":"command","command":"existing-stop"}]}],
        "SessionEnd":[{"hooks":[{"type":"command","command":"existing-end"}]}]},
        "statusLine":{"type":"command","command":"existing-status"},"unrelated":{"keep":true}});
    std::fs::write(root.join(".claude/settings.json"), before.to_string()).unwrap();
    std::fs::write(
        root.join(".mcp.json"),
        r#"{"mcpServers":{"other":{"command":"x"}}}"#,
    )
    .unwrap();
    install::install(&root, "claude").unwrap();
    let again = install::install(&root, "claude").unwrap();
    assert_eq!(again["written"], json!([]));
    let s: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(s["model"], "opus");
    for key in ["statusLine", "unrelated"] {
        assert_eq!(s[key], before[key]);
    }
    assert_eq!(s["permissions"]["ask"], before["permissions"]["ask"]);
    // Existing hooks stay first; ours is added once, even after reruns.
    for e in ["Stop", "SessionEnd"] {
        let groups = s["hooks"][e].as_array().unwrap();
        assert_eq!(groups.len(), 2, "{e}");
        assert_eq!(groups[0], before["hooks"][e][0]);
        assert_eq!(groups[1]["hooks"][0]["command"], install::HOOK);
    }
    let saved = read(&root, ".claude/settings.json");
    let saved_mcp = read(&root, ".mcp.json");
    install::install(&root, "claude").unwrap();
    assert_eq!(read(&root, ".claude/settings.json"), saved);
    assert_eq!(read(&root, ".mcp.json"), saved_mcp);
    assert_eq!(s["permissions"]["allow"], json!(["Bash(make:*)"]));
    let deny = s["permissions"]["deny"].as_array().unwrap();
    assert_eq!(deny.len(), 8);
    assert!(deny.contains(&json!("Bash(dtech-aidlc back:*)")));
    assert!(!deny.iter().any(|r| r.as_str().unwrap().contains("decide")));
    let m: Value = serde_json::from_str(&read(&root, ".mcp.json")).unwrap();
    assert_eq!(m["mcpServers"]["other"]["command"], "x");
}

#[test]
fn hooks_are_never_overwritten_or_duplicated() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    // A malformed Stop value is an error and the file stays as it was.
    let bad = r#"{"hooks":{"Stop":{"hooks":[{"type":"command","command":"mine"}]}}}"#;
    std::fs::write(root.join(".claude/settings.json"), bad).unwrap();
    assert!(install::install(&root, "claude")
        .unwrap_err()
        .contains("hooks.Stop is not an array"));
    assert_eq!(read(&root, ".claude/settings.json"), bad);
    // An older or hand-written collector form counts as present.
    let old = "/usr/local/bin/dtech-aidlc telemetry collect-session --hook";
    let s = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":old}]}]}});
    std::fs::write(root.join(".claude/settings.json"), s.to_string()).unwrap();
    install::install(&root, "claude").unwrap();
    let s: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(
        s["hooks"]["SessionEnd"][0]["hooks"][0]["command"],
        install::HOOK
    );
    assert_eq!(
        s["hooks"]["Stop"][0]["hooks"][0]["command"], old,
        "a hand-written path is kept"
    );
    // The exact 2.0.8 command is upgraded in place, not duplicated.
    let v208 = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"dtech-aidlc telemetry collect-session --hook","timeout":5}]}]}});
    std::fs::write(root.join(".claude/settings.json"), v208.to_string()).unwrap();
    install::install(&root, "claude").unwrap();
    let s: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 1);
    assert_eq!(s["hooks"]["Stop"][0]["hooks"][0]["command"], install::HOOK);
}

#[test]
fn unknown_harness_and_broken_json_are_errors() {
    let root = tmp();
    assert!(install::install(&root, "deepseek")
        .unwrap_err()
        .contains("harnesses: claude"));
    std::fs::write(root.join(".mcp.json"), "not json").unwrap();
    assert!(install::install(&root, "claude")
        .unwrap_err()
        .contains(".mcp.json is not a JSON object"));
}

#[test]
fn install_creates_missing_config_json_as_empty_object() {
    for directory_exists in [false, true] {
        let root = tmp();
        if directory_exists {
            std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
        }
        let r = install::install(&root, "claude").unwrap();
        let written = r["written"].as_array().unwrap();
        assert!(written.iter().any(|x| x == ".dtech-aidlc/config.json"));
        assert_eq!(read(&root, ".dtech-aidlc/config.json"), "{}\n");
        let rows = config::list(&root).unwrap();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|row| row["source"] == "default"));
        assert!(!root.join(".dtech-aidlc/repos.json").exists());
    }
}

#[test]
fn install_leaves_existing_config_and_repos_bytes_unchanged() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    let cfg = r#"{"agents":{"dtech-aidlc-tester":"haiku"}}"#;
    let repos = r#"{"repos":[{"name":"other","url":"git@github.com:org/other.git"}]}"#;
    std::fs::write(config::path(&root), cfg).unwrap();
    std::fs::write(root.join(".dtech-aidlc/repos.json"), repos).unwrap();
    let r = install::install(&root, "claude").unwrap();
    let written = r["written"].as_array().unwrap();
    assert!(!written.iter().any(|x| x == ".dtech-aidlc/config.json"));
    assert_eq!(read(&root, ".dtech-aidlc/config.json"), cfg);
    assert_eq!(read(&root, ".dtech-aidlc/repos.json"), repos);
    assert_eq!(
        config::model_for(&root, "dtech-aidlc-tester").unwrap(),
        ("haiku".into(), "config")
    );
}

#[test]
fn install_fails_on_broken_config_and_does_not_replace_it() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    std::fs::write(config::path(&root), "[1]").unwrap();
    let err = install::install(&root, "claude").unwrap_err();
    assert!(err.contains("not a JSON object"));
    assert_eq!(read(&root, ".dtech-aidlc/config.json"), "[1]");
}

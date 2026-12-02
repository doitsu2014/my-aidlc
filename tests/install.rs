//! Claude Code install: agents, commands, deny rules, MCP server; safe to rerun.
mod common;
use common::*;
use dtech_aidlc::{config, install};
use serde_json::{json, Value};

#[test]
fn install_writes_every_file_with_the_configured_model() {
    let root = tmp();
    config::set(&root, "dtech-aidlc-tester", "haiku").unwrap();
    let r = install::install(&root, "claude").unwrap();
    assert_eq!(r["written"].as_array().unwrap().len(), 6 + 7 + 2);
    for a in ["planner", "designer", "builder", "tester", "releaser", "operator"] {
        let t = read(&root, &format!(".claude/agents/dtech-aidlc-{a}.md"));
        assert!(t.starts_with(&format!("---\nname: dtech-aidlc-{a}\n")), "{a}");
    }
    assert!(read(&root, ".claude/agents/dtech-aidlc-tester.md").contains("\nmodel: haiku\n"));
    assert!(read(&root, ".claude/agents/dtech-aidlc-designer.md").contains("\nmodel: opus\n"));
    for c in ["plan", "design", "build", "test", "deploy", "maintain", "status"] {
        assert!(root.join(format!(".claude/commands/dtech-aidlc-{c}.md")).is_file(), "{c}");
    }
    let settings: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(settings["permissions"]["deny"], json!(install::DENY));
    assert!(settings.get("hooks").is_none());
    assert!(!settings.to_string().contains("collect-session"));
    let mcp: Value = serde_json::from_str(&read(&root, ".mcp.json")).unwrap();
    assert_eq!(mcp["mcpServers"]["dtech-aidlc"]["command"], "dtech-aidlc-mcp");
}

#[test]
fn rerun_keeps_user_settings_and_writes_nothing_new() {
    let root = tmp();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let before=json!({"model":"opus","permissions":{"deny":["Read(.env)"],"allow":["Bash(make:*)"],"ask":["Bash(deploy:*)"]},
        "hooks":{"Stop":[{"hooks":[{"type":"command","command":"existing-stop"}]}],
        "SessionEnd":[{"hooks":[{"type":"command","command":"existing-end"}]}]},
        "statusLine":{"type":"command","command":"existing-status"},"unrelated":{"keep":true}});
    std::fs::write(root.join(".claude/settings.json"),before.to_string()).unwrap();
    std::fs::write(root.join(".mcp.json"), r#"{"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
    install::install(&root, "claude").unwrap();
    let again = install::install(&root, "claude").unwrap();
    assert_eq!(again["written"], json!([]));
    let s: Value = serde_json::from_str(&read(&root, ".claude/settings.json")).unwrap();
    assert_eq!(s["model"], "opus");
    for key in ["hooks","statusLine","unrelated"] {assert_eq!(s[key],before[key]);}
    assert_eq!(s["permissions"]["ask"],before["permissions"]["ask"]);
    assert!(!s.to_string().contains("collect-session"));
    let saved=read(&root,".claude/settings.json"); let saved_mcp=read(&root,".mcp.json");
    install::install(&root,"claude").unwrap();
    assert_eq!(read(&root,".claude/settings.json"),saved); assert_eq!(read(&root,".mcp.json"),saved_mcp);
    assert_eq!(s["permissions"]["allow"], json!(["Bash(make:*)"]));
    assert_eq!(s["permissions"]["deny"].as_array().unwrap().len(), 5);
    let m: Value = serde_json::from_str(&read(&root, ".mcp.json")).unwrap();
    assert_eq!(m["mcpServers"]["other"]["command"], "x");
}

#[test]
fn unknown_harness_and_broken_json_are_errors() {
    let root = tmp();
    assert!(install::install(&root, "deepseek").unwrap_err().contains("harnesses: claude"));
    std::fs::write(root.join(".mcp.json"), "not json").unwrap();
    assert!(install::install(&root, "claude").unwrap_err().contains(".mcp.json is not a JSON object"));
}

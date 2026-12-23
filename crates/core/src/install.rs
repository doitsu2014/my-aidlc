//! Project the stage agents, slash commands, gate guard and MCP server into a harness.
//! One row per harness; only Claude Code exists today. Add a row to support another.

use crate::stages::{self, AGENTS, COMMANDS};
use crate::{config, util};
use serde_json::{json, Value};
use std::path::Path;

pub struct Harness {
    pub name: &'static str,
    pub agents_dir: &'static str,
    pub commands_dir: &'static str,
    pub settings: &'static str,
    pub mcp: &'static str,
}

pub const HARNESSES: [Harness; 1] = [Harness {
    name: "claude",
    agents_dir: ".claude/agents",
    commands_dir: ".claude/commands",
    settings: ".claude/settings.json",
    mcp: ".mcp.json",
}];

/// Bash rules that stop the agent from running the typed gates. `decide` is not denied: it is
/// the entry Claude runs after the user answers a question, behind the harness permission
/// prompt (install adds no allow rule). The rules stop mistakes, not a determined agent
/// (`sh -c` is not matched); gate entries also record their origin and `via`.
pub const DENY: [&str; 7] = [
    "Bash(dtech-aidlc approve:*)",
    "Bash(dtech-aidlc reject:*)",
    "Bash(dtech-aidlc back:*)",
    "Bash(dtech-aidlc skip:*)",
    "Bash(dtech-aidlc close:*)",
    "Bash(dtech-aidlc intent remove:*)",
    "Bash(dtech-aidlc task delete:*)",
];

/// Session token usage collector, run by Claude Code on `Stop` and `SessionEnd`. Silent, exit 0.
/// `|| true`: a Stop hook that exits 2 keeps the turn going, and 2.0.6 and older exit 2 on
/// the unknown `--hook` option, so a stale binary on PATH must not block every turn.
pub const HOOK: &str = "dtech-aidlc telemetry collect-session --hook || true";

pub fn harness(name: &str) -> Result<&'static Harness, String> {
    HARNESSES.iter().find(|h| h.name == name).ok_or_else(|| {
        let names: Vec<&str> = HARNESSES.iter().map(|h| h.name).collect();
        format!("unknown harness {name}; harnesses: {}", names.join(", "))
    })
}

/// The agent prompt with its frontmatter `model:` set to `model`.
pub fn with_model(text: &str, model: &str) -> String {
    let Some(fm) = stages::frontmatter(text) else {
        return text.to_owned();
    };
    let new_fm: Vec<String> = fm
        .lines()
        .map(|l| {
            if l.starts_with("model:") {
                format!("model: {model}")
            } else {
                l.to_owned()
            }
        })
        .collect();
    let newline = if fm.contains("\r\n") { "\r\n" } else { "\n" };
    text.replacen(fm, &new_fm.join(newline), 1)
}

fn read_json(root: &Path, rel: &str) -> Result<Value, String> {
    match std::fs::read_to_string(root.join(rel)) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(v @ Value::Object(_)) => Ok(v),
            _ => Err(format!(
                "{rel} is not a JSON object; fix it, then rerun install"
            )),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("cannot read {rel}: {e}")),
    }
}

fn write(root: &Path, rel: &str, text: &str, written: &mut Vec<String>) -> Result<(), String> {
    let p = root.join(rel);
    if std::fs::read_to_string(&p).is_ok_and(|old| old == text) {
        return Ok(());
    }
    util::write_atomic(&p, text).map_err(|e| format!("cannot write {rel}: {e}"))?;
    written.push(rel.to_owned());
    Ok(())
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).expect("json") + "\n"
}

/// Install or refresh everything. Re-running is safe: other settings and MCP servers are kept.
pub fn install(root: &Path, name: &str) -> Result<Value, String> {
    let h = harness(name)?;
    config::load(root)?; // fail early on a broken config
    let mut written = Vec::new();
    let cfg_rel = ".dtech-aidlc/config.json";
    if !config::path(root).exists() {
        util::write_atomic(&config::path(root), "{}\n")
            .map_err(|e| format!("cannot write {cfg_rel}: {e}"))?;
        written.push(cfg_rel.to_owned());
    }
    for (agent, text) in AGENTS {
        let (model, _) = config::model_for(root, agent)?;
        write(
            root,
            &format!("{}/{agent}.md", h.agents_dir),
            &with_model(text, &model),
            &mut written,
        )?;
    }
    for (cmd, text) in COMMANDS {
        write(
            root,
            &format!("{}/{cmd}.md", h.commands_dir),
            text,
            &mut written,
        )?;
    }

    let mut settings = read_json(root, h.settings)?;
    if !settings["permissions"].is_object() {
        settings["permissions"] = json!({});
    }
    let deny = &mut settings["permissions"]["deny"];
    if !deny.is_array() {
        *deny = json!([]);
    }
    let list = deny.as_array_mut().expect("array");
    for rule in DENY {
        if !list.iter().any(|r| r == rule) {
            list.push(json!(rule));
        }
    }
    // Never overwrite a user's malformed hooks: that would drop their entries.
    let bad = |what: &str| format!("{}: {what}; fix it, then rerun install", h.settings);
    if settings["hooks"].is_null() {
        settings["hooks"] = json!({});
    }
    if !settings["hooks"].is_object() {
        return Err(bad("hooks is not an object"));
    }
    for event in ["Stop", "SessionEnd"] {
        let groups = &mut settings["hooks"][event];
        if groups.is_null() {
            *groups = json!([]);
        }
        let list = groups
            .as_array_mut()
            .ok_or_else(|| bad(&format!("hooks.{event} is not an array")))?;
        // 2.0.8 wrote the command without `|| true`; upgrade that exact string in place.
        for x in list
            .iter_mut()
            .filter_map(|g| g["hooks"].as_array_mut())
            .flatten()
        {
            if x["command"] == "dtech-aidlc telemetry collect-session --hook" {
                x["command"] = json!(HOOK);
            }
        }
        // Any existing collector counts: older installs, absolute paths, hand-written entries.
        let present = list.iter().any(|g| {
            g["hooks"].as_array().is_some_and(|hs| {
                hs.iter().any(|x| {
                    x["command"]
                        .as_str()
                        .is_some_and(|c| c.contains("collect-session") && c.contains("--hook"))
                })
            })
        });
        if !present {
            list.push(json!({"hooks": [{"type": "command", "command": HOOK, "timeout": 5}]}));
        }
    }
    write(root, h.settings, &pretty(&settings), &mut written)?;

    let mut mcp = read_json(root, h.mcp)?;
    if !mcp["mcpServers"].is_object() {
        mcp["mcpServers"] = json!({});
    }
    mcp["mcpServers"]["dtech-aidlc"] =
        json!({"command": "dtech-aidlc-mcp", "args": ["--project", "."]});
    write(root, h.mcp, &pretty(&mcp), &mut written)?;

    std::fs::create_dir_all(crate::intent::intents_dir(root))
        .map_err(|e| format!("cannot create .dtech-aidlc/intents: {e}"))?;
    Ok(json!({
        "harness": h.name, "written": written,
        "action": "Restart Claude Code (approve the dtech-aidlc MCP server when asked), then run /dtech-aidlc-plan <idea>.",
    }))
}

/// Rewrite the `model:` of an installed agent file in every harness that has it. Returns the
/// files changed; nothing to do when the harness is not installed yet.
pub fn sync_agent(root: &Path, agent: &str, model: &str) -> Result<Vec<String>, String> {
    let mut written = Vec::new();
    for h in &HARNESSES {
        let rel = format!("{}/{agent}.md", h.agents_dir);
        if let Ok(text) = std::fs::read_to_string(root.join(&rel)) {
            write(root, &rel, &with_model(&text, model), &mut written)?;
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_model_changes_only_the_frontmatter() {
        let t = "---\nname: a\nmodel: opus\n---\nmodel: opus in body\n";
        assert_eq!(
            with_model(t, "haiku"),
            "---\nname: a\nmodel: haiku\n---\nmodel: opus in body\n"
        );
    }
}

//! Model per agent: `.dtech-aidlc/config.json` → `{"agents": {"<agent>": "<model>"}}`.
//! An agent without an entry uses the `model:` in its prompt file.

use crate::stages::{self, AGENTS, STAGES};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const ALIASES: [&str; 5] = ["opus", "sonnet", "haiku", "fable", "inherit"];

pub fn path(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("config.json")
}

/// An alias, or a full model id such as `claude-opus-5-5`.
pub fn valid_model(m: &str) -> bool {
    ALIASES.contains(&m)
        || (m.starts_with("claude-")
            && m.len() <= 64
            && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_')))
}

fn known_agent(agent: &str) -> bool {
    AGENTS.iter().any(|(name, _)| *name == agent)
}

/// The whole config object; a missing file is `{}`. Invalid content is an error, never ignored.
pub fn load(root: &Path) -> Result<Map<String, Value>, String> {
    let p = path(root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("cannot read .dtech-aidlc/config.json: {e}")),
    };
    let Ok(Value::Object(cfg)) = serde_json::from_str::<Value>(&text) else {
        return Err(".dtech-aidlc/config.json is not a JSON object".into());
    };
    if let Some(agents) = cfg.get("agents") {
        let agents = agents
            .as_object()
            .ok_or(".dtech-aidlc/config.json: \"agents\" must be an object")?;
        for (agent, model) in agents {
            if !known_agent(agent) {
                return Err(format!("config.json: unknown agent {agent}"));
            }
            if !model.as_str().is_some_and(valid_model) {
                return Err(format!("config.json: invalid model for {agent}: {model}"));
            }
        }
    }
    Ok(cfg)
}

/// `(model, source)` where source is `config` or `default`.
pub fn model_for(root: &Path, agent: &str) -> Result<(String, &'static str), String> {
    let cfg = load(root)?;
    if let Some(m) = cfg.get("agents").and_then(|a| a.get(agent)).and_then(Value::as_str) {
        return Ok((m.to_owned(), "config"));
    }
    let m = stages::default_model(agent).ok_or_else(|| format!("unknown agent {agent}"))?;
    Ok((m.to_owned(), "default"))
}

/// One row per agent: stage, agent, model, source.
pub fn list(root: &Path) -> Result<Value, String> {
    let rows = STAGES
        .iter()
        .map(|s| {
            let (model, source) = model_for(root, s.agent)?;
            Ok(json!({"stage": s.id, "agent": s.agent, "model": model, "source": source}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Value::Array(rows))
}

/// Set (or with `default`, clear) an agent's model, then update installed agent files.
pub fn set(root: &Path, agent: &str, model: &str) -> Result<Value, String> {
    if !known_agent(agent) {
        let names: Vec<&str> = AGENTS.iter().map(|(n, _)| *n).collect();
        return Err(format!("unknown agent {agent}; agents: {}", names.join(", ")));
    }
    if model != "default" && !valid_model(model) {
        return Err(format!(
            "invalid model {model}; use {}, a full id such as claude-opus-5-5, or default",
            ALIASES.join(", ")
        ));
    }
    let mut cfg = load(root)?;
    let agents = cfg
        .entry("agents")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("validated by load");
    if model == "default" {
        agents.remove(agent);
    } else {
        agents.insert(agent.into(), json!(model));
    }
    let text = serde_json::to_string_pretty(&Value::Object(cfg)).expect("json") + "\n";
    crate::util::write_atomic(&path(root), &text)
        .map_err(|e| format!("cannot write .dtech-aidlc/config.json: {e}"))?;
    let (effective, source) = model_for(root, agent)?;
    let synced = crate::install::sync_agent(root, agent, &effective)?;
    Ok(json!({"agent": agent, "model": effective, "source": source, "updated": synced}))
}

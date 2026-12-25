//! Model per agent: `.dtech-aidlc/config.json` → `{"agents": {"<agent>": "<model>"}}`.
//! An agent without an entry uses the `model:` in its prompt file.
//! Hubs add `name`, `description`, `gates`, `max_parallel`, `stage_timeout` and `ci_auto_back`,
//! validated when present.

use crate::audit::{self, Scope, Via};
use crate::stages::{self, AGENTS, STAGES};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const ALIASES: [&str; 5] = ["opus", "sonnet", "haiku", "fable", "inherit"];

/// The gate policy `init --hub` writes: the loop decides plan..test, a human deploy and maintain.
pub const DEFAULT_GATES: [(&str, &str); 6] = [
    ("plan", "delegated"),
    ("design", "delegated"),
    ("build", "delegated"),
    ("test", "delegated"),
    ("deploy", "human"),
    ("maintain", "human"),
];

pub fn path(root: &Path) -> PathBuf {
    root.join(".dtech-aidlc").join("config.json")
}

/// An alias, or a full model id such as `claude-opus-5-5`.
pub fn valid_model(m: &str) -> bool {
    ALIASES.contains(&m)
        || (m.starts_with("claude-")
            && m.len() <= 64
            && m.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_')))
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
    validate(&cfg).map_err(|(_, m)| format!("config.json: {m}"))?;
    Ok(cfg)
}

/// `1m..=24h`, written `<n>m` or `<n>h` with no leading zero.
fn valid_timeout(s: &str) -> bool {
    let Some((n, unit)) = s.split_at_checked(s.len().saturating_sub(1)) else {
        return false;
    };
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let max = match unit {
        "m" => 1440,
        "h" => 24,
        _ => return false,
    };
    n.parse::<u32>().is_ok_and(|v| (1..=max).contains(&v))
}

/// The hub's auto-compact threshold in tokens; `"auto"` or absent is Claude's own.
pub const AUTO_COMPACT: &str = "auto_compact";
pub const AUTO: &str = "auto";
pub const AUTO_COMPACT_RULE: &str =
    "must be \"auto\" or a whole number from 100000 to 1000000 tokens";

/// Checks the hub keys that are present. Err is `(field, message)`; the field names the HTTP 400.
pub fn validate(cfg: &Map<String, Value>) -> Result<(), (String, String)> {
    let bad = |f: &str, m: &str| Err((f.to_owned(), format!("{f} {m}")));
    if let Some(v) = cfg.get("name") {
        let ok = v.as_str().is_some_and(|s| {
            (1..=80).contains(&s.chars().count()) && !s.chars().any(char::is_control)
        });
        if !ok {
            return bad(
                "name",
                "must be 1 to 80 characters with no control characters",
            );
        }
    }
    if let Some(v) = cfg.get("description") {
        if !v.as_str().is_some_and(|s| s.chars().count() <= 500) {
            return bad("description", "must be a string of at most 500 characters");
        }
    }
    if let Some(v) = cfg.get("gates") {
        let ids: Vec<&str> = STAGES.iter().map(|s| s.id).collect();
        let Some(g) = v
            .as_object()
            .filter(|g| g.len() == ids.len() && ids.iter().all(|k| g.contains_key(*k)))
        else {
            return bad(
                "gates",
                &format!(
                    "must be an object with exactly the stages {}",
                    ids.join(", ")
                ),
            );
        };
        for id in ids {
            if !matches!(g[id].as_str(), Some("delegated" | "human")) {
                return bad(&format!("gates.{id}"), "must be \"delegated\" or \"human\"");
            }
        }
    }
    if let Some(v) = cfg.get("max_parallel") {
        if !v.as_u64().is_some_and(|n| (1..=16).contains(&n)) {
            return bad("max_parallel", "must be an integer from 1 to 16");
        }
    }
    if let Some(v) = cfg.get("ci_auto_back") {
        if !v.as_u64().is_some_and(|n| n <= 5) {
            return bad("ci_auto_back", "must be an integer from 0 to 5");
        }
    }
    if let Some(v) = cfg.get("stage_timeout") {
        if !v.as_str().is_some_and(valid_timeout) {
            return bad("stage_timeout", "must look like 30m or 2h, from 1m to 24h");
        }
    }
    if let Some(v) = cfg.get(AUTO_COMPACT) {
        let in_range = v
            .as_u64()
            .is_some_and(|n| (100_000..=1_000_000).contains(&n));
        if !in_range && v != AUTO {
            return bad(AUTO_COMPACT, AUTO_COMPACT_RULE);
        }
    }
    if let Some(v) = cfg.get("claude_bin") {
        let ok = v.as_str().is_some_and(|s| {
            let n = s.chars().count();
            (1..=4096).contains(&n) && (Path::new(s).is_absolute() || s.starts_with('/'))
        });
        if !ok {
            return bad("claude_bin", "must be an absolute path");
        }
    }
    if let Some(v) = cfg.get("ai") {
        crate::ai::validate(v)?;
    }
    if let Some(v) = cfg.get("github") {
        validate_github(v)?;
    }
    if let Some(v) = cfg.get("hub_id") {
        if !v.as_str().is_some_and(|s| {
            s.len() == 16
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return bad("hub_id", "must be 16 lowercase hex characters");
        }
    }
    Ok(())
}

/// `{"method": "A"|"B", "b"?: {"login", "expires_at": string|null, "checked_at"}}`; no token.
fn validate_github(v: &Value) -> Result<(), (String, String)> {
    let bad = |f: &str, m: &str| Err((f.to_owned(), format!("{f} {m}")));
    let Some(g) = v.as_object() else {
        return bad("github", "must be an object");
    };
    if let Some(k) = g.keys().find(|k| !["method", "b"].contains(&k.as_str())) {
        return bad(&format!("github.{k}"), "is not a known key");
    }
    if !matches!(g.get("method").and_then(Value::as_str), Some("A" | "B")) {
        return bad("github.method", "must be \"A\" or \"B\"");
    }
    if let Some(b) = g.get("b") {
        let Some(b) = b.as_object() else {
            return bad("github.b", "must be an object");
        };
        if let Some(k) = b
            .keys()
            .find(|k| !["login", "expires_at", "checked_at"].contains(&k.as_str()))
        {
            return bad(&format!("github.b.{k}"), "is not a known key");
        }
        let login = b.get("login").and_then(Value::as_str).is_some_and(|s| {
            (1..=39).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        });
        if !login {
            return bad("github.b.login", "must be a GitHub login");
        }
        if !matches!(b.get("expires_at"), Some(Value::String(_) | Value::Null)) {
            return bad("github.b.expires_at", "must be a string or null");
        }
        if !b.get("checked_at").is_some_and(Value::is_string) {
            return bad("github.b.checked_at", "must be a string");
        }
    }
    Ok(())
}

/// The hub's random id (keychain service names). When absent and `create`, 8 random bytes are
/// written as 16 hex characters. Copying a hub copies its id, so the copy shares keychain items.
pub fn hub_id(root: &Path, create: bool) -> Result<Option<String>, String> {
    let mut cfg = load(root)?;
    if let Some(id) = cfg.get("hub_id").and_then(Value::as_str) {
        return Ok(Some(id.to_owned()));
    }
    if !create {
        return Ok(None);
    }
    let mut b = [0u8; 8];
    crate::util::os_random(&mut b).map_err(|e| format!("cannot make a hub id: {e}"))?;
    let id = crate::util::hex(&b);
    cfg.insert("hub_id".into(), json!(id));
    write(root, &cfg)?;
    Ok(Some(id))
}

/// A hub config is one with `gates`.
pub fn hub_mode(root: &Path) -> Result<bool, String> {
    Ok(load(root)?.contains_key("gates"))
}

/// `(max_parallel, stage_timeout in ms)`, defaults `(1, 30m)`.
pub fn runner_limits(root: &Path) -> (u64, i64) {
    // ponytail: an unreadable or invalid config gives the defaults so the runner keeps going;
    // `load` errors still surface on every stage transition.
    let cfg = load(root).unwrap_or_default();
    let max = cfg.get("max_parallel").and_then(Value::as_u64).unwrap_or(1);
    let ms = cfg
        .get("stage_timeout")
        .and_then(Value::as_str)
        .and_then(|t| {
            let (n, unit) = t.split_at_checked(t.len().checked_sub(1)?)?;
            let n: i64 = n.parse().ok()?;
            match unit {
                "m" => Some(n * 60_000),
                "h" => Some(n * 3_600_000),
                _ => None,
            }
        });
    (max, ms.unwrap_or(1_800_000))
}

/// The auto-compact threshold for new sessions; `None` leaves it to Claude.
pub fn auto_compact(root: &Path) -> Option<u64> {
    load(root).ok()?.get(AUTO_COMPACT)?.as_u64()
}

/// `ci_auto_back`: how many times the runner may send a deploy whose CI failed back to Build on
/// its own, per intent. Default 0: a person decides at the deploy gate.
pub fn ci_auto_back(root: &Path) -> u64 {
    load(root)
        .ok()
        .and_then(|c| c.get("ci_auto_back").and_then(Value::as_u64))
        .unwrap_or(0)
        .min(5)
}

/// The configured `claude` binary, if any.
pub fn claude_bin(root: &Path) -> Option<String> {
    load(root)
        .ok()?
        .get("claude_bin")?
        .as_str()
        .map(str::to_owned)
}

/// The stage's gate policy from `gates`; `None` when the config has no `gates` (Mode 1).
pub fn gate_policy(root: &Path, stage: &str) -> Result<Option<&'static str>, String> {
    let cfg = load(root)?;
    Ok(
        match cfg
            .get("gates")
            .and_then(|g| g.get(stage))
            .and_then(Value::as_str)
        {
            Some("human") => Some("human"),
            Some("delegated") => Some("delegated"),
            _ => None,
        },
    )
}

/// Writes the whole config atomically.
pub fn write(root: &Path, cfg: &Map<String, Value>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(cfg).expect("json") + "\n";
    crate::util::write_atomic(&path(root), &text)
        .map_err(|e| format!("cannot write .dtech-aidlc/config.json: {e}"))
}

/// `(model, source)` where source is `config` or `default`.
pub fn model_for(root: &Path, agent: &str) -> Result<(String, &'static str), String> {
    let cfg = load(root)?;
    if let Some(m) = cfg
        .get("agents")
        .and_then(|a| a.get(agent))
        .and_then(Value::as_str)
    {
        return Ok((m.to_owned(), "config"));
    }
    let m = stages::default_model(agent).ok_or_else(|| format!("unknown agent {agent}"))?;
    Ok((m.to_owned(), "default"))
}

/// One row per agent: stage, agent, model, source. The loop manager comes last: it is no stage's
/// own agent but runs the main session of Plan to Test.
pub fn list(root: &Path) -> Result<Value, String> {
    let rows = STAGES
        .iter()
        .map(|s| (s.id, s.agent))
        .chain([("plan to test (main session)", "dtech-aidlc-loop-manager")])
        .map(|(stage, agent)| {
            let (model, source) = model_for(root, agent)?;
            Ok(json!({"stage": stage, "agent": agent, "model": model, "source": source}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Value::Array(rows))
}

/// Set (or with `default`, clear) an agent's model, then update installed agent files.
/// In a hub, the change is audited (group `agents`, key `<agent>.model`).
pub fn set(root: &Path, agent: &str, model: &str, via: Via) -> Result<Value, String> {
    if !known_agent(agent) {
        let names: Vec<&str> = AGENTS.iter().map(|(n, _)| *n).collect();
        return Err(format!(
            "unknown agent {agent}; agents: {}",
            names.join(", ")
        ));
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
    let old = agents.get(agent).cloned().unwrap_or(Value::Null);
    let new = if model == "default" {
        agents.remove(agent);
        Value::Null
    } else {
        agents.insert(agent.into(), json!(model));
        json!(model)
    };
    write(root, &cfg)?;
    if old != new && hub_mode(root)? {
        audit::record(
            Scope::Hub(root),
            "agents",
            &[(format!("{agent}.model"), old, new)],
            via,
        );
    }
    let (effective, source) = model_for(root, agent)?;
    let synced = crate::install::sync_agent(root, agent, &effective)?;
    Ok(json!({"agent": agent, "model": effective, "source": source, "updated": synced}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-config-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".dtech-aidlc")).unwrap();
        d
    }

    fn gates() -> Value {
        Value::Object(
            DEFAULT_GATES
                .iter()
                .map(|(k, v)| ((*k).into(), json!(v)))
                .collect(),
        )
    }

    fn field(v: Value) -> Result<(), String> {
        validate(v.as_object().unwrap()).map_err(|(f, _)| f)
    }

    #[test]
    fn hub_keys_validate() {
        let mut no_deploy = gates();
        no_deploy.as_object_mut().unwrap().remove("deploy");
        let mut extra = gates();
        extra["ship"] = json!("human");
        let mut auto = gates();
        auto["build"] = json!("auto");
        let cases = [
            (json!({"name": ""}), "name"),
            (json!({"name": "x".repeat(81)}), "name"),
            (json!({"name": "a\nb"}), "name"),
            (json!({"name": 5}), "name"),
            (json!({"description": "x".repeat(501)}), "description"),
            (json!({"gates": no_deploy}), "gates"),
            (json!({"gates": extra}), "gates"),
            (json!({"gates": 5}), "gates"),
            (json!({"gates": auto}), "gates.build"),
            (json!({"ci_auto_back": 6}), "ci_auto_back"),
            (json!({"ci_auto_back": -1}), "ci_auto_back"),
            (json!({"ci_auto_back": "2"}), "ci_auto_back"),
            (json!({"max_parallel": 0}), "max_parallel"),
            (json!({"max_parallel": 17}), "max_parallel"),
            (json!({"max_parallel": 1.5}), "max_parallel"),
            (json!({"stage_timeout": "30"}), "stage_timeout"),
            (json!({"stage_timeout": "0m"}), "stage_timeout"),
            (json!({"stage_timeout": "25h"}), "stage_timeout"),
            (json!({"stage_timeout": "1441m"}), "stage_timeout"),
            (json!({"stage_timeout": "05m"}), "stage_timeout"),
            (json!({"stage_timeout": "m"}), "stage_timeout"),
        ];
        for (v, f) in cases {
            assert_eq!(field(v.clone()), Err(f.to_owned()), "{v}");
        }
        let ok = json!({"name": "x".repeat(80), "description": "x".repeat(500), "gates": gates(),
                        "max_parallel": 16, "stage_timeout": "1m", "ci_auto_back": 5});
        assert_eq!(field(ok), Ok(()));
        assert_eq!(
            field(json!({"max_parallel": 1, "stage_timeout": "24h"})),
            Ok(())
        );
        assert_eq!(field(json!({"stage_timeout": "1440m"})), Ok(()));
    }

    /// AC6: Claude's own threshold, or a whole number in the range Claude accepts.
    #[test]
    fn validate_auto_compact_is_auto_or_in_range() {
        let check = |v: Value| {
            let cfg = json!({"auto_compact": v});
            validate(cfg.as_object().unwrap())
        };
        for ok in [json!("auto"), json!(100_000), json!(1_000_000)] {
            assert_eq!(check(ok.clone()), Ok(()), "{ok}");
        }
        for wrong in [
            json!(99_999),
            json!(1_000_001),
            json!(1.5),
            json!("150000"),
            json!("much"),
            Value::Null,
        ] {
            let (field, message) = check(wrong.clone()).unwrap_err();
            assert_eq!(field, "auto_compact", "{wrong}");
            assert!(message.contains("100000 to 1000000"), "{message}");
        }
    }

    #[test]
    fn load_rejects_invalid_hub_keys() {
        let root = tmp("load");
        std::fs::write(path(&root), r#"{"max_parallel":0}"#).unwrap();
        let e = load(&root).unwrap_err();
        assert!(e.starts_with("config.json: max_parallel"), "{e}");
    }

    #[test]
    fn gate_policy_mode1_is_none() {
        let root = tmp("policy");
        assert_eq!(gate_policy(&root, "deploy"), Ok(None));
        for text in ["{}", r#"{"agents":{}}"#] {
            std::fs::write(path(&root), text).unwrap();
            assert_eq!(gate_policy(&root, "deploy"), Ok(None));
        }
        let mut cfg = Map::new();
        cfg.insert("gates".into(), gates());
        write(&root, &cfg).unwrap();
        assert_eq!(gate_policy(&root, "deploy"), Ok(Some("human")));
        assert_eq!(gate_policy(&root, "plan"), Ok(Some("delegated")));
    }

    #[test]
    fn claude_bin_validates() {
        for bad in [json!("relative"), json!(""), json!(5)] {
            assert_eq!(
                field(json!({"claude_bin": bad})),
                Err("claude_bin".into()),
                "{bad}"
            );
        }
        let (_, m) = validate(json!({"claude_bin": "x"}).as_object().unwrap()).unwrap_err();
        assert_eq!(m, "claude_bin must be an absolute path");
        assert_eq!(
            field(json!({"claude_bin": "/usr/local/bin/claude"})),
            Ok(())
        );
        let root = tmp("claude-bin");
        assert_eq!(claude_bin(&root), None);
        std::fs::write(path(&root), r#"{"claude_bin":"/usr/local/bin/claude"}"#).unwrap();
        assert_eq!(claude_bin(&root).as_deref(), Some("/usr/local/bin/claude"));
    }

    #[test]
    fn runner_limits_defaults() {
        let root = tmp("limits");
        assert_eq!(runner_limits(&root), (1, 1_800_000));
        let mut cfg = Map::new();
        cfg.insert("gates".into(), gates());
        write(&root, &cfg).unwrap();
        assert_eq!(runner_limits(&root), (1, 1_800_000));
        std::fs::write(path(&root), r#"{"max_parallel":2,"stage_timeout":"1m"}"#).unwrap();
        assert_eq!(runner_limits(&root), (2, 60_000));
        std::fs::write(path(&root), r#"{"stage_timeout":"2h"}"#).unwrap();
        assert_eq!(runner_limits(&root), (1, 7_200_000));
        std::fs::write(path(&root), r#"{"max_parallel":0}"#).unwrap();
        assert_eq!(runner_limits(&root), (1, 1_800_000));
    }

    #[test]
    fn hub_mode_table() {
        let root = tmp("hub-mode");
        std::fs::write(path(&root), "{}").unwrap();
        assert_eq!(hub_mode(&root), Ok(false));
        let mut cfg = Map::new();
        cfg.insert("gates".into(), gates());
        write(&root, &cfg).unwrap();
        assert_eq!(hub_mode(&root), Ok(true));
    }

    #[test]
    fn github_and_hub_id_validate() {
        let v = |c: Value| validate(c.as_object().unwrap()).map_err(|e| e.0);
        assert_eq!(v(json!({"github": {"method": "B"}})), Ok(()));
        assert_eq!(
            v(
                json!({"github": {"method": "B", "b": {"login": "bot", "expires_at": null, "checked_at": "2026-12-17T00:00:00Z"}}})
            ),
            Ok(())
        );
        assert_eq!(
            v(json!({"github": {"method": "C"}})),
            Err("github.method".into())
        );
        assert_eq!(
            v(json!({"github": {"method": "B", "token": "x"}})),
            Err("github.token".into())
        );
        assert_eq!(
            v(
                json!({"github": {"method": "B", "b": {"login": "bot", "expires_at": 5, "checked_at": "x"}}})
            ),
            Err("github.b.expires_at".into())
        );
        assert_eq!(v(json!({"hub_id": "0123456789abcdef"})), Ok(()));
        assert_eq!(
            v(json!({"hub_id": "0123456789ABCDEF"})),
            Err("hub_id".into())
        );
        assert_eq!(v(json!({"hub_id": "abc"})), Err("hub_id".into()));
    }

    #[test]
    fn hub_id_created_once() {
        let root = tmp("hub-id");
        assert_eq!(hub_id(&root, false), Ok(None));
        let a = hub_id(&root, true).unwrap().unwrap();
        assert_eq!(a.len(), 16);
        assert!(a
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(hub_id(&root, true).unwrap(), Some(a.clone()));
        assert_eq!(hub_id(&root, false).unwrap(), Some(a));
    }
}

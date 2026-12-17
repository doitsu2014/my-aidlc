//! Hubs: a folder registered with `"kind":"hub"` whose `.dtech-aidlc/config.json` holds the hub
//! settings (`name`, `description`, `gates`, `max_parallel`, `stage_timeout`). Hub-scoped settings
//! writes are audited in `.dtech-aidlc/settings-audit.jsonl`.

use crate::config::{self, DEFAULT_GATES};
use crate::home;
use crate::stages::STAGES;
use crate::util;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `(key, old, new)` of one changed setting.
pub type Change = (String, Value, Value);

/// Creates or completes the hub config (only missing keys are added) and registers `dir` as a hub.
/// A second run changes no file.
pub fn init(home: &Path, dir: &Path, name: Option<&str>) -> Result<Value, String> {
    std::fs::create_dir_all(dir.join(".dtech-aidlc")).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let canon = dir.canonicalize().map_err(|e| format!("cannot resolve {}: {e}", dir.display()))?;
    // Fail before touching a registered repo's config; `register` repeats this check.
    if home::roots(home)?.iter().any(|r| r.path == canon && !r.hub) {
        return Err(format!("{} is registered as a repo; a hub must be its own folder", canon.display()));
    }
    let mut cfg = config::load(dir)?;
    let base = canon.file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    let gates: Map<String, Value> = DEFAULT_GATES.iter().map(|(k, v)| ((*k).into(), json!(v))).collect();
    let defaults = [
        ("name", json!(name.unwrap_or(&base))),
        ("description", json!("")),
        ("gates", Value::Object(gates)),
        ("max_parallel", json!(1)),
        ("stage_timeout", json!("30m")),
    ];
    let mut created = false;
    for (k, v) in defaults {
        if !cfg.contains_key(k) {
            cfg.insert(k.into(), v);
            created = true;
        }
    }
    config::validate(&cfg).map_err(|(_, m)| format!("config.json: {m}"))?;
    if created {
        config::write(dir, &cfg)?;
    }
    let r = home::register(home, &canon, true)?;
    Ok(json!({
        "hub": canon,
        "name": cfg["name"],
        "registry": {"name": r.name, "path": r.path},
        "created": created,
    }))
}

/// The registered hub that is `root` or one of its ancestors.
pub fn find(home: &Path, root: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    // ponytail: an unreadable registry reads as "not a hub"; `serve` and `install` report the registry error
    let roots = home::roots(home).ok()?;
    roots.into_iter().find(|r| r.hub && root.starts_with(&r.path)).map(|r| r.path)
}

fn load(hub: &Path) -> Result<Map<String, Value>, (u16, String)> {
    config::load(hub).map_err(|e| (500, e))
}

/// Validates the whole updated config, writes it if something changed, and returns the changes.
fn apply(hub: &Path, mut cfg: Map<String, Value>, new: Vec<(&str, Value)>) -> Result<Vec<Change>, (u16, String)> {
    let mut next = cfg.clone();
    for (k, v) in &new {
        next.insert((*k).into(), v.clone());
    }
    config::validate(&next).map_err(|(f, _)| (400, f))?;
    let mut changes = Vec::new();
    for (k, v) in new {
        let old = cfg.get(k).cloned().unwrap_or(Value::Null);
        if k == "gates" {
            for s in STAGES.iter().map(|s| s.id) {
                let (o, n) = (old.get(s).cloned().unwrap_or(Value::Null), v[s].clone());
                if o != n {
                    changes.push((format!("gates.{s}"), o, n));
                }
            }
        } else if old != v {
            changes.push((k.into(), old, v.clone()));
        }
        cfg.insert(k.into(), v);
    }
    if !changes.is_empty() {
        config::write(hub, &cfg).map_err(|e| (500, e))?;
    }
    Ok(changes)
}

/// `{name, description}`.
pub fn general(hub: &Path) -> Result<Value, String> {
    let cfg = config::load(hub)?;
    Ok(json!({"name": cfg.get("name"), "description": cfg.get("description")}))
}

/// Errors are `(400, field)` for an invalid value, `(500, message)` otherwise.
pub fn set_general(hub: &Path, name: &str, description: &str) -> Result<Vec<Change>, (u16, String)> {
    let cfg = load(hub)?;
    apply(hub, cfg, vec![("name", json!(name)), ("description", json!(description))])
}

/// `{gates, max_parallel, stage_timeout}`.
pub fn workflow(hub: &Path) -> Result<Value, String> {
    let cfg = config::load(hub)?;
    Ok(json!({"gates": cfg.get("gates"), "max_parallel": cfg.get("max_parallel"), "stage_timeout": cfg.get("stage_timeout")}))
}

/// Takes full values of all three keys; a missing key is `(400, key)`.
pub fn set_workflow(hub: &Path, v: &Value) -> Result<Vec<Change>, (u16, String)> {
    let cfg = load(hub)?;
    let mut new = Vec::new();
    for k in ["gates", "max_parallel", "stage_timeout"] {
        new.push((k, v.get(k).cloned().ok_or((400, k.to_owned()))?));
    }
    apply(hub, cfg, new)
}

/// Appends `{group, key, old, new, actor:"local", at}` to the hub's settings audit.
pub fn audit(hub: &Path, group: &str, key: &str, old: Value, new: Value) -> Result<(), String> {
    let p = hub.join(".dtech-aidlc").join("settings-audit.jsonl");
    let line = json!({"group": group, "key": key, "old": old, "new": new, "actor": "local", "at": util::now_iso()});
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&p)
        .map_err(|e| format!("cannot open {}: {e}", p.display()))?;
    f.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("cannot write {}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-hub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// `(home, hub)` with an initialized hub.
    fn hub(name: &str) -> (PathBuf, PathBuf) {
        let t = tmp(name);
        let (home, hub) = (t.join("home"), t.join("hub"));
        init(&home, &hub, Some("Hub")).unwrap();
        (home, hub)
    }

    #[test]
    fn init_fills_only_missing_keys() {
        let (home, h) = hub("init");
        let cfg = config::load(&h).unwrap();
        assert_eq!(cfg["gates"]["deploy"], "human");
        assert_eq!((cfg["max_parallel"].clone(), cfg["stage_timeout"].clone()), (json!(1), json!("30m")));
        assert_eq!(config::runner_limits(&h), (1, 1_800_000));
        let before = std::fs::read(config::path(&h)).unwrap();
        let again = init(&home, &h, Some("Other")).unwrap();
        assert_eq!((again["created"].clone(), again["name"].clone()), (json!(false), json!("Hub")));
        assert_eq!(std::fs::read(config::path(&h)).unwrap(), before);
    }

    #[test]
    fn find_from_subfolder() {
        let (home, h) = hub("find");
        let sub = h.join("a").join("b");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(find(&home, &h), Some(h.clone()));
        assert_eq!(find(&home, &sub), Some(h.clone()));
        let repo = h.parent().unwrap().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        home::register(&home, &repo, false).unwrap();
        assert_eq!(find(&home, &repo), None);
    }

    #[test]
    fn set_general_validates_and_diffs() {
        let (_, h) = hub("general");
        let before = std::fs::read(config::path(&h)).unwrap();
        assert_eq!(set_general(&h, "", ""), Err((400, "name".into())));
        assert_eq!(set_general(&h, &"x".repeat(81), ""), Err((400, "name".into())));
        assert_eq!(std::fs::read(config::path(&h)).unwrap(), before);
        assert_eq!(set_general(&h, "Hub", ""), Ok(vec![]));
        let c = set_general(&h, "Pay Hub", "").unwrap();
        assert_eq!(c, vec![("name".into(), json!("Hub"), json!("Pay Hub"))]);
        assert_eq!(general(&h).unwrap(), json!({"name": "Pay Hub", "description": ""}));
    }

    #[test]
    fn set_workflow_fields() {
        let (_, h) = hub("workflow");
        let w = workflow(&h).unwrap();
        let with = |k: &str, v: Value| {
            let mut x = w.clone();
            x[k] = v;
            x
        };
        let mut auto = w.clone();
        auto["gates"]["build"] = json!("auto");
        let mut missing = w.clone();
        missing["gates"].as_object_mut().unwrap().remove("test");
        assert_eq!(set_workflow(&h, &auto), Err((400, "gates.build".into())));
        assert_eq!(set_workflow(&h, &missing), Err((400, "gates".into())));
        assert_eq!(set_workflow(&h, &with("max_parallel", json!(0))), Err((400, "max_parallel".into())));
        assert_eq!(set_workflow(&h, &with("stage_timeout", json!("30"))), Err((400, "stage_timeout".into())));
        assert_eq!(set_workflow(&h, &json!({"gates": w["gates"]})), Err((400, "max_parallel".into())));
        assert_eq!(set_workflow(&h, &w), Ok(vec![]));
        let mut deploy = w.clone();
        deploy["gates"]["deploy"] = json!("delegated");
        let c = set_workflow(&h, &deploy).unwrap();
        assert_eq!(c, vec![("gates.deploy".into(), json!("human"), json!("delegated"))]);
        assert_eq!(config::gate_policy(&h, "deploy"), Ok(Some("delegated")));
    }

    #[test]
    fn audit_line_shape() {
        let (_, h) = hub("audit");
        audit(&h, "general", "name", json!("a"), json!("b")).unwrap();
        audit(&h, "access", "token", Value::Null, json!("token rotated")).unwrap();
        let text = std::fs::read_to_string(h.join(".dtech-aidlc").join("settings-audit.jsonl")).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        for l in &lines {
            let mut keys: Vec<&str> = l.as_object().unwrap().keys().map(String::as_str).collect();
            keys.sort();
            assert_eq!(keys, ["actor", "at", "group", "key", "new", "old"]);
            assert_eq!(l["actor"], "local");
        }
        assert_eq!(lines[1]["old"], Value::Null);
    }
}

//! `install` registers the repo in the machine-wide home (`DTECH_AIDLC_HOME`, always a temp dir here).
mod common;
use common::*;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

fn install(repo: &Path, home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .arg("install")
        .current_dir(repo)
        .env("DTECH_AIDLC_HOME", home)
        .output()
        .unwrap()
}

/// The registry rows as `registry.json` held them: `kind` only for a hub.
fn registry(home: &Path) -> Vec<Value> {
    dtech_aidlc_core::home::roots(home)
        .unwrap()
        .iter()
        .map(|r| {
            let mut row = serde_json::json!({"path": r.path, "name": r.name});
            if r.hub {
                row["kind"] = "hub".into();
            }
            row
        })
        .collect()
}

#[test]
fn install_registers_root_once_and_second_repo_adds_one() {
    let t = tmp();
    let (a, b, home) = (t.join("a"), t.join("b"), t.join("home"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    for _ in 0..2 {
        let out = install(&a, &home);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let roots = registry(&home);
    assert_eq!(roots.len(), 1);
    assert_eq!(
        roots[0]["path"],
        a.canonicalize().unwrap().to_str().unwrap()
    );
    assert!(roots[0]["name"].as_str().unwrap().starts_with('a'));
    assert!(install(&b, &home).status.success());
    assert_eq!(registry(&home).len(), 2);
}

#[test]
fn invalid_registry_is_an_error_and_untouched() {
    let t = tmp();
    let (repo, home) = (t.join("repo"), t.join("home"));
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("registry.json"), r#"{"roots": 5}"#).unwrap();
    let out = install(&repo, &home);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("registry.json"));
    assert_eq!(
        std::fs::read_to_string(home.join("registry.json")).unwrap(),
        r#"{"roots": 5}"#
    );
    assert!(!repo.join(".claude").exists());
}

#[test]
fn install_without_home_fails_and_leaves_repo_untouched() {
    let repo = tmp();
    let out = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .arg("install")
        .current_dir(&repo)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("DTECH_AIDLC_HOME")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("DTECH_AIDLC_HOME"));
    assert!(!repo.join(".claude").exists());
}

/// `monitor` prints the web Monitor's data as text, with no server: intents, events, a timeline.
#[test]
fn monitor_is_text() {
    let root = tmp();
    assert!(cli(&root, &["install"]).0);
    let (ok, out, err) = cli(&root, &["start", "Refund flow", "--json"]);
    assert!(ok, "{err}");
    let id = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (ok, out, err) = cli(&root, &["monitor"]);
    assert!(ok, "{err}");
    assert!(
        out.starts_with("Intents\nREPO")
            && out.contains(&id)
            && out.contains("plan 1/6")
            && out.contains("intent.started"),
        "{out}"
    );
    let (ok, out, _) = cli(&root, &["monitor", &id]);
    assert!(
        ok && out.contains("Timeline (times UTC)") && out.contains("intent.started"),
        "{out}"
    );
    let (ok, out, _) = cli(&root, &["monitor", "--limit", "1", "--json"]);
    assert!(
        ok && serde_json::from_str::<Value>(&out).unwrap()["events"]
            .as_array()
            .is_some_and(|e| !e.is_empty()),
        "{out}"
    );
    let (ok, _, err) = cli(&root, &["monitor", "--repo", "nope"]);
    assert!(!ok && err.contains("unknown --repo"), "{err}");
    let (ok, _, err) = cli(&root, &["monitor", "--port", "1"]);
    assert!(!ok && err.contains("unknown option --port"), "{err}");
}

fn init_hub(dir: &Path, home: &Path, name: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.args(["init", "--hub", dir.to_str().unwrap()]);
    if let Some(n) = name {
        c.args(["--name", n]);
    }
    c.current_dir(dir.parent().unwrap())
        .env("DTECH_AIDLC_HOME", home)
        .output()
        .unwrap()
}

#[test]
fn init_hub_twice_is_idempotent() {
    let t = tmp();
    let (hub, home) = (t.join("hub"), t.join("home"));
    let out = init_hub(&hub, &home, Some("Payments Hub"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cfg_path = hub.join(".dtech-aidlc/config.json");
    let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(cfg["name"], "Payments Hub");
    assert_eq!(cfg["description"], "");
    assert_eq!(
        cfg["gates"],
        serde_json::json!({"plan":"delegated","design":"delegated","build":"delegated","test":"delegated","deploy":"human","maintain":"human"})
    );
    assert_eq!(cfg["max_parallel"], 1);
    assert_eq!(cfg["stage_timeout"], "30m");
    let roots = registry(&home);
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["kind"], "hub");
    assert_eq!(
        roots[0]["path"],
        hub.canonicalize().unwrap().to_str().unwrap()
    );
    let (c1, r1) = (std::fs::read(&cfg_path).unwrap(), registry(&home));
    let out = init_hub(&hub, &home, Some("Payments Hub"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read(&cfg_path).unwrap(), c1);
    assert_eq!(registry(&home), r1);
}

#[test]
fn init_hub_on_a_repo_fails() {
    let t = tmp();
    let (repo, home) = (t.join("repo"), t.join("home"));
    std::fs::create_dir_all(&repo).unwrap();
    assert!(install(&repo, &home).status.success());
    let cfg = std::fs::read(repo.join(".dtech-aidlc/config.json")).unwrap();
    let out = init_hub(&repo, &home, None);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("registered as a repo"));
    assert_eq!(
        std::fs::read(repo.join(".dtech-aidlc/config.json")).unwrap(),
        cfg
    );
    assert!(registry(&home)[0].get("kind").is_none());
}

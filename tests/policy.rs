//! Gate policy snapshot (spec D7): `save()` copies the hub's `gates` value into the stage that
//! opens, and that value sticks when the config changes later.
mod common;
use common::*;
use dtech_aidlc_core::{config, intent};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const ALL: [&str; 6] = ["plan", "design", "build", "test", "deploy", "maintain"];

fn gates(over: &[(&str, &str)]) -> Value {
    let mut g: Map<String, Value> = config::DEFAULT_GATES
        .iter()
        .map(|(k, v)| ((*k).into(), json!(v)))
        .collect();
    for (k, v) in over {
        g.insert((*k).into(), json!(v));
    }
    Value::Object(g)
}

fn set_gates(root: &Path, over: &[(&str, &str)]) {
    let mut cfg = config::load(root).unwrap();
    cfg.insert("gates".into(), gates(over));
    config::write(root, &cfg).unwrap();
}

fn hub_root() -> PathBuf {
    let root = tmp();
    std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
    set_gates(&root, &[]);
    add_fixture_repo(&root);
    root
}

fn start(root: &Path) -> String {
    intent::start(root, "cli", "policy", None).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn state_bytes(root: &Path, id: &str) -> Vec<u8> {
    std::fs::read(intent::intent_dir(root, id).join("state.json")).unwrap()
}

fn policies(root: &Path, id: &str) -> Vec<(String, Value)> {
    let st = state(root, id);
    ALL.iter()
        .filter_map(|s| {
            st["stages"][*s]
                .get("policy")
                .map(|p| ((*s).to_owned(), p.clone()))
        })
        .collect()
}

fn strip_policies(root: &Path, id: &str) {
    let mut st = state(root, id);
    for s in ALL {
        st["stages"][s].as_object_mut().unwrap().remove("policy");
    }
    let p = intent::intent_dir(root, id).join("state.json");
    std::fs::write(p, serde_json::to_string_pretty(&st).unwrap()).unwrap();
}

#[test]
fn snapshot_on_stage_open() {
    let root = hub_root();
    let id = start(&root);
    assert_eq!(
        policies(&root, &id),
        vec![("plan".into(), json!("delegated"))]
    );
    set_gates(&root, &[("design", "human")]);
    pass_stage(&root, &id, "plan");
    let p = policies(&root, &id);
    assert_eq!(
        p,
        vec![
            ("plan".into(), json!("delegated")),
            ("design".into(), json!("human"))
        ]
    );
}

#[test]
fn snapshot_survives_config_change() {
    let root = hub_root();
    let id = start(&root);
    for s in ["plan", "design", "build", "test"] {
        pass_stage(&root, &id, s);
    }
    write_artifact(&root, &id, "deploy");
    intent::report(&root, "cli", Some(&id), "deploy").unwrap();
    assert_eq!(state(&root, &id)["stages"]["deploy"]["policy"], "human");
    set_gates(&root, &[("deploy", "delegated")]);
    assert_eq!(state(&root, &id)["stages"]["deploy"]["policy"], "human");
    let row = &intent::status(&root, Some(&id)).unwrap()["stages"][4];
    assert_eq!(
        (row["stage"].clone(), row["policy"].clone()),
        (json!("deploy"), json!("human"))
    );
    assert_eq!(
        row["revision"],
        state(&root, &id)["stages"]["deploy"]["revision"]
    );
    intent::approve(&root, &id, "deploy", Some("no remote")).unwrap();
    let e = &state(&root, &id)["stages"]["deploy"];
    assert_eq!(
        (e["status"].clone(), e["policy"].clone()),
        (json!("approved"), json!("human"))
    );
}

#[test]
fn no_policy_on_done_or_closed() {
    let root = hub_root();
    let id = start(&root);
    for s in &ALL[..5] {
        pass_stage(&root, &id, s);
    }
    write_artifact(&root, &id, "maintain");
    intent::report(&root, "cli", Some(&id), "maintain").unwrap();
    strip_policies(&root, &id);
    intent::approve(&root, &id, "maintain", None).unwrap();
    assert_eq!(state(&root, &id)["stage"], "done");
    assert_eq!(policies(&root, &id), vec![]);

    let id = start(&root);
    strip_policies(&root, &id);
    intent::close(&root, &id, "not needed").unwrap();
    assert_eq!(policies(&root, &id), vec![]);
}

#[test]
fn mode1_never_gets_policy() {
    for cfg in [None, Some("{}")] {
        let root = tmp();
        if let Some(text) = cfg {
            std::fs::create_dir_all(root.join(".dtech-aidlc")).unwrap();
            std::fs::write(config::path(&root), text).unwrap();
        }
        let id = start(&root);
        for s in ALL {
            pass_stage(&root, &id, s);
        }
        assert_eq!(state(&root, &id)["stage"], "done");
        assert_eq!(policies(&root, &id), vec![]);
        let rows = intent::status(&root, Some(&id)).unwrap()["stages"].clone();
        assert!(rows
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("policy").is_none()));
    }
}

#[test]
fn invalid_config_fails_closed() {
    let root = hub_root();
    let id = start(&root);
    pass_stage(&root, &id, "plan");
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    std::fs::write(config::path(&root), r#"{"gates":5}"#).unwrap();
    let before = state_bytes(&root, &id);
    let e = intent::approve(&root, &id, "design", None).unwrap_err();
    assert!(e.contains("config.json: gates"), "{e}");
    assert_eq!(state_bytes(&root, &id), before);
}

/// New in 2.15.0 (nit b): `save()` reads config.json, so in Mode 1 too an invalid config now
/// fails start, report, reject and back, writing nothing. `close` is unaffected: a closed intent
/// takes no snapshot.
#[test]
fn invalid_config_blocks_mode1_transitions() {
    let root = tmp();
    let id = start(&root);
    pass_stage(&root, &id, "plan");
    write_artifact(&root, &id, "design");
    intent::report(&root, "cli", Some(&id), "design").unwrap();
    std::fs::write(config::path(&root), "[1]").unwrap();
    let before = state_bytes(&root, &id);
    let errs = [
        intent::report(&root, "cli", Some(&id), "design").unwrap_err(),
        intent::reject(&root, &id, "design", "redo").unwrap_err(),
        intent::back(&root, &id, "plan", "redo").unwrap_err(),
    ];
    for e in errs {
        assert!(e.contains("not a JSON object"), "{e}");
    }
    assert_eq!(state_bytes(&root, &id), before);
    let folders = || {
        std::fs::read_dir(intent::intents_dir(&root))
            .unwrap()
            .count()
    };
    let n = folders();
    assert!(intent::start(&root, "cli", "another", None)
        .unwrap_err()
        .contains("not a JSON object"));
    assert_eq!(folders(), n, "a failed start leaves no intent folder");
    intent::close(&root, &id, "stop").unwrap();
}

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

fn registry(home: &Path) -> Vec<Value> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(home.join("registry.json")).unwrap()).unwrap();
    v["roots"].as_array().unwrap().clone()
}

#[test]
fn install_registers_root_once_and_second_repo_adds_one() {
    let t = tmp();
    let (a, b, home) = (t.join("a"), t.join("b"), t.join("home"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    for _ in 0..2 {
        let out = install(&a, &home);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let roots = registry(&home);
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0]["path"], a.canonicalize().unwrap().to_str().unwrap());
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
    assert_eq!(std::fs::read_to_string(home.join("registry.json")).unwrap(), r#"{"roots": 5}"#);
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

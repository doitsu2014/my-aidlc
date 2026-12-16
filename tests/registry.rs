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

#[test]
fn monitor_is_alias_of_serve() {
    use std::io::{BufRead, BufReader};
    let home = tmp().join("home");
    let p = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"))
        .args(["monitor", "--port", &p.to_string()])
        .current_dir(tmp())
        .env("DTECH_AIDLC_HOME", &home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut l = String::new();
        let _ = BufReader::new(err).read_line(&mut l);
        let _ = tx.send(l);
    });
    let line = rx.recv_timeout(std::time::Duration::from_secs(10));
    let _ = child.kill();
    let _ = child.wait();
    let line = line.expect("no startup line in time");
    let stored = std::fs::read_to_string(home.join("token")).unwrap().trim().to_owned();
    assert_eq!(line.trim_end(), format!("monitor: http://127.0.0.1:{p}/monitor#token={stored}  (Ctrl+C to stop)"));
}

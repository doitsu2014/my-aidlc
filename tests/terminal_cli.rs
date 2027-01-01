//! `dtech-aidlc terminal on|off|status`: the switch of Terminal view, on the machine only.

mod common;

use common::{audit_lines, tmp};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Output};

/// The command in a person's terminal: no name of an agent session is set.
fn terminal(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.arg("terminal")
        .args(args)
        .current_dir(home)
        .env("DTECH_AIDLC_HOME", home)
        .env_remove("CLAUDECODE")
        .env_remove("DTECH_AIDLC_INTENT");
    c
}

fn run(home: &Path, args: &[&str]) -> Output {
    terminal(home, args).output().unwrap()
}

fn status(home: &Path) -> Value {
    serde_json::from_slice(&run(home, &["status", "--json"]).stdout).unwrap()
}

#[test]
fn terminal_status_of_an_untouched_home_is_off() {
    let home = tmp();

    assert_eq!(
        status(&home),
        json!({"terminal": "off", "available": cfg!(unix), "skip_permissions": false})
    );
}

#[cfg(unix)]
#[test]
fn terminal_on_and_off_change_the_status_and_are_in_the_audit_log() {
    let home = tmp();

    assert!(run(&home, &["on"]).status.success());
    assert_eq!(status(&home)["terminal"], "on");
    assert!(run(&home, &["off"]).status.success());

    assert_eq!(status(&home)["terminal"], "off");
    let lines = audit_lines(&home, "machine", "terminal");
    let events: Vec<&Value> = lines.iter().map(|l| &l["event"]).collect();
    assert_eq!(events, ["on", "off"]);
    assert!(lines.iter().all(|l| l["via"] == "cli"));
}

#[test]
fn terminal_on_inside_a_stage_session_is_refused() {
    for name in ["DTECH_AIDLC_INTENT", "CLAUDECODE"] {
        let home = tmp();

        let out = terminal(&home, &["on"]).env(name, "1").output().unwrap();

        assert_eq!(out.status.code(), Some(1), "{name}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("only a person"));
        assert_eq!(status(&home)["terminal"], "off");
    }
}

#[cfg(windows)]
#[test]
fn terminal_on_on_windows_is_refused() {
    let home = tmp();

    let out = run(&home, &["on"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not available"));
    assert_eq!(status(&home)["terminal"], "off");
}

#[test]
fn terminal_with_wrong_arguments_shows_the_usage() {
    let home = tmp();

    for args in [&[][..], &["maybe"], &["on", "now"], &["on", "--hub", "x"]] {
        assert_eq!(run(&home, args).status.code(), Some(2), "{args:?}");
    }
}

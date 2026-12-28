//! Removing finished intents from the terminal: only a person may, the plan comes first, and the
//! text Monitor no longer lists them.
mod common;
use common::*;
use dtech_aidlc_core::util::git_path;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(git_path(dir))
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// The CLI in a plain terminal: an agent session may run these tests, so its variables go.
fn person(hub: &Path, args: &[&str]) -> (bool, String, String) {
    run(hub, args, &[])
}

fn run(hub: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.args(args).current_dir(hub);
    for k in ["CLAUDECODE", "DTECH_AIDLC_INTENT", "DTECH_AIDLC_ROOT"] {
        c.env_remove(k);
    }
    c.env("DTECH_AIDLC_HOME", test_home(hub))
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", test_home(hub).join("keychain"))
        .env("DTECH_AIDLC_TELEMETRY", "on")
        .envs(env.iter().copied());
    let out = c.output().unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// A registered hub with a clone of repo `web`.
fn hub() -> PathBuf {
    let hub = tmp();
    let (ok, _, err) = person(&hub, &["init", "--hub", ".", "--name", "Hub"]);
    assert!(ok, "{err}");
    std::fs::write(
        dtech_aidlc_core::repos::path(&hub),
        r#"{"repos":[{"name":"web","github":"acme/web","description":"Web"}]}"#,
    )
    .unwrap();
    let clone = hub.join(".dtech-aidlc/repos/web");
    std::fs::create_dir_all(&clone).unwrap();
    git(&clone, &["init", "-q", "-b", "main"]);
    std::fs::write(clone.join("README.md"), "web\n").unwrap();
    std::fs::write(clone.join(".gitignore"), "target/\n.env\n").unwrap();
    git(&clone, &["add", "."]);
    git(&clone, &["commit", "-q", "-m", "one"]);
    hub
}

/// An intent with a worktree that holds ignored files; closed unless `open`.
fn intent(hub: &Path, title: &str, open: bool) -> (String, PathBuf) {
    let (ok, out, err) = person(hub, &["start", title, "--json"]);
    assert!(ok, "{err}");
    let id = serde_json::from_str::<Value>(&out).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let wt = hub.join(".dtech-aidlc/worktrees").join(&id).join("web");
    std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
    git(
        &hub.join(".dtech-aidlc/repos/web"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("aidlc/{id}"),
            &git_path(&wt).to_string_lossy(),
        ],
    );
    std::fs::create_dir_all(wt.join("target")).unwrap();
    std::fs::write(wt.join("target/app"), "bin").unwrap();
    std::fs::write(wt.join(".env"), "KEY=1").unwrap();
    if !open {
        let (ok, _, err) = person(hub, &["close", &id, "--reason", "not needed"]);
        assert!(ok, "{err}");
    }
    (id, wt)
}

/// AC22
#[test]
fn agent_session_cannot_remove() {
    let hub = hub();
    let (id, wt) = intent(&hub, "Fix login", false);
    for name in ["CLAUDECODE", "DTECH_AIDLC_INTENT"] {
        for args in [
            &["intent", "remove", &id, "--yes"][..],
            &["intent", "remove", &id],
        ] {
            let (ok, out, err) = run(&hub, args, &[(name, "1")]);
            assert!(!ok && out.is_empty(), "{name}: {out}");
            assert!(err.contains("only a person can remove intents"), "{err}");
        }
    }
    // It is refused before the hub is looked for.
    let nowhere = tmp();
    let (_, _, err) = run(&nowhere, &["intent", "remove", "x"], &[("CLAUDECODE", "1")]);
    assert!(err.contains("only a person"), "{err}");
    assert!(wt.join("target/app").is_file());
    // Closing the intent wrote its state, so the state lock is there. Nothing was moved.
    let allowed = [".gitignore".to_owned(), format!("{id}.state.lock")];
    for entry in std::fs::read_dir(hub.join(".dtech-aidlc/worktrees/.trash")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(allowed.contains(&name), "{name}");
    }
}

/// AC25
#[test]
fn person_removes_from_the_terminal() {
    let hub = hub();
    let (id, wt) = intent(&hub, "Fix login", false);
    let (open_id, open_wt) = intent(&hub, "Still open", true);

    let (ok, out, err) = person(&hub, &["intent", "remove", &id]);
    assert!(ok, "{err}");
    for part in [
        "Fix login",
        &wt.display().to_string(),
        "target/",
        ".env",
        "Kept:",
        "Nothing was deleted. Add --yes to remove.",
    ] {
        assert!(out.contains(part), "{part} is missing: {out}");
    }
    assert!(wt.join("target/app").is_file());

    // One is refused: the other is removed all the same, and the command fails.
    let (ok, out, _) = person(
        &hub,
        &["intent", "remove", &open_id, &id, "--yes", "--json"],
    );
    assert!(!ok, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["removals"][0]["refused"]["code"], "intent_open");
    assert_eq!(
        v["removals"][1],
        json!({"id": id, "removed": true, "repos": [{"name": "web", "removed": true}]})
    );
    assert!(!wt.exists() && open_wt.is_dir());

    let (ok, out, _) = person(&hub, &["intent", "remove", &open_id, "--yes"]);
    assert!(!ok && out.contains("still open, at stage plan"), "{out}");
    let (ok, _, err) = person(&hub, &["intent", "remove"]);
    assert!(!ok && err.contains("wrong arguments"), "{err}");
    let (ok, out, _) = person(&hub, &["intent", "remove", "nope", "--yes"]);
    assert!(!ok && out.contains("no intent nope"), "{out}");
    let (ok, out, _) = person(&hub, &["intent", "remove", &id, "--yes"]);
    assert!(ok && out.contains(&format!("{id}: removed")), "{out}");

    let home = test_home(&hub);
    let lines = audit_lines(&home, &hub.to_string_lossy(), "removals");
    let found: Vec<_> = lines
        .iter()
        .map(|l| (l["outcome"].as_str().unwrap(), l["via"].as_str().unwrap()))
        .collect();
    assert_eq!(found, [("started", "cli"), ("removed", "cli")].repeat(2));
}

/// AC27
#[test]
fn text_monitor_hides_removed_intents() {
    let hub = hub();
    let (gone, _) = intent(&hub, "Fix login", false);
    let (kept, _) = intent(&hub, "Fix logout", false);
    let table = |out: &str| out.split("\nEvents").next().unwrap().to_owned();
    let (_, before, _) = person(&hub, &["monitor"]);
    assert!(table(&before).contains(&gone) && !before.contains("not listed"));

    let (ok, out, _) = person(&hub, &["intent", "remove", &gone, "--yes"]);
    assert!(ok, "{out}");
    let (_, after, _) = person(&hub, &["monitor"]);
    assert!(
        !table(&after).contains(&gone) && table(&after).contains(&kept),
        "{after}"
    );
    assert!(
        after.contains("1 removed intent is not listed. The events still count it."),
        "{after}"
    );
    // Its events stay, and one can still ask for it by name.
    let events = |text: &str| text.split("\nEvents").nth(1).unwrap().to_owned();
    assert!(events(&after).contains(&gone), "{after}");
    let (_, one, _) = person(&hub, &["monitor", &gone]);
    assert!(table(&one).contains(&gone), "{one}");
    let (_, out, _) = person(&hub, &["monitor", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v["removed"],
        json!([{"repo": v["events"][0]["repo"], "id": gone}])
    );
}

/// AC22: an edit that `git status` does not show is work too.
#[test]
fn hidden_edit_is_refused_in_the_terminal() {
    let hub = hub();
    for mark in ["skip-worktree", "assume-unchanged"] {
        let (id, wt) = intent(&hub, &format!("Mark {mark}"), false);
        git(&wt, &["update-index", &format!("--{mark}"), "README.md"]);
        std::fs::write(wt.join("README.md"), "edited\n").unwrap();
        let (ok, out, err) = person(&hub, &["intent", "remove", &id, "--yes"]);
        assert!(!ok, "{out}");
        let text = out + &err;
        for part in [id.as_str(), "`web`", &format!("README.md ({mark})")] {
            assert!(text.contains(part), "{part} is missing: {text}");
        }
        let (ok, out, _) = person(&hub, &["intent", "remove", &id, "--yes", "--json"]);
        assert!(!ok);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["removals"][0]["refused"]["code"], "hidden_edits", "{v}");
        assert_eq!(
            std::fs::read_to_string(wt.join("README.md")).unwrap(),
            "edited\n"
        );
    }
}

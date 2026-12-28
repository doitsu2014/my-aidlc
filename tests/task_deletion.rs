//! Deleting a task from the terminal: the plan comes first and deletes nothing, a code confirms
//! it, unsaved work needs a second code, and only a person may do it.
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

/// The CLI in `hub`; an agent session may run these tests, so its variables go.
fn command(hub: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dtech-aidlc"));
    c.args(args).current_dir(hub);
    for k in ["CLAUDECODE", "DTECH_AIDLC_INTENT", "DTECH_AIDLC_ROOT"] {
        c.env_remove(k);
    }
    let home = test_home(hub);
    c.env("DTECH_AIDLC_HOME", &home)
        .env("DTECH_AIDLC_FAKE_KEYCHAIN", home.join("keychain"))
        .env("DTECH_AIDLC_GH", home.join("gh"))
        .env("DTECH_AIDLC_CLAUDE", home.join("claude"))
        .env("DTECH_AIDLC_TELEMETRY", "on");
    c
}

/// `(exit code, stdout, stderr)`
fn run(hub: &Path, args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let out = command(hub, args)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn person(hub: &Path, args: &[&str]) -> (i32, String, String) {
    run(hub, args, &[])
}

fn json_of(hub: &Path, args: &[&str]) -> Value {
    let (_, out, err) = person(hub, &[args, &["--json"]].concat());
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?}: {e}: {out}{err}"))
}

/// A registered hub with clones of `web` and `app`, and a fake `gh` that logs its calls.
fn hub() -> PathBuf {
    let hub = tmp();
    let (code, _, err) = person(&hub, &["init", "--hub", ".", "--name", "Hub"]);
    assert_eq!(code, 0, "{err}");
    std::fs::write(
        dtech_aidlc_core::repos::path(&hub),
        r#"{"repos":[{"name":"web","github":"acme/web","description":"Web"},
            {"name":"app","github":"acme/app","description":"App"}]}"#,
    )
    .unwrap();
    for repo in ["web", "app"] {
        let clone = clone_of(&hub, repo);
        std::fs::create_dir_all(&clone).unwrap();
        git(&clone, &["init", "-q", "-b", "main"]);
        std::fs::write(clone.join("README.md"), "one\n").unwrap();
        std::fs::write(clone.join(".gitignore"), "target/\n.env\n").unwrap();
        git(&clone, &["add", "."]);
        git(&clone, &["commit", "-q", "-m", "one"]);
        git(&clone, &["update-ref", "refs/remotes/origin/main", "main"]);
    }
    #[cfg(unix)]
    for (name, text) in [
        ("gh", include_str!("fixtures/fake-gh.sh")),
        ("claude", include_str!("fixtures/fake-claude.sh")),
    ] {
        use std::os::unix::fs::PermissionsExt;
        let home = test_home(&hub);
        let path = home.join(name);
        std::fs::write(&path, text.replace("__DIR__", home.to_str().unwrap())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    hub
}

fn clone_of(hub: &Path, repo: &str) -> PathBuf {
    hub.join(".dtech-aidlc/repos").join(repo)
}

fn worktree(hub: &Path, id: &str, repo: &str) -> PathBuf {
    hub.join(".dtech-aidlc/worktrees").join(id).join(repo)
}

fn task(hub: &Path, title: &str) -> String {
    let t = json_of(hub, &["task", "new", title]);
    t["id"].as_str().unwrap().to_owned()
}

/// An intent of `task` with clean worktrees of both repos.
fn intent(hub: &Path, task: &str, title: &str) -> String {
    let v = json_of(hub, &["start", title, "--task", task]);
    let id = v["id"].as_str().unwrap().to_owned();
    for repo in ["web", "app"] {
        let wt = worktree(hub, &id, repo);
        std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
        let (branch, at) = (format!("aidlc/{id}"), git_path(&wt));
        let at = at.to_string_lossy();
        let args = ["worktree", "add", "-q", "-b", &branch, &at];
        git(&clone_of(hub, repo), &args);
    }
    id
}

/// Marks every stage approved.
fn finish(hub: &Path, id: &str) {
    let mut st = state(hub, id);
    for s in dtech_aidlc_core::stages::STAGES {
        st["stages"][s.id] = json!({"status": "approved"});
    }
    let path = dtech_aidlc_core::intent::intent_dir(hub, id).join("state.json");
    std::fs::write(path, st.to_string()).unwrap();
}

/// The arguments of the `dtech-aidlc` command that `out` tells a person to run.
fn printed_command(out: &str) -> Vec<String> {
    let line = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("dtech-aidlc "))
        .unwrap_or_else(|| panic!("no command in {out}"));
    line.split(' ').map(str::to_owned).collect()
}

fn run_printed(hub: &Path, out: &str) -> (i32, String, String) {
    let args = printed_command(out);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    person(hub, &args)
}

/// Files, git's lists and the task list: what no refusal may change.
fn standing(hub: &Path) -> (Vec<String>, Vec<String>, Value) {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_name() == ".trash" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), out);
            }
            let text = std::fs::read(e.path()).unwrap_or_default();
            out.push(format!("{} {:?}", e.path().display(), text));
        }
    }
    let mut files = Vec::new();
    walk(&hub.join(".dtech-aidlc/worktrees"), &mut files);
    walk(&hub.join(".dtech-aidlc/intents"), &mut files);
    files.sort();
    let lists = ["web", "app"].map(|r| git(&clone_of(hub, r), &["worktree", "list"]));
    (files, lists.to_vec(), json_of(hub, &["task", "list"]))
}

/// AC1, AC2, AC3, AC4
#[test]
fn person_deletes_a_task_with_the_code_of_its_plan() {
    let hub = hub();
    let old = task(&hub, "Old idea");
    let (open, done) = (intent(&hub, &old, "Open"), intent(&hub, &old, "Done"));
    finish(&hub, &done);
    let other = task(&hub, "Other");
    let kept = intent(&hub, &other, "Kept");
    let wt = worktree(&hub, &open, "web");
    std::fs::create_dir_all(wt.join("target")).unwrap();
    std::fs::write(wt.join("target/app"), "bin").unwrap();
    std::fs::write(wt.join(".env"), "KEY=1").unwrap();

    let before = standing(&hub);
    let (code, plan, err) = person(&hub, &["task", "delete", &old]);
    assert_eq!(code, 0, "{err}");
    let paths =
        [&open, &done].map(|i| ["web", "app"].map(|r| worktree(&hub, i, r).display().to_string()));
    for part in paths.as_flattened() {
        assert!(plan.contains(part), "{part} is missing: {plan}");
    }
    for part in [
        "Old idea",
        "closes the intent",
        "git-ignored: .env",
        "git-ignored: target/",
        "Kept: the intents and their files, their branches and pull requests, their telemetry.",
        "leave the Monitor list",
        "Nothing was deleted.",
    ] {
        assert!(plan.contains(part), "{part} is missing: {plan}");
    }
    assert_eq!(plan.matches("closes the intent").count(), 1, "{plan}");
    assert!(before == standing(&hub), "the plan changed something");

    let branches = || {
        ["web", "app"]
            .map(|r| git(&clone_of(&hub, r), &["show-ref"]))
            .to_vec()
    };
    let refs = branches();
    let (code, out, err) = run_printed(&hub, &plan);
    assert_eq!(code, 0, "{out}{err}");
    for part in [&format!("{old}: deleted"), &format!("closed: {open}")] {
        assert!(out.contains(part), "{part} is missing: {out}");
    }
    for i in [&open, &done] {
        assert!(!worktree(&hub, i, "").exists());
        for repo in ["web", "app"] {
            let list = git(&clone_of(&hub, repo), &["worktree", "list"]);
            assert!(!list.contains(&format!("worktrees/{i}/")), "{list}");
        }
    }
    let (code, _, err) = person(&hub, &["task", "show", &old]);
    assert!(code == 1 && err.contains("no task"), "{err}");
    assert_eq!(
        state(&hub, &open)["closed"]["reason"],
        format!("task {old} was deleted")
    );
    assert_eq!(state(&hub, &open)["history"][0]["via"], "cli");
    // Kept: the other task, every branch, and no pull request was touched.
    assert_eq!(branches(), refs);
    assert!(worktree(&hub, &kept, "web").join("README.md").is_file());
    assert_eq!(json_of(&hub, &["task", "list"])[0]["id"], other.as_str());
    assert!(!test_home(&hub).join("gh.log").exists(), "gh was called");

    let lines = audit_lines(&test_home(&hub), &hub.to_string_lossy(), "removals");
    assert_eq!(lines.len(), 4);
    assert!(lines
        .iter()
        .all(|l| l["via"] == "cli" && l["task"] == old.as_str()));
}

/// AC10
#[test]
fn unsaved_work_needs_the_second_code() {
    let hub = hub();
    let old = task(&hub, "Old idea");
    let id = intent(&hub, &old, "Open");
    std::fs::write(worktree(&hub, &id, "app").join("notes.txt"), "mine").unwrap();
    let before = standing(&hub);
    let (_, plan, _) = person(&hub, &["task", "delete", &old]);
    assert!(plan.contains("Unsaved work was found"), "{plan}");
    let (code, out, _) = run_printed(&hub, &plan);
    assert_eq!(code, 1, "{out}");
    for part in [&*id, "app", "file: notes.txt", "--discard-unsaved"] {
        assert!(out.contains(part), "{part} is missing: {out}");
    }
    assert!(before == standing(&hub));

    // No code, a wrong one, or one without the other delete nothing.
    let command = printed_command(&out);
    let [plan_code, losses] = [&command[4], &command[6]];
    let base = ["task", "delete", &old];
    let wrong: [(&[&str], i32); 4] = [
        (&["--discard-unsaved", losses], 2),
        (&["--confirm", plan_code, "--discard-unsaved", "wrong"], 1),
        (&["--confirm", "wrong", "--discard-unsaved", losses], 1),
        (&["--confirm", plan_code, "--yes"], 2),
    ];
    for (args, expected) in wrong {
        let (code, out, err) = person(&hub, &[&base[..], args].concat());
        assert_eq!(code, expected, "{args:?}: {out}{err}");
        assert!(before == standing(&hub), "{args:?}");
    }
    let (code, out, err) = run_printed(&hub, &out);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!worktree(&hub, &id, "").exists());
}

/// AC10: stopping the session changes the plan, so the printed command has the new code.
#[cfg(unix)]
#[test]
fn printed_command_works_after_a_stopped_session() {
    let hub = hub();
    let old = task(&hub, "Old idea");
    let id = intent(&hub, &old, "Open");
    std::fs::write(worktree(&hub, &id, "app").join("notes.txt"), "mine").unwrap();
    std::fs::write(test_home(&hub).join("fake.mode"), "sleep").unwrap();
    let mut runner = command(&hub, &["hub", "run"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let plan = loop {
        let (_, plan, _) = person(&hub, &["task", "delete", &old]);
        if plan.contains("stops its running session") {
            break plan;
        }
        let late = start.elapsed() > std::time::Duration::from_secs(30);
        if late {
            let _ = runner.kill();
        }
        assert!(!late, "no session started: {plan}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let first = run_printed(&hub, &plan);
    let second = run_printed(&hub, &first.1);
    std::fs::write(test_home(&hub).join("stop"), "").unwrap();
    runner.kill().unwrap();
    runner.wait().unwrap();
    assert_eq!(first.0, 1, "{first:?}");
    assert!(
        first.1.contains("was stopped and stays paused"),
        "{first:?}"
    );
    assert_ne!(printed_command(&plan)[4], printed_command(&first.1)[4]);
    assert_eq!(second.0, 0, "{second:?}");
}

#[test]
fn json_is_the_answer_of_all_three_forms() {
    let hub = hub();
    let old = task(&hub, "Old idea");
    let id = intent(&hub, &old, "Open");
    std::fs::write(worktree(&hub, &id, "app").join("notes.txt"), "mine").unwrap();
    let plan = json_of(&hub, &["task", "delete", &old]);
    assert_eq!(plan["intents"][0]["id"], id.as_str());
    let code = plan["plan"].as_str().unwrap();
    let args = ["task", "delete", &old, "--confirm", code];
    let refused = json_of(&hub, &args);
    assert_eq!(
        (&refused["error"], &refused["changed"], &refused["paused"]),
        (&json!("unsaved_work"), &json!(false), &json!([]))
    );
    let losses = refused["losses_code"].as_str().unwrap();
    let done = json_of(&hub, &[&args[..], &["--discard-unsaved", losses]].concat());
    assert_eq!(
        (&done["deleted"], &done["closed"], &done["warnings"]),
        (&json!(true), &json!([id]), &json!([]))
    );
    let (code, _, err) = person(&hub, &["task", "delete", "t-0099", "--json"]);
    assert!(code == 1 && err.contains("no task t-0099"), "{err}");
}

/// AC26
#[test]
fn agent_session_cannot_delete_a_task() {
    let hub = hub();
    let old = task(&hub, "Old idea");
    intent(&hub, &old, "Open");
    let plan = json_of(&hub, &["task", "delete", &old]);
    let code = plan["plan"].as_str().unwrap();
    let before = standing(&hub);
    let nowhere = tmp();
    for name in ["CLAUDECODE", "DTECH_AIDLC_INTENT"] {
        for args in [
            &["task", "delete", &old][..],
            &["task", "delete", &old, "--confirm", code],
            &[
                "task",
                "delete",
                &old,
                "--confirm",
                code,
                "--discard-unsaved",
                "x",
            ],
        ] {
            // Also where there is no hub: nothing is looked for.
            for dir in [&hub, &nowhere] {
                let (code, out, err) = run(dir, args, &[(name, "1")]);
                assert!(code == 1 && out.is_empty(), "{name} {args:?}: {out}");
                assert!(err.contains("only a person can delete tasks"), "{err}");
            }
        }
    }
    assert!(before == standing(&hub));
}

/// A hub of this process's home, for the tests of images.
#[cfg(unix)]
fn image_hub() -> PathBuf {
    let dir = tmp();
    let hub = dir.join("hub");
    dtech_aidlc_core::hub::init(&dir.join("home"), &hub, Some("Hub")).unwrap();
    hub.canonicalize().unwrap()
}

/// Everything Claude Code can keep of one session, with made-up image bytes.
#[cfg(unix)]
fn leave_copies(dir: &Path, session: &str) -> [PathBuf; 4] {
    let project = dir.join("claude/projects/p");
    let files = [
        project.join(format!("{session}.jsonl")),
        project.join(session).join("subagents/agent-1.jsonl"),
        project.join(session).join("tool-results/1.txt"),
        dir.join("tmp/claude-1000/x")
            .join(session)
            .join("images/1.png"),
    ];
    for f in &files {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "image bytes").unwrap();
    }
    files
}

/// A task with an image and one recorded session with its copies. The ids are random.
#[cfg(unix)]
fn task_with_session(hub: &Path, dir: &Path) -> (String, [PathBuf; 4]) {
    use dtech_aidlc_core::{images, util};
    let task = task_with_image(hub, "With an image");
    let session = util::uuid_v4().unwrap();
    let files = leave_copies(dir, &session);
    let record = images::Session {
        task: task.clone(),
        session,
        config: dir.join("claude"),
        tmp: dir.join("tmp"),
    };
    images::record_session(hub, &record).unwrap();
    (task, files)
}

#[cfg(unix)]
fn delete_now(hub: &Path, task: &str) -> Value {
    use dtech_aidlc_core::audit::Via;
    use dtech_aidlc_core::task_deletion::{delete, plan, Confirmed};
    let shown = plan(hub, task).unwrap();
    assert_eq!(
        (&shown["images"], &shown["transcripts"]),
        (&json!(1), &json!(1))
    );
    let confirmed = Confirmed {
        plan: shown["plan"].as_str().unwrap(),
        losses: None,
    };
    let done = delete(hub, task, Via::Cli, confirmed).unwrap();
    assert_eq!(done["deleted"], true, "{done}");
    done
}

/// AC13: a second task, and a session without images, keep all of theirs.
#[cfg(unix)]
#[test]
fn delete_removes_images_and_their_transcripts_only() {
    use dtech_aidlc_core::images::{self, Owner};
    let hub = image_hub();
    let dir = hub.parent().unwrap().to_owned();
    let (gone, gone_files) = task_with_session(&hub, &dir);
    let (kept, kept_files) = task_with_session(&hub, &dir);
    let plain_files = leave_copies(&dir, &dtech_aidlc_core::util::uuid_v4().unwrap());

    let done = delete_now(&hub, &gone);

    assert_eq!(done["warnings"], json!([]));
    assert!(gone_files.iter().all(|f| !f.exists()));
    let folder = |f: &PathBuf| f.with_extension("").exists();
    assert!(!folder(&gone_files[0]), "the session's folder is left");
    assert!(!gone_files[3].ancestors().nth(2).unwrap().exists());
    assert_eq!(images::of_task(&hub, &gone).unwrap(), []);
    let images_of = |t: &str| images::owner_folder(&hub, Owner::Task(t)).unwrap();
    assert!(!images_of(&gone).exists());
    assert_eq!(images::sessions(&hub, &gone).unwrap(), []);
    assert!(kept_files.iter().chain(&plain_files).all(|f| f.is_file()));
    assert_eq!(images::of_task(&hub, &kept).unwrap().len(), 1);
    assert_eq!(std::fs::read_dir(images_of(&kept)).unwrap().count(), 1);
    assert_eq!(images::sessions(&hub, &kept).unwrap().len(), 1);
}

/// AC13: what is left is named, its record stays, and the next start deletes it.
#[cfg(unix)]
#[test]
fn failed_transcript_deletion_is_tried_again() {
    use dtech_aidlc_core::{images, util};
    use std::os::unix::fs::symlink;
    let hub = image_hub();
    let dir = hub.parent().unwrap().to_owned();
    let (task, files) = task_with_session(&hub, &dir);
    // A link below the recorded folder is not followed.
    let (project, away) = (dir.join("claude/projects/p"), dir.join("away"));
    std::fs::rename(&project, &away).unwrap();
    symlink(&away, &project).unwrap();

    let done = delete_now(&hub, &task);

    let warning = done["warnings"][0].as_str().unwrap();
    assert!(warning.contains("next start"), "{warning}");
    assert_eq!(images::sessions(&hub, &task).unwrap().len(), 1);
    assert!(files[0].is_file() && files[1].is_file());
    assert!(!files[3].exists());

    std::fs::remove_file(&project).unwrap();
    std::fs::rename(&away, &project).unwrap();
    images::sweep(&hub, util::now_ms()).unwrap();
    assert!(files.iter().all(|f| !f.exists()));
    assert_eq!(images::sessions(&hub, &task).unwrap(), []);
}

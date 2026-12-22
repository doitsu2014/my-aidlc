//! Removing a finished intent: its worktrees are deleted, on disk and in git's worktree list, and
//! its row leaves Monitor. The intent folder, the branches and the telemetry stay.
//!
//! A worktree is never deleted in place. All of them move out of `worktrees/<id>` in one rename,
//! are checked a second time, and only then deleted, so `worktrees/<id>` always holds complete
//! worktrees or does not exist. The folder's name in the trash says what a later try has to do
//! with it (`worktree::Places`): `checking` goes back, `delete-<ms>` may only be deleted.

use crate::ask::{refuse, Refused};
use crate::worktree::{self, Places, Tree};
use crate::{changes, intent, runner, util};
use serde_json::{json, Value};
use std::path::Path;

/// The most ignored folders named per worktree. Ignored files are always all named.
const FOLDERS_MAX: usize = 20;
/// Folders that only hold build output. They sort last, so they are cut first.
const BUILD_FOLDERS: [&str; 5] = ["target", "node_modules", "dist", ".next", "__pycache__"];

/// What [`remove`] would delete, or why it would refuse: `{id, title, stage, worktrees: [{repo,
/// path, ignored, ignored_more}], unfinished, refused}`. Changes nothing.
pub fn plan(hub: &Path, id: &str) -> Result<Value, Refused> {
    let st = state(hub, id)?;
    let checked = finished(id, &st)
        .and_then(|()| no_session(hub, id))
        .and_then(|()| planned(hub, id));
    let (worktrees, unfinished, refused) = match checked {
        Ok((worktrees, unfinished)) => (worktrees, unfinished, Value::Null),
        Err(e) if e.status == 409 => (
            Vec::new(),
            false,
            json!({"code": e.code, "message": e.message}),
        ),
        Err(e) => return Err(e),
    };
    Ok(
        json!({"id": id, "title": st["title"], "stage": intent::current(&st),
        "worktrees": worktrees, "unfinished": unfinished, "refused": refused}),
    )
}

/// The worktrees with their ignored files, and whether only left-overs of an earlier removal are
/// there.
fn planned(hub: &Path, id: &str) -> Result<(Vec<Value>, bool), Refused> {
    let places = places(hub, id)?;
    worktree::can_put_back(&places)?;
    let trees = check_files(hub, id)?;
    let no_folder = worktree::is_absent(&places.live) && worktree::is_absent(&places.checking);
    let unfinished = no_folder && (!trees.is_empty() || !places.deleting().is_empty());
    let mut rows = Vec::new();
    for t in trees.iter().filter(|t| t.exists) {
        let (ignored, more) = ignored(t).map_err(|m| worktree::git_failed(&t.repo, &m))?;
        rows.push(
            json!({"repo": t.repo, "path": t.path.display().to_string(), "ignored": ignored,
            "ignored_more": more}),
        );
    }
    Ok((rows, unfinished))
}

/// The git-ignored files and folders of a worktree, and how many folders were left out. Files come
/// first and are never cut: one can be a local `.env`.
fn ignored(t: &Tree) -> Result<(Vec<String>, usize), String> {
    let out = t.look().read(&[
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ])?;
    let mut all: Vec<&str> = changes::nul_parts(&out).collect();
    all.sort_unstable();
    let named = all.clone();
    // git also lists a folder that is not ignored itself when all its files are: they are named.
    all.retain(|p| {
        !p.ends_with('/') || !named.iter().any(|q| q.len() > p.len() && q.starts_with(p))
    });
    let (mut folders, files): (Vec<&str>, Vec<&str>) =
        all.into_iter().partition(|p| p.ends_with('/'));
    folders.sort_by_key(|p| {
        let name = p.trim_end_matches('/').rsplit('/').next();
        name.is_some_and(|n| BUILD_FOLDERS.contains(&n))
    });
    let more = folders.len().saturating_sub(FOLDERS_MAX);
    folders.truncate(FOLDERS_MAX);
    let shown = files.into_iter().chain(folders).map(str::to_owned);
    Ok((shown.collect(), more))
}

fn places(hub: &Path, id: &str) -> Result<Places, Refused> {
    Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))
}

fn state(hub: &Path, id: &str) -> Result<Value, Refused> {
    if !util::valid_id(id) || !intent::intent_dir(hub, id).join("state.json").is_file() {
        return Err(refuse(404, "no_intent", format!("no intent {id}")));
    }
    intent::state(hub, id).map_err(|m| refuse(500, "state_unavailable", m))
}

fn finished(id: &str, st: &Value) -> Result<(), Refused> {
    match intent::current(st) {
        intent::DONE | intent::CLOSED => Ok(()),
        stage => Err(refuse(
            409,
            "intent_open",
            format!("`{id}` is still open, at stage {stage}. Close it first."),
        )),
    }
}

/// Refuses while a session of the hub may still work in the worktrees.
fn no_session(hub: &Path, id: &str) -> Result<(), Refused> {
    let run = runner::load(hub, id).map_err(|m| refuse(500, "runner_unavailable", m))?;
    let Some(run) = run else { return Ok(()) };
    #[cfg(unix)]
    let alive = crate::runner_loop::session_alive(&run);
    #[cfg(not(unix))]
    let alive = false;
    if run.is_live() || alive {
        return Err(refuse(
            409,
            "session_running",
            format!(
                "A session of `{id}` is still running. Wait until it has stopped, then try again."
            ),
        ));
    }
    Ok(())
}

/// Checks that deleting the intent's worktrees loses no work, in every repo, and returns them.
/// Works on the folder where it is now, in place or moved aside.
fn check_files(hub: &Path, id: &str) -> Result<Vec<Tree>, Refused> {
    let trees = worktree::trees(hub, id)?;
    for t in &trees {
        check_tree(t)?;
    }
    Ok(trees)
}

fn check_tree(t: &Tree) -> Result<(), Refused> {
    let repo = &t.repo;
    let git_failed = |m: String| worktree::git_failed(repo, &m);
    if let Some(inner) = t.nested.first() {
        return Err(refuse(
            409,
            "nested_worktree",
            format!("`{repo}`: `{inner}` is another git worktree inside this one. Save what you need, run `git worktree remove {inner}`, then remove the intent again."),
        ));
    }
    let mut submodules = Vec::new();
    if t.exists {
        if !worktree::is_own_tree(t) {
            return Err(worktree::not_a_worktree(repo, &t.folder));
        }
        submodules = initialised_submodules(t).map_err(git_failed)?;
        let changed = changes::changed_files(&t.look()).map_err(git_failed)?;
        // A submodule with commits of its own shows as a change: name the submodule instead.
        if !changed.is_empty() && !changed.iter().any(|f| submodules.contains(f)) {
            return Err(refuse(
                409,
                "uncommitted_files",
                format!(
                    "`{repo}` has files that are not committed: {}. Commit or delete them, then remove the intent again.",
                    changes::listed(&changed)
                ),
            ));
        }
    }
    if t.detached && !is_saved(t).map_err(git_failed)? {
        return Err(refuse(
            409,
            "unsaved_commits",
            format!(
                "`{repo}`: commit {} is on no branch, remote branch or tag, so removing the worktree would lose it. Save it, for example with `git branch <name> {0}`, then remove the intent again.",
                t.head.get(..12).unwrap_or(&t.head)
            ),
        ));
    }
    if let Some(reason) = &t.locked {
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!(" ({reason})")
        };
        return Err(refuse(
            409,
            "worktree_locked",
            format!(
                "`{repo}`: the worktree is locked in git{reason}. Run `git worktree unlock {}`, then remove the intent again.",
                t.listed
            ),
        ));
    }
    let has_git_data = t
        .git_dir
        .as_ref()
        .is_some_and(|d| !worktree::is_absent(&d.join("modules")));
    if has_git_data || !submodules.is_empty() {
        return Err(refuse(
            409,
            "has_submodules",
            format!(
                "`{repo}`: the worktree has a submodule{}, whose own commits would be lost. Push them, remove the worktree yourself, then remove the intent again.",
                submodules.first().map(|p| format!(" at `{p}`")).unwrap_or_default()
            ),
        ));
    }
    Ok(())
}

/// The submodules of the worktree that hold files.
fn initialised_submodules(t: &Tree) -> Result<Vec<String>, String> {
    let out = t.look().read(&["ls-files", "--stage", "-z"])?;
    // `<mode> <object> <stage>\t<path>`; a submodule has mode 160000.
    Ok(changes::nul_parts(&out)
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| Some(l.split_once('\t')?.1.to_owned()))
        .filter(|p| {
            std::fs::read_dir(t.folder.join(p)).is_ok_and(|mut files| files.next().is_some())
        })
        .collect())
}

/// Whether a branch, remote branch or tag contains the worktree's commit.
fn is_saved(t: &Tree) -> Result<bool, String> {
    let refs = worktree::git(
        &t.base,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            &t.head,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    )?;
    Ok(!refs.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests::{repo, sh};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    /// A hub with a finished intent `x` that has clean worktrees of `a` and `b`.
    fn done(name: &str) -> PathBuf {
        let hub = intent::tests::at_build(name);
        finish(&hub, "x");
        hub
    }

    fn state_path(hub: &Path, id: &str) -> PathBuf {
        intent::intent_dir(hub, id).join("state.json")
    }

    /// Marks every stage approved, as the last gate does.
    fn finish(hub: &Path, id: &str) {
        let mut st = intent::state(hub, id).unwrap();
        for s in crate::stages::STAGES {
            st["stages"][s.id] = json!({"status": "approved"});
        }
        st["stage"] = json!("done");
        std::fs::write(state_path(hub, id), st.to_string()).unwrap();
    }

    fn live(hub: &Path) -> PathBuf {
        hub.join(".dtech-aidlc/worktrees/x")
    }

    fn trash(hub: &Path) -> PathBuf {
        hub.join(".dtech-aidlc/worktrees/.trash/x")
    }

    fn base(hub: &Path, name: &str) -> PathBuf {
        hub.join(".dtech-aidlc/repos").join(name)
    }

    fn worktree_list(hub: &Path, name: &str) -> String {
        sh(&base(hub, name), &["worktree", "list", "--porcelain"])
    }

    /// Makes `patterns` ignored in both clones and their worktrees.
    fn ignore(hub: &Path, patterns: &str) {
        for name in ["a", "b"] {
            let file = base(hub, name).join(".git/info/exclude");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, patterns).unwrap();
        }
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Every path under `dir` with its bytes; a link is not followed.
    fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let rel = util::rel(root, &e.path());
                if e.file_type().unwrap().is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    walk(root, &e.path(), out);
                } else {
                    out.insert(rel, std::fs::read(e.path()).unwrap_or_default());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    /// The code `plan` refuses with; checks that planning changed nothing.
    fn refused(hub: &Path) -> (String, String) {
        let before = (
            snapshot(&live(hub)),
            worktree_list(hub, "a"),
            worktree_list(hub, "b"),
        );
        let p = plan(hub, "x").unwrap();
        let after = (
            snapshot(&live(hub)),
            worktree_list(hub, "a"),
            worktree_list(hub, "b"),
        );
        assert!(before == after, "planning changed something");
        assert_eq!(p["worktrees"], json!([]), "{p}");
        let text = |k: &str| p["refused"][k].as_str().unwrap_or_default().to_owned();
        (text("code"), text("message"))
    }

    // ---- The plan ----

    /// AC3
    #[test]
    fn plan_lists_worktrees_and_ignored_files() {
        let hub = done("rm-plan");
        ignore(&hub, "target/\n.env\n");
        write(live(&hub).join("a/target/debug/app"), "bin");
        write(live(&hub).join("a/.env"), "KEY=1");
        write(live(&hub).join("a/conf/.env"), "KEY=2");
        let p = plan(&hub, "x").unwrap();
        assert_eq!(
            (&p["id"], &p["title"], &p["stage"]),
            (&json!("x"), &json!("X"), &json!("done"))
        );
        assert_eq!(
            (&p["unfinished"], &p["refused"]),
            (&json!(false), &Value::Null)
        );
        assert_eq!(
            p["worktrees"],
            json!([
                {"repo": "a", "path": live(&hub).join("a").display().to_string(),
                 "ignored": [".env", "conf/.env", "target/"], "ignored_more": 0},
                {"repo": "b", "path": live(&hub).join("b").display().to_string(),
                 "ignored": [], "ignored_more": 0},
            ])
        );
        // Planning takes no lock and makes no trash folder.
        assert!(!trash(&hub).parent().unwrap().exists());
        assert_eq!(plan(&hub, "nope").unwrap_err().status, 404);
        assert_eq!(plan(&hub, "../x").unwrap_err().status, 404);
    }

    /// AC3
    #[test]
    fn plan_cuts_folders_but_never_files() {
        let hub = done("rm-cut");
        ignore(&hub, "cache-*/\ntarget/\n.env\n*.local\n");
        for i in 0..24 {
            write(live(&hub).join(format!("a/cache-{i:02}/f")), "x");
        }
        write(live(&hub).join("a/target/f"), "x");
        write(live(&hub).join("a/.env"), "x");
        write(live(&hub).join("a/conf/.env"), "x");
        for i in 0..30 {
            write(live(&hub).join(format!("a/{i:02}.local")), "x");
        }
        let p = plan(&hub, "x").unwrap();
        let row = &p["worktrees"][0];
        let shown: Vec<&str> = row["ignored"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(row["ignored_more"], 5, "25 folders, 20 shown");
        assert_eq!(shown.len(), 32 + 20);
        assert!(shown[..32].contains(&".env") && shown[..32].contains(&"conf/.env"));
        assert!(shown[32..].iter().all(|p| p.starts_with("cache-")));
    }

    // ---- Why a removal is refused ----

    /// AC7
    #[test]
    fn remove_open_intent_is_refused() {
        let hub = intent::tests::at_build("rm-planopen");
        let (code, message) = refused(&hub);
        assert_eq!(code, "intent_open");
        assert!(message.contains("stage build"), "{message}");
    }

    fn set_run(hub: &Path, f: impl FnOnce(&mut runner::Run)) {
        runner::enqueue(hub, "x", 1).unwrap();
        runner::update(hub, "x", |cur| -> Result<runner::Run, ()> {
            let mut r = cur.unwrap();
            f(&mut r);
            Ok(r)
        })
        .unwrap()
        .unwrap();
    }

    /// AC8
    #[test]
    fn remove_with_live_session_is_refused() {
        let hub = done("rm-session");
        for (state, pid) in [("running", None), ("running", Some(1)), ("paused", Some(1))] {
            set_run(&hub, |r| {
                r.state = state.into();
                r.pid = pid;
            });
            assert_eq!(refused(&hub).0, "session_running", "{state} {pid:?}");
        }
        set_run(&hub, |r| {
            r.state = "done".into();
            r.pid = Some(1);
        });
        assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
        // The recorded process still runs, whatever the state says.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut child = std::process::Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .unwrap();
            set_run(&hub, |r| {
                r.pid = Some(child.id());
                r.ident = crate::runner_loop::ident(child.id());
            });
            let found = refused(&hub).0;
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(found, "session_running");
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
        }
    }

    /// AC9
    #[test]
    fn remove_with_uncommitted_files_in_any_repo_is_refused() {
        let hub = done("rm-dirty");
        let b = live(&hub).join("b");
        std::fs::write(b.join("README.md"), "changed\n").unwrap();
        let (code, message) = refused(&hub);
        assert_eq!(code, "uncommitted_files");
        assert!(message.contains("`b`") && message.contains("README.md"));
        sh(&b, &["checkout", "-q", "README.md"]);
        std::fs::write(b.join("notes.txt"), "mine").unwrap();
        // The check names its own option, so this setting hides nothing.
        sh(&b, &["config", "status.showUntrackedFiles", "no"]);
        let (code, message) = refused(&hub);
        assert_eq!(code, "uncommitted_files");
        assert!(message.contains("`b`") && message.contains("notes.txt"));
    }

    /// AC10
    #[test]
    fn remove_with_commits_on_no_branch_is_refused() {
        let hub = done("rm-detached");
        let a = live(&hub).join("a");
        sh(&a, &["checkout", "-q", "--detach"]);
        assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
        sh(&a, &["commit", "-q", "--allow-empty", "-m", "loose"]);
        let (code, message) = refused(&hub);
        assert_eq!(code, "unsaved_commits");
        let head = sh(&a, &["rev-parse", "HEAD"]);
        assert!(
            message.contains("`a`") && message.contains(&head[..12]),
            "{message}"
        );
        // A branch, a remote branch or a tag saves it.
        for (make, drop) in [
            (["branch", "keep"], ["branch", "-D", "keep"]),
            (["tag", "keep"], ["tag", "-d", "keep"]),
            (
                ["update-ref", "refs/remotes/origin/keep"],
                ["update-ref", "-d", "refs/remotes/origin/keep"],
            ),
        ] {
            let mut make = make.to_vec();
            make.push(&head);
            sh(&a, &make);
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null, "{make:?}");
            sh(&a, &drop);
        }
        assert_eq!(refused(&hub).0, "unsaved_commits");
    }

    /// AC17
    #[test]
    fn folder_that_is_not_its_own_work_tree_is_refused() {
        for hub_is_a_repo in [true, false] {
            let hub = done(&format!("rm-notree-{hub_is_a_repo}"));
            if hub_is_a_repo {
                write(hub.join(".gitignore"), ".dtech-aidlc/\n");
                sh(&hub, &["init", "-q"]);
                sh(&hub, &["add", "."]);
                sh(&hub, &["commit", "-q", "-m", "hub"]);
                assert_eq!(sh(&hub, &["status", "--porcelain"]), "");
            }
            let a = live(&hub).join("a");
            std::fs::remove_file(a.join(".git")).unwrap();
            std::fs::write(a.join("work.txt"), "mine").unwrap();
            let (code, message) = refused(&hub);
            assert_eq!(code, "not_a_worktree");
            assert!(
                message.contains(&a.display().to_string())
                    && message.contains("delete it yourself"),
                "{message}"
            );
            std::fs::remove_dir_all(&a).unwrap();
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
        }
    }

    /// AC21
    #[test]
    fn locked_or_submodule_worktree_is_refused() {
        let hub = done("rm-locked");
        let b = live(&hub).join("b");
        let listed = util::git_path(&b).to_string_lossy().into_owned();
        let clone = base(&hub, "b");
        sh(
            &clone,
            &["worktree", "lock", "--reason", "on a usb disk", &listed],
        );
        let (code, message) = refused(&hub);
        assert_eq!(code, "worktree_locked");
        assert!(message.contains("on a usb disk"), "{message}");
        sh(&clone, &["worktree", "unlock", &listed]);
        sh(&clone, &["worktree", "lock", &listed]);
        assert_eq!(refused(&hub).0, "worktree_locked");
        sh(&clone, &["worktree", "unlock", &listed]);

        let source = hub.parent().unwrap().join("work/acme/a");
        let source = util::git_path(&source).to_string_lossy().into_owned();
        sh(
            &b,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                &source,
                "sub",
            ],
        );
        sh(&b, &["commit", "-q", "-m", "sub"]);
        assert_eq!(refused(&hub).0, "has_submodules");
        // With a commit of its own, first not recorded in the worktree, then recorded.
        sh(
            &b.join("sub"),
            &["commit", "-q", "--allow-empty", "-m", "own"],
        );
        let (code, message) = refused(&hub);
        assert_eq!(code, "has_submodules");
        assert!(message.contains("`sub`"), "{message}");
        sh(&b, &["commit", "-q", "-am", "bump"]);
        assert_eq!(refused(&hub).0, "has_submodules");
    }

    /// P1: git would drop the entry of a nested worktree while its parent is moved, and its files
    /// can hold work that no check of the outer worktree sees.
    #[test]
    fn nested_worktree_is_refused() {
        let hub = done("rm-nested");
        ignore(&hub, "scratch/\n");
        // Of its own clone, and of the other repo's clone.
        for owner in ["a", "b"] {
            let inner = live(&hub).join("a/scratch").join(owner);
            let inner_text = util::git_path(&inner).to_string_lossy().into_owned();
            sh(
                &base(&hub, owner),
                &["worktree", "add", "-q", "--detach", &inner_text],
            );
            std::fs::write(inner.join("work.txt"), "not committed").unwrap();
            let (code, message) = refused(&hub);
            assert_eq!(code, "nested_worktree", "{message}");
            assert!(
                message.starts_with("`a`: `") && message.contains("git worktree remove"),
                "{message}"
            );
            sh(
                &base(&hub, owner),
                &["worktree", "remove", "--force", &inner_text],
            );
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
        }
    }

    /// AC15
    #[test]
    fn never_cloned_repo_does_not_block_removal() {
        let hub = done("rm-planclone");
        let before = plan(&hub, "x").unwrap();
        let path = crate::repos::path(&hub);
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let never = repo("never", None);
        v["repos"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": never.name, "github": never.github}));
        std::fs::write(&path, v.to_string()).unwrap();
        assert_eq!(plan(&hub, "x").unwrap(), before);
        assert!(!base(&hub, "never").exists());
    }
}

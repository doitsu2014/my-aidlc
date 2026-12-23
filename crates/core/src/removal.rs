//! Removing a finished intent: its worktrees are deleted, on disk and in git's worktree list, and
//! its row leaves Monitor. The intent folder, the branches and the telemetry stay.
//!
//! A worktree is never deleted in place. All of them move out of `worktrees/<id>` in one rename,
//! are checked a second time, and only then deleted, so `worktrees/<id>` always holds complete
//! worktrees or does not exist. The folder's name in the trash says what a later try has to do
//! with it (`worktree::Places`): `checking` goes back, `delete-<ms>` may only be deleted.

use crate::ask::{refuse, Refused};
use crate::audit::{self, Scope, Via};
use crate::worktree::{self, Places, Tree};
use crate::{changes, db, home, intent, runner, telemetry, util};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The audit log of removals: `{id, outcome, by, origin, via, started_at, at, repos}` per line,
/// with `outcome` `started`, `removed` or `partial`.
const LOG: &str = "removals";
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

/// Deletes the worktrees of a finished intent and records it: `{id, removed, repos: [{name,
/// removed, error?}]}`. `removed` is false when something could not be deleted; a later call goes
/// on with it. A refusal has deleted nothing.
pub fn remove(hub: &Path, id: &str, via: Via) -> Result<Value, Refused> {
    let probes = Probes {
        after_first_check: &|| {},
        record: &|line| audit::append(Scope::Hub(hub), LOG, line),
    };
    remove_with(hub, id, via, &probes)
}

/// The two points a test acts on.
struct Probes<'a> {
    after_first_check: &'a dyn Fn(),
    /// Appends one line to the log of removals.
    record: &'a dyn Fn(&Value) -> Result<(), String>,
}

fn remove_with(hub: &Path, id: &str, via: Via, probes: &Probes) -> Result<Value, Refused> {
    state(hub, id)?;
    let _lock = worktree::lock(hub, id).map_err(|e| match e {
        worktree::LockError::Busy => refuse(
            409,
            "busy",
            format!("Another removal or a session start is running for `{id}`. Try again in a few seconds."),
        ),
        worktree::LockError::Io(m) => refuse(500, "lock_failed", m),
    })?;
    // Before the state is read: a return after this moment lists the intent again.
    let started_at = util::now_iso();
    let record = |outcome: &str, repos: Vec<Value>| {
        (probes.record)(&json!({"id": id, "outcome": outcome, "by": util::who(),
            "origin": util::origin(), "via": via.as_str(), "started_at": started_at,
            "at": util::now_iso(), "repos": repos}))
    };
    finished(id, &state(hub, id)?)?;
    no_session(hub, id)?;
    worktree::put_back(hub, id)?;
    let trees = check_files(hub, id)?;
    (probes.after_first_check)();

    let places = places(hub, id)?;
    // Without a folder there is nothing to move: only git's entries and left-overs are cleared.
    let has_folder = !worktree::is_absent(&places.live);
    if has_folder {
        worktree::move_aside(hub, id, &trees)?;
    }
    let started = || {
        let repos = trees
            .iter()
            .map(|t| json!({"name": t.repo, "removed": false}));
        record("started", repos.collect())
    };
    if let Err(refusal) = approve(hub, id, has_folder.then_some(trees.as_slice()), started) {
        return Err(undo(hub, id, &places, refusal));
    }

    // From here the removal only goes forward.
    let left = delete_all(hub, id, &places);
    let removed = left.removed();
    let repos: Vec<Value> = left
        .repos
        .iter()
        .map(|(name, r)| json!({"name": name, "removed": r.is_ok()}))
        .collect();
    record(if removed { "removed" } else { "partial" }, repos).map_err(|m| {
        refuse(
            500,
            "record_failed",
            format!("The end of the removal of `{id}` could not be recorded: {m}. The intent stays listed. Remove it again."),
        )
    })?;
    Ok(left.to_json(id, removed))
}

/// The second check, on the moved folder (`moved`: the worktrees of the first check), then the
/// start record, then the rename that approves the folder for deletion. An error leaves the folder
/// in `checking`.
fn approve(
    hub: &Path,
    id: &str,
    moved: Option<&[Tree]>,
    record_start: impl FnOnce() -> Result<(), String>,
) -> Result<(), Refused> {
    finished(id, &state(hub, id)?)?;
    no_session(hub, id)?;
    if let Some(first) = moved {
        let again = check_files(hub, id)?;
        let names = |trees: &[Tree]| -> BTreeSet<String> {
            let there = trees.iter().filter(|t| t.exists);
            there.map(|t| t.repo.clone()).collect()
        };
        if names(first) != names(&again) {
            return Err(refuse(
                409,
                "worktrees_changed",
                format!(
                    "The worktrees of `{id}` changed while their files were checked. Try again."
                ),
            ));
        }
    }
    record_start().map_err(|m| {
        refuse(
            500,
            "record_failed",
            format!("The removal of `{id}` could not be recorded, so nothing was deleted: {m}"),
        )
    })?;
    if moved.is_none() {
        return Ok(());
    }
    let places = places(hub, id)?;
    let ms = (util::now_ms()..)
        .find(|ms| worktree::is_absent(&places.trash.join(format!("delete-{ms}"))))
        .expect("a free name");
    worktree::rename_new(&places.checking, &places.trash.join(format!("delete-{ms}"))).map_err(
        |e| {
            refuse(
                409,
                "move_failed",
                format!(
                    "`{}` could not be renamed: {e}. Nothing was deleted.",
                    places.checking.display()
                ),
            )
        },
    )
}

/// Every refusal after the move ends here: the folder goes back and git's locks are released. When
/// the folder cannot go back, that is the answer, because a person has to act on it.
fn undo(hub: &Path, id: &str, places: &Places, refusal: Refused) -> Refused {
    match worktree::put_back(hub, id) {
        Err(e) if e.code == "put_back_failed" => return e,
        // The next try releases the locks.
        Err(e) => eprintln!("removal of {id}: {}", e.message),
        Ok(()) => {}
    }
    // The files are in their place again, so name that place.
    let (moved, live) = (places.checking.display(), places.live.display());
    Refused {
        message: refusal
            .message
            .replace(&moved.to_string(), &live.to_string()),
        ..refusal
    }
}

/// How the deletion ended.
struct Left {
    /// Per repo, with the message for a person when it failed.
    repos: Vec<(String, Result<(), String>)>,
    /// What still stands although no repo failed.
    other: Option<String>,
}

impl Left {
    fn removed(&self) -> bool {
        self.other.is_none() && self.repos.iter().all(|(_, r)| r.is_ok())
    }

    fn to_json(&self, id: &str, removed: bool) -> Value {
        let rows: Vec<Value> = self
            .repos
            .iter()
            .map(|(name, r)| match r {
                Ok(()) => json!({"name": name, "removed": true}),
                Err(m) => json!({"name": name, "removed": false, "error": m}),
            })
            .collect();
        let mut out = json!({"id": id, "removed": removed, "repos": rows});
        if let Some(m) = &self.other {
            out["error"] = json!(m);
        }
        out
    }
}

/// Clears git's entries of the intent's worktrees and deletes every `delete-*` folder, repo by
/// repo. One failure does not stop the other repos.
fn delete_all(hub: &Path, id: &str, places: &Places) -> Left {
    let deleting = places.deleting();
    let in_folders = deleting.iter().flat_map(|d| worktree::names_in(d));
    let entries = worktree::listed(hub, id);
    let mut names: BTreeSet<String> = in_folders.collect();
    names.extend(entries.iter().flatten().map(|t| t.repo.clone()));
    let repos: Vec<(String, Result<(), String>)> = names
        .into_iter()
        .map(|name| {
            let result = match &entries {
                // Unknown whether git still lists it, so its folder stays for the next try.
                Err(e) => Err(e.message.clone()),
                Ok(all) => {
                    let own: Vec<&Tree> = all.iter().filter(|t| t.repo == name).collect();
                    delete_repo(places, &deleting, &name, &own)
                }
            };
            (name, result)
        })
        .collect();
    for d in &deleting {
        // Only when it is empty.
        let _ = std::fs::remove_dir(d);
    }
    places.tidy();
    Left {
        other: left_over(hub, id, places).filter(|_| repos.iter().all(|(_, r)| r.is_ok())),
        repos,
    }
}

/// What still stands of a removal whose repos all succeeded; `None` when nothing does.
fn left_over(hub: &Path, id: &str, places: &Places) -> Option<String> {
    let still_listed = !matches!(worktree::listed(hub, id), Ok(t) if t.is_empty());
    if !worktree::is_absent(&places.trash) {
        Some(format!(
            "`{}` is not empty. Look at what is left there, then remove the intent again.",
            places.trash.display()
        ))
    } else if still_listed {
        Some(format!(
            "git may still list a worktree of `{id}`. Remove the intent again."
        ))
    } else {
        None
    }
}

/// One repo: git's entry first, and its folder only when that entry is gone, so a later try still
/// finds the clone in the folder's `.git` file.
fn delete_repo(
    places: &Places,
    deleting: &[std::path::PathBuf],
    repo: &str,
    entries: &[&Tree],
) -> Result<(), String> {
    for t in entries {
        worktree::clear_missing(&t.base, &t.path).map_err(|e| {
            format!("`{repo}`: git could not drop its worktree entry: {e}. The intent stays listed. Remove it again.")
        })?;
    }
    for folder in deleting {
        delete_folder(places, folder, repo).map_err(|e| {
            format!(
                "`{repo}`: could not delete `{}`: {e}. The intent stays listed. Make the folder deletable, then remove the intent again.",
                folder.join(repo).display()
            )
        })?;
    }
    Ok(())
}

/// The only code that deletes files: one entry of a `delete-<ms>` folder directly in the intent's
/// trash. Both are checked here again. Links inside are removed, never followed.
fn delete_folder(places: &Places, folder: &Path, entry: &str) -> Result<(), String> {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let mut parts = Path::new(entry).components();
    let plain = matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), None)
    );
    if !plain
        || !worktree::is_delete_name(&name)
        || folder.parent() != Some(places.trash.as_path())
        || !places.trash_is_real()?
        || !worktree::child_dir(&places.trash, &name)?
    {
        return Err("it is not a folder of this removal".into());
    }
    if !worktree::child_dir(folder, entry)? {
        return Ok(());
    }
    std::fs::remove_dir_all(folder.join(entry)).map_err(|e| e.to_string())
}

// ---- Which intents are hidden ----

/// The removed intents of `hub` that Monitor does not list, by id. An error means that nobody can
/// tell, never that there are none.
pub fn hidden(hub: &Path) -> Result<Vec<String>, String> {
    hidden_with(&db::open_default()?, hub)
}

fn hidden_with(c: &Connection, hub: &Path) -> Result<Vec<String>, String> {
    let mut started: BTreeMap<String, String> = BTreeMap::new();
    for line in audit::lines_with(c, &db::key(hub), LOG)? {
        if let (Some(id), Some(at), true) = (
            line["id"].as_str(),
            line["started_at"].as_str(),
            line["outcome"] == "removed",
        ) {
            started.insert(id.to_owned(), at.to_owned());
        }
    }
    started.retain(|id, at| !is_listed_again(hub, id, at));
    Ok(started.into_keys().collect())
}

/// Whether a person reopened the intent since the removal that began at `started_at`: it is open,
/// or its history says so. After it finished again it may have new worktrees, so it stays listed.
/// An intent whose state cannot be read stays hidden.
fn is_listed_again(hub: &Path, id: &str, started_at: &str) -> bool {
    let Ok(st) = intent::state(hub, id) else {
        return false;
    };
    let mut history = st["history"].as_array().into_iter().flatten();
    finished(id, &st).is_err()
        || history.any(|e| {
            (e["action"] == "back" || e["action"] == "reject")
                && e["at"].as_str().is_some_and(|at| at >= started_at)
        })
}

/// The newest finished removal of the intent, for its page.
pub fn last(hub: &Path, id: &str) -> Result<Option<Value>, String> {
    let lines = audit::lines(Scope::Hub(hub), LOG)?;
    Ok(lines
        .into_iter()
        .rev()
        .find(|l| l["id"] == id && l["outcome"] == "removed"))
}

/// `telemetry::query`, plus `removed: [{repo, id}]`: the hidden intents of the selected roots that
/// were read. When the log of removals cannot be read the answer is 503, as for the events
/// themselves: without the key, removed intents would look as if they were back.
pub fn events(roots: &[home::Root], q: &str) -> Result<Value, (u16, &'static str)> {
    let c = db::open_default().map_err(|_| telemetry::UNAVAILABLE)?;
    events_with(&c, roots, q)
}

/// [`events`] on the given connection.
pub fn events_with(
    c: &Connection,
    roots: &[home::Root],
    q: &str,
) -> Result<Value, (u16, &'static str)> {
    let mut out = telemetry::query_with(c, roots, q)?;
    let selected = q.split('&').find_map(|p| p.strip_prefix("root="));
    let mut removed = Vec::new();
    for r in roots {
        let skipped = out["skipped"]
            .as_array()
            .is_some_and(|s| s.iter().any(|n| *n == r.name.as_str()));
        if skipped || selected.is_some_and(|s| s != r.name) {
            continue;
        }
        let ids = hidden_with(c, &r.path).map_err(|_| telemetry::UNAVAILABLE)?;
        removed.extend(ids.into_iter().map(|id| json!({"repo": r.name, "id": id})));
    }
    out["removed"] = json!(removed);
    Ok(out)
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
        check_tree(id, t)?;
    }
    Ok(trees)
}

fn check_tree(id: &str, t: &Tree) -> Result<(), Refused> {
    let repo = &t.repo;
    let git_failed = |m: String| worktree::git_failed(repo, &m);
    if let Some(inner) = t.nested.first().map(|n| &n.listed) {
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
        if let Some(git_dir) = &t.git_dir {
            let hidden = changes::hidden_edits(&t.look(), git_dir).map_err(git_failed)?;
            if !hidden.is_empty() {
                return Err(hidden_edits(id, repo, &hidden));
            }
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

fn hidden_edits(id: &str, repo: &str, hidden: &[changes::HiddenEdit]) -> Refused {
    let files: Vec<String> = hidden
        .iter()
        .map(|h| format!("{} ({})", h.shown(), h.mark))
        .collect();
    refuse(
        409,
        "hidden_edits",
        format!(
            "`{repo}` of `{id}` has edited files that `git status` does not show, because they are marked: {}. Clear a mark with `git update-index --no-skip-worktree <file>` or `git update-index --no-assume-unchanged <file>`, commit or undo the edit, then remove the intent again.",
            changes::listed(&files)
        ),
    )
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

    /// What a refusal must not change: the files and git's lists.
    fn standing(hub: &Path) -> (BTreeMap<String, Vec<u8>>, String, String) {
        (
            snapshot(&live(hub)),
            worktree_list(hub, "a"),
            worktree_list(hub, "b"),
        )
    }

    /// The code and message that both `plan` and `remove` refuse with; checks that neither of them
    /// changed anything and that the removal was not recorded.
    fn refused(hub: &Path) -> (String, String) {
        let before = standing(hub);
        let p = plan(hub, "x").unwrap();
        assert!(before == standing(hub), "planning changed something");
        assert_eq!(p["worktrees"], json!([]), "{p}");
        let records = log(hub).len();
        let e = remove(hub, "x", Via::Cli).unwrap_err();
        assert!(
            before == standing(hub),
            "a refusal changed something: {e:?}"
        );
        assert!(!trash(hub).exists());
        assert_eq!(log(hub).len(), records);
        assert_eq!(p["refused"], json!({"code": e.code, "message": e.message}));
        assert_eq!(e.status, 409);
        (e.code.to_owned(), e.message)
    }

    fn log(hub: &Path) -> Vec<Value> {
        audit::lines(Scope::Hub(hub), LOG).unwrap()
    }

    fn outcomes(hub: &Path) -> Vec<String> {
        let text = |l: &Value| l["outcome"].as_str().unwrap().to_owned();
        log(hub).iter().map(text).collect()
    }

    /// Every branch of the clones and of their remotes, with its commit.
    fn branches(hub: &Path) -> Vec<String> {
        let remotes = hub.parent().unwrap().join("remotes/acme");
        ["a", "b"]
            .iter()
            .flat_map(|n| [base(hub, n), remotes.join(format!("{n}.git"))])
            .map(|dir| sh(&dir, &["show-ref"]))
            .collect()
    }

    /// Nothing is left of the worktrees of `x`, on disk or in git.
    fn assert_gone(hub: &Path) {
        assert!(!live(hub).exists() && !trash(hub).exists());
        for name in ["a", "b"] {
            let list = worktree_list(hub, name);
            assert!(!list.contains("worktrees/x/"), "{list}");
        }
    }

    /// Waits until the clock is past every time that the intent and its removals have. Which came
    /// first decides whether it is listed, and a virtual machine's clock can step back.
    fn wait_for_clock(hub: &Path) {
        let st = intent::state(hub, "x").unwrap();
        let history = st["history"].as_array().into_iter().flatten();
        let newest = history
            .chain(&log(hub))
            .flat_map(|e| [e["at"].as_str(), e["started_at"].as_str()])
            .flatten()
            .max()
            .unwrap_or_default()
            .to_owned();
        while util::now_iso() <= newest {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn assert_removed(hub: &Path) {
        wait_for_clock(hub);
        let r = remove(hub, "x", Via::Board).unwrap();
        assert_eq!(r["removed"], true, "{r}");
        assert_gone(hub);
        assert_eq!(outcomes(hub).last().unwrap(), "removed");
        assert_eq!(hidden(hub).unwrap(), ["x"]);
    }

    /// `remove` with `act` between its two checks.
    fn remove_while(hub: &Path, act: &dyn Fn()) -> Result<Value, Refused> {
        let probes = Probes {
            after_first_check: act,
            record: &|line| audit::append(Scope::Hub(hub), LOG, line),
        };
        remove_with(hub, "x", Via::Cli, &probes)
    }

    /// Whether folder permissions stop this user; root ignores them.
    #[cfg(unix)]
    fn permissions_work(dir: &Path) -> bool {
        let probe = dir.join("probe");
        std::fs::create_dir_all(&probe).unwrap();
        writable(&probe, false);
        let works = std::fs::write(probe.join("f"), "x").is_err();
        writable(&probe, true);
        if !works {
            eprintln!("skipped: this user may write to a read-only folder (root)");
        }
        works
    }

    #[cfg(unix)]
    fn writable(dir: &Path, yes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if yes { 0o755 } else { 0o555 };
        std::fs::set_permissions(dir, PermissionsExt::from_mode(mode)).unwrap();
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
            assert_removed(&hub);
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
        assert_removed(&hub);
        assert!(!base(&hub, "never").exists());
    }

    /// P1, between the two checks: git still lists the normal path, not the one in the trash.
    #[test]
    fn nested_worktree_made_between_the_checks_is_refused() {
        let hub = done("rm-nested-late");
        ignore(&hub, "scratch/\n");
        let inner = live(&hub).join("b/scratch/late");
        let inner_text = util::git_path(&inner).to_string_lossy().into_owned();
        let add = || {
            sh(
                &base(&hub, "a"),
                &["worktree", "add", "-q", "--detach", &inner_text],
            );
            std::fs::write(inner.join("work.txt"), "not committed").unwrap();
        };
        let e = remove_while(&hub, &add).unwrap_err();
        assert_eq!(
            (e.status, e.code),
            (409, "nested_worktree"),
            "{}",
            e.message
        );
        assert!(inner.join("work.txt").is_file() && !trash(&hub).exists());
        assert_eq!(sh(&inner, &["status", "--porcelain"]), "?? work.txt");
        assert!(!worktree_list(&hub, "b").contains("locked"));
        sh(
            &base(&hub, "a"),
            &["worktree", "remove", "--force", &inner_text],
        );
        assert_removed(&hub);
    }

    /// The marks that keep an edit out of `git status`.
    const MARKS: [&str; 2] = ["skip-worktree", "assume-unchanged"];

    /// Marks `README.md` of `b`.
    fn mark_readme(hub: &Path, mark: &str) {
        sh(
            &live(hub).join("b"),
            &["update-index", &format!("--{mark}"), "README.md"],
        );
    }

    /// AC22
    #[test]
    fn remove_with_hidden_edits_is_refused() {
        for mark in MARKS {
            let hub = done(&format!("rm-{mark}"));
            let file = live(&hub).join("b/README.md");
            mark_readme(&hub, mark);
            let clean = std::fs::read(&file).unwrap();
            let edit = || std::fs::write(&file, "edited\n").unwrap();
            // Between the two checks.
            let e = remove_while(&hub, &edit).unwrap_err();
            assert_eq!((e.status, e.code), (409, "hidden_edits"), "{}", e.message);
            assert!(!trash(&hub).exists() && log(&hub).is_empty());
            // Before both.
            let (code, message) = refused(&hub);
            assert_eq!(code, "hidden_edits");
            let clear = format!("git update-index --no-{mark} <file>");
            for part in ["`b` of `x`", &format!("README.md ({mark})"), &clear] {
                assert!(message.contains(part), "{part}: {message}");
            }
            std::fs::write(&file, clean).unwrap();
            assert_removed(&hub);
        }
    }

    /// AC24
    #[test]
    fn mark_without_an_edit_does_not_refuse() {
        for mark in MARKS {
            let hub = done(&format!("rm-only-{mark}"));
            mark_readme(&hub, mark);
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
            assert_removed(&hub);
            // A sparse checkout leaves marked files out.
            let hub = done(&format!("rm-sparse-{mark}"));
            mark_readme(&hub, mark);
            std::fs::remove_file(live(&hub).join("b/README.md")).unwrap();
            assert_removed(&hub);
        }
    }

    /// AC25: what stands in a git-ignored folder is deleted with it, as in 2.36.0: a repo made with
    /// `git init`, a bare clone, and an entry that cannot be read.
    #[test]
    fn ignored_inner_repos_get_the_same_answer() {
        let hub = done("rm-inner");
        ignore(&hub, "scratch/\n");
        let scratch = live(&hub).join("a/scratch");
        let own = scratch.join("own");
        std::fs::create_dir_all(&own).unwrap();
        sh(&own, &["init", "-q"]);
        sh(&own, &["commit", "-q", "--allow-empty", "-m", "only here"]);
        let source = util::git_path(&base(&hub, "a"))
            .to_string_lossy()
            .into_owned();
        sh(&scratch, &["clone", "-q", "--bare", &source, "bare"]);
        let p = plan(&hub, "x").unwrap();
        assert_eq!(p["refused"], Value::Null, "{p}");
        assert_eq!(p["worktrees"][0]["ignored"], json!(["scratch/"]));
        assert_removed(&hub);

        #[cfg(unix)]
        {
            let hub = done("rm-inner-sealed");
            if !permissions_work(hub.parent().unwrap()) {
                return;
            }
            ignore(&hub, "scratch/\n");
            let sealed = live(&hub).join("a/scratch/sealed");
            write(sealed.join("file"), "x");
            std::fs::set_permissions(&sealed, std::os::unix::fs::PermissionsExt::from_mode(0o000))
                .unwrap();
            assert_eq!(plan(&hub, "x").unwrap()["refused"], Value::Null);
            let r = remove(&hub, "x", Via::Cli).unwrap();
            assert_eq!(r["removed"], false, "{r}");
            let error = r["repos"][0]["error"].as_str().unwrap();
            assert!(error.starts_with("`a`: could not delete"), "{error}");
            let left = places(&hub, "x").unwrap().deleting()[0].join("a/scratch/sealed");
            writable(&left, true);
            assert_removed(&hub);
        }
    }

    // ---- A removal ----

    /// AC5
    #[test]
    fn remove_deletes_worktrees_and_keeps_everything_else() {
        let hub = done("rm-normal");
        ignore(&hub, "target/\n.env\n");
        write(live(&hub).join("a/target/debug/app"), "bin");
        write(live(&hub).join("b/.env"), "KEY=1");
        sh(
            &live(&hub).join("a"),
            &["commit", "-q", "--allow-empty", "-m", "never pushed"],
        );
        // Another intent of the same repos.
        let other = hub.join(".dtech-aidlc/worktrees/y/a");
        let other_text = util::git_path(&other).to_string_lossy().into_owned();
        sh(
            &base(&hub, "a"),
            &["worktree", "add", "-q", "-b", "aidlc/y", &other_text],
        );
        crate::db::open_default()
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO events(root, trace_id, json) VALUES('{0}', 'x', '{{}}');
                 INSERT INTO usage_turns(root, session_id, source, turn, owner, input_tokens, status)
                 VALUES('{0}', 's', 'main', 1, 'x', 42, 'available');",
                crate::db::key(&hub)
            ))
            .unwrap();
        let usage = || crate::telemetry::usage_report(&hub, "x").unwrap();
        let before = (
            snapshot(&intent::intent_dir(&hub, "x")),
            branches(&hub),
            usage(),
        );
        assert_eq!(
            (&before.2["events"], &before.2["input_tokens"]),
            (&json!(1), &json!(42))
        );

        let r = remove(&hub, "x", Via::Board).unwrap();
        assert_eq!(
            r,
            json!({"id": "x", "removed": true, "repos": [
                {"name": "a", "removed": true}, {"name": "b", "removed": true}]})
        );
        assert_gone(&hub);
        let after = (
            snapshot(&intent::intent_dir(&hub, "x")),
            branches(&hub),
            usage(),
        );
        assert!(before == after, "{:?} {:?}", after.1, after.2);
        assert!(other.join("README.md").is_file());
        assert!(worktree_list(&hub, "a").contains("worktrees/y/a"));
    }

    /// AC11
    #[test]
    fn change_after_the_first_check_puts_the_worktrees_back() {
        let hub = done("rm-late");
        let work = live(&hub).join("b/late.txt");
        let e = remove_while(&hub, &|| std::fs::write(&work, "late").unwrap()).unwrap_err();
        assert_eq!((e.status, e.code), (409, "uncommitted_files"));
        assert!(
            e.message.contains("`b`") && e.message.contains("late.txt"),
            "{}",
            e.message
        );
        let back = || {
            assert!(live(&hub).join("a/README.md").is_file() && !trash(&hub).exists());
            assert!(!worktree_list(&hub, "a").contains("locked"));
            assert!(!worktree_list(&hub, "b").contains("locked"));
        };
        back();
        assert_eq!(std::fs::read_to_string(&work).unwrap(), "late");
        sh(
            &live(&hub).join("b"),
            &["config", "status.showUntrackedFiles", "no"],
        );
        assert_eq!(refused(&hub).0, "uncommitted_files");
        std::fs::remove_file(&work).unwrap();

        // A stray folder next to the worktrees; its message names the normal place.
        let stray = live(&hub).join("c");
        let e = remove_while(&hub, &|| std::fs::create_dir(&stray).unwrap()).unwrap_err();
        assert_eq!(e.code, "not_a_worktree");
        assert!(
            e.message.contains(&stray.display().to_string()),
            "{}",
            e.message
        );
        back();
        std::fs::remove_dir(&stray).unwrap();

        type Reopen = fn(&Path) -> Result<Value, String>;
        let ways: [(&str, Reopen); 2] = [
            ("back", |hub| intent::back(hub, "x", "build", "again")),
            ("reject", |hub| {
                intent::reject(hub, "x", "maintain", "again")
            }),
        ];
        for (way, reopen) in ways {
            let act = || {
                reopen(&hub).unwrap();
            };
            let e = remove_while(&hub, &act).unwrap_err();
            assert_eq!((e.status, e.code), (409, "intent_open"), "{way}");
            back();
            finish(&hub, "x");
        }
        assert!(log(&hub).is_empty(), "nothing was started");
        assert_removed(&hub);
    }

    /// AC11: git's own caches may say that nothing changed.
    #[cfg(unix)]
    #[test]
    fn git_caches_do_not_hide_changes() {
        let hub = done("rm-caches");
        let a = live(&hub).join("a");
        let monitor = hub.parent().unwrap().join("fsmonitor.sh");
        util::write_script(&monitor, "#!/bin/sh\nprintf 'token\\0'\n");
        sh(&a, &["config", "core.fsmonitor", monitor.to_str().unwrap()]);
        sh(&a, &["config", "core.untrackedCache", "true"]);
        sh(&a, &["update-index", "--untracked-cache"]);
        sh(&a, &["status"]);
        sh(&a, &["status"]);
        for (file, act) in [("README.md", "changed\n"), ("new.txt", "new\n")] {
            let old = std::fs::read(a.join(file)).ok();
            std::fs::write(a.join(file), act).unwrap();
            if file == "README.md" {
                assert_eq!(sh(&a, &["status", "--porcelain"]), "", "git is misled");
            }
            let (code, message) = refused(&hub);
            assert_eq!(code, "uncommitted_files", "{file}");
            assert!(message.contains(file), "{message}");
            match old {
                Some(text) => std::fs::write(a.join(file), text).unwrap(),
                None => std::fs::remove_file(a.join(file)).unwrap(),
            }
            // Again, now between the two checks.
            let e = remove_while(&hub, &|| std::fs::write(a.join(file), act).unwrap()).unwrap_err();
            assert_eq!(e.code, "uncommitted_files", "{file}");
            std::fs::remove_file(a.join(file)).unwrap();
            if file == "README.md" {
                sh(&a, &["checkout", "-q", "--", file]);
            }
        }
    }

    /// AC12
    #[test]
    fn held_lock_refuses_a_second_removal() {
        let hub = done("rm-busy");
        let held = worktree::lock(&hub, "x").ok().unwrap();
        let before = standing(&hub);
        let e = remove(&hub, "x", Via::Cli).unwrap_err();
        assert_eq!((e.status, e.code), (409, "busy"));
        assert!(before == standing(&hub) && log(&hub).is_empty());
        drop(held);
        // The second removal comes while the first one works.
        let second = std::cell::RefCell::new(None);
        let r = remove_while(&hub, &|| {
            *second.borrow_mut() = Some(remove(&hub, "x", Via::Cli));
        });
        assert_eq!(second.take().unwrap().unwrap_err().code, "busy");
        assert_eq!(r.unwrap()["removed"], true);
        assert_gone(&hub);
    }

    /// AC12
    #[test]
    fn lock_and_trash_stay_out_of_hub_git_status() {
        let hub = done("rm-hubgit");
        sh(&hub, &["init", "-q"]);
        let clean = || {
            let s = sh(&hub, &["status", "--porcelain", "--untracked-files=all"]);
            assert!(!s.contains(".trash"), "{s}");
        };
        let held = worktree::lock(&hub, "x").ok().unwrap();
        clean();
        drop(held);
        assert_removed(&hub);
        assert!(trash(&hub).parent().unwrap().join("x.lock").is_file());
        clean();
    }

    /// AC14
    #[test]
    fn remove_never_leaves_the_intent_folder() {
        let hub = done("rm-safe");
        for id in ["../x", ".trash", "", "X", "x/a", "nope"] {
            assert_eq!(remove(&hub, id, Via::Cli).unwrap_err().status, 404, "{id}");
        }
        // Another intent has the folder `y`, with an entry in the same clone.
        let other = hub.join(".dtech-aidlc/worktrees/y/a");
        let other_text = util::git_path(&other).to_string_lossy().into_owned();
        sh(
            &base(&hub, "a"),
            &["worktree", "add", "-q", "-b", "aidlc/y", &other_text],
        );
        std::fs::write(live(&hub).join("notes.txt"), "mine").unwrap();
        assert_eq!(refused(&hub).0, "not_a_worktree");
        std::fs::remove_file(live(&hub).join("notes.txt")).unwrap();
        write(live(&hub).join("c/file"), "mine");
        assert_eq!(refused(&hub).0, "not_a_worktree");
        std::fs::remove_dir_all(live(&hub).join("c")).unwrap();
        // The intent's own folder may only hold linked worktrees, not a clone.
        let source = util::git_path(&base(&hub, "a"))
            .to_string_lossy()
            .into_owned();
        sh(&live(&hub), &["clone", "-q", &source, "c"]);
        assert_eq!(refused(&hub).0, "not_a_worktree");
        std::fs::remove_dir_all(live(&hub).join("c")).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = hub.parent().unwrap().join("outside");
            write(outside.join("keep.txt"), "keep");
            let kept =
                || snapshot(&outside) == BTreeMap::from([("keep.txt".into(), b"keep".into())]);
            // A link beside the worktrees, in place of one, and in place of the intent folder.
            symlink(&outside, live(&hub).join("c")).unwrap();
            assert_eq!(refused(&hub).0, "not_a_worktree");
            std::fs::remove_file(live(&hub).join("c")).unwrap();
            let aside = hub.parent().unwrap().join("aside");
            for place in [live(&hub).join("a"), live(&hub)] {
                std::fs::rename(&place, &aside).unwrap();
                symlink(&aside, &place).unwrap();
                assert_eq!(refused(&hub).0, "not_a_worktree", "{}", place.display());
                std::fs::remove_file(&place).unwrap();
                std::fs::rename(&aside, &place).unwrap();
            }
            // The trash folder, and the intent's folder in it.
            let bin = trash(&hub).parent().unwrap().to_path_buf();
            symlink(&outside, trash(&hub)).unwrap();
            let e = remove(&hub, "x", Via::Cli).unwrap_err();
            assert_eq!(e.code, "not_a_worktree", "{}", e.message);
            std::fs::remove_file(trash(&hub)).unwrap();
            std::fs::rename(&bin, &aside).unwrap();
            symlink(&outside, &bin).unwrap();
            let e = remove(&hub, "x", Via::Cli).unwrap_err();
            assert_eq!((e.status, e.code), (500, "lock_failed"), "{}", e.message);
            std::fs::remove_file(&bin).unwrap();
            std::fs::rename(&aside, &bin).unwrap();
            assert!(kept() && live(&hub).join("a/README.md").is_file());
            // An ignored link goes, its target stays.
            ignore(&hub, "link\n");
            symlink(&outside, live(&hub).join("a/link")).unwrap();
            assert_removed(&hub);
            assert!(kept());
        }
        #[cfg(not(unix))]
        assert_removed(&hub);
        assert!(other.join("README.md").is_file());
        assert!(worktree_list(&hub, "a").contains("worktrees/y/a"));
    }

    /// The function that deletes takes nothing but an entry of a `delete-<digits>` folder.
    #[test]
    fn delete_folder_takes_only_an_entry_of_a_delete_folder() {
        let hub = done("rm-guard");
        let p = places(&hub, "x").unwrap();
        for dir in ["delete-1/a", "checking/a", "delete-x/a", "delete-/a"] {
            write(p.trash.join(dir).join("f"), "x");
        }
        for (folder, entry) in [
            (p.trash.join("checking"), "a"),
            (p.trash.join("delete-x"), "a"),
            (p.trash.join("delete-"), "a"),
            (p.trash.join("delete-1"), ".."),
            (p.trash.join("delete-1"), ""),
            (p.trash.join("delete-1"), "a/f"),
            (p.trash.join("delete-1/a"), "f"),
            (p.live.clone(), "a"),
            (p.live.join("delete-1"), "a"),
        ] {
            assert!(
                delete_folder(&p, &folder, entry).is_err(),
                "{} {entry}",
                folder.display()
            );
        }
        assert_eq!(snapshot(&p.trash).len(), 4 * 3);
        assert!(live(&hub).join("a/README.md").is_file());
        delete_folder(&p, &p.trash.join("delete-1"), "a").unwrap();
        delete_folder(&p, &p.trash.join("delete-1"), "gone").unwrap();
        assert_eq!(snapshot(&p.trash).len(), 4 * 3 - 2);
    }

    /// AC15
    #[test]
    fn remove_cleans_a_missing_worktree_entry() {
        let hub = done("rm-missing");
        let a = live(&hub).join("a");
        // Entries of another intent, one of them with a missing folder.
        for name in ["here", "gone"] {
            let p = hub.join(".dtech-aidlc/worktrees/y").join(name);
            let text = util::git_path(&p).to_string_lossy().into_owned();
            sh(
                &base(&hub, "a"),
                &["worktree", "add", "-q", "--detach", &text],
            );
        }
        std::fs::remove_dir_all(hub.join(".dtech-aidlc/worktrees/y/gone")).unwrap();
        let others = |hub: &Path| {
            let list = worktree_list(hub, "a");
            assert!(list.contains("worktrees/y/here") && list.contains("worktrees/y/gone"));
        };

        // A commit that only the missing worktree has.
        sh(&a, &["checkout", "-q", "--detach"]);
        sh(&a, &["commit", "-q", "--allow-empty", "-m", "loose"]);
        let head = sh(&a, &["rev-parse", "HEAD"]);
        std::fs::remove_dir_all(&a).unwrap();
        assert_eq!(refused(&hub).0, "unsaved_commits");
        sh(&base(&hub, "a"), &["branch", "keep", &head]);

        // One folder is missing, the other is moved and deleted as usual.
        let p = plan(&hub, "x").unwrap();
        assert_eq!(p["worktrees"].as_array().unwrap().len(), 1, "{p}");
        assert_eq!(p["unfinished"], false);
        assert_removed(&hub);
        others(&hub);
        assert_eq!(outcomes(&hub), ["started", "removed"]);
        assert_eq!(
            log(&hub)[1]["repos"],
            json!([{"name": "a", "removed": true}, {"name": "b", "removed": true}])
        );

        // The whole folder is missing.
        let hub = done("rm-missing-all");
        std::fs::remove_dir_all(live(&hub)).unwrap();
        let p = plan(&hub, "x").unwrap();
        assert_eq!(
            (&p["unfinished"], &p["worktrees"]),
            (&json!(true), &json!([]))
        );
        assert_removed(&hub);
        assert_eq!(outcomes(&hub), ["started", "removed"]);

        // An intent that never had worktrees.
        let id = intent::start(&hub, "cli", "No work", None).unwrap()["id"].clone();
        let id = id.as_str().unwrap();
        intent::close(&hub, id, "not needed").unwrap();
        assert_eq!(plan(&hub, id).unwrap()["unfinished"], false);
        assert_eq!(
            remove(&hub, id, Via::Cli).unwrap(),
            json!({"id": id, "removed": true, "repos": []})
        );
        assert_eq!(outcomes(&hub)[2..], ["started", "removed"]);
    }

    /// AC21: Unix, the folder is not writable; Windows, a program has a file in it open.
    #[test]
    fn failed_move_deletes_nothing() {
        let hub = done("rm-nomove");
        #[cfg(unix)]
        {
            if !permissions_work(hub.parent().unwrap()) {
                return;
            }
            writable(&live(&hub), false);
        }
        #[cfg(windows)]
        let open = {
            use std::os::windows::fs::OpenOptionsExt;
            let path = live(&hub).join("a/README.md");
            let mut o = std::fs::OpenOptions::new();
            o.read(true).share_mode(1).open(path).unwrap()
        };
        let before = standing(&hub);
        let r = remove(&hub, "x", Via::Cli);
        #[cfg(unix)]
        writable(&live(&hub), true);
        #[cfg(windows)]
        drop(open);
        let e = r.unwrap_err();
        assert_eq!((e.status, e.code), (409, "move_failed"), "{}", e.message);
        assert!(before == standing(&hub), "something changed");
        assert!(!before.1.contains("locked") && !trash(&hub).exists());
        assert!(log(&hub).is_empty());
        assert_removed(&hub);
    }

    /// AC26
    #[test]
    fn every_removal_records_who_and_when() {
        let hub = done("rm-record");
        let id = intent::start(&hub, "cli", "Second", None).unwrap()["id"].clone();
        let id = id.as_str().unwrap();
        intent::close(&hub, id, "not needed").unwrap();

        // Without a record of the start nothing is deleted.
        let before = standing(&hub);
        let fails = Probes {
            after_first_check: &|| {},
            record: &|_| Err("disk full".into()),
        };
        let e = remove_with(&hub, "x", Via::Cli, &fails).unwrap_err();
        assert_eq!((e.status, e.code), (500, "record_failed"));
        assert!(before == standing(&hub) && !trash(&hub).exists());

        remove(&hub, "x", Via::Board).unwrap();
        remove(&hub, id, Via::Cli).unwrap();
        let lines = log(&hub);
        let found: Vec<_> = lines
            .iter()
            .map(|l| {
                (
                    l["id"].as_str().unwrap(),
                    l["outcome"].as_str().unwrap(),
                    l["via"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("x", "started", "board"),
                ("x", "removed", "board"),
                (id, "started", "cli"),
                (id, "removed", "cli"),
            ]
        );
        assert_eq!(
            lines[1]["repos"],
            json!([{"name": "a", "removed": true}, {"name": "b", "removed": true}])
        );
        for l in &lines {
            assert_eq!(
                (&l["by"], &l["origin"]),
                (&json!(util::who()), &json!(util::origin()))
            );
            let time = |k: &str| l[k].as_str().unwrap().to_owned();
            assert!(time("started_at") <= time("at") && time("at").ends_with('Z'));
        }
    }

    // ---- Partial, interrupted and repeated ----

    /// AC13
    #[cfg(unix)]
    #[test]
    fn partial_failure_names_repo_and_retry_completes() {
        let hub = done("rm-partial");
        if !permissions_work(hub.parent().unwrap()) {
            return;
        }
        ignore(&hub, "target/\n");
        let sealed = live(&hub).join("a/target/sealed");
        write(sealed.join("file"), "x");
        writable(&sealed, false);
        let r = remove(&hub, "x", Via::Board).unwrap();
        assert_eq!((&r["removed"], &r["error"]), (&json!(false), &Value::Null));
        assert_eq!(r["repos"][1], json!({"name": "b", "removed": true}));
        assert_eq!(r["repos"][0]["removed"], false);
        let error = r["repos"][0]["error"].as_str().unwrap();
        let left = places(&hub, "x").unwrap().deleting()[0].join("a");
        assert!(
            error.starts_with("`a`: could not delete")
                && error.contains(&left.display().to_string())
                && error.contains("The intent stays listed"),
            "{error}"
        );
        assert!(!live(&hub).exists());
        assert_eq!(outcomes(&hub), ["started", "partial"]);
        assert!(hidden(&hub).unwrap().is_empty(), "the intent stays listed");
        assert_eq!(
            log(&hub)[1]["repos"],
            json!([{"name": "a", "removed": false}, {"name": "b", "removed": true}])
        );
        let p = plan(&hub, "x").unwrap();
        assert_eq!(
            (&p["unfinished"], &p["refused"]),
            (&json!(true), &Value::Null)
        );
        writable(&left.join("target/sealed"), true);
        assert_removed(&hub);
    }

    /// The points at which a removal can be stopped, in order.
    const POINTS: [&str; 7] = [
        "after git's lock",
        "after the move",
        "after the decision",
        "after git's entries are cleared",
        "between two repos",
        "during the deletion",
        "before the end record",
    ];

    /// Leaves what a removal of `x` that was stopped at `point` leaves.
    fn stop_at(hub: &Path, point: &str) {
        let trees = worktree::trees(hub, "x").unwrap();
        worktree::move_aside(hub, "x", &trees).unwrap();
        let checking = trash(hub).join("checking");
        if point == "after git's lock" {
            std::fs::rename(&checking, live(hub)).unwrap();
            std::fs::remove_dir(trash(hub)).unwrap();
            assert!(worktree_list(hub, "a").contains("locked dtech-aidlc removal"));
            return;
        }
        if point == "after the move" {
            return;
        }
        let deleting = trash(hub).join("delete-1700000000000");
        std::fs::rename(&checking, &deleting).unwrap();
        if point == "after the decision" {
            return;
        }
        let clear = |t: &Tree| worktree::clear_missing(&t.base, &t.path).unwrap();
        clear(&trees[0]);
        if point == "between two repos" {
            std::fs::remove_dir_all(deleting.join("a")).unwrap();
            return;
        }
        clear(&trees[1]);
        match point {
            "after git's entries are cleared" => {}
            "during the deletion" => {
                std::fs::remove_dir_all(deleting.join("a")).unwrap();
                std::fs::remove_file(deleting.join("b/.git")).unwrap();
                let _ = std::fs::remove_file(deleting.join("b/.gitignore"));
            }
            "before the end record" => std::fs::remove_dir_all(trash(hub)).unwrap(),
            _ => panic!("unknown point {point}"),
        }
    }

    /// `done`, with ignored files and a commit that was never pushed.
    fn done_with_work(name: &str) -> PathBuf {
        let hub = done(name);
        ignore(&hub, "target/\n.env\n");
        for repo in ["a", "b"] {
            let wt = live(&hub).join(repo);
            write(wt.join(".gitignore"), "*.tmp\n");
            write(wt.join("src/main.rs"), "fn main() {}\n");
            sh(&wt, &["add", "-A"]);
            sh(&wt, &["commit", "-q", "-m", "work"]);
            write(wt.join("target/app"), "bin");
            write(wt.join(".env"), "KEY=1");
        }
        hub
    }

    /// AC16
    #[test]
    fn interrupted_removal_is_finished_by_a_second_try() {
        for (i, point) in POINTS.iter().enumerate() {
            let hub = done_with_work(&format!("rm-stop{i}"));
            let before = branches(&hub);
            stop_at(&hub, point);
            let p = plan(&hub, "x").unwrap();
            assert_eq!(p["refused"], Value::Null, "{point}: {p}");
            // Complete worktrees are checked and named again; left-overs were named before.
            let complete = i < 2;
            assert_eq!(
                p["worktrees"].as_array().unwrap().len(),
                if complete { 2 } else { 0 },
                "{point}"
            );
            let nothing_left = *point == "before the end record";
            assert_eq!(p["unfinished"], !complete && !nothing_left, "{point}");
            assert_removed(&hub);
            assert_eq!(branches(&hub), before, "{point}");
        }

        // A file that appeared while the folder stood in the trash.
        let hub = done_with_work("rm-stopfile");
        stop_at(&hub, "after the move");
        std::fs::write(trash(&hub).join("checking/b/late.txt"), "late").unwrap();
        let p = plan(&hub, "x").unwrap();
        assert_eq!(p["refused"]["code"], "uncommitted_files", "{p}");
        let e = remove(&hub, "x", Via::Cli).unwrap_err();
        assert_eq!((e.status, e.code), (409, "uncommitted_files"));
        assert_eq!(
            std::fs::read_to_string(live(&hub).join("b/late.txt")).unwrap(),
            "late"
        );
        assert!(!trash(&hub).exists());
    }

    /// AC16: git keeps the entry of a locked worktree while its folder is moved.
    #[test]
    fn git_gc_keeps_a_moved_worktree() {
        let hub = done_with_work("rm-gc");
        stop_at(&hub, "after the move");
        for name in ["a", "b"] {
            let clone = base(&hub, name);
            sh(&clone, &["worktree", "prune", "--expire=now"]);
            sh(&clone, &["-c", "gc.worktreePruneExpire=now", "gc", "-q"]);
            assert!(worktree_list(&hub, name).contains(&format!("worktrees/x/{name}")));
        }
        assert_removed(&hub);
    }

    /// AC16
    #[test]
    fn failed_put_back_names_both_paths() {
        let hub = done_with_work("rm-noback");
        stop_at(&hub, "after the move");
        write(live(&hub).join("mine.txt"), "mine");
        let checking = trash(&hub).join("checking");
        let before = (snapshot(&live(&hub)), snapshot(&checking));
        let p = plan(&hub, "x").unwrap();
        let e = remove(&hub, "x", Via::Cli).unwrap_err();
        assert_eq!((e.status, e.code), (409, "put_back_failed"));
        assert_eq!(p["refused"], json!({"code": e.code, "message": e.message}));
        for path in [&live(&hub), &checking] {
            assert!(e.message.contains(&path.display().to_string()), "{e:?}");
        }
        assert!(before == (snapshot(&live(&hub)), snapshot(&checking)));
        std::fs::remove_dir_all(live(&hub)).unwrap();
        assert_removed(&hub);
    }

    /// A person's file in the trash is not deleted, and the answer says where it is.
    #[test]
    fn something_else_in_the_trash_stays() {
        let hub = done("rm-trashfile");
        write(trash(&hub).join("note.txt"), "mine");
        let r = remove(&hub, "x", Via::Cli).unwrap();
        assert_eq!(r["removed"], false, "{r}");
        assert!(r["error"]
            .as_str()
            .unwrap()
            .contains(&trash(&hub).display().to_string()));
        assert_eq!(outcomes(&hub), ["started", "partial"]);
        std::fs::remove_file(trash(&hub).join("note.txt")).unwrap();
        assert_removed(&hub);
    }

    // ---- Hidden rows ----

    /// The events and `removed` of the hub as Monitor reads them.
    fn monitor(hub: &Path) -> (usize, Value) {
        let root: home::Root = home::Root {
            name: "hub".into(),
            path: hub.to_path_buf(),
            hub: true,
        };
        let v = events(&[root], "root=hub").unwrap();
        (v["events"].as_array().unwrap().len(), v["removed"].clone())
    }

    /// AC27
    #[test]
    fn hidden_until_reopened() {
        type Reopen = fn(&Path) -> Result<Value, String>;
        let ways: [(&str, Reopen); 4] = [
            ("back", |h| intent::back(h, "x", "build", "more")),
            ("reject", |h| intent::reject(h, "x", "maintain", "more")),
            ("decide back", |h| {
                intent::decide(h, "x", "back", Some("build"), Some("more"))
            }),
            ("decide reject", |h| {
                intent::decide(h, "x", "reject", Some("maintain"), Some("more"))
            }),
        ];
        let is_hidden = json!([{"repo": "hub", "id": "x"}]);
        for (i, (way, reopen)) in ways.into_iter().enumerate() {
            let hub = done(&format!("rm-hidden{i}"));
            // Sent back and finished again before the removal: that does not list it.
            reopen(&hub).unwrap();
            finish(&hub, "x");
            assert_eq!(monitor(&hub).1, json!([]), "{way}");
            assert_removed(&hub);
            assert_eq!(monitor(&hub).1, is_hidden, "{way}");

            let before = monitor(&hub).0;
            let fields = json!({"event": "brief.read", "trace_id": "x"});
            telemetry::record(&hub, fields.as_object().unwrap().clone());
            assert_eq!(monitor(&hub), (before + 1, is_hidden.clone()), "{way}");

            wait_for_clock(&hub);
            reopen(&hub).unwrap();
            assert_eq!(monitor(&hub).1, json!([]), "{way}: open");
            finish(&hub, "x");
            assert_eq!(monitor(&hub).1, json!([]), "{way}: finished again");
            // The new worktree can be removed too.
            let a = util::git_path(&live(&hub).join("a"))
                .to_string_lossy()
                .into_owned();
            sh(&base(&hub, "a"), &["worktree", "add", "-q", &a, "aidlc/x"]);
            assert_removed(&hub);
            assert_eq!(monitor(&hub).1, is_hidden, "{way}: removed again");
        }

        // An unreadable state gives no reason to list it again.
        let hub = done("rm-hidden-bad");
        assert_removed(&hub);
        std::fs::write(state_path(&hub, "x"), "{").unwrap();
        assert_eq!(hidden(&hub).unwrap(), ["x"]);
    }

    #[test]
    fn detail_shows_the_last_removal() {
        let hub = done("rm-detail");
        assert_eq!(intent::detail(&hub, "x").unwrap()["removal"], Value::Null);
        assert_removed(&hub);
        let shown = intent::detail(&hub, "x").unwrap()["removal"].clone();
        assert_eq!(
            (&shown["outcome"], &shown["by"], &shown["via"]),
            (&json!("removed"), &json!(util::who()), &json!("board"))
        );
        intent::back(&hub, "x", "build", "more").unwrap();
        assert_eq!(intent::detail(&hub, "x").unwrap()["removal"], shown);
    }

    // ---- Reopened after a removal ----

    /// Puts `x` at `stage`, open, as `back` leaves it.
    fn open_at(hub: &Path, stage: &str) {
        let mut st = intent::state(hub, "x").unwrap();
        let mut status = "approved";
        for s in crate::stages::STAGES {
            if s.id == stage {
                status = "pending";
            }
            st["stages"][s.id] = json!({ "status": status });
        }
        std::fs::write(state_path(hub, "x"), st.to_string()).unwrap();
    }

    /// The points after which `worktrees/x` does not exist, and `None` for a complete removal.
    fn without_worktrees() -> Vec<Option<&'static str>> {
        let stopped = POINTS.iter().skip(1).map(|p| Some(*p));
        std::iter::once(None).chain(stopped).collect()
    }

    /// AC18
    #[test]
    fn commit_after_reopen_never_uses_a_damaged_worktree() {
        use crate::ship;
        let gh = Path::new("no-gh-in-this-test");
        for (i, point) in without_worktrees().into_iter().enumerate() {
            let hub = done_with_work(&format!("rm-reopen{i}"));
            intent::tests::set_bases(&hub);
            finish(&hub, "x");
            // git actions in a missing or damaged worktree could fall back to this repo.
            write(hub.join("notes.md"), "hub\n");
            sh(&hub, &["init", "-q"]);
            sh(&hub, &["add", "notes.md"]);
            sh(&hub, &["commit", "-q", "-m", "hub"]);
            let kept = || {
                (
                    branches(&hub),
                    sh(&hub, &["rev-parse", "HEAD"]),
                    sh(&hub, &["ls-files", "--stage"]),
                )
            };
            let before = kept();
            match point {
                Some(p) => stop_at(&hub, p),
                None => assert_removed(&hub),
            }
            if i % 2 == 0 {
                intent::back(&hub, "x", "build", "more").unwrap();
            } else {
                intent::reject(&hub, "x", "maintain", "more").unwrap();
            }

            let skipped = |out: &Value| {
                for row in out["repos"].as_array().unwrap() {
                    assert_eq!(row["skipped"], "no worktree yet", "{point:?}: {out}");
                    assert_eq!(row["pushed"], false, "{point:?}: {out}");
                }
            };
            skipped(&ship::commit_push(&hub, "x", None, &[]).unwrap());
            skipped(&ship::open_pr(&hub, "x", None, gh, &[]).unwrap());
            let out = ship::ship_close(&hub, "x", "stop", None, gh, &[]).unwrap();
            skipped(&out);
            assert_eq!(out["closed"], false, "{point:?}: {out}");
            for stage in ["build", "test", "deploy"] {
                open_at(&hub, stage);
                intent::tests::write_artifact(&hub, "x", stage);
                let reported = intent::report(&hub, "cli", Some("x"), stage);
                if stage == "build" {
                    // The plan is reported and accepted, so the next report is of the work.
                    reported.unwrap();
                    let mut st = intent::state(&hub, "x").unwrap();
                    st["stages"]["build"]["plan_accepted_revision"] =
                        st["stages"]["build"]["revision"].clone();
                    std::fs::write(state_path(&hub, "x"), st.to_string()).unwrap();
                    let e = intent::report(&hub, "cli", Some("x"), stage).unwrap_err();
                    assert!(e.contains("is missing"), "{point:?}: {e}");
                }
            }
            assert!(before == kept(), "{point:?}: something was committed");
            assert!(!live(&hub).exists(), "{point:?}");
        }
    }

    // ---- With a runner (Unix) ----

    #[cfg(unix)]
    mod with_runner {
        use super::*;
        use crate::runner_loop::{group_alive, Runner};
        use crate::spawn::Tools;
        use std::time::{Duration, Instant};

        /// A runner whose `claude` waits until [`stop`] and calls no other program.
        fn runner(hub: &Path) -> Runner {
            let dir = hub.parent().unwrap();
            let claude = dir.join("fake-claude");
            let text = include_str!("../../../tests/fixtures/fake-claude.sh");
            util::write_script(&claude, &text.replace("__DIR__", dir.to_str().unwrap()));
            std::fs::write(dir.join("fake.mode"), "sleep").unwrap();
            let tools = Tools {
                claude,
                gh: dir.join("missing-gh"),
                github_url: crate::worktree::tests::github_url(dir),
            };
            let env = [
                ("PATH", "/usr/bin:/bin".to_owned()),
                ("HOME", dir.join("userhome").display().to_string()),
                (
                    "DTECH_AIDLC_FAKE_KEYCHAIN",
                    dir.join("keychain").display().to_string(),
                ),
            ];
            let env = env.map(|(k, v)| (k.to_owned(), v)).to_vec();
            Runner::new(hub.to_path_buf(), dir.join("home"), tools, env)
        }

        fn run(hub: &Path) -> runner::Run {
            runner::load(hub, "x").unwrap().unwrap()
        }

        fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
            let t = Instant::now();
            while !done() {
                assert!(t.elapsed() < Duration::from_secs(20), "{what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The intent finishes, so the next tick ends its session.
        fn finish_run(hub: &Path, r: &mut Runner) {
            let pid = run(hub).pid.unwrap();
            finish(hub, "x");
            r.tick(util::now_ms());
            assert_eq!(run(hub).state, "done");
            assert!(!group_alive(pid));
        }

        /// AC12
        #[test]
        fn queued_run_waits_for_a_removal() {
            let hub = intent::tests::at_build("rm-queued");
            let mut r = runner(&hub);
            runner::enqueue(&hub, "x", 1).unwrap();
            let held = worktree::lock(&hub, "x").ok().unwrap();
            for _ in 0..2 {
                r.tick(util::now_ms());
                let waiting = run(&hub);
                assert_eq!(
                    (waiting.state.as_str(), waiting.reason.as_deref()),
                    ("queued", Some("its worktrees are being removed"))
                );
            }
            drop(held);
            r.tick(util::now_ms());
            let started = run(&hub);
            assert_eq!((started.state.as_str(), started.reason), ("running", None));
            r.shutdown();
        }

        /// AC19
        #[test]
        fn start_after_reopen_has_complete_worktrees() {
            let first = POINTS.iter().map(|p| Some(*p));
            for (i, point) in first.chain([None]).enumerate() {
                let hub = done_with_work(&format!("rm-restart{i}"));
                match point {
                    Some(p) => stop_at(&hub, p),
                    None => assert_removed(&hub),
                }
                intent::back(&hub, "x", "build", "more").unwrap();
                runner::run(&hub, "x", util::now_ms()).unwrap();
                let mut r = runner(&hub);
                r.tick(util::now_ms());
                let started = run(&hub);
                assert_eq!(started.state, "running", "{point:?}: {:?}", started.reason);
                for repo in ["a", "b"] {
                    let wt = live(&hub).join(repo);
                    assert_eq!(sh(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "aidlc/x");
                    assert_eq!(sh(&wt, &["status", "--porcelain"]), "", "{point:?}");
                    assert!(wt.join("src/main.rs").is_file(), "{point:?}");
                    // The same folder again, when it was still complete.
                    assert_eq!(wt.join(".env").is_file(), i < 2, "{point:?}");
                    assert!(!worktree_list(&hub, repo).contains("locked"), "{point:?}");
                }
                finish_run(&hub, &mut r);
                assert_removed(&hub);
            }
        }

        /// AC19: something stands where the worktrees have to go.
        #[test]
        fn start_is_blocked_when_the_worktrees_cannot_go_back() {
            let hub = done_with_work("rm-restartblocked");
            stop_at(&hub, "after the move");
            write(live(&hub).join("mine.txt"), "mine");
            intent::back(&hub, "x", "build", "more").unwrap();
            runner::run(&hub, "x", util::now_ms()).unwrap();
            runner(&hub).tick(util::now_ms());
            let blocked = run(&hub);
            assert_eq!(blocked.state, "blocked");
            let reason = blocked.reason.unwrap();
            for path in [live(&hub), trash(&hub).join("checking")] {
                assert!(reason.contains(&path.display().to_string()), "{reason}");
            }
            assert!(trash(&hub).join("checking/a/.env").is_file());
        }

        /// AC19: the hub starts no session for a task intent whose runner state is `done`.
        #[test]
        fn reopened_task_intent_is_not_started() {
            let hub = done_with_work("rm-taskdone");
            set_run(&hub, |r| r.state = "done".into());
            assert_removed(&hub);
            intent::back(&hub, "x", "build", "more").unwrap();
            assert_eq!(
                runner::run(&hub, "x", util::now_ms()),
                Err((409, "already_managed"))
            );
            runner(&hub).tick(util::now_ms());
            assert_eq!(run(&hub).state, "done");
            assert!(!live(&hub).exists() && !hub.parent().unwrap().join("calls").exists());
        }

        /// AC20
        #[test]
        fn start_holds_the_lock_until_the_pid_is_recorded() {
            let hub = intent::tests::at_build("rm-slowstart");
            let dir = hub.parent().unwrap().to_path_buf();
            let (asked, go) = (dir.join("fetch.asked"), dir.join("fetch.go"));
            let slow = dir.join("upload-pack.sh");
            util::write_script(
                &slow,
                &format!(
                    "#!/bin/sh\n: > '{}'\nwhile [ ! -e '{}' ]; do sleep 0.05; done\nexec git upload-pack \"$@\"\n",
                    asked.display(),
                    go.display()
                ),
            );
            sh(
                &base(&hub, "a"),
                &["config", "remote.origin.uploadpack", slow.to_str().unwrap()],
            );
            runner::enqueue(&hub, "x", 1).unwrap();
            let mut r = runner(&hub);
            let before = standing(&hub);
            let starting = std::thread::spawn(move || {
                r.tick(util::now_ms());
                r
            });
            wait_until("the fetch never started", || asked.exists());
            intent::close(&hub, "x", "not needed").unwrap();
            let busy = remove(&hub, "x", Via::Board).unwrap_err();
            std::fs::write(&go, "").unwrap();
            let mut r = starting.join().unwrap();
            assert_eq!((busy.status, busy.code), (409, "busy"));

            assert!(run(&hub).pid.is_some());
            let e = remove(&hub, "x", Via::Board).unwrap_err();
            assert_eq!((e.status, e.code), (409, "session_running"));
            assert!(before == standing(&hub) && log(&hub).is_empty());
            // The next tick ends the session of the closed intent; then it can be removed.
            r.tick(util::now_ms());
            assert_eq!(run(&hub).state, "done");
            assert_removed(&hub);
        }
    }
}

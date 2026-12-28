//! Removing a finished intent: its worktrees are deleted, on disk and in git's worktree list, and
//! its row leaves Monitor. The intent folder, the branches and the telemetry stay.
//!
//! A worktree is never deleted in place. All of them move out of `worktrees/<id>` in one rename,
//! are checked a second time, and only then deleted, so `worktrees/<id>` always holds complete
//! worktrees or does not exist. The folder's name in the trash says what a later try has to do
//! with it (`worktree::Places`): `checking` goes back, `delete-<ms>` may only be deleted.

use crate::ask::{refuse, Refused};
use crate::audit::{self, Scope, Via};
use crate::losses::{self, Walk};
use crate::util::Fingerprint;
use crate::worktree::{self, Places, StrayKind, Tree};
use crate::{changes, db, home, intent, runner, telemetry, util};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The audit log of removals: `{id, outcome, by, origin, via, started_at, at, repos}` per line,
/// with `outcome` `started`, `removed` or `partial`, and more for a task (see [`OfTask`]).
pub(crate) const LOG: &str = "removals";
/// The most ignored folders named per worktree. Ignored files are always all named.
const FOLDERS_MAX: usize = 20;
/// Folders that only hold build output. They sort last, so they are cut first.
const BUILD_FOLDERS: [&str; 5] = ["target", "node_modules", "dist", ".next", "__pycache__"];

/// Which deletion runs, as they treat what git cannot check differently.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    /// One finished intent: every clone must be readable.
    Finished,
    /// All intents of a task, whose loss a person confirmed: a clone that git cannot read is a
    /// warning.
    Task,
}

impl Mode {
    /// What a person has to do after a failure.
    fn again(self) -> &'static str {
        match self {
            Mode::Finished => "remove the intent again",
            Mode::Task => "delete the task again",
        }
    }

    /// The whole next step, where nothing else has to be done before it.
    fn retry(self) -> &'static str {
        match self {
            Mode::Finished => "Remove it again.",
            Mode::Task => "Delete the task again.",
        }
    }

    fn stays(self) -> &'static str {
        match self {
            Mode::Finished => "The intent stays listed.",
            Mode::Task => "The task stays.",
        }
    }
}

/// What the record of a deletion says when it is part of a task's.
pub(crate) struct OfTask<'a> {
    pub task: &'a str,
    pub discarded_unsaved: bool,
    /// Per repo what was lost, in numbers.
    pub discarded: &'a [Value],
}

/// One line of the log of removals. It names no file.
pub(crate) fn record_line(
    id: &str,
    outcome: &str,
    via: Via,
    started_at: &str,
    repos: Vec<Value>,
    of_task: Option<&OfTask>,
) -> Value {
    let mut line = json!({"id": id, "outcome": outcome, "by": util::who(),
        "origin": util::origin(), "via": via.as_str(), "started_at": started_at,
        "at": util::now_iso(), "repos": repos});
    if let Some(t) = of_task {
        line["task"] = json!(t.task);
        line["discarded_unsaved"] = json!(t.discarded_unsaved);
        line["discarded"] = json!(t.discarded);
    }
    line
}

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
            format!("The files of `{id}` are in use by another removal, a save or a session start. Try again in a few seconds."),
        ),
        worktree::LockError::Io(m) => refuse(500, "lock_failed", m),
    })?;
    // Before the state is read: a return after this moment lists the intent again.
    let started_at = util::now_iso();
    let record = |outcome: &str, repos: Vec<Value>| {
        (probes.record)(&record_line(id, outcome, via, &started_at, repos, None))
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
    let left = delete_all(hub, id, &places, Mode::Finished);
    let removed = left.removed();
    record(left.outcome(), left.record_rows()).map_err(|m| {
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
    approve_folder(&places(hub, id)?)
}

/// The rename from `checking` to `delete-<ms>`, after which the folder may only be deleted.
pub(crate) fn approve_folder(places: &Places) -> Result<(), Refused> {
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
pub(crate) fn undo(hub: &Path, id: &str, places: &Places, refusal: Refused) -> Refused {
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
pub(crate) struct Left {
    /// Per repo, with the message for a person when it failed.
    repos: Vec<(String, Result<(), String>)>,
    /// What still stands although no repo failed.
    other: Option<String>,
    /// What a person should do although everything that can be deleted is.
    pub warnings: Vec<String>,
}

impl Left {
    pub fn removed(&self) -> bool {
        self.other.is_none() && self.repos.iter().all(|(_, r)| r.is_ok())
    }

    pub fn outcome(&self) -> &'static str {
        if self.removed() {
            "removed"
        } else {
            "partial"
        }
    }

    pub fn record_rows(&self) -> Vec<Value> {
        let rows = self.repos.iter();
        rows.map(|(name, r)| json!({"name": name, "removed": r.is_ok()}))
            .collect()
    }

    pub fn to_json(&self, id: &str, removed: bool) -> Value {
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
pub(crate) fn delete_all(hub: &Path, id: &str, places: &Places, mode: Mode) -> Left {
    let deleting = places.deleting();
    let in_folders = deleting.iter().flat_map(|d| worktree::names_in(d));
    let mut names: BTreeSet<String> = in_folders.collect();
    let (entries, warnings) = entries_of(hub, id, places, mode);
    names.extend(entries.iter().flatten().map(|e| e.repo.clone()));
    let repos: Vec<(String, Result<(), String>)> = names
        .into_iter()
        .map(|name| {
            let result = match &entries {
                // Unknown whether git still lists it, so its folder stays for the next try.
                Err(e) => Err(e.message.clone()),
                Ok(all) => {
                    let own: Vec<&GitEntry> = all.iter().filter(|e| e.repo == name).collect();
                    delete_repo(places, &deleting, &name, &own, mode)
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
        other: left_over(hub, id, places, mode).filter(|_| repos.iter().all(|(_, r)| r.is_ok())),
        repos,
        warnings,
    }
}

/// An entry of git's worktree list that a deletion has to drop.
struct GitEntry {
    /// The repo folder of the intent it belongs to.
    repo: String,
    how: DropBy,
}

/// How an entry goes.
enum DropBy {
    /// `worktree::clear_missing`, which refuses a person's lock: the clone and the path.
    Strict(PathBuf, PathBuf),
    /// `worktree::drop_approved`
    Approved(worktree::Nested),
}

/// The entries that git still lists, in the order in which they go, and the warnings.
fn entries_of(
    hub: &Path,
    id: &str,
    places: &Places,
    mode: Mode,
) -> (Result<Vec<GitEntry>, Refused>, Vec<String>) {
    if mode == Mode::Finished {
        let entries = worktree::listed(hub, id).map(|all| {
            let strict = all.into_iter().map(|t| GitEntry {
                repo: t.repo,
                how: DropBy::Strict(t.base, t.path),
            });
            strict.collect()
        });
        return (entries, Vec::new());
    }
    let survey = match worktree::survey(hub, id) {
        Ok(survey) => survey,
        Err(e) => return (Err(e), Vec::new()),
    };
    let approved = survey.entries.into_iter().filter_map(|n| {
        Some(GitEntry {
            repo: worktree::repo_of(places, &n.place)?,
            how: DropBy::Approved(n),
        })
    });
    let warnings = survey.unreadable.iter().map(|(repo, clone)| {
        format!(
            "git cannot read the clone `{}` of `{repo}`, so it may still list worktrees that are gone. After you repaired it, run `git worktree prune` there.",
            clone.display()
        )
    });
    (Ok(approved.collect()), warnings.collect())
}

/// What still stands of a removal whose repos all succeeded; `None` when nothing does. For a task,
/// a clone that git cannot read is only a warning.
fn left_over(hub: &Path, id: &str, places: &Places, mode: Mode) -> Option<String> {
    let still_listed = match mode {
        Mode::Finished => !matches!(worktree::listed(hub, id), Ok(t) if t.is_empty()),
        Mode::Task => !matches!(worktree::survey(hub, id), Ok(s) if s.entries.is_empty()),
    };
    let again = mode.again();
    if !worktree::is_absent(&places.trash) {
        Some(format!(
            "`{}` is not empty. Look at what is left there, then {again}.",
            places.trash.display()
        ))
    } else if still_listed {
        Some(format!(
            "git may still list a worktree of `{id}`. {}.",
            capital(again)
        ))
    } else {
        None
    }
}

/// `text` as the start of a sentence.
fn capital(text: &str) -> String {
    let (first, rest) = text.split_at(1);
    first.to_uppercase() + rest
}

/// One repo: git's entries first, and its folder only when they are gone, so a later try still
/// finds the clone in the folder's `.git` file.
fn delete_repo(
    places: &Places,
    deleting: &[PathBuf],
    repo: &str,
    entries: &[&GitEntry],
    mode: Mode,
) -> Result<(), String> {
    let (stays, again) = (mode.stays(), mode.again());
    for e in entries {
        let dropped = match &e.how {
            DropBy::Strict(base, path) => worktree::clear_missing(base, path),
            DropBy::Approved(entry) => worktree::drop_approved(entry),
        };
        dropped.map_err(|e| {
            format!(
                "`{repo}`: git could not drop its worktree entry: {e}. {stays} {}",
                mode.retry()
            )
        })?;
    }
    for folder in deleting {
        delete_folder(places, folder, repo).map_err(|e| {
            format!(
                "`{repo}`: could not delete `{}`: {e}. {stays} Make the folder deletable, then {again}.",
                folder.join(repo).display()
            )
        })?;
    }
    Ok(())
}

/// The only code that deletes files: one entry of a `delete-<ms>` folder directly in the intent's
/// trash. Both are checked here again. Links are removed, never followed, inside the entry and in
/// place of it.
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
    let path = folder.join(entry);
    let is_link_or_file = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir());
    let deleted = if is_link_or_file {
        // Windows removes a link to a folder as a folder.
        std::fs::remove_file(&path).or_else(|e| match cfg!(windows) {
            true => std::fs::remove_dir(&path),
            false => Err(e),
        })
    } else if worktree::child_dir(folder, entry)? {
        std::fs::remove_dir_all(&path)
    } else {
        return Ok(());
    };
    deleted.map_err(|e| e.to_string())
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
pub(crate) fn ignored(t: &Tree) -> Result<(Vec<String>, usize), String> {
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

pub(crate) fn places(hub: &Path, id: &str) -> Result<Places, Refused> {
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
    let now = run.session();
    if run.is_live() || now != runner::Session::Gone {
        let mut message = format!(
            "A session of `{id}` is still running. Wait until it has stopped, then try again."
        );
        if let Some(way_out) = run.way_out(now) {
            message = format!("{message} {way_out}");
        }
        return Err(refuse(409, "session_running", message));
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
        submodules = initialised_submodules(t, &t.look()).map_err(git_failed)?;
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
fn initialised_submodules(t: &Tree, look: &changes::Look) -> Result<Vec<String>, String> {
    let out = look.read(&["ls-files", "--stage", "-z"])?;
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

// ---- What a task deletion would lose ----

/// The most files, hidden edits and commits that are named per worktree.
const SHOWN_MAX: usize = 200;

/// Why a worktree can hold more work than can be listed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reason {
    /// `locked`, `nested_worktree`, `submodule`, `git_repository`, `not_a_worktree`,
    /// `clone_unreadable`, `git_failed`, `link_or_file` or `unreadable_entry`.
    pub reason: &'static str,
    /// Inside the worktree; empty for the worktree itself.
    pub path: String,
    /// The text of a person's lock, or git's error.
    pub note: String,
}

/// All unsaved work of one worktree.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub repo: String,
    path: String,
    pub changed: Vec<String>,
    pub hidden: Vec<changes::HiddenEdit>,
    /// `<12 characters of the id> <subject>`
    pub commits: Vec<String>,
    /// Not empty: the lists above may be incomplete.
    pub unlistable: Vec<Reason>,
    /// Changes when any of the loss does, and only then.
    pub code: String,
}

impl Found {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.hidden.is_empty()
            && self.commits.is_empty()
            && self.unlistable.is_empty()
    }

    /// For a person: `{repo, path, files, hidden_files, commits, more, unlistable}`.
    pub fn to_json(&self) -> Value {
        let all = [self.changed.len(), self.hidden.len(), self.commits.len()];
        let more: usize = all.iter().map(|n| n.saturating_sub(SHOWN_MAX)).sum();
        let hidden = self.hidden.iter().take(SHOWN_MAX);
        let hidden: Vec<Value> = hidden
            .map(|h| json!({"path": h.shown(), "mark": h.mark}))
            .collect();
        json!({"repo": self.repo, "path": self.path,
            "files": &self.changed[..all[0].min(SHOWN_MAX)], "hidden_files": hidden,
            "commits": &self.commits[..all[2].min(SHOWN_MAX)], "more": more,
            "unlistable": self.reasons_json()})
    }

    fn reasons_json(&self) -> Value {
        if self.unlistable.is_empty() {
            return Value::Null;
        }
        let rows = self.unlistable.iter();
        rows.map(|r| {
            let mut row = json!({"reason": r.reason, "path": r.path});
            if !r.note.is_empty() {
                row["note"] = json!(r.note);
            }
            row
        })
        .collect()
    }

    /// For the record of a deletion, without any file name.
    pub fn counts(&self) -> Value {
        let mut reasons: Vec<&str> = self.unlistable.iter().map(|r| r.reason).collect();
        reasons.dedup();
        json!({"name": self.repo, "files": self.changed.len(), "hidden_files": self.hidden.len(),
            "commits": self.commits.len(), "unlistable": reasons})
    }
}

/// Finds all that deleting this worktree would lose, and stops at nothing: what git or the disk
/// refuses to tell becomes a reason. `stray` is set for a folder that git cannot check at all. The
/// answer is the same in place, moved aside and put back. `check_tree` is the strict check of
/// [`remove`] with an order and messages of its own.
pub(crate) fn inspect(t: &Tree, stray: Option<StrayKind>) -> Found {
    let mut reasons: Vec<Reason> = Vec::new();
    let mut add = |reason, path: String, note: String| {
        reasons.push(Reason { reason, path, note });
    };
    if let Some(kind) = stray {
        let reason = match kind {
            StrayKind::NotAWorktree => "not_a_worktree",
            StrayKind::CloneUnreadable => "clone_unreadable",
            StrayKind::LinkOrFile => "link_or_file",
        };
        add(reason, String::new(), String::new());
    }
    if let Some(text) = &t.locked {
        add("locked", String::new(), text.clone());
    }
    let mut known: Vec<Vec<u8>> = Vec::new();
    for n in &t.nested {
        let path = t.path_of_nested(n);
        known.push(path.clone().into_bytes());
        add("nested_worktree", path, n.lock.clone().unwrap_or_default());
    }

    let look = t.look_by_git_dir();
    // Without a git folder of its own, git would look for a repo above the worktree.
    let git_dir = t.git_dir.as_ref().filter(|_| t.exists && stray.is_none());
    if git_dir.is_some() {
        match initialised_submodules(t, &look) {
            Ok(found) => {
                for path in found {
                    known.push(path.clone().into_bytes());
                    add("submodule", path, String::new());
                }
            }
            Err(m) => add("git_failed", String::new(), m),
        }
    }
    let modules = git_dir.map(|d| losses::walk(&d.join("modules")));
    let modules = modules.filter(|w| !w.entries.is_empty() || !w.unreadable.is_empty());
    if modules.is_some() && !reasons.iter().any(|r| r.reason == "submodule") {
        reasons.push(Reason {
            reason: "submodule",
            path: String::new(),
            note: String::new(),
        });
    }

    let walk = losses::walk(&t.folder);
    let shown = |path: &[u8]| String::from_utf8_lossy(path).into_owned();
    let inner = walk.inner_repos(&known);
    let mut add = |reason, path: String, note: String| {
        reasons.push(Reason { reason, path, note });
    };
    for path in &inner {
        add("git_repository", shown(path), String::new());
    }
    for path in &walk.unreadable {
        add("unreadable_entry", shown(path), String::new());
    }

    let mut listed = Listed::default();
    if let Some(git_dir) = git_dir {
        known.extend(inner);
        match changes::task_changes(&look, &known) {
            Ok(found) => listed.changes = found,
            Err(m) => add("git_failed", String::new(), m),
        }
        match changes::hidden_edits(&look, git_dir) {
            Ok(found) => listed.hidden = found,
            Err(m) => add("git_failed", String::new(), m),
        }
    }
    if t.detached && !t.listed.is_empty() {
        match unsaved_commits(t) {
            Ok(found) => listed.commits = found,
            Err(m) => add("git_failed", String::new(), m),
        }
    }
    let code = match listed.code(t) {
        Ok(code) if reasons.is_empty() => code,
        Ok(_) => unlistable_code(t, &reasons, &walk, modules.as_ref()),
        Err(path) => {
            reasons.push(Reason {
                reason: "unreadable_entry",
                path: shown(&path),
                note: String::new(),
            });
            unlistable_code(t, &reasons, &walk, modules.as_ref())
        }
    };
    Found {
        repo: t.repo.clone(),
        path: t.path.display().to_string(),
        changed: listed.changes.files.iter().map(|p| shown(p)).collect(),
        hidden: listed.hidden,
        commits: listed
            .commits
            .iter()
            .map(|(id, subject)| format!("{} {subject}", id.get(..12).unwrap_or(id)))
            .collect(),
        unlistable: reasons,
        code,
    }
}

/// The unsaved work that git names.
#[derive(Default)]
struct Listed {
    changes: changes::TaskChanges,
    hidden: Vec<changes::HiddenEdit>,
    /// `(id, subject)`
    commits: Vec<(String, String)>,
}

impl Listed {
    /// Covers the content of every file, not only its name. The path of a file that cannot be read
    /// is the error.
    fn code(&self, t: &Tree) -> Result<String, Vec<u8>> {
        let mut f = Fingerprint::default();
        let mut file = |path: &[u8], mark: &str| {
            f.part(path);
            f.part(mark.as_bytes());
            losses::digest_file(&t.folder.join(changes::path_of(path)), &mut f)
                .map_err(|_| path.to_vec())
        };
        for path in &self.changes.files {
            file(path, "")?;
        }
        for h in &self.hidden {
            file(&h.path, h.mark)?;
        }
        f.part(&self.changes.staged);
        for (id, _) in &self.commits {
            f.part(id.as_bytes());
        }
        Ok(f.finish())
    }
}

/// Covers the reasons and everything on disk, and nothing that git prints about the files: its
/// texts can differ after the move.
fn unlistable_code(t: &Tree, reasons: &[Reason], walk: &Walk, modules: Option<&Walk>) -> String {
    let mut f = Fingerprint::default();
    let mut kinds: Vec<(&str, &str)> = reasons.iter().map(|r| (r.reason, &*r.path)).collect();
    kinds.sort_unstable();
    kinds.dedup();
    for (reason, path) in kinds {
        f.part(reason.as_bytes());
        f.part(path.as_bytes());
    }
    // A lock without a reason is not the same as no lock.
    let lock = |f: &mut Fingerprint, reason: &Option<String>| {
        f.part(if reason.is_some() { b"locked" } else { b"" });
        f.part(reason.as_deref().unwrap_or_default().as_bytes());
    };
    f.part(t.head.as_bytes());
    lock(&mut f, &t.locked);
    for n in &t.nested {
        f.part(t.path_of_nested(n).as_bytes());
        f.part(n.head.as_bytes());
        lock(&mut f, &n.lock);
    }
    for w in [Some(walk), modules].into_iter().flatten() {
        f.part(b"walk");
        w.digest(&mut f);
    }
    f.finish()
}

/// The commits of a detached HEAD that are on no branch, remote branch or tag, newest first.
fn unsaved_commits(t: &Tree) -> Result<Vec<(String, String)>, String> {
    if is_saved(t)? {
        return Ok(Vec::new());
    }
    let out = worktree::clone_git(
        &t.base,
        &[
            "log",
            "--no-color",
            "--no-show-signature",
            "--format=%H %s",
            &t.head,
            "--not",
            "--branches",
            "--remotes",
            "--tags",
        ],
    )?;
    let split = |l: &str| {
        let (id, subject) = l.split_once(' ').unwrap_or((l, ""));
        (id.to_owned(), subject.to_owned())
    };
    Ok(out.lines().map(split).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::worktree::tests::{repo, sh};
    use std::collections::BTreeMap;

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

    pub(crate) fn base(hub: &Path, name: &str) -> PathBuf {
        hub.join(".dtech-aidlc/repos").join(name)
    }

    pub(crate) fn worktree_list(hub: &Path, name: &str) -> String {
        sh(&base(hub, name), &["worktree", "list", "--porcelain"])
    }

    /// Makes `patterns` ignored in both clones and their worktrees.
    pub(crate) fn ignore(hub: &Path, patterns: &str) {
        for name in ["a", "b"] {
            let file = base(hub, name).join(".git/info/exclude");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, patterns).unwrap();
        }
    }

    pub(crate) fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Every path under `dir` with its bytes; a link is not followed.
    pub(crate) fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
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

    /// The paths that were added, removed or changed between two looks at a folder.
    fn differences<T: PartialEq>(
        before: &BTreeMap<String, T>,
        after: &BTreeMap<String, T>,
    ) -> Vec<String> {
        let gone = before.keys().filter(|p| !after.contains_key(*p));
        let gone = gone.map(|p| format!("removed {p}"));
        let new = after.iter().filter_map(|(p, now)| match before.get(p) {
            None => Some(format!("added {p}")),
            Some(then) if then != now => Some(format!("changed {p}")),
            Some(_) => None,
        });
        gone.chain(new).collect()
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
    pub(crate) fn permissions_work(dir: &Path) -> bool {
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
    pub(crate) fn writable(dir: &Path, yes: bool) {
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

    /// A process that leads its own group, as the runner starts a session.
    #[cfg(unix)]
    pub(crate) fn group_leader() -> std::process::Child {
        use std::os::unix::process::CommandExt;
        let mut sleep = std::process::Command::new("sleep");
        sleep.arg("60").process_group(0).spawn().unwrap()
    }

    /// What the runner recorded for `pid`, as it looks after the clock was set: `ps` shows another
    /// start time now. The clock of the machine is not touched.
    #[cfg(unix)]
    pub(crate) fn ident_before_a_clock_step(pid: u32) -> Option<runner::Ident> {
        let mut ident = crate::runner_loop::ident(pid).unwrap();
        ident.shown.as_mut().unwrap().start = "Mon Jan  1 00:00:00 2001".into();
        Some(ident)
    }

    /// A record of an older version whose start time does not fit the process any more.
    #[cfg(unix)]
    pub(crate) fn unsure_ident(pid: u32) -> Option<runner::Ident> {
        ident_before_a_clock_step(pid).map(|ident| runner::Ident {
            born: None,
            ..ident
        })
    }

    #[cfg(unix)]
    pub(crate) fn assert_way_out(message: &str, pid: u32) {
        for part in [
            format!("Process {pid} has the number of that session"),
            format!("`ps -fp {pid}`"),
            "wait or stop it".to_owned(),
            "restart that program so that it gets another number".to_owned(),
        ] {
            assert!(message.contains(&part), "{part:?} not in {message}");
        }
    }

    /// R6, AC42: nothing says whether the process is the session.
    #[cfg(unix)]
    #[test]
    fn unsure_session_is_refused_with_a_way_out() {
        let hub = done("rm-unsure");
        let mut session = group_leader();
        let pid = session.id();
        set_run(&hub, |r| {
            r.pid = Some(pid);
            r.ident = unsure_ident(pid);
        });
        // The hub does not end an unsure session, so a live state needs a person too.
        let refusals = ["done", "running", "paused"].map(|state| {
            set_run(&hub, |r| r.state = state.into());
            refused(&hub)
        });
        session.kill().unwrap();
        session.wait().unwrap();
        for (code, message) in refusals {
            assert_eq!(code, "session_running");
            assert_way_out(&message, pid);
        }
        set_run(&hub, |r| r.state = "done".into());
        assert_removed(&hub);
    }

    /// R6, AC14
    #[cfg(unix)]
    #[test]
    fn remove_after_a_clock_step_still_sees_the_session() {
        let hub = done("rm-clock");
        let mut session = group_leader();
        set_run(&hub, |r| {
            r.state = "done".into();
            r.pid = Some(session.id());
            r.ident = ident_before_a_clock_step(session.id());
        });
        let answer = remove(&hub, "x", Via::Cli);
        session.kill().unwrap();
        session.wait().unwrap();
        assert_eq!(answer.unwrap_err().code, "session_running");
        assert!(live(&hub).join("a").is_dir() && live(&hub).join("b").is_dir());
        assert_removed(&hub);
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

    // ---- Deleting in the two modes ----

    /// Moves the worktrees of `x` to a `delete-<ms>` folder, as a confirmed deletion does.
    fn approved(hub: &Path) -> Places {
        let trees: Vec<Tree> = worktree::survey(hub, "x").unwrap().all().cloned().collect();
        worktree::move_aside(hub, "x", &trees).unwrap();
        let p = places(hub, "x").unwrap();
        approve_folder(&p).unwrap();
        p
    }

    /// AC38
    #[test]
    fn delete_all_of_a_task_goes_on_with_a_broken_clone() {
        for hub_is_a_repo in [false, true] {
            let hub = done("rm-mode-task");
            if hub_is_a_repo {
                sh(&hub, &["init", "-q"]);
                sh(&hub, &["commit", "-q", "--allow-empty", "-m", "hub"]);
            }
            let p = approved(&hub);
            crate::worktree::tests::break_clone(&base(&hub, "b"), "HEAD");
            let left = delete_all(&hub, "x", &p, Mode::Task);
            assert!(left.removed(), "{}", left.to_json("x", false));
            assert!(!live(&hub).exists() && !trash(&hub).exists());
            assert!(!worktree_list(&hub, "a").contains("worktrees/x/"));
            assert_eq!(left.warnings.len(), 1);
            for part in ["git worktree prune", &base(&hub, "b").display().to_string()] {
                assert!(left.warnings[0].contains(part), "{}", left.warnings[0]);
            }
        }
    }

    /// AC25: `intent remove` stops when it cannot read every clone.
    #[test]
    fn delete_all_of_a_finished_intent_stops_at_a_broken_clone() {
        let hub = done("rm-mode-finished");
        let p = approved(&hub);
        crate::worktree::tests::break_clone(&base(&hub, "b"), "HEAD");
        let left = delete_all(&hub, "x", &p, Mode::Finished);
        assert!(!left.removed() && left.warnings.is_empty());
        let kept = p.deleting()[0].clone();
        assert!(kept.join("a/README.md").is_file() && kept.join("b/README.md").is_file());
        assert!(worktree_list(&hub, "a").contains("worktrees/x/"));
    }

    /// AC25: the text of `intent remove` when git does not drop an entry is the one of 2.36.0.
    #[test]
    fn entry_that_git_keeps_asks_to_remove_a_finished_intent_again() {
        let hub = done("rm-kept-entry");
        let p = approved(&hub);
        let at = text(&live(&hub).join("a"));
        sh(&base(&hub, "a"), &["worktree", "unlock", &at]);
        let by_hand = ["worktree", "lock", "--reason", "mine", &at];
        sh(&base(&hub, "a"), &by_hand);
        let left = delete_all(&hub, "x", &p, Mode::Finished).to_json("x", false);
        let error = left["repos"][0]["error"].as_str().unwrap();
        assert!(
            error.starts_with("`a`: git could not drop its worktree entry: ")
                && error.ends_with(". The intent stays listed. Remove it again."),
            "{error}"
        );
    }

    /// AC12
    #[cfg(unix)]
    #[test]
    fn delete_folder_removes_a_link_and_never_its_target() {
        use std::os::unix::fs::symlink;
        let hub = done("rm-link-entry");
        let p = places(&hub, "x").unwrap();
        let outside = hub.parent().unwrap().join("outside");
        write(outside.join("keep.txt"), "keep");
        let folder = p.trash.join("delete-1");
        write(folder.join("file"), "loose");
        symlink(&outside, folder.join("folder-link")).unwrap();
        symlink(outside.join("keep.txt"), folder.join("file-link")).unwrap();
        symlink("nowhere", folder.join("broken-link")).unwrap();
        for entry in ["file", "folder-link", "file-link", "broken-link"] {
            delete_folder(&p, &folder, entry).unwrap();
        }
        assert!(snapshot(&folder).is_empty());
        assert_eq!(snapshot(&outside).len(), 1);
    }

    // ---- What a task deletion would lose ----

    /// `inspect` of worktree `a`, wherever it is now.
    fn inspected(hub: &Path) -> Found {
        let found = worktree::survey(hub, "x").unwrap();
        let stray = found.strays.iter().find(|s| s.tree.repo == "a");
        let tree = found.trees.iter().find(|t| t.repo == "a");
        match (stray, tree) {
            (Some(s), _) => inspect(&s.tree, Some(s.kind)),
            (None, Some(t)) => inspect(t, None),
            _ => panic!("no worktree a"),
        }
    }

    fn reasons(f: &Found) -> Vec<(&str, &str)> {
        let all = f.unlistable.iter();
        all.map(|r| (r.reason, r.path.as_str())).collect()
    }

    pub(crate) fn text(p: &Path) -> String {
        util::git_path(p).to_string_lossy().into_owned()
    }

    /// `a` with a changed file, an untracked one and an edit under each mark.
    fn with_unsaved_work(name: &str) -> PathBuf {
        let hub = done(name);
        ignore(&hub, "scratch/\n");
        let a = live(&hub).join("a");
        for file in ["changed", "skipped", "assumed", "src/tracked"] {
            write(a.join(file), "one\n");
        }
        sh(&a, &["add", "."]);
        sh(&a, &["commit", "-q", "-m", "files"]);
        sh(&a, &["update-index", "--skip-worktree", "skipped"]);
        sh(&a, &["update-index", "--assume-unchanged", "assumed"]);
        for file in ["changed", "skipped", "assumed", "new/untracked"] {
            write(a.join(file), "two two\n");
        }
        hub
    }

    /// A submodule `sub` of `a` made with `git submodule update --init`, whose `.git` file then
    /// has a relative path.
    fn add_submodule(hub: &Path) -> PathBuf {
        add_submodule_to(hub, &live(hub).join("a"))
    }

    pub(crate) fn add_submodule_to(hub: &Path, a: &Path) -> PathBuf {
        let source = text(&hub.parent().unwrap().join("work/acme/a"));
        let allow = ["-c", "protocol.file.allow=always", "submodule"];
        sh(a, &[&allow[..], &["add", "-q", &source, "sub"]].concat());
        sh(
            a,
            &["commit", "-q", "-m", "sub", "--", ".gitmodules", "sub"],
        );
        sh(a, &["submodule", "deinit", "-q", "-f", "sub"]);
        let git_dir = PathBuf::from(sh(a, &["rev-parse", "--absolute-git-dir"]));
        std::fs::remove_dir_all(git_dir.join("modules")).unwrap();
        sh(a, &[&allow[..], &["update", "-q", "--init"]].concat());
        let link = std::fs::read_to_string(a.join("sub/.git")).unwrap();
        assert!(link.starts_with("gitdir: ../"), "{link}");
        write(a.join("sub/README.md"), "changed inside\n");
        git_dir
    }

    /// A worktree of `b` in the folder `at` of `a`, with a relative path in its `.git` file, as
    /// `worktree.useRelativePaths` of a newer git writes it.
    fn add_nested(hub: &Path, at: &str) {
        let inner = live(hub).join("a").join(at).join("inner");
        let args = ["worktree", "add", "-q", "--detach", &text(&inner)];
        sh(&base(hub, "b"), &args);
        let up = "../".repeat(5);
        write(
            inner.join(".git"),
            &format!("gitdir: {up}repos/b/.git/worktrees/inner\n"),
        );
        assert_eq!(sh(&inner, &["status", "--porcelain"]), "");
        write(inner.join("work.txt"), "mine");
    }

    pub(crate) fn init_repo(at: &Path) {
        std::fs::create_dir_all(at).unwrap();
        sh(at, &["init", "-q"]);
        write(at.join("only.txt"), "here");
        sh(at, &["add", "."]);
        sh(at, &["commit", "-q", "-m", "only here"]);
    }

    /// A name, what it does to a hub of [`with_unsaved_work`], and the reasons that `inspect` gives.
    type Case = (
        &'static str,
        fn(&Path),
        &'static [(&'static str, &'static str)],
    );

    fn inspect_cases() -> [Case; 16] {
        [
            ("plain", |_| {}, &[]),
            (
                "submodule",
                |h| {
                    add_submodule(h);
                },
                &[("submodule", "sub")],
            ),
            (
                "submodule with a new commit",
                |h| {
                    add_submodule(h);
                    let sub = live(h).join("a/sub");
                    sh(&sub, &["commit", "-q", "--allow-empty", "-m", "own"]);
                },
                &[("submodule", "sub")],
            ),
            (
                "submodule with a staged commit",
                |h| {
                    add_submodule(h);
                    let sub = live(h).join("a/sub");
                    sh(&sub, &["commit", "-q", "--allow-empty", "-m", "own"]);
                    sh(&live(h).join("a"), &["add", "sub"]);
                },
                &[("submodule", "sub")],
            ),
            (
                "marked submodule",
                |h| {
                    add_submodule(h);
                    let args = ["update-index", "--skip-worktree", "sub"];
                    sh(&live(h).join("a"), &args);
                },
                &[("submodule", "sub")],
            ),
            (
                "submodule that was removed",
                |h| {
                    add_submodule(h);
                    let a = live(h).join("a");
                    sh(&a, &["submodule", "deinit", "-q", "-f", "sub"]);
                },
                &[("submodule", "")],
            ),
            (
                "nested worktree, untracked",
                |h| add_nested(h, "other"),
                &[("nested_worktree", "other/inner")],
            ),
            (
                "nested worktree, tracked",
                |h| add_nested(h, "src"),
                &[("nested_worktree", "src/inner")],
            ),
            (
                "nested worktree, ignored",
                |h| add_nested(h, "scratch"),
                &[("nested_worktree", "scratch/inner")],
            ),
            (
                "locked nested worktree",
                |h| {
                    add_nested(h, "src");
                    let inner = text(&live(h).join("a/src/inner"));
                    let args = ["worktree", "lock", "--reason", "mine", &inner];
                    sh(&base(h, "b"), &args);
                },
                &[("nested_worktree", "src/inner")],
            ),
            (
                "own repo",
                |h| init_repo(&live(h).join("a/new/repo")),
                &[("git_repository", "new/repo")],
            ),
            (
                "own repo around tracked files",
                |h| init_repo(&live(h).join("a/src")),
                &[("git_repository", "src")],
            ),
            (
                "bare clone",
                |h| {
                    let source = text(&base(h, "a"));
                    let to = text(&live(h).join("a/scratch/bare"));
                    sh(h, &["clone", "-q", "--bare", &source, &to]);
                },
                &[("git_repository", "scratch/bare")],
            ),
            (
                "locked",
                |h| {
                    let at = text(&live(h).join("a"));
                    let args = ["worktree", "lock", "--reason", "usb", &at];
                    sh(&base(h, "a"), &args);
                },
                &[("locked", "")],
            ),
            (
                "damaged index",
                |h| write(base(h, "a").join(".git/worktrees/a/index"), "broken"),
                &[("git_failed", ""), ("git_failed", ""), ("git_failed", "")],
            ),
            (
                "clone that git cannot read",
                |h| crate::worktree::tests::break_clone(&base(h, "a"), "HEAD"),
                &[("clone_unreadable", "")],
            ),
        ]
    }

    /// AC44: the first and the second check of a deletion see the same, and so does the next one
    /// after the folder was put back.
    #[test]
    fn inspect_is_equal_in_place_moved_and_put_back() {
        for (i, (name, make, expected)) in inspect_cases().into_iter().enumerate() {
            let hub = with_unsaved_work(&format!("rm-same{i}"));
            make(&hub);
            let files = snapshot(&live(&hub));
            let first = inspected(&hub);
            assert_eq!(reasons(&first), expected, "{name}");
            if !matches!(name, "damaged index" | "clone that git cannot read") {
                for file in ["changed", "new/untracked"] {
                    assert!(first.changed.iter().any(|f| f == file), "{name}: {file}");
                }
                assert!(first.changed.iter().all(|f| !f.contains("inner")), "{name}");
                let marked: Vec<String> = first.hidden.iter().map(|h| h.shown()).collect();
                assert_eq!(marked, ["assumed", "skipped"], "{name}");
            }
            if name == "submodule with a staged commit" {
                assert!(first.changed.iter().any(|f| f == "sub"));
            }
            let trees: Vec<Tree> = worktree::survey(&hub, "x")
                .unwrap()
                .all()
                .cloned()
                .collect();
            worktree::move_aside(&hub, "x", &trees).unwrap();
            assert!(!live(&hub).exists());
            let moved = inspected(&hub);
            worktree::put_back(&hub, "x").unwrap();
            let back = inspected(&hub);
            for other in [&moved, &back] {
                assert_eq!(reasons(other), reasons(&first), "{name}");
                assert_eq!(other.changed, first.changed, "{name}");
                assert_eq!(other.hidden, first.hidden, "{name}");
                assert_eq!(other.commits, first.commits, "{name}");
                assert_eq!(other.code, first.code, "{name}");
            }
            let changed = differences(&files, &snapshot(&live(&hub)));
            assert!(changed.is_empty(), "{name}: a check wrote: {changed:?}");
        }
    }

    /// Inode, size, modification and change time of `dir` and of everything in it. Unlike
    /// [`snapshot`] it also shows a file that was written and deleted: the times of its folder
    /// change.
    #[cfg(unix)]
    fn stamps(dir: &Path) -> BTreeMap<String, [i64; 6]> {
        use std::os::unix::fs::MetadataExt;
        fn walk(path: &Path, out: &mut BTreeMap<String, [i64; 6]>) {
            let m = std::fs::symlink_metadata(path).unwrap();
            let stamp = [
                m.ino() as i64,
                m.size() as i64,
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            ];
            out.insert(path.display().to_string(), stamp);
            if m.is_dir() {
                for e in std::fs::read_dir(path).unwrap() {
                    walk(&e.unwrap().path(), out);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, &mut out);
        out
    }

    /// AC4, AC44: a check only reads, in the worktrees and in the clones.
    #[cfg(unix)]
    #[test]
    fn inspect_writes_nothing_in_place_or_moved() {
        for (i, (name, make, _)) in inspect_cases().into_iter().enumerate() {
            let hub = with_unsaved_work(&format!("rm-reads{i}"));
            make(&hub);
            let looked_at = || {
                let mut all = stamps(&hub.join(".dtech-aidlc/repos"));
                all.extend(stamps(&hub.join(".dtech-aidlc/worktrees")));
                all
            };
            let check_only_reads = |place: &str| {
                let before = looked_at();
                inspected(&hub);
                let changed = differences(&before, &looked_at());
                assert!(changed.is_empty(), "{name}, {place}: {changed:?}");
            };
            check_only_reads("in place");
            let trees: Vec<Tree> = worktree::survey(&hub, "x")
                .unwrap()
                .all()
                .cloned()
                .collect();
            worktree::move_aside(&hub, "x", &trees).unwrap();
            check_only_reads("moved");
        }
    }

    /// AC16, AC40: whatever changes in the unsaved work changes the code, also when git's own list
    /// stays the same.
    #[test]
    fn loss_code_changes_with_the_content() {
        let hub = with_unsaved_work("rm-code");
        let a = live(&hub).join("a");
        let mut codes = vec![inspected(&hub).code];
        let mut changed = |what: &str| {
            let code = inspected(&hub).code;
            assert!(!codes.contains(&code), "{what}");
            codes.push(code);
        };
        write(a.join("changed"), "TWO TWO\n");
        changed("a changed file of the same size");
        write(a.join("skipped"), "TWO TWO\n");
        changed("a hidden edit of the same size");
        write(a.join("another"), "x");
        changed("another file");
        write(a.join("another"), "y");
        sh(&a, &["add", "another"]);
        changed("a staged file");
        let staged = std::fs::read(a.join("another")).unwrap();
        write(a.join("another"), "z");
        sh(&a, &["add", "another"]);
        std::fs::write(a.join("another"), staged).unwrap();
        changed("only the staged content");
        sh(&a, &["checkout", "-q", "--detach"]);
        sh(&a, &["commit", "-q", "-m", "loose"]);
        changed("a commit on no branch");

        let inner = a.join("scratch/repo");
        init_repo(&inner);
        changed("another repo");
        sh(&inner, &["commit", "-q", "--allow-empty", "-m", "next"]);
        changed("a commit in it");
        sh(&inner, &["branch", "later"]);
        changed("a branch in it");
        write(inner.join("only.txt"), "longer text");
        changed("a file in it");
    }

    /// AC7
    #[test]
    fn inspect_names_commits_on_no_branch() {
        let hub = done("rm-loose");
        let a = live(&hub).join("a");
        assert!(inspected(&hub).is_empty());
        sh(&a, &["checkout", "-q", "--detach"]);
        assert!(inspected(&hub).is_empty());
        for subject in ["First try", "Second try"] {
            sh(&a, &["commit", "-q", "--allow-empty", "-m", subject]);
        }
        let head = sh(&a, &["rev-parse", "HEAD"]);
        let found = inspected(&hub);
        assert_eq!(found.commits.len(), 2);
        assert_eq!(found.commits[0], format!("{} Second try", &head[..12]));
        // The folder is gone: the commits still are a loss.
        std::fs::remove_dir_all(&a).unwrap();
        let gone = inspected(&hub);
        assert_eq!(gone.commits, found.commits);
        assert!(gone.unlistable.is_empty());
    }

    /// The commit of a submodule stays in the worktree's git folder after `git submodule deinit`.
    #[test]
    fn inspect_covers_the_data_of_a_removed_submodule() {
        let hub = done("rm-deinit");
        let git_dir = add_submodule(&hub);
        let a = live(&hub).join("a");
        let sub = a.join("sub");
        sh(&sub, &["commit", "-q", "-am", "only here"]);
        sh(&a, &["submodule", "deinit", "-q", "-f", "sub"]);
        assert_eq!(sh(&a, &["status", "--porcelain"]), "");
        let found = inspected(&hub);
        assert_eq!(reasons(&found), [("submodule", "")]);
        write(git_dir.join("modules/sub/refs/heads/more"), "x");
        assert_ne!(inspected(&hub).code, found.code);
    }

    #[test]
    fn inspect_shows_at_most_200_files_and_counts_the_rest() {
        let hub = done("rm-many");
        let a = live(&hub).join("a");
        for i in 0..203 {
            write(a.join(format!("{i:03}")), "x");
        }
        let found = inspected(&hub);
        let shown = found.to_json();
        assert_eq!(shown["files"].as_array().unwrap().len(), 200);
        assert_eq!(
            (&shown["more"], &shown["unlistable"]),
            (&json!(3), &Value::Null)
        );
        write(a.join("202"), "y");
        assert_ne!(inspected(&hub).code, found.code, "the code covers all");
        assert_eq!(found.counts()["files"], 203);
    }

    /// AC41
    #[cfg(unix)]
    #[test]
    fn inspect_follows_no_link_and_opens_no_fifo() {
        use std::os::unix::fs::symlink;
        let hub = done("rm-links");
        let a = live(&hub).join("a");
        let outside = hub.parent().unwrap().join("outside.txt");
        write(outside.clone(), "secret");
        symlink(&outside, a.join("link")).unwrap();
        symlink("..", a.join("parent")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(a.join("pipe"))
            .status();
        assert!(made.unwrap().success());
        let found = inspected(&hub);
        assert!(["link", "parent"]
            .iter()
            .all(|f| found.changed.iter().any(|c| c == f)));
        write(outside.clone(), "changed");
        assert_eq!(inspected(&hub).code, found.code);
        std::fs::remove_file(a.join("link")).unwrap();
        symlink("elsewhere", a.join("link")).unwrap();
        assert_ne!(inspected(&hub).code, found.code);
        assert_eq!(std::fs::read_to_string(outside).unwrap(), "changed");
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
    pub(crate) mod with_runner {
        use super::*;
        use crate::runner_loop::{group_alive, Runner};
        use crate::spawn::Tools;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        /// A runner that ticks in its own thread, as in a running hub, until this is dropped.
        pub(crate) struct Ticking(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

        impl Ticking {
            pub(crate) fn start(mut r: Runner) -> Ticking {
                let stop = Arc::new(AtomicBool::new(false));
                let seen = stop.clone();
                let thread = std::thread::spawn(move || {
                    while !seen.load(Ordering::SeqCst) {
                        r.tick(util::now_ms());
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    r.shutdown();
                });
                Ticking(stop, Some(thread))
            }
        }

        impl Drop for Ticking {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
                let _ = self.1.take().map(|t| t.join());
            }
        }

        /// Starts a session of every intent in `ids`; its `claude` acts in `mode`.
        pub(crate) fn sessions(hub: &Path, ids: &[&str], mode: &str) -> Runner {
            let mut r = runner(hub);
            std::fs::write(hub.parent().unwrap().join("fake.mode"), mode).unwrap();
            let config = hub.join(".dtech-aidlc/config.json");
            let mut v: Value =
                serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
            v["max_parallel"] = json!(4);
            std::fs::write(&config, v.to_string()).unwrap();
            for id in ids {
                runner::enqueue(hub, id, 1).unwrap();
            }
            r.tick(util::now_ms());
            for id in ids {
                let run = runner::load(hub, id).unwrap().unwrap();
                assert_eq!(run.state, "running", "{id}: {:?}", run.reason);
            }
            // The fake has set its traps when it says so.
            wait_until("the session never started", || {
                ids.iter().all(|id| {
                    let run = runner::load(hub, id).unwrap().unwrap();
                    let log = runner::log_tail(&intent::intent_dir(hub, id), &run);
                    log.is_some_and(|l| l.contains("fake: started"))
                })
            });
            r
        }

        /// A runner whose `claude` waits until [`stop`] and calls no other program.
        pub(crate) fn runner(hub: &Path) -> Runner {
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

        /// Replaces the stored run of an intent, also by text that cannot be read, and returns what
        /// was stored.
        pub(crate) fn store_run(hub: &Path, id: &str, text: &str) -> String {
            let c = crate::db::open_default().unwrap();
            let key = crate::db::key(hub);
            let old = "SELECT json FROM runner WHERE hub = ?1 AND intent = ?2";
            let old: String = c.query_row(old, [&*key, id], |r| r.get(0)).unwrap();
            let update = "UPDATE runner SET json = ?3 WHERE hub = ?1 AND intent = ?2";
            assert_eq!(c.execute(update, [&*key, id, text]).unwrap(), 1);
            old
        }

        pub(crate) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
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
                    (
                        "queued",
                        Some("its files are in use by a removal or a save")
                    )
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

//! Base clones and per-intent worktrees for hub task intents (D9).
//! Base clone: the repo's `path`, else `<hub>/.dtech-aidlc/repos/<name>/`. Worktree:
//! `<hub>/.dtech-aidlc/worktrees/<id>/<name>` on branch `aidlc/<id>`. Branches are never deleted.
//!
//! `<hub>/.dtech-aidlc/worktrees/.trash` is where `removal` moves an intent's worktrees before it
//! deletes them (see [`Places`]). An intent id has no dot, so it is never an intent's folder.

use crate::ask::{refuse, Refused};
use crate::repos::HubRepo;
use crate::util;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// A repo's base clone: `path` (with `~/` expanded) when set, else `<hub>/.dtech-aidlc/repos/<name>/`.
pub fn base(hub: &Path, repo: &HubRepo) -> PathBuf {
    match repo.path.as_deref() {
        Some(p) => match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
            _ => PathBuf::from(p),
        },
        None => hub.join(".dtech-aidlc").join("repos").join(&repo.name),
    }
}

/// `<hub>/.dtech-aidlc/worktrees/<id>`.
fn intent_worktrees(hub: &Path, id: &str) -> PathBuf {
    hub.join(".dtech-aidlc").join("worktrees").join(id)
}

/// Runs `git -C <dir> <args>`; stdout, or the first stderr line as the error.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_env(dir, args, &[])
}

/// `git` with `env` added (the GitHub method B vars, P2c D6).
fn git_env(dir: &Path, args: &[&str], env: &[(String, String)]) -> Result<String, String> {
    run(Command::new("git")
        .arg("-C")
        .arg(util::git_path(dir))
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v))))
}

/// [`git`] in the clone `base` and in no repo above it. A broken clone in a hub that is a git repo
/// itself would else answer with the hub's worktrees.
pub(crate) fn clone_git(base: &Path, args: &[&str]) -> Result<String, String> {
    let above = canonical(base).parent().map(util::git_path);
    let above = above.unwrap_or_default().to_string_lossy().into_owned();
    git_env(base, args, &[("GIT_CEILING_DIRECTORIES".into(), above)])
}

fn run(cmd: &mut Command) -> Result<String, String> {
    run_bytes(cmd).map(|b| String::from_utf8_lossy(&b).trim_end().to_owned())
}

fn run_bytes(cmd: &mut Command) -> Result<Vec<u8>, String> {
    let out = cmd.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("git failed").to_owned());
    }
    Ok(out.stdout)
}

/// `repo.default_branch`, else `origin/HEAD` of the clone `b`.
pub(crate) fn default_branch(b: &Path, repo: &HubRepo) -> Result<String, String> {
    match &repo.default_branch {
        Some(d) => Ok(d.clone()),
        None => git(b, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .ok()
            .and_then(|r| r.strip_prefix("origin/").map(str::to_owned))
            .ok_or(format!(
                "{}: default branch unknown; run Check access",
                repo.name
            )),
    }
}

/// The base commit of the intent's worktree of `repo`: `merge-base HEAD origin/<default>` (the
/// fork point; right after creation it is `origin/<default>`). Must be 40-hex.
pub fn base_commit(hub: &Path, id: &str, repo: &HubRepo) -> Result<String, String> {
    let wt = intent_worktrees(hub, id).join(&repo.name);
    let db = default_branch(&wt, repo)?;
    let sha = git(&wt, &["merge-base", "HEAD", &format!("origin/{db}")])
        .map_err(|e| format!("{}: cannot find the base commit: {e}", repo.name))?;
    if !crate::extension::valid_base(&sha) {
        return Err(format!("{}: unexpected base commit {sha:?}", repo.name));
    }
    Ok(sha)
}

/// The frozen `st.repos` of an intent as `(repo, deploy_order)`; a frozen repo missing from
/// `repos.json` is an error.
pub fn frozen(hub: &Path, st: &serde_json::Value) -> Result<Vec<(HubRepo, u32)>, String> {
    let Some(rows) = st["repos"].as_array().filter(|a| !a.is_empty()) else {
        return Ok(Vec::new());
    };
    let all = crate::repos::load_hub(hub)?;
    rows.iter()
        .map(|r| {
            let name = r["name"].as_str().unwrap_or_default();
            let repo = all
                .iter()
                .find(|h| h.name == name)
                .ok_or(format!("frozen repo {name} is not in repos.json"))?;
            Ok((repo.clone(), r["deploy_order"].as_u64().unwrap_or(0) as u32))
        })
        .collect()
}

/// Build evidence over the frozen worktrees, repos by name: per repo its name, the diff from the
/// merge base with `origin/<default>` (committed and uncommitted), and each untracked file as
/// length-prefixed path and contents. Fails closed on a missing worktree, conflicts or a git error.
pub fn evidence(hub: &Path, id: &str, frozen: &[(HubRepo, u32)]) -> Result<Vec<u8>, String> {
    let mut repos: Vec<&HubRepo> = frozen.iter().map(|(r, _)| r).collect();
    repos.sort_by(|x, y| x.name.cmp(&y.name));
    let mut out = Vec::new();
    let push = |out: &mut Vec<u8>, b: &[u8]| {
        out.extend_from_slice(&(b.len() as u64).to_le_bytes());
        out.extend_from_slice(b);
    };
    for repo in repos {
        let name = &repo.name;
        let wt = intent_worktrees(hub, id).join(name);
        if !wt.is_dir() {
            return Err(format!("{name}: worktree {} is missing", wt.display()));
        }
        let g = |args: &[&str]| {
            run_bytes(
                Command::new("git")
                    .arg("-C")
                    .arg(util::git_path(&wt))
                    .args(args),
            )
            .map_err(|e| format!("{name}: {e}"))
        };
        if !g(&["ls-files", "-u", "-z"])?.is_empty() {
            return Err(format!(
                "{name}: cannot review Build implementation with unresolved Git conflicts"
            ));
        }
        let db = default_branch(&wt, repo)?;
        let mb = String::from_utf8_lossy(&g(&["merge-base", "HEAD", &format!("origin/{db}")])?)
            .trim()
            .to_owned();
        push(&mut out, name.as_bytes());
        push(
            &mut out,
            &g(&[
                "diff",
                &mb,
                "--binary",
                "--",
                ".",
                ":(exclude).dtech-aidlc/**",
                ":(exclude)target/**",
            ])?,
        );
        for path in g(&["ls-files", "--others", "--exclude-standard", "-z"])?
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
        {
            if path.starts_with(b".dtech-aidlc/") || path.starts_with(b"target/") {
                continue;
            }
            let rel = String::from_utf8_lossy(path);
            let bytes = std::fs::read(wt.join(&*rel))
                .map_err(|e| format!("{name}: cannot read untracked file {rel}: {e}"))?;
            push(&mut out, path);
            push(&mut out, &bytes);
        }
    }
    Ok(out)
}

/// Clones `<github_url><owner>/<repo>.git` into the base when the base folder is missing.
pub fn ensure_clone(
    hub: &Path,
    repo: &HubRepo,
    github_url: &str,
    env: &[(String, String)],
) -> Result<PathBuf, String> {
    let b = base(hub, repo);
    if !b.exists() {
        if let Some(parent) = b.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("{}: cannot create {}: {e}", repo.name, parent.display()))?;
        }
        let url = format!("{github_url}{}.git", repo.github);
        run(Command::new("git")
            .args(["clone", "-q", &url])
            .arg(util::git_path(&b))
            .envs(env.iter().map(|(k, v)| (k, v))))
        .map_err(|e| format!("{}: clone failed: {e}", repo.name))?;
    }
    Ok(b)
}

/// Fetches each frozen repo (in Deploy order), creates or reuses its worktree on `aidlc/<id>`,
/// then removes worktrees of repos no longer in the set. Returns the worktree paths. `env` is
/// added to every git command that may reach the remote or create a worktree.
pub fn prepare(
    hub: &Path,
    id: &str,
    frozen: &[(HubRepo, u32)],
    github_url: &str,
    env: &[(String, String)],
) -> Result<Vec<PathBuf>, String> {
    let mut order: Vec<&(HubRepo, u32)> = frozen.iter().collect();
    order.sort_by(|x, y| (x.1, &x.0.name).cmp(&(y.1, &y.0.name)));
    let branch = format!("aidlc/{id}");
    let mut out = Vec::with_capacity(order.len());
    for (repo, _) in order {
        let name = &repo.name;
        let b = ensure_clone(hub, repo, github_url, env)?;
        git_env(&b, &["fetch", "-q", "origin"], env)
            .map_err(|e| format!("{name}: fetch failed: {e}"))?;
        let db = default_branch(&b, repo)?;
        let wt = intent_worktrees(hub, id).join(name);
        let reuse = wt.exists()
            && git_env(&wt, &["rev-parse", "--abbrev-ref", "HEAD"], env).as_deref()
                == Ok(branch.as_str());
        if !reuse {
            // git still lists a worktree whose folder is gone, and would refuse to add it again.
            if is_absent(&wt) {
                clear_missing(&b, &wt).map_err(|e| format!("{name}: {e}"))?;
            }
            std::fs::create_dir_all(intent_worktrees(hub, id))
                .map_err(|e| format!("cannot create worktrees folder: {e}"))?;
            let wt_s = util::git_path(&wt).to_string_lossy().into_owned();
            let has_branch = git_env(
                &b,
                &[
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("refs/heads/{branch}"),
                ],
                env,
            )
            .is_ok();
            let start = format!("origin/{db}");
            let args: Vec<&str> = if has_branch {
                vec!["worktree", "add", "-q", &wt_s, &branch]
            } else {
                vec!["worktree", "add", "-q", "-b", &branch, &wt_s, &start]
            };
            git_env(&b, &args, env).map_err(|e| format!("{name}: worktree add failed: {e}"))?;
        }
        out.push(wt);
    }
    let keep: Vec<&str> = frozen.iter().map(|(r, _)| r.name.as_str()).collect();
    reconcile(hub, id, &keep)?;
    Ok(out)
}

/// Removes every worktree under `worktrees/<id>/` whose name is not in `keep`, with
/// `git worktree remove --force` in its base clone. Never deletes a folder by hand.
pub fn reconcile(hub: &Path, id: &str, keep: &[&str]) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(intent_worktrees(hub, id)) else {
        return Ok(());
    };
    let repos = crate::repos::load_hub(hub).unwrap_or_default();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if keep.contains(&name.as_str()) {
            continue;
        }
        let wt = e.path();
        // The base clone: from repos.json, else from the worktree's `.git` file.
        let b = repos
            .iter()
            .find(|r| r.name == name)
            .map(|r| base(hub, r))
            .or_else(|| base_of_git_dir(&git_file(&wt)?));
        let b = b.ok_or(format!(
            "{name}: cannot find the base clone of {}",
            wt.display()
        ))?;
        let wt_s = util::git_path(&wt).to_string_lossy().into_owned();
        git(&b, &["worktree", "remove", "--force", &wt_s])
            .map_err(|e| format!("{name}: worktree remove failed: {e}"))?;
    }
    Ok(())
}

/// The path in a worktree's `.git` file, with `/` separators.
fn git_file(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(".git")).ok()?;
    let dir = text.trim().strip_prefix("gitdir: ")?;
    Some(dir.replace('\\', "/"))
}

/// The clone whose `.git/worktrees/` holds `git_dir`.
fn base_of_git_dir(git_dir: &str) -> Option<PathBuf> {
    let (base, _) = git_dir.rsplit_once("/.git/worktrees/")?;
    Some(PathBuf::from(base))
}

// ---- What `removal` needs: list, lock, move and put back an intent's worktrees ----

/// The reason of the git lock the hub sets on a worktree while its folder is moved. git keeps the
/// entry of a locked worktree, also when `git gc` or `git worktree prune` finds the folder missing.
/// The hub releases only a lock with exactly this reason.
const HUB_LOCK: &str = "dtech-aidlc removal";

/// Nothing is at `p`, not even a broken link. When that cannot be told, something may be there.
pub(crate) fn is_absent(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Whether `parent/<name>` exists. It must be a real folder directly in `parent`, not a link.
pub(crate) fn child_dir(parent: &Path, name: &str) -> Result<bool, String> {
    let p = parent.join(name);
    if is_absent(&p) {
        return Ok(false);
    }
    let real = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir())
        && canonical(&p) == canonical(parent).join(name);
    if real {
        Ok(true)
    } else {
        Err(format!("{} is not a real folder", p.display()))
    }
}

/// `p` in canonical form. For a missing path: its nearest existing parent in canonical form plus
/// the rest, so two spellings of one missing path still compare as equal.
fn canonical(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = p;
    loop {
        if let Ok(c) = at.canonicalize() {
            return rest.iter().rev().fold(c, |c, name| c.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// `dir/<rel>` with `..` and `.` resolved by name: a part of it may not exist any more.
fn resolve(dir: &Path, rel: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in dir.join(rel).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The folders of one intent under `<hub>/.dtech-aidlc/worktrees`.
pub(crate) struct Places {
    /// `worktrees`
    root: PathBuf,
    /// `worktrees/<id>`: the complete worktrees.
    pub live: PathBuf,
    /// `worktrees/.trash/<id>`
    pub trash: PathBuf,
    /// `worktrees/.trash/<id>/checking`: moved but not yet approved for deletion. It goes back.
    pub checking: PathBuf,
    id: String,
}

impl Places {
    /// Refuses an id that could name another folder.
    pub fn of(hub: &Path, id: &str) -> Result<Places, String> {
        if !util::valid_id(id) {
            return Err(format!("invalid intent id: {id}"));
        }
        let live = intent_worktrees(hub, id);
        let root = live.parent().expect("worktrees/<id>").to_path_buf();
        let trash = root.join(".trash").join(id);
        Ok(Places {
            checking: trash.join("checking"),
            id: id.to_owned(),
            root,
            live,
            trash,
        })
    }

    /// Every folder of the intent that exists is a real folder in its place, not a link.
    fn verify(&self) -> Result<(), Refused> {
        let bad = |m: String| {
            refuse(
                409,
                "not_a_worktree",
                format!("{m}. Look at it, move it away, then try again."),
            )
        };
        child_dir(&self.root, &self.id).map_err(bad)?;
        if self.trash_is_real().map_err(bad)? {
            child_dir(&self.trash, "checking").map_err(bad)?;
        }
        Ok(())
    }

    /// Whether `.trash/<id>` exists; an error when it or `.trash` is not a real folder.
    pub fn trash_is_real(&self) -> Result<bool, String> {
        Ok(child_dir(&self.root, ".trash")? && child_dir(&self.root.join(".trash"), &self.id)?)
    }

    /// The `delete-<ms>` folders: checked and recorded, they may only be deleted.
    pub fn deleting(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = names_in(&self.trash)
            .into_iter()
            .filter(|n| is_delete_name(n))
            .map(|n| self.trash.join(n))
            .collect();
        out.sort();
        out
    }

    /// Drops `.trash/<id>` when it is empty.
    pub fn tidy(&self) {
        let _ = std::fs::remove_dir(&self.trash);
    }
}

/// `delete-<digits>`
pub(crate) fn is_delete_name(name: &str) -> bool {
    name.strip_prefix("delete-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The names in a folder; none when it cannot be read.
pub(crate) fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Proof that no removal and no other session start works on this intent.
pub struct IntentLock(std::fs::File);

impl Drop for IntentLock {
    /// Closing the file is not enough: a child process that another thread starts at this moment
    /// can hold a copy of the handle, and the lock with it.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[derive(Debug, PartialEq)]
pub enum LockError {
    /// A removal or a session start holds it.
    Busy,
    Io(String),
}

/// Opens `.trash/<name>` for an OS file lock. The file is always empty and never deleted. Creates
/// `.trash` with its `.gitignore` when it is missing.
pub(crate) fn open_lock(hub: &Path, name: &str) -> Result<(PathBuf, std::fs::File), String> {
    let root = hub.join(".dtech-aidlc").join("worktrees");
    let trash = root.join(".trash");
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::create_dir_all(&root).map_err(|e| io(&root, e))?;
    if !child_dir(&root, ".trash")? {
        match std::fs::create_dir(&trash) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(io(&trash, e)),
            _ => {}
        }
    }
    // First, so the trash never shows in the git status of a hub that is a git repo.
    let ignore = trash.join(".gitignore");
    let ignored = || std::fs::read_to_string(&ignore).is_ok_and(|t| t == "*\n");
    if !ignored() {
        if let Err(e) = util::write_atomic(&ignore, "*\n") {
            // Another intent's lock may have written it at the same moment.
            if !ignored() {
                return Err(io(&ignore, e));
            }
        }
    }
    let path = trash.join(name);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{} is not a file", path.display()));
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| io(&path, e))?;
    Ok((path, file))
}

/// Takes the intent's lock without waiting: an OS file lock on `.trash/<id>.lock`.
pub fn lock(hub: &Path, id: &str) -> Result<IntentLock, LockError> {
    if !util::valid_id(id) {
        return Err(LockError::Io(format!("invalid intent id: {id}")));
    }
    let (path, file) = open_lock(hub, &format!("{id}.lock")).map_err(LockError::Io)?;
    match file.try_lock() {
        Ok(()) => Ok(IntentLock(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Busy),
        Err(std::fs::TryLockError::Error(e)) => {
            Err(LockError::Io(format!("{}: {e}", path.display())))
        }
    }
}

/// One worktree as `git worktree list` shows it.
#[derive(Clone)]
struct Entry {
    /// The path exactly as git prints it, for the git commands that take it back.
    listed: String,
    head: String,
    detached: bool,
    lock: Option<String>,
    /// The clone itself, not a linked worktree.
    main: bool,
}

impl Entry {
    fn place(&self) -> PathBuf {
        canonical(Path::new(&self.listed))
    }

    /// [`Entry::place`], but a link that stands there now is not followed: the entry belongs to the
    /// place, also after the link was moved aside.
    fn own_place(&self) -> PathBuf {
        let listed = Path::new(&self.listed);
        match (listed.parent(), listed.file_name()) {
            (Some(parent), Some(name)) => canonical(parent).join(name),
            _ => self.place(),
        }
    }
}

/// Runs git in a clone: [`git`], or [`clone_git`] where a broken clone must not be taken for a
/// healthy one.
type RunGit = fn(&Path, &[&str]) -> Result<String, String>;

/// The clone and its linked worktrees.
fn entries(base: &Path) -> Result<Vec<Entry>, String> {
    entries_by(git, base)
}

fn entries_by(run_git: RunGit, base: &Path) -> Result<Vec<Entry>, String> {
    let text = run_git(base, &["worktree", "list", "--porcelain"])?;
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            out.push(Entry {
                listed: value.to_owned(),
                head: String::new(),
                detached: false,
                lock: None,
                main: out.is_empty(),
            });
            continue;
        }
        let Some(e) = out.last_mut() else { continue };
        match key {
            "HEAD" => e.head = value.to_owned(),
            "detached" => e.detached = true,
            "locked" => e.lock = Some(value.to_owned()),
            _ => {}
        }
    }
    Ok(out)
}

/// A git worktree at or below an intent's folder, or a base clone there.
#[derive(Debug, Clone)]
pub struct Nested {
    /// The clone that lists it.
    pub base: PathBuf,
    /// The path exactly as git lists it.
    pub listed: String,
    /// The same path in canonical form.
    pub(crate) place: PathBuf,
    pub(crate) head: String,
    /// The reason of a `git worktree lock` that is not the hub's own.
    pub(crate) lock: Option<String>,
    /// The clone itself, not a linked worktree.
    pub(crate) main: bool,
}

impl Nested {
    fn of(base: &Path, place: PathBuf, e: Entry) -> Nested {
        Nested {
            base: base.to_path_buf(),
            place,
            listed: e.listed,
            head: e.head,
            lock: e.lock.filter(|reason| reason != HUB_LOCK),
            main: e.main,
        }
    }
}

/// One worktree of an intent.
#[derive(Debug, Clone)]
pub struct Tree {
    /// The repo's name, which is also the folder's name.
    pub repo: String,
    pub base: PathBuf,
    /// `worktrees/<id>/<repo>`, also while the folder is moved aside.
    pub path: PathBuf,
    /// Where the files are now.
    pub folder: PathBuf,
    /// The path exactly as git lists it.
    pub listed: String,
    /// The worktree's git folder, from its `.git` file.
    pub git_dir: Option<PathBuf>,
    pub head: String,
    pub detached: bool,
    /// The reason of a `git worktree lock` that is not the hub's own.
    pub locked: Option<String>,
    /// The folder is there; a person may have deleted it by hand.
    pub exists: bool,
    /// Other git worktrees, or a base clone, inside this one.
    pub nested: Vec<Nested>,
}

impl Tree {
    /// How to look at its files before a deletion.
    pub(crate) fn look(&self) -> crate::changes::Look<'_> {
        crate::changes::Look {
            folder: &self.folder,
            git_dir: self.git_dir.as_deref().filter(|_| self.is_moved()),
            fresh: true,
        }
    }

    /// [`Tree::look`] that names the git folder also in place, so that it says the same before and
    /// after the folder is moved.
    pub(crate) fn look_by_git_dir(&self) -> crate::changes::Look<'_> {
        crate::changes::Look {
            git_dir: self.git_dir.as_deref(),
            ..self.look()
        }
    }

    /// Where a nested worktree is inside this one, with `/` separators.
    pub(crate) fn path_of_nested(&self, n: &Nested) -> String {
        let here = [canonical(&self.path), canonical(&self.folder)];
        let inside = here.iter().find_map(|top| n.place.strip_prefix(top).ok());
        let inside = inside.unwrap_or(&n.place).to_string_lossy();
        inside.replace('\\', "/")
    }

    fn is_moved(&self) -> bool {
        self.folder != self.path
    }
}

pub(crate) fn not_a_worktree(repo: &str, path: &Path) -> Refused {
    refuse(
        409,
        "not_a_worktree",
        format!(
            "`{repo}`: `{}` is not a git worktree of this repo, so its files cannot be checked. Save what you need, delete it yourself, then remove the intent again.",
            path.display()
        ),
    )
}

pub(crate) fn git_failed(repo: &str, error: &str) -> Refused {
    refuse(409, "git_failed", format!("`{repo}`: git failed: {error}"))
}

/// The existing base clones that may list a worktree of this intent, as `(repo, clone)`: those of
/// `repos.json`, and for a repo that left it the clone named in the worktree's `.git` file. A repo
/// that was never cloned has no worktrees, so it is left out.
fn bases(hub: &Path, places: &Places) -> Result<Vec<(String, PathBuf)>, Refused> {
    let repos = crate::repos::load_hub(hub).map_err(|m| refuse(409, "repos_invalid", m))?;
    let mut all: Vec<(String, PathBuf)> = repos
        .iter()
        .map(|r| (r.name.clone(), base(hub, r)))
        .collect();
    all.extend(named_clones(places));
    let mut seen = BTreeSet::new();
    all.retain(|(_, b)| b.is_dir() && seen.insert(canonical(b)));
    Ok(all)
}

/// The absolute git folder named in the `.git` file of `folder`. A relative one counts from the
/// worktree's normal place, wherever the folder is now.
fn git_dir_of(places: &Places, folder: &Path, repo: &str) -> Option<PathBuf> {
    let dir = git_file(folder)?;
    Some(resolve(&canonical(&places.live).join(repo), &dir))
}

/// The worktrees of an intent: what the existing base clones list under `worktrees/<id>`, and what
/// is in that folder (or in `checking`, while it is moved aside). Anything in the folder that no
/// base clone lists as a linked worktree is refused.
pub fn trees(hub: &Path, id: &str) -> Result<Vec<Tree>, Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    places.verify()?;
    let folder = if is_absent(&places.live) && !is_absent(&places.checking) {
        &places.checking
    } else {
        &places.live
    };
    let mut out = listed_trees(hub, &places, folder)?;
    if !is_absent(folder) {
        let names = std::fs::read_dir(folder)
            .and_then(|d| {
                d.map(|e| Ok(e?.file_name()))
                    .collect::<std::io::Result<Vec<_>>>()
            })
            .map_err(|e| {
                refuse(
                    409,
                    "git_failed",
                    format!("cannot read {}: {e}", folder.display()),
                )
            })?;
        for name in names {
            let name = name.to_string_lossy();
            let listed = out.iter().any(|t| t.repo == name);
            if !listed || !child_dir(folder, &name).unwrap_or(false) {
                return Err(not_a_worktree(&name, &folder.join(&*name)));
            }
        }
    }
    out.sort_by(|a, b| a.repo.cmp(&b.repo));
    Ok(out)
}

/// The worktrees git still lists for this intent, whatever is on disk.
pub(crate) fn listed(hub: &Path, id: &str) -> Result<Vec<Tree>, Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    listed_trees(hub, &places, &places.live)
}

/// The worktrees git lists directly under `worktrees/<id>`; their files are looked for in `folder`.
fn listed_trees(hub: &Path, places: &Places, folder: &Path) -> Result<Vec<Tree>, Refused> {
    let mut all = Vec::new();
    for (repo, base) in bases(hub, places)? {
        let found = entries(&base).map_err(|m| git_failed(&repo, &m))?;
        all.push((base, found));
    }
    Ok(trees_of(places, folder, all, Entry::place))
}

/// The trees of an intent among all that its clones list, with what is nested in each.
fn trees_of(
    places: &Places,
    folder: &Path,
    all: Vec<(PathBuf, Vec<Entry>)>,
    place_of: fn(&Entry) -> PathBuf,
) -> Vec<Tree> {
    let (live, checking) = (canonical(&places.live), canonical(&places.checking));
    let mut out: Vec<Tree> = Vec::new();
    let mut inside: Vec<Nested> = Vec::new();
    for (base, entries) in all {
        for e in entries {
            let place = place_of(&e);
            let name = place.file_name().map(|n| n.to_string_lossy().into_owned());
            match name.filter(|_| !e.main && place.parent() == Some(&live)) {
                Some(name) => out.push(Tree {
                    base: base.clone(),
                    listed: e.listed,
                    head: e.head,
                    detached: e.detached,
                    locked: e.lock.filter(|reason| reason != HUB_LOCK),
                    ..unlisted_tree(places, folder, &name)
                }),
                None => inside.push(Nested::of(&base, place, e)),
            }
        }
    }
    for t in &mut out {
        t.nested = nested_in(&inside, &live, &checking, &t.repo);
    }
    out
}

/// What git lists inside the folder of `repo`. It lists the normal place, also while the folder is
/// moved aside.
fn nested_in(inside: &[Nested], live: &Path, checking: &Path, repo: &str) -> Vec<Nested> {
    let (at, moved) = (live.join(repo), checking.join(repo));
    inside
        .iter()
        .filter(|n| n.place.starts_with(&at) || n.place.starts_with(&moved))
        .cloned()
        .collect()
}

/// The folder `name` of an intent, without what a clone says about it.
fn unlisted_tree(places: &Places, folder: &Path, name: &str) -> Tree {
    Tree {
        path: places.live.join(name),
        folder: folder.join(name),
        exists: !is_absent(&folder.join(name)),
        git_dir: git_dir_of(places, &folder.join(name), name),
        base: PathBuf::new(),
        listed: String::new(),
        head: String::new(),
        detached: false,
        locked: None,
        nested: Vec::new(),
        repo: name.to_owned(),
    }
}

// ---- What a task deletion needs: everything that is there, also what cannot be checked ----

/// Why the files in an intent's folder are not a worktree that git can check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StrayKind {
    NotAWorktree,
    /// The clone that its `.git` file or `repos.json` names cannot be read.
    CloneUnreadable,
    LinkOrFile,
}

/// Something in an intent's folder that git cannot check.
#[derive(Debug, Clone)]
pub(crate) struct Stray {
    /// As far as it is known: a clone may list the place all the same.
    pub tree: Tree,
    pub kind: StrayKind,
}

/// All that stands in an intent's folder and all that git lists there.
#[derive(Debug, Default)]
pub(crate) struct Survey {
    /// The worktrees of readable clones, also one whose folder is gone.
    pub trees: Vec<Tree>,
    pub strays: Vec<Stray>,
    /// git's entries at or below `worktrees/<id>`, nested ones first.
    pub entries: Vec<Nested>,
    /// The clones that git cannot read, as `(repo, clone)`.
    pub unreadable: Vec<(String, PathBuf)>,
}

impl Survey {
    /// The trees and the strays.
    pub fn all(&self) -> impl Iterator<Item = &Tree> {
        self.trees.iter().chain(self.strays.iter().map(|s| &s.tree))
    }
}

/// The repo folder of `worktrees/<id>` in which `place` is.
pub(crate) fn repo_of(places: &Places, place: &Path) -> Option<String> {
    let inside = place.strip_prefix(canonical(&places.live)).ok()?;
    let first = inside.components().next()?;
    Some(first.as_os_str().to_string_lossy().into_owned())
}

fn unreadable_name(path: &Path) -> Refused {
    refuse(
        409,
        "not_a_worktree",
        format!(
            "The name of `{}` is not valid UTF-8, so it cannot be shown correctly or deleted with the task. Save what you need, rename or delete it yourself, then delete the task again.",
            path.display()
        ),
    )
}

/// Like [`trees`], but returns what it cannot check instead of stopping, and reads every clone on
/// its own. Only a link in place of the intent's own folders is refused, and an entry whose name
/// cannot be shown: a person could not confirm its loss.
pub(crate) fn survey(hub: &Path, id: &str) -> Result<Survey, Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    places.verify()?;
    let folder = if is_absent(&places.live) && !is_absent(&places.checking) {
        &places.checking
    } else {
        &places.live
    };
    let names = if is_absent(folder) {
        Vec::new()
    } else {
        std::fs::read_dir(folder)
            .and_then(|d| {
                d.map(|e| Ok(e?.file_name()))
                    .collect::<std::io::Result<Vec<_>>>()
            })
            .map_err(|e| {
                refuse(
                    409,
                    "git_failed",
                    format!("cannot read {}: {e}", folder.display()),
                )
            })?
    };
    let names: Vec<String> = names
        .into_iter()
        .map(|name| {
            name.into_string()
                .map_err(|odd| unreadable_name(&folder.join(odd)))
        })
        .collect::<Result<_, _>>()?;

    let mut readable = Vec::new();
    let mut out = Survey::default();
    for (repo, clone) in clones(hub, &places) {
        match entries_by(clone_git, &clone) {
            Ok(found) => readable.push((clone, found)),
            Err(_) => out.unreadable.push((repo, clone)),
        }
    }
    let live = canonical(&places.live);
    for (base, found) in &readable {
        let below = found
            .iter()
            .map(|e| Nested::of(base, e.own_place(), e.clone()));
        out.entries
            .extend(below.filter(|n| !n.main && n.place.starts_with(&live)));
    }
    out.entries.sort_by(|a, b| {
        let depth = |n: &Nested| std::cmp::Reverse(n.place.components().count());
        (depth(a), &a.place).cmp(&(depth(b), &b.place))
    });

    let mut found = trees_of(&places, folder, readable, Entry::own_place);
    let mut others: BTreeSet<String> = names.into_iter().collect();
    // Also one of which only a nested worktree is left in git's list.
    others.extend(
        out.entries
            .iter()
            .filter_map(|n| repo_of(&places, &n.place)),
    );
    for name in others {
        if !found.iter().any(|t| t.repo == name) {
            let checking = canonical(&places.checking);
            found.push(Tree {
                nested: nested_in(&out.entries, &live, &checking, &name),
                ..unlisted_tree(&places, folder, &name)
            });
        }
    }
    found.sort_by(|a, b| a.repo.cmp(&b.repo));
    for tree in found {
        match stray_kind(&places, folder, &tree, &out.unreadable) {
            Some(kind) => out.strays.push(Stray { tree, kind }),
            None => out.trees.push(tree),
        }
    }
    Ok(out)
}

/// `None` for a worktree that its clone knows, and for one whose folder is gone.
fn stray_kind(
    places: &Places,
    folder: &Path,
    t: &Tree,
    unreadable: &[(String, PathBuf)],
) -> Option<StrayKind> {
    if !t.exists {
        return None;
    }
    if !child_dir(folder, &t.repo).unwrap_or(false) {
        return Some(StrayKind::LinkOrFile);
    }
    if !t.listed.is_empty() && names_own_entry(clone_git, t) {
        return None;
    }
    let named = clone_of(places, &t.folder, &t.repo).map(|c| canonical(&c));
    let broken = unreadable.iter().any(|(repo, clone)| match &named {
        Some(named) => canonical(clone) == *named,
        None => *repo == t.repo,
    });
    Some(if broken {
        StrayKind::CloneUnreadable
    } else {
        StrayKind::NotAWorktree
    })
}

/// The clone that the `.git` file of a worktree names.
fn clone_of(places: &Places, folder: &Path, repo: &str) -> Option<PathBuf> {
    let git_dir = git_dir_of(places, folder, repo)?;
    base_of_git_dir(&git_dir.to_string_lossy().replace('\\', "/"))
}

/// The clones that the `.git` files in the intent's folders name, wherever the folders are now.
fn named_clones(places: &Places) -> Vec<(String, PathBuf)> {
    let mut folders = vec![places.live.clone(), places.checking.clone()];
    folders.extend(places.deleting());
    let mut out = Vec::new();
    for folder in folders {
        for name in names_in(&folder) {
            if let Some(clone) = clone_of(places, &folder.join(&name), &name) {
                out.push((name, clone));
            }
        }
    }
    out
}

/// Every clone that may list a worktree of this intent. Unlike [`bases`] it has the clones that
/// are gone but that a worktree still names. A repo that was never cloned is left out.
fn clones(hub: &Path, places: &Places) -> Vec<(String, PathBuf)> {
    // An unreadable `repos.json` is refused by `base_inside` when there is something to delete.
    let repos = crate::repos::load_hub(hub).unwrap_or_default();
    let mut all: Vec<(String, PathBuf)> = repos
        .iter()
        .map(|r| (r.name.clone(), base(hub, r)))
        .filter(|(_, b)| b.is_dir())
        .collect();
    all.extend(named_clones(places));
    let mut seen = BTreeSet::new();
    all.retain(|(_, b)| seen.insert(canonical(b)));
    all
}

/// `p` with every link in it resolved, also one whose target is not there at the moment.
fn follow_links(p: &Path) -> PathBuf {
    let mut at = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    // As many as Linux follows.
    for _ in 0..40 {
        let mut done = PathBuf::new();
        let mut parts = at.components();
        let link = loop {
            let Some(c) = parts.next() else { break None };
            done.push(c);
            if let Ok(target) = std::fs::read_link(&done) {
                break Some(target);
            }
        };
        let Some(target) = link else { break };
        done.pop();
        at = resolve(&done.join(target).join(parts.as_path()), "");
    }
    canonical(&at)
}

/// Refuses when a base clone is at or below the intent's worktrees or its trash: deleting them
/// would delete the clone with its branches. It compares paths and never asks git, so it also sees
/// a clone that git cannot read.
pub(crate) fn base_inside(hub: &Path, id: &str) -> Result<(), Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    let deleting = places.deleting();
    let has_folder =
        !is_absent(&places.live) || !is_absent(&places.checking) || !deleting.is_empty();
    let repos = match crate::repos::load_hub(hub) {
        Ok(repos) => repos,
        Err(_) if !has_folder => return Ok(()),
        Err(m) => return Err(refuse(409, "repos_invalid", m)),
    };
    let (live, trash) = (canonical(&places.live), canonical(&places.trash));
    // Where the same path is while the folder is moved.
    let elsewhere: Vec<&PathBuf> = std::iter::once(&places.checking).chain(&deleting).collect();
    let mut all: Vec<(String, PathBuf)> = repos
        .iter()
        .map(|r| (r.name.clone(), base(hub, r)))
        .collect();
    all.extend(named_clones(&places));
    for (repo, clone) in all {
        let at = follow_links(&clone);
        let is_there = !is_absent(&at) && (at.starts_with(&live) || at.starts_with(&trash));
        let is_moved = at.strip_prefix(&live).is_ok_and(|inside| {
            elsewhere
                .iter()
                .any(|folder| !is_absent(&folder.join(inside)))
        });
        if is_there || is_moved {
            return Err(refuse(
                409,
                "base_clone_inside",
                format!(
                    "`{repo}`: its clone `{}` is inside the worktrees of `{id}`, so deleting them would also delete the clone and its branches. Move the clone somewhere else, change its path in Settings, then delete the task again.",
                    clone.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Whether the files in the folder are this worktree's own: its `.git` file names an entry of its
/// base clone, and that entry names this worktree. Else git may read a parent repo, such as the
/// hub, and its status would say nothing about these files.
pub fn is_own_tree(t: &Tree) -> bool {
    if !names_own_entry(git, t) {
        return false;
    }
    // A moved worktree is only read through its git folder, never from inside.
    if t.is_moved() {
        return true;
    }
    let printed = git(
        &t.folder,
        &["rev-parse", "--show-toplevel", "--git-common-dir"],
    );
    printed.is_ok_and(|text| match text.split_once('\n') {
        Some((top, dir)) => {
            canonical(Path::new(top)) == canonical(&t.folder)
                && common_dir(git, &t.base).as_ref() == Some(&printed_path(&t.folder, dir))
        }
        None => false,
    })
}

/// A path that git printed in `dir`, in canonical form.
fn printed_path(dir: &Path, printed: &str) -> PathBuf {
    canonical(&resolve(&canonical(dir), printed))
}

fn common_dir(run_git: RunGit, base: &Path) -> Option<PathBuf> {
    let printed = run_git(base, &["rev-parse", "--git-common-dir"]).ok()?;
    Some(printed_path(base, &printed))
}

/// The first half of [`is_own_tree`], without running git in the worktree's folder.
fn names_own_entry(run_git: RunGit, t: &Tree) -> bool {
    let (Some(common), Some(git_dir)) = (
        common_dir(run_git, &t.base),
        t.git_dir.as_deref().map(canonical),
    ) else {
        return false;
    };
    let entry = std::fs::read_to_string(git_dir.join("gitdir"))
        .map(|f| resolve(&git_dir, f.trim()))
        .unwrap_or_default();
    git_dir.parent() == Some(&common.join("worktrees"))
        && entry.parent().map(canonical) == Some(canonical(&t.path))
}

/// Releases the hub's own git locks on the intent's worktrees and on those nested in them, and no
/// other lock. An entry belongs to its place also when a link stands there now. A clone that git
/// cannot read is left out: another repo's broken clone must not stop a session start, and a
/// removal reads every clone again before it touches anything.
fn release_locks(hub: &Path, places: &Places) -> Result<(), Refused> {
    let live = canonical(&places.live);
    for (repo, base) in bases(hub, places)? {
        for e in entries_by(clone_git, &base).unwrap_or_default() {
            if e.lock.as_deref() == Some(HUB_LOCK) && e.own_place().starts_with(&live) {
                clone_git(&base, &["worktree", "unlock", &e.listed])
                    .map_err(|m| git_failed(&repo, &m))?;
            }
        }
    }
    Ok(())
}

/// Moves the whole folder of the intent to `checking`, with its worktrees locked in git. When it
/// cannot, the locks are released and nothing has moved.
pub fn move_aside(hub: &Path, id: &str, trees: &[Tree]) -> Result<(), Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    places.verify()?;
    let moved = lock_trees(trees).and_then(|()| {
        rename_new(&places.live, &places.checking).map_err(|e| {
            refuse(
                409,
                "move_failed",
                format!(
                    "`{}` could not be moved: {e}. A program may still have a file open there. Nothing was deleted.",
                    places.live.display()
                ),
            )
        })
    });
    if moved.is_err() {
        places.tidy();
        // The next try releases what is left.
        if let Err(e) = release_locks(hub, &places) {
            eprintln!("removal of {id}: {}", e.message);
        }
    }
    moved
}

/// Locks every existing worktree, and those nested in it, so that git keeps their entries while
/// the files are moved. One that a person had locked at the first check needs no other lock. A
/// lock that came after that check makes git refuse here.
fn lock_trees(trees: &[Tree]) -> Result<(), Refused> {
    for t in trees.iter().filter(|t| t.exists) {
        let own = (!t.listed.is_empty()).then_some((&t.base, &t.listed, &t.locked));
        let nested = t.nested.iter().filter(|n| !n.main);
        let nested = nested.map(|n| (&n.base, &n.listed, &n.lock));
        for (base, listed, person) in own.into_iter().chain(nested) {
            if person.is_none() {
                git(base, &["worktree", "lock", "--reason", HUB_LOCK, listed])
                    .map_err(|e| git_failed(&t.repo, &e))?;
            }
        }
    }
    Ok(())
}

fn not_taken(path: &Path) -> std::io::Result<()> {
    if is_absent(path) {
        return Ok(());
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        format!("there is already something at {}", path.display()),
    ))
}

/// Renames a folder to a path that does not exist, and never over something that does: a plain
/// rename replaces an empty folder.
pub(crate) fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    not_taken(to)?;
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(from, to)
}

fn put_back_failed(places: &Places, error: &str) -> Refused {
    refuse(
        409,
        "put_back_failed",
        format!(
            "The worktrees of `{}` are in `{}` and could not be moved back to `{}`: {error}. If there is something at the second path, save what you need and move it away. Then try again.",
            places.id,
            places.checking.display(),
            places.live.display()
        ),
    )
}

/// Refuses when [`put_back`] could not work, without trying it.
pub(crate) fn can_put_back(places: &Places) -> Result<(), Refused> {
    if is_absent(&places.checking) {
        return Ok(());
    }
    not_taken(&places.live).map_err(|e| put_back_failed(places, &e.to_string()))
}

/// Undoes [`move_aside`], also one that an earlier process did not finish: a `checking` folder goes
/// back to its place, and the hub's git locks are released.
pub fn put_back(hub: &Path, id: &str) -> Result<(), Refused> {
    let places = Places::of(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    if !is_absent(&places.checking) {
        places
            .verify()
            .map_err(|e| put_back_failed(&places, &e.message))?;
        rename_new(&places.checking, &places.live)
            .map_err(|e| put_back_failed(&places, &e.to_string()))?;
        places.tidy();
    }
    release_locks(hub, &places)
}

/// Drops git's entry of a worktree whose folder is gone, and only this entry, unlike
/// `git worktree prune`. Nothing to do when git does not list it. A worktree that a person locked
/// stays: git refuses it.
pub fn clear_missing(base: &Path, path: &Path) -> Result<(), String> {
    if !is_absent(path) {
        return Err(format!("{} exists again", path.display()));
    }
    let place = canonical(path);
    let find = || -> Result<Option<Entry>, String> {
        Ok(entries(base)?
            .into_iter()
            .find(|e| !e.main && e.place() == place))
    };
    let Some(e) = find()? else { return Ok(()) };
    if e.lock.as_deref() == Some(HUB_LOCK) {
        git(base, &["worktree", "unlock", &e.listed])?;
    }
    match git(base, &["worktree", "remove", &e.listed]) {
        // git may have dropped the entry itself at this moment.
        Err(m) if find()?.is_some() => Err(m),
        _ => Ok(()),
    }
}

/// [`clear_missing`] for an entry whose loss a person confirmed: it also takes a lock that a person
/// set. The files are in a `delete-<ms>` folder or were gone before; the caller makes sure of it.
pub(crate) fn drop_approved(entry: &Nested) -> Result<(), String> {
    let place = &entry.place;
    if !is_absent(place) {
        return Err(format!("{} exists again", place.display()));
    }
    let find = || -> Result<Option<Entry>, String> {
        let all = entries_by(clone_git, &entry.base)?;
        Ok(all.into_iter().find(|e| !e.main && e.own_place() == *place))
    };
    let Some(e) = find()? else { return Ok(()) };
    if e.lock.is_some() {
        clone_git(&entry.base, &["worktree", "unlock", &e.listed])?;
    }
    match clone_git(&entry.base, &["worktree", "remove", &e.listed]) {
        // git may have dropped the entry itself at this moment.
        Err(m) if find()?.is_some() => Err(m),
        _ => Ok(()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-wt-{name}-{}", util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// For the git commands that the product runs in a fixture: no maintenance in the background.
    /// `git fetch` starts it like the commands of [`sh`] do.
    pub(crate) fn no_maintenance() -> [(String, String); 3] {
        [
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "maintenance.auto"),
            ("GIT_CONFIG_VALUE_0", "false"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
    }

    /// `git <args>` in `dir` with a fixed identity; panics on failure. Without the maintenance that
    /// git starts in the background: it can still hold `objects/maintenance.lock` after the command
    /// has ended, and a test that compares files would see the lock come or go.
    pub(crate) fn sh(dir: &Path, args: &[&str]) -> String {
        let args: Vec<String> = args
            .iter()
            .map(|a| a.strip_prefix(r"\\?\").unwrap_or(a).to_string())
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(util::git_path(dir)).args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "maintenance.auto=false",
        ]);
        run(cmd.args(&args)).unwrap_or_else(|e| panic!("git {args:?} in {}: {e}", dir.display()))
    }

    /// A bare repo `<tmp>/remotes/<slug>.git` with one commit on `main` and `HEAD → main`,
    /// pushed from the work repo `<tmp>/work/<slug>`.
    pub(crate) fn remote(tmp: &Path, slug: &str) -> PathBuf {
        let work = tmp.join("work").join(slug);
        let bare = tmp.join("remotes").join(format!("{slug}.git"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&bare).unwrap();
        sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
        sh(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("README.md"), "one\n").unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-q", "-m", "one"]);
        sh(
            &work,
            &[
                "remote",
                "add",
                "origin",
                &util::git_path(&bare).to_string_lossy(),
            ],
        );
        sh(&work, &["push", "-q", "origin", "main"]);
        bare
    }

    /// Commits a change in the work repo of `slug` and pushes it; returns the new commit.
    pub(crate) fn push_commit(tmp: &Path, slug: &str) -> String {
        let work = tmp.join("work").join(slug);
        std::fs::write(
            work.join("README.md"),
            format!("{}\n", sh(&work, &["rev-parse", "HEAD"])),
        )
        .unwrap();
        sh(&work, &["commit", "-q", "-am", "next"]);
        sh(&work, &["push", "-q", "origin", "main"]);
        sh(&work, &["rev-parse", "HEAD"])
    }

    pub(crate) fn github_url(tmp: &Path) -> String {
        format!("{}/remotes/", util::file_url(tmp).trim_end_matches('/'))
    }

    pub(crate) fn repo(name: &str, path: Option<&Path>) -> HubRepo {
        HubRepo {
            name: name.into(),
            github: format!("acme/{name}"),
            path: path.map(|p| p.to_string_lossy().into_owned()),
            default_branch: None,
            description: String::new(),
            access: None,
        }
    }

    /// `(tmp, hub, a, b)`: repo `a` has `path` = a local clone of its remote, `b` has no path.
    fn setup(name: &str) -> (PathBuf, PathBuf, HubRepo, HubRepo) {
        let t = tmp(name);
        remote(&t, "acme/a");
        remote(&t, "acme/b");
        let a_clone = t.join("clones").join("a");
        std::fs::create_dir_all(t.join("clones")).unwrap();
        sh(
            &t,
            &[
                "clone",
                "-q",
                &format!("{}acme/a.git", github_url(&t)),
                &util::git_path(&a_clone).to_string_lossy(),
            ],
        );
        let hub = t.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc")).unwrap();
        (t.clone(), hub, repo("a", Some(&a_clone)), repo("b", None))
    }

    fn worktree_list(base: &Path) -> String {
        sh(base, &["worktree", "list", "--porcelain"])
    }

    /// AC16: `a` uses its `path` clone (fetched), `b` is cloned into the hub.
    #[test]
    fn prepare_uses_path_clone_and_hub_clone() {
        let (t, hub, a, b) = setup("paths");
        let head = push_commit(&t, "acme/a");
        let wts = prepare(
            &hub,
            "x",
            &[(b.clone(), 2), (a.clone(), 1)],
            &github_url(&t),
            &[],
        )
        .unwrap();
        let wa = hub.join(".dtech-aidlc/worktrees/x/a");
        let wb = hub.join(".dtech-aidlc/worktrees/x/b");
        assert_eq!(wts, vec![wa.clone(), wb.clone()]);
        assert_eq!(sh(&base(&hub, &a), &["rev-parse", "origin/main"]), head);
        assert_eq!(sh(&wa, &["rev-parse", "--abbrev-ref", "HEAD"]), "aidlc/x");
        assert_eq!(sh(&wa, &["rev-parse", "HEAD"]), head);
        assert!(hub.join(".dtech-aidlc/repos/b/.git").is_dir());
        assert_eq!(sh(&wb, &["rev-parse", "--abbrev-ref", "HEAD"]), "aidlc/x");
    }

    /// AC16: a second intent reuses the hub clone: same inode and mtime, exactly one fetch.
    #[cfg(unix)]
    #[test]
    fn second_intent_reuses_clone() {
        use std::os::unix::fs::MetadataExt;
        let (t, hub, _, b) = setup("reuse");
        let url = github_url(&t);
        prepare(&hub, "x", &[(b.clone(), 1)], &url, &[]).unwrap();
        let clone = hub.join(".dtech-aidlc/repos/b");
        // Count fetches: file:// fetches run the configured upload-pack.
        let count = t.join("fetches");
        let wrapper = t.join("upload-pack.sh");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\necho x >> '{}'\nexec git upload-pack \"$@\"\n",
                count.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(
            &wrapper,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        sh(
            &clone,
            &[
                "config",
                "remote.origin.uploadpack",
                wrapper.to_str().unwrap(),
            ],
        );
        let before = std::fs::metadata(&clone).unwrap();
        prepare(&hub, "y", &[(b.clone(), 1)], &url, &[]).unwrap();
        let after = std::fs::metadata(&clone).unwrap();
        assert_eq!(
            (before.ino(), before.mtime(), before.mtime_nsec()),
            (after.ino(), after.mtime(), after.mtime_nsec())
        );
        assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
        assert_eq!(
            sh(
                &hub.join(".dtech-aidlc/worktrees/y/b"),
                &["rev-parse", "--abbrev-ref", "HEAD"]
            ),
            "aidlc/y"
        );
    }

    /// AC16: preparing the same intent twice changes nothing.
    #[test]
    fn prepare_twice_is_noop() {
        let (t, hub, a, b) = setup("twice");
        let url = github_url(&t);
        let set = [(a.clone(), 1), (b.clone(), 2)];
        let first = prepare(&hub, "x", &set, &url, &[]).unwrap();
        let lists = (
            worktree_list(&base(&hub, &a)),
            worktree_list(&base(&hub, &b)),
        );
        assert_eq!(prepare(&hub, "x", &set, &url, &[]).unwrap(), first);
        assert_eq!(
            (
                worktree_list(&base(&hub, &a)),
                worktree_list(&base(&hub, &b))
            ),
            lists
        );
    }

    /// AC17: a repo dropped from the set loses its worktree; its branch stays.
    #[test]
    fn reconcile_drops_worktree_keeps_branch() {
        let (t, hub, a, b) = setup("reconcile");
        let url = github_url(&t);
        prepare(&hub, "x", &[(a.clone(), 1), (b.clone(), 2)], &url, &[]).unwrap();
        prepare(&hub, "x", &[(a.clone(), 1)], &url, &[]).unwrap();
        let wb = hub.join(".dtech-aidlc/worktrees/x/b");
        assert!(!wb.exists());
        let bb = base(&hub, &b);
        assert!(!worktree_list(&bb).contains("worktrees/x/b"));
        sh(&bb, &["rev-parse", "--verify", "refs/heads/aidlc/x"]);
        assert!(hub.join(".dtech-aidlc/worktrees/x/a").is_dir());
    }

    /// The trees of intent `x` with repos `a` (own clone) and `b` (hub clone) prepared.
    fn prepared(name: &str) -> (PathBuf, PathBuf, [(HubRepo, u32); 2]) {
        let (t, hub, a, b) = setup(name);
        let rows = [&a, &b]
            .map(|r| serde_json::json!({"name": r.name, "github": r.github, "path": r.path}));
        std::fs::write(
            crate::repos::path(&hub),
            serde_json::json!({ "repos": rows }).to_string(),
        )
        .unwrap();
        let set = [(a, 1), (b, 2)];
        prepare(&hub, "x", &set, &github_url(&t), &no_maintenance()).unwrap();
        (t, hub, set)
    }

    #[test]
    fn prepare_after_a_hand_deleted_folder_makes_the_worktree_again() {
        let (t, hub, set) = prepared("handmade");
        let wt = hub.join(".dtech-aidlc/worktrees/x/a");
        std::fs::remove_dir_all(&wt).unwrap();
        prepare(&hub, "x", &set, &github_url(&t), &[]).unwrap();
        assert_eq!(sh(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "aidlc/x");
        assert_eq!(sh(&wt, &["status", "--porcelain"]), "");
        // The hub's own lock is no obstacle; a person's is.
        let base = base(&hub, &set[0].0);
        let listed = util::git_path(&wt).to_string_lossy().into_owned();
        sh(&base, &["worktree", "lock", "--reason", HUB_LOCK, &listed]);
        std::fs::remove_dir_all(&wt).unwrap();
        prepare(&hub, "x", &set, &github_url(&t), &[]).unwrap();
        sh(&base, &["worktree", "lock", "--reason", "mine", &listed]);
        std::fs::remove_dir_all(&wt).unwrap();
        prepare(&hub, "x", &set, &github_url(&t), &[]).unwrap_err();
        assert!(worktree_list(&base).contains("locked mine"));
    }

    #[test]
    fn lock_is_free_after_drop() {
        let hub = tmp("lock");
        let held = lock(&hub, "x").unwrap();
        assert_eq!(lock(&hub, "x").err(), Some(LockError::Busy));
        // Another intent has its own lock.
        lock(&hub, "y").ok().unwrap();
        // A copy of the handle, as a starting child process may hold one, does not keep it.
        let copy = held.0.try_clone().unwrap();
        drop(held);
        lock(&hub, "x").ok().unwrap();
        drop(copy);
        let trash = hub.join(".dtech-aidlc/worktrees/.trash");
        assert_eq!(
            std::fs::read_to_string(trash.join(".gitignore")).unwrap(),
            "*\n"
        );
        assert_eq!(std::fs::read(trash.join("x.lock")).unwrap(), b"");
        assert!(matches!(lock(&hub, "../x"), Err(LockError::Io(_))));
    }

    #[test]
    fn put_back_never_overwrites() {
        let (_, hub, _) = prepared("putback");
        let live = hub.join(".dtech-aidlc/worktrees/x");
        let checking = hub.join(".dtech-aidlc/worktrees/.trash/x/checking");
        let found = trees(&hub, "x").unwrap();
        move_aside(&hub, "x", &found).unwrap();
        assert!(!live.exists() && checking.join("a/README.md").is_file());
        // Even an empty folder is not replaced.
        std::fs::create_dir(&live).unwrap();
        let e = put_back(&hub, "x").unwrap_err();
        assert_eq!((e.status, e.code), (409, "put_back_failed"));
        for p in [&live, &checking] {
            assert!(
                e.message.contains(&p.display().to_string()),
                "{}",
                e.message
            );
        }
        assert!(checking.join("a/README.md").is_file());
        assert_eq!(std::fs::read_dir(&live).unwrap().count(), 0);
        std::fs::remove_dir(&live).unwrap();
        put_back(&hub, "x").unwrap();
        assert!(live.join("a/README.md").is_file() && !checking.parent().unwrap().exists());
        for t in trees(&hub, "x").unwrap() {
            assert!(!worktree_list(&t.base).contains("locked"), "{t:?}");
        }
    }

    #[test]
    fn trees_finds_registered_and_on_disk_entries() {
        let (_, hub, set) = prepared("trees");
        let live = hub.join(".dtech-aidlc/worktrees/x");
        let names = |v: &[Tree]| -> Vec<(String, bool)> {
            v.iter().map(|t| (t.repo.clone(), t.exists)).collect()
        };
        let all = trees(&hub, "x").unwrap();
        assert_eq!(names(&all), [("a".into(), true), ("b".into(), true)]);
        for t in &all {
            assert!(is_own_tree(t), "{t:?}");
            assert!(!t.detached && t.locked.is_none() && t.nested.is_empty());
            assert_eq!(t.head, sh(&t.path, &["rev-parse", "HEAD"]));
        }
        // `b` left repos.json: its clone comes from the worktree's `.git` file.
        let a = &set[0].0;
        let rows = serde_json::json!({"repos": [{"name": "a", "github": a.github, "path": a.path},
            {"name": "never", "github": "acme/never"}]});
        std::fs::write(crate::repos::path(&hub), rows.to_string()).unwrap();
        assert_eq!(names(&trees(&hub, "x").unwrap()), names(&all));
        // A folder deleted by hand is still in git's list.
        std::fs::remove_dir_all(live.join("a")).unwrap();
        let found = trees(&hub, "x").unwrap();
        assert_eq!(names(&found), [("a".into(), false), ("b".into(), true)]);
        // Anything else in the folder is refused.
        std::fs::write(live.join("notes.txt"), "mine").unwrap();
        assert_eq!(trees(&hub, "x").unwrap_err().code, "not_a_worktree");
        assert!(trees(&hub, "y").unwrap().is_empty());
    }

    /// git can write relative paths into the `.git` file (`git worktree add --relative-paths`).
    #[test]
    fn moved_worktree_with_a_relative_git_file_is_still_its_own() {
        let (_, hub, _) = prepared("relative");
        let wt = hub.join(".dtech-aidlc/worktrees/x/b");
        std::fs::write(
            wt.join(".git"),
            "gitdir: ../../../repos/b/.git/worktrees/b\n",
        )
        .unwrap();
        let found = trees(&hub, "x").unwrap();
        assert!(found.iter().all(is_own_tree), "{found:?}");
        move_aside(&hub, "x", &found).unwrap();
        std::fs::write(
            hub.join(".dtech-aidlc/worktrees/.trash/x/checking/b/new.txt"),
            "new",
        )
        .unwrap();
        let moved = trees(&hub, "x").unwrap();
        assert!(moved.iter().all(is_own_tree), "{moved:?}");
        let changed: Vec<_> = moved
            .iter()
            .map(|t| crate::changes::changed_files(&t.look()).unwrap())
            .collect();
        assert_eq!(changed, [vec![], vec!["new.txt".to_owned()]]);
    }

    /// A remote without a HEAD symref and no `default_branch` cannot be prepared.
    #[test]
    fn unknown_default_branch_errors() {
        let t = tmp("nohead");
        let bare = remote(&t, "acme/c");
        sh(&bare, &["symbolic-ref", "HEAD", "refs/heads/nope"]);
        let hub = t.join("hub");
        std::fs::create_dir_all(hub.join(".dtech-aidlc")).unwrap();
        let e = prepare(&hub, "x", &[(repo("c", None), 1)], &github_url(&t), &[]).unwrap_err();
        assert!(
            e.contains("c: default branch unknown; run Check access"),
            "{e}"
        );
    }

    // ---- Survey ----

    fn wt(hub: &Path, name: &str) -> PathBuf {
        hub.join(".dtech-aidlc/worktrees/x").join(name)
    }

    fn text(p: &Path) -> String {
        util::git_path(p).to_string_lossy().into_owned()
    }

    /// Breaks the clone `base` in one of the ways git cannot read it.
    pub(crate) const BREAKS: [&str; 3] = ["HEAD", "objects", ""];

    pub(crate) fn break_clone(base: &Path, what: &str) {
        let at = match what {
            "" => base.to_path_buf(),
            what => base.join(".git").join(what),
        };
        std::fs::rename(&at, base.with_extension("broken")).unwrap();
    }

    fn names(trees: &[Tree]) -> Vec<&str> {
        trees.iter().map(|t| t.repo.as_str()).collect()
    }

    /// AC38: `b` cannot be read, `a` is found all the same. In a hub that is a git repo, git would
    /// answer for `b` with the hub's own list.
    #[test]
    fn survey_with_a_broken_clone_still_finds_the_others() {
        for hub_is_a_repo in [false, true] {
            for what in BREAKS {
                let (_, hub, set) = prepared("survey-broken");
                if hub_is_a_repo {
                    sh(&hub, &["init", "-q"]);
                    sh(&hub, &["commit", "-q", "--allow-empty", "-m", "hub"]);
                }
                let b = base(&hub, &set[1].0);
                break_clone(&b, what);
                let found = survey(&hub, "x").unwrap();
                assert_eq!(names(&found.trees), ["a"], "{what} {hub_is_a_repo}");
                assert_eq!(found.strays.len(), 1);
                assert_eq!(found.strays[0].tree.repo, "b");
                assert_eq!(found.strays[0].kind, StrayKind::CloneUnreadable);
                // The path can come from the worktree's `.git` file, which Windows spells otherwise.
                let [(repo, clone)] = &found.unreadable[..] else {
                    panic!("{:?}", found.unreadable);
                };
                assert_eq!((repo.as_str(), canonical(clone)), ("b", canonical(&b)));
                assert_eq!(found.entries.len(), 1);
            }
        }
    }

    #[test]
    fn survey_names_what_is_not_a_worktree() {
        let (_, hub, _) = prepared("survey-strays");
        std::fs::remove_file(wt(&hub, "a").join(".git")).unwrap();
        std::fs::create_dir(wt(&hub, "plain")).unwrap();
        std::fs::write(wt(&hub, "file"), "x").unwrap();
        let found = survey(&hub, "x").unwrap();
        assert_eq!(names(&found.trees), ["b"]);
        let strays: Vec<(&str, StrayKind)> = found
            .strays
            .iter()
            .map(|s| (s.tree.repo.as_str(), s.kind))
            .collect();
        assert_eq!(
            strays,
            [
                ("a", StrayKind::NotAWorktree),
                ("file", StrayKind::LinkOrFile),
                ("plain", StrayKind::NotAWorktree)
            ]
        );
        // git still lists `a`, and its commit is known.
        assert!(!found.strays[0].tree.head.is_empty());
        assert_eq!(found.entries.len(), 2);
        assert!(survey(&hub, "y").unwrap().entries.is_empty());
        #[cfg(unix)]
        {
            let live = hub.join(".dtech-aidlc/worktrees/x");
            std::fs::rename(&live, hub.join("aside")).unwrap();
            std::os::unix::fs::symlink(hub.join("aside"), &live).unwrap();
            assert_eq!(survey(&hub, "x").unwrap_err().code, "not_a_worktree");
        }
    }

    #[test]
    fn survey_lists_nested_entries_first() {
        let (_, hub, set) = prepared("survey-nested");
        let inner = wt(&hub, "a").join("deep/inner");
        let b = base(&hub, &set[1].0);
        sh(&b, &["worktree", "add", "-q", "--detach", &text(&inner)]);
        let found = survey(&hub, "x").unwrap();
        let places: Vec<&PathBuf> = found.entries.iter().map(|n| &n.place).collect();
        assert_eq!(places, [&inner, &wt(&hub, "a"), &wt(&hub, "b")]);
        assert_eq!(found.trees[0].nested.len(), 1);
        assert!(found.trees[1].nested.is_empty());
        // Both folders and the entry of `a` are gone: only the nested entry is left.
        std::fs::remove_dir_all(wt(&hub, "a")).unwrap();
        clear_missing(&base(&hub, &set[0].0), &wt(&hub, "a")).unwrap();
        let found = survey(&hub, "x").unwrap();
        assert_eq!(names(&found.trees), ["a", "b"]);
        assert!(!found.trees[0].exists && found.trees[0].nested.len() == 1);
    }

    /// AC13: the five placements of a clone inside the intent's worktrees.
    #[test]
    fn base_inside_the_worktrees_is_refused() {
        let place = |hub: &Path, name: &str, path: &Path| {
            let file = crate::repos::path(hub);
            let mut v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            v["repos"].as_array_mut().unwrap().push(
                serde_json::json!({"name": name, "github": format!("acme/{name}"), "path": text(path)}),
            );
            std::fs::write(&file, v.to_string()).unwrap();
        };
        let clone_to = |hub: &Path, set: &[(HubRepo, u32); 2], to: &Path| {
            sh(
                hub,
                &["clone", "-q", &text(&base(hub, &set[0].0)), &text(to)],
            );
        };
        let refused = |hub: &Path| {
            let e = base_inside(hub, "x").unwrap_err();
            assert_eq!((e.status, e.code), (409, "base_clone_inside"));
            assert!(e.message.contains("`c`"), "{}", e.message);
        };
        // (a) deep inside a worktree
        let (_, hub, set) = prepared("inside-a");
        assert!(base_inside(&hub, "x").is_ok());
        let deep = wt(&hub, "a").join("vendor/c");
        place(&hub, "c", &deep);
        assert!(base_inside(&hub, "x").is_ok(), "nothing is there");
        clone_to(&hub, &set, &deep);
        refused(&hub);
        assert!(base_inside(&hub, "y").is_ok(), "another intent");
        // (b) at `worktrees/<id>/<repo>`
        let (_, hub, set) = prepared("inside-b");
        let at = wt(&hub, "c");
        place(&hub, "c", &at);
        clone_to(&hub, &set, &at);
        refused(&hub);
        // (c) and git cannot read it
        std::fs::remove_file(at.join(".git/HEAD")).unwrap();
        refused(&hub);
        // (d) and a crash left it in the trash
        let trash = hub.join(".dtech-aidlc/worktrees/.trash/x");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::rename(wt(&hub, "c").parent().unwrap(), trash.join("checking")).unwrap();
        refused(&hub);
        std::fs::rename(trash.join("checking"), trash.join("delete-17")).unwrap();
        refused(&hub);
        // (e) spelled through a link, in place and moved
        #[cfg(unix)]
        {
            let (t, hub, set) = prepared("inside-e");
            std::os::unix::fs::symlink(wt(&hub, "c"), t.join("link")).unwrap();
            place(&hub, "c", &t.join("link"));
            clone_to(&hub, &set, &wt(&hub, "c"));
            refused(&hub);
            let trash = hub.join(".dtech-aidlc/worktrees/.trash/x");
            std::fs::create_dir_all(&trash).unwrap();
            std::fs::rename(wt(&hub, "c").parent().unwrap(), trash.join("checking")).unwrap();
            refused(&hub);
        }
    }

    #[test]
    fn base_inside_with_an_unreadable_repo_list_is_refused_when_a_folder_exists() {
        let (_, hub, _) = prepared("inside-repos");
        std::fs::write(crate::repos::path(&hub), "{").unwrap();
        assert_eq!(base_inside(&hub, "x").unwrap_err().code, "repos_invalid");
        assert!(base_inside(&hub, "y").is_ok());
    }

    // ---- Locks ----

    fn lock_reasons(base: &Path) -> Vec<String> {
        worktree_list(base)
            .lines()
            .filter(|l| l.starts_with("locked"))
            .map(str::to_owned)
            .collect()
    }

    /// `prepared`, with a worktree of `b` inside the one of `a`; `(hub, clone of a, clone of b,
    /// the nested folder)`.
    fn with_nested(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let (_, hub, set) = prepared(name);
        let (a, b) = (base(&hub, &set[0].0), base(&hub, &set[1].0));
        let inner = wt(&hub, "a").join("inner");
        sh(&b, &["worktree", "add", "-q", "-b", "inner", &text(&inner)]);
        (hub, a, b, inner)
    }

    fn all_trees(hub: &Path) -> Vec<Tree> {
        survey(hub, "x").unwrap().all().cloned().collect()
    }

    /// AC39
    #[test]
    fn put_back_keeps_the_locks_of_a_person() {
        let (hub, a, b, inner) = with_nested("person-lock");
        let mine = ["worktree", "lock", "--reason", "mine"];
        sh(&a, &[&mine[..], &[&text(&wt(&hub, "a"))]].concat());
        sh(&b, &[&mine[..], &[&text(&inner)]].concat());
        move_aside(&hub, "x", &all_trees(&hub)).unwrap();
        // While the folder is moved, git keeps every entry.
        for clone in [&a, &b] {
            sh(clone, &["worktree", "prune", "--expire=now"]);
        }
        assert_eq!(lock_reasons(&a), ["locked mine"]);
        let mut in_b = lock_reasons(&b);
        in_b.sort();
        assert_eq!(in_b, [format!("locked {HUB_LOCK}"), "locked mine".into()]);
        put_back(&hub, "x").unwrap();
        assert_eq!(lock_reasons(&a), ["locked mine"]);
        assert_eq!(lock_reasons(&b), ["locked mine"]);
        assert!(inner.join("README.md").is_file());
    }

    #[test]
    fn put_back_releases_the_hub_lock_of_a_nested_worktree() {
        let (hub, a, b, inner) = with_nested("hub-lock");
        move_aside(&hub, "x", &all_trees(&hub)).unwrap();
        assert_eq!((lock_reasons(&a).len(), lock_reasons(&b).len()), (1, 2));
        sh(&b, &["worktree", "prune", "--expire=now"]);
        assert!(worktree_list(&b).contains("/a/inner"));
        put_back(&hub, "x").unwrap();
        assert_eq!((lock_reasons(&a).len(), lock_reasons(&b).len()), (0, 0));
        assert!(inner.join("README.md").is_file());
    }

    /// AC39: also when the move fails.
    #[cfg(unix)]
    #[test]
    fn failed_move_keeps_the_locks_of_a_person() {
        let (hub, a, b, _) = with_nested("lock-nomove");
        let at = text(&wt(&hub, "a"));
        sh(&a, &["worktree", "lock", "--reason", "mine", &at]);
        let found = all_trees(&hub);
        // Something already stands at the target.
        let checking = hub.join(".dtech-aidlc/worktrees/.trash/x/checking");
        std::fs::create_dir_all(&checking).unwrap();
        assert_eq!(
            move_aside(&hub, "x", &found).unwrap_err().code,
            "move_failed"
        );
        assert_eq!(lock_reasons(&a), ["locked mine"]);
        assert!(lock_reasons(&b).is_empty());
    }

    /// A lock that a person sets after the first check refuses the move.
    #[test]
    fn lock_set_after_the_check_refuses_the_move() {
        let (hub, a, b, _) = with_nested("late-lock");
        let found = all_trees(&hub);
        let at = text(&wt(&hub, "a"));
        sh(&a, &["worktree", "lock", "--reason", "mine", &at]);
        assert_eq!(
            move_aside(&hub, "x", &found).unwrap_err().code,
            "git_failed"
        );
        assert!(wt(&hub, "a").is_dir());
        assert_eq!(lock_reasons(&a), ["locked mine"]);
        assert!(lock_reasons(&b).is_empty());
    }

    /// A clone that cannot be read keeps nobody from releasing the locks of the others.
    #[test]
    fn put_back_with_a_broken_clone_releases_the_other_locks() {
        let (hub, a, b, _) = with_nested("lock-broken");
        sh(&hub, &["init", "-q"]);
        sh(&hub, &["commit", "-q", "--allow-empty", "-m", "hub"]);
        move_aside(&hub, "x", &all_trees(&hub)).unwrap();
        break_clone(&b, "HEAD");
        put_back(&hub, "x").unwrap();
        assert!(lock_reasons(&a).is_empty() && wt(&hub, "a").is_dir());
    }

    /// AC11, AC39
    #[test]
    fn drop_approved_takes_a_lock_and_keeps_the_branch() {
        let (hub, a, b, inner) = with_nested("drop");
        let at = text(&inner);
        sh(&b, &["worktree", "lock", "--reason", "mine", &at]);
        let entries = survey(&hub, "x").unwrap().entries;
        assert!(drop_approved(&entries[0])
            .unwrap_err()
            .contains("exists again"));
        assert!(worktree_list(&b).contains("locked mine"));
        std::fs::remove_dir_all(wt(&hub, "a")).unwrap();
        clear_missing(&b, &inner).unwrap_err();
        for e in &entries[..2] {
            drop_approved(e).unwrap();
            // Again, as a retry does.
            drop_approved(e).unwrap();
        }
        assert!(!worktree_list(&b).contains("inner\n") && !worktree_list(&a).contains("x/a"));
        sh(&b, &["rev-parse", "--verify", "refs/heads/inner"]);
        sh(&a, &["rev-parse", "--verify", "refs/heads/aidlc/x"]);
    }
}

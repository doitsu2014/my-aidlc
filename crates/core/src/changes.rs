//! An intent's work on its branches `aidlc/<id>`: the commits a report makes, what is not
//! committed or not pushed yet, the push before Deploy, and the commit tree with its patches.
//! Reads run in the base clone, which shares its branches with the worktree, so they still work
//! after the worktree is gone. Everything read from git is untrusted text.

use crate::{github, losses, repos, stages, util, worktree};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const INTENT_TRAILER: &str = "Dtech-Aidlc-Intent";
pub const STAGE_TRAILER: &str = "Dtech-Aidlc-Stage";

/// How long one push (with the repo's own `pre-push` hook) may take.
const PUSH_LIMIT: Duration = if cfg!(test) {
    Duration::from_secs(5)
} else {
    Duration::from_secs(180)
};
/// The most commits listed per repo.
const COMMITS_MAX: usize = 200;
/// The most patch bytes one commit returns.
const PATCH_MAX: usize = 256 * 1024;
/// The most files named per repo in a refusal.
const FILES_MAX: usize = 10;
/// The most characters of git's own message a stored reason carries.
const MESSAGE_MAX: usize = 1500;

fn command(dir: &Path, args: &[&str], env: &[(String, String)]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(util::git_path(dir))
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        // Messages are matched and paths parsed; never wait for a person.
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    c
}

/// All of `stderr` as a message: trimmed and at most [`MESSAGE_MAX`] characters. Tokens are masked
/// before the cut, which could otherwise leave a part of one that no later mask finds.
fn message(stderr: &[u8], env: &[(String, String)]) -> String {
    let mut secrets = github::secrets(env);
    secrets.extend(
        ["GH_TOKEN", "GITHUB_TOKEN"]
            .iter()
            .filter_map(|k| std::env::var(k).ok()),
    );
    let text = util::mask_secrets(&String::from_utf8_lossy(stderr), &secrets);
    let text = text.trim();
    if text.is_empty() {
        return "git failed".into();
    }
    text.chars().take(MESSAGE_MAX).collect()
}

fn git_bytes(dir: &Path, args: &[&str], env: &[(String, String)]) -> Result<Vec<u8>, String> {
    let out = command(dir, args, env)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(message(&out.stderr, env))
    }
}

pub(crate) fn git(dir: &Path, args: &[&str], env: &[(String, String)]) -> Result<String, String> {
    git_bytes(dir, args, env).map(|b| String::from_utf8_lossy(&b).trim_end().to_owned())
}

/// `git` for a read: takes no lock, so it never disturbs a running session.
fn read(dir: &Path, args: &[&str]) -> Result<String, String> {
    git(dir, args, &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])
}

/// NUL-separated output as text, without the empty last part.
pub(crate) fn nul_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split('\0').filter(|p| !p.is_empty())
}

pub fn branch_of(id: &str) -> String {
    format!("aidlc/{id}")
}

pub fn worktree_of(hub: &Path, id: &str, repo: &str) -> PathBuf {
    hub.join(".dtech-aidlc")
        .join("worktrees")
        .join(id)
        .join(repo)
}

fn frozen_rows(st: &Value) -> impl Iterator<Item = &Value> {
    st["repos"].as_array().into_iter().flatten()
}

fn name_of(row: &Value) -> &str {
    row["name"].as_str().unwrap_or_default()
}

fn id_of(st: &Value) -> &str {
    st["id"].as_str().unwrap_or_default()
}

/// The frozen repos whose worktree exists, as `(name, worktree)`.
fn worktrees(hub: &Path, st: &Value) -> Vec<(String, PathBuf)> {
    frozen_rows(st)
        .map(|r| {
            (
                name_of(r).to_owned(),
                worktree_of(hub, id_of(st), name_of(r)),
            )
        })
        .filter(|(_, wt)| wt.is_dir())
        .collect()
}

/// How to look at the files of a worktree.
pub(crate) struct Look<'a> {
    /// Where the files are now.
    pub folder: &'a Path,
    /// The worktree's git folder. Set for a worktree that was moved: its `.git` file may hold a
    /// relative path, which no longer works there.
    pub git_dir: Option<&'a Path>,
    /// Look at every file and trust none of git's caches, for a check before a deletion.
    pub fresh: bool,
}

impl<'a> Look<'a> {
    fn at(folder: &'a Path) -> Look<'a> {
        Look {
            folder,
            git_dir: None,
            fresh: false,
        }
    }

    /// `git <args>` for this worktree; it never takes a lock.
    pub(crate) fn read(&self, args: &[&str]) -> Result<String, String> {
        let all = self.args(args);
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        read(self.folder, &all)
    }

    /// The arguments of `git` with those that say how to look first.
    fn args(&self, args: &[&str]) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        if let Some(dir) = self.git_dir {
            let text = |p: &Path| util::git_path(p).to_string_lossy().into_owned();
            all.extend(["--git-dir".into(), text(dir)]);
            all.extend(["--work-tree".into(), text(self.folder)]);
        }
        if self.fresh {
            all.extend(FRESH.map(str::to_owned));
        }
        all.extend(args.iter().map(|a| (*a).to_owned()));
        all
    }

    /// [`Look::read`] with [`STRICT`], the index file `index` instead of the worktree's own, and
    /// `stdin`. The output is bytes: a path need not be UTF-8.
    fn read_strict(
        &self,
        args: &[&str],
        index: Option<&Path>,
        stdin: &[u8],
    ) -> Result<Vec<u8>, String> {
        let args: Vec<&str> = STRICT.iter().chain(args).copied().collect();
        let args = self.args(&args);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = command(
            self.folder,
            &args,
            &[("GIT_OPTIONAL_LOCKS".into(), "0".into())],
        );
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", util::git_path(index));
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run git: {e}"))?;
        // A git that stops early closes the pipe; its exit code tells why. The commands that get
        // input print nothing, so this cannot wait for a full output pipe.
        let _ = child.stdin.take().map(|mut pipe| pipe.write_all(stdin));
        let out = child
            .wait_with_output()
            .map_err(|e| format!("cannot run git: {e}"))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(message(&out.stderr, &[]))
        }
    }
}

/// Look at every file and trust none of git's caches.
const FRESH: [&str; 5] = [
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
];
/// Compare all that a file's index entry records, whatever the repo's config says: with
/// `core.checkStat=minimal` or without the change time, git misses an edit of the same size whose
/// modification time was set back.
const STRICT: [&str; 6] = [
    "-c",
    "core.checkStat=default",
    "-c",
    "core.trustctime=true",
    "-c",
    "core.splitIndex=false",
];

/// The changed and untracked files of a worktree.
pub(crate) fn changed_files(look: &Look) -> Result<Vec<String>, String> {
    let out = look.read(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ])?;
    // `XY path`
    Ok(nul_parts(&out)
        .filter_map(|l| l.get(3..).map(str::to_owned))
        .collect())
}

/// The changed and untracked files of a worktree for a task deletion, and what is staged.
#[derive(Debug, Default)]
pub(crate) struct TaskChanges {
    /// Sorted, as bytes: a path need not be UTF-8.
    pub files: Vec<Vec<u8>>,
    /// The staged changes as git prints them, with the ids of their contents.
    pub staged: Vec<u8>,
}

/// Like [`changed_files`], but it gives the same answer wherever the worktree stands: git never
/// goes into a repo inside it, whose links back may be broken there. `inner` are those repos;
/// files at or below one are left out, because the repo itself is named instead.
pub(crate) fn task_changes(look: &Look, inner: &[Vec<u8>]) -> Result<TaskChanges, String> {
    let out = look.read_strict(
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
        None,
        &[],
    )?;
    // `XY path`; the path of a folder ends with `/`.
    let mut files: Vec<Vec<u8>> = nul_bytes(&out)
        .filter_map(|l| Some((l.get(..2)?, l.get(3..)?)))
        .filter(|(status, path)| {
            let path = path.strip_suffix(b"/").unwrap_or(path);
            *status != b"??" || !inner.iter().any(|r| losses::is_at_or_below(path, r))
        })
        .map(|(_, path)| path.to_vec())
        .collect();
    let has_commit = look
        .read_strict(&["rev-parse", "-q", "--verify", "HEAD^{commit}"], None, &[])
        .is_ok();
    let head = if has_commit {
        "HEAD".to_owned()
    } else {
        // The empty tree.
        let id = look.read_strict(&["hash-object", "-t", "tree", "--stdin"], None, &[])?;
        String::from_utf8_lossy(&id).trim().to_owned()
    };
    // The status above ignores a submodule, so a staged commit of one is only found here.
    let staged = look.read_strict(
        &[
            "diff-index",
            "--cached",
            "--no-renames",
            "--ignore-submodules=dirty",
            "-z",
            &head,
        ],
        None,
        &[],
    )?;
    // `:<modes and ids>`, then the path.
    files.extend(nul_bytes(&staged).skip(1).step_by(2).map(<[u8]>::to_vec));
    files.sort();
    files.dedup();
    Ok(TaskChanges { files, staged })
}

/// An edited file that `git status` leaves out, because its index entry is marked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HiddenEdit {
    /// As git prints it: bytes on Unix, not always UTF-8.
    pub path: Vec<u8>,
    pub mark: &'static str,
}

impl HiddenEdit {
    pub fn shown(&self) -> String {
        String::from_utf8_lossy(&self.path).into_owned()
    }
}

/// NUL-separated output without the empty last part.
fn nul_bytes(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|b| *b == 0).filter(|p| !p.is_empty())
}

/// A path that git printed.
pub(crate) fn path_of(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// The edited files that carry a `skip-worktree` or `assume-unchanged` mark. `git_dir` is the
/// worktree's git folder. The real index is only read. A marked file that is not on disk is no
/// edit: a sparse checkout leaves it out, and nothing would be lost.
pub(crate) fn hidden_edits(look: &Look, git_dir: &Path) -> Result<Vec<HiddenEdit>, String> {
    hidden_edits_in(look, git_dir, &std::env::temp_dir())
}

fn hidden_edits_in(look: &Look, git_dir: &Path, temp: &Path) -> Result<Vec<HiddenEdit>, String> {
    let marked = marked_files(look)?;
    if marked.is_empty() {
        return Ok(Vec::new());
    }
    let copy = IndexCopy::of(git_dir, temp)?;
    let mut paths = Vec::new();
    for m in &marked {
        paths.extend_from_slice(&m.path);
        paths.push(0);
    }
    // Two calls: with both options in one call git clears only `assume-unchanged`.
    for clear in ["--no-skip-worktree", "--no-assume-unchanged"] {
        let args = ["update-index", "-z", clear, "--stdin"];
        look.read_strict(&args, Some(&copy.index), &paths)?;
    }
    copy.keep_time()?;
    let out = look.read_strict(
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=no",
            "--ignore-submodules=all",
        ],
        Some(&copy.index),
        &[],
    )?;
    // `XY path`; `Y` is the difference between the index and the file.
    let edited: std::collections::BTreeSet<&[u8]> = nul_bytes(&out)
        .filter(|l| l.get(1).is_some_and(|y| *y != b' '))
        .filter_map(|l| l.get(3..))
        .collect();
    Ok(marked
        .into_iter()
        .filter(|m| {
            edited.contains(m.path.as_slice())
                && !worktree::is_absent(&look.folder.join(path_of(&m.path)))
        })
        .collect())
}

/// Every marked file, edited or not.
fn marked_files(look: &Look) -> Result<Vec<HiddenEdit>, String> {
    let out = look.read_strict(&["ls-files", "-v", "-z"], None, &[])?;
    // `<tag> path`: `S` is skip-worktree, and any lowercase tag is assume-unchanged.
    Ok(nul_bytes(&out)
        .filter_map(|l| {
            let mark = match l[0] {
                b'S' => "skip-worktree",
                b's' => "skip-worktree and assume-unchanged",
                tag if tag.is_ascii_lowercase() => "assume-unchanged",
                _ => return None,
            };
            let path = l.get(2..)?.to_vec();
            Some(HiddenEdit { path, mark })
        })
        .collect())
}

/// A copy of a worktree's index in a folder of its own, which is deleted with this value.
struct IndexCopy {
    folder: PathBuf,
    index: PathBuf,
    /// The modification time of the real index.
    time: std::time::SystemTime,
}

impl IndexCopy {
    fn of(git_dir: &Path, temp: &Path) -> Result<IndexCopy, String> {
        let real = git_dir.join("index");
        let fail = |e: std::io::Error| format!("cannot copy {}: {e}", real.display());
        let time = std::fs::metadata(&real)
            .and_then(|m| m.modified())
            .map_err(fail)?;
        let folder = temp.join(format!(
            "dtech-aidlc-index-{}",
            util::uuid_v4().map_err(fail)?
        ));
        let make = std::fs::DirBuilder::new();
        // Only this user may read the copy.
        #[cfg(unix)]
        let make = {
            let mut private = make;
            std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
            private
        };
        make.create(&folder).map_err(fail)?;
        let copy = IndexCopy {
            index: folder.join("index"),
            folder,
            time,
        };
        std::fs::copy(&real, &copy.index).map_err(fail)?;
        copy.keep_time()?;
        Ok(copy)
    }

    /// Gives the copy the time of the real index. git reads a file whose own time is not older
    /// than the index again, and a newer copy would hide an edit made in the same second.
    fn keep_time(&self) -> Result<(), String> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&self.index)
            .and_then(|f| f.set_modified(self.time))
            .map_err(|e| format!("cannot set the time of {}: {e}", self.index.display()))
    }
}

impl Drop for IndexCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The first [`FILES_MAX`] files and how many more there are.
pub(crate) fn listed(files: &[String]) -> String {
    let more = match files.len().saturating_sub(FILES_MAX) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let shown: Vec<&str> = files.iter().take(FILES_MAX).map(String::as_str).collect();
    format!("{}{more}", shown.join(", "))
}

// ---- Commits a report makes ----

/// `message` with the intent and stage trailers.
pub fn with_trailers(message: &str, id: &str, stage: &str) -> String {
    format!("{message}\n\n{INTENT_TRAILER}: {id}\n{STAGE_TRAILER}: {stage}")
}

/// Commits every change of one worktree; the new commit, or `None` when nothing changed.
/// `no_verify` skips the repo's hooks.
pub fn commit_all(
    wt: &Path,
    message: &str,
    no_verify: bool,
    env: &[(String, String)],
) -> Result<Option<String>, String> {
    git(wt, &["add", "-A"], env)?;
    if git(wt, &["status", "--porcelain"], env)?.is_empty() {
        return Ok(None);
    }
    // A machine without a git identity still commits, as the hub.
    let mut args: Vec<&str> = Vec::new();
    let named = git(wt, &["config", "user.email"], env).is_ok_and(|e| !e.is_empty());
    if !named {
        args.extend([
            "-c",
            "user.name=dtech-aidlc",
            "-c",
            "user.email=dtech-aidlc@users.noreply.github.com",
        ]);
    }
    args.push("commit");
    if no_verify {
        args.push("--no-verify");
    }
    args.extend(["-m", message]);
    git(wt, &args, env)?;
    git(wt, &["rev-parse", "HEAD"], env).map(Some)
}

/// Commits what `stage` left in every worktree, with the trailers and the repos' own hooks.
/// Refuses files the reviewed revision leaves out, a worktree that is still not clean, and a
/// local commit of this stage without the trailers.
pub fn commit_stage(hub: &Path, st: &Value, stage: &str) -> Result<(), String> {
    let trees = worktrees(hub, st);
    for (name, wt) in &trees {
        let files: Vec<String> = changed_files(&Look::at(wt))
            .map_err(|e| format!("{name}: {e}"))?
            .into_iter()
            .filter(|f| f.starts_with(".dtech-aidlc/") || f.starts_with("target/"))
            .collect();
        if !files.is_empty() {
            return Err(format!(
                "{name}: these files are not part of the reviewed change: {}. Remove them or add them to .gitignore, then report again. Files you commit there on purpose are outside the revision the reviewer sees.",
                listed(&files)
            ));
        }
    }
    let title = st["title"].as_str().unwrap_or_default();
    let message = with_trailers(&format!("{stage}: {title}"), id_of(st), stage);
    for (name, wt) in &trees {
        commit_all(wt, &message, false, &[]).map_err(|e| format!("{name}: commit failed: {e}"))?;
        let left = changed_files(&Look::at(wt)).map_err(|e| format!("{name}: {e}"))?;
        if !left.is_empty() {
            return Err(format!(
                "{name}: the worktree is not clean after the commit: {}",
                listed(&left)
            ));
        }
        refuse_untagged(st, stage, name, wt)?;
    }
    Ok(())
}

/// When the stage before `stage` was approved or skipped, in whole seconds as git stores them.
fn opened_at(st: &Value, stage: &str) -> Option<String> {
    let before = &stages::STAGES[stages::index(stage)?.checked_sub(1)?];
    // `2026-12-22T10:20:30`: both sides are UTC, so they compare as text.
    st["stages"][before.id]["at"]
        .as_str()?
        .get(..19)
        .map(str::to_owned)
}

/// Refuses local commits made since `stage` opened that do not name the intent and a stage. Any
/// known stage counts: after a return from Test to Build, an earlier `test` commit is legitimate.
fn refuse_untagged(st: &Value, stage: &str, name: &str, wt: &Path) -> Result<(), String> {
    let Some(since) = opened_at(st, stage) else {
        return Ok(());
    };
    let format = format!(
        "--format=%H%x00%ct%x00%s%x00%(trailers:key={INTENT_TRAILER},valueonly,separator=%x2C)%x00%(trailers:key={STAGE_TRAILER},valueonly,separator=%x2C)"
    );
    let out = read(
        wt,
        &[
            "log",
            "-z",
            "--no-merges",
            "--no-color",
            "--no-show-signature",
            &format,
            "HEAD",
            "--not",
            "--remotes=origin",
        ],
    )
    .map_err(|e| format!("{name}: {e}"))?;
    let fields: Vec<&str> = out.split('\0').collect();
    let has = |values: &str, ok: &dyn Fn(&str) -> bool| values.split(',').any(|v| ok(v.trim()));
    let untagged: Vec<(&str, &str)> = fields
        .as_chunks::<5>()
        .0
        .iter()
        .filter(|c| {
            c[1].parse::<i64>()
                .map_or(true, |t| util::iso(t * 1000)[..19] >= *since)
        })
        .filter(|c| !(has(c[3], &|v| v == id_of(st)) && has(c[4], &|v| stages::get(v).is_some())))
        .map(|c| (c[0].get(..12).unwrap_or(c[0]), c[2]))
        .collect();
    let Some((oldest, _)) = untagged.last() else {
        return Ok(());
    };
    let list: Vec<String> = untagged
        .iter()
        .take(FILES_MAX)
        .map(|(sha, subject)| format!("{sha} {subject}"))
        .collect();
    Err(format!(
        "{name}: these commits do not name the intent and the stage: {}. Reword them with the trailers `{INTENT_TRAILER}: {}` and `{STAGE_TRAILER}: {stage}`, or run `git reset --soft {oldest}^` in {}, then report again.",
        list.join("; "),
        id_of(st),
        wt.display()
    ))
}

/// The worktrees that are not clean, as `<repo>: <files>` (at most [`FILES_MAX`] files each).
pub fn dirty(hub: &Path, st: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (name, wt) in worktrees(hub, st) {
        let files = changed_files(&Look::at(&wt)).map_err(|e| format!("{name}: {e}"))?;
        if !files.is_empty() {
            out.push(format!("{name}: {}", listed(&files)));
        }
    }
    Ok(out)
}

// ---- Push ----

/// Pushes the worktree's HEAD to `branch` on `origin`, never forced; the commit now on the
/// remote, or git's stderr as [`message`] gives it.
pub fn push(wt: &Path, branch: &str, env: &[(String, String)]) -> Result<String, String> {
    let sha = git(wt, &["rev-parse", "HEAD"], env)?;
    let spec = format!("HEAD:refs/heads/{branch}");
    let mut cmd = command(wt, &["push", "-u", "origin", &spec], env);
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    // Its own group, so the limit also ends the hook and the transport it started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn().map_err(|e| format!("cannot run git: {e}"))?;
    let mut pipe = child.stderr.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = [0; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut b) {
            if tx.send(b[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(sha),
            Ok(Some(_)) => {
                // What a hook left in the background may hold the pipe open: end its group, and
                // wait only a moment for one that left the group. Git's own text is there already.
                #[cfg(unix)]
                util::signal_group(child.id(), util::SIGKILL);
                let (end, mut stderr) = (Instant::now() + Duration::from_secs(1), Vec::new());
                while let Ok(b) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    stderr.extend(b);
                    if Instant::now() >= end {
                        break;
                    }
                }
                return Err(message(&stderr, env));
            }
            Ok(None) if start.elapsed() < PUSH_LIMIT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            other => {
                #[cfg(unix)]
                util::signal_group(child.id(), util::SIGKILL);
                let _ = child.kill();
                let _ = child.wait();
                return Err(match other {
                    Err(e) => format!("git push: {e}"),
                    _ => format!(
                        "git push did not finish in {} s (a pre-push hook of the repo runs in the hub)",
                        PUSH_LIMIT.as_secs()
                    ),
                });
            }
        }
    }
}

/// The remote branch has commits the local one lacks. Not a refusal: the releaser handles it.
fn behind_remote(stderr: &str) -> bool {
    stderr.contains("non-fast-forward") || stderr.contains("fetch first")
}

/// Before a Deploy session: pushes each frozen repo with commits the remote does not have.
/// Returns the pushed commits by repo, and the reason to block when a push was refused.
pub fn push_all(
    hub: &Path,
    st: &Value,
    env: &[(String, String)],
) -> (Vec<(String, String)>, Result<(), String>) {
    let secrets = github::secrets(env);
    let method = github::method(hub);
    let branch = branch_of(id_of(st));
    let mut pushed = Vec::new();
    for s in summary(hub, st) {
        let wt = worktree_of(hub, id_of(st), &s.name);
        if !wt.is_dir() || s.commits == Some(0) || (s.unpushed == Some(0) && s.on_remote) {
            continue;
        }
        match push(&wt, &branch, env) {
            Ok(sha) => pushed.push((s.name, sha)),
            Err(e) => {
                let reason = github::push_refusal(&s.name, &e, &method);
                // The workflow refusal first: it also says "rejected".
                if github::is_workflow_refusal(&e) || !behind_remote(&e) {
                    return (pushed, Err(util::mask_secrets(&reason, &secrets)));
                }
            }
        }
    }
    (pushed, Ok(()))
}

// ---- What is committed, pushed and shipped ----

/// One frozen repo's counts; `None` when git could not tell (`error`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Summary {
    pub name: String,
    /// Commits on the branch since the recorded base.
    pub commits: Option<u64>,
    /// Changed files in the worktree; 0 without a worktree.
    pub uncommitted: Option<u64>,
    /// Commits on no `origin` branch and not in `repos[].pushed`.
    pub unpushed: Option<u64>,
    /// Commits that are not on `origin/<default>`.
    pub ahead: Option<u64>,
    /// The branch was pushed at some time.
    pub on_remote: bool,
    /// The repo's worktree was made once, so there may be work even when git cannot tell.
    pub started: bool,
    pub error: Option<String>,
}

impl Summary {
    /// Work that may exist only here; an unknown count is counted as such.
    pub fn may_be_unpushed(&self) -> bool {
        self.unpushed != Some(0)
    }

    /// Finishing the intent now would leave work only here.
    pub fn leaves_work(&self) -> bool {
        self.unpushed.map_or(self.started, |n| n > 0)
    }

    fn add_to(&self, row: &mut Value) {
        row["commits"] = json!(self.commits);
        row["uncommitted"] = json!(self.uncommitted);
        row["unpushed"] = json!(self.unpushed);
        row["ahead"] = json!(self.ahead);
        row["git_error"] = json!(self.error);
    }
}

/// The counts of every frozen repo, from local git only.
pub fn summary(hub: &Path, st: &Value) -> Vec<Summary> {
    let all = repos::load_hub(hub).unwrap_or_default();
    frozen_rows(st)
        .map(|row| {
            let mut s = Summary {
                name: name_of(row).to_owned(),
                started: row["base"].is_string(),
                ..Summary::default()
            };
            if let Err(e) = summary_of(hub, id_of(st), row, &all, &mut s) {
                s.error = Some(e);
            }
            s
        })
        .collect()
}

/// Adds the counts to each `repos` row of an intent detail.
pub fn attach(hub: &Path, st: &Value, rows: &mut Value) {
    let found = summary(hub, st);
    for row in rows.as_array_mut().into_iter().flatten() {
        let name = row["name"].as_str().unwrap_or_default().to_owned();
        if let Some(s) = found.iter().find(|s| s.name == name) {
            s.add_to(row);
        }
    }
}

/// A frozen repo's clone and the refs its reads use.
struct Refs {
    clone: PathBuf,
    /// `refs/heads/aidlc/<id>`.
    branch: String,
    /// `origin/<default>` as a full ref.
    default: String,
}

/// `None` when the intent has no branch in the clone yet.
fn refs_of(
    hub: &Path,
    id: &str,
    row: &Value,
    all: &[repos::HubRepo],
) -> Result<Option<Refs>, String> {
    let name = name_of(row);
    let repo = all
        .iter()
        .find(|r| r.name == name)
        .ok_or(format!("{name} is not in repos.json"))?;
    let clone = worktree::base(hub, repo);
    if !clone.is_dir() {
        return Err(format!("the clone {} is missing", clone.display()));
    }
    let branch = format!("refs/heads/{}", branch_of(id));
    if read(&clone, &["for-each-ref", "--format=%(refname)", &branch])?.is_empty() {
        return Ok(None);
    }
    let default = format!(
        "refs/remotes/origin/{}",
        worktree::default_branch(&clone, repo)?
    );
    Ok(Some(Refs {
        clone,
        branch,
        default,
    }))
}

/// `<base>..<branch>`: from the recorded base, else from where the branch left the default one.
fn range(refs: &Refs, row: &Value) -> Result<(String, String), String> {
    let base = match row["base"].as_str() {
        Some(b) if crate::extension::valid_base(b) => b.to_owned(),
        _ => read(&refs.clone, &["merge-base", &refs.branch, &refs.default])?,
    };
    let range = format!("{base}..{}", refs.branch);
    Ok((base, range))
}

fn summary_of(
    hub: &Path,
    id: &str,
    row: &Value,
    all: &[repos::HubRepo],
    s: &mut Summary,
) -> Result<(), String> {
    let wt = worktree_of(hub, id, &s.name);
    s.uncommitted = Some(if wt.is_dir() {
        changed_files(&Look::at(&wt))?.len() as u64
    } else {
        0
    });
    let Some(refs) = refs_of(hub, id, row, all)? else {
        (s.commits, s.unpushed, s.ahead) = (Some(0), Some(0), Some(0));
        return Ok(());
    };
    let count = |args: &[&str]| -> Result<u64, String> {
        let mut all = vec!["rev-list", "--count"];
        all.extend(args);
        let n = read(&refs.clone, &all)?;
        n.parse().map_err(|_| format!("unexpected count {n:?}"))
    };
    let pushed = known_commit(&refs.clone, row["pushed"].as_str());
    let tracking = format!("refs/remotes/origin/{}", branch_of(id));
    s.on_remote = row["pushed"].is_string() || has_ref(&refs.clone, &tracking);
    let mut args = vec![refs.branch.as_str(), "--not", "--remotes=origin"];
    args.extend(pushed);
    s.unpushed = Some(count(&args)?);
    s.ahead = Some(count(&[&refs.branch, "--not", &refs.default])?);
    s.commits = Some(count(&["--first-parent", &range(&refs, row)?.1])?);
    Ok(())
}

fn has_ref(clone: &Path, name: &str) -> bool {
    read(clone, &["show-ref", "--verify", "--quiet", name]).is_ok()
}

/// `sha` when it is a 40-hex commit the clone has.
fn known_commit<'a>(clone: &Path, sha: Option<&'a str>) -> Option<&'a str> {
    sha.filter(|s| crate::extension::valid_base(s))
        .filter(|s| read(clone, &["cat-file", "-e", &format!("{s}^{{commit}}")]).is_ok())
}

/// The commit of each frozen repo's `origin/aidlc/<id>`, for the repos that have one.
pub fn remote_heads(hub: &Path, st: &Value) -> Vec<(String, String)> {
    let all = repos::load_hub(hub).unwrap_or_default();
    let tracking = format!("refs/remotes/origin/{}", branch_of(id_of(st)));
    frozen_rows(st)
        .filter_map(|row| {
            let repo = all.iter().find(|r| r.name == name_of(row))?;
            let sha = read(
                &worktree::base(hub, repo),
                &["rev-parse", "--verify", "-q", &tracking],
            )
            .ok()?;
            Some((name_of(row).to_owned(), sha))
        })
        .collect()
}

/// For an intent from before `repos[].pushed`: a repo whose PR is merged and whose remote branch
/// is gone was shipped up to the PR's head. Recounts `unpushed` in `detail` (after
/// `pr_status::attach`) and returns the heads for the caller to record. Any doubt counts as
/// unpushed.
pub fn merged_heads(hub: &Path, id: &str, detail: &mut Value) -> Vec<(String, String)> {
    let all = repos::load_hub(hub).unwrap_or_default();
    let tracking = format!("refs/remotes/origin/{}", branch_of(id));
    let mut out = Vec::new();
    for row in detail["repos"].as_array_mut().into_iter().flatten() {
        if row["pr"]["state"] != "merged"
            || !row["pr_error"].is_null()
            || row["pushed"].is_string()
            || row["unpushed"] == 0
        {
            continue;
        }
        let Some(clone) = all
            .iter()
            .find(|r| r.name == name_of(row))
            .map(|r| worktree::base(hub, r))
        else {
            continue;
        };
        let Some(head) = known_commit(&clone, row["pr"]["head"].as_str()).map(str::to_owned) else {
            continue;
        };
        if has_ref(&clone, &tracking) {
            continue;
        }
        row["pushed"] = json!(head);
        let mut s = Summary {
            name: name_of(row).to_owned(),
            ..Summary::default()
        };
        if let Err(e) = summary_of(hub, id, row, &all, &mut s) {
            s.error = Some(e);
        }
        s.add_to(row);
        out.push((s.name, head));
    }
    out
}

// ---- The commit tree ----

/// `{repos: [{name, branch, base, uncommitted, unpushed, error, truncated, commits}]}`, newest
/// commit first. One repo's error does not hide the others.
pub fn commits(hub: &Path, st: &Value) -> Value {
    let all = repos::load_hub(hub).unwrap_or_default();
    let counts = summary(hub, st);
    let rows: Vec<Value> = frozen_rows(st)
        .zip(counts)
        .map(|(row, s)| {
            let mut out = json!({"name": s.name, "branch": branch_of(id_of(st)), "base": row["base"],
                "uncommitted": s.uncommitted, "unpushed": s.unpushed, "error": s.error,
                "truncated": false, "commits": []});
            match commits_of(hub, id_of(st), row, &all) {
                Ok(Some((base, list, truncated))) => {
                    out["base"] = json!(base);
                    out["commits"] = json!(list);
                    out["truncated"] = json!(truncated);
                }
                Ok(None) => {}
                Err(e) => out["error"] = json!(e),
            }
            out
        })
        .collect();
    json!({ "repos": rows })
}

/// `{commits, files}` made in `stage`, by the commits' trailers.
pub fn stage_work(hub: &Path, st: &Value, stage: &str) -> Value {
    let tree = commits(hub, st);
    let mut count = 0;
    let mut files = std::collections::HashSet::new();
    for repo in tree["repos"].as_array().into_iter().flatten() {
        for c in repo["commits"].as_array().into_iter().flatten() {
            if c["stage"] != stage {
                continue;
            }
            count += 1;
            for f in c["files"].as_array().into_iter().flatten() {
                files.insert((name_of(repo).to_owned(), f["path"].to_string()));
            }
        }
    }
    json!({"commits": count, "files": files.len()})
}

const LOG: [&str; 8] = [
    "log",
    "-z",
    "--first-parent",
    "-m",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
];

#[allow(clippy::type_complexity)]
fn commits_of(
    hub: &Path,
    id: &str,
    row: &Value,
    all: &[repos::HubRepo],
) -> Result<Option<(String, Vec<Value>, bool)>, String> {
    let Some(refs) = refs_of(hub, id, row, all)? else {
        return Ok(None);
    };
    let (base, range) = range(&refs, row)?;
    let max = format!("--max-count={}", COMMITS_MAX + 1);
    let log = |extra: &[&str]| {
        let mut args = LOG.to_vec();
        args.extend(["--no-show-signature", "--submodule=short", &max]);
        args.extend(extra);
        args.push(&range);
        read(&refs.clone, &args)
    };
    // A commit message holds no NUL, so it cannot forge a field.
    let meta = log(&[&format!(
        "--format=%H%x00%s%x00%an%x00%ct%x00%P%x00%(trailers:key={STAGE_TRAILER},valueonly,separator=%x2C)"
    )])?;
    let mut files = files_by_commit(&log(&["--numstat", "--format=%x01%H"])?);
    let fields: Vec<&str> = meta.split('\0').collect();
    let mut list: Vec<Value> = fields
        .as_chunks::<6>()
        .0
        .iter()
        .map(|c| {
            json!({"sha": c[0], "subject": c[1], "author": c[2],
                "at": c[3].parse::<i64>().ok().map(|t| util::iso(t * 1000)),
                "stage": c[5].split(',').map(str::trim).find(|s| stages::get(s).is_some()),
                "merge": c[4].contains(' '),
                "files": files.remove(c[0]).unwrap_or_default()})
        })
        .collect();
    let truncated = list.len() > COMMITS_MAX;
    list.truncate(COMMITS_MAX);
    Ok(Some((base, list, truncated)))
}

/// `git log -z --numstat --format=%x01%H`: each commit's files. A file part starts with a digit
/// or `-`, so a file name cannot pass for a commit line.
fn files_by_commit(text: &str) -> std::collections::HashMap<String, Vec<Value>> {
    let mut out = std::collections::HashMap::<String, Vec<Value>>::new();
    let mut sha = String::new();
    for part in nul_parts(text) {
        let part = part.trim_start_matches('\n');
        if let Some(h) = part.strip_prefix('\u{1}') {
            sha = h.to_owned();
            continue;
        }
        let mut f = part.splitn(3, '\t');
        if let (Some(added), Some(deleted), Some(path)) = (f.next(), f.next(), f.next()) {
            out.entry(sha.clone()).or_default().push(
                json!({"path": path, "added": added.parse::<u64>().ok(), "deleted": deleted.parse::<u64>().ok()}),
            );
        }
    }
    out
}

/// Why a patch could not be read.
#[derive(Debug, PartialEq)]
pub enum PatchError {
    /// The repo is not frozen, or the commit is not one of the intent's.
    NotFound,
    Git(String),
}

/// `{files: [{path, patch, binary, truncated}]}` of one commit of the intent, at most
/// [`PATCH_MAX`] bytes in total.
pub fn patch(hub: &Path, st: &Value, repo: &str, sha: &str) -> Result<Value, PatchError> {
    let row = frozen_rows(st)
        .find(|r| name_of(r) == repo)
        .filter(|_| crate::extension::valid_base(sha))
        .ok_or(PatchError::NotFound)?;
    let all = repos::load_hub(hub).unwrap_or_default();
    let refs = refs_of(hub, id_of(st), row, &all)
        .map_err(PatchError::Git)?
        .ok_or(PatchError::NotFound)?;
    let (_, range) = range(&refs, row).map_err(PatchError::Git)?;
    let known =
        read(&refs.clone, &["rev-list", "--first-parent", &range]).map_err(PatchError::Git)?;
    if !known.lines().any(|l| l == sha) {
        return Err(PatchError::NotFound);
    }
    let show = |what: &str| -> Result<Vec<u8>, String> {
        let mut args = vec!["-c", "log.showRoot=true"];
        // `-z` only for the names: a patch is split on its own header lines.
        args.extend(
            LOG.iter()
                .filter(|a| what == "--name-status" || **a != "-z"),
        );
        args.extend([
            "--no-show-signature",
            "--submodule=short",
            "--max-count=1",
            "--format=",
            what,
            sha,
        ]);
        read_capped(&refs.clone, &args, PATCH_MAX)
    };
    let names = show("--name-status").map_err(PatchError::Git)?;
    let names = String::from_utf8_lossy(&names).into_owned();
    let names: Vec<&str> = nul_parts(&names)
        .map(|n| n.trim_start_matches('\n'))
        .filter(|n| !n.is_empty())
        .collect();
    let text = show("--patch").map_err(PatchError::Git)?;
    let cut = text.len() >= PATCH_MAX;
    let text = String::from_utf8_lossy(&text);
    let sections = split_patch(&text);
    let mut next = 0;
    let files: Vec<Value> = names
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[status, path]| {
            // Git shows a type change (a file that became a link) as a deletion and an addition.
            let end = next + if *status == "T" { 2 } else { 1 };
            let patch = sections[next.min(sections.len())..end.min(sections.len())].concat();
            next = end;
            json!({"path": path, "patch": patch,
                "binary": patch.lines().any(|l| l.starts_with("Binary files ")),
                "truncated": cut && end >= sections.len()})
        })
        .collect();
    Ok(json!({ "files": files }))
}

/// A patch as one part per file. A line that starts with `diff --git ` is always a file header:
/// inside a hunk every line starts with a space, `+`, `-` or `\`.
fn split_patch(text: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = text
        .match_indices("diff --git ")
        .map(|(i, _)| i)
        .filter(|i| *i == 0 || text.as_bytes()[i - 1] == b'\n')
        .collect();
    starts.push(text.len());
    starts.windows(2).map(|w| &text[w[0]..w[1]]).collect()
}

/// At most `max` bytes of a git read; git is stopped once they are there.
fn read_capped(dir: &Path, args: &[&str], max: usize) -> Result<Vec<u8>, String> {
    let mut child = command(dir, args, &[])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let mut out = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped")
        .take(max as u64)
        .read_to_end(&mut out);
    let full = out.len() >= max;
    if full {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| format!("git: {e}"))?;
    read.map_err(|e| format!("git: {e}"))?;
    if !full && !status.success() {
        return Err("git could not read the commit".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent::{self, tests as fixture};
    use crate::worktree::tests::sh;

    const X: &str = "x";

    /// The hub intent `x` with worktrees of `a` and `b`, at `stage` since one minute ago, its
    /// artifact written.
    fn at(name: &str, stage: &str) -> PathBuf {
        let hub = fixture::at_build(name);
        fixture::set_bases(&hub);
        open(&hub, stage);
        hub
    }

    fn open(hub: &Path, stage: &str) {
        let mut st = intent::state(hub, X).unwrap();
        let ago = util::iso(util::now_ms() - 60_000);
        let index = stages::index(stage).unwrap();
        for s in &stages::STAGES[..index] {
            st["stages"][s.id] = json!({"status": "approved", "at": ago});
        }
        for s in &stages::STAGES[index..] {
            st["stages"][s.id] = json!({"status": "pending"});
        }
        std::fs::write(
            intent::intent_dir(hub, X).join("state.json"),
            st.to_string(),
        )
        .unwrap();
        fixture::write_artifact(hub, X, stage);
    }

    fn wt(hub: &Path, repo: &str) -> PathBuf {
        worktree_of(hub, X, repo)
    }

    fn report(hub: &Path, stage: &str) -> Result<Value, String> {
        intent::report(hub, "cli", Some(X), stage)
    }

    fn status(hub: &Path, stage: &str) -> Value {
        intent::state(hub, X).unwrap()["stages"][stage]["status"].clone()
    }

    #[cfg(unix)]
    fn hook(hub: &Path, repo: &str, name: &str, body: &str) -> PathBuf {
        let dir = sh(&wt(hub, repo), &["rev-parse", "--git-common-dir"]);
        let hooks = wt(hub, repo).join(dir).join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let p = hooks.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        p
    }

    /// Commits `file` in a worktree by hand, as an agent does.
    fn commit(hub: &Path, repo: &str, file: &str, message: &str) -> String {
        std::fs::write(wt(hub, repo).join(file), file).unwrap();
        sh(&wt(hub, repo), &["add", "-A"]);
        sh(&wt(hub, repo), &["commit", "-q", "-m", message]);
        sh(&wt(hub, repo), &["rev-parse", "HEAD"])
    }

    fn one(hub: &Path, repo: &str) -> Summary {
        let st = intent::state(hub, X).unwrap();
        summary(hub, &st)
            .into_iter()
            .find(|s| s.name == repo)
            .unwrap()
    }

    #[test]
    fn report_commits_every_worktree_with_trailers() {
        let hub = at("commit-all", "build");
        for stage in ["build", "test", "deploy"] {
            open(&hub, stage);
            for repo in ["a", "b"] {
                std::fs::write(wt(&hub, repo).join("README.md"), stage).unwrap();
                std::fs::write(wt(&hub, repo).join(format!("{stage}.txt")), "new").unwrap();
            }
            report(&hub, stage).unwrap();
            assert_eq!(status(&hub, stage), "ready");
            for repo in ["a", "b"] {
                assert_eq!(sh(&wt(&hub, repo), &["status", "--porcelain"]), "");
                let body = sh(&wt(&hub, repo), &["log", "-1", "--format=%B"]);
                assert_eq!(
                    body,
                    format!("{stage}: X\n\nDtech-Aidlc-Intent: x\nDtech-Aidlc-Stage: {stage}")
                );
            }
            let head = sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]);
            report(&hub, stage).unwrap();
            assert_eq!(sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]), head);
        }
    }

    #[cfg(unix)]
    #[test]
    fn report_with_failing_pre_commit_is_not_ready() {
        let hub = at("pre-commit", "build");
        let hook = hook(&hub, "a", "pre-commit", "echo 'lint: no way' >&2; exit 1");
        std::fs::write(wt(&hub, "a").join("new.txt"), "x").unwrap();
        let e = report(&hub, "build").unwrap_err();
        assert!(
            e.starts_with("a: commit failed: ") && e.contains("lint: no way"),
            "{e}"
        );
        assert_eq!(status(&hub, "build"), "pending");
        let st = intent::state(&hub, X).unwrap();
        let last = st["history"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            (&last["action"], &last["stage"], &last["note"]),
            (&json!("commit-failed"), &json!("build"), &json!(e))
        );
        std::fs::remove_file(hook).unwrap();
        report(&hub, "build").unwrap();
        assert_eq!(status(&hub, "build"), "ready");
    }

    #[test]
    fn report_refuses_untagged_commit_of_this_stage() {
        let hub = at("untagged", "test");
        let sha = commit(&hub, "a", "t.txt", "quick fix");
        let e = report(&hub, "test").unwrap_err();
        assert!(e.contains(&sha[..12]) && e.contains("quick fix"), "{e}");
        assert_eq!(status(&hub, "test"), "pending");
        // The way out the message names.
        sh(
            &wt(&hub, "a"),
            &["reset", "-q", "--soft", &format!("{sha}^")],
        );
        report(&hub, "test").unwrap();
    }

    #[test]
    fn report_accepts_older_or_pushed_untagged_commit() {
        let hub = at("old-untagged", "test");
        std::fs::write(wt(&hub, "a").join("old.txt"), "x").unwrap();
        let old = [(
            "GIT_COMMITTER_DATE".to_owned(),
            "2001-01-01T00:00:00Z".to_owned(),
        )];
        commit_all(&wt(&hub, "a"), "before this release", false, &old).unwrap();
        commit(&hub, "b", "pushed.txt", "already on the remote");
        push(&wt(&hub, "b"), &branch_of(X), &[]).unwrap();
        report(&hub, "test").unwrap();
    }

    #[test]
    fn report_after_return_accepts_other_stage_trailer() {
        let hub = at("other-stage", "build");
        commit(&hub, "a", "t.txt", &with_trailers("add a test", X, "test"));
        report(&hub, "build").unwrap();
        // Another intent's trailer does not count.
        commit(
            &hub,
            "a",
            "u.txt",
            &with_trailers("add a test", "other", "test"),
        );
        assert!(report(&hub, "build").is_err());
    }

    #[test]
    fn report_refuses_unignored_target_and_aidlc_files() {
        let hub = at("target", "build");
        for (repo, rel) in [("a", "target/out.txt"), ("b", ".dtech-aidlc/notes.md")] {
            let p = wt(&hub, repo).join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
            std::fs::write(wt(&hub, "a").join("work.txt"), "x").unwrap();
            let head = sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]);
            let e = report(&hub, "build").unwrap_err();
            assert!(e.contains(rel) && e.contains(".gitignore"), "{e}");
            assert_eq!(
                sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]),
                head,
                "nothing committed"
            );
            std::fs::remove_file(&p).unwrap();
        }
        report(&hub, "build").unwrap();
        std::fs::write(wt(&hub, "a").join(".gitignore"), "target/\n").unwrap();
        std::fs::write(wt(&hub, "a").join("target/out.txt"), "x").unwrap();
        report(&hub, "build").unwrap();
    }

    /// `x` pushed and recorded, then its PR merged on the remote, and the branch deleted there
    /// and pruned here.
    fn merged(name: &str, squash: bool) -> PathBuf {
        let hub = at(name, "deploy");
        let sha = commit(&hub, "a", "one.txt", "one");
        commit(&hub, "a", "two.txt", "two");
        assert_eq!(
            (one(&hub, "a").unpushed, one(&hub, "a").commits),
            (Some(2), Some(2))
        );
        let head = push(&wt(&hub, "a"), &branch_of(X), &[]).unwrap();
        assert_ne!(head, sha);
        intent::record_pushed(&hub, X, &[("a".into(), head)]).unwrap();
        assert_eq!(
            (one(&hub, "a").unpushed, one(&hub, "a").ahead),
            (Some(0), Some(2))
        );
        let work = hub.parent().unwrap().join("work/acme/a");
        sh(&work, &["fetch", "-q", "origin"]);
        if squash {
            sh(&work, &["merge", "-q", "--squash", "origin/aidlc/x"]);
            sh(&work, &["commit", "-q", "-m", "squashed"]);
        } else {
            sh(
                &work,
                &["merge", "-q", "--no-ff", "-m", "merged", "origin/aidlc/x"],
            );
        }
        sh(&work, &["push", "-q", "origin", "main", ":aidlc/x"]);
        sh(&wt(&hub, "a"), &["fetch", "-q", "--prune", "origin"]);
        hub
    }

    #[test]
    fn summary_after_merge_commit_and_prune_is_zero() {
        let hub = merged("merged", false);
        let s = one(&hub, "a");
        assert_eq!((s.unpushed, s.ahead), (Some(0), Some(0)), "{s:?}");
    }

    #[test]
    fn summary_after_squash_and_prune_is_zero() {
        let hub = merged("squashed", true);
        assert_eq!(one(&hub, "a").unpushed, Some(0));
        // Reads work without the worktree.
        std::fs::remove_dir_all(wt(&hub, "a")).unwrap();
        assert_eq!(one(&hub, "a").unpushed, Some(0));
    }

    #[test]
    fn summary_commit_after_merge_counts() {
        let hub = merged("after-merge", true);
        commit(&hub, "a", "late.txt", "late");
        assert_eq!(one(&hub, "a").unpushed, Some(1));
    }

    /// An intent from before `pushed`: only a merged PR whose head this clone knows counts.
    #[test]
    fn merged_heads_shipped_up_to_the_pr_head() {
        let hub = merged("no-pushed", true);
        let head = sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]);
        let mut st = intent::state(&hub, X).unwrap();
        st["repos"][0].as_object_mut().unwrap().remove("pushed");
        let row = |state: &str, head: &str, error: Value| {
            let mut row = st["repos"][0].clone();
            row["pr"] = json!({"state": state, "head": head});
            row["pr_error"] = error;
            row["unpushed"] = json!(2);
            json!({ "repos": [row] })
        };
        let mut d = row("merged", &head, Value::Null);
        assert_eq!(
            merged_heads(&hub, X, &mut d),
            [("a".to_owned(), head.clone())]
        );
        assert_eq!(d["repos"][0]["unpushed"], 0);
        commit(&hub, "a", "late.txt", "late");
        let mut d = row("merged", &head, Value::Null);
        merged_heads(&hub, X, &mut d);
        assert_eq!(d["repos"][0]["unpushed"], 1, "a commit after the merge");
        for mut d in [
            row("open", &head, Value::Null),
            row("merged", "HEAD", Value::Null),
            row("merged", &"0".repeat(40), Value::Null),
            row("merged", &head, json!("gh failed")),
        ] {
            assert!(merged_heads(&hub, X, &mut d).is_empty(), "{d}");
        }
    }

    #[test]
    fn summary_of_missing_clone_is_unknown_not_zero() {
        let hub = at("no-clone", "deploy");
        std::fs::remove_dir_all(hub.join(".dtech-aidlc/repos/b")).unwrap();
        let s = one(&hub, "b");
        assert_eq!((s.commits, s.unpushed), (None, None));
        assert!(
            s.may_be_unpushed() && s.leaves_work() && s.error.is_some(),
            "{s:?}"
        );
        assert_eq!(one(&hub, "a").unpushed, Some(0));
        assert!(intent::detail(&hub, X).is_ok());
    }

    #[test]
    fn push_all_goes_on_after_a_non_fast_forward_and_records_nothing_for_it() {
        let hub = at("behind", "deploy");
        commit(&hub, "a", "theirs.txt", "theirs");
        push(&wt(&hub, "a"), &branch_of(X), &[]).unwrap();
        sh(&wt(&hub, "a"), &["reset", "-q", "--hard", "HEAD^"]);
        commit(&hub, "a", "ours.txt", "ours");
        let b = commit(&hub, "b", "b.txt", "b");
        let st = intent::state(&hub, X).unwrap();
        let (pushed, result) = push_all(&hub, &st, &[]);
        assert_eq!((pushed, result), (vec![("b".to_owned(), b)], Ok(())));
    }

    #[cfg(unix)]
    #[test]
    fn push_that_hangs_ends_at_its_limit() {
        let hub = at("hang", "deploy");
        commit(&hub, "a", "a.txt", "a");
        hook(&hub, "a", "pre-push", "sleep 60");
        let started = Instant::now();
        let e = push(&wt(&hub, "a"), &branch_of(X), &[]).unwrap_err();
        assert!(e.contains("pre-push hook"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[cfg(unix)]
    #[test]
    fn push_refused_with_a_background_child_returns_its_message() {
        let hub = at("background", "deploy");
        commit(&hub, "a", "a.txt", "a");
        // `set -m` gives the child a group of its own, which the kill does not reach.
        for own_group in ["", "set -m; "] {
            let body = format!("{own_group}sleep 20 &\necho 'lint: no way' >&2; exit 1");
            hook(&hub, "a", "pre-push", &body);
            let started = Instant::now();
            let e = push(&wt(&hub, "a"), &branch_of(X), &[]).unwrap_err();
            assert!(
                e.contains("lint: no way") && e.contains("failed to push"),
                "{e}"
            );
            assert!(started.elapsed() < Duration::from_secs(4), "{own_group}");
        }
    }

    #[test]
    fn message_masks_a_token_at_the_cut() {
        let token = "tok-0123456789abcdef";
        let env = [("GH_TOKEN".to_owned(), token.to_owned())];
        let m = message(
            format!("{}{token} end", "x".repeat(MESSAGE_MAX - 8)).as_bytes(),
            &env,
        );
        assert!(!m.contains("tok-") && m.contains("\u{2026}cdef"), "{m}");
        assert!(m.chars().count() <= MESSAGE_MAX);
    }

    /// The hook runs while the report waits, as another process does: it writes another state.
    #[cfg(unix)]
    #[test]
    fn report_keeps_a_close_or_return_made_while_it_commits() {
        let change = |hub: &Path, what: &str| match what {
            "close" => intent::close(hub, X, "not needed").map(|_| ()),
            "back" => intent::back(hub, X, "design", "wrong spec").map(|_| ()),
            _ => intent::record_pushed(hub, X, &[("b".into(), "f".repeat(40))]),
        };
        for what in ["close", "back", "note"] {
            for exit in [0, 1] {
                let hub = at(&format!("during-{what}-{exit}"), "build");
                let state = intent::intent_dir(&hub, X).join("state.json");
                let before = std::fs::read(&state).unwrap();
                change(&hub, what).unwrap();
                let after = std::fs::read(&state).unwrap();
                let made = hub.join("made.json");
                std::fs::write(&made, &after).unwrap();
                std::fs::write(&state, before).unwrap();
                let body = format!("cp '{}' '{}'; exit {exit}", made.display(), state.display());
                hook(&hub, "a", "pre-commit", &body);
                std::fs::write(wt(&hub, "a").join("new.txt"), "x").unwrap();
                let r = report(&hub, "build");
                if what == "note" {
                    let st = intent::state(&hub, X).unwrap();
                    assert_eq!(st["repos"][1]["pushed"], "f".repeat(40), "{exit}: kept");
                    let last = if exit == 0 { "report" } else { "commit-failed" };
                    let history = st["history"].as_array().unwrap();
                    assert_eq!(history.last().unwrap()["action"], last);
                    assert_eq!(r.is_ok(), exit == 0);
                } else {
                    let e = r.unwrap_err();
                    assert!(e.contains("changed while"), "{what} {exit}: {e}");
                    assert_eq!(std::fs::read(&state).unwrap(), after, "{what} {exit}");
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn patch_of_a_type_change_keeps_its_two_parts_and_the_next_file_its_own() {
        let link = |p: PathBuf| {
            let _ = std::fs::remove_file(&p);
            std::os::unix::fs::symlink("elsewhere", p).unwrap();
        };
        let hub = at("type-change", "test");
        let a = wt(&hub, "a");
        std::fs::write(a.join("n.txt"), "n\n").unwrap();
        std::fs::write(a.join("k.txt"), "k\n").unwrap();
        link(a.join("l.txt"));
        commit(&hub, "a", "w.txt", "base");
        let read = |sha: &str| {
            let st = intent::state(&hub, X).unwrap();
            patch(&hub, &st, "a", sha).unwrap()["files"]
                .as_array()
                .unwrap()
                .clone()
        };
        let has = |f: &Value, s: &str| f["patch"].as_str().unwrap().contains(s);

        // A file becomes a link, the next file is cut.
        link(a.join("k.txt"));
        std::fs::write(a.join("n.txt"), "line\n".repeat(PATCH_MAX)).unwrap();
        let f = read(&commit(&hub, "a", "z.txt", "to a link"));
        assert_eq!(
            (&f[0]["path"], &f[1]["path"]),
            (&json!("k.txt"), &json!("n.txt"))
        );
        assert!(has(&f[0], "-k\n") && has(&f[0], "+elsewhere") && !has(&f[0], "n.txt"));
        assert!(has(&f[1], "+line") && !has(&f[1], "k.txt"));
        let cut: Vec<&Value> = f.iter().map(|f| &f["truncated"]).collect();
        assert_eq!(cut, [false, true, true]);

        // A link becomes a file, which is itself cut in its second part.
        std::fs::remove_file(a.join("l.txt")).unwrap();
        std::fs::write(a.join("l.txt"), "line\n".repeat(PATCH_MAX)).unwrap();
        std::fs::write(a.join("n.txt"), "short\n").unwrap();
        let f = read(&commit(&hub, "a", "z.txt", "to a file"));
        assert_eq!(
            (&f[0]["path"], &f[1]["path"]),
            (&json!("l.txt"), &json!("n.txt"))
        );
        assert!(has(&f[0], "-elsewhere") && has(&f[0], "+line"));
        assert_eq!(
            (&f[0]["truncated"], &f[1]["truncated"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(f[1]["patch"], "");
    }

    #[test]
    fn commits_and_patch_read_the_branch_only() {
        let hub = at("tree", "test");
        let foreign = sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]);
        std::fs::write(wt(&hub, "a").join("README.md"), "diff --git a/x b/x\n").unwrap();
        std::fs::write(wt(&hub, "a").join("t\u{e9}st one.txt"), "one\n").unwrap();
        std::fs::write(wt(&hub, "a").join("z.bin"), b"\0\x01").unwrap();
        let sha = commit(&hub, "a", "w.txt", &with_trailers("add tests", X, "test"));
        let st = intent::state(&hub, X).unwrap();
        let tree = commits(&hub, &st);
        let c = &tree["repos"][0]["commits"][0];
        assert_eq!(
            (&c["sha"], &c["subject"], &c["stage"], &c["merge"]),
            (
                &json!(sha),
                &json!("add tests"),
                &json!("test"),
                &json!(false)
            )
        );
        let paths: Vec<&str> = c["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, ["README.md", "t\u{e9}st one.txt", "w.txt", "z.bin"]);
        assert_eq!(tree["repos"][1]["commits"], json!([]));
        assert_eq!(
            stage_work(&hub, &st, "test"),
            json!({"commits": 1, "files": 4})
        );

        let p = patch(&hub, &st, "a", &sha).unwrap();
        let files = p["files"].as_array().unwrap();
        assert_eq!(files.len(), 4, "{p}");
        assert!(
            files[0]["patch"]
                .as_str()
                .unwrap()
                .contains("+diff --git a/x b/x"),
            "{p}"
        );
        assert!(files[1]["patch"].as_str().unwrap().contains("+one"), "{p}");
        assert_eq!(
            (&files[2]["binary"], &files[3]["binary"]),
            (&json!(false), &json!(true))
        );
        for (repo, sha) in [
            ("a", foreign.as_str()),
            ("a", "HEAD"),
            ("zz", &sha),
            ("b", &sha),
        ] {
            assert_eq!(
                patch(&hub, &st, repo, sha),
                Err(PatchError::NotFound),
                "{repo} {sha}"
            );
        }
    }

    // ---- Gates over the worktrees ----

    fn code(r: Result<Value, intent::GateError>) -> (u16, &'static str) {
        let e = r.unwrap_err();
        (e.status, e.code)
    }

    #[test]
    fn approve_deploy_with_unpushed_commits_needs_a_note() {
        let hub = at("unpushed", "deploy");
        commit(&hub, "a", "a.txt", &with_trailers("work", X, "deploy"));
        report(&hub, "deploy").unwrap();
        for note in [None, Some("  ")] {
            let r = intent::gate(&hub, "cli", X, "deploy", "approve", None, note);
            assert_eq!(code(r), (409, "not_pushed"));
        }
        for e in [
            intent::approve(&hub, X, "deploy", None).unwrap_err(),
            intent::decide(&hub, X, "approve", Some("deploy"), None).unwrap_err(),
        ] {
            assert!(e.contains("a (1 not pushed)"), "{e}");
        }
        assert_eq!(status(&hub, "deploy"), "ready");
        let head = push(&wt(&hub, "a"), &branch_of(X), &[]).unwrap();
        intent::record_pushed(&hub, X, &[("a".into(), head)]).unwrap();
        intent::approve(&hub, X, "deploy", None).unwrap();
    }

    #[test]
    fn close_records_unpushed_repos() {
        let hub = at("close", "test");
        commit(&hub, "b", "b.txt", "b");
        let out = intent::close(&hub, X, "stop").unwrap();
        assert_eq!(out["unpushed"], json!(["b"]));
        assert_eq!(
            intent::state(&hub, X).unwrap()["closed"]["unpushed"],
            json!(["b"])
        );
        let hub = merged("close-merged", true);
        let out = intent::close(&hub, X, "done by hand").unwrap();
        assert!(out.get("unpushed").is_none(), "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn approve_after_file_change_is_refused() {
        for stage in ["build", "test", "deploy"] {
            let hub = at(&format!("late-{stage}"), stage);
            report(&hub, stage).unwrap();
            let marker = hub.join("hook-ran");
            hook(
                &hub,
                "a",
                "pre-commit",
                &format!("touch '{}'", marker.display()),
            );
            std::fs::write(wt(&hub, "a").join("late.txt"), "late").unwrap();
            let head = sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]);
            let r = intent::gate(&hub, "cli", X, stage, "approve", None, Some("ok"));
            assert_eq!(code(r), (409, "changed_after_report"));
            let e = intent::decide(&hub, X, "approve", Some(stage), Some("ok")).unwrap_err();
            assert!(e.contains("a: late.txt"), "{e}");
            let e = intent::agent_review(&hub, X, stage, "approve", "r", None).unwrap_err();
            if stage == "deploy" {
                assert!(e.contains("available only for"), "{e}");
            } else {
                assert!(e.contains("a: late.txt"), "{stage}: {e}");
            }
            assert_eq!(status(&hub, stage), "ready");
            assert_eq!(sh(&wt(&hub, "a"), &["rev-parse", "HEAD"]), head);
            assert!(!marker.exists(), "a hook ran");
        }
    }

    #[test]
    fn approve_build_after_new_commit_is_stale() {
        let hub = at("late-commit", "build");
        let plan = report(&hub, "build").unwrap()["revision"].clone();
        intent::agent_review(
            &hub,
            X,
            "build",
            "plan-accept",
            plan.as_str().unwrap(),
            None,
        )
        .unwrap();
        report(&hub, "build").unwrap();
        commit(&hub, "a", "late.txt", &with_trailers("late", X, "build"));
        let r = intent::gate(&hub, "cli", X, "build", "approve", None, None);
        assert_eq!(code(r), (409, "stale_revision"));
        assert!(intent::decide(&hub, X, "approve", Some("build"), None).is_err());
        assert_eq!(status(&hub, "build"), "ready");
        report(&hub, "build").unwrap();
        intent::approve(&hub, X, "build", None).unwrap();
    }

    #[test]
    fn report_in_mode_1_makes_no_commit() {
        let root = crate::worktree::tests::tmp("mode1");
        sh(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "a").unwrap();
        sh(&root, &["add", "a.txt"]);
        sh(&root, &["commit", "-q", "-m", "one"]);
        let id = intent::start(&root, "cli", "Solo", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(root.join("a.txt"), "changed").unwrap();
        for s in ["plan", "design", "build", "test", "deploy"] {
            fixture::write_artifact(&root, &id, s);
            intent::report(&root, "cli", Some(&id), s).unwrap();
            intent::approve(&root, &id, s, None).unwrap();
        }
        assert_eq!(sh(&root, &["rev-list", "--count", "HEAD"]), "1");
        assert!(sh(&root, &["status", "--porcelain"]).contains("a.txt"));
    }

    // ---- Hidden edits ----

    const MARKS: [(&str, &[&str]); 3] = [
        ("skip-worktree", &["--skip-worktree"]),
        ("assume-unchanged", &["--assume-unchanged"]),
        (
            "skip-worktree and assume-unchanged",
            &["--skip-worktree", "--assume-unchanged"],
        ),
    ];

    /// A repo with the committed files `Makefile` and `other`; `(repo, an empty temp folder)`.
    fn marked_repo(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("dtech-aidlc-hidden-{name}-{}", util::uniq()));
        let (repo, temp) = (dir.join("repo"), dir.join("temp"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("Makefile"), "one\n").unwrap();
        std::fs::write(repo.join("other"), "one\n").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-q", "-m", "one"]);
        (repo, temp)
    }

    fn mark(repo: &Path, options: &[&str], file: &str) {
        for o in options {
            sh(repo, &["update-index", o, file]);
        }
    }

    /// `(path, mark)` of every hidden edit; checks that the real index and its folder are
    /// untouched and that no temporary index is left.
    fn hidden(repo: &Path, temp: &Path) -> Vec<(String, &'static str)> {
        let git_dir = repo.join(".git");
        let names = || {
            let mut n = worktree::names_in(&git_dir);
            n.sort();
            n
        };
        let index = || std::fs::read(git_dir.join("index")).unwrap();
        let before = (names(), index());
        let look = Look {
            folder: repo,
            git_dir: None,
            fresh: true,
        };
        let found = hidden_edits_in(&look, &git_dir, temp).unwrap();
        assert!(before == (names(), index()), "the git folder changed");
        assert!(worktree::names_in(temp).is_empty(), "a copy was left");
        found.into_iter().map(|h| (h.shown(), h.mark)).collect()
    }

    /// AC7, AC22
    #[test]
    fn hidden_edits_under_each_mark_are_found() {
        for (name, options) in MARKS {
            let (repo, temp) = marked_repo("marks");
            mark(&repo, options, "Makefile");
            std::fs::write(repo.join("Makefile"), "two two\n").unwrap();
            // An edit without a mark is for `changed_files`.
            std::fs::write(repo.join("other"), "two two\n").unwrap();
            assert_eq!(hidden(&repo, &temp), [("Makefile".to_owned(), name)]);
        }
    }

    /// AC8, AC24
    #[test]
    fn hidden_edits_without_an_edit_are_none() {
        let (repo, temp) = marked_repo("noedit");
        assert_eq!(hidden(&repo, &temp), []);
        for (_, options) in MARKS {
            mark(&repo, options, "Makefile");
            assert_eq!(hidden(&repo, &temp), []);
            // Only touched.
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(repo.join("Makefile"))
                .unwrap();
            f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
                .unwrap();
            drop(f);
            assert_eq!(hidden(&repo, &temp), []);
            // Not on disk.
            std::fs::remove_file(repo.join("Makefile")).unwrap();
            assert_eq!(hidden(&repo, &temp), []);
            std::fs::write(repo.join("Makefile"), "one\n").unwrap();
        }
    }

    /// The folder is made in the shared temp folder, and an index names every file of a repo.
    #[cfg(unix)]
    #[test]
    fn index_copy_can_only_be_read_by_its_user() {
        use std::os::unix::fs::PermissionsExt;
        let (repo, temp) = marked_repo("private");
        let copy = IndexCopy::of(&repo.join(".git"), &temp).unwrap();
        let mode = std::fs::metadata(&copy.folder)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    /// Whole seconds of a file's modification time.
    fn second(p: &Path) -> u64 {
        let time = std::fs::metadata(p).unwrap().modified().unwrap();
        time.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// AC22: an edit of the same size in the second in which git wrote the index is only found
    /// because the copy keeps the time of the real index.
    #[test]
    fn hidden_edits_of_the_same_size_in_the_same_second_are_found() {
        let (repo, temp) = marked_repo("racy");
        for round in 0..20 {
            let (name, options) = MARKS[round % MARKS.len()];
            let text = format!("{round:03}\n");
            loop {
                // The start of a second, so that all of it fits into that second.
                std::thread::sleep(Duration::from_millis(
                    1000 - util::now_ms().rem_euclid(1000) as u64,
                ));
                sh(&repo, &["update-index", "--no-skip-worktree", "Makefile"]);
                sh(
                    &repo,
                    &["update-index", "--no-assume-unchanged", "Makefile"],
                );
                std::fs::write(repo.join("Makefile"), "abc\n").unwrap();
                sh(&repo, &["add", "Makefile"]);
                mark(&repo, options, "Makefile");
                std::fs::write(repo.join("Makefile"), &text).unwrap();
                if second(&repo.join("Makefile")) == second(&repo.join(".git/index")) {
                    break;
                }
            }
            assert_eq!(
                hidden(&repo, &temp),
                [("Makefile".to_owned(), name)],
                "round {round}"
            );
        }
    }

    /// With this setting git compares only the size and the modification time.
    #[cfg(unix)]
    #[test]
    fn hidden_edits_with_minimal_stat_checks_are_found() {
        for (name, options) in MARKS {
            let (repo, temp) = marked_repo("minimal");
            let file = repo.join("Makefile");
            let old = std::time::SystemTime::now() - Duration::from_secs(3600);
            let set_back = || {
                let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
                f.set_modified(old).unwrap();
            };
            set_back();
            sh(&repo, &["add", "."]);
            sh(&repo, &["status"]);
            sh(&repo, &["config", "core.checkStat", "minimal"]);
            sh(&repo, &["config", "core.trustctime", "false"]);
            mark(&repo, options, "Makefile");
            // git compares the change time in whole seconds.
            let added = util::now_ms() / 1000;
            while util::now_ms() / 1000 <= added + 1 {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::fs::write(&file, "two\n").unwrap();
            set_back();
            assert_eq!(hidden(&repo, &temp), [("Makefile".to_owned(), name)]);
        }
    }

    #[test]
    fn hidden_edits_with_a_split_index_are_found() {
        let (repo, temp) = marked_repo("split");
        sh(&repo, &["update-index", "--split-index"]);
        sh(&repo, &["config", "core.splitIndex", "true"]);
        mark(&repo, &["--skip-worktree"], "Makefile");
        std::fs::write(repo.join("Makefile"), "two two\n").unwrap();
        let shared = |n: &String| n.starts_with("sharedindex.");
        assert!(worktree::names_in(&repo.join(".git")).iter().any(shared));
        assert_eq!(
            hidden(&repo, &temp),
            [("Makefile".to_owned(), "skip-worktree")]
        );
    }

    /// A path need not be UTF-8.
    #[cfg(target_os = "linux")]
    #[test]
    fn hidden_edits_of_any_file_name_are_found() {
        let (repo, temp) = marked_repo("bytes");
        let file = repo.join(path_of(b"caf\xe9 \n.txt"));
        std::fs::write(&file, "one\n").unwrap();
        sh(&repo, &["add", "."]);
        let look = Look {
            folder: &repo,
            git_dir: None,
            fresh: true,
        };
        look.read_strict(
            &["update-index", "-z", "--skip-worktree", "--stdin"],
            None,
            b"caf\xe9 \n.txt\0",
        )
        .unwrap();
        std::fs::write(&file, "two two\n").unwrap();
        let found = hidden_edits_in(&look, &repo.join(".git"), &temp).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, b"caf\xe9 \n.txt");
    }
}

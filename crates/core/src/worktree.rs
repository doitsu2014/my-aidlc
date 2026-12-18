//! Base clones and per-intent worktrees for hub task intents (D9).
//! Base clone: the repo's `path`, else `<hub>/.dtech-aidlc/repos/<name>/`. Worktree:
//! `<hub>/.dtech-aidlc/worktrees/<id>/<name>` on branch `aidlc/<id>`. Branches are never deleted.

use crate::repos::HubRepo;
use std::path::{Path, PathBuf};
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
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_env(dir, args, &[])
}

/// `git` with `env` added (the GitHub method B vars, P2c D6).
fn git_env(dir: &Path, args: &[&str], env: &[(String, String)]) -> Result<String, String> {
    run(Command::new("git")
        .arg("-C")
        .arg(crate::util::git_path(dir))
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v))))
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
                    .arg(crate::util::git_path(&wt))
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
            .arg(crate::util::git_path(&b))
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
            std::fs::create_dir_all(intent_worktrees(hub, id))
                .map_err(|e| format!("cannot create worktrees folder: {e}"))?;
            let wt_s = crate::util::git_path(&wt).to_string_lossy().into_owned();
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
            .or_else(|| {
                let text = std::fs::read_to_string(wt.join(".git")).ok()?;
                let dir = text.trim().strip_prefix("gitdir: ")?;
                let dir = dir.replace('\\', "/");
                let (b, _) = dir.rsplit_once("/.git/worktrees/")?;
                Some(PathBuf::from(b))
            });
        let b = b.ok_or(format!(
            "{name}: cannot find the base clone of {}",
            wt.display()
        ))?;
        let wt_s = crate::util::git_path(&wt).to_string_lossy().into_owned();
        git(&b, &["worktree", "remove", "--force", &wt_s])
            .map_err(|e| format!("{name}: worktree remove failed: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-wt-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// `git <args>` in `dir` with a fixed identity; panics on failure.
    pub(crate) fn sh(dir: &Path, args: &[&str]) -> String {
        let args: Vec<String> = args
            .iter()
            .map(|a| a.strip_prefix(r"\\?\").unwrap_or(a).to_string())
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(crate::util::git_path(dir)).args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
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
                &crate::util::git_path(&bare).to_string_lossy(),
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
        format!(
            "{}/remotes/",
            crate::util::file_url(tmp).trim_end_matches('/')
        )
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
                &crate::util::git_path(&a_clone).to_string_lossy(),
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
}

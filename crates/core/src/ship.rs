//! Work-in-progress actions on an intent, before Deploy: commit and push its worktrees, open a
//! draft PR per repo, and close it. A running session is paused first, so git never races it.
//! The board and `dtech-aidlc intent commit|pr|ship` call these.

use crate::ask::Refused;
use crate::repos::HubRepo;
use crate::{changes, github, intent, pr_status, runner, util, worktree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long to wait for a paused session to stop before giving up.
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(15);

fn refuse(status: u16, code: &'static str, message: impl Into<String>) -> Refused {
    Refused {
        status,
        code,
        message: message.into(),
    }
}

/// The intent's open state and frozen repos with their worktrees; refused when it is finished or
/// Design has not frozen any repo yet.
fn targets(hub: &Path, id: &str) -> Result<(Value, Vec<(HubRepo, PathBuf)>), Refused> {
    let st = intent::state(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    if matches!(intent::current(&st), intent::DONE | intent::CLOSED) {
        return Err(refuse(409, "intent_finished", format!("{id} is finished")));
    }
    let frozen = worktree::frozen(hub, &st).map_err(|m| refuse(409, "repos_invalid", m))?;
    if frozen.is_empty() {
        return Err(refuse(
            409,
            "no_repos",
            "no repos are frozen yet: approve Design first",
        ));
    }
    let mut out: Vec<(HubRepo, PathBuf)> = frozen
        .into_iter()
        .map(|(r, _)| {
            let wt = changes::worktree_of(hub, id, &r.name);
            (r, wt)
        })
        .collect();
    out.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Ok((st, out))
}

/// Pauses a running session and waits until the runner has stopped it. Returns whether it
/// paused one.
fn stop_session(hub: &Path, id: &str) -> Result<bool, Refused> {
    let running = |r: &Option<runner::Run>| r.as_ref().is_some_and(runner::Run::is_live);
    let now = runner::load(hub, id).map_err(|m| refuse(500, "runner_unavailable", m))?;
    if !running(&now) {
        return Ok(false);
    }
    if now.as_ref().is_some_and(|r| r.state == "running") {
        runner::pause(hub, id, util::now_ms()).map_err(|(s, c)| refuse(s, c, c))?;
    }
    let t = Instant::now();
    while t.elapsed() < STOP_WAIT {
        std::thread::sleep(Duration::from_millis(250));
        if !running(&runner::load(hub, id).unwrap_or(None)) {
            return Ok(true);
        }
    }
    Err(refuse(
        409,
        "session_running",
        "the session is still stopping; try again in a few seconds",
    ))
}

/// What [`ask_to_stop`] found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Asked {
    /// No session works on the intent.
    Idle,
    /// This call paused it: the runner stops it now, and Resume continues it.
    Paused,
    /// It ends without this call, because its intent is finished or a person paused it before.
    Ending,
}

/// Asks the runner to stop the intent's session, and does not wait for it: see [`wait_stopped`].
pub(crate) fn ask_to_stop(hub: &Path, id: &str) -> Result<Asked, Refused> {
    // The state can change between the two reads; it cannot do so forever.
    for _ in 0..10 {
        let run = runner::load(hub, id).map_err(|m| refuse(500, "runner_unavailable", m))?;
        let Some(run) = run.filter(runner::Run::may_work) else {
            return Ok(Asked::Idle);
        };
        if run.state != "running" {
            return Ok(Asked::Ending);
        }
        match runner::pause(hub, id, util::now_ms()) {
            Ok(_) => return Ok(Asked::Paused),
            // The runner ends the session of a finished intent on its next tick.
            Err((_, "intent_finished")) => return Ok(Asked::Ending),
            Err((_, "already_paused" | "not_pausable" | "not_managed")) => {}
            Err((status, code)) => {
                return Err(refuse(
                    status,
                    code,
                    format!(
                        "The running session of `{id}` could not be stopped, because its state could not be read or written. Repair `{}`, or wait until the session has ended, then try again.",
                        intent::intent_dir(hub, id).join("state.json").display()
                    ),
                ))
            }
        }
    }
    Ok(Asked::Ending)
}

/// Waits until no session of `ids` works any more, at most `limit` in all; a run that cannot be
/// read may still work. Without a running hub nobody clears the state of a stopped session, so at
/// the limit only the process counts: see [`no_process`].
pub(crate) fn wait_stopped(hub: &Path, ids: &[String], limit: Duration) -> Result<(), Refused> {
    let may_work = |id: &String| match runner::load(hub, id) {
        Ok(run) => run.is_some_and(|r| r.may_work()),
        Err(_) => true,
    };
    let start = Instant::now();
    loop {
        if !ids.iter().any(may_work) {
            return Ok(());
        }
        if start.elapsed() >= limit {
            break;
        }
        std::thread::sleep(Duration::from_millis(100).min(limit));
    }
    ids.iter().try_for_each(|id| no_process(hub, id))
}

/// Refuses while the process of the intent's session lives, and when that cannot be read. A run
/// that is only marked as live counts as stopped.
pub(crate) fn no_process(hub: &Path, id: &str) -> Result<(), Refused> {
    let run = runner::load(hub, id).map_err(|m| {
        refuse(
            500,
            "runner_unavailable",
            format!("It is not known whether a session of `{id}` still runs: {m}. Nothing was deleted. Try again."),
        )
    })?;
    let Some(run) = run else { return Ok(()) };
    let now = run.session();
    if now != runner::Session::Gone {
        let mut message = format!("A session of `{id}` is still running. Nothing was deleted. Wait until it has stopped, then try again.");
        if let Some(way_out) = run.way_out(now) {
            message = format!("{message} {way_out}");
        }
        return Err(refuse(409, "session_running", message));
    }
    Ok(())
}

/// Commits every change in one worktree (when there is any) and pushes its branch. `Err` is
/// git's own text, or for a refused push its named reason.
fn commit_one(
    repo: &str,
    wt: &Path,
    branch: &str,
    message: &str,
    method: &str,
    env: &[(String, String)],
) -> Result<Value, String> {
    if !wt.is_dir() {
        return Ok(json!({"committed": null, "pushed": false, "skipped": "no worktree yet"}));
    }
    // The person asked for this commit, so the repo's hooks do not stop it.
    let committed = changes::commit_all(wt, message, true, env)?;
    let head =
        changes::push(wt, branch, env).map_err(|e| github::push_refusal(repo, &e, method))?;
    Ok(json!({"committed": committed, "pushed": true, "head": head}))
}

/// The commit message: the person's, else a WIP line naming the intent and its stage.
fn message_or_default(message: Option<&str>, id: &str, st: &Value) -> String {
    match message.map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) => m.to_owned(),
        None => format!(
            "WIP: {} ({id}, stage {})",
            st["title"].as_str().unwrap_or(id),
            intent::current(st)
        ),
    }
}

/// Commits and pushes `aidlc/<id>` in every frozen repo. `{id, paused, repos: [{name, branch,
/// committed, pushed, error?}]}`; one repo failing does not stop the others.
pub fn commit_push(
    hub: &Path,
    id: &str,
    message: Option<&str>,
    env: &[(String, String)],
) -> Result<Value, Refused> {
    let (st, repos) = targets(hub, id)?;
    let paused = stop_session(hub, id)?;
    let message = changes::with_trailers(
        &message_or_default(message, id, &st),
        id,
        intent::current(&st),
    );
    let branch = changes::branch_of(id);
    let hide = github::secrets(env);
    let method = github::method(hub);
    let mut pushed = Vec::new();
    let rows: Vec<Value> = repos
        .iter()
        .map(|(r, wt)| {
            let mut row = commit_one(&r.name, wt, &branch, &message, &method, env)
                .unwrap_or_else(|e| json!({"committed": null, "pushed": false, "error": util::mask_secrets(&e, &hide)}));
            if let Some(Value::String(head)) = row.as_object_mut().and_then(|o| o.remove("head")) {
                pushed.push((r.name.clone(), head));
            }
            row["name"] = json!(r.name);
            row["branch"] = json!(branch);
            row
        })
        .collect();
    intent::record_pushed(hub, id, &pushed).map_err(|m| refuse(500, "state_failed", m))?;
    Ok(json!({"id": id, "paused": paused, "repos": rows}))
}

/// The open PR's URL of `branch` in `slug`, if any.
fn open_pr_url(gh: &Path, env: &[(String, String)], slug: &str, branch: &str) -> Option<String> {
    let args = [
        "pr", "list", "--repo", slug, "--head", branch, "--state", "open", "--limit", "1",
        "--json", "url",
    ];
    let o = github::gh(gh, env, &args)
        .ok()
        .filter(|o| o.status.success())?;
    let v: Value = serde_json::from_slice(&o.stdout).ok()?;
    v[0]["url"].as_str().map(str::to_owned)
}

/// Commits and pushes (as `commit_push`), then opens a draft PR per repo that has none open.
/// Each row gains `pr` (the URL) and `created`.
pub fn open_pr(
    hub: &Path,
    id: &str,
    message: Option<&str>,
    gh: &Path,
    env: &[(String, String)],
) -> Result<Value, Refused> {
    let (st, repos) = targets(hub, id)?;
    let mut out = commit_push(hub, id, message, env)?;
    let hide = github::secrets(env);
    let title = format!("[WIP] {}", st["title"].as_str().unwrap_or(id));
    let body = format!(
        "Work in progress from dtech-aidlc intent `{id}`, opened from the hub board at stage `{}`, before Deploy. Not reviewed or tested by the loop yet.",
        intent::current(&st)
    );
    for row in out["repos"].as_array_mut().into_iter().flatten() {
        if row["pushed"] != true {
            continue;
        }
        let name = row["name"].as_str().unwrap_or_default().to_owned();
        let Some((repo, wt)) = repos.iter().find(|(r, _)| r.name == name) else {
            continue;
        };
        let branch = row["branch"].as_str().unwrap_or_default().to_owned();
        if let Some(url) = open_pr_url(gh, env, &repo.github, &branch) {
            row["pr"] = json!(url);
            row["created"] = json!(false);
            continue;
        }
        let base = match worktree::default_branch(wt, repo) {
            Ok(b) => b,
            Err(e) => {
                row["error"] = json!(e);
                continue;
            }
        };
        let args = [
            "pr",
            "create",
            "--repo",
            &repo.github,
            "--head",
            &branch,
            "--base",
            &base,
            "--draft",
            "--title",
            &title,
            "--body",
            &body,
        ];
        match github::gh(gh, env, &args) {
            Ok(o) if o.status.success() => {
                let url = String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .rev()
                    .find(|l| l.starts_with("https://"))
                    .unwrap_or_default()
                    .to_owned();
                row["pr"] = json!(url);
                row["created"] = json!(true);
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let line = err
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("gh pr create failed");
                row["error"] = json!(util::mask_secrets(line.trim(), &hide));
            }
            Err(e) => row["error"] = json!(util::mask_secrets(&e, &hide)),
        }
    }
    pr_status::forget(hub);
    Ok(out)
}

/// Ship the work in progress and stop: commit, push and draft PRs (as `open_pr`), then close
/// the intent with `reason`. Refuses to close when any repo failed, so no work is left behind.
pub fn ship_close(
    hub: &Path,
    id: &str,
    reason: &str,
    message: Option<&str>,
    gh: &Path,
    env: &[(String, String)],
) -> Result<Value, Refused> {
    if reason.trim().is_empty() {
        return Err(refuse(400, "reason_required", "closing needs a reason"));
    }
    let mut out = open_pr(hub, id, message, gh, env)?;
    // Without a worktree nothing was pushed: closing would leave the branch's commits here only.
    let (st, _) = targets(hub, id)?;
    let left = changes::summary(hub, &st);
    for row in out["repos"].as_array_mut().into_iter().flatten() {
        let unpushed = left
            .iter()
            .any(|s| row["name"] == s.name.as_str() && s.leaves_work());
        if row["skipped"].is_string() && unpushed {
            row["error"] =
                json!("the worktree is gone and its branch has commits that are not pushed");
        }
    }
    let failed: Vec<String> = out["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r.get("error").is_some())
        .filter_map(|r| r["name"].as_str().map(str::to_owned))
        .collect();
    if !failed.is_empty() {
        out["closed"] = json!(false);
        out["error"] = json!(format!(
            "not closed: {} failed; fix it and ship again",
            failed.join(", ")
        ));
        return Ok(out);
    }
    close(hub, id, reason)?;
    out["closed"] = json!(true);
    Ok(out)
}

/// Closes the intent from the board, stopping its session first.
pub fn close(hub: &Path, id: &str, reason: &str) -> Result<Value, Refused> {
    if reason.trim().is_empty() {
        return Err(refuse(400, "reason_required", "closing needs a reason"));
    }
    intent::state(hub, id).map_err(|m| refuse(404, "no_intent", m))?;
    stop_session(hub, id)?;
    intent::close_via(hub, "board", id, reason).map_err(|m| {
        if m.contains("already closed") {
            refuse(409, "intent_finished", m)
        } else {
            refuse(500, "close_failed", m)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub(name: &str) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-ship-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let (home, hub) = (d.join("home"), d.join("hub"));
        crate::hub::init(&home, &hub, Some("Hub")).unwrap();
        let id = intent::start(&hub, "cli", "Ship", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        (hub, id)
    }

    /// `x` at Test with a change in repo `a`, and a fake `gh` in the same folder.
    #[cfg(unix)]
    fn work(name: &str) -> (PathBuf, PathBuf) {
        let hub = intent::tests::at_build(name);
        intent::tests::set_bases(&hub);
        let wt = changes::worktree_of(&hub, "x", "a");
        std::fs::write(wt.join("new.txt"), "x").unwrap();
        let dir = hub.parent().unwrap();
        let gh = dir.join("gh");
        let script = include_str!("../../../tests/fixtures/fake-gh.sh");
        util::write_script(&gh, &script.replace("__DIR__", dir.to_str().unwrap()));
        (hub, gh)
    }

    #[cfg(unix)]
    fn assert_open_and_named(hub: &Path, out: &Value, repo: &str) {
        assert_eq!(out["closed"], false, "{out}");
        assert!(out["error"].as_str().unwrap().contains(repo), "{out}");
        assert_ne!(intent::current_of(hub, "x").unwrap(), intent::CLOSED);
    }

    #[cfg(unix)]
    #[test]
    fn ship_with_failing_push_keeps_intent_open() {
        let (hub, gh) = work("ship-push");
        let remote = hub.parent().unwrap().join("remotes/acme/a.git");
        std::fs::rename(&remote, remote.with_extension("gone")).unwrap();
        let out = ship_close(&hub, "x", "stop", None, &gh, &[]).unwrap();
        assert_open_and_named(&hub, &out, "a failed");
        std::fs::rename(remote.with_extension("gone"), &remote).unwrap();
        let out = ship_close(&hub, "x", "stop", None, &gh, &[]).unwrap();
        assert_eq!(out["closed"], true, "{out}");
        let st = intent::state(&hub, "x").unwrap();
        assert!(st["closed"].get("unpushed").is_none(), "{st}");
        let wt = changes::worktree_of(&hub, "x", "a");
        let body = changes::git(&wt, &["log", "-1", "--format=%B"], &[]).unwrap();
        assert!(
            body.contains("Dtech-Aidlc-Intent: x\nDtech-Aidlc-Stage: build"),
            "{body}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn ship_with_failing_pr_create_keeps_intent_open() {
        let (hub, gh) = work("ship-pr");
        std::fs::write(hub.parent().unwrap().join("gh.create.fail"), "").unwrap();
        let out = ship_close(&hub, "x", "stop", None, &gh, &[]).unwrap();
        assert_open_and_named(&hub, &out, "a");
        assert!(out.to_string().contains("fake: pr create failed"), "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn ship_with_missing_worktree_and_local_commits_keeps_intent_open() {
        let (hub, gh) = work("ship-gone");
        let wt = changes::worktree_of(&hub, "x", "a");
        changes::commit_all(&wt, "work", true, &[]).unwrap();
        std::fs::remove_dir_all(&wt).unwrap();
        let out = ship_close(&hub, "x", "stop", None, &gh, &[]).unwrap();
        assert_open_and_named(&hub, &out, "a failed");
    }

    // ---- Stopping several sessions ----

    #[cfg(unix)]
    mod stopping {
        use super::*;
        use crate::removal::tests::with_runner::{sessions, store_run, wait_until, Ticking};

        /// A second intent `y` with the repos of `x`.
        fn with_second(name: &str) -> PathBuf {
            let hub = intent::tests::at_build(name);
            let mut st = intent::state(&hub, "x").unwrap();
            st["id"] = json!("y");
            let dir = intent::intent_dir(&hub, "y");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("state.json"), st.to_string()).unwrap();
            hub
        }

        fn state_file(hub: &Path, id: &str) -> PathBuf {
            intent::intent_dir(hub, id).join("state.json")
        }

        fn alive(hub: &Path, id: &str) -> bool {
            runner::load(hub, id).unwrap().unwrap().has_process()
        }

        const IDS: [&str; 2] = ["x", "y"];
        const LONG: Duration = Duration::from_secs(20);

        fn owned(ids: &[&str]) -> Vec<String> {
            ids.iter().map(|i| (*i).to_owned()).collect()
        }

        fn assert_names_x(answer: Result<(), Refused>, code: &str) {
            let e = answer.unwrap_err();
            assert_eq!(e.code, code);
            assert!(e.message.contains("`x`"), "{}", e.message);
        }

        /// AC14
        #[test]
        fn two_sessions_stop_within_one_wait() {
            let hub = with_second("stop-two");
            let r = Ticking::start(sessions(&hub, &IDS, "sleep"));
            for id in IDS {
                assert_eq!(ask_to_stop(&hub, id), Ok(Asked::Paused));
            }
            wait_stopped(&hub, &owned(&IDS), LONG).unwrap();
            for id in IDS {
                assert!(!alive(&hub, id));
                assert_eq!(ask_to_stop(&hub, id), Ok(Asked::Idle));
            }
            drop(r);
        }

        /// AC42
        #[test]
        fn session_of_a_finished_intent_is_only_waited_for() {
            let hub = with_second("stop-finished");
            let r = sessions(&hub, &["x"], "sleep");
            intent::close(&hub, "x", "not needed").unwrap();
            assert_eq!(ask_to_stop(&hub, "x"), Ok(Asked::Ending));
            // Nobody ends it before the runner's next tick.
            let e = wait_stopped(&hub, &owned(&["x"]), Duration::from_millis(200));
            assert_names_x(e, "session_running");
            let r = Ticking::start(r);
            wait_stopped(&hub, &owned(&["x"]), LONG).unwrap();
            assert!(!alive(&hub, "x"));
            drop(r);
        }

        /// AC14
        #[test]
        fn process_that_ignores_the_stop_is_named() {
            let hub = with_second("stop-stubborn");
            let r = Ticking::start(sessions(&hub, &["x"], "stubborn"));
            assert_eq!(ask_to_stop(&hub, "x"), Ok(Asked::Paused));
            let e = wait_stopped(&hub, &owned(&["y", "x"]), Duration::from_secs(1));
            assert_names_x(e, "session_running");
            drop(r);
        }

        /// AC42
        #[test]
        fn unreadable_state_refuses_only_with_a_live_run() {
            let hub = with_second("stop-unreadable");
            let mut r = sessions(&hub, &["x"], "sleep");
            for id in IDS {
                std::fs::write(state_file(&hub, id), "{").unwrap();
            }
            let e = ask_to_stop(&hub, "x").unwrap_err();
            assert_eq!((e.status, e.code), (500, "runner_write_failed"));
            assert!(
                e.message.contains("`x`") && e.message.contains("state.json"),
                "{}",
                e.message
            );
            assert_eq!(ask_to_stop(&hub, "y"), Ok(Asked::Idle));
            r.shutdown();
            wait_until("the session did not end", || !alive(&hub, "x"));
        }

        /// R6: what cannot be read may be a session at work.
        #[test]
        fn run_that_cannot_be_read_does_not_count_as_stopped() {
            let hub = with_second("stop-unknown");
            let mut r = sessions(&hub, &["x"], "sleep");
            let good = store_run(&hub, "x", "{");
            let e = wait_stopped(&hub, &owned(&["y", "x"]), Duration::from_millis(300));
            assert_names_x(e, "runner_unavailable");
            store_run(&hub, "x", &good);
            assert!(alive(&hub, "x"));
            r.shutdown();
        }

        /// R6: one failed read is not the end of the wait.
        #[test]
        fn run_that_can_be_read_again_is_waited_for() {
            let hub = with_second("stop-unknown-once");
            let r = sessions(&hub, &["x"], "sleep");
            assert_eq!(ask_to_stop(&hub, "x"), Ok(Asked::Paused));
            let good = store_run(&hub, "x", "{");
            std::thread::scope(|s| {
                let ticking = s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    store_run(&hub, "x", &good);
                    Ticking::start(r)
                });
                wait_stopped(&hub, &owned(&["x"]), LONG).unwrap();
                let ticking = ticking.join().unwrap();
                assert!(!alive(&hub, "x"));
                drop(ticking);
            });
        }

        /// Without a hub nobody clears the recorded process of a session that is gone.
        #[test]
        fn dead_process_of_a_live_run_counts_as_stopped() {
            let hub = with_second("stop-nohub");
            runner::enqueue(&hub, "x", 1).unwrap();
            runner::update(&hub, "x", |r| -> Result<runner::Run, ()> {
                let mut r = r.unwrap();
                r.state = "running".into();
                r.pid = Some(1);
                Ok(r)
            })
            .unwrap()
            .unwrap();
            assert_eq!(ask_to_stop(&hub, "x"), Ok(Asked::Paused));
            wait_stopped(&hub, &owned(&["x"]), Duration::from_millis(300)).unwrap();
        }
    }

    #[test]
    fn refuses_before_design_freezes_repos() {
        let (h, id) = hub("norepos");
        let e = commit_push(&h, &id, None, &[]).unwrap_err();
        assert_eq!((e.status, e.code), (409, "no_repos"));
        let e = open_pr(&h, &id, None, Path::new("gh"), &[]).unwrap_err();
        assert_eq!(e.code, "no_repos");
    }

    #[test]
    fn close_needs_a_reason_and_closes_once() {
        let (h, id) = hub("close");
        assert_eq!(close(&h, &id, " ").unwrap_err().code, "reason_required");
        close(&h, &id, "shipped by hand").unwrap();
        assert_eq!(intent::current_of(&h, &id).unwrap(), intent::CLOSED);
        assert_eq!(close(&h, &id, "again").unwrap_err().code, "intent_finished");
        assert_eq!(
            commit_push(&h, &id, None, &[]).unwrap_err().code,
            "intent_finished"
        );
    }

    #[test]
    fn default_message_names_the_intent() {
        let st = json!({"title": "Fix it", "stages": {"plan": {"status": "approved"}, "design": {"status": "pending"}}});
        let m = message_or_default(None, "fix-it", &st);
        assert!(m.starts_with("WIP: Fix it (fix-it, stage "), "{m}");
        assert_eq!(message_or_default(Some("  mine "), "x", &st), "mine");
    }

    #[test]
    fn commit_one_commits_and_pushes_to_a_bare_remote() {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-ship-git-{}", util::uniq()));
        let (remote, wt) = (d.join("remote.git"), d.join("wt"));
        std::fs::create_dir_all(&wt).unwrap();
        let sh = |dir: &Path, args: &[&str]| changes::git(dir, args, &[]).unwrap();
        sh(&d, &["init", "--bare", "-q", remote.to_str().unwrap()]);
        sh(&wt, &["init", "-q"]);
        sh(&wt, &["remote", "add", "origin", remote.to_str().unwrap()]);
        std::fs::write(wt.join("a.txt"), "one").unwrap();
        let r = commit_one("a", &wt, "aidlc/x", "WIP one", "A", &[]).unwrap();
        assert_eq!(r["pushed"], true);
        let sha = r["committed"].as_str().unwrap().to_owned();
        assert_eq!(sh(&remote, &["rev-parse", "refs/heads/aidlc/x"]), sha);
        // Nothing changed: no commit, still pushed.
        let r = commit_one("a", &wt, "aidlc/x", "WIP two", "A", &[]).unwrap();
        assert_eq!(
            (r["committed"].clone(), r["pushed"].clone()),
            (Value::Null, json!(true))
        );
        let r = commit_one("a", &d.join("missing"), "aidlc/x", "m", "A", &[]).unwrap();
        assert_eq!(r["skipped"], "no worktree yet");
    }
}

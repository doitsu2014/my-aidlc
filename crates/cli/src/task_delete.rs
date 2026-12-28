//! `task delete`: shows what deleting a task does, and deletes it with the codes of what was
//! shown. The rules are in `dtech_aidlc_core::task_deletion`.

use crate::settings::{self, Fail};
use crate::Args;
use dtech_aidlc_core::audit::Via;
use dtech_aidlc_core::task_deletion::{self, Confirmed, Refusal};
use serde_json::Value;
use std::path::PathBuf;
use std::process::ExitCode;

/// The command after `task delete`. `hub` finds the hub and runs only for a person.
pub fn command(a: &Args, hub: impl FnOnce() -> Result<PathBuf, String>) -> ExitCode {
    match run(a, hub) {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(Stop::Failed(out)) => {
            println!("{out}");
            ExitCode::FAILURE
        }
        Err(Stop::Said(Fail::Usage(m))) => {
            eprintln!("dtech-aidlc: {m}");
            ExitCode::from(2)
        }
        Err(Stop::Said(Fail::Refused(m))) => {
            eprintln!("dtech-aidlc: {m}");
            ExitCode::FAILURE
        }
        Err(Stop::Said(Fail::Incomplete(v))) => {
            println!("{}", pretty(&v));
            ExitCode::FAILURE
        }
    }
}

/// Why the command does not exit with 0.
enum Stop {
    /// The answer, for stdout.
    Failed(String),
    /// A message, for stderr.
    Said(Fail),
}

impl From<Fail> for Stop {
    fn from(e: Fail) -> Stop {
        Stop::Said(e)
    }
}

fn usage(message: &str) -> Stop {
    Stop::Said(Fail::Usage(format!(
        "{message}\nRun `dtech-aidlc help` for usage."
    )))
}

fn run(a: &Args, hub: impl FnOnce() -> Result<PathBuf, String>) -> Result<String, Stop> {
    // Before anything is read. It cannot be undone, and a project installed by an older version
    // has no deny rule for it.
    if settings::agent_session() {
        return Err(Fail::Refused(
            "only a person can delete tasks, and this is an agent session. Run it in a plain terminal, or use Delete on the task's page.".into(),
        )
        .into());
    }
    a.only(&["--confirm", "--discard-unsaved"])
        .map_err(Fail::Usage)?;
    let [_, _, id] = a.pos.as_slice() else {
        return Err(usage("task delete needs one task id"));
    };
    let losses = a.flag("--discard-unsaved");
    let Some(plan) = a.flag("--confirm") else {
        if losses.is_some() {
            return Err(usage("--discard-unsaved needs --confirm"));
        }
        let plan = task_deletion::plan(&hub().map_err(Fail::Refused)?, id)
            .map_err(|e| Fail::Refused(e.message))?;
        return Ok(if a.json {
            pretty(&plan)
        } else {
            plan_text(&plan)
        });
    };
    let hub = hub().map_err(Fail::Refused)?;
    if !a.json {
        eprintln!("Stopping running sessions and checking the worktrees. This can take some time.");
    }
    match task_deletion::delete(&hub, id, Via::Cli, Confirmed { plan, losses }) {
        Ok(done) => {
            let out = if a.json {
                pretty(&done)
            } else {
                done_text(&done)
            };
            if done["deleted"] == true {
                Ok(out)
            } else {
                Err(Stop::Failed(out))
            }
        }
        Err(refusal) if a.json => Err(Stop::Failed(pretty(&refusal.to_json()))),
        Err(refusal) => Err(Stop::Failed(refusal_text(id, &refusal))),
    }
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).expect("json")
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn next_command(id: &str, plan: &Value, losses: Option<&str>) -> String {
    let losses = losses.map_or(String::new(), |code| format!(" --discard-unsaved {code}"));
    format!(
        "  dtech-aidlc task delete {id} --confirm {}{losses}",
        text(&plan["plan"])
    )
}

/// The first form of the command.
fn plan_text(plan: &Value) -> String {
    let mut out = description(plan);
    if let Some(why) = plan["refused"]["message"].as_str() {
        out.push(format!("It cannot be deleted now: {why}"));
        out.push("Nothing was deleted.".into());
        return out.join("\n");
    }
    let has_losses = rows(&plan["intents"]).any(|i| rows(&i["losses"]).next().is_some());
    if has_losses {
        out.push("Unsaved work was found. The next command lists it and asks once more.".into());
    }
    out.push("Nothing was deleted. To delete the task, run:".into());
    out.push(next_command(text(&plan["id"]), plan, None));
    out.join("\n")
}

/// What deleting the task does, by intent.
fn description(plan: &Value) -> Vec<String> {
    let mut out = vec![format!("{}: {}", text(&plan["id"]), text(&plan["title"]))];
    for i in rows(&plan["intents"]) {
        let title = i["title"].as_str().unwrap_or("its state cannot be read");
        let stage = i["stage"].as_str();
        let stage = stage.map_or(String::new(), |s| format!(" ({s})"));
        out.push(format!("{}: {title}{stage}", text(&i["id"])));
        if i["will_close"] == true {
            out.push("  closes the intent".into());
        }
        if i["session"] == true {
            out.push("  stops its running session".into());
        }
        if i["unfinished"] == true {
            out.push("  deletes what an earlier deletion left of its worktrees".into());
        }
        let mut has_worktrees = false;
        for t in rows(&i["worktrees"]) {
            has_worktrees = true;
            let (repo, path) = (text(&t["repo"]), text(&t["path"]));
            out.push(format!("  deletes the worktree of {repo}: {path}"));
            match t["ignored"].is_array() {
                true => {
                    let ignored = rows(&t["ignored"]);
                    out.extend(ignored.map(|p| format!("    git-ignored: {}", text(p))));
                }
                false => out.push("    Its git-ignored files cannot be listed.".into()),
            }
            match t["ignored_more"].as_u64() {
                None | Some(0) => {}
                Some(1) => out.push("    and 1 more folder".into()),
                Some(n) => out.push(format!("    and {n} more folders")),
            }
        }
        if !has_worktrees && i["unfinished"] != true {
            out.push("  no worktrees".into());
        }
    }
    if plan["images"].as_u64().unwrap_or(0) > 0 || plan["transcripts"].as_u64().unwrap_or(0) > 0 {
        out.push(format!(
            "Images of the task: {}. They are deleted, with the Claude Code transcripts of the {} sessions that could read them.",
            plan["images"], plan["transcripts"]
        ));
    }
    out.push(
        "Kept: the intents and their files, their branches and pull requests, their telemetry. Intents whose worktrees are deleted leave the Monitor list."
            .into(),
    );
    out
}

/// The unsaved work, by worktree.
fn losses_text(plan: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for i in rows(&plan["intents"]) {
        for l in rows(&i["losses"]) {
            let (repo, path) = (text(&l["repo"]), text(&l["path"]));
            out.push(format!("{}, {repo}: {path}", text(&i["id"])));
            for r in rows(&l["unlistable"]) {
                out.push(format!("  warning: {}", reason_text(r)));
            }
            let files = rows(&l["files"]).map(|f| format!("  file: {}", text(f)));
            out.extend(files);
            for h in rows(&l["hidden_files"]) {
                let (path, mark) = (text(&h["path"]), text(&h["mark"]));
                out.push(format!("  file: {path} (hidden from git status: {mark})"));
            }
            let commits = rows(&l["commits"]);
            out.extend(commits.map(|c| format!("  commit on no branch: {}", text(c))));
            if let Some(more @ 1..) = l["more"].as_u64() {
                out.push(format!("  and {more} more"));
            }
        }
    }
    out
}

/// Why the loss in a worktree cannot be listed completely.
fn reason_text(r: &Value) -> String {
    let (path, note) = (text(&r["path"]), text(&r["note"]));
    let note = match note {
        "" => String::new(),
        note => format!(" ({note})"),
    };
    match text(&r["reason"]) {
        "locked" => format!("it is locked in git{note}. It can hold more work than is listed here."),
        "nested_worktree" => {
            format!("another git worktree is inside it: {path}{note}. It is deleted too and can hold more work.")
        }
        "submodule" if path.is_empty() => "it had a submodule that was removed or deinitialised; its commits are in the worktree's git folder and are deleted.".into(),
        "submodule" => format!("it has a submodule: {path}. Its own commits can be lost."),
        "git_repository" => format!("another git repository is inside it: {path}. Its commits, branches and files are not listed."),
        "not_a_worktree" => "it is not a git worktree of this repo. What will be lost cannot be listed: look at the folder.".into(),
        "clone_unreadable" => "git cannot read its clone. What will be lost cannot be listed: look at the folder.".into(),
        "link_or_file" => "it is a link or a file. Only that is deleted; the target of a link stays.".into(),
        "unreadable_entry" => format!("this cannot be read: {path}"),
        _ => format!("git failed{note}. What will be lost cannot be listed: look at the folder."),
    }
}

fn refusal_text(id: &str, refusal: &Refusal) -> String {
    let mut out = vec![refusal.message()];
    match refusal {
        Refusal::PlanChanged { plan, .. } => out.push(plan_text(plan)),
        Refusal::UnsavedWork {
            plan, losses_code, ..
        } => {
            out.extend(losses_text(plan));
            out.push("To delete the task and lose this work, run:".into());
            out.push(next_command(id, plan, Some(losses_code)));
        }
        Refusal::Other { .. } => {}
    }
    out.join("\n")
}

fn done_text(v: &Value) -> String {
    let id = text(&v["id"]);
    let mut out = vec![match v["deleted"] == true {
        true => format!("{id}: deleted"),
        false => format!("{id}: not deleted completely. The task stays."),
    }];
    let closed = rows(&v["closed"]).map(|i| format!("  closed: {}", text(i)));
    out.extend(closed);
    for i in rows(&v["intents"]) {
        for r in rows(&i["repos"]).filter(|r| r["removed"] == true) {
            let (intent, repo) = (text(&i["id"]), text(&r["name"]));
            out.push(format!("  deleted the worktree of {repo} in {intent}"));
        }
        let errors = rows(&i["repos"]).chain([i]);
        out.extend(errors.filter_map(|r| Some(format!("  {}", r["error"].as_str()?))));
    }
    let warnings = rows(&v["warnings"]).map(|w| format!("  warning: {}", text(w)));
    out.extend(warnings);
    out.extend(v["error"].as_str().map(|e| format!("  {e}")));
    out.join("\n")
}

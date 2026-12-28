//! The one situation an intent is in (spec D5): what happened, in a fixed order, computed here
//! only. The board row, the intent page and the CLI all show this.

use crate::pr_status::{self, Ci};
use serde_json::{json, Value};

/// The kinds in the order they are tested; the first that fits wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ClosedNoPr,
    Closed,
    CiFailedAfterMerge,
    FinishedNoPr,
    Finished,
    ExtensionsInvalid,
    Running,
    WaitingAnswers,
    PushRefusedWorkflow,
    PushFailed,
    CommitFailed,
    ReposChange,
    TimedOut,
    Interrupted,
    SessionEnded,
    Blocked,
    Paused,
    SentBack,
    Queued,
    CiFailed,
    CiPending,
    CiUnknown,
    NoPr,
    DecideInTerminal,
    WaitingApproval,
    InReview,
    NotStarted,
}

impl Kind {
    pub const ALL: [Kind; 27] = [
        Kind::ClosedNoPr,
        Kind::Closed,
        Kind::CiFailedAfterMerge,
        Kind::FinishedNoPr,
        Kind::Finished,
        Kind::ExtensionsInvalid,
        Kind::Running,
        Kind::WaitingAnswers,
        Kind::PushRefusedWorkflow,
        Kind::PushFailed,
        Kind::CommitFailed,
        Kind::ReposChange,
        Kind::TimedOut,
        Kind::Interrupted,
        Kind::SessionEnded,
        Kind::Blocked,
        Kind::Paused,
        Kind::SentBack,
        Kind::Queued,
        Kind::CiFailed,
        Kind::CiPending,
        Kind::CiUnknown,
        Kind::NoPr,
        Kind::DecideInTerminal,
        Kind::WaitingApproval,
        Kind::InReview,
        Kind::NotStarted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ClosedNoPr => "closed_no_pr",
            Kind::Closed => "closed",
            Kind::CiFailedAfterMerge => "ci_failed_after_merge",
            Kind::FinishedNoPr => "finished_no_pr",
            Kind::Finished => "finished",
            Kind::ExtensionsInvalid => "extensions_invalid",
            Kind::Running => "running",
            Kind::WaitingAnswers => "waiting_answers",
            Kind::PushRefusedWorkflow => "push_refused_workflow",
            Kind::PushFailed => "push_failed",
            Kind::CommitFailed => "commit_failed",
            Kind::ReposChange => "repos_change",
            Kind::TimedOut => "timed_out",
            Kind::Interrupted => "interrupted",
            Kind::SessionEnded => "session_ended",
            Kind::Blocked => "blocked",
            Kind::Paused => "paused",
            Kind::SentBack => "sent_back",
            Kind::Queued => "queued",
            Kind::CiFailed => "ci_failed",
            Kind::CiPending => "ci_pending",
            Kind::CiUnknown => "ci_unknown",
            Kind::NoPr => "no_pr",
            Kind::DecideInTerminal => "decide_in_terminal",
            Kind::WaitingApproval => "waiting_approval",
            Kind::InReview => "in_review",
            Kind::NotStarted => "not_started",
        }
    }
}

/// Whether the detail's repo rows carry what GitHub said (`pr_status::attach`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prs {
    Read,
    /// A board row: a missing PR then never means "no PR", and the CI comes from the runner's
    /// stored reason.
    NotRead,
}

/// Computes the situation of `detail` (after `pr_status::attach`) and adds it as `situation`.
pub fn attach(detail: &mut Value) {
    detail["situation"] = of(detail, Prs::Read);
}

/// `{kind, stage}` of an intent's detail or status.
pub fn of(detail: &Value, prs: Prs) -> Value {
    json!({"kind": kind(detail, prs).as_str(), "stage": detail["stage"]})
}

fn kind(d: &Value, prs: Prs) -> Kind {
    let read = prs == Prs::Read;
    let repos: Vec<&Value> = d["repos"].as_array().into_iter().flatten().collect();
    let stage = d["stage"].as_str().unwrap_or_default();
    let row = d["stages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["stage"] == stage)
        .unwrap_or(&Value::Null);
    let runner = d["runner"]["state"].as_str().unwrap_or_default();
    let reason = d["runner"]["reason"].as_str().unwrap_or_default();
    let merged = |r: &Value| r["pr"]["state"] == "merged";
    // GitHub was read, answered, and knows no PR for commits that are not on the default branch.
    let no_pr = |r: &Value| {
        read && r["pr_error"].is_null()
            && r["pr"].is_null()
            && r["ahead"].as_u64().is_some_and(|n| n > 0)
    };

    if stage == "closed" {
        let left = |r: &&Value| {
            d["closed"]["unpushed"]
                .as_array()
                .is_some_and(|names| names.contains(&r["name"]))
        };
        let unshipped = repos.iter().any(|r| !merged(r) && (left(r) || no_pr(r)));
        return if unshipped {
            Kind::ClosedNoPr
        } else {
            Kind::Closed
        };
    }
    let ready = row["status"] == "ready";
    let deploy_ready = stage == "deploy" && ready;
    let stopped = matches!(runner, "blocked" | "needs_input" | "paused");
    let shipped = deploy_ready || matches!(stage, "maintain" | "done");
    if read && shipped && !stopped && repos.iter().any(|r| merged(r) && r["ci"] == "fail") {
        return Kind::CiFailedAfterMerge;
    }
    if stage == "done" {
        return if repos.iter().any(|r| no_pr(r)) {
            Kind::FinishedNoPr
        } else {
            Kind::Finished
        };
    }
    if d["extension_error"].is_string() {
        return Kind::ExtensionsInvalid;
    }
    let asked = d["pending_questions"] == true;
    match runner {
        "running" => return Kind::Running,
        "needs_input" => return Kind::WaitingAnswers,
        "blocked" if asked => return Kind::WaitingAnswers,
        "blocked" => return blocked(d["runner"]["block"]["kind"].as_str().unwrap_or_default()),
        "paused" => return Kind::Paused,
        _ => {}
    }
    if row["status"] == "pending" && matches!(runner, "" | "queued") && sent_back(d, stage) {
        return Kind::SentBack;
    }
    if runner == "queued" {
        return Kind::Queued;
    }
    if deploy_ready {
        if let Some(k) = deploy(&repos, reason, read, no_pr) {
            return k;
        }
    }
    if ready {
        let escalated = runner == "awaiting_approval" && reason == crate::runner::NO_DECISION;
        return if row["policy"] == "human" || escalated {
            Kind::WaitingApproval
        } else if runner == "awaiting_approval" {
            Kind::DecideInTerminal
        } else {
            Kind::InReview
        };
    }
    // The runner queues a managed stage on its next tick.
    if runner.is_empty() {
        Kind::NotStarted
    } else {
        Kind::Queued
    }
}

fn blocked(kind: &str) -> Kind {
    match kind {
        "push_workflow_login" | "push_workflow_token" => Kind::PushRefusedWorkflow,
        "push_failed" => Kind::PushFailed,
        "commit_failed" => Kind::CommitFailed,
        "repos_change" => Kind::ReposChange,
        "stage_timeout" => Kind::TimedOut,
        "stopped" | "restarted" => Kind::Interrupted,
        "session_exit" => Kind::SessionEnded,
        _ => Kind::Blocked,
    }
}

/// The CI and PR of a ready Deploy; `None` when nothing stands between it and the decision.
fn deploy(
    repos: &[&Value],
    reason: &str,
    read: bool,
    no_pr: impl Fn(&Value) -> bool,
) -> Option<Kind> {
    let (failed, pending) = if read {
        let ci = pr_status::rollup(&json!(repos));
        (ci == Ci::Fail, ci == Ci::Pending)
    } else {
        (
            reason.starts_with(crate::runner::CI_FAILED_PREFIX),
            reason.starts_with(crate::runner::CI_PENDING_PREFIX),
        )
    };
    if failed {
        return Some(Kind::CiFailed);
    }
    if pending {
        return Some(Kind::CiPending);
    }
    // A repo git could not count may have commits.
    if read
        && repos
            .iter()
            .any(|r| !r["pr_error"].is_null() && r["ahead"] != 0)
    {
        return Some(Kind::CiUnknown);
    }
    repos.iter().any(|r| no_pr(r)).then_some(Kind::NoPr)
}

/// The stage was returned after its last report.
fn sent_back(d: &Value, stage: &str) -> bool {
    d["history"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|e| e["stage"] == stage)
        .find_map(|e| match e["action"].as_str() {
            Some("back" | "reject") => Some(true),
            Some("report" | "edit") => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An intent at `stage` with that stage's `status`, one repo row and a runner.
    fn at(stage: &str, status: &str, runner: Value, repo: Value) -> Value {
        json!({"stage": stage, "stages": [{"stage": stage, "status": status, "policy": "human"}],
               "runner": runner, "repos": [repo], "history": []})
    }

    fn run(state: &str) -> Value {
        json!({ "state": state })
    }

    fn block(kind: &str) -> Value {
        json!({"state": "blocked", "block": {"kind": kind}})
    }

    fn repo(pr: Value, ci: Value, error: Value, ahead: u64) -> Value {
        json!({"name": "api", "pr": pr, "ci": ci, "pr_error": error, "ahead": ahead, "unpushed": 0})
    }

    fn quiet() -> Value {
        repo(Value::Null, Value::Null, Value::Null, 0)
    }

    fn pr(state: &str, ci: &str) -> Value {
        repo(json!({ "state": state }), json!(ci), Value::Null, 2)
    }

    fn with(mut d: Value, key: &str, v: Value) -> Value {
        d[key] = v;
        d
    }

    #[test]
    fn of_every_row_and_overlap_picks_the_first_match() {
        let none = repo(Value::Null, Value::Null, Value::Null, 2);
        let unknown = repo(Value::Null, Value::Null, json!("gh failed"), 2);
        let wait = || run("awaiting_approval");
        let delegated = |runner: Value| {
            let mut d = at("test", "ready", runner, quiet());
            d["stages"][0]["policy"] = json!("delegated");
            d
        };
        let back =
            json!([{"stage": "build", "action": "report"}, {"stage": "build", "action": "back"}]);
        let closed = |unpushed: Value, r: Value| {
            with(
                at("closed", "", run("done"), r),
                "closed",
                json!({"unpushed": unpushed}),
            )
        };
        let cases = [
            ("closed_no_pr", closed(json!(["api"]), quiet())),
            ("closed_no_pr", closed(json!([]), none.clone())),
            ("closed", closed(json!([]), unknown.clone())),
            ("closed", closed(json!(["api"]), pr("merged", "pass"))),
            (
                "ci_failed_after_merge",
                at("maintain", "pending", run("running"), pr("merged", "fail")),
            ),
            (
                "ci_failed_after_merge",
                at("deploy", "ready", wait(), pr("merged", "fail")),
            ),
            (
                "ci_failed_after_merge",
                at("done", "", run("done"), pr("merged", "fail")),
            ),
            ("finished_no_pr", at("done", "", run("done"), none.clone())),
            ("finished", at("done", "", run("done"), unknown.clone())),
            ("finished", at("done", "", run("done"), quiet())),
            (
                "extensions_invalid",
                with(
                    at("build", "pending", run("blocked"), quiet()),
                    "extension_error",
                    json!("bad"),
                ),
            ),
            ("running", at("build", "pending", run("running"), quiet())),
            (
                "waiting_answers",
                at("build", "pending", run("needs_input"), quiet()),
            ),
            (
                "waiting_answers",
                with(
                    at("build", "pending", block("session_exit"), quiet()),
                    "pending_questions",
                    json!(true),
                ),
            ),
            // Questions of a paused run wait for Resume.
            (
                "paused",
                with(
                    at("build", "pending", run("paused"), quiet()),
                    "pending_questions",
                    json!(true),
                ),
            ),
            (
                "push_refused_workflow",
                at(
                    "deploy",
                    "pending",
                    block("push_workflow_login"),
                    none.clone(),
                ),
            ),
            (
                "push_refused_workflow",
                at(
                    "deploy",
                    "pending",
                    block("push_workflow_token"),
                    none.clone(),
                ),
            ),
            (
                "push_failed",
                at("deploy", "pending", block("push_failed"), none.clone()),
            ),
            (
                "commit_failed",
                at("build", "pending", block("commit_failed"), quiet()),
            ),
            (
                "repos_change",
                at("build", "pending", block("repos_change"), quiet()),
            ),
            (
                "timed_out",
                at("build", "pending", block("stage_timeout"), quiet()),
            ),
            (
                "interrupted",
                at("build", "pending", block("stopped"), quiet()),
            ),
            (
                "interrupted",
                at("build", "pending", block("restarted"), quiet()),
            ),
            (
                "session_ended",
                at("build", "pending", block("session_exit"), quiet()),
            ),
            // A block comes before a merged PR whose CI fails.
            (
                "session_ended",
                at(
                    "maintain",
                    "pending",
                    block("session_exit"),
                    pr("merged", "fail"),
                ),
            ),
            ("blocked", at("build", "pending", block("other"), quiet())),
            ("paused", at("build", "pending", run("paused"), quiet())),
            (
                "sent_back",
                with(
                    at("build", "pending", run("queued"), quiet()),
                    "history",
                    back.clone(),
                ),
            ),
            (
                "sent_back",
                with(
                    at("build", "pending", Value::Null, quiet()),
                    "history",
                    back.clone(),
                ),
            ),
            ("queued", at("build", "pending", run("queued"), quiet())),
            (
                "queued",
                with(
                    at("test", "pending", run("queued"), quiet()),
                    "history",
                    back,
                ),
            ),
            (
                "ci_failed",
                at("deploy", "ready", wait(), pr("open", "fail")),
            ),
            (
                "ci_pending",
                at("deploy", "ready", wait(), pr("open", "pending")),
            ),
            ("ci_unknown", at("deploy", "ready", wait(), unknown)),
            ("no_pr", at("deploy", "ready", wait(), none.clone())),
            ("decide_in_terminal", delegated(wait())),
            (
                "waiting_approval",
                delegated(
                    json!({"state": "awaiting_approval", "reason": crate::runner::NO_DECISION}),
                ),
            ),
            (
                "waiting_approval",
                at("deploy", "ready", wait(), pr("open", "pass")),
            ),
            ("in_review", delegated(Value::Null)),
            ("not_started", at("plan", "pending", Value::Null, quiet())),
        ];
        for (want, d) in &cases {
            assert_eq!(of(d, Prs::Read)["kind"], *want, "{d}");
        }
        for k in Kind::ALL {
            assert!(
                cases.iter().any(|(c, _)| *c == k.as_str()),
                "no case for {k:?}"
            );
        }
    }

    /// Without a PR read, nothing is said about a missing PR; the CI is the runner's last word.
    #[test]
    fn of_not_read_uses_the_runner_reason_and_never_no_pr() {
        let none = repo(Value::Null, Value::Null, Value::Null, 2);
        let kind = |d: &Value| of(d, Prs::NotRead)["kind"].clone();
        let reason = |ci: &str| {
            let rows = json!([{"name": "api", "ci": ci}]);
            json!({"state": "awaiting_approval", "reason": crate::runner::ci_reason(&rows)})
        };
        assert_eq!(
            kind(&at("deploy", "ready", reason("fail"), none.clone())),
            "ci_failed"
        );
        assert_eq!(
            kind(&at("deploy", "ready", reason("pending"), none.clone())),
            "ci_pending"
        );
        assert_eq!(
            kind(&at("deploy", "ready", reason("pass"), none.clone())),
            "waiting_approval"
        );
        assert_eq!(kind(&at("done", "", run("done"), none.clone())), "finished");
        assert_eq!(kind(&at("closed", "", run("done"), none.clone())), "closed");
        let left = with(
            at("closed", "", run("done"), none),
            "closed",
            json!({"unpushed": ["api"]}),
        );
        assert_eq!(kind(&left), "closed_no_pr");
    }
}

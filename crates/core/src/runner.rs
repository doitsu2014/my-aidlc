//! Hub runner state (spec D1): one row per intent in the machine database (`db`), table
//! `runner(hub, intent, json)`, and the pure decision table (spec D3). No process is spawned
//! here; the runner loop (`runner_loop`) acts on [`decide`]. An intent with no runner state is
//! not managed. Run logs (`runs/`) stay files.

use crate::update::hold;
use crate::{db, github, intent, session_live, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;

/// How a spawned session is recognised later. A part that could not be read is `None`, and that
/// never matches anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Ident {
    /// What `process::look` calls the birth of the process. Not recorded up to 2.36.1.
    pub born: Option<String>,
    pub shown: Option<Shown>,
}

/// What `ps` showed: start time (`lstart`) and the first command token. Versions up to 2.36.1 know
/// only this. On Linux the start time changes when the clock is set.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub start: String,
    pub argv0: String,
}

impl Ident {
    /// `start` and `argv0` stay beside `born`, where older versions read them.
    fn to_json(&self) -> Value {
        let shown = self.shown.as_ref();
        json!({"born": self.born, "start": shown.map(|s| &s.start), "argv0": shown.map(|s| &s.argv0)})
    }

    /// `None` when nothing is recorded. Half of what `ps` showed counts as nothing.
    fn from_json(v: &Value) -> Option<Ident> {
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        let shown = text("start")
            .zip(text("argv0"))
            .map(|(start, argv0)| Shown { start, argv0 });
        let born = text("born");
        (born.is_some() || shown.is_some()).then_some(Ident { born, shown })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub state: String,
    pub stage: String,
    pub queued_at: i64,
    pub started_at: Option<i64>,
    pub pid: Option<u32>,
    pub spawns: u32,
    pub retries: u32,
    pub reason: Option<String>,
    pub log: Option<String>,
    pub exit: Option<i32>,
    /// The `stage_timeout` in force when the session was spawned (spec D2).
    pub timeout_ms: Option<i64>,
    /// Recorded right after spawn; `None` for P2b entries.
    pub ident: Option<Ident>,
    /// Per stage: `{profile, model, model_source, at, agent, stage_agent}` (P2c D4): the main
    /// session's model and agent, and `{agent, model, model_source}` of the stage agent it runs.
    pub ai: serde_json::Map<String, Value>,
    /// The Claude Code session id of the last spawn (`claude --session-id`), for its usage.
    pub session: Option<String>,
}

impl Run {
    pub fn to_json(&self) -> Value {
        json!({"state": self.state, "stage": self.stage, "queued_at": self.queued_at, "started_at": self.started_at,
               "pid": self.pid, "spawns": self.spawns, "retries": self.retries, "reason": self.reason,
               "log": self.log, "exit": self.exit, "timeout_ms": self.timeout_ms,
               "ident": self.ident.as_ref().map(Ident::to_json), "ai": self.ai,
               "session": self.session})
    }

    pub fn from_json(v: &Value) -> Result<Run, String> {
        let bad = || "not a valid runner state".to_owned();
        let s = |k: &str| v[k].as_str().map(str::to_owned);
        let n = |k: &str| v[k].as_u64().and_then(|n| u32::try_from(n).ok());
        Ok(Run {
            state: s("state").ok_or_else(bad)?,
            stage: s("stage").ok_or_else(bad)?,
            queued_at: v["queued_at"].as_i64().ok_or_else(bad)?,
            started_at: v["started_at"].as_i64(),
            pid: n("pid"),
            spawns: n("spawns").unwrap_or(0),
            retries: n("retries").unwrap_or(0),
            reason: s("reason"),
            log: s("log"),
            exit: v["exit"].as_i64().and_then(|n| i32::try_from(n).ok()),
            timeout_ms: v["timeout_ms"].as_i64(),
            ident: Ident::from_json(&v["ident"]),
            ai: v["ai"].as_object().cloned().unwrap_or_default(),
            session: s("session"),
        })
    }

    /// Whether a session of this run may still work: it runs, or a person paused it and the
    /// runner has not stopped it yet.
    pub fn is_live(&self) -> bool {
        self.state == "running" || (self.state == "paused" && self.pid.is_some())
    }
}

/// What is known about the recorded process of a session.
#[derive(Clone, Copy, Debug, PartialEq)]
// Without a runner there is no session, so only `Gone` is made.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum Session {
    Runs,
    /// A process has its number, and nothing says whether it is the session.
    Unknown,
    Gone,
}

impl Run {
    /// Asks the system about the recorded process, whatever the state says. The answer can change
    /// from one call to the next.
    pub(crate) fn session(&self) -> Session {
        #[cfg(unix)]
        return crate::runner_loop::session(self);
        #[cfg(not(unix))]
        Session::Gone
    }

    /// Whether the recorded process of the session may still run. Only a sure end is an end,
    /// because worktrees are deleted after it.
    pub(crate) fn has_process(&self) -> bool {
        self.session() != Session::Gone
    }

    /// What a person can do when [`Run::session`] answered `now`; `None` when that is known.
    pub(crate) fn way_out(&self, now: Session) -> Option<String> {
        let pid = self.pid.filter(|_| now == Session::Unknown)?;
        Some(format!("Process {pid} has the number of that session, but the hub cannot tell whether it is the session. Look at it with `ps -fp {pid}`. If it is the session, wait or stop it. If it is another program, restart that program so that it gets another number. Then try again."))
    }

    /// Whether a session may still work in the intent's worktrees.
    pub(crate) fn may_work(&self) -> bool {
        self.is_live() || self.has_process()
    }
}

/// HTTP status and error code, as the board routes return them.
pub type Error = (u16, &'static str);

#[derive(Debug, PartialEq)]
pub enum Next {
    Stay,
    Queue,
    Await(Option<String>),
    Block(String),
    Done(Option<String>),
    Spawn,
    KillBlock(String),
    StageMoved,
    /// The session asked a person questions (`ask`) and stopped: wait in `needs_input`.
    Input(String),
}

/// What changed while the session ran, besides the intent's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Signal {
    None,
    /// `repos-change.md` changed after the session started.
    ReposChange,
    /// The session asked questions (`questions.json`) after it started.
    Asked,
}

/// Why a ready stage waits on a person after the loop's own review made no decision.
pub const NO_DECISION: &str = "the delegated review made no decision; approve or reject it here";

const WRITE_FAILED: Error = (500, "runner_write_failed");

/// Reason prefixes the runner writes when it blocks a run, read by [`BlockKind::classify`].
/// `decide` writes the first three in its own `format!`s (left as they are); the classify test
/// feeds it `decide`'s real output, so a changed text fails there. `runner_loop` writes the
/// last two through the public constants.
const STAGE_TIMEOUT_PREFIX: &str = "stage_timeout ";
const SESSION_EXIT_PREFIX: &str = "session exited ";
const REPOS_CHANGE_PREFIX: &str = "Build needs a different repo set";
const STOPPED_PREFIX: &str = "stopped: ";
/// The reason of a run stopped because the app exited (`runner_loop::Runner::shutdown`).
pub const STOPPED_APP_EXITED: &str = "stopped: dtech-aidlc-web exited";
/// The start of the reason of a run found running after a restart (`Runner::recover`).
pub const RESTARTED_PREFIX: &str = "app serve restarted while ";

/// Why a run is blocked, read from its reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// The session ran past `stage_timeout`; holds the limit as written (`30m`).
    StageTimeout(String),
    SessionExit,
    ReposChange,
    Stopped,
    Restarted,
    /// GitHub refused the push for the missing `workflow` permission (method A, method B).
    PushWorkflowLogin,
    PushWorkflowToken,
    /// Any other push failure before Deploy.
    PushFailed,
    /// The stage's report could not commit its changes (see [`block_info`]).
    CommitFailed,
    Other,
}

impl BlockKind {
    pub fn classify(reason: &str) -> BlockKind {
        if let Some(rest) = reason.strip_prefix(STAGE_TIMEOUT_PREFIX) {
            let limit = rest.split(' ').next().unwrap_or_default();
            return BlockKind::StageTimeout(limit.to_owned());
        }
        if reason.starts_with(SESSION_EXIT_PREFIX) {
            BlockKind::SessionExit
        } else if reason.starts_with(REPOS_CHANGE_PREFIX) {
            BlockKind::ReposChange
        } else if reason.starts_with(STOPPED_PREFIX) {
            BlockKind::Stopped
        } else if reason.starts_with(RESTARTED_PREFIX) {
            BlockKind::Restarted
        } else if reason.starts_with(github::PUSH_WORKFLOW_LOGIN) {
            BlockKind::PushWorkflowLogin
        } else if reason.starts_with(github::PUSH_WORKFLOW_TOKEN) {
            BlockKind::PushWorkflowToken
        } else if reason.starts_with(github::PUSH_FAILED) {
            BlockKind::PushFailed
        } else {
            BlockKind::Other
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            BlockKind::StageTimeout(_) => "stage_timeout",
            BlockKind::SessionExit => "session_exit",
            BlockKind::ReposChange => "repos_change",
            BlockKind::Stopped => "stopped",
            BlockKind::Restarted => "restarted",
            BlockKind::PushWorkflowLogin => "push_workflow_login",
            BlockKind::PushWorkflowToken => "push_workflow_token",
            BlockKind::PushFailed => "push_failed",
            BlockKind::CommitFailed => "commit_failed",
            BlockKind::Other => "other",
        }
    }
}

/// The facts behind a blocked run, for the board's explanation (spec R5); null unless `run` is
/// blocked. `count`/`last_at` come from the `blocked` history entries of the run's stage; blocks
/// from before those entries existed fall back to the timeout's end for a stage timeout.
pub fn block_info(st: &Value, run: &Run) -> Value {
    if run.state != "blocked" {
        return Value::Null;
    }
    let reason = run.reason.as_deref().unwrap_or_default();
    let mut kind = BlockKind::classify(reason);
    let mut detail = match kind {
        BlockKind::PushWorkflowLogin | BlockKind::PushWorkflowToken | BlockKind::PushFailed => {
            reason
                .split_once(": ")
                .and_then(|(_, rest)| rest.split_once(": "))
        }
        _ => None,
    };
    // A session that ended without a report because the report could not commit: say that.
    if matches!(
        kind,
        BlockKind::SessionExit | BlockKind::StageTimeout(_) | BlockKind::Stopped
    ) {
        if let Some(note) = commit_failure(st, run) {
            kind = BlockKind::CommitFailed;
            detail = Some(("", note));
        }
    }
    let timeout = match &kind {
        BlockKind::StageTimeout(t) => Some(t.clone()),
        _ => None,
    };
    fn entries<'a>(
        st: &'a Value,
        action: &'a str,
        stage: &'a str,
    ) -> impl Iterator<Item = &'a Value> {
        st["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(move |e| e["action"] == action && e["stage"] == stage)
    }
    let entries = |action, stage| entries(st, action, stage);
    let count = entries("blocked", &run.stage).count();
    let last_at = entries("blocked", &run.stage)
        .filter_map(|e| e["at"].as_str())
        .max()
        .map(str::to_owned)
        .or_else(|| match (&timeout, run.started_at, run.timeout_ms) {
            (Some(_), Some(at), Some(t)) => Some(util::iso(at + t)),
            _ => None,
        });
    let plan_accepts = if run.stage == "build" {
        entries("plan-accept", "build").count()
    } else {
        0
    };
    json!({"kind": kind.as_str(), "stage": run.stage, "timeout": timeout, "count": count,
        "last_at": last_at, "retries": run.retries, "spawns": run.spawns,
        "plan_accepts": plan_accepts, "log": run.log,
        "repo": detail.map(|(r, _)| r).filter(|r| !r.is_empty()), "message": detail.map(|(_, m)| m)})
}

/// The reason of the `commit-failed` entry when that is how this run's last report ended. An
/// entry from an earlier session never explains a later block.
fn commit_failure<'a>(st: &'a Value, run: &Run) -> Option<&'a str> {
    let since = util::iso(run.started_at?);
    let last = st["history"].as_array()?.iter().rev().find(|e| {
        e["stage"] == run.stage.as_str()
            && (e["action"] == "report" || e["action"] == COMMIT_FAILED)
    })?;
    (last["action"] == COMMIT_FAILED && last["at"].as_str()? >= since.as_str())
        .then(|| last["note"].as_str().unwrap_or_default())
}

/// The history action of a report whose commit failed.
pub const COMMIT_FAILED: &str = "commit-failed";

pub(crate) fn exists(hub: &Path, id: &str) -> bool {
    util::valid_id(id) && intent::intent_dir(hub, id).join("state.json").is_file()
}

/// The intent's runner state; no row is `None` (not managed).
pub fn load(hub: &Path, id: &str) -> Result<Option<Run>, String> {
    if !util::valid_id(id) {
        return Err(format!("invalid intent id: {id}"));
    }
    load_in(&db::open_default()?, hub, id)
}

pub(crate) fn load_in(c: &Connection, hub: &Path, id: &str) -> Result<Option<Run>, String> {
    let text: Option<String> = c
        .query_row(
            "SELECT json FROM runner WHERE hub = ?1 AND intent = ?2",
            params![db::key(hub), id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("cannot read {id} runner state: {e}"))?;
    let Some(text) = text else { return Ok(None) };
    let v = serde_json::from_str(&text).map_err(|e| format!("{id} runner state: {e}"))?;
    Run::from_json(&v).map(Some)
}

/// Read-modify-write in one IMMEDIATE transaction, so no update from any process is lost. The
/// outer error is the store's; the inner one is `f`'s. Writes only when `f` changed something.
/// `f` must not open the database (it would wait on this transaction).
pub fn update<E>(
    hub: &Path,
    id: &str,
    f: impl FnOnce(Option<Run>) -> Result<Run, E>,
) -> Result<Result<Run, E>, String> {
    if !util::valid_id(id) {
        return Err(format!("invalid intent id: {id}"));
    }
    let fail = |e: rusqlite::Error| format!("cannot write {id} runner state: {e}");
    let mut c = db::open_default()?;
    let tx = db::immediate(&mut c).map_err(fail)?;
    let cur = load_in(&tx, hub, id)?;
    let new = match f(cur.clone()) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    if cur.as_ref() != Some(&new) {
        tx.execute(
            "INSERT OR REPLACE INTO runner(hub, intent, json) VALUES(?1, ?2, ?3)",
            params![db::key(hub), id, new.to_json().to_string()],
        )
        .map_err(fail)?;
        tx.commit().map_err(fail)?;
    }
    Ok(Ok(new))
}

/// What became of a queued run whose session is about to start.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum Claim {
    /// It counts as running now, without a process yet.
    Taken,
    /// An update of the hub holds new sessions.
    Held,
    /// It is not queued any more, such as after a person paused it.
    Gone,
}

/// Marks the queued run as running at `stage`, in the transaction that reads the hold of an
/// update: a session is either seen by the update or not started.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn claim(hub: &Path, id: &str, stage: &str, now_ms: i64) -> Result<Claim, String> {
    let fail = |e: rusqlite::Error| format!("cannot write {id} runner state: {e}");
    let mut c = db::open_default()?;
    let tx = db::immediate(&mut c).map_err(fail)?;
    if hold::is_held(&tx, now_ms)? {
        return Ok(Claim::Held);
    }
    let queued = load_in(&tx, hub, id)?.filter(|r| r.state == "queued");
    let Some(mut run) = queued else {
        return Ok(Claim::Gone);
    };
    if run.stage != stage {
        run.stage = stage.to_owned();
        run.spawns = 0;
        run.retries = 0;
    }
    run.state = "running".into();
    run.reason = None;
    // The caller made sure that the earlier session has ended.
    run.pid = None;
    run.ident = None;
    tx.execute(
        "UPDATE runner SET json = ?3 WHERE hub = ?1 AND intent = ?2",
        params![db::key(hub), id, run.to_json().to_string()],
    )
    .map_err(fail)?;
    tx.commit().map_err(fail)?;
    Ok(Claim::Taken)
}

/// Drops the intent's runner state and session view (an intent rolled back before it was linked).
pub fn forget(hub: &Path, id: &str) -> Result<(), String> {
    let c = db::open_default()?;
    c.execute(
        "DELETE FROM runner WHERE hub = ?1 AND intent = ?2",
        params![db::key(hub), id],
    )
    .map(drop)
    .and_then(|()| session_live::forget_in(&c, hub, id))
    .map_err(|e| format!("cannot drop {id} runner state: {e}"))
}

/// Every intent with readable runner state whose `state.json` exists, by id.
pub fn all(hub: &Path) -> Vec<(String, Run)> {
    let Ok(c) = db::open_default() else {
        return vec![];
    };
    let rows: Vec<(String, String)> = c
        .prepare("SELECT intent, json FROM runner WHERE hub = ?1 ORDER BY intent")
        .and_then(|mut st| {
            st.query_map([db::key(hub)], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .unwrap_or_default();
    rows.into_iter()
        .filter(|(id, _)| exists(hub, id))
        .filter_map(|(id, text)| {
            let r = Run::from_json(&serde_json::from_str(&text).ok()?).ok()?;
            Some((id, r))
        })
        .collect()
}

/// The `queued` ids, first come first served by `(queued_at, id)` (spec `pick`).
pub fn queued_order(all: &[(String, Run)]) -> Vec<String> {
    let mut q: Vec<&(String, Run)> = all.iter().filter(|(_, r)| r.state == "queued").collect();
    q.sort_by(|a, b| (a.1.queued_at, &a.0).cmp(&(b.1.queued_at, &b.0)));
    q.into_iter().map(|(id, _)| id.clone()).collect()
}

/// Queues the intent at its current stage; existing runner state is left alone.
pub fn enqueue(hub: &Path, id: &str, now_ms: i64) -> Result<Run, String> {
    let stage = intent::current_of(hub, id)?;
    update(hub, id, |cur| -> Result<Run, String> {
        Ok(cur.unwrap_or_else(|| Run {
            state: "queued".into(),
            stage: stage.into(),
            queued_at: now_ms,
            started_at: None,
            pid: None,
            spawns: 0,
            retries: 0,
            reason: None,
            log: None,
            exit: None,
            timeout_ms: None,
            ident: None,
            ai: Default::default(),
            session: None,
        }))
    })?
}

/// Board Retry: only from `blocked`.
pub fn retry(hub: &Path, id: &str, now_ms: i64) -> Result<Run, Error> {
    if !exists(hub, id) {
        return Err((404, "no_intent"));
    }
    update(hub, id, |cur| match cur {
        Some(mut r) if r.state == "blocked" => {
            r.state = "queued".into();
            r.retries += 1;
            r.reason = None;
            r.queued_at = now_ms;
            Ok(r)
        }
        _ => Err((409, "not_blocked")),
    })
    .map_err(|_| WRITE_FAILED)?
}

/// Board Run: puts an unmanaged, open intent under the runner.
pub fn run(hub: &Path, id: &str, now_ms: i64) -> Result<Run, Error> {
    if !exists(hub, id) {
        return Err((404, "no_intent"));
    }
    let cur = intent::current_of(hub, id).map_err(|_| WRITE_FAILED)?;
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Err((409, "intent_finished"));
    }
    if load(hub, id).map_err(|_| WRITE_FAILED)?.is_some() {
        return Err((409, "already_managed"));
    }
    enqueue(hub, id, now_ms).map_err(|_| WRITE_FAILED)
}

/// The runner states a person can pause: the run waits, or its session runs (the runner stops it).
const PAUSABLE: [&str; 5] = [
    "queued",
    "running",
    "awaiting_approval",
    "blocked",
    "needs_input",
];

/// Board Answer: records a person's answers (or a note) for the next session, then queues an
/// intent that waited on them (`needs_input`) or was `blocked`. Returns the runner view.
pub fn answer(
    hub: &Path,
    id: &str,
    input: &Value,
    now_ms: i64,
) -> Result<Value, crate::ask::Refused> {
    let refused = |status, code: &'static str| crate::ask::Refused {
        status,
        code,
        message: code.replace('_', " "),
    };
    if !exists(hub, id) {
        return Err(refused(404, "no_intent"));
    }
    let cur = intent::current_of(hub, id).map_err(|_| refused(500, "runner_write_failed"))?;
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Err(refused(409, "intent_finished"));
    }
    let section = crate::ask::answer(hub, "board", id, input)?;
    update(hub, id, |cur| -> Result<Run, ()> {
        let mut r = cur.ok_or(())?;
        if matches!(r.state.as_str(), "needs_input" | "blocked") {
            r.state = "queued".into();
            r.reason = None;
            r.queued_at = now_ms;
        }
        Ok(r)
    })
    .map_err(|_| refused(500, "runner_write_failed"))?
    .ok();
    Ok(json!({"answered": section, "runner": view(hub, id)}))
}

/// Board Go back, from any open stage whether or not its artifact is ready (`intent::gate_back`
/// covers a ready human gate): `from` must still be the open stage, `to` an earlier one, and no
/// session may run. Closes pending questions and queues an intent that waited; a paused one stays
/// paused. Returns the runner view.
pub fn go_back(
    hub: &Path,
    id: &str,
    from: &str,
    to: &str,
    reason: &str,
    now_ms: i64,
) -> Result<Value, crate::ask::Refused> {
    let refused = |status, code: &'static str, message: &str| crate::ask::Refused {
        status,
        code,
        message: message.to_owned(),
    };
    let failed = || refused(500, "runner_write_failed", "cannot write the runner state");
    if !exists(hub, id) {
        return Err(refused(404, "no_intent", "no such intent"));
    }
    let cur = intent::current_of(hub, id).map_err(|_| failed())?;
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Err(refused(409, "intent_finished", "the intent is finished"));
    }
    if cur != from {
        return Err(refused(
            409,
            "stage_moved",
            &format!("the intent is now at stage {cur}; reload the page"),
        ));
    }
    if crate::stages::get(to).is_none() {
        return Err(refused(400, "unknown_stage", "unknown stage"));
    }
    if crate::stages::index(to) >= crate::stages::index(cur) {
        return Err(refused(
            400,
            "bad_back_stage",
            &format!("{to} is not before {cur}"),
        ));
    }
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(refused(
            400,
            "reason_required",
            "going back needs a note that says what to change",
        ));
    }
    if reason.chars().count() > 2000 {
        return Err(refused(
            400,
            "reason_too_long",
            "the reason is longer than 2000 characters",
        ));
    }
    let run = load(hub, id).map_err(|_| failed())?;
    if run.is_some_and(|r| r.state == "running") {
        return Err(refused(
            409,
            "session_running",
            "a session is running; pause it first",
        ));
    }
    intent::back_via(hub, "board", id, to, reason).map_err(|m| refused(409, "back_refused", &m))?;
    crate::ask::dismiss(
        hub,
        "board",
        id,
        &format!("**Not answered: a person sent the intent back to {to}.** {reason}"),
    )?;
    requeue(hub, id, now_ms).map_err(|_| failed())?;
    Ok(json!({"stage": to, "runner": view(hub, id)}))
}

/// Queues an intent that waited on a person; a paused one stays paused, an unmanaged one stays so.
pub(crate) fn requeue(hub: &Path, id: &str, now_ms: i64) -> Result<(), String> {
    update(hub, id, |cur| -> Result<Run, ()> {
        let mut r = cur.ok_or(())?;
        if matches!(
            r.state.as_str(),
            "needs_input" | "blocked" | "awaiting_approval"
        ) {
            r.state = "queued".into();
            r.reason = None;
            r.queued_at = now_ms;
        }
        Ok(r)
    })?
    .ok();
    Ok(())
}

/// Board Pause: holds a managed, open intent. A running session is stopped by the runner on its
/// next tick; nothing is spawned for it until Resume.
pub fn pause(hub: &Path, id: &str, now_ms: i64) -> Result<Run, Error> {
    if !exists(hub, id) {
        return Err((404, "no_intent"));
    }
    let cur = intent::current_of(hub, id).map_err(|_| WRITE_FAILED)?;
    if matches!(cur, intent::DONE | intent::CLOSED) {
        return Err((409, "intent_finished"));
    }
    update(hub, id, |cur| match cur {
        Some(mut r) if PAUSABLE.contains(&r.state.as_str()) => {
            r.state = "paused".into();
            r.reason = Some(format!("paused by a person at {}", util::iso(now_ms)));
            Ok(r)
        }
        Some(r) if r.state == "paused" => Err((409, "already_paused")),
        Some(_) => Err((409, "not_pausable")),
        None => Err((409, "not_managed")),
    })
    .map_err(|_| WRITE_FAILED)?
}

/// Board Resume: a paused intent goes back to the queue at its current stage.
pub fn resume(hub: &Path, id: &str, now_ms: i64) -> Result<Run, Error> {
    if !exists(hub, id) {
        return Err((404, "no_intent"));
    }
    update(hub, id, |cur| match cur {
        Some(mut r) if r.state == "paused" => {
            r.state = "queued".into();
            r.reason = None;
            r.queued_at = now_ms;
            Ok(r)
        }
        _ => Err((409, "not_paused")),
    })
    .map_err(|_| WRITE_FAILED)?
}

/// Deploy and Maintain always need a person: agent review covers only Plan..Test.
pub fn human_needed(stage: &str, policy: Option<&str>) -> bool {
    policy == Some("human") || matches!(stage, "deploy" | "maintain")
}

/// The run's log file; `None` without a log or when its recorded path leaves the intent folder.
pub(crate) fn log_path(intent_dir: &Path, run: &Run) -> Option<std::path::PathBuf> {
    let rel = Path::new(run.log.as_deref()?);
    rel.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then(|| intent_dir.join(rel))
}

/// The last 40 lines, at most the last 8 KiB, of the run's log; `None` without a readable log.
pub fn log_tail(intent_dir: &Path, run: &Run) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const MAX: usize = 8 * 1024;
    let mut f = std::fs::File::open(log_path(intent_dir, run)?).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(MAX as u64)))
        .ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines[lines.len().saturating_sub(40)..].join("\n");
    // Lossy decoding can widen a cut multi-byte char; keep the byte bound exact.
    while out.len() > MAX {
        out.remove(0);
    }
    Some(out)
}

/// The most bytes one [`log_since`] read returns.
pub const LOG_CHUNK: u64 = 64 * 1024;

/// Bytes `from..next` of a run log, as text.
#[derive(Debug, PartialEq)]
pub struct LogChunk {
    pub from: u64,
    pub next: u64,
    pub text: String,
}

/// The run log from byte `after`, at most [`LOG_CHUNK`] bytes, ending before a cut UTF-8 char.
/// Without `after`, or when `after` is past the end (the log was replaced), the last chunk from
/// its first whole line. `None` without a readable log.
pub fn log_since(intent_dir: &Path, run: &Run, after: Option<u64>) -> Option<LogChunk> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log_path(intent_dir, run)?).ok()?;
    let len = f.metadata().ok()?.len();
    let resume = after.filter(|a| *a <= len);
    let mut from = resume.unwrap_or_else(|| len.saturating_sub(LOG_CHUNK));
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    f.take(LOG_CHUNK).read_to_end(&mut buf).ok()?;
    if resume.is_none() && from > 0 {
        let skip = buf.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        buf.drain(..skip);
        from += skip as u64;
    }
    // An incomplete char at the end waits for the next read; invalid bytes elsewhere are lossy.
    let end = match std::str::from_utf8(&buf) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => buf.len(),
    };
    Some(LogChunk {
        from,
        next: from + end as u64,
        text: String::from_utf8_lossy(&buf[..end]).into_owned(),
    })
}

/// The board's live log: `{log, state, from, next, text}` of the intent's current (or last) run
/// log; `log` null and empty text when there is none.
pub fn live(hub: &Path, id: &str, after: Option<u64>) -> Result<Value, Error> {
    if !exists(hub, id) {
        return Err((404, "no_intent"));
    }
    let run = load(hub, id).map_err(|_| (500, "runner_unavailable"))?;
    let chunk = run
        .as_ref()
        .and_then(|r| log_since(&intent::intent_dir(hub, id), r, after));
    let (from, next, text) = chunk.map_or((0, 0, String::new()), |c| (c.from, c.next, c.text));
    Ok(json!({
        "log": run.as_ref().and_then(|r| r.log.clone()),
        "state": run.as_ref().map(|r| r.state.clone()),
        "from": from, "next": next, "text": text,
    }))
}

/// `30m`, `1m` or `2h`, as the timeout is written in the config.
fn duration(ms: i64) -> String {
    if ms % 3_600_000 == 0 {
        format!("{}h", ms / 3_600_000)
    } else {
        format!("{}m", ms / 60_000)
    }
}

/// The spec D3 table. `policy` is the current stage's effective gate policy, `exited` the
/// child's exit code (`None` while it runs), `signal` what the session left behind after
/// `started_at`. Worktree `prepare` and repo checks are the app's.
pub fn decide(
    st: &Value,
    run: &Run,
    policy: Option<&str>,
    exited: Option<i32>,
    now_ms: i64,
    signal: Signal,
) -> Next {
    let cur = intent::current(st);
    match cur {
        intent::CLOSED => return Next::Done(Some("closed".into())),
        intent::DONE => return Next::Done(None),
        _ => {}
    }
    // Build ready on an accepted plan alone is not reviewable: pass 2 has yet to implement it.
    let pass2 = build_pass2_due(st, cur);
    let ready = st["stages"][cur]["status"] == "ready" && !pass2;
    let moved = cur != run.stage;
    let wait = || {
        let delegated = policy == Some("delegated") && matches!(cur, "deploy" | "maintain");
        Next::Await(delegated.then(|| {
            format!("stage {cur} is delegated but agent review covers only Plan–Test; decide it with `dtech-aidlc approve|reject`")
        }))
    };
    match (run.state.as_str(), exited) {
        ("queued", _) if ready && human_needed(cur, policy) => wait(),
        ("queued", _) => Next::Spawn,
        ("running", None) => match (run.started_at, run.timeout_ms) {
            (Some(at), Some(t)) if now_ms - at > t => {
                Next::KillBlock(format!("stage_timeout {} exceeded", duration(t)))
            }
            _ if moved => Next::StageMoved,
            _ => Next::Stay,
        },
        ("running", Some(_)) if moved => Next::Queue,
        ("running", Some(_)) if signal == Signal::ReposChange => {
            let id = st["id"].as_str().unwrap_or_default();
            Next::Block(format!(
                "Build needs a different repo set (see repos-change.md). Send it back with: dtech-aidlc back {id} design --note \"…\""
            ))
        }
        ("running", Some(_)) if signal == Signal::Asked => {
            Next::Input("waiting for your answers to the session's questions".into())
        }
        ("running", Some(_)) if ready && human_needed(cur, policy) => wait(),
        // The loop's review made no decision: a person decides, there is nothing to retry.
        ("running", Some(_)) if ready => Next::Await(Some(NO_DECISION.into())),
        // This session wrote and accepted the plan, then stopped: the next one implements it.
        ("running", Some(_)) if pass2 && plan_accepted_since(st, run.started_at) => Next::Queue,
        ("running", Some(code)) if pass2 => Next::Block(format!(
            "session exited {code} after the Build plan was accepted without reporting the implementation; read its last message below, then reply or retry"
        )),
        ("running", Some(code)) => Next::Block(format!(
            "session exited {code} without reporting or asking; read its last message below, then reply or retry"
        )),
        ("awaiting_approval", _) if !ready || moved => Next::Queue,
        // Blocked before 2.27 while ready: the same as a review with no decision.
        ("blocked", _) if ready && !moved => Next::Await(Some(NO_DECISION.into())),
        ("needs_input", _) if moved => Next::Queue,
        _ => Next::Stay,
    }
}

/// Build is `ready` on its plan alone: the current plan revision is accepted, but no
/// implementation was reported after it (pass 2 reports a `build:` review revision).
pub(crate) fn build_pass2_due(st: &Value, cur: &str) -> bool {
    let b = &st["stages"]["build"];
    cur == "build"
        && b["status"] == "ready"
        && b["plan_accepted_revision"].is_string()
        && b["plan_accepted_revision"] == b["revision"]
        && !b["review_revision"]
            .as_str()
            .is_some_and(|r| r.starts_with("build:"))
}

/// The Build plan was accepted at or after `started_at` (both UTC ISO strings sort by time).
fn plan_accepted_since(st: &Value, started_at: Option<i64>) -> bool {
    let Some(ms) = started_at else {
        return false;
    };
    let since = util::iso(ms);
    st["history"].as_array().is_some_and(|h| {
        h.iter().any(|e| {
            e["action"] == "plan-accept"
                && e["stage"] == "build"
                && e["at"].as_str().is_some_and(|at| at >= since.as_str())
        })
    })
}

/// The starts of [`ci_reason`], read back by `situation` for a board row.
pub const CI_FAILED_PREFIX: &str = "CI failed";
pub const CI_PENDING_PREFIX: &str = "waiting for CI";

/// The runner's reason while a deploy waits on a person, from the repos' CI (`detail["repos"]`
/// after `pr_status::attach`); `None` without CI to report.
pub fn ci_reason(repos: &Value) -> Option<String> {
    use crate::pr_status::{rollup, Ci};
    let names = |k: &str| {
        let list: Vec<String> = repos
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| {
                let repo = r["name"].as_str().unwrap_or_default().to_owned();
                r[k].as_array()
                    .into_iter()
                    .flatten()
                    .map(move |c| format!("{repo}: {}", c["name"].as_str().unwrap_or("check")))
            })
            .collect();
        if list.is_empty() {
            String::new()
        } else {
            format!(" ({})", list.join(", "))
        }
    };
    match rollup(repos) {
        Ci::Fail => Some(format!(
            "{CI_FAILED_PREFIX}{}; send the deploy back to Build with the CI failure, or approve anyway with a reason",
            names("failed")
        )),
        Ci::Pending => Some(format!(
            "{CI_PENDING_PREFIX}{}; decide the deploy once it settles",
            names("pending")
        )),
        Ci::Pass => Some("CI passed; approve or reject the deploy".into()),
        Ci::None => None,
    }
}

/// Whether the runner may send a deploy with failing CI back to Build on its own: fewer than
/// `limit` such backs (`via` runner) are in the intent's history.
pub fn ci_back_due(st: &Value, limit: u64) -> bool {
    let done = st["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| h["action"] == "back" && h["via"] == "runner")
        .count() as u64;
    done < limit
}

/// The board's runner view of `id`, or null when the intent is not managed.
pub fn view(hub: &Path, id: &str) -> Value {
    let Ok(Some(r)) = load(hub, id) else {
        return Value::Null;
    };
    let elapsed = r
        .started_at
        .filter(|_| r.state == "running")
        .map(|t| util::now_ms() - t);
    let tail = log_tail(&intent::intent_dir(hub, id), &r);
    let block = if r.state == "blocked" {
        intent::state(hub, id).map_or(Value::Null, |st| block_info(&st, &r))
    } else {
        Value::Null
    };
    json!({"state": r.state, "stage": r.stage, "pid": r.pid, "elapsed_ms": elapsed, "retries": r.retries,
        "spawns": r.spawns, "reason": r.reason, "log_tail": tail, "ai": r.ai, "block": block,
        "started_at": r.started_at.map(util::iso), "timeout_ms": r.timeout_ms})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stages::STAGES;
    use std::path::PathBuf;

    /// `(home, hub)`: a fresh temp dir with an initialized hub.
    fn hub(name: &str) -> (PathBuf, PathBuf) {
        let d =
            std::env::temp_dir().join(format!("dtech-aidlc-runner-{name}-{}", crate::util::uniq()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let (home, hub) = (d.join("home"), d.join("hub"));
        crate::hub::init(&home, &hub, Some("Hub")).unwrap();
        (home, hub)
    }

    fn start(hub: &Path, title: &str) -> String {
        intent::start(hub, "cli", title, None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The hold ends before 1970, so that it holds no other test on the shared database.
    #[test]
    fn claim_reads_the_hold_and_takes_a_queued_run_once() {
        let (_, hub) = hub("claim");
        let id = start(&hub, "Claimed");
        enqueue(&hub, &id, 1).unwrap();
        let until = |until_ms: i64| {
            let c = db::open_default().unwrap();
            hold::tests::set(&c, until_ms);
        };
        let claim = |now_ms| claim(&hub, &id, "plan", now_ms).unwrap();
        let state = || load(&hub, &id).unwrap().unwrap().state;

        until(-5_000);
        assert_eq!((claim(-5_001), state()), (Claim::Held, "queued".into()));
        assert_eq!((claim(-5_000), state()), (Claim::Taken, "running".into()));
        assert!(load(&hub, &id).unwrap().unwrap().is_live());
        assert_eq!((claim(-5_000), state()), (Claim::Gone, "running".into()));
    }

    /// A state whose stages before `stage` are approved and `stage` has `status`.
    fn st(stage: &str, status: &str) -> Value {
        let mut stages = serde_json::Map::new();
        let mut before = true;
        for s in STAGES {
            if s.id == stage {
                before = false;
                stages.insert(s.id.into(), json!({"status": status}));
            } else {
                stages.insert(
                    s.id.into(),
                    json!({"status": if before { "approved" } else { "pending" }}),
                );
            }
        }
        json!({"id": "x", "stages": stages})
    }

    fn run_at(state: &str, stage: &str) -> Run {
        Run {
            state: state.into(),
            stage: stage.into(),
            queued_at: 1,
            started_at: Some(1_000),
            pid: Some(42),
            spawns: 1,
            retries: 0,
            reason: None,
            log: None,
            exit: None,
            timeout_ms: Some(60_000),
            ident: None,
            ai: Default::default(),
            session: None,
        }
    }

    #[test]
    fn decide_table() {
        let d = Some("delegated");
        let h = Some("human");
        let closed = {
            let mut s = st("design", "pending");
            s["closed"] = json!({"reason": "x"});
            s
        };
        let done = st("maintain", "approved");
        let deleg = "stage deploy is delegated but agent review covers only Plan–Test; decide it with `dtech-aidlc approve|reject`";
        type Case<'a> = (
            &'a str,
            Value,
            Run,
            Option<&'a str>,
            Option<i32>,
            i64,
            Signal,
            Next,
        );
        let mut cases: Vec<Case> = vec![
            // any state
            ("closed", closed.clone(), run_at("running", "design"), d, None, 2_000, Signal::None, Next::Done(Some("closed".into()))),
            ("closed queued", closed, run_at("queued", "design"), d, None, 2_000, Signal::None, Next::Done(Some("closed".into()))),
            ("done", done, run_at("awaiting_approval", "maintain"), h, None, 2_000, Signal::None, Next::Done(None)),
            // queued
            ("queued ready human", st("design", "ready"), run_at("queued", "design"), h, None, 2_000, Signal::None, Next::Await(None)),
            ("queued ready deploy delegated", st("deploy", "ready"), run_at("queued", "deploy"), d, None, 2_000, Signal::None, Next::Await(Some(deleg.into()))),
            ("queued ready deploy human", st("deploy", "ready"), run_at("queued", "deploy"), h, None, 2_000, Signal::None, Next::Await(None)),
            ("queued ready delegated", st("design", "ready"), run_at("queued", "design"), d, None, 2_000, Signal::None, Next::Spawn),
            ("queued pending", st("build", "pending"), run_at("queued", "build"), d, None, 2_000, Signal::None, Next::Spawn),
            // running, alive
            ("timeout", st("design", "pending"), run_at("running", "design"), d, None, 61_001, Signal::None, Next::KillBlock("stage_timeout 1m exceeded".into())),
            ("stage moved alive", st("build", "pending"), run_at("running", "design"), d, None, 2_000, Signal::None, Next::StageMoved),
            ("alive", st("design", "pending"), run_at("running", "design"), d, None, 2_000, Signal::None, Next::Stay),
            // running, exited
            ("exited moved", st("build", "pending"), run_at("running", "design"), d, Some(0), 2_000, Signal::ReposChange, Next::Queue),
            ("repos change", st("build", "pending"), run_at("running", "build"), d, Some(0), 2_000, Signal::ReposChange, Next::Block(
                "Build needs a different repo set (see repos-change.md). Send it back with: dtech-aidlc back x design --note \"…\"".into())),
            ("exited ready human", st("test", "ready"), run_at("running", "test"), h, Some(0), 2_000, Signal::None, Next::Await(None)),
            ("exited ready deploy delegated", st("deploy", "ready"), run_at("running", "deploy"), d, Some(0), 2_000, Signal::None, Next::Await(Some(deleg.into()))),
            ("exited ready delegated", st("test", "ready"), run_at("running", "test"), d, Some(0), 2_000, Signal::None, Next::Await(Some(NO_DECISION.into()))),
            ("exited pending", st("test", "pending"), run_at("running", "test"), d, Some(3), 2_000, Signal::None, Next::Block(
                "session exited 3 without reporting or asking; read its last message below, then reply or retry".into())),
            ("exited asked", st("test", "pending"), run_at("running", "test"), d, Some(0), 2_000, Signal::Asked, Next::Input(
                "waiting for your answers to the session's questions".into())),
            ("exited asked but moved", st("deploy", "pending"), run_at("running", "test"), d, Some(0), 2_000, Signal::Asked, Next::Queue),
            // awaiting_approval
            ("awaiting not ready", st("design", "pending"), run_at("awaiting_approval", "design"), h, None, 2_000, Signal::None, Next::Queue),
            ("awaiting moved", st("build", "pending"), run_at("awaiting_approval", "design"), h, None, 2_000, Signal::None, Next::Queue),
            ("awaiting", st("design", "ready"), run_at("awaiting_approval", "design"), h, None, 2_000, Signal::None, Next::Stay),
            // blocked
            ("blocked", st("design", "pending"), run_at("blocked", "design"), d, None, 2_000, Signal::None, Next::Stay),
            ("blocked ready", st("build", "ready"), run_at("blocked", "build"), d, None, 2_000, Signal::None, Next::Await(Some(NO_DECISION.into()))),
            ("blocked ready moved", st("test", "ready"), run_at("blocked", "build"), d, None, 2_000, Signal::None, Next::Stay),
            // needs_input
            ("needs input", st("test", "pending"), run_at("needs_input", "test"), d, None, 2_000, Signal::None, Next::Stay),
            ("needs input moved", st("deploy", "pending"), run_at("needs_input", "test"), d, None, 2_000, Signal::None, Next::Queue),
        ];
        // Build ready on an accepted plan, implementation not reported (pass 2 due).
        let plan_only = |accepted_at: &str| {
            let mut s = st("build", "ready");
            s["stages"]["build"]["revision"] = json!("plan:r1");
            s["stages"]["build"]["review_revision"] = json!("plan:r1");
            s["stages"]["build"]["plan_accepted_revision"] = json!("plan:r1");
            s["history"] = json!([{"at": accepted_at, "action": "plan-accept", "stage": "build"}]);
            s
        };
        let during = util::iso(1_500);
        let before = util::iso(500);
        let implemented = {
            let mut s = plan_only(&during);
            s["stages"]["build"]["review_revision"] = json!("build:x:plan:r1");
            s
        };
        cases.extend([
            ("pass2 exited after accept", plan_only(&during), run_at("running", "build"), d, Some(0), 2_000, Signal::None, Next::Queue),
            ("pass2 exited again", plan_only(&before), run_at("running", "build"), d, Some(0), 2_000, Signal::None, Next::Block(
                "session exited 0 after the Build plan was accepted without reporting the implementation; read its last message below, then reply or retry".into())),
            ("pass2 awaiting", plan_only(&before), run_at("awaiting_approval", "build"), d, None, 2_000, Signal::None, Next::Queue),
            ("pass2 queued", plan_only(&before), run_at("queued", "build"), h, None, 2_000, Signal::None, Next::Spawn),
            ("pass2 blocked", plan_only(&before), run_at("blocked", "build"), d, None, 2_000, Signal::None, Next::Stay),
            ("implemented exited", implemented, run_at("running", "build"), d, Some(0), 2_000, Signal::None, Next::Await(Some(NO_DECISION.into()))),
        ]);
        for (name, s, r, p, exited, now, rc, want) in cases {
            assert_eq!(decide(&s, &r, p, exited, now, rc), want, "{name}");
        }
        let mut r = run_at("running", "design");
        r.timeout_ms = Some(7_200_000);
        assert_eq!(
            decide(
                &st("design", "pending"),
                &r,
                d,
                None,
                7_201_001,
                Signal::None
            ),
            Next::KillBlock("stage_timeout 2h exceeded".into())
        );
        r.timeout_ms = Some(1_800_000);
        assert_eq!(
            decide(
                &st("design", "pending"),
                &r,
                d,
                None,
                1_801_001,
                Signal::None
            ),
            Next::KillBlock("stage_timeout 30m exceeded".into())
        );
    }

    #[test]
    fn human_needed_table() {
        assert!(human_needed("design", Some("human")));
        assert!(!human_needed("design", Some("delegated")));
        assert!(!human_needed("test", None));
        assert!(human_needed("deploy", Some("delegated")));
        assert!(human_needed("maintain", None));
    }

    #[test]
    fn queued_order_fcfs() {
        let q = |id: &str, at: i64| {
            let mut r = run_at("queued", "plan");
            r.queued_at = at;
            (id.to_owned(), r)
        };
        let mut all = vec![
            q("c", 3),
            q("b", 1),
            q("a", 1),
            ("z".into(), run_at("running", "plan")),
        ];
        assert_eq!(queued_order(&all), ["a", "b", "c"]);
        all[2].1.queued_at = 9; // `a` re-queued later
        assert_eq!(queued_order(&all), ["b", "c", "a"]);
    }

    #[test]
    fn pause_and_resume_codes() {
        let (_home, h) = hub("pause");
        assert_eq!(pause(&h, "nope", 5), Err((404, "no_intent")));
        assert_eq!(resume(&h, "nope", 5), Err((404, "no_intent")));
        let id = start(&h, "one");
        assert_eq!(pause(&h, &id, 5), Err((409, "not_managed")));
        run(&h, &id, 5).unwrap();
        assert_eq!(resume(&h, &id, 6), Err((409, "not_paused")));
        let r = pause(&h, &id, 6).unwrap();
        assert_eq!(r.state, "paused");
        assert!(r.reason.as_deref().is_some_and(|x| x.starts_with("paused")));
        assert_eq!(pause(&h, &id, 7), Err((409, "already_paused")));
        assert!(queued_order(&all(&h)).is_empty());
        let r = resume(&h, &id, 8).unwrap();
        assert_eq!(
            (r.state.as_str(), r.reason.clone(), r.queued_at),
            ("queued", None, 8)
        );
        assert_eq!(queued_order(&all(&h)), std::slice::from_ref(&id));
        intent::close(&h, &id, "dropped").unwrap();
        assert_eq!(pause(&h, &id, 9), Err((409, "intent_finished")));
    }

    #[test]
    fn retry_and_run_codes() {
        let (_home, h) = hub("codes");
        assert_eq!(retry(&h, "nope", 5), Err((404, "no_intent")));
        assert_eq!(run(&h, "nope", 5), Err((404, "no_intent")));
        assert_eq!(run(&h, "../x", 5), Err((404, "no_intent")));
        let id = start(&h, "one");
        assert_eq!(load(&h, &id), Ok(None));
        assert_eq!(retry(&h, &id, 5), Err((409, "not_blocked")));
        let r = run(&h, &id, 5).unwrap();
        assert_eq!(
            (
                r.state.as_str(),
                r.stage.as_str(),
                r.queued_at,
                r.spawns,
                r.retries
            ),
            ("queued", "plan", 5, 0, 0)
        );
        assert_eq!(load(&h, &id), Ok(Some(r)));
        assert_eq!(run(&h, &id, 6), Err((409, "already_managed")));
        assert_eq!(retry(&h, &id, 6), Err((409, "not_blocked")));
        update(&h, &id, |r| -> Result<Run, ()> {
            let mut r = r.unwrap();
            r.state = "blocked".into();
            r.reason = Some("x".into());
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let r = retry(&h, &id, 7).unwrap();
        assert_eq!(
            (r.state.as_str(), r.retries, r.reason.clone(), r.queued_at),
            ("queued", 1, None, 7)
        );
        assert_eq!(load(&h, &id).unwrap(), Some(r));
        // enqueue leaves existing state alone
        assert_eq!(enqueue(&h, &id, 99).unwrap().queued_at, 7);
        let closed = start(&h, "two");
        intent::close(&h, &closed, "dropped").unwrap();
        assert_eq!(run(&h, &closed, 5), Err((409, "intent_finished")));
        let ids: Vec<String> = all(&h).into_iter().map(|(i, _)| i).collect();
        assert_eq!(ids, [id]);
    }

    #[test]
    fn log_tail_limits() {
        let (_home, h) = hub("tail");
        let id = start(&h, "tail");
        let dir = intent::intent_dir(&h, &id);
        let mut r = run_at("running", "plan");
        assert_eq!(log_tail(&dir, &r), None);
        r.log = Some("runs/plan-1.log".into());
        assert_eq!(log_tail(&dir, &r), None);
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        let text: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        std::fs::write(dir.join("runs/plan-1.log"), text).unwrap();
        let t = log_tail(&dir, &r).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            (lines.len(), lines[0], lines[39]),
            (40, "line 61", "line 100")
        );
        std::fs::write(dir.join("runs/plan-1.log"), "x".repeat(20 * 1024)).unwrap();
        assert!(log_tail(&dir, &r).unwrap().len() <= 8 * 1024);
        r.log = Some("../state.json".into());
        assert_eq!(log_tail(&dir, &r), None);
    }

    #[test]
    fn log_since_reads_from_offset_and_waits_for_cut_char() {
        let dir = std::env::temp_dir().join(format!("dtech-aidlc-since-{}", util::uniq()));
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        let mut r = run_at("running", "plan");
        assert_eq!(log_since(&dir, &r, Some(0)), None, "no log recorded");
        r.log = Some("runs/plan-1.log".into());
        assert_eq!(log_since(&dir, &r, Some(0)), None, "no file yet");
        // "é" is two bytes; the file ends after its first one.
        std::fs::write(dir.join("runs/plan-1.log"), b"one\ntwo \xc3").unwrap();
        let first = log_since(&dir, &r, Some(0)).unwrap();
        assert_eq!(
            (first.from, first.next, first.text.as_str()),
            (0, 8, "one\ntwo ")
        );
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join("runs/plan-1.log"))
            .unwrap();
        std::io::Write::write_all(&mut f, b"\xa9\n").unwrap();
        let rest = log_since(&dir, &r, Some(first.next)).unwrap();
        assert_eq!((rest.from, rest.next, rest.text.as_str()), (8, 11, "é\n"));
        let idle = log_since(&dir, &r, Some(rest.next)).unwrap();
        assert_eq!((idle.from, idle.next, idle.text.as_str()), (11, 11, ""));
        r.log = Some("../state.json".into());
        assert_eq!(log_since(&dir, &r, Some(0)), None, "traversal guard");
    }

    #[test]
    fn log_since_caps_and_tails_from_a_whole_line() {
        let dir = std::env::temp_dir().join(format!("dtech-aidlc-cap-{}", util::uniq()));
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        let mut r = run_at("running", "plan");
        r.log = Some("runs/plan-1.log".into());
        let text: String = (0..20_000).map(|i| format!("line {i:05}\n")).collect();
        std::fs::write(dir.join("runs/plan-1.log"), &text).unwrap();
        let len = text.len() as u64;
        let capped = log_since(&dir, &r, Some(0)).unwrap();
        assert_eq!((capped.from, capped.next), (0, LOG_CHUNK));
        for after in [None, Some(len + 1)] {
            let tail = log_since(&dir, &r, after).unwrap();
            assert_eq!(tail.next, len, "{after:?}");
            assert!(tail.from > len - LOG_CHUNK && tail.text.starts_with("line "));
            assert!(tail.text.ends_with("line 19999\n"));
        }
    }

    #[test]
    fn live_unknown_intent_404_unmanaged_empty() {
        let (_home, h) = hub("live");
        assert_eq!(live(&h, "nope-1", None), Err((404, "no_intent")));
        let id = start(&h, "live");
        assert_eq!(
            live(&h, &id, None).unwrap(),
            json!({"log": null, "state": null, "from": 0, "next": 0, "text": ""})
        );
        enqueue(&h, &id, 1).unwrap();
        assert_eq!(live(&h, &id, Some(5)).unwrap()["state"], "queued");
    }

    #[test]
    fn is_live_table() {
        for (state, with_pid, without_pid) in [
            ("queued", false, false),
            ("running", true, true),
            ("paused", true, false),
            ("awaiting_approval", false, false),
            ("needs_input", false, false),
            ("blocked", false, false),
            ("done", false, false),
        ] {
            let mut r = run_at(state, "build");
            assert_eq!(r.is_live(), with_pid, "{state} with a pid");
            r.pid = None;
            assert_eq!(r.is_live(), without_pid, "{state} without a pid");
        }
    }

    #[test]
    fn runner_json_round_trip() {
        let mut r = run_at("blocked", "build");
        r.reason = Some("why".into());
        r.log = Some("runs/build-1.log".into());
        r.exit = Some(1);
        assert_eq!(Run::from_json(&r.to_json()), Ok(r));
        let d1 = json!({"state": "running", "stage": "design", "queued_at": 1765880000000_i64, "started_at": 1765880003000_i64,
                        "pid": 48122, "spawns": 1, "retries": 0, "reason": null, "log": "runs/design-1.log", "exit": null});
        let r = Run::from_json(&d1).unwrap();
        assert_eq!(
            (r.pid, r.started_at, r.timeout_ms, r.log.as_deref()),
            (
                Some(48122),
                Some(1765880003000),
                None,
                Some("runs/design-1.log")
            )
        );
        assert!(Run::from_json(&json!({"state": "queued"})).is_err());
        // A P2b file has neither `ident` nor `ai`.
        assert_eq!((r.ident.clone(), r.ai.is_empty()), (None, true));
        let mut r = run_at("running", "design");
        r.ai.insert("design".into(), json!({"profile": "corp", "model": "gw-sonnet", "model_source": "default_model", "at": "x"}));
        let shown = Shown {
            start: "Mon Jan  1 00:00:00 2001".into(),
            argv0: "/bin/sh".into(),
        };
        for (born, shown) in [
            (None, Some(shown.clone())),
            (Some("boot/1"), None),
            (Some("boot/1"), Some(shown)),
        ] {
            r.ident = Some(Ident {
                born: born.map(str::to_owned),
                shown,
            });
            assert_eq!(Run::from_json(&r.to_json()), Ok(r.clone()));
        }
        // Older versions read these two keys.
        let v = r.to_json();
        assert_eq!(
            (&v["ident"]["start"], &v["ident"]["argv0"]),
            (&json!("Mon Jan  1 00:00:00 2001"), &json!("/bin/sh"))
        );
        // Half an identity is none, so it cannot match a process.
        let mut half = r.to_json();
        half["ident"] = json!({"start": "Mon Jan  1 00:00:00 2001", "argv0": null});
        assert_eq!(Run::from_json(&half).unwrap().ident, None);
    }

    /// P3b AC17: an intent the runner does not manage has a null view; a managed one shows state.
    #[test]
    fn runner_view_unmanaged_is_null() {
        let (_, h) = hub("view");
        let id = intent::start(&h, "cli", "Plain", None).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(view(&h, &id), Value::Null);
        run(&h, &id, 1).unwrap();
        let v = view(&h, &id);
        assert_eq!(
            (&v["state"], &v["stage"], &v["elapsed_ms"]),
            (&json!("queued"), &json!("plan"), &Value::Null)
        );
    }

    /// The reason of a `Next::Block`/`Next::KillBlock`, as `decide` writes it.
    fn blocked_reason(next: Next) -> String {
        match next {
            Next::Block(r) | Next::KillBlock(r) => r,
            other => panic!("not a block: {other:?}"),
        }
    }

    const OAUTH_REFUSAL: &str = "! [remote rejected] HEAD -> aidlc/x (refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)";

    /// A failed commit explains only the block of the session that tried it, and never hides a
    /// refused push.
    #[test]
    fn block_info_commit_failed_only_for_this_run() {
        let mut run = Run::from_json(
            &json!({"state": "blocked", "stage": "build", "queued_at": 1,
            "started_at": 1766236020000_i64, "spawns": 1, "retries": 0,
            "reason": "session exited 0 without reporting or asking"}),
        )
        .unwrap();
        let entry = |action: &str, ms: i64| json!({"action": action, "stage": "build", "note": "a: lint", "at": util::iso(1766236020000 + ms)});
        let kind = |history: Value, run: &Run| {
            block_info(&json!({ "history": history }), run)["kind"].clone()
        };
        let failed = json!([entry("commit-failed", 1_000)]);
        assert_eq!(kind(failed.clone(), &run), "commit_failed");
        assert_eq!(
            block_info(&json!({ "history": failed.clone() }), &run)["message"],
            "a: lint"
        );
        assert_eq!(
            kind(json!([entry("commit-failed", -1_000)]), &run),
            "session_exit"
        );
        let reported = json!([entry("commit-failed", 1_000), entry("report", 2_000)]);
        assert_eq!(kind(reported, &run), "session_exit");
        run.reason = Some(github::push_refusal("a", OAUTH_REFUSAL, "A"));
        assert_eq!(kind(failed, &run), "push_workflow_login");
    }

    /// AC-B4 (R5): every reason the runner writes when it blocks maps to its kind. The
    /// `decide` reasons come from `decide` itself, so a changed text fails here.
    #[test]
    fn classify_maps_every_produced_reason() {
        let mut timed = run_at("running", "plan");
        timed.timeout_ms = Some(7_200_000);
        let timeout = decide(
            &st("plan", "pending"),
            &timed,
            None,
            None,
            1_000 + 7_200_001,
            Signal::None,
        );
        let exited = |signal| {
            blocked_reason(decide(
                &st("plan", "pending"),
                &run_at("running", "plan"),
                None,
                Some(1),
                2_000,
                signal,
            ))
        };
        let cases = [
            (
                blocked_reason(timeout),
                BlockKind::StageTimeout("2h".into()),
            ),
            (exited(Signal::None), BlockKind::SessionExit),
            (
                "session exited 0 after the Build plan was accepted without reporting the implementation".into(),
                BlockKind::SessionExit,
            ),
            (exited(Signal::ReposChange), BlockKind::ReposChange),
            (STOPPED_APP_EXITED.into(), BlockKind::Stopped),
            (
                format!("{RESTARTED_PREFIX}build was running; the session was stopped. Retry to run it again."),
                BlockKind::Restarted,
            ),
            ("cannot prepare worktree".into(), BlockKind::Other),
            (
                github::push_refusal("a", OAUTH_REFUSAL, "A"),
                BlockKind::PushWorkflowLogin,
            ),
            (
                github::push_refusal("a", OAUTH_REFUSAL, "B"),
                BlockKind::PushWorkflowToken,
            ),
            (
                github::push_refusal("a", "fatal: no route", "A"),
                BlockKind::PushFailed,
            ),
        ];
        for (reason, kind) in cases {
            assert_eq!(BlockKind::classify(&reason), kind, "{reason}");
            assert!(!kind.as_str().is_empty());
        }
    }

    /// The `implement-again` run from AC-B1: blocked on a Build stage timeout, 7 spawns.
    fn implement_again_run() -> Run {
        Run::from_json(
            &json!({"state": "blocked", "stage": "build", "queued_at": 1,
            "started_at": 1766236020000_i64, "timeout_ms": 1800000, "spawns": 7, "retries": 1,
            "reason": "stage_timeout 30m exceeded", "log": "runs/build-7.log"}),
        )
        .unwrap()
    }

    /// AC-B1 (R5; signal 6): a legacy block (no history entries) falls back to the timeout's
    /// end; two entries count, with the newer `at`; a run that is not blocked has no info.
    #[test]
    fn block_info_implement_again_stage_timeout_legacy() {
        let run = implement_again_run();
        let accepts: Vec<Value> = (0..6)
            .map(|i| json!({"action": "plan-accept", "stage": "build", "at": format!("2026-12-20T1{i}:00:00Z")}))
            .collect();
        let st = json!({"history": accepts.clone()});
        assert_eq!(
            block_info(&st, &run),
            json!({"kind": "stage_timeout", "stage": "build", "timeout": "30m", "count": 0,
                "last_at": util::iso(1766236020000 + 1800000), "retries": 1, "spawns": 7,
                "plan_accepts": 6, "log": "runs/build-7.log", "repo": null, "message": null})
        );

        let mut history = accepts;
        history.push(json!({"action": "blocked", "stage": "build", "at": "2026-12-20T14:07:00Z"}));
        history.push(json!({"action": "blocked", "stage": "test", "at": "2026-12-20T15:00:00Z"}));
        history.push(json!({"action": "blocked", "stage": "build", "at": "2026-12-20T14:37:00Z"}));
        let info = block_info(&json!({"history": history}), &run);
        assert_eq!(
            (&info["count"], &info["last_at"]),
            (&json!(2), &json!("2026-12-20T14:37:00Z"))
        );

        let mut running = run;
        running.state = "running".into();
        assert_eq!(block_info(&st, &running), Value::Null);
    }

    #[test]
    fn ci_reason_names_checks() {
        let repos = |ci: &str| {
            json!([{"name": "my-cms", "ci": ci,
                "failed": [{"name": "rust (apps/api)"}], "pending": [{"name": "js"}]},
                {"name": "my-aidlc", "ci": null, "failed": [], "pending": []}])
        };
        let fail = ci_reason(&repos("fail")).unwrap();
        assert!(
            fail.starts_with("CI failed (my-cms: rust (apps/api));"),
            "{fail}"
        );
        let pending = ci_reason(&repos("pending")).unwrap();
        assert!(
            pending.starts_with("waiting for CI (my-cms: js)"),
            "{pending}"
        );
        assert_eq!(
            ci_reason(&repos("pass")).as_deref(),
            Some("CI passed; approve or reject the deploy")
        );
        assert_eq!(ci_reason(&json!([{"ci": null}])), None);
    }

    #[test]
    fn ci_back_due_counts_runner_backs() {
        let st = |n: usize| {
            let mut h = vec![json!({"action": "back", "via": "board"})];
            h.extend((0..n).map(|_| json!({"action": "back", "via": "runner"})));
            json!({"history": h})
        };
        assert!(!ci_back_due(&st(0), 0), "0 turns it off");
        assert!(ci_back_due(&st(0), 1));
        assert!(!ci_back_due(&st(1), 1));
        assert!(ci_back_due(&st(1), 2));
    }
}

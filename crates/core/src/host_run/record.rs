//! What is written down about a host command: `host_runs`, the proposal, and two audit lines.
//! `assistant_actions` only gets states that an older version of the hub knows, so that its card
//! is right after a rollback.

use super::{unavailable, Request};
use crate::ask::{refuse, Refused};
use crate::audit::{self, Scope, Via};
use crate::{db, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

/// The audit log of host commands.
pub(crate) const LOG: &str = "host";
const STAYS: &str = "What it had already changed stays.";

/// How far a command is, as `host_runs.state` has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    Running,
    Done,
    Stopped,
    TimedOut,
    OutputLimit,
    Failed,
    Interrupted,
}

impl State {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Done => "done",
            State::Stopped => "stopped",
            State::TimedOut => "timed_out",
            State::OutputLimit => "output_limit",
            State::Failed => "failed",
            State::Interrupted => "interrupted",
        }
    }

    /// The state of the proposal: only words that version 2.42.1 knows.
    fn of_proposal(self) -> &'static str {
        match self {
            State::Running | State::Interrupted => "claimed",
            State::Done => "done",
            State::Stopped | State::TimedOut | State::OutputLimit | State::Failed => "failed",
        }
    }
}

/// How a command ended.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct End {
    pub state: State,
    pub exit: Option<i32>,
    /// The name of a failed check or of what was lost.
    pub reason: Option<String>,
    /// A full sentence for a person; empty when there is nothing to explain.
    pub why: String,
    /// The supervisor ended without its report.
    pub lost: bool,
    /// Processes that could not be ended.
    pub left: bool,
}

fn seconds(n: u64) -> String {
    format!("{n} second{}", if n == 1 { "" } else { "s" })
}

impl End {
    fn new(state: State, why: String) -> End {
        End {
            state,
            exit: None,
            reason: None,
            why,
            lost: false,
            left: false,
        }
    }

    pub(super) fn done(exit: i32) -> End {
        End {
            exit: Some(exit),
            ..End::new(State::Done, String::new())
        }
    }

    /// Ended by the hub, for a command that `started` then.
    pub(super) fn of(state: State, started: Instant) -> End {
        let after = seconds(started.elapsed().as_secs());
        let why = match state {
            State::Stopped => format!("Stopped by a person after {after}. {STAYS}"),
            State::TimedOut => format!("Stopped at its time limit, after {after}. {STAYS}"),
            State::OutputLimit => {
                format!("Stopped after {after}, because it printed more than 64 MiB. {STAYS}")
            }
            _ => String::new(),
        };
        End::new(state, why)
    }

    pub(super) fn turned_off(started: Instant) -> End {
        let after = seconds(started.elapsed().as_secs());
        let why = format!("Stopped after {after}, because host control was turned off. {STAYS}");
        End::new(State::Stopped, why)
    }

    pub(super) fn not_started(reason: &str, why: &str) -> End {
        End {
            reason: Some(reason.to_owned()),
            ..End::new(State::Failed, format!("Nothing ran. {why}"))
        }
    }

    pub(super) fn interrupted(reason: &str, left: bool) -> End {
        End {
            reason: Some(reason.to_owned()),
            left,
            ..End::new(State::Interrupted, String::new())
        }
    }
}

/// Writes the claimed command and its first audit line. In the transaction that claims it: without
/// this line nothing runs.
pub(super) fn begin(
    c: &Connection,
    hub: &Path,
    r: &Request,
    by: &str,
    marker: u64,
) -> Result<(), Refused> {
    let (key, now) = (db::key(hub), util::now_ms());
    c.execute(
        "INSERT INTO host_runs(action, hub, chat, marker, state, started_ms, output, cut)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, '', 0)",
        params![
            r.action,
            key,
            r.chat,
            marker as i64,
            State::Running.as_str(),
            now
        ],
    )
    .map_err(unavailable)?;
    let line = json!({"event": "confirmed", "proposal": r.action, "chat": r.chat,
        "command": r.command, "folder": r.folder, "limit_s": r.limit_s,
        "by": by, "via": Via::Assistant.as_str(), "at": util::iso(now)});
    audit::append_in(c, &key, LOG, &line).map_err(unavailable)
}

/// [`finish_in`] in a transaction of its own.
pub(super) fn finish(
    hub: &Path,
    action: i64,
    end: &End,
    output: Option<(String, u64)>,
) -> Result<(), Refused> {
    let mut c = db::open_default().map_err(unavailable)?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    finish_in(&tx, hub, action, end, output)?;
    tx.commit().map_err(unavailable)
}

/// Writes the end in both tables and the second audit line. Without `output` the stored one stays.
pub(super) fn finish_in(
    c: &Connection,
    hub: &Path,
    action: i64,
    end: &End,
    output: Option<(String, u64)>,
) -> Result<(), Refused> {
    let (key, now) = (db::key(hub), util::now_ms());
    let (text, cut) = output.map_or((None, None), |(t, c)| (Some(t), Some(c as i64)));
    let started: i64 = c
        .query_row(
            "UPDATE host_runs SET state = ?3, ended_ms = ?4, exit = ?5,
                    output = COALESCE(?6, output), cut = COALESCE(?7, cut)
             WHERE hub = ?1 AND action = ?2 RETURNING started_ms",
            params![key, action, end.state.as_str(), now, end.exit, text, cut],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    let mut why = end.why.clone();
    if end.left {
        why = format!("{why} Some of its processes could not be ended.");
    }
    let why = why.trim();
    // An older hub shows `error` only for a failed one; no `result`: it would make a link of it.
    c.execute(
        "UPDATE assistant_actions SET state = ?3,
                json = json_patch(json, json_object('error', ?4, 'reason', ?5))
         WHERE hub = ?1 AND id = ?2",
        params![
            key,
            action,
            end.state.of_proposal(),
            Some(why).filter(|w| !w.is_empty()),
            end.reason
        ],
    )
    .map_err(unavailable)?;
    let first: Option<String> = c
        .query_row(
            "SELECT json FROM audit WHERE scope = ?1 AND log = ?2
               AND json_extract(json, '$.proposal') = ?3 ORDER BY id DESC LIMIT 1",
            params![key, LOG, action],
            |r| r.get(0),
        )
        .optional()
        .map_err(unavailable)?;
    let mut line: Value = first
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({"proposal": action}));
    for (name, value) in [
        ("event", json!("finished")),
        ("at", json!(util::iso(now))),
        ("outcome", json!(end.state.as_str())),
        ("exit", json!(end.exit)),
        ("reason", json!(end.reason)),
        ("left", json!(end.left)),
        ("ms", json!(now - started)),
    ] {
        line[name] = value;
    }
    audit::append_in(c, &key, LOG, &line).map_err(unavailable)
}

/// Stores the output so far. An error is only logged: the end is stored again with all of it.
pub(super) fn store(hub: &Path, action: i64, text: &str, cut: u64) {
    let write = || {
        db::open_default()?
            .execute(
                "UPDATE host_runs SET output = ?3, cut = ?4
                 WHERE hub = ?1 AND action = ?2 AND state = 'running'",
                params![db::key(hub), action, text, cut as i64],
            )
            .map_err(db::s)
    };
    if let Err(e) = write() {
        eprintln!("host command: cannot store the output: {e}");
    }
}

/// `(action, marker)` of the runs without an end.
pub(super) fn open_runs(hub: &Path) -> Result<Vec<(i64, u64)>, Refused> {
    let c = db::open_default().map_err(unavailable)?;
    let mut st = c
        .prepare("SELECT action, marker FROM host_runs WHERE hub = ?1 AND state = 'running'")
        .map_err(unavailable)?;
    let rows = st
        .query_map([db::key(hub)], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64))
        })
        .map_err(unavailable)?;
    rows.collect::<Result<_, _>>().map_err(unavailable)
}

/// An older hub deletes a chat without the output of its commands.
pub(super) fn forget_without_chat(hub: &Path) -> Result<(), Refused> {
    db::open_default()
        .map_err(unavailable)?
        .execute(
            "DELETE FROM host_runs WHERE hub = ?1 AND state <> 'running' AND NOT EXISTS
               (SELECT 1 FROM assistant_chats c WHERE c.hub = host_runs.hub AND c.id = chat)",
            [db::key(hub)],
        )
        .map(drop)
        .map_err(unavailable)
}

pub(super) fn is_running_in(hub: &Path, chat: &str) -> Result<bool, Refused> {
    db::open_default()
        .map_err(unavailable)?
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM host_runs
             WHERE hub = ?1 AND chat = ?2 AND state = 'running')",
            params![db::key(hub), chat],
            |r| r.get(0),
        )
        .map_err(unavailable)
}

pub(super) fn view(hub: &Path, action: i64, now_ms: i64) -> Result<Value, Refused> {
    let row: Option<String> = db::open_default()
        .map_err(unavailable)?
        .query_row(
            "SELECT json_object('id', r.action, 'state', r.state, 'exit', r.exit,
                    'started_ms', r.started_ms, 'output', r.output, 'cut', r.cut,
                    'seconds', MAX(0, COALESCE(r.ended_ms, ?3) - r.started_ms) / 1000,
                    'error', json_extract(a.json, '$.error'),
                    'reason', json_extract(a.json, '$.reason'))
             FROM host_runs r LEFT JOIN assistant_actions a ON a.id = r.action AND a.hub = r.hub
             WHERE r.hub = ?1 AND r.action = ?2",
            params![db::key(hub), action, now_ms],
            |r| r.get(0),
        )
        .optional()
        .map_err(unavailable)?;
    let row = row.ok_or_else(|| refuse(404, "no_host_action", "This command did not run."))?;
    serde_json::from_str(&row).map_err(unavailable)
}

/// The newest audit line of each command: the first one while it runs.
pub(super) fn recent(hub: &Path, n: usize) -> Vec<Value> {
    let mut seen = HashSet::new();
    let lines = audit::tail(Scope::Hub(hub), LOG, 2 * n);
    let newest = lines
        .into_iter()
        .filter(|l| seen.insert(l["proposal"].as_i64()));
    newest.take(n).collect()
}

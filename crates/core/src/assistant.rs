//! The Assistant's chats, memory and proposals of one hub, in the machine database. The Assistant
//! can only propose: [`confirm`] is the one place that acts, on the stored proposal, once, after a
//! person confirmed it. What it can do at most is the closed list of [`ActionKind`]: it can answer
//! an intent's questions, approve or reject a ready stage (a deploy is approved on the intent page,
//! which checks CI first) and go back to an earlier stage; a deletion or a setting cannot be
//! expressed.

use crate::ask::{refuse, Refused};
use crate::audit::{self, Scope, Via};
use crate::task::{self, Edit, TaskType};
use crate::terminal::Delivery;
use crate::{db, images, intent, runner, terminal, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::Path;

/// A proposal is about what the person sees now, so it does not stay open for long.
const EXPIRES_MS: i64 = 15 * 60_000;
/// The title of a chat in which nothing was said yet.
const NEW_CHAT: &str = "New chat";
pub const MEMORY_ENTRIES: usize = 100;
pub const MEMORY_CHARS: usize = 500;
/// The hub's audit log of confirmed proposals.
pub const AUDIT_LOG: &str = "assistant";

type Fields = Map<String, Value>;

/// All that a confirmed proposal can do.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionKind {
    CreateTask {
        title: String,
        description: String,
        kind: TaskType,
        hints: Vec<String>,
    },
    EditTask {
        task: String,
        title: Option<String>,
        description: Option<String>,
        kind: Option<TaskType>,
        hints: Option<Vec<String>>,
    },
    Start {
        task: String,
        title: String,
        hints: Option<Vec<String>>,
    },
    Run {
        intent: String,
    },
    Retry {
        intent: String,
    },
    Pause {
        intent: String,
    },
    /// Answers the pending questions (`{<qid>: {choices?, text?}}`) and/or leaves a note.
    Answer {
        intent: String,
        answers: Option<Value>,
        note: Option<String>,
    },
    /// Approves the open, ready stage.
    Approve {
        intent: String,
        stage: String,
        reason: Option<String>,
    },
    /// Sends the open, ready stage back with a note.
    Reject {
        intent: String,
        stage: String,
        reason: String,
    },
    /// Goes back from the open stage to an earlier one, with a note.
    GoBack {
        intent: String,
        to: String,
        reason: String,
    },
}

fn invalid(message: impl Into<String>) -> Refused {
    refuse(400, "invalid_action", message)
}

/// Takes the fields of an action out of its JSON, so that what is left over is unknown.
struct Taken(Fields);

impl Taken {
    fn text(&mut self, key: &str) -> Result<Option<String>, Refused> {
        match self.0.shift_remove(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(invalid(format!("{key} must be text"))),
        }
    }

    fn need(&mut self, key: &str) -> Result<String, Refused> {
        self.text(key)?
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| invalid(format!("{key} is required")))
    }

    fn task_type(&mut self) -> Result<Option<TaskType>, Refused> {
        let parse = |t: String| TaskType::parse(&t).map_err(|(_, m)| invalid(m));
        self.text("type")?.map(parse).transpose()
    }

    fn object(&mut self, key: &str) -> Result<Option<Value>, Refused> {
        match self.0.shift_remove(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v @ Value::Object(_)) => Ok(Some(v)),
            Some(_) => Err(invalid(format!("{key} must be an object"))),
        }
    }

    fn stage(&mut self, key: &str) -> Result<String, Refused> {
        let s = self.need(key)?;
        match crate::stages::get(&s) {
            Some(_) => Ok(s),
            None => Err(invalid(format!("{key} {s} is not a stage"))),
        }
    }

    fn hints(&mut self) -> Result<Option<Vec<String>>, Refused> {
        let read = |v| serde_json::from_value(v).map_err(|_| invalid("repo_hints must be names"));
        self.0.shift_remove("repo_hints").map(read).transpose()
    }
}

/// The names of the kinds of [`ActionKind`].
pub const KINDS: [&str; 10] = [
    "create_task",
    "edit_task",
    "start",
    "run",
    "retry",
    "pause",
    "answer",
    "approve",
    "reject",
    "go_back",
];

/// Whether this version can read the stored proposal: an older one could make other kinds.
fn is_known(action: &Value) -> bool {
    action["kind"].as_str().is_some_and(|k| KINDS.contains(&k))
}

impl ActionKind {
    /// Reads `{"kind", ...fields}`. Another kind, a missing field and an unknown one are refused.
    pub fn parse(input: &Value) -> Result<ActionKind, Refused> {
        let fields = input
            .as_object()
            .ok_or_else(|| invalid("an action is an object"))?;
        let mut t = Taken(fields.clone());
        let action = match t.need("kind")?.as_str() {
            "create_task" => ActionKind::CreateTask {
                title: t.need("title")?,
                description: t.text("description")?.unwrap_or_default(),
                kind: t.task_type()?.unwrap_or_default(),
                hints: t.hints()?.unwrap_or_default(),
            },
            "edit_task" => ActionKind::EditTask {
                task: t.need("task")?,
                title: t.text("title")?,
                description: t.text("description")?,
                kind: t.task_type()?,
                hints: t.hints()?,
            },
            "start" => ActionKind::Start {
                task: t.need("task")?,
                title: t.need("title")?,
                hints: t.hints()?,
            },
            "run" => ActionKind::Run {
                intent: t.need("intent")?,
            },
            "retry" => ActionKind::Retry {
                intent: t.need("intent")?,
            },
            "pause" => ActionKind::Pause {
                intent: t.need("intent")?,
            },
            "answer" => {
                let a = ActionKind::Answer {
                    intent: t.need("intent")?,
                    answers: t.object("answers")?,
                    note: t.text("note")?.filter(|n| !n.trim().is_empty()),
                };
                if let ActionKind::Answer {
                    answers: None,
                    note: None,
                    ..
                } = a
                {
                    return Err(invalid("an answer needs answers or a note"));
                }
                a
            }
            "approve" => {
                let stage = t.stage("stage")?;
                if stage == "deploy" {
                    return Err(invalid(
                        "approve a deploy on the intent page: it checks CI and the pull request first",
                    ));
                }
                ActionKind::Approve {
                    intent: t.need("intent")?,
                    stage,
                    reason: t.text("reason")?.filter(|r| !r.trim().is_empty()),
                }
            }
            "reject" => ActionKind::Reject {
                intent: t.need("intent")?,
                stage: t.stage("stage")?,
                reason: t.need("reason")?,
            },
            "go_back" => ActionKind::GoBack {
                intent: t.need("intent")?,
                to: t.stage("to")?,
                reason: t.need("reason")?,
            },
            other => return Err(invalid(format!("the Assistant cannot propose {other}"))),
        };
        match t.0.keys().next() {
            Some(unknown) => Err(invalid(format!("unknown field {unknown}"))),
            None => Ok(action),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            ActionKind::CreateTask { .. } => "create_task",
            ActionKind::EditTask { .. } => "edit_task",
            ActionKind::Start { .. } => "start",
            ActionKind::Run { .. } => "run",
            ActionKind::Retry { .. } => "retry",
            ActionKind::Pause { .. } => "pause",
            ActionKind::Answer { .. } => "answer",
            ActionKind::Approve { .. } => "approve",
            ActionKind::Reject { .. } => "reject",
            ActionKind::GoBack { .. } => "go_back",
        }
    }

    /// What [`ActionKind::parse`] reads; a field that stays as it is, is left out.
    fn to_json(&self) -> Value {
        let mut v = json!({"kind": self.name()});
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                v[key] = value;
            }
        };
        match self {
            ActionKind::CreateTask {
                title,
                description,
                kind,
                hints,
            } => {
                put("title", Some(json!(title)));
                put("type", Some(json!(kind.as_str())));
                put("repo_hints", Some(json!(hints)));
                put("description", Some(json!(description)));
            }
            ActionKind::EditTask {
                task,
                title,
                description,
                kind,
                hints,
            } => {
                put("task", Some(json!(task)));
                put("title", title.as_ref().map(|t| json!(t)));
                put("type", kind.map(|k| json!(k.as_str())));
                put("repo_hints", hints.as_ref().map(|h| json!(h)));
                put("description", description.as_ref().map(|d| json!(d)));
            }
            ActionKind::Start { task, title, hints } => {
                put("task", Some(json!(task)));
                put("title", Some(json!(title)));
                put("repo_hints", hints.as_ref().map(|h| json!(h)));
            }
            ActionKind::Run { intent }
            | ActionKind::Retry { intent }
            | ActionKind::Pause { intent } => put("intent", Some(json!(intent))),
            ActionKind::Answer {
                intent,
                answers,
                note,
            } => {
                put("intent", Some(json!(intent)));
                put("answers", answers.clone());
                put("note", note.as_ref().map(|n| json!(n)));
            }
            ActionKind::Approve {
                intent,
                stage,
                reason,
            } => {
                put("intent", Some(json!(intent)));
                put("stage", Some(json!(stage)));
                put("reason", reason.as_ref().map(|r| json!(r)));
            }
            ActionKind::Reject {
                intent,
                stage,
                reason,
            } => {
                put("intent", Some(json!(intent)));
                put("stage", Some(json!(stage)));
                put("reason", Some(json!(reason)));
            }
            ActionKind::GoBack { intent, to, reason } => {
                put("intent", Some(json!(intent)));
                put("to", Some(json!(to)));
                put("reason", Some(json!(reason)));
            }
        }
        v
    }

    /// What the proposal is about, as it is now: the proposal is refused once this changed.
    fn target(&self, c: &Connection, hub: &Path) -> Result<Value, Refused> {
        match self {
            ActionKind::CreateTask { .. } => Ok(Value::Null),
            ActionKind::EditTask { task, .. } | ActionKind::Start { task, .. } => {
                let t = task::load_in(c, hub, task).map_err(of_task)?;
                let kept = [
                    "title",
                    "description",
                    "type",
                    "repo_hints",
                    "status",
                    "intents",
                ];
                Ok(kept.iter().map(|k| t[*k].clone()).collect())
            }
            ActionKind::Run { intent }
            | ActionKind::Retry { intent }
            | ActionKind::Pause { intent }
            | ActionKind::Answer { intent, .. }
            | ActionKind::Approve { intent, .. }
            | ActionKind::Reject { intent, .. }
            | ActionKind::GoBack { intent, .. } => {
                if !runner::exists(hub, intent) {
                    return Err(refuse(404, "no_intent", format!("no intent {intent}")));
                }
                let st = intent::state(hub, intent).map_err(unavailable)?;
                let run = runner::load_in(c, hub, intent).map_err(unavailable)?;
                let run = run.map(|r| json!([r.state, r.spawns]));
                let cur = intent::current(&st);
                // A decision is about the artifact the person saw: its revision is part of it.
                let revision = intent::gate_revision(&st, cur);
                Ok(json!([cur, st["model"], run, revision]))
            }
        }
    }

    /// Does it, through the same functions as the board and the CLI. Returns the id it was about.
    fn act(self, hub: &Path, now_ms: i64) -> Result<String, Refused> {
        let id = |v: Value| v["id"].as_str().unwrap_or_default().to_owned();
        let via = Via::Assistant.as_str();
        let of_runner =
            |(status, code): runner::Error| refuse(status, code, code.replace('_', " "));
        match self {
            ActionKind::CreateTask {
                title,
                description,
                kind,
                hints,
            } => task::new(hub, &title, &description, kind, hints)
                .map(id)
                .map_err(of_task),
            ActionKind::EditTask {
                task,
                title,
                description,
                kind,
                hints,
            } => {
                let edit = Edit {
                    title,
                    description,
                    kind,
                    hints,
                };
                task::update(hub, &task, edit).map(id).map_err(of_task)
            }
            ActionKind::Start { task, title, hints } => {
                task::add_intent(hub, via, &task, &title, hints)
                    .map(id)
                    .map_err(of_task)
            }
            ActionKind::Run { intent } => runner::run(hub, &intent, now_ms)
                .map(|_| intent)
                .map_err(of_runner),
            ActionKind::Retry { intent } => runner::retry(hub, &intent, now_ms)
                .map(|_| intent)
                .map_err(of_runner),
            ActionKind::Pause { intent } => runner::pause(hub, &intent, now_ms)
                .map(|_| intent)
                .map_err(of_runner),
            ActionKind::Answer {
                intent,
                answers,
                note,
            } => {
                let mut body = json!({});
                if let Some(a) = answers {
                    body["answers"] = a;
                }
                if let Some(n) = note {
                    body["note"] = json!(n);
                }
                runner::answer(hub, &intent, &body, now_ms).map(|_| intent)
            }
            ActionKind::Approve {
                intent,
                stage,
                reason,
            } => decide(hub, &intent, &stage, "approve", reason.as_deref()),
            ActionKind::Reject {
                intent,
                stage,
                reason,
            } => decide(hub, &intent, &stage, "reject", Some(&reason)),
            ActionKind::GoBack { intent, to, reason } => {
                let from = intent::current_of(hub, &intent).map_err(unavailable)?;
                runner::go_back(hub, &intent, from, &to, &reason, now_ms).map(|_| intent)
            }
        }
    }

    /// Whether it is about an intent: its history then names the person who confirmed it.
    fn about_an_intent(&self) -> bool {
        !matches!(
            self,
            ActionKind::CreateTask { .. } | ActionKind::EditTask { .. } | ActionKind::Start { .. }
        )
    }
}

/// The human gate on the stage's current revision, as the board calls it, `via "assistant"`.
fn decide(
    hub: &Path,
    id: &str,
    stage: &str,
    decision: &str,
    reason: Option<&str>,
) -> Result<String, Refused> {
    let st = intent::state(hub, id).map_err(unavailable)?;
    let revision = intent::gate_revision(&st, stage);
    let Some(revision) = revision.as_deref() else {
        return Err(refuse(
            409,
            "not_ready",
            format!("stage {stage} of {id} has no reported artifact to decide on"),
        ));
    };
    intent::gate(
        hub,
        Via::Assistant.as_str(),
        id,
        stage,
        decision,
        Some(revision),
        reason,
    )
    .map(|_| id.to_owned())
    .map_err(|e| refuse(e.status, e.code, e.message))
}

fn of_task((status, message): task::Error) -> Refused {
    refuse(status, "task_refused", message)
}

fn unavailable(e: impl std::fmt::Display) -> Refused {
    refuse(500, "assistant_unavailable", e.to_string())
}

fn open() -> Result<Connection, Refused> {
    db::open_default().map_err(unavailable)
}

// ---- Chats ----

/// Starts a chat; its id is also the id of its `claude` session.
pub fn new_chat(hub: &Path, title: &str, now_ms: i64) -> Result<String, Refused> {
    new_chat_in(&open()?, hub, title, now_ms)
}

/// [`new_chat`] on an open connection, such as a transaction.
pub(crate) fn new_chat_in(
    c: &Connection,
    hub: &Path,
    title: &str,
    now_ms: i64,
) -> Result<String, Refused> {
    let id = util::uuid_v4().map_err(unavailable)?;
    c.execute(
        "INSERT INTO assistant_chats(hub, id, title, created_ms, updated_ms)
             VALUES(?1, ?2, ?3, ?4, ?4)",
        params![db::key(hub), id, title, now_ms],
    )
    .map_err(unavailable)?;
    Ok(id)
}

/// `[{id, title, updated_ms}]`, the last used first.
pub fn chats(hub: &Path) -> Result<Value, Refused> {
    rows(
        "SELECT json_object('id', id, 'title', title, 'updated_ms', updated_ms)
         FROM assistant_chats WHERE hub = ?1 ORDER BY updated_ms DESC, rowid DESC",
        &[&db::key(hub)],
    )
}

fn rows(sql: &str, values: &[&dyn rusqlite::ToSql]) -> Result<Value, Refused> {
    let c = open()?;
    let mut st = c.prepare(sql).map_err(unavailable)?;
    let texts = st
        .query_map(values, |r| r.get::<_, String>(0))
        .map_err(unavailable)?;
    texts
        .map(|t| serde_json::from_str::<Value>(&t.map_err(unavailable)?).map_err(unavailable))
        .collect()
}

/// Moves the chat to the top of the list.
fn touch_chat(c: &Connection, hub: &Path, chat: &str, now_ms: i64) -> Result<(), Refused> {
    let changed = c
        .execute(
            "UPDATE assistant_chats SET updated_ms = ?3 WHERE hub = ?1 AND id = ?2",
            params![db::key(hub), chat, now_ms],
        )
        .map_err(unavailable)?;
    if changed == 0 {
        return Err(no_chat());
    }
    Ok(())
}

fn no_chat() -> Refused {
    refuse(404, "no_chat", "This chat does not exist any more.")
}

/// Refused when the hub has no such chat.
pub fn require_chat(hub: &Path, chat: &str) -> Result<(), Refused> {
    let known: bool = open()?
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM assistant_chats WHERE hub = ?1 AND id = ?2)",
            params![db::key(hub), chat],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    if !known {
        return Err(no_chat());
    }
    Ok(())
}

/// What the hub knows about the chat of a session that starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStart {
    /// From before Terminal view: it has no session of this kind and gets none.
    OldChat,
    Followed {
        /// Claude was not told yet that a person pressed Stop.
        note: bool,
    },
}

/// A live session of Claude Code runs in the terminal, and its id is the chat's. Adds the chat when
/// it is new.
pub fn session_started(
    hub: &Path,
    chat: &str,
    config: &Path,
    mode: terminal::Mode,
    now_ms: i64,
) -> Result<SessionStart, Refused> {
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let key = db::key(hub);
    let is_new = tx
        .execute(
            "INSERT OR IGNORE INTO assistant_chats(hub, id, title, created_ms, updated_ms)
             VALUES(?1, ?2, ?3, ?4, ?4)",
            params![key, chat, NEW_CHAT, now_ms],
        )
        .map_err(unavailable)?
        == 1;
    if !is_new && !has_session_in(&tx, hub, chat)? {
        return Ok(SessionStart::OldChat);
    }
    tx.execute(
        "INSERT INTO assistant_sessions(hub, chat, config, mode) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(hub, chat) DO UPDATE SET config = excluded.config, mode = excluded.mode,
         ended_ms = NULL, reason = NULL",
        params![key, chat, config.display().to_string(), mode.as_str()],
    )
    .map_err(unavailable)?;
    let note = tx
        .query_row(
            "SELECT stopped_ms IS NOT NULL FROM assistant_sessions WHERE hub = ?1 AND chat = ?2",
            params![key, chat],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    tx.commit().map_err(unavailable)?;
    Ok(SessionStart::Followed { note })
}

/// Keeps when a person pressed Stop until Claude was told; `None` afterwards.
pub fn save_stop(hub: &Path, chat: &str, stopped_ms: Option<i64>) -> Result<(), Refused> {
    open()?
        .execute(
            "UPDATE assistant_sessions SET stopped_ms = ?3 WHERE hub = ?1 AND chat = ?2",
            params![db::key(hub), chat, stopped_ms],
        )
        .map(drop)
        .map_err(unavailable)
}

/// Whether the chat can go on in the terminal.
pub fn has_session(hub: &Path, chat: &str) -> Result<bool, Refused> {
    has_session_in(&open()?, hub, chat)
}

fn has_session_in(c: &Connection, hub: &Path, chat: &str) -> Result<bool, Refused> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM assistant_sessions WHERE hub = ?1 AND chat = ?2)",
        params![db::key(hub), chat],
        |r| r.get(0),
    )
    .map_err(unavailable)
}

/// The session of `chat` has ended, unless it had already.
pub fn session_ended(hub: &Path, chat: &str, reason: &str, now_ms: i64) -> Result<(), Refused> {
    end_sessions("AND chat = ?4", params![db::key(hub), reason, now_ms, chat])
}

/// At the start of the hub: a session that did not end was ended with the hub before.
pub fn end_lost_sessions(hub: &Path, now_ms: i64) -> Result<(), Refused> {
    let reason = terminal::LockReason::HubRestarted.as_str();
    end_sessions("", params![db::key(hub), reason, now_ms])
}

fn end_sessions(which: &str, values: &[&dyn rusqlite::ToSql]) -> Result<(), Refused> {
    let sql = format!(
        "UPDATE assistant_sessions SET reason = ?2, ended_ms = ?3
         WHERE hub = ?1 AND ended_ms IS NULL {which}"
    );
    open()?.execute(&sql, values).map_err(unavailable)?;
    Ok(())
}

/// Deletes the chat with its messages, their images and its proposals. What was confirmed stays in the audit log.
pub fn delete_chat(hub: &Path, chat: &str) -> Result<(), Refused> {
    require_chat(hub, chat)?;
    // First, so that the chat is still there to be deleted again when it fails.
    images::delete_owner(hub, images::Owner::Chat(chat))?;
    let key = db::key(hub);
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    for table in [
        "assistant_messages",
        "assistant_actions",
        "assistant_sessions",
    ] {
        let sql = format!("DELETE FROM {table} WHERE hub = ?1 AND chat = ?2");
        tx.execute(&sql, params![key, chat]).map_err(unavailable)?;
    }
    // Only an unsaved memory entry belongs to the chat.
    tx.execute(
        "DELETE FROM assistant_memory WHERE hub = ?1 AND chat = ?2 AND state = 'proposed'",
        params![key, chat],
    )
    .map_err(unavailable)?;
    let deleted = tx
        .execute(
            "DELETE FROM assistant_chats WHERE hub = ?1 AND id = ?2",
            params![key, chat],
        )
        .map_err(unavailable)?;
    if deleted == 0 {
        return Err(no_chat());
    }
    tx.commit().map_err(unavailable)
}

// ---- Messages ----

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Person,
    Assistant,
}

/// How far a message is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MessageState {
    Writing,
    Done,
    Failed,
    /// The hub or a person stopped it while it was written.
    Interrupted,
}

impl MessageState {
    fn as_str(self) -> &'static str {
        match self {
            MessageState::Writing => "writing",
            MessageState::Done => "done",
            MessageState::Failed => "failed",
            MessageState::Interrupted => "interrupted",
        }
    }
}

pub fn add_message(
    hub: &Path,
    chat: &str,
    role: Role,
    state: MessageState,
    text: &str,
    now_ms: i64,
) -> Result<i64, Refused> {
    add_message_in(&open()?, hub, chat, role, state, text, now_ms)
}

/// [`add_message`] on an open connection, such as a transaction.
pub(crate) fn add_message_in(
    c: &Connection,
    hub: &Path,
    chat: &str,
    role: Role,
    state: MessageState,
    text: &str,
    now_ms: i64,
) -> Result<i64, Refused> {
    touch_chat(c, hub, chat, now_ms)?;
    let role = match role {
        Role::Person => "person",
        Role::Assistant => "assistant",
    };
    c.execute(
        "INSERT INTO assistant_messages(hub, chat, role, state, text, at_ms)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![db::key(hub), chat, role, state.as_str(), text, now_ms],
    )
    .map_err(unavailable)?;
    Ok(c.last_insert_rowid())
}

/// What happened to a message of a person on its way to Claude. Its text stays.
pub fn save_delivery(hub: &Path, id: i64, delivery: Delivery) -> Result<(), Refused> {
    open()?
        .execute(
            "UPDATE assistant_messages SET state = ?3
             WHERE hub = ?1 AND id = ?2 AND role = 'person'",
            params![db::key(hub), id, delivery.as_str()],
        )
        .map(drop)
        .map_err(unavailable)
}

/// At the start of the hub: nobody can confirm any more what was under way. Nothing is sent again.
pub fn end_lost_deliveries(hub: &Path) -> Result<(), Refused> {
    let [sending, waiting, not_taken] =
        [Delivery::Sending, Delivery::Waiting, Delivery::NotTaken].map(Delivery::as_str);
    open()?
        .execute(
            "UPDATE assistant_messages SET state = ?4 WHERE hub = ?1 AND state IN (?2, ?3)",
            params![db::key(hub), sending, waiting, not_taken],
        )
        .map(drop)
        .map_err(unavailable)
}

/// Replaces the text of a message that is being written.
pub fn write_message(hub: &Path, id: i64, state: MessageState, text: &str) -> Result<(), Refused> {
    open()?
        .execute(
            "UPDATE assistant_messages SET state = ?3, text = ?4
             WHERE hub = ?1 AND id = ?2 AND state = 'writing'",
            params![db::key(hub), id, state.as_str(), text],
        )
        .map(drop)
        .map_err(unavailable)
}

/// A reply that was being written when the hub stopped is never finished.
pub fn interrupt_messages(hub: &Path) -> Result<(), Refused> {
    let interrupted = MessageState::Interrupted.as_str();
    open()?
        .execute(
            "UPDATE assistant_messages SET state = ?2 WHERE hub = ?1 AND state = 'writing'",
            params![db::key(hub), interrupted],
        )
        .map(drop)
        .map_err(unavailable)
}

/// `[{id, role, state, text, at_ms, images: [{id, name, type, width, height}]}]` of the chat from message `after` on, that one included: it
/// may have been read while it was still being written.
pub fn messages(hub: &Path, chat: &str, after: i64) -> Result<Value, Refused> {
    rows(
        "SELECT json_object('id', id, 'role', role, 'state', state, 'text', text, 'at_ms', at_ms,
           'images', json((SELECT json_group_array(json(i)) FROM (
             SELECT json_object('id', images.id, 'name', name, 'type', type,
                                'width', width, 'height', height) AS i
             FROM message_images JOIN images ON images.id = image
             WHERE message = assistant_messages.id ORDER BY position))))
         FROM assistant_messages WHERE hub = ?1 AND chat = ?2 AND id >= ?3 ORDER BY id",
        &[&db::key(hub), &chat, &after],
    )
}

// ---- Proposals ----

/// Stores a proposal and changes nothing else. Returns its id.
pub fn propose(hub: &Path, chat: &str, input: &Value, now_ms: i64) -> Result<i64, Refused> {
    let action = ActionKind::parse(input)?;
    let c = open()?;
    let target = action.target(&c, hub)?;
    let stored = json!({"action": action.to_json(), "target": target});
    let known = c
        .execute(
            "INSERT INTO assistant_actions(hub, chat, state, at_ms, json)
             SELECT hub, id, 'open', ?3, ?4 FROM assistant_chats WHERE hub = ?1 AND id = ?2",
            params![db::key(hub), chat, now_ms, stored.to_string()],
        )
        .map_err(unavailable)?;
    if known == 0 {
        return Err(no_chat());
    }
    Ok(c.last_insert_rowid())
}

/// `[{id, state, at_ms, action, result, error}]` of the chat. `state` is open, expired, dismissed,
/// done, failed, claimed: confirmed, but the hub stopped before the result was stored, or
/// unavailable: this version does not know its kind.
pub fn proposals(hub: &Path, chat: &str, now_ms: i64) -> Result<Value, Refused> {
    let mut all = rows(
        "SELECT json_object('id', id, 'at_ms', at_ms,
                'state', iif(state = 'open' AND ?3 - at_ms >= ?4, 'expired', state),
                'action', json_extract(json, '$.action'),
                'result', json_extract(json, '$.result'), 'error', json_extract(json, '$.error'))
         FROM assistant_actions WHERE hub = ?1 AND chat = ?2 ORDER BY id",
        &[&db::key(hub), &chat, &now_ms, &EXPIRES_MS],
    )?;
    let rows = all.as_array_mut().into_iter().flatten();
    for row in rows.filter(|r| !is_known(&r["action"])) {
        row["state"] = json!("unavailable");
    }
    Ok(all)
}

pub fn dismiss(hub: &Path, id: i64) -> Result<(), Refused> {
    let dismissed = open()?
        .execute(
            "UPDATE assistant_actions SET state = 'dismissed'
             WHERE hub = ?1 AND id = ?2 AND state = 'open'",
            params![db::key(hub), id],
        )
        .map_err(unavailable)?;
    if dismissed == 0 {
        return Err(not_open());
    }
    Ok(())
}

fn not_open() -> Refused {
    refuse(409, "not_open", "This proposal was already decided.")
}

/// Does what the stored proposal says, for the person `actor` who confirmed it. It is claimed
/// before it runs: a crash leaves it claimed, and it never runs twice. Returns `{id, result}`.
pub fn confirm(hub: &Path, id: i64, actor: &str, now_ms: i64) -> Result<Value, Refused> {
    let (chat, action) = claim(hub, id, now_ms)?;
    let (kind, runs) = (action.name(), action.about_an_intent());
    let result = action.act(hub, now_ms);
    let (state, key, stored) = match &result {
        Ok(target) => ("done", "$.result", target),
        Err(e) => ("failed", "$.error", &e.message),
    };
    open()?
        .execute(
            "UPDATE assistant_actions SET state = ?3, json = json_set(json, ?4, ?5)
             WHERE hub = ?1 AND id = ?2",
            params![db::key(hub), id, state, key, stored],
        )
        .map_err(unavailable)?;
    let target = result?;
    // The action happened: a record that cannot be written must not make it look refused.
    if runs {
        if let Err(e) = intent::record_person_action(hub, &target, kind, actor) {
            eprintln!("assistant: cannot write the history of {target}: {e}");
        }
    }
    let line = json!({"action": kind, "target": target, "proposal": id, "chat": chat,
        "by": actor, "via": Via::Assistant.as_str(), "at": util::iso(now_ms)});
    if let Err(e) = audit::append(Scope::Hub(hub), AUDIT_LOG, &line) {
        eprintln!("assistant: cannot write the audit of proposal {id}: {e}");
    }
    Ok(json!({"id": id, "result": target}))
}

/// Takes the proposal if it is open, in time, and still about what the person saw.
fn claim(hub: &Path, id: i64, now_ms: i64) -> Result<(String, ActionKind), Refused> {
    let key = db::key(hub);
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let row: Option<(String, String, i64, String)> = tx
        .query_row(
            "SELECT chat, state, at_ms, json FROM assistant_actions WHERE hub = ?1 AND id = ?2",
            params![key, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(unavailable)?;
    let (chat, state, at_ms, text) =
        row.ok_or_else(|| refuse(404, "no_proposal", "This proposal does not exist."))?;
    if state != "open" {
        return Err(not_open());
    }
    if now_ms - at_ms >= EXPIRES_MS {
        return Err(refuse(
            409,
            "expired",
            "This proposal is older than 15 minutes. Ask for it again.",
        ));
    }
    let stored: Value = serde_json::from_str(&text).map_err(unavailable)?;
    if !is_known(&stored["action"]) {
        return Err(refuse(
            409,
            "no_longer_available",
            "This proposal is no longer available.",
        ));
    }
    let action = ActionKind::parse(&stored["action"])?;
    let changed = || {
        refuse(
            409,
            "changed",
            "The task or intent changed after this was proposed. Ask for it again.",
        )
    };
    // A target that is gone changed too.
    let target = action.target(&tx, hub).map_err(|e| match e.status {
        404 => changed(),
        _ => e,
    })?;
    if target != stored["target"] {
        return Err(changed());
    }
    tx.execute(
        "UPDATE assistant_actions SET state = 'claimed' WHERE hub = ?1 AND id = ?2",
        params![key, id],
    )
    .map_err(unavailable)?;
    tx.commit().map_err(unavailable)?;
    Ok((chat, action))
}

/// The newest proposals of the hub at one moment, to tell those of a later reply apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub action: i64,
    pub memory: i64,
}

pub fn mark(hub: &Path) -> Result<Mark, Refused> {
    let c = open()?;
    let newest = |table: &str| {
        let sql = format!("SELECT COALESCE(MAX(id), 0) FROM {table} WHERE hub = ?1");
        c.query_row(&sql, [db::key(hub)], |r| r.get(0))
            .map_err(unavailable)
    };
    Ok(Mark {
        action: newest("assistant_actions")?,
        memory: newest("assistant_memory")?,
    })
}

/// Deletes what the chat proposed after `mark`: its reply cannot be trusted.
pub fn forget_since(hub: &Path, chat: &str, mark: Mark) -> Result<(), Refused> {
    let c = open()?;
    for (sql, after) in [
        (
            "DELETE FROM assistant_actions
             WHERE hub = ?1 AND chat = ?2 AND id > ?3 AND state = 'open'",
            mark.action,
        ),
        (
            "DELETE FROM assistant_memory
             WHERE hub = ?1 AND chat = ?2 AND id > ?3 AND state = 'proposed'",
            mark.memory,
        ),
    ] {
        c.execute(sql, params![db::key(hub), chat, after])
            .map_err(unavailable)?;
    }
    Ok(())
}

// ---- Memory ----

fn memory_text(text: &str) -> Result<&str, Refused> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MEMORY_CHARS {
        let message = format!("A memory entry has 1 to {MEMORY_CHARS} characters.");
        return Err(refuse(400, "invalid_memory", message));
    }
    Ok(text)
}

/// `[{id, chat, state, text, at_ms}]`: `saved` entries, and `proposed` ones that wait for a person.
pub fn memory(hub: &Path) -> Result<Value, Refused> {
    rows(
        "SELECT json_object('id', id, 'chat', chat, 'state', state, 'text', text, 'at_ms', at_ms)
         FROM assistant_memory WHERE hub = ?1 ORDER BY id",
        &[&db::key(hub)],
    )
}

/// The entries that go into the next prompt: only what a person saved.
pub fn saved_memory(hub: &Path) -> Result<Vec<String>, Refused> {
    let all = memory(hub)?;
    let saved = all.as_array().into_iter().flatten();
    Ok(saved
        .filter(|m| m["state"] == "saved")
        .filter_map(|m| m["text"].as_str().map(str::to_owned))
        .collect())
}

/// Stores an entry the Assistant proposes; it is in no prompt until a person saves it.
pub fn propose_memory(hub: &Path, chat: &str, text: &str, now_ms: i64) -> Result<i64, Refused> {
    let text = memory_text(text)?;
    let c = open()?;
    let known = c
        .execute(
            "INSERT INTO assistant_memory(hub, chat, state, text, at_ms)
             SELECT hub, id, 'proposed', ?3, ?4 FROM assistant_chats WHERE hub = ?1 AND id = ?2",
            params![db::key(hub), chat, text, now_ms],
        )
        .map_err(unavailable)?;
    if known == 0 {
        return Err(no_chat());
    }
    Ok(c.last_insert_rowid())
}

/// Adds an entry a person wrote.
pub fn add_memory(hub: &Path, text: &str, now_ms: i64) -> Result<i64, Refused> {
    let text = memory_text(text)?;
    with_room(hub, |c, key| {
        c.execute(
            "INSERT INTO assistant_memory(hub, state, text, at_ms) VALUES(?1, 'saved', ?2, ?3)",
            params![key, text, now_ms],
        )?;
        Ok(c.last_insert_rowid())
    })
}

/// A person saves a proposed entry.
pub fn save_memory(hub: &Path, id: i64) -> Result<(), Refused> {
    let saved = with_room(hub, |c, key| {
        c.execute(
            "UPDATE assistant_memory SET state = 'saved'
             WHERE hub = ?1 AND id = ?2 AND state = 'proposed'",
            params![key, id],
        )
    })?;
    if saved == 0 {
        return Err(no_memory());
    }
    Ok(())
}

/// Runs `write` when one more saved entry fits.
fn with_room<T>(
    hub: &Path,
    write: impl FnOnce(&Connection, &str) -> rusqlite::Result<T>,
) -> Result<T, Refused> {
    let key = db::key(hub);
    let mut c = open()?;
    let tx = db::immediate(&mut c).map_err(unavailable)?;
    let saved: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM assistant_memory WHERE hub = ?1 AND state = 'saved'",
            [&key],
            |r| r.get(0),
        )
        .map_err(unavailable)?;
    if saved >= MEMORY_ENTRIES as i64 {
        let message = format!("Memory is full: {MEMORY_ENTRIES} entries. Remove one first.");
        return Err(refuse(409, "memory_full", message));
    }
    let out = write(&tx, &key).map_err(unavailable)?;
    tx.commit().map_err(unavailable)?;
    Ok(out)
}

fn no_memory() -> Refused {
    refuse(404, "no_memory", "This memory entry does not exist.")
}

pub fn edit_memory(hub: &Path, id: i64, text: &str) -> Result<(), Refused> {
    let text = memory_text(text)?;
    change_memory(
        "UPDATE assistant_memory SET text = ?3 WHERE hub = ?1 AND id = ?2",
        params![db::key(hub), id, text],
    )
}

pub fn remove_memory(hub: &Path, id: i64) -> Result<(), Refused> {
    change_memory(
        "DELETE FROM assistant_memory WHERE hub = ?1 AND id = ?2",
        params![db::key(hub), id],
    )
}

fn change_memory(sql: &str, values: &[&dyn rusqlite::ToSql]) -> Result<(), Refused> {
    match open()?.execute(sql, values).map_err(unavailable)? {
        0 => Err(no_memory()),
        _ => Ok(()),
    }
}

/// Removes every entry, the proposed ones too.
pub fn clear_memory(hub: &Path) -> Result<(), Refused> {
    open()?
        .execute(
            "DELETE FROM assistant_memory WHERE hub = ?1",
            [db::key(hub)],
        )
        .map(drop)
        .map_err(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const NOW: i64 = 1_000_000;

    /// A hub with task `t-0001` and a chat.
    fn hub(name: &str) -> (PathBuf, String) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-assistant-{name}-{}", util::uniq()));
        std::fs::create_dir_all(&d).unwrap();
        let (home, hub) = (d.join("home"), d.join("hub"));
        crate::hub::init(&home, &hub, Some("Hub")).unwrap();
        let hub = hub.canonicalize().unwrap();
        task::new(&hub, "Export", "Too slow", TaskType::Feature, vec![]).unwrap();
        let chat = new_chat(&hub, "Why?", NOW).unwrap();
        (hub, chat)
    }

    fn open_intent(hub: &Path) -> String {
        let v = intent::start(hub, "cli", "Work", None).unwrap();
        v["id"].as_str().unwrap().to_owned()
    }

    fn start_session(hub: &Path, chat: &str) -> SessionStart {
        session_started(hub, chat, Path::new("/c"), terminal::Mode::Manual, NOW).unwrap()
    }

    fn end_reason(hub: &Path, chat: &str) -> Option<String> {
        let sql = "SELECT reason FROM assistant_sessions WHERE hub = ?1 AND chat = ?2";
        let row = params![db::key(hub), chat];
        open().unwrap().query_row(sql, row, |r| r.get(0)).unwrap()
    }

    #[test]
    fn session_start_adds_its_chat_and_never_takes_an_old_one() {
        let (hub, old) = hub("session-start");

        let followed = SessionStart::Followed { note: false };
        assert_eq!(start_session(&hub, "new"), followed);
        assert_eq!(start_session(&hub, &old), SessionStart::OldChat);

        assert!(has_session(&hub, "new").unwrap());
        assert!(!has_session(&hub, &old).unwrap());
        assert!(require_chat(&hub, "new").is_ok());
    }

    #[test]
    fn session_keeps_its_first_end_until_it_starts_again() {
        let (hub, _) = hub("session-end");
        start_session(&hub, "a");
        start_session(&hub, "b");

        session_ended(&hub, "a", "ended", NOW).unwrap();
        end_lost_sessions(&hub, NOW).unwrap();

        assert_eq!(end_reason(&hub, "a").as_deref(), Some("ended"));
        assert_eq!(end_reason(&hub, "b").as_deref(), Some("hub_restarted"));
        start_session(&hub, "b");
        assert_eq!(end_reason(&hub, "b"), None);
    }

    #[test]
    fn stop_is_kept_over_a_new_start_until_claude_was_told() {
        let (hub, _) = hub("session-stop");
        start_session(&hub, "a");

        save_stop(&hub, "a", Some(NOW)).unwrap();
        session_ended(&hub, "a", "ended", NOW).unwrap();
        assert_eq!(
            start_session(&hub, "a"),
            SessionStart::Followed { note: true }
        );

        save_stop(&hub, "a", None).unwrap();
        assert_eq!(
            start_session(&hub, "a"),
            SessionStart::Followed { note: false }
        );
    }

    #[test]
    fn messages_under_way_when_the_hub_stopped_are_not_taken() {
        let (hub, chat) = hub("deliveries");
        let states = [
            (Delivery::Sending, "not_taken"),
            (Delivery::Waiting, "not_taken"),
            (Delivery::Delivered, "delivered"),
            (Delivery::NotConfirmed, "not_confirmed"),
        ];
        let add = || {
            let (role, state) = (Role::Person, MessageState::Done);
            add_message(&hub, &chat, role, state, "kept text", NOW).unwrap()
        };
        let ids = states.map(|(delivery, _)| {
            let id = add();
            save_delivery(&hub, id, delivery).unwrap();
            id
        });

        end_lost_deliveries(&hub).unwrap();

        let shown = messages(&hub, &chat, 0).unwrap();
        for (id, (_, after)) in ids.into_iter().zip(states) {
            let rows = shown.as_array().unwrap();
            let row = rows.iter().find(|m| m["id"] == id).unwrap();
            assert_eq!(
                (&row["state"], &row["text"]),
                (&json!(after), &json!("kept text"))
            );
        }
    }

    #[test]
    fn deleted_chat_leaves_no_session() {
        let (hub, _) = hub("session-delete");
        start_session(&hub, "a");

        delete_chat(&hub, "a").unwrap();

        assert!(!has_session(&hub, "a").unwrap());
    }

    /// Everything a proposal could change: tasks, intents with their history, and runner rows.
    fn hub_state(hub: &Path) -> Value {
        let intents = intent::status(hub, None).unwrap();
        let ids = intents.as_array().cloned().unwrap_or_default();
        let states: Value = ids
            .iter()
            .map(|i| intent::state(hub, i["id"].as_str().unwrap()).unwrap())
            .collect();
        let runs: Value = runner::all(hub).iter().map(|(_, r)| r.to_json()).collect();
        json!([task::list(hub).unwrap(), states, runs])
    }

    fn audit_lines(hub: &Path) -> Vec<Value> {
        audit::lines(Scope::Hub(hub), AUDIT_LOG).unwrap()
    }

    /// AC12: nothing changes before the confirmation; after it the change is there once, with the
    /// person and the Assistant on record; a second confirmation is a 409. Returns the target.
    fn confirmed_once(hub: &Path, chat: &str, action: Value) -> String {
        let before = hub_state(hub);
        let audited = audit_lines(hub).len();
        let id = propose(hub, chat, &action, NOW).unwrap();
        assert_eq!(hub_state(hub), before, "{action} acted before a person");
        let done = confirm(hub, id, "ann", NOW + 1).unwrap();
        let target = done["result"].as_str().unwrap().to_owned();
        let after = hub_state(hub);
        assert_ne!(after, before, "{action}");
        let lines = audit_lines(hub);
        assert_eq!(lines.len(), audited + 1);
        let line = lines.last().unwrap();
        assert_eq!(
            [&line["by"], &line["via"], &line["action"], &line["target"]],
            [
                &json!("ann"),
                &json!("assistant"),
                &action["kind"],
                &json!(target)
            ]
        );
        assert_eq!(confirm(hub, id, "ann", NOW + 2).unwrap_err().status, 409);
        assert_eq!(hub_state(hub), after, "{action} acted twice");
        let shown = proposals(hub, chat, NOW).unwrap();
        assert_eq!(
            shown.as_array().unwrap().last().unwrap()["state"],
            "done",
            "{shown}"
        );
        target
    }

    #[test]
    fn confirm_task_kinds_change_the_task_once() {
        let (hub, chat) = hub("tasks");
        let created = confirmed_once(
            &hub,
            &chat,
            json!({"kind": "create_task", "title": "Slow export", "type": "bug", "description": "30 s"}),
        );
        let t = task::show(&hub, &created).unwrap();
        assert_eq!(
            [&t["title"], &t["type"], &t["description"]],
            ["Slow export", "bug", "30 s"]
        );
        let edit = json!({"kind": "edit_task", "task": "t-0001", "title": "Export faster"});
        confirmed_once(&hub, &chat, edit);
        let t = task::show(&hub, "t-0001").unwrap();
        assert_eq!(
            [&t["title"], &t["description"]],
            ["Export faster", "Too slow"]
        );
        let start = json!({"kind": "start", "task": "t-0001", "title": "Stream it"});
        let started = confirmed_once(&hub, &chat, start);
        let st = intent::state(&hub, &started).unwrap();
        assert_eq!(st["history"][0]["via"], "assistant", "{st}");
    }

    #[test]
    fn confirm_runner_kinds_are_in_the_history_of_the_intent() {
        let (hub, chat) = hub("runner");
        let id = open_intent(&hub);
        let recorded = |kind: &str| {
            let st = intent::state(&hub, &id).unwrap();
            let last = st["history"].as_array().unwrap().last().unwrap().clone();
            assert_eq!(
                [&last["action"], &last["by"], &last["via"]],
                [kind, "ann", "assistant"]
            );
        };
        confirmed_once(&hub, &chat, json!({"kind": "run", "intent": id}));
        recorded("run");
        confirmed_once(&hub, &chat, json!({"kind": "pause", "intent": id}));
        recorded("pause");
        runner::update(&hub, &id, |r| -> Result<_, ()> {
            let mut r = r.unwrap();
            r.state = "blocked".into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        confirmed_once(&hub, &chat, json!({"kind": "retry", "intent": id}));
        recorded("retry");
    }

    /// The last history entry of an intent is the person's, through the Assistant.
    fn last_by_ann(hub: &Path, id: &str, kind: &str) {
        let st = intent::state(hub, id).unwrap();
        let last = st["history"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            [&last["action"], &last["by"], &last["via"]],
            [kind, "ann", "assistant"]
        );
    }

    #[test]
    fn confirm_answers_the_pending_questions() {
        let (hub, chat) = hub("answer");
        let id = open_intent(&hub);
        crate::ask::ask(&hub, "cli", &id, &json!({"questions": [
            {"id": "env", "text": "Install a toolchain?", "options": ["Yes", "No"], "other": false}
        ]}))
        .unwrap();
        runner::run(&hub, &id, NOW).unwrap();
        runner::update(&hub, &id, |r| -> Result<_, ()> {
            let mut r = r.unwrap();
            r.state = "needs_input".into();
            Ok(r)
        })
        .unwrap()
        .unwrap();
        let answer = json!({"kind": "answer", "intent": id,
            "answers": {"env": {"choices": ["Yes"]}}, "note": "Use stable."});
        confirmed_once(&hub, &chat, answer);
        assert!(crate::ask::pending(&hub, &id).is_none());
        let written =
            std::fs::read_to_string(intent::intent_dir(&hub, &id).join("answers.md")).unwrap();
        assert!(
            written.contains("**A:** Yes") && written.contains("Use stable."),
            "{written}"
        );
        last_by_ann(&hub, &id, "answer");
    }

    #[test]
    fn confirm_approves_rejects_and_goes_back() {
        let (hub, chat) = hub("gate");
        let mut cfg = crate::config::load(&hub).unwrap();
        for stage in ["plan", "design"] {
            cfg["gates"][stage] = json!("human");
        }
        crate::config::write(&hub, &cfg).unwrap();
        let started = task::add_intent(&hub, "cli", "t-0001", "Work", None).unwrap();
        let id = started["id"].as_str().unwrap().to_owned();
        intent::tests::write_artifact(&hub, &id, "plan");
        intent::report(&hub, "cli", Some(&id), "plan").unwrap();
        let reject = json!({"kind": "reject", "intent": id, "stage": "plan", "reason": "Shorter."});
        confirmed_once(&hub, &chat, reject);
        assert_eq!(intent::current_of(&hub, &id).unwrap(), "plan");
        last_by_ann(&hub, &id, "reject");

        intent::report(&hub, "cli", Some(&id), "plan").unwrap();
        let approve = json!({"kind": "approve", "intent": id, "stage": "plan"});
        confirmed_once(&hub, &chat, approve);
        assert_eq!(intent::current_of(&hub, &id).unwrap(), "design");
        last_by_ann(&hub, &id, "approve");

        let back = json!({"kind": "go_back", "intent": id, "to": "plan", "reason": "Rethink."});
        confirmed_once(&hub, &chat, back);
        assert_eq!(intent::current_of(&hub, &id).unwrap(), "plan");
        last_by_ann(&hub, &id, "go_back");
    }

    /// AC12: an expired proposal, and one whose target changed or is gone, change nothing.
    #[test]
    fn confirm_refuses_expired_and_changed_proposals() {
        let (hub, chat) = hub("stale");
        let refused = |id: i64, now: i64, code: &str| {
            let before = hub_state(&hub);
            let e = confirm(&hub, id, "ann", now).unwrap_err();
            assert_eq!((e.status, e.code), (409, code));
            assert_eq!(hub_state(&hub), before);
        };
        let edit = json!({"kind": "edit_task", "task": "t-0001", "title": "New"});
        let old = propose(&hub, &chat, &edit, NOW).unwrap();
        refused(old, NOW + EXPIRES_MS, "expired");
        assert_eq!(
            proposals(&hub, &chat, NOW + EXPIRES_MS).unwrap()[0]["state"],
            "expired"
        );

        let description = Some("Another text".to_owned());
        let by_a_person = Edit {
            description,
            ..Edit::default()
        };
        task::update(&hub, "t-0001", by_a_person).unwrap();
        refused(old, NOW, "changed");

        let id = open_intent(&hub);
        let run = propose(&hub, &chat, &json!({"kind": "run", "intent": id}), NOW).unwrap();
        runner::run(&hub, &id, NOW).unwrap();
        refused(run, NOW, "changed");

        let gone = propose(&hub, &chat, &edit, NOW).unwrap();
        assert_eq!(task::mark_deleted(&hub, "t-0001", &[]), Ok(vec![]));
        refused(gone, NOW, "changed");
        assert!(audit_lines(&hub).is_empty());
    }

    /// A crash between the claim and the result: the proposal never runs again.
    #[test]
    fn confirm_after_a_crash_does_not_act_again() {
        let (hub, chat) = hub("crash");
        let create = json!({"kind": "create_task", "title": "Once"});
        let id = propose(&hub, &chat, &create, NOW).unwrap();
        claim(&hub, id, NOW).unwrap();
        assert_eq!(confirm(&hub, id, "ann", NOW).unwrap_err().code, "not_open");
        assert_eq!(proposals(&hub, &chat, NOW).unwrap()[0]["state"], "claimed");
        assert_eq!(task::list(&hub).unwrap().as_array().unwrap().len(), 1);
    }

    #[test]
    fn confirm_keeps_why_the_action_failed_and_dismiss_closes() {
        let (hub, chat) = hub("failed");
        let id = open_intent(&hub);
        let pause = json!({"kind": "pause", "intent": id});
        let failed = propose(&hub, &chat, &pause, NOW).unwrap();
        assert_eq!(
            confirm(&hub, failed, "ann", NOW).unwrap_err().code,
            "not_managed"
        );
        let dismissed = propose(&hub, &chat, &pause, NOW).unwrap();
        dismiss(&hub, dismissed).unwrap();
        assert_eq!(dismiss(&hub, dismissed).unwrap_err().status, 409);
        assert_eq!(
            confirm(&hub, dismissed, "ann", NOW).unwrap_err().status,
            409
        );
        let shown = proposals(&hub, &chat, NOW).unwrap();
        assert_eq!(
            [&shown[0]["state"], &shown[0]["error"], &shown[1]["state"]],
            ["failed", "not managed", "dismissed"]
        );
        assert!(audit_lines(&hub).is_empty());
    }

    /// AC13: everything else is refused and stores nothing.
    #[test]
    fn proposal_of_unknown_kind_is_listed_and_cannot_be_confirmed() {
        let (hub, chat) = hub("unknown");
        let old = json!({"action": {"kind": "old_kind", "text": "x"}, "target": null});
        let c = open().unwrap();
        c.execute(
            "INSERT INTO assistant_actions(hub, chat, state, at_ms, json)
             VALUES(?1, ?2, 'open', ?3, ?4)",
            params![db::key(&hub), chat, NOW, old.to_string()],
        )
        .unwrap();
        let id = c.last_insert_rowid();

        let refused = confirm(&hub, id, "ann", NOW).unwrap_err();

        assert_eq!((refused.status, refused.code), (409, "no_longer_available"));
        let listed = proposals(&hub, &chat, NOW).unwrap();
        assert_eq!(listed[0]["state"], "unavailable", "{listed}");
        assert_eq!(listed[0]["action"]["kind"], "old_kind");
        assert!(audit_lines(&hub).is_empty());
    }

    #[test]
    fn propose_refuses_other_kinds_and_unknown_fields() {
        let (hub, chat) = hub("kinds");
        let id = open_intent(&hub);
        for kind in [
            "back", "skip", "close", "decide", "merge", "delete", "settings", "resume", "other", "",
        ] {
            let e = propose(&hub, &chat, &json!({"kind": kind, "intent": id}), NOW).unwrap_err();
            assert_eq!(e.status, 400, "{kind}");
        }
        for bad in [
            json!("run"),
            json!({"kind": "run"}),
            json!({"kind": "run", "intent": id, "stage": "deploy"}),
            json!({"kind": "create_task", "title": " "}),
            json!({"kind": "create_task", "title": "x", "type": "epic"}),
            json!({"kind": "create_task", "title": "x", "status": "Done"}),
            json!({"kind": "edit_task", "task": "t-0001", "repo_hints": "a"}),
            json!({"kind": "approve", "intent": id}),
            json!({"kind": "approve", "intent": id, "stage": "deploy"}),
            json!({"kind": "approve", "intent": id, "stage": "nope"}),
            json!({"kind": "reject", "intent": id, "stage": "plan"}),
            json!({"kind": "go_back", "intent": id, "to": "plan", "reason": " "}),
            json!({"kind": "answer", "intent": id}),
            json!({"kind": "answer", "intent": id, "answers": "yes"}),
        ] {
            let e = propose(&hub, &chat, &bad, NOW).unwrap_err();
            assert_eq!(e.status, 400, "{bad}");
        }
        for missing in [
            json!({"kind": "run", "intent": "../x"}),
            json!({"kind": "edit_task", "task": "t-0009"}),
        ] {
            let e = propose(&hub, &chat, &missing, NOW).unwrap_err();
            assert_eq!(e.status, 404, "{missing}");
        }
        let run = json!({"kind": "run", "intent": id});
        assert_eq!(
            propose(&hub, "no-chat", &run, NOW).unwrap_err().code,
            "no_chat"
        );
        assert_eq!(proposals(&hub, &chat, NOW).unwrap(), json!([]));
    }

    /// AC10: only what a person saved is for a prompt; Clear removes everything.
    #[test]
    fn memory_is_saved_by_a_person_only() {
        let (hub, chat) = hub("memory");
        let id = propose_memory(&hub, &chat, " Small tasks. ", NOW).unwrap();
        assert!(saved_memory(&hub).unwrap().is_empty());
        save_memory(&hub, id).unwrap();
        assert_eq!(save_memory(&hub, id).unwrap_err().status, 404);
        assert_eq!(saved_memory(&hub).unwrap(), ["Small tasks."]);
        edit_memory(&hub, id, "Tiny tasks.").unwrap();
        let own = add_memory(&hub, "Ask Ann.", NOW).unwrap();
        assert_eq!(saved_memory(&hub).unwrap(), ["Tiny tasks.", "Ask Ann."]);
        remove_memory(&hub, own).unwrap();
        assert_eq!(remove_memory(&hub, own).unwrap_err().status, 404);
        propose_memory(&hub, &chat, "Waits", NOW).unwrap();
        clear_memory(&hub).unwrap();
        assert_eq!(memory(&hub).unwrap(), json!([]));
    }

    #[test]
    fn memory_has_limits() {
        let (hub, chat) = hub("memory-limits");
        let long = "é".repeat(MEMORY_CHARS);
        for _ in 0..MEMORY_ENTRIES {
            add_memory(&hub, &long, NOW).unwrap();
        }
        assert_eq!(add_memory(&hub, "x", NOW).unwrap_err().code, "memory_full");
        let proposed = propose_memory(&hub, &chat, "x", NOW).unwrap();
        assert_eq!(save_memory(&hub, proposed).unwrap_err().code, "memory_full");
        for bad in ["  ".to_owned(), format!("{long}x")] {
            assert_eq!(add_memory(&hub, &bad, NOW).unwrap_err().status, 400);
            assert_eq!(edit_memory(&hub, proposed, &bad).unwrap_err().status, 400);
        }
    }

    #[test]
    fn chats_keep_their_messages_until_deleted() {
        let (hub, chat) = hub("chats");
        let other = new_chat(&hub, "Other", NOW + 1).unwrap();
        add_message(&hub, &chat, Role::Person, MessageState::Done, "Hi", NOW + 2).unwrap();
        let reply = add_message(
            &hub,
            &chat,
            Role::Assistant,
            MessageState::Writing,
            "",
            NOW + 3,
        )
        .unwrap();
        write_message(&hub, reply, MessageState::Writing, "Hel").unwrap();
        let listed = chats(&hub).unwrap();
        assert_eq!(
            [&listed[0]["id"], &listed[1]["id"]],
            [&json!(chat), &json!(other)]
        );
        interrupt_messages(&hub).unwrap();
        write_message(&hub, reply, MessageState::Done, "too late").unwrap();
        let from_reply = messages(&hub, &chat, reply).unwrap();
        assert_eq!(from_reply.as_array().unwrap().len(), 1);
        assert_eq!(
            [&from_reply[0]["state"], &from_reply[0]["text"]],
            ["interrupted", "Hel"]
        );

        let create = json!({"kind": "create_task", "title": "x"});
        propose(&hub, &chat, &create, NOW).unwrap();
        propose_memory(&hub, &chat, "x", NOW).unwrap();
        delete_chat(&hub, &chat).unwrap();
        assert_eq!(messages(&hub, &chat, 0).unwrap(), json!([]));
        assert_eq!(proposals(&hub, &chat, NOW).unwrap(), json!([]));
        assert_eq!(memory(&hub).unwrap(), json!([]));
        assert_eq!(delete_chat(&hub, &chat).unwrap_err().status, 404);
        assert_eq!(chats(&hub).unwrap().as_array().unwrap().len(), 1);
    }
}

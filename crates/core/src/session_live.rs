//! What a running hub session does right now: its main agent and its subagents with their context
//! size, state and compactions. [`Live`] follows the session's stream events, [`Reader`] its
//! transcripts; the runner stores the merged view in `session_live`, one row per intent, and the
//! board reads it. An unknown number is `null`, never 0. Compiled on every OS; only the runner
//! (Unix) writes a view.

use crate::{db, runner, session_usage, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The id of the main session in the view; a subagent has its task id.
pub const MAIN: &str = "main";

/// The final states of a subagent, in `task_updated` and `task_notification`.
const FINAL: [&str; 4] = ["completed", "failed", "killed", "stopped"];

/// A subagent that works now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subagent {
    pub name: Option<String>,
    background: bool,
    /// When the runner first saw it.
    pub started_at: Option<i64>,
}

/// The answer to a control request.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Success(Value),
    Rejected(String),
}

/// Where the main turn stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Turn {
    #[default]
    Open,
    /// Its `result` came while a subagent still worked: another turn follows.
    Waiting,
    /// Its `result` came with no subagent active: the session's last one.
    Over,
}

/// How long a finished main turn may wait for the next one after its last subagent ended.
const NEXT_TURN_MS: i64 = 60_000;

/// When the runner closes the session's stdin, which ends the session.
#[derive(Debug, Default)]
pub struct Closing {
    idle_since: Option<i64>,
}

impl Closing {
    /// Whether to close now: at the last `result`, or 60 seconds after the last subagent ended
    /// when no new turn began.
    pub fn due(&mut self, live: &Live, now_ms: i64) -> bool {
        let idle = live.turn == Turn::Waiting && live.subagents.is_empty();
        if !idle {
            self.idle_since = None;
            return live.turn == Turn::Over;
        }
        now_ms - *self.idle_since.get_or_insert(now_ms) >= NEXT_TURN_MS
    }
}

/// The state of a session from its stream-json events. No I/O and no clock.
#[derive(Debug, Default)]
pub struct Live {
    compacting: bool,
    turn: Turn,
    subagents: BTreeMap<String, Subagent>,
    model: Option<String>,
    windows: HashMap<String, u64>,
    replies: HashMap<String, Reply>,
}

impl Live {
    /// Takes in one stdout line; a line that is no known event changes nothing.
    pub fn observe(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match (v["type"].as_str(), v["subtype"].as_str()) {
            (Some("system"), Some("init")) => {
                self.turn = Turn::Open;
                if let Some(m) = v["model"].as_str() {
                    self.model = Some(m.to_owned());
                }
            }
            (Some("system"), Some("status")) => self.compacting = v["status"] == "compacting",
            (Some("system"), Some("task_started")) if v["task_type"] == "local_agent" => {
                self.enter(&v, v["is_backgrounded"] == true);
            }
            (Some("system"), Some("task_updated")) => self.leave(&v, &v["patch"]["status"]),
            (Some("system"), Some("task_notification")) => self.leave(&v, &v["status"]),
            (Some("system"), Some("background_tasks_changed")) => self.correct(&v["tasks"]),
            (Some("result"), _) => self.finish_turn(&v),
            (Some("control_response"), _) => self.keep_reply(&v["response"]),
            _ => {}
        }
    }

    fn enter(&mut self, task: &Value, background: bool) {
        let Some(id) = task["task_id"].as_str() else {
            return;
        };
        if self.turn == Turn::Over {
            self.turn = Turn::Waiting;
        }
        let agent = self.subagents.entry(id.to_owned()).or_default();
        agent.background = background;
        if let Some(name) = task["subagent_type"].as_str() {
            agent.name = Some(name.to_owned());
        }
    }

    fn leave(&mut self, event: &Value, status: &Value) {
        let ended = status.as_str().is_some_and(|s| FINAL.contains(&s));
        if let (true, Some(id)) = (ended, event["task_id"].as_str()) {
            self.subagents.remove(id);
        }
    }

    /// The list names background tasks only, so it never removes a foreground subagent.
    fn correct(&mut self, tasks: &Value) {
        let Some(tasks) = tasks.as_array() else {
            return;
        };
        let listed: Vec<&Value> = tasks
            .iter()
            .filter(|t| t["task_type"] == "local_agent")
            .collect();
        self.subagents
            .retain(|id, a| !a.background || listed.iter().any(|t| t["task_id"] == id.as_str()));
        for task in listed {
            self.enter(task, true);
        }
    }

    fn finish_turn(&mut self, result: &Value) {
        self.turn = if self.subagents.is_empty() {
            Turn::Over
        } else {
            Turn::Waiting
        };
        for (model, usage) in result["modelUsage"].as_object().into_iter().flatten() {
            if let Some(n) = usage["contextWindow"].as_u64().filter(|n| *n > 0) {
                self.windows.insert(plain_model(model).to_owned(), n);
            }
        }
    }

    fn keep_reply(&mut self, r: &Value) {
        let Some(id) = r["request_id"].as_str() else {
            return;
        };
        let reply = if r["subtype"] == "success" {
            Reply::Success(r["response"].clone())
        } else {
            Reply::Rejected(r["error"].as_str().unwrap_or("no reason given").to_owned())
        };
        self.replies.insert(id.to_owned(), reply);
    }

    /// The answer to control request `id`, once.
    pub fn take_reply(&mut self, id: &str) -> Option<Reply> {
        self.replies.remove(id)
    }

    pub fn turn(&self) -> Turn {
        self.turn
    }

    pub fn subagents(&self) -> &BTreeMap<String, Subagent> {
        &self.subagents
    }

    /// Gives every subagent first seen since the last call its start time.
    pub fn mark_started(&mut self, now_ms: i64) {
        for a in self.subagents.values_mut() {
            a.started_at.get_or_insert(now_ms);
        }
    }

    /// The window of `model`: `main_window` when it is the main session's model, else the one last
    /// seen in a `result`.
    fn window(&self, model: Option<&str>, main_window: Option<u64>) -> Option<u64> {
        let model = plain_model(model?);
        if self.model.as_deref().map(plain_model) == Some(model) {
            return main_window;
        }
        self.windows.get(model).copied()
    }
}

/// A model id without its variant suffix (`claude-x[1m]`): transcripts leave it out.
fn plain_model(model: &str) -> &str {
    model.split('[').next().unwrap_or(model)
}

/// What the transcript of one agent says so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub tokens: Option<u64>,
    pub model: Option<String>,
    pub compactions: u64,
    /// The tokens before and after the newest compaction.
    pub last_compaction: Option<(Option<u64>, Option<u64>)>,
    /// How many model responses it got.
    pub steps: u64,
    last_response: Option<String>,
}

impl Context {
    fn read_line(&mut self, line: &[u8], main: bool) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if main && row["isSidechain"] == true {
            return;
        }
        if row["type"] == "system" && row["subtype"] == "compact_boundary" {
            let meta = &row["compactMetadata"];
            let (before, after) = (meta["preTokens"].as_u64(), meta["postTokens"].as_u64());
            self.compactions += 1;
            self.last_compaction = Some((before, after));
            self.tokens = after;
            return;
        }
        let message = &row["message"];
        // `<synthetic>` marks a message the CLI wrote itself, with no tokens.
        let model = message["model"].as_str().filter(|m| !m.starts_with('<'));
        let (true, Some(model)) = (row["type"] == "assistant", model) else {
            return;
        };
        self.model = Some(model.to_owned());
        self.tokens = context_tokens(&message["usage"]);
        // One response fills several rows with the same id.
        let id = message["id"].as_str();
        if id.is_none() || id != self.last_response.as_deref() {
            self.steps += 1;
            self.last_response = id.map(str::to_owned);
        }
    }
}

/// Input + cache read + cache creation of one response; unknown when a part is missing.
fn context_tokens(usage: &Value) -> Option<u64> {
    [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .try_fold(0u64, |sum, k| sum.checked_add(usage[*k].as_u64()?))
}

#[derive(Default)]
struct Cursor {
    offset: u64,
    context: Context,
}

/// Reads the transcripts of one session, each from where the last read ended.
pub struct Reader {
    config: PathBuf,
    session: String,
    main: Option<PathBuf>,
    files: HashMap<String, Cursor>,
}

impl Reader {
    /// `config` is Claude Code's configuration folder.
    pub fn new(config: PathBuf, session: String) -> Reader {
        Reader {
            config,
            session,
            main: None,
            files: HashMap::new(),
        }
    }

    /// Takes in the new full lines of the main transcript and of every subagent's.
    pub fn read(&mut self) {
        if self.main.is_none() {
            self.main = session_usage::runner_transcript(&self.config, &self.session);
        }
        let Some(main) = self.main.clone() else {
            return;
        };
        self.advance(MAIN, &main);
        for (source, path) in session_usage::subagent_files(&main, &self.session) {
            self.advance(source.trim_start_matches("agent-"), &path);
        }
    }

    fn advance(&mut self, agent: &str, path: &Path) {
        let cursor = self.files.entry(agent.to_owned()).or_default();
        // An unreadable file keeps what is known; the next tick tries again.
        let _ = cursor.advance(path, agent == MAIN);
    }

    /// What is known of an agent's context; `None` before its transcript was read.
    pub fn context(&self, agent: &str) -> Option<&Context> {
        self.files.get(agent).map(|c| &c.context)
    }
}

impl Cursor {
    fn advance(&mut self, path: &Path, main: bool) -> std::io::Result<()> {
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() <= self.offset {
            return Ok(());
        }
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut new = Vec::new();
        file.read_to_end(&mut new)?;
        // The rest after the last newline is a line still being written.
        let Some(end) = new.iter().rposition(|b| *b == b'\n') else {
            return Ok(());
        };
        for line in new[..end].split(|b| *b == b'\n') {
            self.context.read_line(line, main);
        }
        self.offset += end as u64 + 1;
        Ok(())
    }
}

/// The facts of the view that come from the runner itself.
pub struct Started<'a> {
    pub session: &'a str,
    pub started_at: i64,
    /// The main session's window; unknown until it answered `get_context_usage`.
    pub window: Option<u64>,
}

/// The view the board shows: the main session first, then each active subagent. `requested` are
/// the agents an open compaction request waits for.
pub fn build_view(
    live: &Live,
    reader: &Reader,
    started: &Started,
    requested: &HashSet<String>,
) -> Value {
    let waits = !live.subagents.is_empty();
    let agent = |id: &str, name: &str, state: &str, at: Option<i64>| {
        let c = reader.context(id).cloned().unwrap_or_default();
        let model = c
            .model
            .clone()
            .or_else(|| (id == MAIN).then(|| live.model.clone()).flatten());
        let window = if id == MAIN {
            started.window
        } else {
            live.window(model.as_deref(), started.window)
        };
        let state = if requested.contains(id) {
            "compact requested"
        } else {
            state
        };
        json!({"id": id, "name": name, "state": state, "model": model, "tokens": c.tokens,
            "window": window, "percent": percent(c.tokens, window),
            "compactions": c.compactions, "started_at": at})
    };
    let main_state = match (live.compacting, waits) {
        (true, _) => "compacting",
        (false, true) => "waiting",
        (false, false) => "running",
    };
    let mut agents = vec![agent(
        MAIN,
        "Main session",
        main_state,
        Some(started.started_at),
    )];
    for (id, a) in &live.subagents {
        let name = a.name.as_deref().unwrap_or("subagent");
        agents.push(agent(id, name, "running", a.started_at));
    }
    json!({"state": if live.compacting { "compacting" } else { "running" },
        "session": started.session, "started_at": started.started_at, "agents": agents})
}

fn percent(tokens: Option<u64>, window: Option<u64>) -> Option<u64> {
    let (tokens, window) = (tokens?, window.filter(|w| *w > 0)?);
    Some((tokens as f64 * 100.0 / window as f64).round() as u64)
}

/// The stored row of one intent. The runner writes `view`; the board only adds a `request`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub session: Option<String>,
    pub view: Value,
    pub request: Value,
}

impl Row {
    fn from_text(text: &str) -> Row {
        let mut v: Value = serde_json::from_str(text).unwrap_or_default();
        Row {
            session: v["session"].as_str().map(str::to_owned),
            view: v["view"].take(),
            request: v["request"].take(),
        }
    }

    fn to_text(&self) -> String {
        json!({"session": self.session, "view": self.view, "request": self.request}).to_string()
    }
}

/// The intent's row; `None` when no session of this version ran.
pub fn load(hub: &Path, id: &str) -> Result<Option<Row>, String> {
    load_in(&db::open_default()?, hub, id)
}

fn load_in(c: &Connection, hub: &Path, id: &str) -> Result<Option<Row>, String> {
    c.query_row(
        "SELECT json FROM session_live WHERE hub = ?1 AND intent = ?2",
        params![db::key(hub), id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map(|text| text.map(|t| Row::from_text(&t)))
    .map_err(|e| format!("cannot read the session view of {id}: {e}"))
}

/// Read-change-write in one IMMEDIATE transaction: the runner and the board write the same row.
/// `f` must not open the database. Writes only when `f` changed something.
pub fn update<T>(hub: &Path, id: &str, f: impl FnOnce(&mut Row) -> T) -> Result<T, String> {
    if !util::valid_id(id) {
        return Err(format!("invalid intent id: {id}"));
    }
    let fail = |e: rusqlite::Error| format!("cannot write the session view of {id}: {e}");
    let mut c = db::open_default()?;
    let tx = db::immediate(&mut c).map_err(fail)?;
    let old = load_in(&tx, hub, id)?.unwrap_or_default();
    let mut new = old.clone();
    let out = f(&mut new);
    if new != old {
        tx.execute(
            "INSERT OR REPLACE INTO session_live(hub, intent, json) VALUES(?1, ?2, ?3)",
            params![db::key(hub), id, new.to_text()],
        )
        .map_err(fail)?;
        tx.commit().map_err(fail)?;
    }
    Ok(out)
}

/// Shows the intent's session as ended. An intent without a session keeps having none.
pub fn end(hub: &Path, id: &str, now_ms: i64) -> Result<(), String> {
    update(hub, id, |row| {
        if !row.view.is_object() || row.view["state"] == "ended" {
            return;
        }
        row.view["state"] = json!("ended");
        row.view["ended_at"] = json!(now_ms);
        for agent in row.view["agents"].as_array_mut().into_iter().flatten() {
            agent["state"] = json!("ended");
        }
    })
}

/// Why no session is shown as running.
const NO_SESSION: &str = "No hub session is running for this intent. A session you started yourself in a terminal is not shown here: use /context, /status and /compact in that terminal.";
const NOT_ON_WINDOWS: &str =
    "Not available on Windows: the hub runs sessions on Linux and macOS only.";

/// What the board and `dtech-aidlc session <id>` show: `{session, request, reason}`. `session` is
/// the running or the last one, null when there was none; `reason` says why none is running.
pub fn view(hub: &Path, id: &str, now_ms: i64) -> Result<Value, runner::Error> {
    if !runner::exists(hub, id) {
        return Err((404, "no_intent"));
    }
    let unavailable = |_| (500, "session_unavailable");
    let row = load(hub, id).map_err(unavailable)?.unwrap_or_default();
    let runs = runner::load(hub, id)
        .map_err(unavailable)?
        .is_some_and(|r| r.state == "running");
    let mut session = row.view;
    let until = session["ended_at"].as_i64().unwrap_or(now_ms);
    // `get_mut`: indexing a null view would turn it into an object.
    let agents = session.get_mut("agents").and_then(Value::as_array_mut);
    for agent in agents.into_iter().flatten() {
        let elapsed = agent["started_at"].as_i64().map(|at| (until - at).max(0));
        agent["elapsed_ms"] = json!(elapsed);
    }
    let shown = runs && session.is_object() && session["state"] != "ended";
    let reason = match (cfg!(windows), shown) {
        (true, _) => Some(NOT_ON_WINDOWS),
        (false, false) => Some(NO_SESSION),
        (false, true) => None,
    };
    Ok(json!({"session": session, "request": row.request, "reason": reason}))
}

/// Drops the row through `c`, with the runner state of the same intent.
pub(crate) fn forget_in(c: &Connection, hub: &Path, id: &str) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM session_live WHERE hub = ?1 AND intent = ?2",
        params![db::key(hub), id],
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(subtype: &str, mut rest: Value) -> String {
        rest["type"] = json!("system");
        rest["subtype"] = json!(subtype);
        rest.to_string()
    }

    fn started(id: &str, background: bool) -> String {
        system(
            "task_started",
            json!({"task_id": id, "task_type": "local_agent", "is_backgrounded": background,
                "subagent_type": "builder"}),
        )
    }

    fn background(ids: &[&str]) -> String {
        let tasks: Vec<Value> = ids
            .iter()
            .map(|i| json!({"task_id": i, "task_type": "local_agent"}))
            .collect();
        system("background_tasks_changed", json!({"tasks": tasks}))
    }

    fn live(lines: &[String]) -> Live {
        let mut l = Live::default();
        for line in lines {
            l.observe(line);
        }
        l
    }

    fn ids(l: &Live) -> Vec<&str> {
        l.subagents.keys().map(String::as_str).collect()
    }

    fn response(id: &str, usage: Value) -> String {
        json!({"type": "assistant", "message": {"id": id, "model": "claude-x", "usage": usage}})
            .to_string()
    }

    fn usage(input: u64, read: u64, created: u64) -> Value {
        json!({"input_tokens": input, "cache_read_input_tokens": read,
            "cache_creation_input_tokens": created, "output_tokens": 9})
    }

    fn boundary(before: u64, after: u64) -> String {
        json!({"type": "system", "subtype": "compact_boundary",
            "compactMetadata": {"preTokens": before, "postTokens": after}})
        .to_string()
    }

    fn context(lines: &[String]) -> Context {
        let mut c = Context::default();
        for l in lines {
            c.read_line(l.as_bytes(), true);
        }
        c
    }

    const SESSION: &str = "11111111-2222-4333-8444-555555555555";

    /// A Claude configuration folder with an empty project; the project's path is second.
    fn config(name: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("dtech-aidlc-live-{name}-{}", util::uniq()));
        let project = d.join("projects/p");
        std::fs::create_dir_all(project.join(SESSION).join("subagents")).unwrap();
        (d.canonicalize().unwrap(), project)
    }

    #[test]
    fn observe_foreground_subagent_listed_until_its_final_status() {
        let mut l = live(&[started("fg", false), started("bg", true)]);
        l.observe(&background(&[]));
        assert_eq!(ids(&l), ["fg"], "the list only corrects background members");
        l.observe(&system(
            "task_updated",
            json!({"task_id": "fg", "patch": {"status": "running"}}),
        ));
        assert_eq!(ids(&l), ["fg"]);
        l.observe(&system(
            "task_updated",
            json!({"task_id": "fg", "patch": {"status": "completed"}}),
        ));
        assert!(ids(&l).is_empty());
    }

    #[test]
    fn observe_background_list_adds_a_missing_subagent() {
        let mut l = live(&[background(&["b1"])]);
        assert_eq!(ids(&l), ["b1"]);
        l.observe(&system(
            "task_notification",
            json!({"task_id": "b1", "status": "stopped"}),
        ));
        assert!(ids(&l).is_empty());
    }

    #[test]
    fn observe_other_task_types_and_noise_change_nothing() {
        let shell = system(
            "task_started",
            json!({"task_id": "s", "task_type": "local_bash", "is_backgrounded": true}),
        );
        let l = live(&[shell, "plain text".into(), "{\"type\":3}".into()]);
        assert!(ids(&l).is_empty());
        assert_eq!(l.turn(), Turn::Open);
    }

    #[test]
    fn observe_result_with_active_subagent_waits_for_the_next_turn() {
        let result = json!({"type": "result"}).to_string();
        let mut l = live(&[started("a", true), result.clone()]);
        assert_eq!(l.turn(), Turn::Waiting);
        l.observe(&background(&[]));
        assert_eq!(l.turn(), Turn::Waiting);
        l.observe(&system("init", json!({"model": "claude-x"})));
        assert_eq!(l.turn(), Turn::Open);
        l.observe(&result);
        assert_eq!(l.turn(), Turn::Over);
    }

    #[test]
    fn closing_counts_60_seconds_from_the_last_subagents_end() {
        let mut l = live(&[started("a", false), json!({"type": "result"}).to_string()]);
        let mut c = Closing::default();
        assert!(!c.due(&l, 0) && !c.due(&l, 500_000), "a subagent works");
        l.observe(&system(
            "task_notification",
            json!({"task_id": "a", "status": "failed"}),
        ));
        assert!(!c.due(&l, 500_001));
        assert!(!c.due(&l, 560_000));
        assert!(c.due(&l, 560_001));
    }

    #[test]
    fn closing_new_turn_cancels_the_wait() {
        let mut l = live(&[started("a", false), json!({"type": "result"}).to_string()]);
        l.observe(&system(
            "task_notification",
            json!({"task_id": "a", "status": "completed"}),
        ));
        let mut c = Closing::default();
        assert!(!c.due(&l, 0));
        l.observe(&system("init", json!({})));
        assert!(!c.due(&l, 100_000));
        l.observe(&json!({"type": "result"}).to_string());
        assert!(c.due(&l, 100_001), "the last result closes at once");
    }

    #[test]
    fn observe_control_replies_are_taken_once() {
        let ok = json!({"type": "control_response", "response":
            {"subtype": "success", "request_id": "a", "response": {"rawMaxTokens": 5}}});
        let no = json!({"type": "control_response", "response":
            {"subtype": "error", "request_id": "b", "error": "unknown request"}});
        let mut l = live(&[ok.to_string(), no.to_string()]);
        assert_eq!(
            l.take_reply("a"),
            Some(Reply::Success(json!({"rawMaxTokens": 5})))
        );
        assert_eq!(l.take_reply("a"), None);
        assert_eq!(
            l.take_reply("b"),
            Some(Reply::Rejected("unknown request".into()))
        );
    }

    #[test]
    fn window_same_model_uses_the_main_window_and_others_the_last_result() {
        let l = live(&[
            system("init", json!({"model": "claude-x[1m]"})),
            json!({"type": "result", "modelUsage": {"claude-y": {"contextWindow": 200_000}}})
                .to_string(),
        ]);
        assert_eq!(l.window(Some("claude-x"), Some(7)), Some(7));
        assert_eq!(l.window(Some("claude-y"), Some(7)), Some(200_000));
        assert_eq!(l.window(Some("claude-z"), Some(7)), None);
        assert_eq!(l.window(None, Some(7)), None);
    }

    #[test]
    fn context_newest_response_sums_input_and_cache() {
        let c = context(&[
            response("m1", usage(1, 2, 3)),
            response("m2", usage(10, 20, 30)),
            response("m2", usage(10, 20, 30)),
        ]);
        assert_eq!((c.tokens, c.steps), (Some(60), 2));
    }

    #[test]
    fn context_missing_usage_is_unknown_never_zero() {
        assert_eq!(context(&[]).tokens, None);
        assert_eq!(context(&[response("m", json!({}))]).tokens, None);
        let synthetic = json!({"type": "assistant", "message": {"id": "s", "model": "<synthetic>",
            "usage": usage(0, 0, 0)}});
        let c = context(&[response("m", usage(5, 0, 0)), synthetic.to_string()]);
        assert_eq!(c.tokens, Some(5));
    }

    #[test]
    fn context_boundary_counts_and_uses_post_tokens_until_the_next_response() {
        let mut lines = vec![response("m1", usage(50_000, 0, 0)), boundary(50_020, 2_600)];
        let c = context(&lines);
        assert_eq!((c.tokens, c.compactions), (Some(2_600), 1));
        assert_eq!(c.last_compaction, Some((Some(50_020), Some(2_600))));
        lines.push(response("m2", usage(4_000, 0, 0)));
        assert_eq!(context(&lines).tokens, Some(4_000));
    }

    #[test]
    fn reader_takes_only_full_lines_and_goes_on_from_there() {
        let (config, project) = config("partial");
        let file = project.join(format!("{SESSION}.jsonl"));
        let second = response("m2", usage(200, 0, 0));
        let (head, tail) = second.split_at(20);
        let first = format!("{}\n{head}", response("m1", usage(100, 0, 0)));
        std::fs::write(&file, &first).unwrap();
        let mut r = Reader::new(config, SESSION.into());
        r.read();
        assert_eq!(r.context(MAIN).unwrap().tokens, Some(100));
        std::fs::write(&file, format!("{first}{tail}\n")).unwrap();
        r.read();
        let c = r.context(MAIN).unwrap();
        assert_eq!((c.tokens, c.steps), (Some(200), 2));
    }

    #[cfg(unix)]
    #[test]
    fn reader_refuses_symlinked_transcripts() {
        let (config, project) = config("symlink");
        let outside = config.join("outside.jsonl");
        std::fs::write(&outside, response("m", usage(9, 0, 0)) + "\n").unwrap();
        let link = |to: PathBuf| std::os::unix::fs::symlink(&outside, to).unwrap();
        link(project.join(SESSION).join("subagents/agent-a1.jsonl"));
        std::fs::write(project.join(format!("{SESSION}.jsonl")), "").unwrap();
        let mut r = Reader::new(config.clone(), SESSION.into());
        r.read();
        assert_eq!(r.context("a1"), None);

        std::fs::remove_file(project.join(format!("{SESSION}.jsonl"))).unwrap();
        link(project.join(format!("{SESSION}.jsonl")));
        let mut r = Reader::new(config, SESSION.into());
        r.read();
        assert_eq!(r.context(MAIN), None);
    }

    #[test]
    fn view_lists_main_and_subagents_with_unknown_as_null() {
        let (config, project) = config("view");
        std::fs::write(
            project.join(format!("{SESSION}.jsonl")),
            response("m", usage(250, 0, 0)) + "\n",
        )
        .unwrap();
        let mut reader = Reader::new(config, SESSION.into());
        reader.read();
        let mut l = live(&[
            system("init", json!({"model": "claude-x"})),
            started("a1", false),
        ]);
        l.mark_started(70);
        let started = Started {
            session: SESSION,
            started_at: 50,
            window: Some(1_000),
        };
        let v = build_view(&l, &reader, &started, &HashSet::new());
        assert_eq!(v["state"], "running");
        let (main, sub) = (&v["agents"][0], &v["agents"][1]);
        assert_eq!(
            [&main["tokens"], &main["window"], &main["percent"]],
            [&json!(250), &json!(1_000), &json!(25)]
        );
        assert_eq!(main["state"], "waiting");
        assert_eq!(
            [&sub["id"], &sub["name"], &sub["started_at"]],
            [&json!("a1"), &json!("builder"), &json!(70)]
        );
        for unknown in ["tokens", "window", "percent", "model"] {
            assert!(sub[unknown].is_null(), "{unknown}: {sub}");
        }
    }

    #[test]
    fn update_keeps_the_part_the_other_writer_wrote() {
        let hub = std::env::temp_dir().join(format!("dtech-aidlc-live-row-{}", util::uniq()));
        update(&hub, "x", |r| r.view = json!({"state": "running"})).unwrap();
        update(&hub, "x", |r| r.request = json!({"state": "requested"})).unwrap();
        let row = load(&hub, "x").unwrap().unwrap();
        assert_eq!(
            (&row.view["state"], &row.request["state"]),
            (&json!("running"), &json!("requested"))
        );
        runner::forget(&hub, "x").unwrap();
        assert_eq!(load(&hub, "x").unwrap(), None);
    }
}

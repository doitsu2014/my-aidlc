//! What a running hub session does right now: its main agent and its subagents with their context
//! size, state and compactions. [`Live`] follows the session's stream events, [`Reader`] its
//! transcripts; the runner stores the merged view in `session_live`, one row per intent, and the
//! board reads it. An unknown number is `null`, never 0. Compiled on every OS; only the runner
//! (Unix) writes a view.

use crate::ask::Refused;
use crate::{db, runner, session_usage, util};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The id of the main session in the view; a subagent has its task id.
pub const MAIN: &str = "main";
const MAIN_NAME: &str = "Main session";
const SUBAGENT_NAME: &str = "subagent";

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
        let idle = live.turn == Turn::Waiting && live.is_idle();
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
    /// The name of every subagent so far, also of those that ended.
    names: HashMap<String, String>,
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
            self.names.insert(id.to_owned(), name.to_owned());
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

    /// The main turn ended and no subagent works: only the end, or a next turn, can follow.
    pub fn is_idle(&self) -> bool {
        self.turn != Turn::Open && self.subagents.is_empty()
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
        for line in new_lines(path, &mut self.offset)?.split(|b| *b == b'\n') {
            self.context.read_line(line, main);
        }
        Ok(())
    }
}

/// The full lines of a transcript after `offset`, which moves on.
pub(crate) fn new_lines(path: &Path, offset: &mut u64) -> std::io::Result<Vec<u8>> {
    let mut new = Vec::new();
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() <= *offset {
        return Ok(new);
    }
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(*offset))?;
    file.read_to_end(&mut new)?;
    // The rest after the last newline is a line still being written.
    let end = new.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
    *offset += end as u64;
    new.truncate(end);
    Ok(new)
}

// ---- Compaction on request (spec, "Compaction request") ----

/// A target with less than this has little to gain.
const LEAST_TOKENS: u64 = 40_000;
/// The trigger never goes below this: a summary has to fit under it, or compactions repeat.
const LEAST_TRIGGER: u64 = 20_000;
const REQUEST_LIMIT_MS: i64 = 600_000;
/// How long the end of a session waits for the answer to the undo.
const UNDO_WAIT_MS: i64 = 10_000;
/// A target that took this many steps without compacting has a trigger that is too high.
const PATIENCE_STEPS: u64 = 2;

/// The override that forces nothing.
pub const NO_OVERRIDE: u64 = 100;

/// Why a request is not possible, or ended without a compaction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    NoSession,
    Finishing,
    AlreadyOpen,
    TooSmall,
    Rejected,
    TimedOut,
    TargetsEnded,
    MainTurnEnded,
    SessionEnded,
    WindowUnknown,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Refusal::NoSession => NO_SESSION,
            Refusal::Finishing => "The session is finishing.",
            Refusal::AlreadyOpen => "A compaction is already requested.",
            Refusal::TooSmall => {
                "Every agent that works now is under 40,000 tokens: there is little to gain."
            }
            Refusal::Rejected => {
                "This version of claude does not accept a compaction while it works."
            }
            Refusal::TimedOut => "Nothing was compacted within 10 minutes.",
            Refusal::TargetsEnded => "The agents to compact ended first.",
            Refusal::MainTurnEnded => "The main turn ended with no target active.",
            Refusal::SessionEnded => "The session ended first.",
            Refusal::WindowUnknown => "The size of the context window is not known yet.",
        }
    }
}

/// One agent as a compaction sees it. Agents that ended stay in the facts.
#[derive(Clone, Debug, Default)]
pub struct AgentFacts {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub tokens: Option<u64>,
    pub steps: u64,
    pub compactions: u64,
    pub last_compaction: Option<(Option<u64>, Option<u64>)>,
}

/// What a tick knows about the session.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub agents: Vec<AgentFacts>,
    pub turn: Turn,
    /// The window the override is a share of.
    pub window: Option<u64>,
    /// Nothing is left to do but to close stdin.
    pub finishing: bool,
    /// The answer to the last `SetPercent`: accepted or not.
    pub lowered: Option<bool>,
    /// An undo was accepted.
    pub undone: bool,
}

impl Facts {
    pub fn new(live: &Live, reader: &Reader, window: Option<u64>, finishing: bool) -> Facts {
        let ids = std::iter::once(MAIN).chain(
            reader
                .files
                .keys()
                .chain(
                    live.subagents
                        .keys()
                        .filter(|k| !reader.files.contains_key(*k)),
                )
                .map(String::as_str)
                .filter(|id| *id != MAIN),
        );
        let agents = ids
            .map(|id| {
                let c = reader.context(id).cloned().unwrap_or_default();
                let name = match live.names.get(id) {
                    _ if id == MAIN => MAIN_NAME,
                    Some(name) => name,
                    None => SUBAGENT_NAME,
                };
                AgentFacts {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    active: id != MAIN && live.subagents.contains_key(id),
                    tokens: c.tokens,
                    steps: c.steps,
                    compactions: c.compactions,
                    last_compaction: c.last_compaction,
                }
            })
            .collect();
        Facts {
            agents,
            turn: live.turn,
            window,
            finishing,
            ..Facts::default()
        }
    }

    /// The active subagents, or the main session when there are none.
    fn targets(&self) -> Vec<&AgentFacts> {
        let active: Vec<&AgentFacts> = self.agents.iter().filter(|a| a.active).collect();
        if active.is_empty() {
            self.agents.iter().filter(|a| a.id == MAIN).collect()
        } else {
            active
        }
    }
}

/// An agent that compacted during a request.
#[derive(Clone, Debug, PartialEq)]
pub struct Compacted {
    pub name: String,
    pub before: Option<u64>,
    pub after: Option<u64>,
}

/// How a request ended: done when an agent compacted.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub compacted: Vec<Compacted>,
    pub failure: Option<Refusal>,
    pub undo_confirmed: bool,
}

impl Outcome {
    pub fn failed(why: Refusal) -> Outcome {
        Outcome {
            compacted: vec![],
            failure: Some(why),
            undo_confirmed: true,
        }
    }

    fn write(&self, request: &mut Value) {
        let done = !self.compacted.is_empty();
        let agents: Vec<Value> = self
            .compacted
            .iter()
            .map(|c| json!({"name": c.name, "before": c.before, "after": c.after}))
            .collect();
        *request = json!({"state": if done { "done" } else { "failed" }, "at": request["at"],
            "compacted": agents,
            "reason": self.failure.filter(|_| !done).map(Refusal::text),
            "note": (!self.undo_confirmed).then_some("The session did not confirm the undo.")});
    }
}

/// What the runner has to do next for a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    SetPercent(u64),
    /// Sets the override to 100: no more forced compactions.
    Undo,
    Finish(Outcome),
}

#[derive(Debug)]
enum Phase {
    /// The override is low; `steps` of each target since the program accepted it.
    Lowered { steps: Option<HashMap<String, u64>> },
    Undoing {
        since: i64,
        failure: Option<Refusal>,
    },
}

/// One open request. Pure: the runner gives the facts and the time, and carries out the actions.
#[derive(Debug)]
pub struct Compaction {
    phase: Phase,
    started_at: i64,
    percent: u64,
    accepted_once: bool,
    targets: HashSet<String>,
    /// The compactions of each agent that are already counted.
    counted: HashMap<String, u64>,
    compacted: Vec<Compacted>,
}

fn least_percent(window: u64) -> u64 {
    (LEAST_TRIGGER * 100).div_ceil(window).max(1)
}

impl Compaction {
    /// Opens a request, with the first percent: half of the smallest eligible target.
    pub fn start(facts: &Facts, now_ms: i64) -> Result<(Compaction, Action), Refusal> {
        if facts.finishing || facts.turn == Turn::Over {
            return Err(Refusal::Finishing);
        }
        let targets = facts.targets();
        let smallest = smallest_eligible(targets.iter().map(|a| a.tokens))?;
        let window = facts
            .window
            .filter(|w| *w > 0)
            .ok_or(Refusal::WindowUnknown)?;
        let percent = (smallest / 2 * 100 / window).max(least_percent(window));
        let compaction = Compaction {
            phase: Phase::Lowered { steps: None },
            started_at: now_ms,
            percent,
            accepted_once: false,
            targets: targets.iter().map(|a| a.id.clone()).collect(),
            counted: facts
                .agents
                .iter()
                .map(|a| (a.id.clone(), a.compactions))
                .collect(),
            compacted: vec![],
        };
        Ok((compaction, Action::SetPercent(percent)))
    }

    /// The agents that are still to compact.
    pub fn waiting(&self) -> HashSet<String> {
        match self.phase {
            Phase::Lowered { .. } => self.targets.clone(),
            Phase::Undoing { .. } => HashSet::new(),
        }
    }

    pub fn step(&mut self, facts: &Facts, now_ms: i64) -> Vec<Action> {
        self.count(facts);
        if let Phase::Undoing { since, .. } = self.phase {
            let last_wait = facts.finishing && now_ms - since >= UNDO_WAIT_MS;
            return if facts.undone || last_wait {
                vec![Action::Finish(self.outcome(facts.undone))]
            } else {
                vec![Action::Undo]
            };
        }
        match facts.lowered {
            Some(false) if !self.accepted_once => {
                return vec![Action::Finish(Outcome::failed(Refusal::Rejected))]
            }
            Some(true) => {
                self.accepted_once = true;
                self.phase = Phase::Lowered {
                    steps: Some(steps_of(facts)),
                };
            }
            _ => {}
        }
        if let Some(failure) = self.over(facts, now_ms) {
            self.phase = Phase::Undoing {
                since: now_ms,
                failure,
            };
            return vec![Action::Undo];
        }
        self.halve(facts).into_iter().collect()
    }

    /// Whether the override has to go: `Some(None)` after a compaction, else why there was none.
    fn over(&self, facts: &Facts, now_ms: i64) -> Option<Option<Refusal>> {
        if !self.compacted.is_empty() {
            return Some(None);
        }
        if facts.lowered == Some(false) {
            return Some(Some(Refusal::Rejected));
        }
        if now_ms - self.started_at >= REQUEST_LIMIT_MS {
            return Some(Some(Refusal::TimedOut));
        }
        let active = facts
            .agents
            .iter()
            .any(|a| a.active && self.targets.contains(&a.id));
        match (active, facts.turn, self.targets.contains(MAIN)) {
            (true, ..) | (false, Turn::Open, true) => None,
            (false, Turn::Open, false) => Some(Some(Refusal::TargetsEnded)),
            (false, ..) => Some(Some(Refusal::MainTurnEnded)),
        }
    }

    /// Adds the agents that compacted since the last tick, targets or not.
    fn count(&mut self, facts: &Facts) {
        for a in &facts.agents {
            let counted = self.counted.entry(a.id.clone()).or_default();
            if a.compactions > *counted {
                *counted = a.compactions;
                let (before, after) = a.last_compaction.unwrap_or_default();
                self.compacted.push(Compacted {
                    name: a.name.clone(),
                    before,
                    after,
                });
            }
        }
    }

    /// A lower percent when a target went on without compacting: the tests did not settle which
    /// window the program divides by.
    fn halve(&mut self, facts: &Facts) -> Option<Action> {
        let Phase::Lowered { steps: Some(seen) } = &self.phase else {
            return None;
        };
        let went_on = facts.agents.iter().any(|a| {
            self.targets.contains(&a.id)
                && a.steps >= seen.get(&a.id).copied().unwrap_or(0) + PATIENCE_STEPS
        });
        let lower = (self.percent / 2).max(least_percent(facts.window?));
        if !went_on || lower >= self.percent {
            return None;
        }
        self.percent = lower;
        self.phase = Phase::Lowered { steps: None };
        Some(Action::SetPercent(lower))
    }

    fn outcome(&self, undo_confirmed: bool) -> Outcome {
        let failure = match self.phase {
            Phase::Undoing { failure, .. } => failure,
            Phase::Lowered { .. } => Some(Refusal::SessionEnded),
        };
        Outcome {
            compacted: self.compacted.clone(),
            failure,
            undo_confirmed,
        }
    }

    /// The outcome when the session is gone: no override is left that could be confirmed.
    pub fn abandoned(mut self, facts: &Facts) -> Outcome {
        self.count(facts);
        self.outcome(true)
    }
}

fn steps_of(facts: &Facts) -> HashMap<String, u64> {
    let steps = facts.agents.iter().map(|a| (a.id.clone(), a.steps));
    steps.collect()
}

fn smallest_eligible(tokens: impl Iterator<Item = Option<u64>>) -> Result<u64, Refusal> {
    tokens
        .flatten()
        .filter(|t| *t >= LEAST_TOKENS)
        .min()
        .ok_or(Refusal::TooSmall)
}

/// Asks for a compaction of the intent's running session; the runner acts on its next tick. A
/// refusal changes nothing.
pub fn request_compact(hub: &Path, id: &str, now_ms: i64) -> Result<(), Refused> {
    if !runner::exists(hub, id) {
        return Err(Refused {
            status: 404,
            code: "no_intent",
            message: format!("no intent {id}"),
        });
    }
    let unavailable = |message| Refused {
        status: 500,
        code: "session_unavailable",
        message,
    };
    let runs = runner::load(hub, id)
        .map_err(unavailable)?
        .is_some_and(|r| r.state == "running");
    update(hub, id, |row| {
        may_request(row, runs)?;
        row.request = json!({"state": "requested", "at": now_ms});
        Ok(())
    })
    .map_err(unavailable)?
    .map_err(|why: Refusal| Refused {
        status: 409,
        code: "not_available",
        message: why.text().to_owned(),
    })
}

/// The refusals the stored view can tell; the runner checks again with what it knows then.
fn may_request(row: &Row, runs: bool) -> Result<(), Refusal> {
    let view = &row.view;
    if !runs || !view.is_object() || view["state"] == "ended" {
        return Err(Refusal::NoSession);
    }
    if view["finishing"] == true {
        return Err(Refusal::Finishing);
    }
    if row.request["state"] == "requested" {
        return Err(Refusal::AlreadyOpen);
    }
    if view["rejects"] == true {
        return Err(Refusal::Rejected);
    }
    let agents = view["agents"].as_array().map_or(&[][..], Vec::as_slice);
    let targets = agents.get(1..).filter(|subagents| !subagents.is_empty());
    let targets = targets.unwrap_or(agents);
    smallest_eligible(targets.iter().map(|a| a["tokens"].as_u64()))?;
    if agents.first().is_none_or(|main| main["window"].is_null()) {
        return Err(Refusal::WindowUnknown);
    }
    Ok(())
}

/// Stores how the open request ended.
pub fn finish_request(hub: &Path, id: &str, outcome: &Outcome) -> Result<(), String> {
    update(hub, id, |row| outcome.write(&mut row.request))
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
    let mut agents = vec![agent(MAIN, MAIN_NAME, main_state, Some(started.started_at))];
    for (id, a) in &live.subagents {
        let name = a.name.as_deref().unwrap_or(SUBAGENT_NAME);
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

    /// A request ends with its session; how an earlier one ended stays readable.
    pub fn fail_open_request(&mut self) {
        if self.request["state"] == "requested" {
            Outcome::failed(Refusal::SessionEnded).write(&mut self.request);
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
        row.fail_open_request();
    })
}

/// Why no session is shown as running.
const NO_SESSION: &str = "No hub session is running for this intent. A session you started yourself in a terminal is not shown here: use /context, /status and /compact in that terminal.";
const NOT_ON_WINDOWS: &str =
    "Not available on Windows: the hub runs sessions on Linux and macOS only.";

/// What the board and `dtech-aidlc session <id>` show: `{session, request, reason,
/// compact_reason}`. `session` is the running or the last one, null when there was none; `reason`
/// says why none is running, `compact_reason` why no compaction can be requested now.
pub fn view(hub: &Path, id: &str, now_ms: i64) -> Result<Value, runner::Error> {
    if !runner::exists(hub, id) {
        return Err((404, "no_intent"));
    }
    let unavailable = |_| (500, "session_unavailable");
    let row = load(hub, id).map_err(unavailable)?.unwrap_or_default();
    let runs = runner::load(hub, id)
        .map_err(unavailable)?
        .is_some_and(|r| r.state == "running");
    let refusal = may_request(&row, runs).err();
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
    let compact_reason = reason.or(refusal.map(Refusal::text));
    // The request of an earlier session says nothing about this one.
    let of_session = row.request["at"].as_i64() >= session["started_at"].as_i64();
    let request = of_session.then_some(row.request);
    Ok(
        json!({"session": session, "request": request, "reason": reason,
        "compact_reason": compact_reason}),
    )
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

    // ---- Compaction::step ----

    fn agent(id: &str, active: bool, tokens: u64, steps: u64, compactions: u64) -> AgentFacts {
        AgentFacts {
            id: id.into(),
            name: id.into(),
            active,
            tokens: Some(tokens),
            steps,
            compactions,
            last_compaction: (compactions > 0).then_some((Some(90_000), Some(3_000))),
        }
    }

    fn facts(agents: Vec<AgentFacts>) -> Facts {
        Facts {
            agents,
            window: Some(1_000_000),
            ..Facts::default()
        }
    }

    /// A request on subagent `a` (100,000 tokens), accepted by the program.
    fn lowered() -> (Compaction, Facts) {
        let mut f = facts(vec![
            agent(MAIN, false, 50_000, 1, 0),
            agent("a", true, 100_000, 5, 0),
        ]);
        let (mut c, first) = Compaction::start(&f, 0).unwrap();
        assert_eq!(first, Action::SetPercent(5));
        f.lowered = Some(true);
        assert_eq!(c.step(&f, 1), []);
        f.lowered = None;
        (c, f)
    }

    fn failure(actions: &[Action]) -> Option<Refusal> {
        match actions {
            [Action::Finish(o)] => o.failure,
            other => panic!("not finished: {other:?}"),
        }
    }

    #[test]
    fn compaction_start_refuses_with_the_reason() {
        let small = facts(vec![agent(MAIN, false, 39_999, 1, 0)]);
        let ok = facts(vec![agent(MAIN, false, 40_000, 1, 0)]);
        let no_window = Facts {
            window: None,
            ..ok.clone()
        };
        let over = Facts {
            turn: Turn::Over,
            ..ok.clone()
        };
        let why = |f: &Facts| Compaction::start(f, 0).map(|_| ()).unwrap_err();
        assert_eq!(why(&small), Refusal::TooSmall);
        assert_eq!(why(&no_window), Refusal::WindowUnknown);
        assert_eq!(why(&over), Refusal::Finishing);
        assert_eq!(Compaction::start(&ok, 0).unwrap().1, Action::SetPercent(2));
    }

    #[test]
    fn compaction_of_any_agent_is_undone_until_confirmed_and_named() {
        let (mut c, mut f) = lowered();
        f.agents.push(agent("late", true, 3_000, 9, 1));
        assert_eq!(c.step(&f, 2), [Action::Undo]);
        // The target compacts too before the undo lands: at most one per agent, each is named.
        f.agents[1].compactions = 1;
        f.agents[1].last_compaction = Some((Some(100_000), Some(2_500)));
        assert_eq!(c.step(&f, 3), [Action::Undo]);
        f.undone = true;
        let compacted = |name: &str, before, after| Compacted {
            name: name.into(),
            before: Some(before),
            after: Some(after),
        };
        assert_eq!(
            c.step(&f, 4),
            [Action::Finish(Outcome {
                compacted: vec![
                    compacted("late", 90_000, 3_000),
                    compacted("a", 100_000, 2_500)
                ],
                failure: None,
                undo_confirmed: true
            })]
        );
    }

    #[test]
    fn compaction_rejected_finishes_without_an_undo() {
        let f = facts(vec![agent(MAIN, false, 60_000, 1, 0)]);
        let (mut c, _) = Compaction::start(&f, 0).unwrap();
        let rejected = Facts {
            lowered: Some(false),
            ..f
        };
        assert_eq!(failure(&c.step(&rejected, 1)), Some(Refusal::Rejected));
    }

    #[test]
    fn compaction_without_result_is_undone_with_its_reason() {
        let ended = |f: &mut Facts| f.agents[1].active = false;
        type Change = fn(&mut Facts);
        let cases: [(i64, Change, Refusal); 3] = [
            (600_000, |_| {}, Refusal::TimedOut),
            (5, ended, Refusal::TargetsEnded),
            (
                5,
                |f| {
                    f.agents[1].active = false;
                    f.turn = Turn::Waiting;
                },
                Refusal::MainTurnEnded,
            ),
        ];
        for (at, change, why) in cases {
            let (mut c, mut f) = lowered();
            change(&mut f);
            assert_eq!(c.step(&f, at), [Action::Undo], "{why:?}");
            f.undone = true;
            assert_eq!(failure(&c.step(&f, at + 1)), Some(why));
        }
    }

    #[test]
    fn compaction_stays_open_when_the_main_turn_ends_before_an_active_target() {
        let (mut c, mut f) = lowered();
        f.turn = Turn::Waiting;
        assert_eq!(c.step(&f, 5), []);
        assert_eq!(c.waiting(), HashSet::from(["a".to_owned()]));
    }

    #[test]
    fn compaction_trigger_is_halved_after_two_steps_and_not_below_20_000_tokens() {
        let (mut c, mut f) = lowered();
        f.agents[1].steps = 6;
        assert_eq!(c.step(&f, 2), []);
        f.agents[1].steps = 7;
        assert_eq!(c.step(&f, 3), [Action::SetPercent(2)]);
        assert_eq!(c.step(&f, 4), [], "waits for the answer first");
        f.lowered = Some(true);
        assert_eq!(c.step(&f, 5), []);
        f.lowered = None;
        f.agents[1].steps = 20;
        assert_eq!(c.step(&f, 6), [], "2 % of 1M is 20,000 tokens");
    }

    #[test]
    fn compaction_undo_without_an_answer_ends_10_seconds_later_when_finishing() {
        let (mut c, mut f) = lowered();
        f.agents[1].active = false;
        f.turn = Turn::Over;
        f.finishing = true;
        assert_eq!(c.step(&f, 100), [Action::Undo]);
        assert_eq!(c.step(&f, 10_099), [Action::Undo]);
        match &c.step(&f, 10_100)[..] {
            [Action::Finish(o)] => assert!(!o.undo_confirmed),
            other => panic!("{other:?}"),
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

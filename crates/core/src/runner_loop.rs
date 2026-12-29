//! The hub runner loop (spec D2, D3, D5): spawns one `claude -p` session per queued intent, up to
//! `max_parallel`, and acts on [`runner::decide`]. Each session is its own process group, so a
//! kill takes its subprocesses too. Unix only.

use crate::keychain::Keychain;
use crate::process::{self, Found};
use crate::runner::{self, Claim, Ident, Next, Run, Session, Shown};
use crate::session_live::{
    self, Action, Closing, Compaction, Facts, Live, Outcome, Reader, Refusal, Reply, Started,
};
use crate::spawn::{self, Tools};
use crate::update::hold;
use crate::{
    ai, ai_caps, changes, config, db, github, images, intent, live_log, pr_status, proof, repos,
    session_usage, stages, store, telemetry, title_suggest, util, worktree,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a session may keep running after its stage moved on (spec D3).
const MOVED_GRACE_MS: i64 = 10_000;

/// How often a running session's token usage is read from its transcript.
const USAGE_EVERY_MS: i64 = 15_000;

/// How often the CI of a deploy that waits on a person is read.
const CI_EVERY_MS: i64 = 60_000;

/// Why a queued run does not start yet.
const BEING_REMOVED: &str = "its files are in use by a removal or a save";
const STILL_STOPPING: &str = "its earlier session is still stopping";
const UPDATING: &str = "waits until the update of the hub has ended";

/// The runner's side of one running session: what it says, and the messages sent to it.
struct SessionLink {
    /// Dropping the sender closes the session's stdin, which lets it end.
    stdin: Option<mpsc::Sender<String>>,
    live: Arc<Mutex<Live>>,
    reader: Reader,
    session: String,
    started_at: i64,
    /// The main session's window, from its last `get_context_usage` answer.
    window: Option<u64>,
    /// The `get_context_usage` request that waits for its answer.
    asked: Option<String>,
    /// How many control requests were sent: their ids.
    sent: u64,
    /// The main session's compactions when its window was last asked.
    compactions: u64,
    closing: Closing,
    /// The window the compaction override is a share of.
    trigger_window: Option<u64>,
    /// The open compaction request, and the control requests that wait for an answer.
    compaction: Option<Compaction>,
    lowering: Option<String>,
    undoing: Vec<String>,
    /// The program refused the override: no further request is possible.
    rejects: bool,
    /// The view as last stored.
    shown: Value,
}

impl SessionLink {
    /// Sends `prompt` as the first message. A thread of its own writes to `stdin`, so a session
    /// that does not read never blocks a tick. Write errors are ignored: an ended session is
    /// reported by its exit.
    fn open(
        mut stdin: ChildStdin,
        prompt: &str,
        reader: Reader,
        session: String,
        now_ms: i64,
    ) -> SessionLink {
        let (sender, messages) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for m in messages {
                if writeln!(stdin, "{m}").and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        let mut link = SessionLink {
            stdin: Some(sender),
            live: Arc::default(),
            reader,
            session,
            started_at: now_ms,
            window: None,
            asked: None,
            sent: 0,
            compactions: 0,
            closing: Closing::default(),
            trigger_window: None,
            compaction: None,
            lowering: None,
            undoing: vec![],
            rejects: false,
            shown: Value::Null,
        };
        link.send(
            &json!({"type": "user", "message": {"role": "user", "content": prompt},
            "parent_tool_use_id": null, "session_id": ""}),
        );
        link.ask_window();
        link
    }

    fn send(&self, message: &Value) {
        if let Some(stdin) = &self.stdin {
            let _ = stdin.send(message.to_string());
        }
    }

    /// Sends a control request and returns its id.
    fn control(&mut self, request: Value) -> String {
        self.sent += 1;
        let id = format!("dtech-aidlc-{}", self.sent);
        self.send(&json!({"type": "control_request", "request_id": id, "request": request}));
        id
    }

    fn ask_window(&mut self) {
        self.asked = Some(self.control(json!({"subtype": "get_context_usage"})));
    }

    /// Takes in what the session said and wrote since the last tick, carries out the open
    /// compaction (`requested`: the board asks for one), and closes stdin when the session is
    /// finished. Returns the view, and how a request ended.
    fn tick(&mut self, requested: bool, now_ms: i64) -> (Value, Option<Outcome>) {
        self.reader.read();
        let live = Arc::clone(&self.live);
        let mut live = live.lock().unwrap_or_else(PoisonError::into_inner);
        live.mark_started(now_ms);
        self.take_window(&mut live);
        let finishing = self.stdin.is_none() || self.closing.due(&live, now_ms);
        let facts = self.facts(&mut live, finishing);
        let ended = self.compact(&facts, requested, now_ms);
        // Never closed while the override may still be low.
        if finishing && self.compaction.is_none() {
            self.stdin = None;
        }
        let started = Started {
            session: &self.session,
            started_at: self.started_at,
            window: self.window,
        };
        let waiting = self.compaction.as_ref().map(Compaction::waiting);
        let mut view =
            session_live::build_view(&live, &self.reader, &started, &waiting.unwrap_or_default());
        view["finishing"] = json!(finishing || live.is_idle());
        view["rejects"] = json!(self.rejects);
        (view, ended)
    }

    /// The facts for the open request, with the answers to its control requests.
    fn facts(&mut self, live: &mut Live, finishing: bool) -> Facts {
        let mut facts = Facts::new(live, &self.reader, self.trigger_window, finishing);
        if let Some(reply) = self.lowering.as_deref().and_then(|id| live.take_reply(id)) {
            self.lowering = None;
            facts.lowered = Some(matches!(reply, Reply::Success(_)));
        }
        let accepted = |id: &String| matches!(live.take_reply(id), Some(Reply::Success(_)));
        facts.undone = self.undoing.iter().any(accepted);
        facts
    }

    fn compact(&mut self, facts: &Facts, requested: bool, now_ms: i64) -> Option<Outcome> {
        let actions = match &mut self.compaction {
            Some(open) => open.step(facts, now_ms),
            None if requested => match Compaction::start(facts, now_ms) {
                Ok((open, first)) => {
                    self.compaction = Some(open);
                    vec![first]
                }
                Err(why) => return Some(Outcome::failed(why)),
            },
            None => return None,
        };
        let mut ended = None;
        for action in actions {
            match action {
                Action::SetPercent(n) => self.lowering = Some(self.set_override(n)),
                Action::Undo => {
                    let id = self.set_override(session_live::NO_OVERRIDE);
                    self.undoing.push(id);
                }
                Action::Finish(outcome) => {
                    self.rejects |= outcome.failure == Some(Refusal::Rejected);
                    self.compaction = None;
                    self.lowering = None;
                    self.undoing.clear();
                    ended = Some(outcome);
                }
            }
        }
        ended
    }

    /// Changes at which share of its window every agent of the session compacts.
    fn set_override(&mut self, percent: u64) -> String {
        let env = json!({"CLAUDE_AUTOCOMPACT_PCT_OVERRIDE": percent.to_string()});
        self.control(json!({"subtype": "apply_flag_settings", "settings": {"env": env}}))
    }

    /// How the open request ended, for a session that is gone.
    fn abandon(&mut self) -> Option<Outcome> {
        let open = self.compaction.take()?;
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let facts = Facts::new(&live, &self.reader, self.trigger_window, true);
        Some(open.abandoned(&facts))
    }

    /// Reads the answer about the window, and asks again after a compaction.
    fn take_window(&mut self, live: &mut Live) {
        if let Some(reply) = self.asked.as_deref().and_then(|id| live.take_reply(id)) {
            self.asked = None;
            if let Reply::Success(usage) = reply {
                self.window = usage["rawMaxTokens"].as_u64().filter(|n| *n > 0);
                // `autoWindow` is only there when the program compacts below the full window.
                self.trigger_window = usage["autoWindow"].as_u64().or(self.window);
            }
        }
        let compactions = self
            .reader
            .context(session_live::MAIN)
            .map_or(0, |c| c.compactions);
        if compactions > self.compactions {
            self.compactions = compactions;
            self.ask_window();
        }
    }
}

pub struct Runner {
    hub: PathBuf,
    home: PathBuf,
    tools: Tools,
    base_env: Vec<(String, String)>,
    children: HashMap<String, Child>,
    /// The stdin and the live state of each child.
    links: HashMap<String, SessionLink>,
    /// Earlier sessions that outlived KILL, by their process: see [`Runner::end_earlier`].
    killed: HashMap<String, u32>,
    /// When a running session's stage was first seen moved on.
    moved: HashMap<String, i64>,
    /// When each running session's usage was last recorded.
    usage_at: HashMap<String, i64>,
    /// When each waiting deploy's CI was last read.
    ci_at: HashMap<String, i64>,
}

/// Sends TERM to the group, polls for up to 5 s, then KILL. `child` is reaped while polling, so
/// an exited leader does not linger as a zombie in the group.
pub(crate) fn kill_group(pid: u32, mut child: Option<&mut Child>) {
    let signal = |sig: i32| util::signal_group(pid, sig);
    let reap = |child: &mut Option<&mut Child>| {
        if let Some(c) = child.as_deref_mut() {
            let _ = c.try_wait();
        }
    };
    signal(util::SIGTERM);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) {
        reap(&mut child);
        // A zombie is not alive, but Linux `kill -0` still counts it, so ask `ps` instead.
        if !group_alive(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    signal(util::SIGKILL);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(2) {
        reap(&mut child);
        if !group_alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(c) = child {
        let _ = c.wait();
    }
}

/// Whether any non-zombie process is in group `pgid` (`ps -A -o pgid=,stat=` in the C locale).
/// An exited member waiting for its reaper is state `Z` and does not count. When `ps` cannot
/// run, the group counts as alive, so `kill_group` still ends with KILL.
pub fn group_alive(pgid: u32) -> bool {
    let out = match Command::new("ps")
        .args(["-A", "-o", "pgid=,stat="])
        .env("LC_ALL", "C")
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return true,
    };
    let pgid = pgid.to_string();
    String::from_utf8_lossy(&out.stdout).lines().any(|l| {
        let mut f = l.split_whitespace();
        f.next() == Some(pgid.as_str()) && f.next().is_some_and(|stat| !stat.starts_with('Z'))
    })
}

/// `ps -o <field>= -p <pid>` in the C locale, trimmed; `None` when empty or on error.
fn ps_field(pid: u32, field: &str) -> Option<String> {
    let o = Command::new("ps")
        .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    let v = String::from_utf8_lossy(&o.stdout).trim().to_owned();
    (!v.is_empty()).then_some(v)
}

/// The identity of a group leader (pgid = pid); `None` when there is none, or nothing can be read.
pub(crate) fn ident(pid: u32) -> Option<Ident> {
    let born = match process::look(pid) {
        Found::Process {
            born,
            leads_group: true,
        } => Some(born),
        Found::Unknown => None,
        Found::Process { .. } | Found::Nothing => return None,
    };
    let shown = shown(pid);
    (born.is_some() || shown.is_some()).then_some(Ident { born, shown })
}

/// What `ps` shows of a group leader: start time and first command token.
fn shown(pid: u32) -> Option<Shown> {
    if ps_field(pid, "pgid")? != pid.to_string() {
        return None;
    }
    let start = ps_field(pid, "lstart")?;
    let argv0 = ps_field(pid, "command")?
        .split_whitespace()
        .next()?
        .to_owned();
    Some(Shown { start, argv0 })
}

/// Whether the recorded session process still runs. A pid that another program got since then
/// does not count.
pub(crate) fn session(run: &Run) -> Session {
    match run.pid {
        // Never a session.
        None | Some(0 | 1) => Session::Gone,
        Some(pid) => judge(run, process::look(pid), || shown(pid)),
    }
}

/// Decides [`session`] from what the system says about the number now: `found`, and `shown` by
/// `ps`. The first rule that fits counts. A session is `Gone` only when that is certain, because
/// its worktrees may be deleted then.
fn judge(run: &Run, found: Found, shown: impl FnOnce() -> Option<Shown>) -> Session {
    let recorded = run.ident.as_ref();
    match (recorded.and_then(|i| i.born.as_ref()), &found) {
        (_, Found::Nothing) => return Session::Gone,
        (Some(then), Found::Process { born, .. }) if then == born => return Session::Runs,
        (Some(_), Found::Process { .. }) => return Session::Gone,
        // The runner starts every session as the leader of its group.
        (
            None,
            Found::Process {
                leads_group: false, ..
            },
        ) => return Session::Gone,
        (None, Found::Process { .. }) | (_, Found::Unknown) => {}
    }
    // The runner has seen the end of that process; -1 can also mean that it had no handle.
    if run.exit.is_some_and(|code| code != -1) {
        return Session::Gone;
    }
    match recorded.and_then(|i| i.shown.as_ref()) {
        Some(then) if shown().as_ref() == Some(then) => Session::Runs,
        _ => Session::Unknown,
    }
}

/// Runs `f`, catching a panic so the runner thread survives it (P2c fix 3).
pub fn guarded<T>(what: &str, f: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned());
            eprintln!("runner: {what} panicked: {}", msg.as_deref().unwrap_or("?"));
            None
        }
    }
}

/// Proof that this process owns the hub's queue: an OS lock on `<hub>/.dtech-aidlc/runner.lock`,
/// released when the process exits, even on a crash.
pub struct HubLock(#[allow(dead_code)] std::fs::File);

/// Takes the hub's runner lock, so the web app and `dtech-aidlc hub run` never both spawn
/// sessions for the same queue.
pub fn lock(hub: &Path) -> Result<HubLock, String> {
    let p = hub.join(".dtech-aidlc/runner.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&p)
        .map_err(|e| format!("cannot open {}: {e}", p.display()))?;
    match f.try_lock() {
        Ok(()) => Ok(HubLock(f)),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err("another process already runs this hub's queue (dtech-aidlc-web or dtech-aidlc hub run)".into())
        }
        Err(std::fs::TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", p.display())),
    }
}

/// The startup line: `runner: <n> queued, max_parallel <m>`.
pub fn banner(hub: &Path) -> String {
    let (max, _) = config::runner_limits(hub);
    let queued = runner::queued_order(&runner::all(hub)).len();
    format!("runner: {queued} queued, max_parallel {max}")
}

/// `recover` once, then a tick every second until `stop` is set; then `shutdown`. Holding
/// `_lock` keeps the queue ours.
pub fn run_until(
    hub: PathBuf,
    home: PathBuf,
    tools: Tools,
    env: Vec<(String, String)>,
    _lock: HubLock,
    stop: &AtomicBool,
) {
    let mut r = Runner::new(hub, home, tools, env);
    guarded("recover", || r.recover());
    while !stop.load(Ordering::SeqCst) {
        guarded("tick", || r.tick(util::now_ms()));
        std::thread::sleep(Duration::from_secs(1));
    }
    guarded("shutdown", || r.shutdown());
}

/// `run_until` with a stop that never comes (`dtech-aidlc hub run`).
pub fn run_forever(
    hub: PathBuf,
    home: PathBuf,
    tools: Tools,
    env: Vec<(String, String)>,
    lock: HubLock,
) -> ! {
    run_until(hub, home, tools, env, lock, &AtomicBool::new(false));
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn exit_code(s: std::process::ExitStatus) -> i32 {
    s.code().unwrap_or(-1)
}

impl Runner {
    pub fn new(
        hub: PathBuf,
        home: PathBuf,
        tools: Tools,
        base_env: Vec<(String, String)>,
    ) -> Runner {
        Runner {
            hub,
            home,
            tools,
            base_env,
            children: HashMap::new(),
            links: HashMap::new(),
            killed: HashMap::new(),
            moved: HashMap::new(),
            usage_at: HashMap::new(),
            ci_at: HashMap::new(),
        }
    }

    /// A deploy that waits on a person: its CI, read at most once a minute, becomes the run's
    /// reason. When CI failed and the hub's `ci_auto_back` allows it, the deploy goes back to
    /// Build with the failure as its note, and the run is queued.
    fn watch_ci(&mut self, id: &str, run: &Run, now_ms: i64) {
        if self
            .ci_at
            .get(id)
            .is_some_and(|at| now_ms - at < CI_EVERY_MS)
        {
            return;
        }
        self.ci_at.insert(id.to_owned(), now_ms);
        let Ok(st) = intent::state(&self.hub, id) else {
            return;
        };
        if intent::current(&st) != "deploy" || st["stages"]["deploy"]["status"] != "ready" {
            return;
        }
        let Ok(mut detail) = intent::detail(&self.hub, id) else {
            return;
        };
        let kc = Keychain::from_env(&self.base_env);
        let Ok(env) = github::hub_env(&self.hub, &self.home, &self.base_env, &kc) else {
            return;
        };
        let gh = self.tools.gh.clone();
        pr_status::attach(
            &mut detail,
            &self.hub,
            &gh,
            Ok(&env),
            Duration::from_secs(60),
        );
        if pr_status::rollup(&detail["repos"]) == pr_status::Ci::Fail
            && runner::ci_back_due(&st, config::ci_auto_back(&self.hub))
        {
            let failure = pr_status::ci_failure(&detail, &self.hub, &gh, Some(&env));
            if let Some(note) = failure["note"].as_str() {
                match intent::back_via(&self.hub, "runner", id, "build", note) {
                    Ok(_) => {
                        self.ci_at.remove(id);
                        return self.apply(id, Next::Queue, None, now_ms);
                    }
                    Err(e) => eprintln!("runner: CI back of {id}: {e}"),
                }
            }
        }
        if let Some(reason) = runner::ci_reason(&detail["repos"]) {
            if run.reason.as_deref() != Some(reason.as_str()) {
                self.set(id, |r| r.reason = Some(reason));
            }
        }
    }

    /// Claude Code's configuration folder of the sessions, which holds their transcripts.
    fn claude_config(&self) -> Result<PathBuf, String> {
        let get = |k: &str| {
            self.base_env
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| std::ffi::OsString::from(v))
        };
        session_usage::claude_config(get("CLAUDE_CONFIG_DIR"), get("HOME"))
    }

    /// Records the token usage of the run's session (`--session-id`) from its transcript, owned
    /// by the intent; the newest snapshot replaces the older rows. Never fatal.
    fn record_usage(&self, id: &str, run: &Run, checkpoint: &str) {
        let Some(session) = run.session.as_deref() else {
            return;
        };
        if !telemetry::enabled() {
            return;
        }
        let Ok(config) = self.claude_config() else {
            return;
        };
        let started = Instant::now();
        let Some((snap, rows)) =
            session_usage::collect_runner(&self.hub, &config, session, id, checkpoint)
        else {
            return;
        };
        let mut fields = snap.as_object().cloned().unwrap_or_default();
        fields.insert("via".into(), serde_json::json!("runner"));
        fields.insert("origin".into(), serde_json::json!("hub-runner"));
        fields.insert("trace_id".into(), serde_json::json!(id));
        fields.insert("stage".into(), serde_json::json!(run.stage));
        fields.insert(
            "ms".into(),
            serde_json::json!(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        );
        let ok = snap["usage_status"] == "available";
        fields.insert(
            "outcome".into(),
            serde_json::json!(if ok { "ok" } else { "error" }),
        );
        if let Err(e) = store::record_session(
            &self.home,
            &self.hub,
            &telemetry::stamp(fields),
            session,
            &rows,
        ) {
            eprintln!("runner: usage of {id}: {e}");
        }
    }

    /// A run that is not `running`: its session (if this runner started one) is stopped, its usage
    /// recorded. A person paused the run, and may have resumed it since.
    fn stop_own(&mut self, id: &str, run: &Run) {
        if let Some(mut child) = self.children.remove(id) {
            kill_group(child.id(), Some(&mut child));
            self.unlink(id, util::now_ms());
            let exit = child.try_wait().ok().flatten().map(exit_code);
            self.set(id, |r| {
                r.exit = exit;
                r.pid = None;
            });
        }
        if self.usage_at.remove(id).is_some() {
            self.record_usage(id, run, "session_end");
        }
        self.moved.remove(id);
    }

    /// Follows the running session and stores its view when it changed.
    fn follow(&mut self, id: &str, now_ms: i64) {
        let Some(link) = self.links.get_mut(id) else {
            return;
        };
        let requested = match session_live::load(&self.hub, id) {
            Ok(row) => row.is_some_and(|r| {
                r.session.as_deref() == Some(&link.session) && r.request["state"] == "requested"
            }),
            Err(e) => return eprintln!("runner: {e}"),
        };
        let (view, ended) = link.tick(requested, now_ms);
        if let Some(outcome) = ended {
            if let Err(e) = session_live::finish_request(&self.hub, id, &outcome) {
                eprintln!("runner: {e}");
            }
        }
        if view == link.shown {
            return;
        }
        let session = Some(link.session.clone());
        let stored = session_live::update(&self.hub, id, |row| {
            if row.session != session {
                row.fail_open_request();
                row.session = session;
            }
            row.view = view.clone();
        });
        match stored {
            Ok(()) => link.shown = view,
            Err(e) => eprintln!("runner: {e}"),
        }
    }

    /// Lets go of a session that ended and shows it as ended.
    fn unlink(&mut self, id: &str, now_ms: i64) {
        // The last lines it wrote before it ended.
        self.follow(id, now_ms);
        let open = self.links.remove(id).and_then(|mut link| link.abandon());
        if let Some(outcome) = open {
            if let Err(e) = session_live::finish_request(&self.hub, id, &outcome) {
                eprintln!("runner: {e}");
            }
        }
        self.show_ended(id, now_ms);
    }

    fn show_ended(&self, id: &str, now_ms: i64) {
        if let Err(e) = session_live::end(&self.hub, id, now_ms) {
            eprintln!("runner: {e}");
        }
    }

    /// Changes the entry with `f` and returns the stored run; a write error is printed, never
    /// fatal to the loop. A paused entry keeps its state (a person paused it while this runner
    /// acted), except when it is done.
    fn set(&self, id: &str, f: impl FnOnce(&mut Run)) -> Option<Run> {
        let r = runner::update(&self.hub, id, |cur| -> Result<Run, ()> {
            let mut r = cur.ok_or(())?;
            let paused = r.state == "paused";
            let reason = r.reason.clone();
            f(&mut r);
            if paused && r.state != "done" {
                r.state = "paused".into();
                r.reason = reason;
            }
            Ok(r)
        });
        match r {
            Ok(Ok(run)) => Some(run),
            Ok(Err(())) => None,
            Err(e) => {
                eprintln!("runner: {e}");
                None
            }
        }
    }

    /// Stops every session this runner started (TERM, KILL after 5 s) and marks its run
    /// `blocked`, so nothing keeps running after the app exits.
    // ponytail: sessions stop one after another, up to 5 s each; signal them all first if
    // max_parallel grows.
    pub fn shutdown(&mut self) {
        for (id, mut child) in std::mem::take(&mut self.children) {
            kill_group(child.id(), Some(&mut child));
            self.unlink(&id, util::now_ms());
            self.block(&id, runner::STOPPED_APP_EXITED.into());
            if let Ok(Some(run)) = runner::load(&self.hub, &id) {
                self.record_usage(&id, &run, "session_end");
            }
        }
        self.moved.clear();
        self.usage_at.clear();
    }

    fn block(&self, id: &str, reason: String) {
        self.mark_blocked(id, reason, None);
    }

    /// Blocks the entry with `reason` (storing `exit` when the session ended) and, when the
    /// stored state is `blocked` (not kept `paused`), appends the block to the intent's
    /// history. A history write error is printed; it never changes the runner state.
    fn mark_blocked(&self, id: &str, reason: String, exit: Option<i32>) {
        let stored = self.set(id, |r| {
            if exit.is_some() {
                r.exit = exit;
            }
            r.state = "blocked".into();
            r.reason = Some(reason.clone());
        });
        let Some(run) = stored.filter(|r| r.state == "blocked") else {
            return;
        };
        if let Err(e) = intent::record_block(&self.hub, id, &run.stage, &reason) {
            eprintln!("runner: {id}: cannot record the block: {e}");
        }
    }

    /// Applies a decision that needs no spawn. `exit` is stored when the session ended.
    fn apply(&mut self, id: &str, next: Next, exit: Option<i32>, now_ms: i64) {
        let ended = |r: &mut Run| {
            if exit.is_some() {
                r.exit = exit;
            }
        };
        match next {
            Next::Done(reason) => {
                self.set(id, |r| {
                    ended(r);
                    r.state = "done".into();
                    r.reason = reason;
                });
            }
            Next::Queue => {
                self.set(id, |r| {
                    ended(r);
                    r.state = "queued".into();
                    r.queued_at = now_ms;
                    r.reason = None;
                });
            }
            Next::Await(reason) => {
                // The stage it waits at, so the next tick does not see it as moved (P2c fix 1).
                let cur = intent::state(&self.hub, id)
                    .ok()
                    .map(|st| intent::current(&st).to_owned());
                self.set(id, |r| {
                    ended(r);
                    r.state = "awaiting_approval".into();
                    r.reason = reason;
                    if let Some(cur) = cur.filter(|c| *c != r.stage) {
                        r.stage = cur;
                        r.spawns = 0;
                        r.retries = 0;
                    }
                });
            }
            Next::Block(reason) | Next::KillBlock(reason) => self.mark_blocked(id, reason, exit),
            Next::Input(reason) => {
                self.set(id, |r| {
                    ended(r);
                    r.state = "needs_input".into();
                    r.reason = Some(reason);
                });
            }
            Next::Stay | Next::Spawn | Next::StageMoved => {}
        }
    }

    /// `decide` for one entry with the intent's current state and gate policy; `None` when the
    /// state cannot be read.
    fn decide(&self, id: &str, run: &Run, exited: Option<i32>, now_ms: i64) -> Option<Next> {
        let st = intent::state(&self.hub, id).ok()?;
        let policy = intent::effective_policy(&self.hub, &st, intent::current(&st)).ok()?;
        let repos_change = run.started_at.is_some_and(|at| {
            std::fs::metadata(intent::intent_dir(&self.hub, id).join("repos-change.md"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| t.as_millis() as i64 >= at)
        });
        let asked = run
            .started_at
            .is_some_and(|at| crate::ask::asked_since(&self.hub, id, at));
        let signal = if repos_change {
            runner::Signal::ReposChange
        } else if asked {
            runner::Signal::Asked
        } else {
            runner::Signal::None
        };
        Some(runner::decide(
            &st,
            run,
            policy.as_deref(),
            exited,
            now_ms,
            signal,
        ))
    }

    /// One scheduling pass (spec D2) at `now_ms`.
    pub fn tick(&mut self, now_ms: i64) {
        let (max_parallel, timeout_ms) = config::runner_limits(&self.hub);
        for (id, run) in runner::all(&self.hub) {
            if run.state != "running" {
                self.stop_own(&id, &run);
            }
            match run.state.as_str() {
                "running" => self.check_running(&id, &run, now_ms),
                "done" => {}
                "paused" => {
                    // A closed intent is done even while paused.
                    if let Some(n @ Next::Done(_)) = self.decide(&id, &run, None, now_ms) {
                        self.apply(&id, n, None, now_ms);
                    }
                }
                // Moves that spawn nothing need no slot (P2c fix 4).
                _ => match self.decide(&id, &run, None, now_ms) {
                    Some(n @ Next::Done(_)) => self.apply(&id, n, None, now_ms),
                    Some(n @ Next::Queue) if run.state == "awaiting_approval" => {
                        self.apply(&id, n, None, now_ms)
                    }
                    Some(n @ Next::Await(_))
                        if matches!(run.state.as_str(), "queued" | "blocked") =>
                    {
                        self.apply(&id, n, None, now_ms)
                    }
                    Some(n @ Next::Queue) if run.state == "needs_input" => {
                        self.apply(&id, n, None, now_ms)
                    }
                    _ => {}
                },
            }
        }
        for (id, run) in runner::all(&self.hub) {
            if run.state == "awaiting_approval" {
                self.watch_ci(&id, &run, now_ms);
            } else {
                self.ci_at.remove(&id);
            }
        }
        let all = runner::all(&self.hub);
        let mut running = all.iter().filter(|(_, r)| r.state == "running").count() as u64;
        for id in runner::queued_order(&all) {
            if running >= max_parallel {
                break;
            }
            let Some(run) = all.iter().find(|(i, _)| *i == id).map(|(_, r)| r.clone()) else {
                continue;
            };
            match self.decide(&id, &run, None, now_ms) {
                Some(Next::Spawn) => {
                    if self.start(&id, now_ms, timeout_ms) {
                        running += 1;
                    }
                }
                Some(n) => self.apply(&id, n, None, now_ms),
                None => {}
            }
        }
    }

    fn check_running(&mut self, id: &str, run: &Run, now_ms: i64) {
        self.follow(id, now_ms);
        // A missing handle (the session is not this runner's) counts as exited.
        let exited = match self.children.get_mut(id) {
            Some(c) => match c.try_wait() {
                Ok(Some(s)) => Some(exit_code(s)),
                Ok(None) => None,
                Err(_) => Some(-1),
            },
            None => Some(-1),
        };
        let Some(next) = self.decide(id, run, exited, now_ms) else {
            return;
        };
        match next {
            Next::Stay => {
                let last = self.usage_at.get(id).copied().unwrap_or(0);
                if now_ms - last >= USAGE_EVERY_MS {
                    self.usage_at.insert(id.to_owned(), now_ms);
                    self.record_usage(id, run, "turn");
                }
            }
            Next::StageMoved => {
                let since = *self.moved.entry(id.to_owned()).or_insert(now_ms);
                if now_ms - since >= MOVED_GRACE_MS {
                    // The next tick sees the exit and evaluates it.
                    if let Some(pid) = run.pid {
                        kill_group(pid, self.children.get_mut(id));
                    }
                }
            }
            n => {
                let mut exit = exited;
                if exited.is_none() {
                    // Still alive: KillBlock, or Done for a closed intent.
                    if let Some(pid) = run.pid {
                        kill_group(pid, self.children.get_mut(id));
                    }
                    exit = self
                        .children
                        .get_mut(id)
                        .and_then(|c| c.try_wait().ok().flatten())
                        .map(exit_code);
                }
                self.children.remove(id);
                self.unlink(id, now_ms);
                self.moved.remove(id);
                self.usage_at.remove(id);
                self.record_usage(id, run, "session_end");
                self.apply(id, n, exit, now_ms);
            }
        }
    }

    /// Spawns the session for the intent's current stage; true when it is running. Holds the
    /// intent's lock until the session's pid is recorded: until then a removal of its worktrees
    /// could not see that a session starts. The run records one process, so none is spawned before
    /// the earlier one has surely ended: it would be forgotten, and its worktrees deleted.
    fn start(&mut self, id: &str, now_ms: i64, timeout_ms: i64) -> bool {
        // Read again by `runner::claim`; here so that nothing is prepared or pushed meanwhile.
        match db::open_default().and_then(|c| hold::is_held(&c, now_ms)) {
            Ok(false) => {}
            Ok(true) => {
                self.set(id, |r| r.reason = Some(UPDATING.into()));
                return false;
            }
            Err(e) => {
                eprintln!("runner: {id}: {e}");
                return false;
            }
        }
        let _lock = match worktree::lock(&self.hub, id) {
            Ok(l) => l,
            Err(worktree::LockError::Busy) => {
                // It stays queued: the next tick tries again.
                self.set(id, |r| r.reason = Some(BEING_REMOVED.into()));
                return false;
            }
            Err(worktree::LockError::Io(m)) => {
                self.block(id, format!("cannot lock the intent's worktrees: {m}"));
                return false;
            }
        };
        // It may have finished since the caller read its state.
        let finished = intent::current_of(&self.hub, id)
            .is_ok_and(|cur| matches!(cur, intent::DONE | intent::CLOSED));
        if finished {
            return false;
        }
        let run = match runner::load(&self.hub, id) {
            Ok(Some(run)) if run.state == "queued" => run,
            // A person paused it since the caller read it.
            Ok(_) => return false,
            Err(e) => {
                eprintln!("runner: {e}");
                return false;
            }
        };
        let now = self.end_earlier(id, &run);
        if now == Session::Runs {
            self.set(id, |r| r.reason = Some(STILL_STOPPING.into()));
            return false;
        }
        let started = match run.way_out(now) {
            Some(way_out) => Err(format!(
                "No new session was started, because an earlier session of this intent may still run. {way_out}"
            )),
            None => self.try_start(id, &run, now_ms, timeout_ms),
        };
        match started {
            Ok(is_running) => is_running,
            Err(reason) => {
                // The run is blocked at the stage it was about to start, not at its last one.
                if let Ok(stage) = intent::current_of(&self.hub, id) {
                    self.set(id, |r| {
                        if r.stage != stage {
                            r.stage = stage.into();
                            r.spawns = 0;
                            r.retries = 0;
                        }
                    });
                }
                self.block(id, reason);
                false
            }
        }
    }

    /// Ends the earlier session of a run that is about to start, and says whether it has ended. A
    /// process that may be another program is not signalled.
    fn end_earlier(&mut self, id: &str, run: &Run) -> Session {
        if self.children.contains_key(id) {
            // It waits for its own child, so the end is certain whatever the system says.
            self.stop_own(id, run);
            return Session::Gone;
        }
        let mut now = run.session();
        if let (Session::Runs, Some(pid)) = (now, run.pid) {
            // Once is enough: a process that outlives KILL ends as soon as the system lets it, and
            // each try would hold up every other run for seconds.
            if self.killed.insert(id.to_owned(), pid) != Some(pid) {
                kill_group(pid, None);
                now = run.session();
            }
        }
        if now != Session::Runs {
            self.killed.remove(id);
        }
        now
    }

    /// True when the session runs; false when it was held back and stays as it is.
    fn try_start(
        &mut self,
        id: &str,
        run: &Run,
        now_ms: i64,
        timeout_ms: i64,
    ) -> Result<bool, String> {
        let hub = self.hub.clone();
        let st = intent::state(&hub, id)?;
        let stage = intent::current(&st);
        let dir = intent::intent_dir(&hub, id);
        // The env first, so a profile or key problem blocks before any git call (P2c D4).
        let kc = Keychain::from_env(&self.base_env);
        let se = spawn::session_env(&hub, &self.home, &self.base_env, &kc, None)?;
        let build = stages::index(stage) >= stages::index("build");
        let cwd = if build {
            let frozen = worktree::frozen(&hub, &st)?;
            if frozen.is_empty() {
                return Err(format!(
                    "no affected repos frozen; Design was skipped or not approved for this hub intent. Send it back with: dtech-aidlc back {id} design --note \"…\""
                ));
            }
            // The stored access, again at Build start (no network).
            let stored = repos::load_hub(&hub)?;
            for (repo, _) in &frozen {
                let access = stored
                    .iter()
                    .find(|r| r.name == repo.name)
                    .and_then(|r| r.access.clone());
                if let Some(a @ ("read-only" | "not-found")) = access.as_deref() {
                    return Err(format!(
                        "repo {}: access is {a}; fix access and run Check access, or drop it",
                        repo.name
                    ));
                }
            }
            // A removal that was stopped may have left the worktrees in the trash.
            worktree::put_back(&hub, id).map_err(|e| e.message)?;
            worktree::prepare(&hub, id, &frozen, &self.tools.github_url, &se.git)?;
            // Pin each repo's base commit once; the repo extension layer reads only that (D5).
            intent::record_bases(&hub, id)?;
            // The hub pushes before Deploy, so it can name a refusal and retry only the push.
            if stage == "deploy" {
                let (pushed, refused) = changes::push_all(&hub, &intent::state(&hub, id)?, &se.git);
                intent::record_pushed(&hub, id, &pushed)?;
                refused?;
            }
            hub.join(".dtech-aidlc").join("worktrees").join(id)
        } else {
            dir.clone()
        };
        if intent::takes_screenshots(stage) {
            proof::prepare(&hub, id, stage)?;
        }
        // Invalid extensions block every stage before any session (P2d D9).
        intent::check_brief(&hub, id)?;
        let clones: Vec<PathBuf> = repos::load_hub(&hub)
            .unwrap_or_default()
            .iter()
            .map(|r| worktree::base(&hub, r))
            .filter(|p| p.exists())
            .collect();
        let task_images = match st["task"].as_str() {
            Some(task)
                if !images::of_task(&hub, task)
                    .map_err(|e| e.message)?
                    .is_empty() =>
            {
                Some((task, images::owner_folder(&hub, images::Owner::Task(task))?))
            }
            _ => None,
        };
        let mut dirs = if build {
            vec![dir.clone()]
        } else {
            clones.clone()
        };
        let runs = dir.join("runs");
        std::fs::create_dir_all(&runs)
            .map_err(|e| format!("cannot create {}: {e}", runs.display()))?;
        let settings = runs.join("settings.json");
        let agent = match stage {
            "deploy" => "dtech-aidlc-releaser",
            "maintain" => "dtech-aidlc-operator",
            _ => "dtech-aidlc-loop-manager",
        };
        let (model, _) = intent::model_for(&hub, &st, agent)?;
        let agents = spawn::agents_json(&hub)?;
        let same = run.stage == stage;
        let spawns = if same { run.spawns + 1 } else { 1 };
        let log_rel = format!("runs/{stage}-{spawns}.log");
        let log = std::fs::File::create(dir.join(&log_rel))
            .map_err(|e| format!("cannot create {log_rel}: {e}"))?;
        let err_log = log
            .try_clone()
            .map_err(|e| format!("cannot open {log_rel}: {e}"))?;
        let secrets = se.secrets();
        let (model_arg, recorded, source) = ai::resolve_model(&se.profile, &model);
        // The stage agent the session dispatches has its own model; `inherit` is the session's.
        let stage_agent = match stages::STAGES.iter().find(|s| s.id == stage) {
            Some(s) => {
                let (m, src) = match config::model_for(&hub, s.agent)?.0.as_str() {
                    "inherit" => (recorded.clone(), "inherit"),
                    m => {
                        let (_, id, src) = ai::resolve_model(&se.profile, m);
                        (id, src)
                    }
                };
                serde_json::json!({"agent": s.agent, "model": m, "model_source": src})
            }
            None => serde_json::Value::Null,
        };
        let mut used = vec![recorded.clone()];
        used.extend(stage_agent["model"].as_str().map(str::to_owned));
        let tests = ai::tests_of(&hub, &se.profile);
        let options = spawn::profile_env(&se.profile, &used, &tests);
        let mut session_settings = spawn::settings_json(&self.home, &hub, stage, &clones);
        options.add_to(&mut session_settings);
        if let Some((_, folder)) = &task_images {
            dirs.push(folder.clone());
            spawn::deny_writing(&mut session_settings, folder);
        }
        let text = serde_json::to_string_pretty(&session_settings).expect("json");
        std::fs::write(&settings, text)
            .map_err(|e| format!("cannot write {}: {e}", settings.display()))?;
        for line in &options.left_out {
            writeln!(&log, "{line}").map_err(|e| format!("cannot write {log_rel}: {e}"))?;
        }
        // Our own session id: the runner reads the transcript's usage while the session runs.
        let session = util::uuid_v4().ok();
        let argv = spawn::argv(
            &self.tools,
            &hub,
            id,
            stage,
            model_arg.as_deref(),
            &dirs,
            &settings,
            &agents,
            session.as_deref(),
        );
        if let Some((task, _)) = task_images {
            record_images(&hub, task, session.as_deref(), &se.vars)?;
        }
        match runner::claim(&hub, id, stage, now_ms)? {
            Claim::Taken => {}
            Claim::Held | Claim::Gone => return Ok(false),
        }
        let mut child = Command::new(&self.tools.claude)
            .args(argv)
            .current_dir(&cwd)
            .env_clear()
            .envs(se.vars)
            // The telemetry Stop hook gives this session's usage to the intent.
            .env("DTECH_AIDLC_INTENT", id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.tools.claude.display()))?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let link = SessionLink::open(
            stdin,
            &spawn::prompt(stage, id),
            // An empty id or folder finds no transcript: the numbers stay unknown.
            Reader::new(
                self.claude_config().unwrap_or_default(),
                session.clone().unwrap_or_default(),
            ),
            session.clone().unwrap_or_default(),
            now_ms,
        );
        // Each pump ends when the group closes its end of the pipe (exit or kill).
        if let Some(out) = child.stdout.take() {
            let secrets = secrets.clone();
            let live = Arc::clone(&link.live);
            let observe = move |line: &str| {
                live.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .observe(line)
            };
            std::thread::spawn(move || live_log::pump(out, log, &secrets, observe));
        }
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || live_log::pump(err, err_log, &secrets, |_| {}));
        }
        let pid = child.id();
        let id_rec = ident(pid);
        self.children.insert(id.to_owned(), child);
        self.links.insert(id.to_owned(), link);
        self.moved.remove(id);
        self.usage_at.insert(id.to_owned(), now_ms);
        let wrote = runner::update(&hub, id, |cur| -> Result<Run, ()> {
            let mut r = cur.ok_or(())?;
            // Paused while the session started: never mark it running.
            if r.state == "paused" {
                return Err(());
            }
            if !same {
                r.retries = 0;
            }
            r.state = "running".into();
            r.stage = stage.into();
            r.pid = Some(pid);
            r.ident = id_rec;
            r.started_at = Some(now_ms);
            r.timeout_ms = Some(timeout_ms);
            r.spawns = spawns;
            r.log = Some(log_rel);
            r.exit = None;
            r.reason = None;
            r.session = session.clone();
            let mut rec = serde_json::json!({"profile": se.profile.name, "model": recorded, "model_source": source, "at": util::iso(now_ms),
                "agent": agent, "stage_agent": stage_agent});
            if !options.left_out.is_empty() {
                rec["not_sent"] = serde_json::json!(options.left_out);
            }
            r.ai.insert(stage.to_owned(), rec);
            Ok(r)
        });
        if !matches!(wrote, Ok(Ok(_))) {
            // Never leave a session running that the runner state does not know about.
            kill_group(pid, self.children.get_mut(id));
            self.children.remove(id);
            self.links.remove(id);
            return Err(format!("cannot record the session: {wrote:?}"));
        }
        self.follow(id, now_ms);
        Ok(true)
    }

    /// After a restart (spec D5): each `running` entry has no handle. A group whose leader is
    /// surely the session (P2c fix 2) is stopped; every such entry is `blocked`.
    pub fn recover(&mut self) {
        for (id, run) in runner::all(&self.hub) {
            // `paused`: paused before the old process could stop its session, so stop it now.
            if matches!(run.state.as_str(), "running" | "paused") {
                self.stop_left_over(&id, &run);
                self.show_ended(&id, util::now_ms());
            }
            self.forget_ended(&id, &run);
        }
    }

    fn stop_left_over(&self, id: &str, run: &Run) {
        let now = match (session(run), run.pid) {
            (Session::Unknown, Some(pid)) => format!(
                "process {pid} may still be its session. Look at it with ps -fp {pid} before you retry."
            ),
            (found, pid) => {
                if let Some(pid) = pid.filter(|_| found == Session::Runs) {
                    kill_group(pid, None);
                }
                "the session was stopped. Retry to run it again.".to_owned()
            }
        };
        if run.state == "running" {
            let (prefix, stage) = (runner::RESTARTED_PREFIX, &run.stage);
            self.block(id, format!("{prefix}{stage} was running; {now}"));
        }
    }

    /// Clears the process of an ended session that has no `born` (up to 2.36.1). Else a later
    /// program with that number could be taken for the session.
    fn forget_ended(&self, id: &str, run: &Run) {
        let is_old = |r: &Run| r.ident.as_ref().is_none_or(|i| i.born.is_none());
        if run.pid.is_none() || !is_old(run) || session(run) != Session::Gone {
            return;
        }
        self.set(id, |r| {
            if r.pid == run.pid && is_old(r) {
                r.pid = None;
                r.ident = None;
            }
        });
    }
}

// ---- AI Test (P2c D5): one tiny request per model through the runner's own env. ----

/// What a Test learned from one more call.
#[derive(Clone, Debug, PartialEq)]
pub struct Learned {
    /// `yes` or `no` for the picture, `accepted` or `refused` for a tried value; `None` when the
    /// call failed for another reason, so nothing is recorded.
    pub value: Option<&'static str>,
    pub detail: String,
}

impl Learned {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"value": self.value, "detail": self.detail})
    }
}

/// One probe result.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub model: String,
    pub status: &'static str,
    pub ms: u64,
    pub detail: String,
    /// Whether the model named the colours of the test picture; `None` when it was not asked.
    pub picture: Option<Learned>,
    pub tried: Option<Learned>,
}

impl Probe {
    pub fn to_json(&self) -> serde_json::Value {
        let learned = |l: &Option<Learned>| l.as_ref().map(Learned::to_json);
        serde_json::json!({"model": self.model, "status": self.status, "ms": self.ms, "detail": self.detail,
            "picture": learned(&self.picture), "tried": learned(&self.tried)})
    }
}

/// `(status, detail)` from a probe's exit code and output (spec D5 table, first match wins).
/// Only the JSON `result` string and stderr are matched, never the whole JSON.
pub fn classify(exit: i32, stdout: &str, stderr: &str) -> (&'static str, String) {
    let json = serde_json::from_str::<serde_json::Value>(stdout.trim()).ok();
    if exit == 0 && json.as_ref().is_some_and(|j| j["is_error"] == false) {
        return ("ok", String::new());
    }
    let result = match &json {
        Some(j) => j["result"].as_str().unwrap_or_default().to_owned(),
        None => stdout.to_owned(),
    };
    let text = format!("{result}\n{stderr}");
    let lower = text.to_lowercase();
    let has = |n: &[&str]| n.iter().any(|x| text.contains(x));
    if has(&["not_found_error", "API Error: 404"])
        || (lower.contains("model")
            && ["not found", "does not exist", "invalid model"]
                .iter()
                .any(|x| lower.contains(x)))
    {
        return ("model_not_found", first_line(&text));
    }
    if has(&[
        "API Error: 401",
        "API Error: 403",
        "authentication_error",
        "permission_error",
        "Invalid API key",
        "Not logged in",
        "/login",
    ]) {
        return ("no_permission", first_line(&text));
    }
    ("error", first_line(&text))
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no output")
        .chars()
        .take(200)
        .collect()
}

/// Polls `child` every 50 ms: its exit code, or `None` after killing its group at `limit`. A
/// `poll` error kills and reaps the group before it is returned.
fn wait_probe(
    child: &mut Child,
    limit: Duration,
    mut poll: impl FnMut(&mut Child) -> std::io::Result<Option<ExitStatus>>,
) -> Result<Option<i32>, String> {
    let start = Instant::now();
    loop {
        match poll(child) {
            Ok(Some(s)) => return Ok(Some(exit_code(s))),
            Ok(None) => {}
            Err(e) => {
                kill_group(child.id(), Some(child));
                return Err(format!("probe: {e}"));
            }
        }
        if start.elapsed() >= limit {
            kill_group(child.id(), Some(child));
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A value to try: a key of [`ai_caps::KEYS`] and its value.
pub type TryValue = (String, serde_json::Value);

/// Runs the probes for `profile` and stores them as its last AI Test (`ai::record_test`): per
/// model a short answer, a picture, and `try_value` when there is one. An env or keychain problem
/// is the same `Err` the runner blocks with.
#[allow(clippy::too_many_arguments)]
pub fn ai_test(
    hub: &Path,
    home: &Path,
    base: &[(String, String)],
    kc: &Keychain,
    tools: &Tools,
    profile: &str,
    try_value: Option<TryValue>,
    via: crate::audit::Via,
) -> Result<Vec<Probe>, String> {
    // A `session_env` error is the block text and carries no secret value.
    let se = spawn::session_env(hub, home, base, kc, Some(profile))?;
    let secrets = se.secrets();
    let bands = random_bands().map_err(|e| format!("cannot make the test picture: {e}"))?;
    let test = AiTest::new(hub, tools, se, &secrets, bands);
    test.run(try_value, via)
        .map_err(|e| util::mask_secrets(&e, &secrets))
}

/// The colours a test picture is made of. An answer may use no other name for them.
const COLOURS: [(&str, [u8; 3]); 6] = [
    ("red", [220, 20, 20]),
    ("green", [20, 160, 40]),
    ("blue", [20, 60, 220]),
    ("yellow", [250, 220, 0]),
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
];

/// Three different places in [`COLOURS`], so that a model cannot guess the answer.
type Bands = [usize; 3];

fn random_bands() -> std::io::Result<Bands> {
    let mut left: Vec<usize> = (0..COLOURS.len()).collect();
    let mut random = [0u8; 3];
    util::os_random(&mut random)?;
    Ok(random.map(|r| left.remove(usize::from(r) % left.len())))
}

/// Whether `answer` names exactly these colours in this order.
fn names_bands(answer: &str, bands: Bands) -> bool {
    let lower = answer.to_lowercase();
    let named = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| COLOURS.iter().any(|(name, _)| name == w));
    named.eq(bands.map(|b| COLOURS[b].0))
}

/// The user message with the test picture, as one line of `stream-json`.
fn picture_message(bands: Bands) -> String {
    let png = images::bands_png(&bands.map(|b| COLOURS[b].1));
    let names = COLOURS.map(|(name, _)| name).join(", ");
    let text = format!(
        "The picture has three coloured bands. Name their colours from left to right. Use only these words: {names}. Reply with the three words only."
    );
    let source = serde_json::json!({"type": "base64", "media_type": "image/png", "data": util::base64(&png)});
    let content =
        serde_json::json!([{"type": "image", "source": source}, {"type": "text", "text": text}]);
    let message =
        serde_json::json!({"type": "user", "message": {"role": "user", "content": content}});
    format!("{message}\n")
}

/// The `result` line of `stream-json` output; what it is when there is none.
fn result_line(stdout: &str) -> &str {
    stdout
        .lines()
        .rev()
        .find(|l| serde_json::from_str::<serde_json::Value>(l).is_ok_and(|v| v["type"] == "result"))
        .unwrap_or(stdout)
}

/// Whether a failed call says that the provider refused the request itself, and not that it was
/// busy, out of reach or closed to this key.
fn is_refusal(status: &str, output: &str) -> bool {
    let busy = ["API Error: 429", "API Error: 5", "rate_limit", "overloaded"];
    status == "error" && output.contains("API Error: 4") && !busy.iter().any(|b| output.contains(b))
}

/// The calls of one Test.
struct AiTest<'a> {
    hub: &'a Path,
    tools: &'a Tools,
    profile: ai::Profile,
    env: Vec<(String, String)>,
    secrets: &'a [String],
    bands: Bands,
}

impl<'a> AiTest<'a> {
    fn new(
        hub: &'a Path,
        tools: &'a Tools,
        se: spawn::SessionEnv,
        secrets: &'a [String],
        bands: Bands,
    ) -> AiTest<'a> {
        let vars = se.vars.into_iter();
        AiTest {
            hub,
            tools,
            profile: se.profile,
            env: vars.filter(|(k, _)| k != "DTECH_AIDLC_ROOT").collect(),
            secrets,
            bands,
        }
    }

    fn run(
        &self,
        try_value: Option<TryValue>,
        via: crate::audit::Via,
    ) -> Result<Vec<Probe>, String> {
        let tried = try_value.map(|t| self.checked(t)).transpose()?;
        let tests = ai::tests_of(self.hub, &self.profile);
        let mut out = Vec::new();
        for target in self.targets(tried.is_some())? {
            let name = target.clone().unwrap_or_else(|| "default".into());
            let models = [name.clone()];
            let options = spawn::profile_env(&self.profile, &models, &tests);
            let settings = self.settings("settings", &options.env)?;
            let start = Instant::now();
            let (status, detail, _) = self.call(
                spawn::probe_argv(target.as_deref(), &settings),
                None,
                &settings,
            )?;
            let ms = start.elapsed().as_millis() as u64;
            // A model that does not answer at all says nothing about pictures or values.
            let answers = status == "ok";
            let picture = answers
                .then(|| self.picture(target.as_deref(), &settings))
                .transpose()?;
            let tried = tried
                .as_ref()
                .filter(|_| answers)
                .map(|options| self.try_options(target.as_deref(), options))
                .transpose()?;
            out.push(Probe {
                model: name,
                status,
                ms,
                detail,
                picture,
                tried,
            });
        }
        self.record(&out, tried.as_ref(), via)?;
        Ok(out)
    }

    /// The models to ask, `None` for the one Claude Code chooses. A tried value has to work on
    /// every model that runs through the profile, so then the agents' models are asked too.
    fn targets(&self, all: bool) -> Result<Vec<Option<String>>, String> {
        let p = &self.profile;
        let default = p.default_model.as_deref();
        let default = default.map(|d| p.mapped(d).unwrap_or(d).to_owned());
        let mut out: Vec<Option<String>> = Vec::new();
        let mut names: Vec<String> = p.models.iter().map(|(_, m)| m.clone()).collect();
        names.extend(default);
        if all {
            names.extend(ai::profile_models(self.hub, p)?);
        }
        for name in names {
            let target = (!ai_caps::is_unset(&name)).then_some(name);
            if !out.contains(&target) {
                out.push(target);
            }
        }
        if out.is_empty() {
            out.push(None);
        }
        Ok(out)
    }

    /// The options of a call that tries a value: only it, and thinking off when the profile has
    /// it, because temperature and top_p depend on it.
    fn checked(
        &self,
        (key, value): TryValue,
    ) -> Result<serde_json::Map<String, serde_json::Value>, String> {
        if !ai_caps::KEYS.contains(&key.as_str()) {
            let keys = ai_caps::KEYS.join(", ");
            return Err(format!("{key} cannot be tried; use one of {keys}"));
        }
        let mut options = serde_json::Map::new();
        if ai_caps::depends_on_thinking(&key) && !self.profile.thinking() {
            options.insert("thinking".into(), "off".into());
        }
        options.insert(key, value);
        ai::check_options(&options).map_err(|(_, m)| m)?;
        Ok(options)
    }

    /// The `--settings` file. With an `env` block it has a name of its own, so that Tests of two
    /// profiles never share one.
    fn settings(
        &self,
        name: &str,
        env: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<PathBuf, String> {
        let mut settings = serde_json::json!({"permissions": {"deny": NO_TOOLS}});
        if env.is_empty() {
            return call_settings(self.hub, "settings.json", &settings);
        }
        settings["env"] = serde_json::Value::Object(env.clone());
        let file = format!("{name}-{}.json", self.profile.name);
        call_settings(self.hub, &file, &settings)
    }

    /// `(status, detail, whole output)` of one call.
    fn call(
        &self,
        args: Vec<std::ffi::OsString>,
        stdin: Option<String>,
        settings: &Path,
    ) -> Result<(&'static str, String, String), String> {
        let call = Call {
            claude: &self.tools.claude,
            args,
            env: &self.env,
            stdin,
            limit: Duration::from_secs(90),
        };
        let ended = call.run(settings, self.secrets)?;
        let result = result_line(&ended.stdout);
        let (status, detail) = match ended.code {
            Some(c) => classify(c, result, &ended.stderr),
            None => ("error", "timed out after 90 s".to_owned()),
        };
        Ok((status, detail, format!("{result}\n{}", ended.stderr)))
    }

    fn picture(&self, model: Option<&str>, settings: &Path) -> Result<Learned, String> {
        let args = spawn::picture_argv(model, settings);
        let (status, detail, output) =
            self.call(args, Some(picture_message(self.bands)), settings)?;
        if status != "ok" {
            return Ok(Learned {
                value: None,
                detail,
            });
        }
        let json: serde_json::Value =
            serde_json::from_str(output.lines().next().unwrap_or_default()).unwrap_or_default();
        let answer = json["result"].as_str().unwrap_or_default();
        Ok(if names_bands(answer, self.bands) {
            Learned {
                value: Some("yes"),
                detail: String::new(),
            }
        } else {
            Learned {
                value: Some("no"),
                detail: format!("It answered: {}", first_line(answer)),
            }
        })
    }

    fn try_options(
        &self,
        model: Option<&str>,
        options: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Learned, String> {
        let settings = self.settings("try", &spawn::option_env(options))?;
        let (status, detail, output) =
            self.call(spawn::probe_argv(model, &settings), None, &settings)?;
        let value = match status {
            "ok" => Some("accepted"),
            status if is_refusal(status, &output) => Some("refused"),
            _ => None,
        };
        Ok(Learned { value, detail })
    }

    fn record(
        &self,
        probes: &[Probe],
        tried: Option<&serde_json::Map<String, serde_json::Value>>,
        via: crate::audit::Via,
    ) -> Result<(), String> {
        let at = util::now_iso();
        let row = |model: &str| {
            serde_json::json!({"model": model, "base_url": self.profile.base_url,
                "format": self.profile.format, "at": at})
        };
        // The tried key is the last one; before it there can only be `thinking`.
        let one = tried.and_then(|t| t.iter().find(|(k, _)| t.len() == 1 || *k != "thinking"));
        let (mut pictures, mut values) = (Vec::new(), Vec::new());
        for p in probes {
            if let Some(value) = p.picture.as_ref().and_then(|l| l.value) {
                let mut r = row(&p.model);
                r["value"] = value.into();
                pictures.push(r);
            }
            let learned = p.tried.as_ref();
            if let (Some((key, value)), Some((result, detail))) =
                (one, learned.and_then(|l| Some((l.value?, &l.detail))))
            {
                let mut r = row(&p.model);
                r["key"] = key.as_str().into();
                r["value"] = value.clone();
                if ai_caps::depends_on_thinking(key) {
                    r["thinking"] = ai_caps::thinking_state(self.profile.thinking()).into();
                }
                r["result"] = result.into();
                r["detail"] = detail.as_str().into();
                values.push(r);
            }
        }
        let results: Vec<serde_json::Value> = probes.iter().map(Probe::to_json).collect();
        let what = one.map(|(key, value)| serde_json::json!({key: value}));
        ai::audit_test(self.hub, &self.profile.name, &results, what.as_ref(), via);
        let test = serde_json::json!({"at": at, "results": results, "pictures": pictures, "tried": values});
        ai::record_test(self.hub, &self.profile.name, &test)
    }
}

/// The tools an AI Test and a question may not use.
const NO_TOOLS: [&str; 7] = [
    "Bash",
    "Edit",
    "Write",
    "Read",
    "WebFetch",
    "WebSearch",
    "Agent",
];

/// Writes a `--settings` file in the hub's `ai-test` folder, where the short calls run.
fn call_settings(hub: &Path, name: &str, settings: &serde_json::Value) -> Result<PathBuf, String> {
    let dir = hub.join(".dtech-aidlc").join("ai-test");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join(name);
    std::fs::write(&path, settings.to_string())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// One short `claude` call, in its own process group.
struct Call<'a> {
    claude: &'a Path,
    args: Vec<std::ffi::OsString>,
    env: &'a [(String, String)],
    stdin: Option<String>,
    limit: Duration,
}

/// How a [`Call`] ended: its exit code, `None` when it was killed at the limit, and its output
/// with the secrets masked.
struct Ended {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Call<'_> {
    /// Runs it in the folder of `settings` and waits for its end or the limit.
    fn run(self, settings: &Path, secrets: &[String]) -> Result<Ended, String> {
        use std::io::{Read, Write};
        let mut child = Command::new(self.claude)
            .args(self.args)
            .current_dir(settings.parent().unwrap_or(settings))
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.claude.display()))?;
        if let (Some(mut pipe), Some(text)) = (child.stdin.take(), self.stdin) {
            // On its own thread: a child that does not read must not outlast the limit. The write
            // fails, and the thread ends, when the child is gone.
            std::thread::spawn(move || {
                let _ = pipe.write_all(text.as_bytes());
            });
        }
        let reader = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut b = String::new();
                let _ = r.read_to_string(&mut b);
                b
            })
        };
        let so = reader(Box::new(child.stdout.take().expect("piped")));
        let se = reader(Box::new(child.stderr.take().expect("piped")));
        let code = wait_probe(&mut child, self.limit, Child::try_wait);
        // After an error too the group is dead, so the pipes are closed and both readers end.
        let text = |t: std::thread::JoinHandle<String>| {
            util::mask_secrets(&t.join().unwrap_or_default(), secrets)
        };
        let (stdout, stderr) = (text(so), text(se));
        Ok(Ended {
            code: code?,
            stdout,
            stderr,
        })
    }
}

/// What [`ask_once`] asks: `system` holds the instructions, `input` the untrusted data.
pub struct Question<'a> {
    pub system: &'a str,
    pub input: String,
    pub limit: Duration,
}

/// The end of [`ask_once`].
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// The profile and the model asked for, once they are known.
    pub profile: Option<String>,
    pub model: Option<String>,
    pub answer: Result<String, title_suggest::Reason>,
}

/// Asks the hub's active AI profile one question: one `claude -p` call without tools, with the
/// input on stdin. The GitHub login is not read, so a problem there
/// cannot stop it.
pub fn ask_once(
    hub: &Path,
    home: &Path,
    base: &[(String, String)],
    kc: &Keychain,
    tools: &Tools,
    question: Question,
) -> Asked {
    use title_suggest::Reason;
    // An `ai_env` error carries no secret value.
    let se = match spawn::ai_env(hub, home, base, kc, None) {
        Ok(se) => se,
        Err(e) => {
            return Asked {
                profile: None,
                model: None,
                answer: Err(Reason::Profile(e)),
            }
        }
    };
    let secrets = se.secrets();
    let env: Vec<(String, String)> = se
        .vars
        .into_iter()
        .filter(|(k, _)| k != "DTECH_AIDLC_ROOT")
        .collect();
    // Its own file, so a running AI Test does not change it.
    let settings = serde_json::json!({"permissions": {"deny": NO_TOOLS}, "disableAllHooks": true});
    let ended = call_settings(hub, "suggest-settings.json", &settings).and_then(|settings| {
        let call = Call {
            claude: &tools.claude,
            args: spawn::ask_argv(&se.profile, question.system, &settings),
            env: &env,
            stdin: Some(question.input),
            limit: question.limit,
        };
        call.run(&settings, &secrets)
    });
    let answer = match ended {
        Err(e) => Err(Reason::Failed(util::mask_secrets(&e, &secrets))),
        Ok(Ended { code: None, .. }) => Err(Reason::Timeout(question.limit.as_secs())),
        Ok(Ended {
            code: Some(code),
            stdout,
            stderr,
        }) => match classify(code, &stdout, &stderr) {
            ("ok", _) => {
                let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
                Ok(v["result"].as_str().unwrap_or_default().to_owned())
            }
            (_, detail) => Err(Reason::Failed(detail)),
        },
    };
    Asked {
        model: spawn::small_model(&se.profile),
        profile: Some(se.profile.name),
        answer,
    }
}

/// Records, before it starts, the session that can read the images of `task`, with the folders its
/// environment `vars` makes Claude Code use. Without this record its copies could not be found
/// when the task is deleted, so the session does not start.
fn record_images(
    hub: &Path,
    task: &str,
    session: Option<&str>,
    vars: &[(String, String)],
) -> Result<(), String> {
    let var = |name: &str| {
        let found = vars.iter().find(|(k, v)| k == name && !v.is_empty());
        found.map(|(_, v)| v.clone())
    };
    let config = session_usage::claude_config(None, var("HOME").map(Into::into))?;
    images::record_session(
        hub,
        &images::Session {
            task: task.to_owned(),
            session: session.ok_or("no session id for the images")?.to_owned(),
            config,
            tmp: var("TMPDIR").unwrap_or_else(|| "/tmp".into()).into(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn classify_table() {
        let ok = r#"{"is_error":false,"result":"OK","duration_ms":404}"#;
        assert_eq!(classify(0, ok, ""), ("ok", String::new()));
        assert_eq!(
            classify(1, "", "API Error: 404 not_found_error model").0,
            "model_not_found"
        );
        assert_eq!(
            classify(
                1,
                r#"{"is_error":true,"result":"model gw-x does not exist"}"#,
                ""
            )
            .0,
            "model_not_found"
        );
        assert_eq!(
            classify(1, "", "API Error: 401 authentication_error").0,
            "no_permission"
        );
        assert_eq!(
            classify(
                1,
                r#"{"is_error":true,"result":"Invalid API key · Fix external API key"}"#,
                ""
            )
            .0,
            "no_permission"
        );
        assert_eq!(
            classify(1, "Not logged in · Please run /login", "").0,
            "no_permission"
        );
        // A 404 elsewhere in the JSON is never matched.
        let e = classify(
            1,
            r#"{"is_error":true,"result":"boom","duration_ms":404}"#,
            "",
        );
        assert_eq!(e, ("error", "boom".to_owned()));
        let long = "x".repeat(300);
        let e = classify(2, "", &format!("\n{long}\nsecond"));
        assert_eq!((e.0, e.1.len()), ("error", 200));
    }

    /// P2d AC2: a poll error kills and reaps the probe's group.
    #[test]
    fn wait_probe_kills_on_error() {
        let mut c = Command::new("sh")
            .args(["-c", "sleep 30"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pgid = c.id();
        let r = wait_probe(&mut c, Duration::from_secs(90), |_| {
            Err(std::io::Error::other("boom"))
        });
        assert_eq!(r, Err("probe: boom".to_owned()));
        assert!(!group_alive(pgid), "group {pgid} still alive");
    }

    #[test]
    fn guarded_catches_panic() {
        assert_eq!(guarded("tick", || -> () { panic!("x") }), None);
        let mut count = 0;
        assert_eq!(guarded("tick", || count += 1), Some(()));
        assert_eq!(count, 1);
    }

    #[test]
    fn ident_of_self_group_child() {
        let mut c = Command::new("sleep")
            .arg("5")
            .process_group(0)
            .spawn()
            .unwrap();
        let a = ident(c.id()).unwrap();
        let argv0 = |i: &Ident| i.shown.as_ref().unwrap().argv0.clone();
        assert!(argv0(&a).ends_with("sleep"), "{a:?}");
        // `ps` can show another start time in between, when the clock is set.
        let again = ident(c.id()).unwrap();
        assert!(a.born.is_some(), "{a:?}");
        assert_eq!((&again.born, argv0(&again)), (&a.born, argv0(&a)));
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!(ident(c.id()), None);
    }

    /// A run with the process number 77 and this record of it.
    fn recorded(born: Option<&str>, shown: Option<Shown>, exit: Option<i32>) -> Run {
        let v = json!({"state": "done", "stage": "build", "queued_at": 1, "pid": 77, "exit": exit});
        let born = born.map(str::to_owned);
        Run {
            ident: (born.is_some() || shown.is_some()).then_some(Ident { born, shown }),
            ..Run::from_json(&v).unwrap()
        }
    }

    fn shown_at(start: &str) -> Option<Shown> {
        Some(Shown {
            start: start.into(),
            argv0: "claude".into(),
        })
    }

    /// R6, AC14: every rule, with given answers of the system, so no clock takes part.
    #[test]
    fn session_table() {
        use Session::{Gone, Runs, Unknown};
        let process = |born: &str, leads_group| Found::Process {
            born: born.into(),
            leads_group,
        };
        let same = process("boot/1", true);
        let member = process("boot/1", false);
        let silent = Found::Unknown;
        let old = || shown_at("10:00");
        // `ps` shows 10:00 now.
        for (born, shown, exit, found, expected) in [
            (Some("boot/1"), old(), None, &same, Runs),
            // The clock was set, or `ps` could not run when the session started.
            (Some("boot/1"), shown_at("09:59"), None, &same, Runs),
            (Some("boot/1"), None, None, &same, Runs),
            // A process can leave its group.
            (Some("boot/1"), None, None, &member, Runs),
            (Some("boot/1"), old(), Some(0), &same, Runs),
            // Another process got the number, also when `ps` shows the same second.
            (Some("boot/0"), old(), None, &same, Gone),
            // Records of older versions.
            (None, old(), None, &same, Runs),
            (None, old(), Some(-1), &same, Runs),
            (None, old(), None, &member, Gone),
            (None, old(), Some(0), &same, Gone),
            (None, shown_at("09:59"), None, &same, Unknown),
            (None, shown_at("09:59"), Some(-1), &same, Unknown),
            (None, shown_at("09:59"), Some(1), &same, Gone),
            (None, None, None, &same, Unknown),
            // The system does not say.
            (Some("boot/1"), old(), None, &silent, Runs),
            (Some("boot/1"), shown_at("09:59"), None, &silent, Unknown),
            (Some("boot/1"), None, None, &silent, Unknown),
            (Some("boot/1"), None, Some(0), &silent, Gone),
            (None, None, None, &silent, Unknown),
        ] {
            let run = recorded(born, shown, exit);
            let case = format!("{run:?} {found:?}");
            assert_eq!(
                judge(&run, found.clone(), || shown_at("10:00")),
                expected,
                "{case}"
            );
            // What was not recorded is not equal to what cannot be read.
            if run.ident.as_ref().is_none_or(|i| i.shown.is_none()) {
                assert_eq!(judge(&run, found.clone(), || None), expected, "{case}");
            }
            // However it was recorded, a process that is gone is gone.
            let ended = judge(&run, Found::Nothing, || shown_at("10:00"));
            assert_eq!(ended, Gone, "{case}");
        }
    }

    /// The process can end after the question; the answer still names it.
    #[test]
    fn way_out_names_the_process_that_was_asked_about() {
        let mut ended = Command::new("true").spawn().unwrap();
        ended.wait().unwrap();
        let mut run = recorded(None, None, None);
        run.pid = Some(ended.id());
        let way_out = run.way_out(Session::Unknown).unwrap();
        crate::removal::tests::assert_way_out(&way_out, ended.id());
        for known in [Session::Runs, Session::Gone] {
            assert_eq!(run.way_out(known), None, "{known:?}");
        }
    }

    /// The same with a real process, from its start until after its end.
    #[test]
    fn session_runs_until_its_process_ends() {
        let mut child = crate::removal::tests::group_leader();
        let mut run = recorded(None, None, None);
        run.pid = Some(child.id());
        assert_eq!(session(&run), Session::Unknown);
        run.ident = ident(child.id());
        assert_eq!(session(&run), Session::Runs);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(session(&run), Session::Gone);
        for pid in [None, Some(0), Some(1)] {
            run.pid = pid;
            assert_eq!(session(&run), Session::Gone, "{pid:?}");
        }
    }

    // ---- Starting a session ----

    use crate::removal::tests::with_runner::runner as test_runner;

    /// How often the `claude` of this hub was called.
    fn calls(hub: &Path) -> usize {
        std::fs::read_dir(hub.parent().unwrap().join("calls")).map_or(0, |dir| dir.count())
    }

    /// BR-RUN-18: a tick reads all runs first, and a person can pause one of them before its turn.
    #[test]
    fn run_paused_after_the_tick_read_it_is_not_started() {
        let hub = intent::tests::at_build("start-paused");
        let mut r = test_runner(&hub);
        runner::enqueue(&hub, "x", 1).unwrap();
        let paused = runner::pause(&hub, "x", 2).unwrap();

        let started = r.start("x", util::now_ms(), 60_000);

        assert!(!started);
        assert_eq!(runner::load(&hub, "x").unwrap(), Some(paused));
        assert_eq!(calls(&hub), 0, "a session was started and killed again");
    }

    fn born(pid: u32) -> String {
        match process::look(pid) {
            Found::Process { born, .. } => born,
            other => panic!("{pid}: {other:?}"),
        }
    }

    /// A queued run whose earlier session is surely `pid`.
    fn queued_beside(hub: &Path, pid: u32, born: String) {
        runner::enqueue(hub, "x", 1).unwrap();
        let stored = runner::update(hub, "x", |cur| -> Result<Run, ()> {
            Ok(Run {
                pid: Some(pid),
                ident: Some(Ident {
                    born: Some(born),
                    shown: None,
                }),
                ..cur.unwrap()
            })
        });
        stored.unwrap().unwrap();
    }

    fn assert_still_stopping(hub: &Path, pid: u32) {
        let run = runner::load(hub, "x").unwrap().unwrap();
        assert_eq!(
            (&*run.state, run.reason.as_deref(), run.pid),
            ("queued", Some(STILL_STOPPING), Some(pid))
        );
        assert_eq!(calls(hub), 0, "a second session was started");
    }

    /// R6: a session that cannot be ended keeps the next one waiting, until it has ended.
    #[test]
    fn start_waits_for_a_session_that_cannot_be_ended() {
        let hub = intent::tests::at_build("start-stuck");
        let mut r = test_runner(&hub);
        // Signals go to its group, and it leads none: like KILL in a disk wait, they do not end it.
        let mut stuck = Command::new("sleep").arg("60").spawn().unwrap();
        queued_beside(&hub, stuck.id(), born(stuck.id()));

        for _ in 0..2 {
            assert!(!r.start("x", util::now_ms(), 60_000));
            assert_still_stopping(&hub, stuck.id());
        }
        assert_eq!(r.killed.get("x"), Some(&stuck.id()));

        stuck.kill().unwrap();
        stuck.wait().unwrap();
        assert!(r.start("x", util::now_ms(), 60_000));
        assert!(r.killed.is_empty());
        r.shutdown();
    }

    /// Signalling takes up to 7 seconds and holds up all runs, so a later tick only asks again.
    #[test]
    fn session_that_outlived_kill_is_not_signalled_again() {
        let hub = intent::tests::at_build("start-killed");
        let mut r = test_runner(&hub);
        let mut stuck = crate::removal::tests::group_leader();
        queued_beside(&hub, stuck.id(), born(stuck.id()));
        r.killed.insert("x".into(), stuck.id());

        let started = r.start("x", util::now_ms(), 60_000);

        let still_runs = stuck.try_wait().unwrap().is_none();
        stuck.kill().unwrap();
        stuck.wait().unwrap();
        assert!(!started && still_runs, "it was signalled again");
        assert_still_stopping(&hub, stuck.id());
    }

    // ---- One question ----

    use crate::title_suggest::Reason;
    use serde_json::json;

    const KEY: &str = "sk-test-SECRET-1234";
    const TASK_TEXT: &str = "Hide cancelled orders";

    /// A temp hub with a `machine`, an `apikey` (`direct`) and an endpoint (`gw`) profile, and a
    /// `claude` that logs its arguments, env and stdin to files and then runs `body`.
    struct Ask {
        hub: PathBuf,
        tools: Tools,
    }

    impl Ask {
        fn new(active: &str, body: &str) -> Ask {
            let hub = std::env::temp_dir().join(format!("dtech-aidlc-ask-{}", util::uniq()));
            std::fs::create_dir_all(hub.join(".dtech-aidlc")).unwrap();
            let hub = hub.canonicalize().unwrap();
            let config = json!({"hub_id": "0123456789abcdef", "ai": {"active": active, "profiles": {
                "machine": {"kind": "machine"},
                "direct": {"kind": "apikey"},
                "gw": {"kind": "endpoint", "base_url": "https://gw.example", "auth": "bearer",
                    "models": {"haiku": "gw-small", "opus": "gw-big"}, "default_model": "opus"}}}});
            std::fs::write(hub.join(".dtech-aidlc/config.json"), config.to_string()).unwrap();
            let claude = hub.join("claude");
            let dir = hub.display();
            let script = format!(
                "#!/bin/sh\necho x >> '{dir}/calls'\nprintf '%s\\0' \"$@\" > '{dir}/argv'\nenv > '{dir}/env'\n{body}\n"
            );
            util::write_script(&claude, &script);
            let tools = Tools {
                claude,
                gh: hub.join("missing-gh"),
                github_url: String::new(),
            };
            let ask = Ask { hub, tools };
            for p in ["direct", "gw"] {
                ask.keychain()
                    .set(&ai::service("0123456789abcdef", p), ai::ACCOUNT, KEY)
                    .unwrap();
            }
            ask
        }

        /// Answers `Hide orders`, after reading its stdin.
        fn answering(active: &str) -> Ask {
            Ask::new(
                active,
                r#"cat > "$(dirname "$0")/stdin"; echo '{"is_error":false,"result":"Hide orders"}'"#,
            )
        }

        fn keychain(&self) -> Keychain {
            Keychain::Fake(self.hub.join("kc"))
        }

        fn ask(&self, limit: Duration) -> Asked {
            let base = [
                ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
                ("GH_TOKEN".to_owned(), "gh-parent".to_owned()),
                ("ANTHROPIC_API_KEY".to_owned(), "parent".to_owned()),
            ];
            let question = Question {
                system: "Write a title.",
                input: TASK_TEXT.to_owned(),
                limit,
            };
            let home = self.hub.join("home");
            ask_once(
                &self.hub,
                &home,
                &base,
                &self.keychain(),
                &self.tools,
                question,
            )
        }

        fn log(&self, name: &str) -> String {
            std::fs::read_to_string(self.hub.join(name)).unwrap_or_default()
        }

        fn argv(&self) -> Vec<String> {
            let text = self.log("argv");
            let args = text.split_terminator('\0');
            args.map(str::to_owned).collect()
        }

        /// The argument after `flag`.
        fn arg(&self, flag: &str) -> Option<String> {
            let argv = self.argv();
            let at = argv.iter().position(|a| a == flag)?;
            argv.get(at + 1).cloned()
        }
    }

    impl Drop for Ask {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.hub);
        }
    }

    /// AC34: the active profile's env and model, no tools, no GitHub token, and the task text on
    /// stdin only.
    #[test]
    fn ask_once_uses_active_profile_without_tools_or_task_text_in_args() {
        for (profile, model, secret) in [
            ("gw", "gw-small", "ANTHROPIC_AUTH_TOKEN=sk-test-SECRET-1234"),
            ("direct", "haiku", "ANTHROPIC_API_KEY=sk-test-SECRET-1234"),
        ] {
            let ask = Ask::answering(profile);
            let asked = ask.ask(Duration::from_secs(20));
            assert_eq!(asked.answer.as_deref(), Ok("Hide orders"), "{profile}");
            assert_eq!(asked.profile.as_deref(), Some(profile));
            assert_eq!(asked.model.as_deref(), Some(model));
            assert_eq!(ask.log("calls").lines().count(), 1, "one call");
            assert_eq!(ask.log("stdin"), TASK_TEXT);
            assert_eq!(ask.arg("--model").as_deref(), Some(model));
            assert_eq!(ask.arg("--tools").as_deref(), Some(""));
            assert_eq!(ask.arg("--max-turns").as_deref(), Some("1"));
            assert_eq!(
                ask.arg("--system-prompt").as_deref(),
                Some("Write a title.")
            );
            let argv = ask.argv();
            for flag in ["-p", "--strict-mcp-config", "--no-session-persistence"] {
                assert!(argv.iter().any(|a| a == flag), "{flag}: {argv:?}");
            }
            assert!(!argv.iter().any(|a| a.contains(TASK_TEXT)), "{argv:?}");
            let env = ask.log("env");
            assert!(env.lines().any(|l| l == secret), "{env}");
            for absent in ["GH_TOKEN", "DTECH_AIDLC_ROOT", "parent"] {
                assert!(!env.contains(absent), "{absent}: {env}");
            }
        }
    }

    /// P2: the user settings could send the question to another endpoint, so only a `machine`
    /// profile, whose login can be there, reads them. No hook runs for any kind.
    #[test]
    fn ask_once_ignores_user_settings_for_a_keyed_profile() {
        for (profile, sources) in [("machine", "user"), ("direct", ""), ("gw", "")] {
            let ask = Ask::answering(profile);
            ask.ask(Duration::from_secs(20)).answer.unwrap();
            assert_eq!(ask.arg("--setting-sources").as_deref(), Some(sources));
            let path = ask.arg("--settings").unwrap();
            assert!(path.ends_with("/ai-test/suggest-settings.json"), "{path}");
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(v["disableAllHooks"], true);
            let deny = v["permissions"]["deny"].as_array().unwrap();
            assert!(deny.contains(&json!("Bash")) && deny.contains(&json!("Read")));
        }
    }

    /// AC36: at the limit the whole process group ends.
    #[test]
    fn ask_once_kills_the_group_at_the_limit() {
        let ask = Ask::new("direct", r#"echo $$ > "$(dirname "$0")/pid"; sleep 60"#);
        let start = Instant::now();
        let asked = ask.ask(Duration::from_secs(1));
        assert_eq!(asked.answer, Err(Reason::Timeout(1)));
        assert!(start.elapsed() < Duration::from_secs(10));
        let pid: u32 = ask.log("pid").trim().parse().unwrap();
        assert!(!group_alive(pid), "group {pid} still alive");
    }

    /// AC36: a hub that cannot use GitHub still gets an answer; its sessions would not start.
    #[test]
    fn ask_once_ignores_a_github_login_problem() {
        let ask = Ask::answering("direct");
        github::set_method(&ask.hub, "B", crate::audit::Via::Cli).unwrap();
        let (home, kc) = (ask.hub.join("home"), ask.keychain());
        assert!(spawn::session_env(&ask.hub, &home, &[], &kc, None).is_err());
        let asked = ask.ask(Duration::from_secs(20));
        assert_eq!(asked.answer.as_deref(), Ok("Hide orders"));
    }

    /// AC36: a failed call and a profile without a key say why, and no secret is shown.
    #[test]
    fn ask_once_says_why_it_failed() {
        let ask = Ask::new(
            "direct",
            r#"echo "API Error: 401 for $ANTHROPIC_API_KEY" >&2; exit 1"#,
        );
        let Err(Reason::Failed(why)) = ask.ask(Duration::from_secs(20)).answer else {
            panic!("a failed call");
        };
        assert!(
            why.contains("API Error: 401") && !why.contains(KEY),
            "{why}"
        );
        ask.keychain()
            .delete(&ai::service("0123456789abcdef", "direct"), ai::ACCOUNT)
            .unwrap();
        let Err(Reason::Profile(why)) = ask.ask(Duration::from_secs(20)).answer else {
            panic!("a profile problem");
        };
        assert!(why.contains("no key set"), "{why}");
        assert_eq!(ask.log("calls").lines().count(), 1);
    }

    impl Ask {
        /// A Test of `gw` whose picture shows red, blue, white.
        fn test(&self, try_value: Option<TryValue>) -> Vec<Probe> {
            let (home, base) = (
                self.hub.join("home"),
                [("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
            );
            let kc = self.keychain();
            let se = spawn::session_env(&self.hub, &home, &base, &kc, Some("gw")).unwrap();
            let secrets = se.secrets();
            let test = AiTest::new(&self.hub, &self.tools, se, &secrets, [0, 2, 5]);
            test.run(try_value, crate::audit::Via::Cli).unwrap()
        }

        fn gateway(&self) -> ai::Profile {
            let mut all = ai::load(&self.hub).unwrap().profiles.into_iter();
            all.find(|p| p.name == "gw").unwrap()
        }

        fn sees(&self, model: &str) -> ai_caps::Sees {
            let p = self.gateway();
            ai_caps::image_mark(&p, model, &ai::tests_of(&self.hub, &p)).value
        }
    }

    /// Answers a text with OK and a picture with `answer`.
    fn picture_fake(answer: &str) -> String {
        format!(
            r#"case " $* " in *" --input-format "*) cat > "$(dirname "$0")/stdin"; {answer} ;; *) echo '{{"is_error":false,"result":"OK"}}' ;; esac"#
        )
    }

    /// AC22, and the one more call of AC17.
    #[test]
    fn picture_right_wrong_and_error() {
        let says = |text: &str| {
            format!(
                r#"echo '{{"type":"system"}}'; echo '{{"type":"result","is_error":false,"result":"{text}"}}'"#
            )
        };
        let ask = Ask::new("gw", &picture_fake(&says("Red, blue, white.")));
        let probes = ask.test(None);
        // Two models, a text and a picture each.
        assert_eq!((probes.len(), ask.log("calls").lines().count()), (2, 4));
        let yes = Learned {
            value: Some("yes"),
            detail: String::new(),
        };
        assert_eq!(probes[0].picture, Some(yes));
        assert_eq!(probes[0].tried, None);
        assert_eq!(ask.sees("gw-big"), ai_caps::Sees::Yes);
        let sent: serde_json::Value = serde_json::from_str(&ask.log("stdin")).unwrap();
        assert_eq!(
            sent["message"]["content"][0]["source"]["media_type"],
            "image/png"
        );
        assert!(!ask.argv().iter().any(|a| a.contains("red")));
        let fake = |answer: &str| {
            let script = format!("#!/bin/sh\n{}\n", picture_fake(answer));
            util::write_script(&ask.tools.claude, &script);
        };
        // An error changes nothing; wrong colours do, also without an error.
        fake(r#"echo "API Error: 500 for $ANTHROPIC_AUTH_TOKEN" >&2; exit 1"#);
        let picture = ask.test(None)[0].picture.clone().unwrap();
        assert_eq!(picture.value, None);
        assert!(picture.detail.contains("API Error: 500") && !picture.detail.contains(KEY));
        assert_eq!(ask.sees("gw-big"), ai_caps::Sees::Yes);
        for wrong in ["blue, red, white", "red, blue", "I cannot see pictures"] {
            fake(&says(wrong));
            assert_eq!(
                ask.test(None)[0].picture.as_ref().unwrap().value,
                Some("no")
            );
            assert_eq!(ask.sees("gw-big"), ai_caps::Sees::No, "{wrong}");
        }
    }

    /// Who paid for which calls can be read later; what was answered cannot.
    #[test]
    fn test_is_audited() {
        let answer =
            r#"echo '{"type":"result","is_error":false,"result":"blue, a private answer"}'"#;
        let ask = Ask::new("gw", &picture_fake(answer));
        let lines = || {
            let all = crate::audit::tail(crate::audit::Scope::Hub(&ask.hub), "settings", 50);
            all.into_iter()
                .filter(|l| l["key"] == "gw.test")
                .collect::<Vec<_>>()
        };
        ask.test(None);
        ask.test(Some(("reasoning".to_owned(), json!("max"))));
        // One line per Test, newest first.
        let all = lines();
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(
            (&all[0]["group"], &all[0]["via"]),
            (&json!("ai"), &json!("cli"))
        );
        assert_eq!(all[0]["new"]["try"], json!({"reasoning": "max"}));
        assert_eq!(all[1]["new"]["try"], json!(null));
        assert_eq!(
            all[1]["new"]["models"][0],
            json!({"model": "gw-small", "status": "ok", "picture": "no", "tried": null})
        );
        assert_eq!(all[0]["new"]["models"][0]["tried"], "accepted");
        // Neither the key nor what a provider wrote, also when a call fails.
        let fails =
            "#!/bin/sh\necho \"API Error: 401 private for $ANTHROPIC_AUTH_TOKEN\" >&2; exit 1\n";
        util::write_script(&ask.tools.claude, fails);
        ask.test(None);
        let all = lines();
        assert_eq!(all[0]["new"]["models"][0]["status"], "no_permission");
        let text = json!(all).to_string();
        assert!(!text.contains("private") && !text.contains(KEY), "{text}");
    }

    #[test]
    fn tried_value_is_recorded_masked() {
        let fake = |code: &str| {
            format!(
                r#"case "$*" in *try-gw.json*) echo "API Error: {code} level max for $ANTHROPIC_AUTH_TOKEN" >&2; exit 1 ;; *) echo '{{"is_error":false,"result":"OK"}}' ;; esac"#
            )
        };
        let max = || Some(("reasoning".to_owned(), json!("max")));
        let ask = Ask::new("gw", &fake("400"));
        let probes = ask.test(max());
        assert!(probes.iter().all(|p| p.status == "ok"), "{probes:?}");
        let tried = probes[0].tried.clone().unwrap();
        assert_eq!(tried.value, Some("refused"));
        assert!(tried.detail.contains("level max") && !tried.detail.contains(KEY));
        let known = |ask: &Ask| {
            let p = ask.gateway();
            let provider = ai_caps::Provider::of(&p);
            let tests = ai::tests_of(&ask.hub, &p);
            ai_caps::works("reasoning", &json!("max"), provider, "gw-big", true, &tests)
        };
        assert_eq!(known(&ask), ai_caps::Known::No);
        // A busy provider says nothing about the value.
        util::write_script(&ask.tools.claude, &format!("#!/bin/sh\n{}\n", fake("529")));
        assert_eq!(ask.test(max())[0].tried.as_ref().unwrap().value, None);
        let answers = "#!/bin/sh\necho '{\"is_error\":false,\"result\":\"OK\"}'\n";
        util::write_script(&ask.tools.claude, answers);
        ask.test(max());
        assert!(matches!(known(&ask), ai_caps::Known::Accepted(_)));
        let settings = ask.hub.join(".dtech-aidlc/ai-test/try-gw.json");
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(settings).unwrap()).unwrap();
        assert_eq!(settings["env"]["CLAUDE_CODE_EFFORT_LEVEL"], "max");
    }

    /// A value accepted with thinking off says nothing about thinking on, and both results stay.
    #[test]
    fn tried_temperature_is_recorded_per_thinking_state() {
        let ask = Ask::new("gw", r#"echo '{"is_error":false,"result":"OK"}'"#);
        let works = || {
            let p = ask.gateway();
            let provider = ai_caps::Provider::of(&p);
            let tests = ai::tests_of(&ask.hub, &p);
            [true, false].map(|thinking| {
                let value = json!(0.3);
                ai_caps::works("temperature", &value, provider, "gw-big", thinking, &tests).works()
            })
        };
        let try_it = || ask.test(Some(("temperature".to_owned(), json!(0.3))));
        let path = ask.hub.join(".dtech-aidlc/config.json");
        let on = std::fs::read_to_string(&path).unwrap();
        let mut off: serde_json::Value = serde_json::from_str(&on).unwrap();
        off["ai"]["profiles"]["gw"]["thinking"] = json!("off");

        std::fs::write(&path, off.to_string()).unwrap();
        try_it();
        assert_eq!(works(), [false, true]);
        std::fs::write(&path, on).unwrap();
        try_it();
        assert_eq!(works(), [true, true]);
    }
}

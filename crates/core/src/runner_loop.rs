//! The hub runner loop (spec D2, D3, D5): spawns one `claude -p` session per queued intent, up to
//! `max_parallel`, and acts on [`runner::decide`]. Each session is its own process group, so a
//! kill takes its subprocesses too. Unix only.

use crate::keychain::Keychain;
use crate::runner::{self, Ident, Next, Run};
use crate::spawn::{self, Tools};
use crate::{
    ai, changes, config, github, intent, live_log, pr_status, proof, repos, session_usage, stages,
    store, telemetry, util, worktree,
};
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long a session may keep running after its stage moved on (spec D3).
const MOVED_GRACE_MS: i64 = 10_000;

/// How often a running session's token usage is read from its transcript.
const USAGE_EVERY_MS: i64 = 15_000;

/// How often the CI of a deploy that waits on a person is read.
const CI_EVERY_MS: i64 = 60_000;

/// Why a queued run does not start yet.
const BEING_REMOVED: &str = "its worktrees are being removed";

pub struct Runner {
    hub: PathBuf,
    home: PathBuf,
    tools: Tools,
    base_env: Vec<(String, String)>,
    children: HashMap<String, Child>,
    /// When a running session's stage was first seen moved on.
    moved: HashMap<String, i64>,
    /// When each running session's usage was last recorded.
    usage_at: HashMap<String, i64>,
    /// When each waiting deploy's CI was last read.
    ci_at: HashMap<String, i64>,
}

/// Sends TERM to the group, polls for up to 5 s, then KILL. `child` is reaped while polling, so
/// an exited leader does not linger as a zombie in the group.
fn kill_group(pid: u32, mut child: Option<&mut Child>) {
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

/// The identity of a group leader (pgid = pid): start time and first command token.
pub(crate) fn ident(pid: u32) -> Option<Ident> {
    if ps_field(pid, "pgid")? != pid.to_string() {
        return None;
    }
    let start = ps_field(pid, "lstart")?;
    let argv0 = ps_field(pid, "command")?
        .split_whitespace()
        .next()?
        .to_owned();
    Some(Ident { start, argv0 })
}

/// Whether the recorded session process still runs: its pid has the recorded identity. A pid that
/// another program got since then does not count.
pub(crate) fn session_alive(run: &Run) -> bool {
    match (run.pid, run.ident.as_ref()) {
        (Some(pid), Some(recorded)) => ident(pid).as_ref() == Some(recorded),
        _ => false,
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

    /// Records the token usage of the run's session (`--session-id`) from its transcript, owned
    /// by the intent; the newest snapshot replaces the older rows. Never fatal.
    fn record_usage(&self, id: &str, run: &Run, checkpoint: &str) {
        let Some(session) = run.session.as_deref() else {
            return;
        };
        if !telemetry::enabled() {
            return;
        }
        let get = |k: &str| {
            self.base_env
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| std::ffi::OsString::from(v))
        };
        let Ok(config) = session_usage::claude_config(get("CLAUDE_CONFIG_DIR"), get("HOME")) else {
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

    /// A paused run: its session (if this runner started one) is stopped, its usage recorded.
    fn stop_paused(&mut self, id: &str, run: &Run) {
        if let Some(mut child) = self.children.remove(id) {
            kill_group(child.id(), Some(&mut child));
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
            match run.state.as_str() {
                "running" => self.check_running(&id, &run, now_ms),
                "done" => {}
                "paused" => {
                    self.stop_paused(&id, &run);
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
                    if self.start(&id, &run, now_ms, timeout_ms) {
                        running += 1;
                    }
                }
                Some(n) => self.apply(&id, n, None, now_ms),
                None => {}
            }
        }
    }

    fn check_running(&mut self, id: &str, run: &Run, now_ms: i64) {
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
                self.moved.remove(id);
                self.usage_at.remove(id);
                self.record_usage(id, run, "session_end");
                self.apply(id, n, exit, now_ms);
            }
        }
    }

    /// Spawns the session for the intent's current stage; true when it is running. Holds the
    /// intent's lock until the session's pid is recorded: until then a removal of its worktrees
    /// could not see that a session starts.
    fn start(&mut self, id: &str, run: &Run, now_ms: i64, timeout_ms: i64) -> bool {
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
        match self.try_start(id, run, now_ms, timeout_ms) {
            Ok(()) => true,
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

    fn try_start(
        &mut self,
        id: &str,
        run: &Run,
        now_ms: i64,
        timeout_ms: i64,
    ) -> Result<(), String> {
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
        let dirs = if build {
            vec![dir.clone()]
        } else {
            clones.clone()
        };
        let runs = dir.join("runs");
        std::fs::create_dir_all(&runs)
            .map_err(|e| format!("cannot create {}: {e}", runs.display()))?;
        let settings = runs.join("settings.json");
        let text =
            serde_json::to_string_pretty(&spawn::settings_json(&self.home, &hub, stage, &clones))
                .expect("json");
        std::fs::write(&settings, text)
            .map_err(|e| format!("cannot write {}: {e}", settings.display()))?;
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
        let mut child = Command::new(&self.tools.claude)
            .args(argv)
            .current_dir(&cwd)
            .env_clear()
            .envs(se.vars)
            // The telemetry Stop hook gives this session's usage to the intent.
            .env("DTECH_AIDLC_INTENT", id)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.tools.claude.display()))?;
        // Each pump ends when the group closes its end of the pipe (exit or kill).
        if let Some(out) = child.stdout.take() {
            let secrets = secrets.clone();
            std::thread::spawn(move || live_log::pump(out, log, &secrets));
        }
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || live_log::pump(err, err_log, &secrets));
        }
        let pid = child.id();
        let id_rec = ident(pid);
        self.children.insert(id.to_owned(), child);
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
            let rec = serde_json::json!({"profile": se.profile.name, "model": recorded, "model_source": source, "at": util::iso(now_ms),
                "agent": agent, "stage_agent": stage_agent});
            r.ai.insert(stage.to_owned(), rec);
            Ok(r)
        });
        if !matches!(wrote, Ok(Ok(_))) {
            // Never leave a session running that the runner state does not know about.
            kill_group(pid, self.children.get_mut(id));
            self.children.remove(id);
            return Err(format!("cannot record the session: {wrote:?}"));
        }
        Ok(())
    }

    /// After a restart (spec D5): each `running` entry has no handle. A group whose leader still
    /// has the recorded identity (P2c fix 2) is stopped; every such entry is `blocked`.
    pub fn recover(&mut self) {
        for (id, run) in runner::all(&self.hub) {
            // `paused`: paused before the old process could stop its session, so stop it now.
            if !matches!(run.state.as_str(), "running" | "paused") {
                continue;
            }
            if let Some(pid) = run.pid.filter(|_| session_alive(&run)) {
                kill_group(pid, None);
            }
            if run.state == "paused" {
                continue;
            }
            let stage = run.stage.clone();
            self.block(
                &id,
                format!(
                    "{}{stage} was running; the session was stopped. Retry to run it again.",
                    runner::RESTARTED_PREFIX
                ),
            );
        }
    }
}

// ---- AI Test (P2c D5): one tiny request per model through the runner's own env. ----

/// One probe result.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub model: String,
    pub status: &'static str,
    pub ms: u64,
    pub detail: String,
}

impl Probe {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"model": self.model, "status": self.status, "ms": self.ms, "detail": self.detail})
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

/// Runs the probes for `profile` and stores them as its last AI Test (`ai::record_test`). An env
/// or keychain problem is the same `Err` the runner blocks with.
pub fn ai_test(
    hub: &Path,
    home: &Path,
    base: &[(String, String)],
    kc: &Keychain,
    tools: &Tools,
    profile: &str,
) -> Result<Vec<Probe>, String> {
    // A `session_env` error is the block text and carries no secret value.
    let se = spawn::session_env(hub, home, base, kc, Some(profile))?;
    let secrets = se.secrets();
    ai_test_inner(hub, tools, profile, se, &secrets).map_err(|e| util::mask_secrets(&e, &secrets))
}

fn ai_test_inner(
    hub: &Path,
    tools: &Tools,
    profile: &str,
    se: spawn::SessionEnv,
    secrets: &[String],
) -> Result<Vec<Probe>, String> {
    use std::io::Read;
    let env: Vec<(String, String)> = se
        .vars
        .into_iter()
        .filter(|(k, _)| k != "DTECH_AIDLC_ROOT")
        .collect();
    let mut targets: Vec<Option<String>> = Vec::new();
    let default = se
        .profile
        .default_model
        .as_deref()
        .map(|d| se.profile.mapped(d).unwrap_or(d).to_owned());
    for m in se
        .profile
        .models
        .iter()
        .map(|(_, m)| m.clone())
        .chain(default)
    {
        if !targets.contains(&Some(m.clone())) {
            targets.push(Some(m));
        }
    }
    if targets.is_empty() {
        targets.push(None);
    }
    let dir = hub.join(".dtech-aidlc").join("ai-test");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let settings = dir.join("settings.json");
    let deny = serde_json::json!({"permissions": {"deny": ["Bash", "Edit", "Write", "Read", "WebFetch", "WebSearch", "Agent"]}});
    std::fs::write(&settings, deny.to_string())
        .map_err(|e| format!("cannot write {}: {e}", settings.display()))?;
    let mut out = Vec::new();
    for t in targets {
        let start = Instant::now();
        let mut child = Command::new(&tools.claude)
            .args(spawn::probe_argv(t.as_deref(), &settings))
            .current_dir(&dir)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", tools.claude.display()))?;
        let reader = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut b = String::new();
                let _ = r.read_to_string(&mut b);
                b
            })
        };
        let so = reader(Box::new(child.stdout.take().expect("piped")));
        let se_ = reader(Box::new(child.stderr.take().expect("piped")));
        let code = match wait_probe(&mut child, Duration::from_secs(90), Child::try_wait) {
            Ok(c) => c,
            Err(e) => {
                // The group is dead, so the pipes are closed and both readers end.
                let _ = (so.join(), se_.join());
                return Err(e);
            }
        };
        let mask = |s: String| util::mask_secrets(&s, secrets);
        let (stdout, stderr) = (
            mask(so.join().unwrap_or_default()),
            mask(se_.join().unwrap_or_default()),
        );
        let (status, detail) = match code {
            Some(c) => classify(c, &stdout, &stderr),
            None => ("error", "timed out after 90 s".to_owned()),
        };
        out.push(Probe {
            model: t.unwrap_or_else(|| "default".into()),
            status,
            ms: start.elapsed().as_millis() as u64,
            detail,
        });
    }
    let results: Vec<serde_json::Value> = out.iter().map(Probe::to_json).collect();
    ai::record_test(
        hub,
        profile,
        &serde_json::json!({"at": util::now_iso(), "results": results}),
    )?;
    Ok(out)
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
        assert!(a.argv0.ends_with("sleep"), "{a:?}");
        assert_eq!(ident(c.id()), Some(a));
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!(ident(c.id()), None);
    }
}

//! The one terminal of a hub while it is open: who may use it, who looks at it and what ends it.
//! It follows the switch, which the command line changes from another process.

use super::http::ct_eq;
use super::terminal::lock_json;
use super::terminal_chat::{beside_the_prompt, what_for};
use super::terminal_link::{Bound, Link};
use super::terminal_prompts::{Prompts, PROMPT_LIMIT as ANSWER_LIMIT};
use axum::body::{Body, Bytes};
use dtech_aidlc_core::ask;
use dtech_aidlc_core::assistant::SessionStart;
use dtech_aidlc_core::assistant_history::{Live, Log};
use dtech_aidlc_core::terminal::{
    self, Action, Clock, EnterError, Event, Input, LockReason, Note, Prompting, Pty, Refusal,
    Session, Settings, State, SystemClock, Timer, Why, MAX_VIEWERS,
};
use dtech_aidlc_core::terminal_launcher::quoted;
use dtech_aidlc_core::terminal_link::{self, ModSays, Report, Start, SOCKET_ENV};
use dtech_aidlc_core::terminal_pty::{shell_env, Output, Shell, Size};
use dtech_aidlc_core::{ai, assistant, home, session_usage, spawn, util};
use hyper::body::Frame;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};

/// How often an open terminal and a stream look whether they may go on.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Of the looks of a stream, every so many send a comment that keeps the connection open.
const KEEP_ALIVE: u32 = 10;
/// After Ctrl+C the shell shows a new prompt: no output for so long, and the longest wait for that.
const QUIET: Duration = Duration::from_millis(150);
const QUIET_LIMIT: Duration = Duration::from_secs(1);
/// For the first prompt of a shell, whose start files can take a while.
const PROMPT_LIMIT: Duration = Duration::from_secs(5);
/// The session answers a prompt before this, also when the chat mod does not answer Stop.
const HOOK_LIMIT: Duration = Duration::from_secs(5);
/// From entering the command to the call of the launcher.
const LAUNCHER_LIMIT: Duration = Duration::from_secs(3);
/// From asking the launcher to end Claude Code to its end: a little longer than it waits itself.
const END_LIMIT: Duration = Duration::from_secs(8);
/// The output of one event.
const EVENT_BYTES: usize = 32 * 1024;

/// The reason in the row of a session that ended because its hub was stopped.
const HUB_STOPPED: &str = "hub_stopped";

/// Why a request is refused.
#[derive(Debug)]
pub(crate) enum Refused {
    NotAvailable,
    Off,
    NoTerminal,
    /// A program runs in the shell, so the hub enters nothing.
    Busy,
    /// The program in the terminal does not read.
    InputWaits,
    TooManyViewers,
    Settings,
    Audit,
    Stopping,
    NotStarted(io::Error),
}

/// The hub that the terminal works for, as its server knows it.
#[derive(Clone)]
pub(crate) struct Place {
    pub(crate) hub: PathBuf,
    pub(crate) claude: PathBuf,
    /// The variables of the server.
    pub(crate) env: Vec<(String, String)>,
}

/// A start of Claude Code that the hub allowed.
pub(super) struct Started {
    pub(super) start: Start,
    /// Its number.
    pub(super) run: u64,
}

/// What a hook of Claude Code prints.
#[derive(Default)]
pub(super) struct HookAnswer {
    pub(super) output: Option<Value>,
    /// The note that it holds. The session keeps it until the hook has it.
    pub(super) note: Option<Note>,
}

pub(crate) struct Service {
    /// For its own threads.
    me: Weak<Service>,
    pub(super) home: PathBuf,
    pub(super) clock: Arc<dyn Clock + Send + Sync>,
    /// Held while a terminal opens or closes, which can take seconds. Taken before `inner`.
    life: Mutex<Life>,
    /// Held for moments only.
    pub(super) inner: Mutex<Inner>,
    /// The transcript of the chat that was read last. Never taken together with `inner`.
    pub(super) history: Mutex<Option<Log>>,
    /// What must not be shown, and when it was read.
    pub(super) secrets: Mutex<Option<(Instant, Arc<Vec<String>>)>>,
    /// How long a hook of a permission prompt waits for an answer in the chat.
    pub(super) answer_limit: Duration,
    /// The path of this program, read at the start: after an update the system adds " (deleted)".
    program: io::Result<PathBuf>,
    /// Held while the command that starts Claude Code is entered.
    entering: Mutex<()>,
    viewers: Arc<Semaphore>,
    /// Tells the streams about new output and a new state.
    news: Arc<watch::Sender<()>>,
}

#[derive(Default)]
struct Life {
    /// The hub stops: no terminal opens any more.
    stopping: bool,
}

pub(super) struct Inner {
    pub(super) session: Session,
    open: Option<Open>,
    /// Dropped with its terminal.
    link: Option<Link>,
    /// The Claude Code that the launcher runs.
    pub(super) run: Option<Run>,
    runs: u64,
    /// Prompts whose hook waits for its answer, the oldest first.
    prompts: VecDeque<std::sync::mpsc::Sender<(Option<Note>, Option<i64>)>>,
    /// The session that ran last, for a page that reopens it.
    pub(super) last_session: Option<String>,
    /// When that session ended.
    pub(super) ended_ms: Option<i64>,
    /// It ended with the hub before, and no terminal was opened since.
    pub(super) hub_restarted: bool,
    /// The reply that is written now, or was written last.
    pub(super) live: Live,
    /// The tool that runs now and what it works on.
    pub(super) doing: Option<(String, String)>,
    /// The prompts of Claude Code that a person has to answer.
    pub(super) asked: Prompts,
    /// When Stop could not end a command.
    pub(super) stop_problem_ms: Option<i64>,
    /// Where the output of the next terminal starts. Positions never repeat while the hub runs, so
    /// a page cannot go on in another terminal by mistake.
    next_start: u64,
}

pub(super) struct Run {
    number: u64,
    pub(super) place: Arc<Place>,
    /// When this ends, the launcher ends Claude Code.
    launcher: UnixStream,
    /// The AI profile that the session started with.
    pub(super) profile: Option<ai::Profile>,
    /// Claude Code's configuration folder.
    pub(super) config: PathBuf,
    /// The chat mod listens here, as soon as it is connected.
    chat_mod: Option<UnixStream>,
    /// Changes with `/clear` and `/resume`.
    pub(super) session: String,
    /// What it was started with.
    mode: terminal::Mode,
    /// What the newest hook said about it: a person can change it in the terminal.
    pub(super) prompting: Prompting,
    /// The chat has a row, so it can be opened again.
    is_kept: bool,
    /// The last session before this one and its end, if this one is for a new chat.
    before: Option<(Option<String>, Option<i64>)>,
    /// Claude Code said that it stops, and nothing came after that. A hook of the person can make
    /// it go on, so the end of the turn in the chat mod counts while that is connected.
    may_have_stopped: bool,
}

#[derive(Clone)]
struct Open {
    place: Arc<Place>,
    shell: Arc<Shell>,
    start: u64,
    last_use_ms: Arc<AtomicI64>,
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub(crate) fn new(home: &Path) -> Arc<Service> {
        Service::with(home, Arc::new(SystemClock), State::at_start(false))
    }

    /// As on a system without Terminal view.
    #[cfg(test)]
    pub(crate) fn not_available(home: &Path) -> Arc<Service> {
        Service::with(home, Arc::new(SystemClock), State::NotAvailable)
    }

    fn with(home: &Path, clock: Arc<dyn Clock + Send + Sync>, state: State) -> Arc<Service> {
        Service::with_limit(home, clock, state, ANSWER_LIMIT)
    }

    /// Whose prompts wait only for `limit` for an answer in the chat.
    #[cfg(test)]
    pub(super) fn with_answer_limit(home: &Path, limit: Duration) -> Arc<Service> {
        Service::with_limit(home, Arc::new(SystemClock), State::at_start(false), limit)
    }

    fn with_limit(
        home: &Path,
        clock: Arc<dyn Clock + Send + Sync>,
        state: State,
        answer_limit: Duration,
    ) -> Arc<Service> {
        Arc::new_cyclic(|me| Service {
            me: Weak::clone(me),
            home: home.to_owned(),
            clock,
            life: Mutex::default(),
            inner: Mutex::new(Inner {
                session: Session::new(state),
                open: None,
                link: None,
                run: None,
                runs: 0,
                prompts: VecDeque::new(),
                last_session: None,
                ended_ms: None,
                hub_restarted: false,
                live: Live::default(),
                doing: None,
                asked: Prompts::default(),
                stop_problem_ms: None,
                next_start: 0,
            }),
            history: Mutex::default(),
            secrets: Mutex::default(),
            answer_limit,
            program: std::env::current_exe(),
            entering: Mutex::default(),
            viewers: Arc::new(Semaphore::new(MAX_VIEWERS)),
            news: Arc::new(watch::channel(()).0),
        })
    }

    pub(crate) fn available(&self) -> bool {
        lock(&self.inner).session.state() != State::NotAvailable
    }

    /// Reads the switch and takes it over. A terminal that is open closes soon after "off", but
    /// from here on nothing more is let in.
    pub(super) fn read_switch(&self) -> Result<Settings, Refused> {
        let settings = terminal::settings(&self.home).map_err(|_| Refused::Settings)?;
        let event = if settings.on {
            Event::TurnedOn
        } else {
            Event::TurnedOff
        };
        self.happened(event);
        Ok(settings)
    }

    fn happened(&self, event: Event) {
        self.handle(&mut lock(&self.inner), Input::Terminal(event));
    }

    /// For a hub that starts: the session that ended last, perhaps with the hub before.
    pub(crate) fn remember(&self, hub: &Path) -> Result<(), ask::Refused> {
        let Some((chat, ended_ms)) = assistant::last_session(hub)? else {
            return Ok(());
        };
        let row = assistant::session(hub, &chat)?;
        let mut inner = lock(&self.inner);
        inner.hub_restarted = row
            .and_then(|r| r.ended)
            .is_some_and(|(_, reason)| ended_with_the_hub(&reason));
        (inner.last_session, inner.ended_ms) = (Some(chat), Some(ended_ms));
        Ok(())
    }

    /// Gives `input` to the session and does what it asks for, one input at a time because the
    /// caller holds `inner`. Returns why the session refused it.
    pub(super) fn handle(&self, inner: &mut Inner, input: Input) -> Option<Refusal> {
        let mut refused = None;
        let before = (inner.session.state(), inner.session.lock());
        let actions = inner.session.handle(input);
        for action in actions {
            match action {
                Action::SetTimer { timer, after_ms } => self.set_timer(timer, after_ms),
                Action::SendToMod { id, text } => {
                    inner.send_to_mod(&terminal_link::message(id, &text))
                }
                Action::SendStop { id } => inner.send_to_mod(&terminal_link::stop(id)),
                Action::AnswerPromptHook { note, message } => {
                    if let Some(prompt) = inner.prompts.pop_front() {
                        // The hook may be gone; then the note stays due.
                        let _ = prompt.send((note, message));
                    }
                }
                Action::SaveNote(is_due) => {
                    let now_ms = is_due.then(|| self.clock.now_ms());
                    inner.save(|hub, chat| assistant::save_stop(hub, chat, now_ms));
                }
                Action::Save { id, delivery } => {
                    inner.save(|hub, _| assistant::save_delivery(hub, id, delivery));
                    self.news.send_replace(());
                }
                Action::CommandMayRun => inner.stop_problem_ms = Some(self.clock.now_ms()),
                Action::Refuse(why) => refused = Some(why),
            }
        }
        if (inner.session.state(), inner.session.lock()) != before {
            self.news.send_replace(());
        }
        refused
    }

    fn set_timer(&self, timer: Timer, after_ms: i64) {
        let service = Weak::clone(&self.me);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(after_ms.unsigned_abs()));
            if let Some(service) = service.upgrade() {
                service.handle(&mut lock(&service.inner), Input::TimeIsUp(timer));
            }
        });
    }

    pub(crate) fn require_on(&self) -> Result<(), Refused> {
        if !self.available() {
            Err(Refused::NotAvailable)
        } else if self.read_switch()?.on {
            Ok(())
        } else {
            Err(Refused::Off)
        }
    }

    /// Takes the switch over and closes the terminal if it does not allow it any more.
    pub(crate) fn follow_switch(&self) {
        // When the switch cannot be read, the terminal stays; its streams end.
        let _ = self.read_switch();
        if lock(&self.inner).is_left_open() {
            self.close_if("turned_off", Inner::is_left_open);
        }
    }

    /// Opens the terminal, or keeps the one that is open.
    pub(crate) fn open(&self, place: Place, size: Size) -> Result<(), Refused> {
        let life = lock(&self.life);
        if life.stopping {
            return Err(Refused::Stopping);
        }
        self.require_on()?;
        if lock(&self.inner).is_left_open() {
            self.close_now("turned_off");
        }
        if lock(&self.inner).open.is_some() {
            return Ok(());
        }
        terminal::record(&self.home, "open", &[]).map_err(|_| Refused::Audit)?;
        let last_use_ms = Arc::new(AtomicI64::new(self.clock.now_ms()));
        let (clock, used, news) = (
            Arc::clone(&self.clock),
            Arc::clone(&last_use_ms),
            Arc::clone(&self.news),
        );
        let started = Bound::create().and_then(|bound| {
            let mut env = shell_env(&place.env);
            env.push((SOCKET_ENV.into(), bound.socket().display().to_string()));
            let shell = Shell::open(&env, &place.hub, size, move || {
                used.store(clock.now_ms(), Ordering::Relaxed);
                news.send_replace(());
            })?;
            Ok((Arc::new(shell), bound))
        });
        let (shell, bound) = match started {
            Ok(started) => started,
            Err(e) => {
                self.record_close("not_started");
                return Err(Refused::NotStarted(e));
            }
        };
        {
            let mut inner = lock(&self.inner);
            inner.link = Some(bound.listen(Weak::clone(&self.me), Arc::downgrade(&shell)));
            inner.open = Some(Open {
                place: Arc::new(place),
                shell: Arc::clone(&shell),
                start: inner.next_start,
                last_use_ms,
            });
            inner.hub_restarted = false;
            self.handle(&mut inner, Input::Terminal(Event::TerminalOpened));
        }
        let (service, shell) = (Weak::clone(&self.me), Arc::downgrade(&shell));
        std::thread::spawn(move || watch_over(&service, &shell));
        Ok(())
    }

    /// Ends the terminal with its programs; nothing when none is open. Waits for the end.
    pub(crate) fn close(&self, reason: &str) {
        self.close_if(reason, |_| true);
    }

    /// Another terminal may be open by the time that `life` is free, so `applies` is asked then.
    fn close_if(&self, reason: &str, applies: impl FnOnce(&Inner) -> bool) {
        let _life = lock(&self.life);
        let applies = applies(&lock(&self.inner));
        if applies {
            self.close_now(reason);
        }
    }

    /// For a hub that stops: closes the terminal and opens no other one.
    pub(crate) fn shutdown(&self) {
        let mut life = lock(&self.life);
        life.stopping = true;
        self.close_now(HUB_STOPPED);
    }

    /// The caller holds `life`.
    fn close_now(&self, reason: &str) {
        let (open, link) = {
            let mut inner = lock(&self.inner);
            let Some(open) = inner.open.take() else {
                return;
            };
            self.handle(&mut inner, Input::Terminal(Event::TerminalClosed));
            self.run_ended(&mut inner, reason);
            (open, inner.link.take())
        };
        self.news.send_replace(());
        open.shell.close();
        drop(link);
        lock(&self.inner).next_start = open.start + open.shell.position() + 1;
        self.record_close(reason);
    }

    fn record_close(&self, reason: &str) {
        self.record("close", &[("reason", reason)]);
    }

    /// Enters the command that starts Claude Code in the shell: with a new chat, or with `chat`. A
    /// person can type the same. `end_running` ends the session that runs first. Returns when the
    /// launcher has called, or soon after.
    pub(crate) fn start_claude(
        &self,
        chat: Option<&str>,
        end_running: bool,
    ) -> Result<(), Refused> {
        let _one_at_a_time = lock(&self.entering);
        let open = self.current()?;
        let in_shell = || lock(&self.inner).session.state() == State::Shell;
        if end_running {
            self.end_claude();
        }
        if !in_shell() {
            return Err(Refused::Busy);
        }
        let program = self.program.as_ref();
        let program =
            program.map_err(|e| Refused::NotStarted(io::Error::new(e.kind(), e.to_string())))?;
        let mut command = format!("{} claude", quoted(&program.display().to_string()));
        if let Some(chat) = chat {
            command += &format!(" --resume {}", quoted(chat));
        }
        open.last_use_ms
            .store(self.clock.now_ms(), Ordering::Relaxed);
        wait_for_prompt(&open.shell);
        let entered = terminal::enter(&*open.shell, &command, || wait_until_quiet(&open.shell));
        entered.map_err(|e| match e {
            EnterError::Busy => Refused::Busy,
            EnterError::Io(e) if e.kind() == io::ErrorKind::WouldBlock => Refused::InputWaits,
            EnterError::Io(_) => Refused::NoTerminal,
        })?;
        let start = Instant::now();
        while in_shell() && start.elapsed() < LAUNCHER_LIMIT {
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    /// Ends the Claude Code that the launcher runs, and waits for it.
    fn end_claude(&self) {
        let runs = || {
            let inner = lock(&self.inner);
            inner
                .run
                .as_ref()
                .map(|r| r.launcher.shutdown(Shutdown::Write))
        };
        let start = Instant::now();
        while runs().is_some() && start.elapsed() < END_LIMIT {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A launcher in `shell` wants to start Claude Code. The error is for the person who started it.
    pub(super) fn launcher_called(
        &self,
        shell: &Shell,
        pid: u32,
        resume: Option<&str>,
        launcher: UnixStream,
    ) -> Result<Started, &'static str> {
        const NOT_HERE: &str = "this command works only in the terminal that the hub has open";
        let settings = self
            .read_switch()
            .map_err(|_| "the hub cannot read its settings")?;
        let mut inner = lock(&self.inner);
        let open = inner.open.clone().filter(|o| o.is(shell) && shell.has(pid));
        let place = open.ok_or(NOT_HERE)?.place;
        if inner.is_left_open() {
            return Err("Terminal view is off");
        }
        if inner.run.is_some() {
            return Err("Claude Code already runs in this terminal");
        }
        let session = match resume {
            Some(chat) => {
                assistant::require_chat(&place.hub, chat)
                    .map_err(|_| "this chat does not exist any more")?;
                match assistant::has_session(&place.hub, chat) {
                    Ok(true) => chat.to_owned(),
                    Ok(false) => return Err("this chat is from before Terminal view"),
                    Err(_) => return Err("the hub cannot read its database"),
                }
            }
            None => util::uuid_v4().map_err(|_| "the system gives no random numbers")?,
        };
        let var = |name: &str| place.env.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let own_config = var("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty());
        let config =
            session_usage::claude_config(own_config.map(Into::into), var("HOME").map(Into::into))
                .map_err(|_| "the hub has no HOME, so it cannot find the files of Claude Code")?;
        inner.runs += 1;
        let run = inner.runs;
        let start = Start {
            claude: spawn::resolved(&place.claude, &place.env),
            telemetry: var("DTECH_AIDLC_TELEMETRY").is_none_or(|v| v != "off"),
            hub: place.hub.clone(),
            home: self.home.clone(),
            session: session.clone(),
            run,
            mode: settings.mode(),
            config,
            config_is_set: own_config.is_some(),
        };
        let before = (
            inner.last_session.replace(session.clone()),
            inner.ended_ms.take(),
        );
        inner.reply_is_new();
        inner.run = Some(Run {
            number: run,
            launcher,
            profile: ai::load(&place.hub).ok().map(|a| a.active),
            config: start.config.clone(),
            place,
            chat_mod: None,
            session,
            mode: start.mode,
            prompting: start.mode.into(),
            is_kept: resume.is_some(),
            before: resume.is_none().then_some(before),
            may_have_stopped: false,
        });
        // The launcher has the terminal, so a `claude` that was typed by hand has ended.
        if inner.session.state() == State::ByHand {
            self.handle(&mut inner, Input::Terminal(Event::ClaudeEnded));
        }
        self.handle(&mut inner, Input::Terminal(Event::LauncherStarted));
        Ok(Started { start, run })
    }

    pub(super) fn launcher_reported(&self, run: u64, report: Report) {
        let mut inner = lock(&self.inner);
        let Some(current) = inner.run.as_ref().filter(|r| r.number == run) else {
            return;
        };
        match report {
            Report::Started => self.record("claude_started", &current.audit_details()),
            Report::TooOld => {
                self.handle(&mut inner, Input::ClaudeTooOld);
            }
        }
    }

    /// The connection of the launcher is closed, so Claude Code has ended.
    pub(super) fn launcher_gone(&self, run: u64) {
        let mut inner = lock(&self.inner);
        if inner.is_run(run) {
            self.handle(&mut inner, Input::Terminal(Event::ClaudeEnded));
            self.run_ended(&mut inner, LockReason::Ended.as_str());
        }
    }

    fn run_ended(&self, inner: &mut Inner, reason: &str) {
        if let Some(run) = inner.run.take() {
            let now_ms = self.clock.now_ms();
            run.session_ended(&run.session, reason, now_ms);
            inner.ended_ms = Some(now_ms);
            if let (Some(before), false) = (&run.before, run.is_kept) {
                // Nothing was kept of it, so it cannot be reopened.
                (inner.last_session, inner.ended_ms) = before.clone();
            }
            inner.stop_problem_ms = None;
            inner.asked = Prompts::default();
            self.record("claude_ended", &run.audit_details());
            self.news.send_replace(());
        }
    }

    /// A hook of Claude Code in `shell`. A prompt can wait for the answer to Stop.
    pub(super) fn hook_called(&self, shell: &Shell, input: &Value) -> HookAnswer {
        let text = |name: &str| input[name].as_str().unwrap_or_default();
        let session = text("session_id");
        let mut inner = lock(&self.inner);
        if !inner.is_open_in(shell) {
            return HookAnswer::default();
        }
        // A subagent has the same session, but what it says is not for the chat.
        let of_main = input["agent_id"].is_null();
        let event = text("hook_event_name");
        if of_main {
            self.take_prompting(&mut inner, input);
            if let Some(run) = &mut inner.run {
                run.may_have_stopped = false;
            }
        }
        match event {
            // Claude made its conversation shorter; the session and the reply go on.
            "SessionStart" if text("source") == "compact" => {}
            "SessionStart" if util::valid_id(session) => {
                self.session_started(&mut inner, session);
            }
            "SessionEnd" if matches!(text("reason"), "clear" | "resume") => {
                if let Some(run) = &inner.run {
                    run.session_ended(session, "cleared", self.clock.now_ms());
                }
            }
            "UserPromptSubmit" => {
                inner.reply_is_new();
                inner.live = Live::new(text("prompt_id"), self.clock.now_ms());
                let Some(place) = inner.run.as_ref().map(|r| Arc::clone(&r.place)) else {
                    return HookAnswer::default();
                };
                let text = text("prompt").to_owned();
                let (answer, answered) = std::sync::mpsc::channel();
                inner.prompts.push_back(answer);
                self.handle(&mut inner, Input::PromptHook { text: text.clone() });
                drop(inner);
                self.name_chat(&place, session, &text);
                let (note, message) = answered.recv_timeout(HOOK_LIMIT).unwrap_or_default();
                return HookAnswer {
                    output: beside_the_prompt(&place.hub, note, message),
                    note,
                };
            }
            "MessageDisplay" if of_main => inner.live.hear(text("message_id"), text("delta")),
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => {
                if of_main {
                    inner.doing = (event == "PreToolUse")
                        .then(|| (text("tool_name").to_owned(), what_for(&input["tool_input"])));
                }
                inner.asked.tool_called(event, input, self.clock.now_ms());
                self.prompts_changed(&mut inner);
            }
            "Stop" | "StopFailure" if of_main => match &mut inner.run {
                Some(run) if run.chat_mod.is_some() => run.may_have_stopped = true,
                _ => self.turn_ended(&mut inner),
            },
            _ => {}
        }
        HookAnswer::default()
    }

    /// Both views show what Claude Code does now, as far as its newest hook says it.
    pub(super) fn take_prompting(&self, inner: &mut Inner, input: &Value) {
        let (Some(run), Some(name)) = (&mut inner.run, input["permission_mode"].as_str()) else {
            return;
        };
        let now = Prompting::of_hook(name);
        if run.prompting != now {
            run.prompting = now;
            self.news.send_replace(());
        }
    }

    fn turn_ended(&self, inner: &mut Inner) {
        if let Some(run) = &mut inner.run {
            run.may_have_stopped = false;
        }
        self.handle(inner, Input::TurnEnded);
        inner.asked.turn_ended(self.clock.now_ms());
        self.prompts_changed(inner);
    }

    /// The hook has the answer with `note`.
    pub(super) fn note_told(&self, note: Note) {
        self.handle(&mut lock(&self.inner), Input::NoteTold(note));
    }

    /// Both views follow the session that Claude Code names, also after `/clear`.
    fn session_started(&self, inner: &mut Inner, session: &str) {
        if inner.run.as_ref().is_some_and(|r| r.session != session) {
            inner.stop_problem_ms = None;
            inner.asked = Prompts::default();
            inner.reply_is_new();
        }
        let Some(run) = &mut inner.run else {
            return;
        };
        if run.session != session {
            run.session_ended(&run.session, "cleared", self.clock.now_ms());
            run.session = session.to_owned();
            inner.last_session = Some(session.to_owned());
            self.news.send_replace(());
        }
        let (hub, now_ms) = (&run.place.hub, self.clock.now_ms());
        match assistant::session_started(hub, session, &run.config, run.mode, now_ms) {
            Ok(start) => {
                run.is_kept = true;
                let old_chat = start == SessionStart::OldChat;
                let note = start == SessionStart::Followed { note: true };
                self.handle(inner, Input::SessionStartHook { old_chat, note });
            }
            // The chat stays locked, because its messages could not be kept either.
            Err(e) => eprintln!("assistant: {}", e.message),
        }
    }

    /// The helper of the chat mod in `shell` listens on `sender`; the run that it belongs to.
    pub(super) fn mod_connected(&self, shell: &Shell, sender: UnixStream) -> Option<u64> {
        let mut inner = lock(&self.inner);
        if !inner.is_open_in(shell) {
            return None;
        }
        // It reads all the time, so a write that waits means that it hangs.
        sender.set_write_timeout(Some(LOOK_EVERY)).ok()?;
        let run = inner.run.as_mut().filter(|r| r.chat_mod.is_none())?;
        run.chat_mod = Some(sender);
        let number = run.number;
        self.handle(&mut inner, Input::ModConnected);
        Some(number)
    }

    /// The chat of the Claude Code `run` in `shell`, as long as it runs.
    pub(super) fn chat_of(&self, shell: &Shell, run: u64) -> Option<String> {
        let inner = lock(&self.inner);
        let current = inner.run.as_ref().filter(|r| r.number == run)?;
        inner.is_open_in(shell).then(|| current.session.clone())
    }

    pub(super) fn mod_said(&self, run: u64, said: ModSays) {
        let input = match said {
            ModSays::Turn(true) => Input::TurnStarted,
            ModSays::Turn(false) => {
                let mut inner = lock(&self.inner);
                if inner.is_run(run) {
                    self.turn_ended(&mut inner);
                }
                return;
            }
            ModSays::Waits(id) => Input::ModWaits { id },
            ModSays::Entered(id, text) => Input::ModEntered { id, text },
            ModSays::Dropped(id, reason) => {
                let why = Why::of_drop(&reason);
                Input::ModGaveBack { id, why }
            }
            ModSays::Back(id) => {
                let why = Why::Stopped;
                Input::ModGaveBack { id, why }
            }
            ModSays::Stopped { id, stopped, held } => Input::ModStopped { id, stopped, held },
            ModSays::CommandsEnded(all) => Input::CommandsEnded { all },
            // `terminal_link` ends the connection, which counts.
            ModSays::Lost => return,
        };
        let mut inner = lock(&self.inner);
        if inner.is_run(run) {
            self.handle(&mut inner, input);
        }
    }

    pub(super) fn mod_gone(&self, run: u64) {
        let mut inner = lock(&self.inner);
        if let Some(run) = inner.run.as_mut().filter(|r| r.number == run) {
            run.chat_mod = None;
            let has_stopped = run.may_have_stopped;
            self.handle(&mut inner, Input::ModLost);
            if has_stopped {
                self.turn_ended(&mut inner);
            }
        }
    }

    fn record(&self, event: &str, details: &[(&str, &str)]) {
        if terminal::record(&self.home, event, details).is_err() {
            eprintln!("audit: append failed for terminal {event}");
        }
    }

    fn current(&self) -> Result<Open, Refused> {
        self.require_on()?;
        let inner = lock(&self.inner);
        if inner.is_left_open() {
            return Err(Refused::NoTerminal);
        }
        inner.open.clone().ok_or(Refused::NoTerminal)
    }

    #[cfg(test)]
    pub(super) fn current_shell(&self) -> Arc<Shell> {
        self.current().unwrap().shell
    }

    pub(crate) fn input(&self, text: &str) -> Result<(), Refused> {
        let open = self.current()?;
        open.last_use_ms
            .store(self.clock.now_ms(), Ordering::Relaxed);
        open.shell
            .write(text.as_bytes())
            .map_err(|e| match e.kind() {
                io::ErrorKind::WouldBlock => Refused::InputWaits,
                _ => Refused::NoTerminal,
            })
    }

    pub(crate) fn resize(&self, size: Size) -> Result<(), Refused> {
        let open = self.current()?;
        open.shell.resize(size).map_err(|_| Refused::NoTerminal)
    }

    /// `{on, available, state, lock, session, mode, skip_permissions, position, viewers}`.
    pub(crate) fn view(&self) -> Result<Value, Refused> {
        let settings = self.read_switch()?;
        let mut view = self.state(settings);
        let inner = lock(&self.inner);
        view["position"] = json!(inner
            .open
            .as_ref()
            .map_or(inner.next_start, |o| o.start + o.shell.position()));
        Ok(view)
    }

    /// The view without the position, which changes with every output.
    fn state(&self, settings: Settings) -> Value {
        let inner = lock(&self.inner);
        let state = inner.session.state();
        let locked = inner.lock_of_terminal();
        json!({
            "on": !matches!(state, State::Off | State::NotAvailable),
            "available": state != State::NotAvailable,
            "state": state.as_str(),
            "lock": locked.map(|(why, at_ms)| lock_json(why, at_ms)),
            "session": inner.last_session,
            "mode": inner.run.as_ref().map(|r| r.prompting.as_str()),
            "skip_permissions": settings.skip_permissions,
            "viewers": MAX_VIEWERS - self.viewers.available_permits(),
        })
    }

    /// Once a second while `shell` is open. Whether it still is.
    fn look(&self, shell: &Shell) -> bool {
        self.follow_switch();
        let last_use_ms = match &lock(&self.inner).open {
            Some(open) if open.is(shell) => open.last_use_ms.load(Ordering::Relaxed),
            _ => return false,
        };
        let reason = if shell.has_ended() {
            "shell_ended"
        } else if terminal::is_idle(&*self.clock, last_use_ms) {
            "idle"
        } else {
            self.look_for_claude(shell);
            return true;
        };
        self.close_if(reason, |inner| inner.is_open_in(shell));
        false
    }

    /// Whether a person started Claude Code without the launcher, or ended it.
    fn look_for_claude(&self, shell: &Shell) {
        let found = shell
            .foreground_command()
            .is_some_and(|c| terminal::is_claude(&c));
        let mut inner = lock(&self.inner);
        if !inner.is_open_in(shell) || inner.run.is_some() {
            return;
        }
        match (inner.session.state(), found) {
            (State::Shell, true) => {
                self.handle(&mut inner, Input::Terminal(Event::FoundByHand));
            }
            (State::ByHand, false) => {
                self.handle(&mut inner, Input::Terminal(Event::ClaudeEnded));
            }
            _ => {}
        }
    }

    /// The output from `from` on as server-sent events, until the terminal closes, Terminal view
    /// is turned off or `token` is not the token of the hub any more.
    pub(crate) async fn stream(
        self: &Arc<Self>,
        from: u64,
        token: String,
    ) -> Result<Body, Refused> {
        let service = Arc::clone(self);
        let (open, settings) = blocking(move || {
            let open = service.current()?;
            Ok((open, service.read_switch()?))
        })
        .await
        .unwrap_or(Err(Refused::Settings))?;
        let place = Arc::clone(&self.viewers)
            .try_acquire_owned()
            .map_err(|_| Refused::TooManyViewers)?;
        let (events, body) = mpsc::channel(1);
        let viewer = Viewer {
            service: Arc::clone(self),
            open,
            position: from,
            token,
            settings,
            shown: Value::Null,
            _place: place,
        };
        tokio::spawn(viewer.run(events));
        Ok(Body::new(Events(body)))
    }

    /// The settings, as long as `token` is the token of the hub and Terminal view is on.
    fn still_allowed(&self, token: &str) -> Option<Settings> {
        let now = home::token(&self.home).ok()?;
        let settings = self.read_switch().ok()?;
        (ct_eq(now.as_bytes(), token.as_bytes()) && settings.on).then_some(settings)
    }
}

impl Run {
    fn session_ended(&self, session: &str, reason: &str, now_ms: i64) {
        let hub = &self.place.hub;
        if let Err(e) = assistant::session_ended(hub, session, reason, now_ms) {
            eprintln!("assistant: {}", e.message);
        }
    }

    fn audit_details(&self) -> [(&'static str, &str); 2] {
        [("session", &self.session), ("mode", self.mode.as_str())]
    }
}

/// Until the shell has written its next prompt, at most [`QUIET_LIMIT`].
fn wait_until_quiet(shell: &Shell) {
    let start = Instant::now();
    let (mut position, mut since) = (shell.position(), start);
    while since.elapsed() < QUIET && start.elapsed() < QUIET_LIMIT {
        std::thread::sleep(Duration::from_millis(10));
        if shell.position() != position {
            (position, since) = (shell.position(), Instant::now());
        }
    }
}

/// Ctrl+C while the shell reads its start files would break them off, and they can work for a while
/// without output. Only a shell without a line editor counts as ready when it has shown something and
/// nothing follows.
fn wait_for_prompt(shell: &Shell) {
    let start = Instant::now();
    let (mut position, mut since) = (shell.position(), start);
    while start.elapsed() < PROMPT_LIMIT && !shell.edits_a_line() {
        if !shell.has_line_editor() && position > 0 && since.elapsed() >= QUIET_LIMIT {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        if shell.position() != position {
            (position, since) = (shell.position(), Instant::now());
        }
    }
}

impl Open {
    fn is(&self, shell: &Shell) -> bool {
        std::ptr::eq(Arc::as_ptr(&self.shell), shell)
    }
}

impl Inner {
    /// Another reply comes, or none any more.
    fn reply_is_new(&mut self) {
        (self.live, self.doing) = (Live::default(), None);
    }

    /// Why nobody can write, and since when.
    pub(super) fn lock_of_terminal(&self) -> Option<(LockReason, Option<i64>)> {
        let reason = match self.session.lock()? {
            LockReason::NoTerminal if self.hub_restarted => LockReason::HubRestarted,
            other => other,
        };
        let has_time = matches!(reason, LockReason::Ended | LockReason::HubRestarted);
        Some((reason, self.ended_ms.filter(|_| has_time)))
    }

    fn is_run(&self, number: u64) -> bool {
        self.run.as_ref().is_some_and(|r| r.number == number)
    }

    /// Writes to the chat of the session that runs.
    fn save(&self, write: impl FnOnce(&Path, &str) -> Result<(), dtech_aidlc_core::ask::Refused>) {
        if let Some(run) = &self.run {
            if let Err(e) = write(&run.place.hub, &run.session) {
                eprintln!("assistant: {}", e.message);
            }
        }
    }

    /// When the mod does not get it, its connection ends and the timers of the session count.
    fn send_to_mod(&mut self, line: &Value) {
        if let Some(chat_mod) = self.run.as_mut().and_then(|r| r.chat_mod.as_mut()) {
            let _ = terminal_link::send_line(chat_mod, line);
        }
    }

    pub(super) fn is_open_in(&self, shell: &Shell) -> bool {
        self.open.as_ref().is_some_and(|o| o.is(shell))
    }

    /// Whether the terminal is open although the rules say that it is closed: it was turned off.
    pub(super) fn is_left_open(&self) -> bool {
        self.open.is_some() && matches!(self.session.state(), State::Off | State::Closed)
    }
}

/// Whether the reason in the row of a session says that it ended together with its hub.
pub(super) fn ended_with_the_hub(reason: &str) -> bool {
    reason == HUB_STOPPED || reason == LockReason::HubRestarted.as_str()
}

/// Runs on a thread of its own while the terminal is open. It keeps neither of them alive.
fn watch_over(service: &Weak<Service>, shell: &Weak<Shell>) {
    loop {
        std::thread::sleep(LOOK_EVERY);
        let (Some(service), Some(shell)) = (service.upgrade(), shell.upgrade()) else {
            return;
        };
        if !service.look(&shell) {
            return;
        }
    }
}

/// `None` when it panicked or the hub stops.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

// The stream

/// One page that looks at the terminal.
struct Viewer {
    service: Arc<Service>,
    open: Open,
    position: u64,
    token: String,
    settings: Settings,
    /// The state that the page knows.
    shown: Value,
    _place: OwnedSemaphorePermit,
}

impl Viewer {
    /// Ends when the page is gone, also one that does not read: `server` cuts its connection.
    async fn run(mut self, events: mpsc::Sender<Bytes>) {
        let mut news = self.service.news.subscribe();
        let mut looks = tokio::time::interval(LOOK_EVERY);
        let mut looked = 0;
        let mut waiting = VecDeque::new();
        loop {
            news.borrow_and_update();
            if waiting.is_empty() {
                let is_last = self.collect(&mut waiting);
                if is_last {
                    for event in waiting {
                        if events.send(event).await.is_err() {
                            return;
                        }
                    }
                    return;
                }
            }
            tokio::select! {
                // The look comes first, so that much output cannot put it off.
                biased;
                _ = looks.tick() => {
                    let (service, token) = (Arc::clone(&self.service), self.token.clone());
                    match blocking(move || service.still_allowed(&token)).await.flatten() {
                        Some(settings) => self.settings = settings,
                        None => return,
                    }
                    looked += 1;
                    if looked % KEEP_ALIVE == 0 {
                        waiting.push_back(Bytes::from_static(b":\n\n"));
                    }
                }
                () = events.closed() => return,
                place = events.reserve(), if !waiting.is_empty() => match (place, waiting.pop_front()) {
                    (Ok(place), Some(event)) => place.send(event),
                    _ => return,
                },
                heard = news.changed(), if waiting.is_empty() => if heard.is_err() {
                    return;
                },
            }
        }
    }

    /// Puts what the page does not know yet into `events`. Whether nothing can follow.
    fn collect(&mut self, events: &mut VecDeque<Bytes>) -> bool {
        let is_open = {
            let inner = lock(&self.service.inner);
            let same = inner.open.as_ref().is_some_and(|o| o.is(&self.open.shell));
            same && !inner.is_left_open()
        };
        let state = self.service.state(self.settings);
        if state != self.shown {
            events.push_back(event("state", None, &state.to_string()));
            self.shown = state;
        }
        if !is_open {
            return true;
        }
        let start = self.open.start;
        let read = |from: u64| match from.checked_sub(start) {
            Some(from) => self.open.shell.output(from, EVENT_BYTES),
            None => Output::Gone { start: 0 },
        };
        let mut output = read(self.position);
        if let Output::Gone { start: kept } = output {
            self.position = start + kept;
            let data = json!({"position": self.position}).to_string();
            events.push_back(event("reset", Some(self.position), &data));
            output = read(self.position);
        }
        match output {
            Output::Bytes { bytes, position } if !bytes.is_empty() => {
                self.position = start + position;
                let data = util::base64(&bytes);
                events.push_back(event("output", Some(self.position), &data));
            }
            _ => {}
        }
        false
    }
}

/// `data` has no line break.
fn event(name: &str, id: Option<u64>, data: &str) -> Bytes {
    let id = id.map_or_else(String::new, |id| format!("id: {id}\n"));
    format!("event: {name}\n{id}data: {data}\n\n").into()
}

/// The body of the answer: what the viewer sends, until it ends.
struct Events(mpsc::Receiver<Bytes>);

impl hyper::body::Body for Events {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0
            .poll_recv(cx)
            .map(|next| next.map(|b| Ok(Frame::data(b))))
    }
}

/// As if the launcher had started Claude Code with the session `chat`.
#[cfg(test)]
pub(super) fn played_run(place: Place, chat: &str, launcher: UnixStream, mod_: UnixStream) -> Run {
    Run {
        number: 1,
        launcher,
        profile: ai::load(&place.hub).ok().map(|a| a.active),
        config: place.hub.join("config"),
        place: Arc::new(place),
        chat_mod: Some(mod_),
        session: chat.to_owned(),
        mode: terminal::Mode::Manual,
        prompting: Prompting::Manual,
        is_kept: true,
        before: None,
        may_have_stopped: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtech_aidlc_core::audit::{self, Scope, Via};
    use dtech_aidlc_core::terminal::{AUDIT_LOG, IDLE_MS};

    const SIZE: Size = Size { cols: 80, rows: 24 };

    /// A folder name that no other test has.
    fn unique() -> String {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{}-{}-{n}", std::process::id(), util::now_ms())
    }

    #[derive(Default)]
    struct FakeClock(AtomicI64);

    impl Clock for FakeClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::Relaxed)
        }
    }

    struct Fixture {
        home: PathBuf,
        clock: Arc<FakeClock>,
        service: Arc<Service>,
    }

    impl Fixture {
        /// A hub with Terminal view on.
        fn new() -> Fixture {
            let home = std::env::temp_dir().join(format!("dtech-terminal-{}", unique()));
            std::fs::create_dir_all(&home).unwrap();
            terminal::turn_on(&home, Via::Cli).unwrap();
            let clock = Arc::<FakeClock>::default();
            let service = Service::with(&home, clock.clone(), State::at_start(false));
            Fixture {
                home,
                clock,
                service,
            }
        }

        fn open(&self) -> Result<Arc<Shell>, Refused> {
            let place = Place {
                hub: self.home.clone(),
                claude: "claude".into(),
                env: Vec::new(),
            };
            self.service.open(place, SIZE)?;
            Ok(self.service.current()?.shell)
        }

        fn state(&self) -> Value {
            self.service.view().unwrap()["state"].clone()
        }

        fn audit(&self) -> Vec<(String, Value)> {
            audit::lines(Scope::Machine(&self.home), AUDIT_LOG)
                .unwrap()
                .iter()
                .map(|l| (l["event"].as_str().unwrap().into(), l["reason"].clone()))
                .collect()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.service.shutdown();
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    #[test]
    fn open_without_audit_line_starts_no_shell() {
        let f = Fixture::new();
        dtech_aidlc_core::db::open(&f.home)
            .unwrap()
            .execute_batch("DROP TABLE audit")
            .unwrap();

        assert!(matches!(f.open(), Err(Refused::Audit)));

        assert!(lock(&f.service.inner).open.is_none());
        assert_eq!(f.state(), "closed");
    }

    #[test]
    fn second_open_returns_the_same_terminal() {
        let f = Fixture::new();

        let (first, second) = (f.open().unwrap(), f.open().unwrap());

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(f.audit().len(), 2);
    }

    #[test]
    fn idle_terminal_closes_after_12_hours() {
        let f = Fixture::new();
        let shell = f.open().unwrap();
        // The prompt counts as output; after it the terminal is quiet.
        while shell.position() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        f.clock.0.store(IDLE_MS - 1, Ordering::Relaxed);
        assert!(f.service.look(&shell));
        assert_eq!(f.state(), "shell");

        f.clock.0.store(2 * IDLE_MS, Ordering::Relaxed);
        f.service.look(&shell);

        assert_eq!(f.state(), "closed");
        assert!(shell.has_ended());
        assert_eq!(f.audit().last().unwrap(), &("close".into(), "idle".into()));
    }

    #[test]
    fn terminal_closes_when_the_shell_ends() {
        let f = Fixture::new();
        let shell = f.open().unwrap();

        f.service.input("exit\r").unwrap();
        let start = std::time::Instant::now();
        while f.state() != "closed" {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(20));
        }

        assert!(shell.has_ended());
        drop(f.service.life.lock());
        assert_eq!(
            f.audit().last().unwrap(),
            &("close".into(), "shell_ended".into())
        );
    }

    #[test]
    fn positions_of_the_next_terminal_are_new() {
        let f = Fixture::new();
        f.open().unwrap();
        f.service.close("closed");
        let end = f.service.view().unwrap()["position"].as_u64().unwrap();

        f.open().unwrap();

        assert!(f.service.current().unwrap().start >= end);
    }

    #[test]
    fn open_after_shutdown_is_refused() {
        let f = Fixture::new();
        f.service.shutdown();

        assert!(matches!(f.open(), Err(Refused::Stopping)));
    }
}

//! The rules of the Assistant's terminal: its states, why the chat is locked, and what happened to
//! a chat message. Nothing here opens a terminal or talks to Claude Code: [`Session`] takes one
//! event and returns what to do, and the adapters do it. The only storage is the switch and the
//! choice about permission prompts, two rows of the machine database.

use crate::audit::{self, Scope, Via};
use crate::{db, util};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::io;
use std::path::Path;

/// Whether this system can run Terminal view.
pub const AVAILABLE: bool = cfg!(unix);

pub const MAX_TERMINALS_PER_HUB: usize = 1;
pub const MAX_VIEWERS: usize = 3;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// Output kept for a page that loads again.
pub const KEPT_OUTPUT_BYTES: usize = 1024 * 1024;
/// A terminal without input or output closes after this.
pub const IDLE_MS: i64 = 12 * 60 * 60 * 1000;
/// From SIGHUP to SIGKILL.
pub const HANGUP_MS: i64 = 5_000;
/// The hook and the chat mod should report within this time after a start.
pub const START_MS: i64 = 20_000;
/// Both confirmations of a message should come within this time while Claude is idle.
pub const CONFIRM_MS: i64 = 10_000;
/// How long a prompt waits for the chat mod's answer to Stop, which decides about the note.
pub const STOP_MS: i64 = 2_000;
/// Told to Claude beside the next message after Stop, because Claude Code does not tell it.
pub const STOP_NOTE: &str =
    "A person pressed Stop during your last reply. The action of that reply \
    was ended. Do not repeat it and do not go on with it unless the person asks for that.";
/// The longest chat message, in characters.
pub const MAX_MESSAGE: usize = 8_000;

const ON: &str = "terminal.on";
const SKIP: &str = "terminal.skip_permissions";
/// The audit log of everything that concerns the terminal.
pub const AUDIT_LOG: &str = "terminal";

// States

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    NotAvailable,
    /// On, and no terminal is open.
    Closed,
    /// A shell without Claude Code.
    Shell,
    Starting,
    /// The hub can follow the session: the chat is open.
    Live,
    /// A person typed `claude`, which the hub cannot follow.
    ByHand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    TurnedOn,
    TurnedOff,
    TerminalOpened,
    /// By a person, after the idle time, or with the hub.
    TerminalClosed,
    LauncherStarted,
    /// Both the `SessionStart` hook and the chat mod reported.
    SessionReady,
    FoundByHand,
    ClaudeEnded,
}

impl State {
    /// The state of a hub that just started.
    pub fn at_start(on: bool) -> State {
        match (AVAILABLE, on) {
            (false, _) => State::NotAvailable,
            (true, false) => State::Off,
            (true, true) => State::Closed,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Off => "off",
            State::NotAvailable => "not_available",
            State::Closed => "closed",
            State::Shell => "shell",
            State::Starting => "starting",
            State::Live => "live",
            State::ByHand => "by_hand",
        }
    }
}

/// The state after `event`. An event that cannot happen in `state` changes nothing.
pub fn step(state: State, event: Event) -> State {
    match (state, event) {
        (State::NotAvailable, _) => State::NotAvailable,
        (_, Event::TurnedOff) => State::Off,
        (State::Off, Event::TurnedOn) => State::Closed,
        (State::Closed, Event::TerminalOpened) => State::Shell,
        (State::Shell, Event::LauncherStarted) => State::Starting,
        (State::Shell, Event::FoundByHand) => State::ByHand,
        (State::Starting, Event::SessionReady) => State::Live,
        (State::Starting | State::Live | State::ByHand, Event::ClaudeEnded) => State::Shell,
        (State::Shell | State::Starting | State::Live | State::ByHand, Event::TerminalClosed) => {
            State::Closed
        }
        (same, _) => same,
    }
}

/// Why the chat is locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockReason {
    Off,
    NotAvailable,
    NoTerminal,
    NoClaude,
    Starting,
    ByHand,
    ClaudeTooOld,
    ModMissing,
    Ended,
    HubRestarted,
    OldChat,
    /// Claude Code runs the session of another chat.
    OtherChat,
}

impl LockReason {
    pub const ALL: [LockReason; 12] = [
        LockReason::Off,
        LockReason::NotAvailable,
        LockReason::NoTerminal,
        LockReason::NoClaude,
        LockReason::Starting,
        LockReason::ByHand,
        LockReason::ClaudeTooOld,
        LockReason::ModMissing,
        LockReason::Ended,
        LockReason::HubRestarted,
        LockReason::OldChat,
        LockReason::OtherChat,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            LockReason::Off => "off",
            LockReason::NotAvailable => "not_available",
            LockReason::NoTerminal => "no_terminal",
            LockReason::NoClaude => "no_claude",
            LockReason::Starting => "starting",
            LockReason::ByHand => "by_hand",
            LockReason::ClaudeTooOld => "claude_too_old",
            LockReason::ModMissing => "mod_missing",
            LockReason::Ended => "ended",
            LockReason::HubRestarted => "hub_restarted",
            LockReason::OldChat => "old_chat",
            LockReason::OtherChat => "other_chat",
        }
    }

    pub fn sentence(self) -> &'static str {
        match self {
            LockReason::Off => "Terminal view is off. Turn it on at the machine with: dtech-aidlc terminal on (on Docker: docker compose -f deploy/compose.yaml exec aidlc dtech-aidlc terminal on)",
            LockReason::NotAvailable => "Terminal view is not available on this system.",
            LockReason::NoTerminal => "No terminal is open.",
            LockReason::NoClaude => "Claude Code is not running in the terminal.",
            LockReason::Starting => {
                "Claude Code is starting. It may wait for your answer in Terminal view."
            }
            LockReason::ByHand => {
                "Claude Code was started by hand, so the chat cannot follow it. End it and use Start Claude Code."
            }
            LockReason::ClaudeTooOld => "This Claude Code is too old for the chat. Update it.",
            LockReason::ModMissing => {
                "The chat could not connect to Claude Code. Look in Terminal view: it may wait for your answer, or hooks or mods are switched off."
            }
            LockReason::Ended => "The session has ended.",
            LockReason::HubRestarted => "The hub was restarted, which ended the session.",
            LockReason::OldChat => {
                "This chat is from before Terminal view. You can read it, but not continue it."
            }
            LockReason::OtherChat => "Claude Code runs another chat now.",
        }
    }
}

// Messages

/// Why a message was given back instead of sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A person pressed Stop before it was sent.
    Stopped,
    /// Claude Code refuses messages after Esc until something is typed in the terminal.
    EscPressed,
    /// Claude Code refused it for another reason.
    Refused,
}

impl Why {
    /// From the reason that Claude Code gives when it refuses a message.
    pub fn of_drop(reason: &str) -> Why {
        if reason.contains("session was stopped") {
            Why::EscPressed
        } else {
            Why::Refused
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sending,
    /// The chat mod keeps it until Claude has finished.
    Waiting,
    Delivered,
    /// Stop came too late for it: Claude answers it after the stopped reply.
    DeliveredAfterStop,
    NotSent(Why),
    /// Not both confirmations came in time. A late one still counts.
    NotConfirmed,
    /// Claude Code ended first.
    NotTaken,
}

impl Delivery {
    pub const ALL: [Delivery; 9] = [
        Delivery::Sending,
        Delivery::Waiting,
        Delivery::Delivered,
        Delivery::DeliveredAfterStop,
        Delivery::NotSent(Why::Stopped),
        Delivery::NotSent(Why::EscPressed),
        Delivery::NotSent(Why::Refused),
        Delivery::NotConfirmed,
        Delivery::NotTaken,
    ];

    /// The state in the row of the message.
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::Sending => "sending",
            Delivery::Waiting => "waiting",
            Delivery::Delivered => "delivered",
            Delivery::DeliveredAfterStop => "delivered_after_stop",
            Delivery::NotSent(Why::Stopped) => "not_sent_stopped",
            Delivery::NotSent(Why::EscPressed) => "not_sent_esc",
            Delivery::NotSent(Why::Refused) => "not_sent_refused",
            Delivery::NotConfirmed => "not_confirmed",
            Delivery::NotTaken => "not_taken",
        }
    }

    pub fn parse(state: &str) -> Option<Delivery> {
        Delivery::ALL.into_iter().find(|d| d.as_str() == state)
    }

    /// The name that the page knows.
    pub fn name(self) -> &'static str {
        match self {
            Delivery::DeliveredAfterStop => "delivered",
            Delivery::NotSent(_) => "not_sent",
            other => other.as_str(),
        }
    }

    /// What the person should know about it: a code and a sentence.
    pub fn reason(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Delivery::Sending | Delivery::Delivered => return None,
            Delivery::Waiting => (
                "waiting",
                "Waiting. Claude gets it when this reply is finished. Stop gives it back to you.",
            ),
            Delivery::DeliveredAfterStop => (
                "late_stop",
                "Stop came too late for this message. Claude is answering it.",
            ),
            Delivery::NotSent(Why::Stopped) => (
                "stopped",
                "Your waiting message was not sent. It is back in the box.",
            ),
            Delivery::NotSent(Why::EscPressed) => (
                "esc",
                "Someone stopped Claude with Esc in Terminal view. After that it takes no chat message until you type one there, or reopen the session.",
            ),
            Delivery::NotSent(Why::Refused) => {
                ("refused", "Claude Code did not take this message.")
            }
            Delivery::NotConfirmed => (
                "not_confirmed",
                "Claude Code did not say that it got this message. Look in Terminal view before you send it again.",
            ),
            Delivery::NotTaken => ("not_taken", "Claude Code ended first."),
        })
    }

    /// Whether it is still on its way.
    pub fn is_open(self) -> bool {
        matches!(self, Delivery::Sending | Delivery::Waiting)
    }
}

/// Who says that Claude Code took a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mod,
    Hook,
}

/// A chat message on its way to Claude.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: i64,
    pub text: String,
    delivery: Delivery,
    by_mod: bool,
    by_hook: bool,
    /// Claude had begun with it when Stop was pressed, so Stop ended its reply.
    begun_before_stop: bool,
    /// The chat mod could not take it back at Stop.
    held_at_stop: bool,
}

impl Message {
    pub fn new(id: i64, text: impl Into<String>) -> Message {
        Message {
            id,
            text: text.into(),
            delivery: Delivery::Sending,
            by_mod: false,
            by_hook: false,
            begun_before_stop: false,
            held_at_stop: false,
        }
    }

    pub fn delivery(&self) -> Delivery {
        self.delivery
    }

    /// `source` says that Claude Code took `text`. Only both sources with exactly the text of this
    /// message make it delivered.
    pub fn confirm(&mut self, source: Source, text: &str) {
        if text != self.text || !self.can_be_confirmed() {
            return;
        }
        match source {
            Source::Mod => self.by_mod = true,
            Source::Hook => self.by_hook = true,
        }
        if self.by_mod && self.by_hook {
            self.delivery = if self.held_at_stop {
                Delivery::DeliveredAfterStop
            } else {
                Delivery::Delivered
            };
        }
    }

    fn stop_was_pressed(&mut self) {
        self.begun_before_stop = self.by_hook;
    }

    fn held_at_stop(&mut self) {
        self.held_at_stop = !self.begun_before_stop;
    }

    fn can_be_confirmed(&self) -> bool {
        self.delivery.is_open() || self.delivery == Delivery::NotConfirmed
    }

    fn waits(&mut self) {
        if self.delivery == Delivery::Sending {
            self.delivery = Delivery::Waiting;
        }
    }

    fn given_back(&mut self, why: Why) {
        if self.can_be_confirmed() {
            self.delivery = Delivery::NotSent(why);
        }
    }

    fn time_is_up(&mut self) {
        if self.delivery.is_open() {
            self.delivery = Delivery::NotConfirmed;
        }
    }

    fn claude_ended(&mut self) {
        if self.delivery.is_open() {
            self.delivery = Delivery::NotTaken;
        }
    }
}

/// Why the text of a message is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextError {
    Empty,
    TooLong,
    Command,
}

impl TextError {
    pub fn sentence(self) -> &'static str {
        match self {
            TextError::Empty => "Write a message first.",
            TextError::TooLong => "A message can have at most 8,000 characters.",
            TextError::Command => "A message cannot start with /. Enter commands in Terminal view.",
        }
    }
}

/// The text goes to Claude unchanged, so it is checked and not corrected.
pub fn check_message(text: &str) -> Result<(), TextError> {
    if text.trim().is_empty() {
        Err(TextError::Empty)
    } else if text.chars().count() > MAX_MESSAGE {
        Err(TextError::TooLong)
    } else if text.starts_with('/') {
        Err(TextError::Command)
    } else {
        Ok(())
    }
}

/// Stop ended the reply, but the chat mod does not know that its commands ended too.
pub const COMMAND_MAY_RUN: &str =
    "Stop could not end a command. It may still be running. Check in Terminal view.";

/// Why a message is not accepted at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Locked(LockReason),
    Text(TextError),
    /// A permission prompt or a question is open.
    PromptOpen,
    MessageWaits,
}

// Session

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Terminal(Event),
    /// The launcher refused the installed Claude Code.
    ClaudeTooOld,
    /// Claude Code reports a session: the first one, or another after `/clear` or `/resume`.
    SessionStartHook {
        /// The chat of this session is from before Terminal view.
        old_chat: bool,
        /// Claude was not told yet about a Stop in this chat.
        note: bool,
    },
    ModConnected,
    /// The helper of the chat mod is gone, but Claude Code may still run.
    ModLost,
    Send {
        id: i64,
        text: String,
    },
    /// The chat mod keeps the message until the turn ends.
    ModWaits {
        id: i64,
    },
    /// Claude Code took this text from the chat mod.
    ModEntered {
        id: i64,
        text: String,
    },
    ModGaveBack {
        id: i64,
        why: Why,
    },
    /// A person pressed Stop.
    Stop,
    /// The chat mod's answer to Stop `id`.
    ModStopped {
        id: u64,
        /// Whether a reply ran and was ended.
        stopped: bool,
        /// Messages that Claude Code has already; nobody can take them back.
        held: Vec<i64>,
    },
    /// The chat mod's second answer to Stop: whether all commands of the reply were ended.
    CommandsEnded {
        all: bool,
    },
    /// The `UserPromptSubmit` hook; it waits for an answer.
    PromptHook {
        text: String,
    },
    /// The hook got its answer with this note.
    NoteTold(Note),
    TurnStarted,
    TurnEnded,
    /// A permission prompt or a question opened or closed.
    PromptOpen(bool),
    TimeIsUp(Timer),
}

/// A timer that the session asked for. Only the newest one counts, so none must be cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Start(u64),
    Confirm(u64),
    /// For the Stop with this number.
    Stop(u64),
}

/// A Stop that Claude is not told about yet, by the number of the Stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    SendToMod {
        id: i64,
        text: String,
    },
    Refuse(Refusal),
    SendStop {
        id: u64,
    },
    /// Answers the hook that waits longest, with the note about Stop if there is one.
    AnswerPromptHook {
        note: Option<Note>,
        /// The chat message that the hook named.
        message: Option<i64>,
    },
    /// Stop ended the reply, but perhaps not its command.
    CommandMayRun,
    /// The row of the session says whether a note is due.
    SaveNote(bool),
    /// The row of message `id` has this state now.
    Save {
        id: i64,
        delivery: Delivery,
    },
    SetTimer {
        timer: Timer,
        after_ms: i64,
    },
}

/// The terminal of one hub and the messages on their way, as events change them.
#[derive(Debug)]
pub struct Session {
    state: State,
    /// Why there is no session, when more is known than the state tells.
    why: Option<LockReason>,
    hook: bool,
    connected: bool,
    old_chat: bool,
    turn: bool,
    prompt: bool,
    messages: Vec<Message>,
    timers: u64,
    stops: u64,
    /// The Stop that the chat mod has not answered yet.
    stop: Option<PendingStop>,
    /// A reply was ended, and the chat mod still ends its commands.
    ends_commands: bool,
    note: Option<Note>,
}

#[derive(Clone, Debug)]
struct PendingStop {
    id: u64,
    /// Whether a reply ran when it was pressed.
    turn: bool,
    /// Prompts whose hook waits for the answer, with the chat message that each named.
    hooks: Vec<Option<i64>>,
}

impl Session {
    pub fn new(state: State) -> Session {
        Session {
            state,
            why: None,
            hook: false,
            connected: false,
            old_chat: false,
            turn: false,
            prompt: false,
            messages: Vec::new(),
            timers: 0,
            stops: 0,
            stop: None,
            ends_commands: false,
            note: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Whether Claude works on a reply. A prompt that waits for a person is part of it.
    pub fn is_working(&self) -> bool {
        self.turn
    }

    /// Why the chat is locked; none while it is open.
    pub fn lock(&self) -> Option<LockReason> {
        let plain = match self.state {
            State::Live if !self.connected => return Some(LockReason::ModMissing),
            State::Live => return self.old_chat.then_some(LockReason::OldChat),
            State::Off => return Some(LockReason::Off),
            State::NotAvailable => return Some(LockReason::NotAvailable),
            State::ByHand => return Some(LockReason::ByHand),
            State::Closed => LockReason::NoTerminal,
            State::Shell => LockReason::NoClaude,
            State::Starting => LockReason::Starting,
        };
        Some(self.why.unwrap_or(plain))
    }

    /// Whether a message with `text` is accepted now.
    pub fn check(&self, text: &str) -> Result<(), Refusal> {
        if let Some(reason) = self.lock() {
            return Err(Refusal::Locked(reason));
        }
        check_message(text).map_err(Refusal::Text)?;
        if self.prompt {
            return Err(Refusal::PromptOpen);
        }
        if self.messages.iter().any(|m| m.delivery.is_open()) {
            return Err(Refusal::MessageWaits);
        }
        Ok(())
    }

    /// Takes one event and returns what to do, in order.
    pub fn handle(&mut self, input: Input) -> Vec<Action> {
        match input {
            Input::Terminal(event) => self.terminal(event),
            Input::ClaudeTooOld => {
                let actions = self.terminal(Event::ClaudeEnded);
                self.why = Some(LockReason::ClaudeTooOld);
                actions
            }
            Input::SessionStartHook { old_chat, note } => {
                self.note = note.then_some(Note(self.stops));
                (self.hook, self.old_chat) = (true, old_chat);
                (self.turn, self.prompt) = (false, false);
                self.ready()
            }
            Input::ModConnected => {
                self.connected = true;
                self.ready()
            }
            Input::ModLost => {
                self.connected = false;
                let may_run = self.ends_commands || self.stop.as_ref().is_some_and(|s| s.turn);
                self.ends_commands = false;
                let mut actions = self.stop_unanswered();
                actions.extend(may_run.then_some(Action::CommandMayRun));
                actions
            }
            Input::Send { id, text } => self.send(id, text),
            Input::ModWaits { id } => self.change(id, Message::waits),
            Input::ModEntered { id, text } => self.change(id, |m| m.confirm(Source::Mod, &text)),
            Input::ModGaveBack { id, why } => self.change(id, |m| m.given_back(why)),
            Input::Stop => self.press_stop(),
            Input::ModStopped { id, stopped, held } => self.mod_stopped(id, stopped, &held),
            Input::CommandsEnded { all } => {
                self.ends_commands = false;
                (!all)
                    .then_some(Action::CommandMayRun)
                    .into_iter()
                    .collect()
            }
            Input::PromptHook { text } => self.prompt_hook(&text),
            Input::NoteTold(note) if self.note == Some(note) => {
                self.note = None;
                vec![Action::SaveNote(false)]
            }
            Input::NoteTold(_) => Vec::new(),
            Input::TurnStarted => {
                self.turn = true;
                Vec::new()
            }
            Input::TurnEnded => {
                (self.turn, self.prompt) = (false, false);
                self.confirm_timer()
            }
            Input::PromptOpen(open) => {
                self.prompt = open;
                Vec::new()
            }
            Input::TimeIsUp(timer) => self.time_is_up(timer),
        }
    }

    fn terminal(&mut self, event: Event) -> Vec<Action> {
        let before = self.state;
        self.state = step(before, event);
        if self.state == before {
            return Vec::new();
        }
        let had_session = matches!(before, State::Starting | State::Live);
        self.why = match self.state {
            State::Shell | State::Closed if before == State::Live => Some(LockReason::Ended),
            _ => None,
        };
        match self.state {
            State::Live => Vec::new(),
            State::Starting => {
                (self.hook, self.connected) = (false, false);
                vec![self.timer(Timer::Start, START_MS)]
            }
            _ if had_session => self.claude_ended(),
            _ => Vec::new(),
        }
    }

    fn claude_ended(&mut self) -> Vec<Action> {
        (self.turn, self.prompt, self.ends_commands) = (false, false, false);
        let mut actions = self.stop_unanswered();
        actions.extend(self.change_all(|_| true, Message::claude_ended));
        self.messages.clear();
        actions
    }

    fn ready(&mut self) -> Vec<Action> {
        if self.hook && self.connected {
            self.terminal(Event::SessionReady)
        } else {
            Vec::new()
        }
    }

    fn send(&mut self, id: i64, text: String) -> Vec<Action> {
        if let Err(refusal) = self.check(&text) {
            return vec![Action::Refuse(refusal)];
        }
        self.messages.push(Message::new(id, text.clone()));
        let mut actions = vec![
            Action::Save {
                id,
                delivery: Delivery::Sending,
            },
            Action::SendToMod { id, text },
        ];
        actions.extend(self.confirm_timer());
        actions
    }

    /// The hook knows no message id: the oldest message with this text that no hook named yet.
    fn prompt_hook(&mut self, text: &str) -> Vec<Action> {
        self.turn = true;
        let named = self
            .messages
            .iter()
            .find(|m| !m.by_hook && m.text == text)
            .map(|m| m.id);
        // The answer to Stop decides about the note, so the prompt waits for it.
        let mut actions = match &mut self.stop {
            Some(stop) => {
                stop.hooks.push(named);
                Vec::new()
            }
            None => vec![Action::AnswerPromptHook {
                note: self.note,
                message: named,
            }],
        };
        if let Some(id) = named {
            actions.extend(self.change(id, |m| m.confirm(Source::Hook, text)));
        }
        actions
    }

    fn press_stop(&mut self) -> Vec<Action> {
        if let Some(reason) = self.lock() {
            return vec![Action::Refuse(Refusal::Locked(reason))];
        }
        let mut actions = self.stop_unanswered();
        for m in &mut self.messages {
            m.stop_was_pressed();
        }
        self.stops += 1;
        let id = self.stops;
        self.stop = Some(PendingStop {
            id,
            turn: self.turn,
            hooks: Vec::new(),
        });
        actions.push(Action::SendStop { id });
        actions.push(Action::SetTimer {
            timer: Timer::Stop(id),
            after_ms: STOP_MS,
        });
        actions
    }

    fn mod_stopped(&mut self, id: u64, stopped: bool, held: &[i64]) -> Vec<Action> {
        let mut actions = self.change_all(|m| held.contains(&m.id), Message::held_at_stop);
        // A late answer changes nothing about the note: the waiting prompt has gone on.
        if self.is_pending(id) {
            self.ends_commands = stopped;
            actions.extend(self.stop_done(stopped));
        }
        actions
    }

    fn is_pending(&self, stop: u64) -> bool {
        self.stop.as_ref().is_some_and(|s| s.id == stop)
    }

    /// Nobody knows whether the reply was ended, so Claude is told when one ran.
    fn stop_unanswered(&mut self) -> Vec<Action> {
        let ran = self.stop.as_ref().is_some_and(|s| s.turn);
        self.stop_done(ran)
    }

    fn stop_done(&mut self, stopped: bool) -> Vec<Action> {
        let Some(stop) = self.stop.take() else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if stopped {
            self.note = Some(Note(stop.id));
            actions.push(Action::SaveNote(true));
        }
        for (n, message) in stop.hooks.into_iter().enumerate() {
            let note = self.note.filter(|_| n == 0);
            actions.push(Action::AnswerPromptHook { note, message });
        }
        actions
    }

    fn time_is_up(&mut self, timer: Timer) -> Vec<Action> {
        match timer {
            // A question about trust can wait longer, so this is not final: the start goes on.
            Timer::Start(n) if n == self.timers && self.state == State::Starting => {
                self.why = Some(LockReason::ModMissing);
                Vec::new()
            }
            Timer::Confirm(n) if n == self.timers && !self.turn => {
                self.change_all(|_| true, Message::time_is_up)
            }
            Timer::Stop(id) if self.is_pending(id) => self.stop_unanswered(),
            _ => Vec::new(),
        }
    }

    /// The time for the confirmations runs only while Claude is idle.
    fn confirm_timer(&mut self) -> Vec<Action> {
        if self.turn || !self.messages.iter().any(|m| m.delivery.is_open()) {
            return Vec::new();
        }
        vec![self.timer(Timer::Confirm, CONFIRM_MS)]
    }

    fn timer(&mut self, kind: fn(u64) -> Timer, after_ms: i64) -> Action {
        self.timers += 1;
        Action::SetTimer {
            timer: kind(self.timers),
            after_ms,
        }
    }

    fn change(&mut self, id: i64, change: impl Fn(&mut Message)) -> Vec<Action> {
        self.change_all(|m| m.id == id, change)
    }

    /// Changes the messages that `which` picks; one `Save` for each new state. A message whose
    /// state is final is forgotten.
    fn change_all(
        &mut self,
        which: impl Fn(&Message) -> bool,
        change: impl Fn(&mut Message),
    ) -> Vec<Action> {
        let mut saves = Vec::new();
        for m in self.messages.iter_mut().filter(|m| which(m)) {
            let before = m.delivery;
            change(m);
            if m.delivery != before {
                saves.push(Action::Save {
                    id: m.id,
                    delivery: m.delivery,
                });
            }
        }
        self.messages.retain(Message::can_be_confirmed);
        saves
    }
}

// Ports

/// The time, for everything that waits.
pub trait Clock {
    fn now_ms(&self) -> i64;
}

/// The clock of the machine.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        util::now_ms()
    }
}

/// Whether a terminal had neither input nor output since `last_ms` for so long that it closes.
pub fn is_idle(clock: &(impl Clock + ?Sized), last_ms: i64) -> bool {
    clock.now_ms() - last_ms >= IDLE_MS
}

/// An open terminal with its shell.
pub trait Pty {
    fn write(&self, bytes: &[u8]) -> io::Result<()>;
    /// Whether the shell itself, and no program in it, reads what is typed.
    fn shell_reads(&self) -> bool;
}

#[derive(Debug)]
pub enum EnterError {
    /// A program runs in the shell, and would get the line.
    Busy,
    Io(io::Error),
}

/// Enters a command of the hub in the shell. Ctrl+C first clears what a person left there, also a
/// command of several lines; `wait` returns when the shell has shown its next prompt. Text of the
/// chat never goes this way.
pub fn enter(pty: &impl Pty, command: &str, wait: impl FnOnce()) -> Result<(), EnterError> {
    const CTRL_C: &[u8] = b"\x03";
    let only_to_the_shell = |bytes: &[u8]| {
        if pty.shell_reads() {
            pty.write(bytes).map_err(EnterError::Io)
        } else {
            Err(EnterError::Busy)
        }
    };
    only_to_the_shell(CTRL_C)?;
    wait();
    only_to_the_shell(format!("{command}\r").as_bytes())
}

/// Whether the program with these arguments is Claude Code, started by hand.
pub fn is_claude(arguments: &[String]) -> bool {
    let named = |path: &str| Path::new(path).file_name().is_some_and(|n| n == "claude");
    match arguments {
        // As a script, its path comes after that of the interpreter.
        [program, script, ..] => named(program) || (script.contains('/') && named(script)),
        [program] => named(program),
        [] => false,
    }
}

/// One message of a person in Claude Code's transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserLine {
    pub id: String,
    pub text: String,
}

/// What Claude Code wrote down about a session.
pub trait Transcript {
    /// Oldest first.
    fn user_lines(&self) -> Result<Vec<UserLine>, String>;
}

/// The line of a delivered message: the newest with exactly its text that no other message has.
pub fn line_of(
    transcript: &impl Transcript,
    text: &str,
    taken: &[String],
) -> Result<Option<String>, String> {
    let lines = transcript.user_lines()?;
    Ok(lines
        .into_iter()
        .rev()
        .find(|l| l.text == text && !taken.contains(&l.id))
        .map(|l| l.id))
}

// The switch and the choice

/// How a session handles permission prompts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Manual,
    Skip,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Manual => "manual",
            Mode::Skip => "skip",
        }
    }

    pub fn parse(name: &str) -> Option<Mode> {
        [Mode::Manual, Mode::Skip]
            .into_iter()
            .find(|m| m.as_str() == name)
    }
}

/// What a running session does before it acts. It starts as [`Mode`] says, and a person can change it
/// in the terminal, which Claude Code names in its hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompting {
    /// It asks.
    Manual,
    Skip,
    AcceptEdits,
    Plan,
    Auto,
    DontAsk,
    /// A mode that this version does not know. It must not look like [`Prompting::Manual`].
    Other,
}

impl Prompting {
    /// From `permission_mode` in the input of a hook.
    pub fn of_hook(name: &str) -> Prompting {
        match name {
            "default" | "manual" => Prompting::Manual,
            "bypassPermissions" => Prompting::Skip,
            "acceptEdits" => Prompting::AcceptEdits,
            "plan" => Prompting::Plan,
            "auto" => Prompting::Auto,
            "dontAsk" => Prompting::DontAsk,
            _ => Prompting::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Prompting::Manual => Mode::Manual.as_str(),
            Prompting::Skip => Mode::Skip.as_str(),
            Prompting::AcceptEdits => "accept_edits",
            Prompting::Plan => "plan",
            Prompting::Auto => "auto",
            Prompting::DontAsk => "dont_ask",
            Prompting::Other => "other",
        }
    }
}

impl From<Mode> for Prompting {
    fn from(mode: Mode) -> Prompting {
        match mode {
            Mode::Manual => Prompting::Manual,
            Mode::Skip => Prompting::Skip,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    pub skip_permissions: bool,
}

impl Settings {
    /// The mode of a session that starts now.
    pub fn mode(self) -> Mode {
        if self.skip_permissions {
            Mode::Skip
        } else {
            Mode::Manual
        }
    }
}

/// The settings of this machine. No row means off.
pub fn settings(home: &Path) -> Result<Settings, String> {
    let c = db::open(home)?;
    Ok(Settings {
        on: is_set(&c, ON)?,
        skip_permissions: is_set(&c, SKIP)?,
    })
}

/// Turns Terminal view on. Only a person at the machine may do that, so no route calls this.
pub fn turn_on(home: &Path, via: Via) -> Result<(), String> {
    if !AVAILABLE {
        return Err(LockReason::NotAvailable.sentence().into());
    }
    allow(home, ON, "on", via)
}

pub fn turn_off(home: &Path, via: Via) -> Result<(), String> {
    withdraw(home, ON, "off", via)
}

/// Whether new sessions skip permission prompts. A running one keeps its mode.
pub fn set_skip(home: &Path, skip: bool, via: Via) -> Result<(), String> {
    if skip {
        allow(home, SKIP, "skip_permissions_on", via)
    } else {
        withdraw(home, SKIP, "skip_permissions_off", via)
    }
}

fn is_set(c: &Connection, key: &str) -> Result<bool, String> {
    c.query_row("SELECT value FROM app WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .map(|v| v.as_deref() == Some("1"))
    .map_err(db::s)
}

/// Sets `key` together with its audit line: without the line it is not set.
fn allow(home: &Path, key: &str, event: &str, via: Via) -> Result<(), String> {
    let mut c = db::open(home)?;
    let tx = db::immediate(&mut c).map_err(db::s)?;
    if is_set(&tx, key)? {
        return Ok(());
    }
    tx.execute(
        "INSERT OR REPLACE INTO app(key, value) VALUES(?1, '1')",
        [key],
    )
    .map_err(db::s)?;
    audit::append_in(&tx, "machine", AUDIT_LOG, &audit_line(event, via))?;
    tx.commit().map_err(db::s)
}

/// Removes `key`. A failing audit log must not keep a right alive, so its line comes second.
fn withdraw(home: &Path, key: &str, event: &str, via: Via) -> Result<(), String> {
    let removed = db::open(home)?
        .execute("DELETE FROM app WHERE key = ?1", [key])
        .map_err(db::s)?;
    if removed == 0 {
        return Ok(());
    }
    let line = audit_line(event, via);
    if audit::append(Scope::Machine(home), AUDIT_LOG, &line).is_err() {
        eprintln!("audit: append failed for terminal {event}");
    }
    Ok(())
}

/// Writes that a terminal or Claude Code in it started or ended, with `details` such as the reason. Never what was typed
/// or shown.
pub fn record(home: &Path, event: &str, details: &[(&str, &str)]) -> Result<(), String> {
    let mut line = audit_line(event, Via::Board);
    for (name, value) in details {
        line[*name] = json!(value);
    }
    audit::append(Scope::Machine(home), AUDIT_LOG, &line)
}

fn audit_line(event: &str, via: Via) -> Value {
    json!({"event": event, "actor": "local", "via": via.as_str(), "at": util::now_iso()})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;

    const STATES: [State; 7] = [
        State::Off,
        State::NotAvailable,
        State::Closed,
        State::Shell,
        State::Starting,
        State::Live,
        State::ByHand,
    ];

    #[test]
    fn prompting_looks_like_manual_only_when_claude_code_asks() {
        for (name, shown) in [
            ("default", "manual"),
            ("manual", "manual"),
            ("bypassPermissions", "skip"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("auto", "auto"),
            ("dontAsk", "dont_ask"),
            ("a newer mode", "other"),
            ("", "other"),
        ] {
            assert_eq!(Prompting::of_hook(name).as_str(), shown, "{name}");
        }
    }

    #[test]
    fn step_for_every_state_and_event_matches_the_table() {
        use State::{ByHand, Closed, Live, NotAvailable, Off, Shell, Starting};
        // The columns are the states in the order of `STATES`.
        let table = [
            (
                Event::TurnedOn,
                [Closed, NotAvailable, Closed, Shell, Starting, Live, ByHand],
            ),
            (
                Event::TurnedOff,
                [Off, NotAvailable, Off, Off, Off, Off, Off],
            ),
            (
                Event::TerminalOpened,
                [Off, NotAvailable, Shell, Shell, Starting, Live, ByHand],
            ),
            (
                Event::TerminalClosed,
                [Off, NotAvailable, Closed, Closed, Closed, Closed, Closed],
            ),
            (
                Event::LauncherStarted,
                [Off, NotAvailable, Closed, Starting, Starting, Live, ByHand],
            ),
            (
                Event::SessionReady,
                [Off, NotAvailable, Closed, Shell, Live, Live, ByHand],
            ),
            (
                Event::FoundByHand,
                [Off, NotAvailable, Closed, ByHand, Starting, Live, ByHand],
            ),
            (
                Event::ClaudeEnded,
                [Off, NotAvailable, Closed, Shell, Shell, Shell, Shell],
            ),
        ];

        for (event, expected) in table {
            let found = STATES.map(|state| step(state, event));
            assert_eq!(found, expected, "{event:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn state_on_windows_is_not_available() {
        assert_eq!(State::at_start(true), State::NotAvailable);
        assert_eq!(State::at_start(false), State::NotAvailable);
    }

    #[cfg(unix)]
    #[test]
    fn state_at_start_follows_the_switch() {
        assert_eq!(State::at_start(true), State::Closed);
        assert_eq!(State::at_start(false), State::Off);
    }

    #[test]
    fn lock_reasons_have_their_own_name_and_sentence() {
        let mut names = LockReason::ALL.map(LockReason::as_str).to_vec();
        let mut sentences = LockReason::ALL.map(LockReason::sentence).to_vec();
        names.sort_unstable();
        names.dedup();
        sentences.sort_unstable();
        sentences.dedup();

        assert_eq!((names.len(), sentences.len()), (12, 12));
    }

    // Messages

    #[test]
    fn delivery_with_one_confirmation_is_not_delivered() {
        for source in [Source::Mod, Source::Hook] {
            let mut m = Message::new(1, "hello");

            m.confirm(source, "hello");
            m.confirm(source, "hello");

            assert_eq!(m.delivery(), Delivery::Sending, "{source:?}");
        }
    }

    #[test]
    fn delivery_with_another_text_is_not_delivered() {
        let mut m = Message::new(1, "hello");

        m.confirm(Source::Mod, "hello");
        m.confirm(Source::Hook, "hello ");

        assert_eq!(m.delivery(), Delivery::Sending);
    }

    #[test]
    fn delivery_confirmed_late_becomes_delivered() {
        let mut m = Message::new(1, "hello");
        m.confirm(Source::Mod, "hello");
        m.time_is_up();
        assert_eq!(m.delivery(), Delivery::NotConfirmed);

        m.confirm(Source::Hook, "hello");

        assert_eq!(m.delivery(), Delivery::Delivered);
    }

    #[test]
    fn delivery_after_claude_ended_stays_not_taken() {
        let mut m = Message::new(1, "hello");
        m.claude_ended();

        m.confirm(Source::Mod, "hello");
        m.confirm(Source::Hook, "hello");

        assert_eq!(m.delivery(), Delivery::NotTaken);
    }

    #[test]
    fn check_message_without_text_is_refused() {
        for text in ["", " ", "\n\t"] {
            assert_eq!(check_message(text), Err(TextError::Empty), "{text:?}");
        }
    }

    #[test]
    fn check_message_over_8000_characters_is_refused() {
        // Characters, not bytes.
        assert_eq!(check_message(&"ế".repeat(8_000)), Ok(()));
        assert_eq!(check_message(&"a".repeat(8_001)), Err(TextError::TooLong));
    }

    #[test]
    fn check_message_with_a_slash_first_is_refused() {
        assert_eq!(check_message("/clear"), Err(TextError::Command));
        for text in [" /clear", "1", "3", "!ls", "a/b", "two\nlines"] {
            assert_eq!(check_message(text), Ok(()), "{text:?}");
        }
    }

    // Session

    const STARTED: Input = Input::SessionStartHook {
        old_chat: false,
        note: false,
    };

    fn starting() -> Session {
        let mut s = Session::new(State::Closed);
        s.handle(Input::Terminal(Event::TerminalOpened));
        s.handle(Input::Terminal(Event::LauncherStarted));
        s
    }

    fn live() -> Session {
        let mut s = starting();
        s.handle(STARTED);
        s.handle(Input::ModConnected);
        assert_eq!(s.lock(), None);
        s
    }

    fn send(s: &mut Session, id: i64, text: &str) -> Vec<Action> {
        s.handle(Input::Send {
            id,
            text: text.into(),
        })
    }

    fn entered(id: i64, text: &str) -> Input {
        Input::ModEntered {
            id,
            text: text.into(),
        }
    }

    fn hook(text: &str) -> Input {
        Input::PromptHook { text: text.into() }
    }

    fn save(id: i64, delivery: Delivery) -> Action {
        Action::Save { id, delivery }
    }

    fn timer_of(actions: &[Action]) -> Timer {
        actions
            .iter()
            .find_map(|a| match a {
                Action::SetTimer { timer, .. } => Some(*timer),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn session_with_hook_or_mod_alone_stays_locked() {
        for report in [STARTED, Input::ModConnected] {
            let mut s = starting();
            s.handle(report);
            assert_eq!(s.lock(), Some(LockReason::Starting));
        }
    }

    #[test]
    fn hook_and_link_after_the_20_seconds_open_the_chat() {
        let mut s = Session::new(State::Shell);
        let timer = timer_of(&s.handle(Input::Terminal(Event::LauncherStarted)));
        s.handle(Input::TimeIsUp(timer));
        assert_eq!(s.lock(), Some(LockReason::ModMissing));

        s.handle(STARTED);
        s.handle(Input::ModConnected);

        assert_eq!((s.state(), s.lock()), (State::Live, None));
    }

    #[test]
    fn old_chat_resumed_in_the_terminal_locks_the_chat_until_another_session() {
        let mut s = live();

        s.handle(Input::SessionStartHook {
            old_chat: true,
            note: false,
        });
        assert_eq!(
            (s.state(), s.lock()),
            (State::Live, Some(LockReason::OldChat))
        );

        s.handle(STARTED);
        assert_eq!(s.lock(), None);
    }

    #[test]
    fn link_lost_locks_the_chat_until_it_is_back() {
        let mut s = live();

        s.handle(Input::ModLost);
        assert_eq!(s.lock(), Some(LockReason::ModMissing));

        s.handle(Input::ModConnected);
        assert_eq!(s.lock(), None);
    }

    #[test]
    fn session_lock_tells_why_there_is_no_session() {
        let mut ended = live();
        ended.handle(Input::Terminal(Event::ClaudeEnded));
        let mut old = starting();
        old.handle(Input::ClaudeTooOld);
        let mut off = live();
        off.handle(Input::Terminal(Event::TurnedOff));

        assert_eq!(ended.lock(), Some(LockReason::Ended));
        assert_eq!(old.lock(), Some(LockReason::ClaudeTooOld));
        assert_eq!(off.lock(), Some(LockReason::Off));
        for (state, reason) in [
            (State::NotAvailable, LockReason::NotAvailable),
            (State::Closed, LockReason::NoTerminal),
            (State::Shell, LockReason::NoClaude),
            (State::ByHand, LockReason::ByHand),
        ] {
            assert_eq!(Session::new(state).lock(), Some(reason));
        }
    }

    #[test]
    fn hook_before_mod_answer_and_after_it_gives_delivered() {
        for inputs in [
            [entered(1, "hello"), hook("hello")],
            [hook("hello"), entered(1, "hello")],
        ] {
            let mut s = live();
            let sent = send(&mut s, 1, "hello");
            assert_eq!(sent[0], save(1, Delivery::Sending));

            let actions: Vec<Action> = inputs.into_iter().flat_map(|i| s.handle(i)).collect();

            assert!(actions.contains(&Action::AnswerPromptHook {
                note: None,
                message: Some(1)
            }));
            assert_eq!(actions.last(), Some(&save(1, Delivery::Delivered)));
        }
    }

    #[test]
    fn message_without_a_confirmation_is_not_confirmed_only_while_idle() {
        let mut s = live();
        let first = timer_of(&send(&mut s, 1, "hello"));
        s.handle(hook("typed in the terminal"));
        s.handle(Input::ModWaits { id: 1 });
        assert_eq!(s.handle(Input::TimeIsUp(first)), []);

        let second = timer_of(&s.handle(Input::TurnEnded));
        assert_eq!(s.handle(Input::TimeIsUp(first)), []);

        assert_eq!(
            s.handle(Input::TimeIsUp(second)),
            [save(1, Delivery::NotConfirmed)]
        );
        s.handle(hook("hello"));
        assert_eq!(
            s.handle(entered(1, "hello")),
            [save(1, Delivery::Delivered)]
        );
    }

    #[test]
    fn message_under_way_when_claude_ends_is_not_taken() {
        let mut s = live();
        send(&mut s, 1, "hello");

        let actions = s.handle(Input::Terminal(Event::ClaudeEnded));

        assert_eq!(actions, [save(1, Delivery::NotTaken)]);
    }

    #[test]
    fn message_given_back_is_not_sent_and_makes_room() {
        let mut s = live();
        send(&mut s, 1, "hello");

        let why = Why::EscPressed;
        let actions = s.handle(Input::ModGaveBack { id: 1, why });

        assert_eq!(actions, [save(1, Delivery::NotSent(why))]);
        assert_eq!(s.check("again"), Ok(()));
    }

    #[test]
    fn refusals_come_in_order() {
        let refused = |s: &mut Session, text: &str| send(s, 9, text);
        let mut locked = Session::new(State::Shell);
        let mut s = live();
        send(&mut s, 1, "hello");
        let waits = refused(&mut s, "second");
        s.handle(Input::PromptOpen(true));

        assert_eq!(
            refused(&mut locked, "/clear"),
            [Action::Refuse(Refusal::Locked(LockReason::NoClaude))]
        );
        assert_eq!(
            refused(&mut s, "/clear"),
            [Action::Refuse(Refusal::Text(TextError::Command))]
        );
        assert_eq!(
            refused(&mut s, "second"),
            [Action::Refuse(Refusal::PromptOpen)]
        );
        assert_eq!(waits, [Action::Refuse(Refusal::MessageWaits)]);
    }

    // Stop

    /// Presses Stop; its number.
    fn stop(s: &mut Session) -> u64 {
        match s.handle(Input::Stop)[..] {
            [Action::SendStop { id }, Action::SetTimer { .. }] => id,
            ref other => panic!("{other:?}"),
        }
    }

    fn stopped(id: u64, stopped: bool, held: &[i64]) -> Input {
        let held = held.to_vec();
        Input::ModStopped { id, stopped, held }
    }

    /// Whether the answers to the hook hold the note, in order.
    fn notes(actions: &[Action]) -> Vec<bool> {
        let note = |a: &Action| match a {
            Action::AnswerPromptHook { note, .. } => Some(note.is_some()),
            _ => None,
        };
        actions.iter().filter_map(note).collect()
    }

    /// Enters a prompt and tells the session that its hook was answered.
    fn answered_prompt(s: &mut Session) -> Vec<bool> {
        let actions = s.handle(hook("next"));
        for a in &actions {
            if let Action::AnswerPromptHook {
                note: Some(note), ..
            } = a
            {
                assert_eq!(s.handle(Input::NoteTold(*note)), [Action::SaveNote(false)]);
            }
        }
        notes(&actions)
    }

    #[test]
    fn stop_while_the_chat_is_locked_is_refused() {
        assert_eq!(
            Session::new(State::Shell).handle(Input::Stop),
            [Action::Refuse(Refusal::Locked(LockReason::NoClaude))]
        );
    }

    #[test]
    fn stop_without_a_turn_leaves_no_note() {
        let mut s = live();

        let id = stop(&mut s);
        assert_eq!(s.handle(stopped(id, false, &[])), []);
        assert_eq!(answered_prompt(&mut s), [false]);

        // Also when the mod does not answer.
        s.handle(Input::TurnEnded);
        let id = stop(&mut s);
        assert_eq!(s.handle(Input::TimeIsUp(Timer::Stop(id))), []);
        assert_eq!(answered_prompt(&mut s), [false]);
    }

    #[test]
    fn one_note_for_one_stop() {
        let mut s = live();
        s.handle(Input::TurnStarted);
        let id = stop(&mut s);
        assert_eq!(s.handle(stopped(id, true, &[])), [Action::SaveNote(true)]);

        // The answer could not be written, so the note is still due.
        assert_eq!(notes(&s.handle(hook("lost"))), [true]);

        assert_eq!(answered_prompt(&mut s), [true]);
        assert_eq!(answered_prompt(&mut s), [false]);
        assert_eq!(s.handle(stopped(id, true, &[])), []);
        assert_eq!(answered_prompt(&mut s), [false]);
    }

    #[test]
    fn note_of_a_second_stop_is_not_cleared_by_the_first() {
        let mut s = live();
        s.handle(Input::TurnStarted);
        let first = stop(&mut s);
        s.handle(stopped(first, true, &[]));
        let second = stop(&mut s);
        s.handle(stopped(second, true, &[]));

        assert_eq!(s.handle(Input::NoteTold(Note(first))), []);

        assert_eq!(answered_prompt(&mut s), [true]);
    }

    #[test]
    fn note_from_before_reopen_reaches_the_next_prompt() {
        let mut s = live();
        s.handle(Input::SessionStartHook {
            old_chat: false,
            note: true,
        });

        assert_eq!(answered_prompt(&mut s), [true]);
        assert_eq!(answered_prompt(&mut s), [false]);
    }

    #[test]
    fn held_message_hook_before_the_stop_answer_still_gets_the_note() {
        let mut s = live();
        send(&mut s, 1, "hello");
        s.handle(Input::TurnStarted);
        let id = stop(&mut s);

        assert_eq!(s.handle(hook("hello")), []);
        let actions = s.handle(stopped(id, true, &[1]));
        assert_eq!(notes(&actions), [true]);

        assert_eq!(
            s.handle(entered(1, "hello")),
            [save(1, Delivery::DeliveredAfterStop)]
        );
    }

    #[test]
    fn message_whose_reply_stop_ended_is_not_late() {
        let mut s = live();
        send(&mut s, 1, "hello");
        s.handle(hook("hello"));

        let id = stop(&mut s);
        s.handle(stopped(id, true, &[1]));

        assert_eq!(
            s.handle(entered(1, "hello")),
            [save(1, Delivery::Delivered)]
        );
    }

    #[test]
    fn link_lost_during_stop_keeps_the_note_if_a_turn_ran() {
        let noted = || vec![Action::SaveNote(true)];
        // With Claude Code its command ends too.
        let lost_mod = [noted(), vec![Action::CommandMayRun]].concat();
        for (turn, after_loss, after_end) in [(true, lost_mod, noted()), (false, vec![], vec![])] {
            for (lost, after) in [
                (Input::ModLost, after_loss),
                (Input::Terminal(Event::ClaudeEnded), after_end),
            ] {
                let mut s = live();
                if turn {
                    s.handle(Input::TurnStarted);
                }
                stop(&mut s);

                assert_eq!(s.handle(lost), after);
            }
        }
    }

    #[test]
    fn stop_that_did_not_end_a_command_says_that_it_may_run() {
        let answers = [
            (Input::CommandsEnded { all: true }, vec![]),
            (
                Input::CommandsEnded { all: false },
                vec![Action::CommandMayRun],
            ),
            (Input::ModLost, vec![Action::CommandMayRun]),
        ];
        for (answer, expected) in answers {
            let mut s = live();
            s.handle(Input::TurnStarted);
            let id = stop(&mut s);
            s.handle(stopped(id, true, &[]));

            assert_eq!(s.handle(answer), expected);
            assert_eq!(s.handle(Input::ModLost), []);
        }
    }

    #[test]
    fn prompt_waits_for_the_answer_to_stop_only_until_its_time_is_up() {
        let mut s = live();
        s.handle(Input::TurnStarted);
        let id = stop(&mut s);
        assert_eq!(s.handle(hook("typed")), []);

        let actions = s.handle(Input::TimeIsUp(Timer::Stop(id)));

        assert_eq!(notes(&actions), [true]);
    }

    // Ports

    struct At(i64);

    impl Clock for At {
        fn now_ms(&self) -> i64 {
            self.0
        }
    }

    #[test]
    fn is_idle_after_12_hours_only() {
        assert!(!is_idle(&At(IDLE_MS), 1));
        assert!(is_idle(&At(IDLE_MS + 1), 1));
    }

    struct FakePty {
        shell_reads: bool,
        written: RefCell<Vec<u8>>,
    }

    impl Pty for FakePty {
        fn write(&self, bytes: &[u8]) -> io::Result<()> {
            self.written.borrow_mut().extend(bytes);
            Ok(())
        }

        fn shell_reads(&self) -> bool {
            self.shell_reads
        }
    }

    #[test]
    fn enter_while_a_program_runs_writes_nothing() {
        let pty = |shell_reads| FakePty {
            shell_reads,
            written: RefCell::default(),
        };
        let (busy, free) = (pty(false), pty(true));

        assert!(matches!(
            enter(&busy, "start", || {}),
            Err(EnterError::Busy)
        ));
        assert!(enter(&free, "start", || {}).is_ok());

        assert!(busy.written.borrow().is_empty());
        assert_eq!(*free.written.borrow(), b"\x03start\r");
    }

    #[test]
    fn is_claude_by_its_own_path_or_that_of_its_script() {
        let is = |line: &str| is_claude(&line.split(' ').map(str::to_owned).collect::<Vec<_>>());

        assert!(is("claude") && is("/opt/bin/claude --resume") && is("/bin/sh /opt/claude"));
        // The last one is the launcher.
        assert!(!is("vim claude.md") && !is("less claude") && !is("/opt/dtech-aidlc-web claude"));
    }

    struct Lines(&'static [(&'static str, &'static str)]);

    impl Transcript for Lines {
        fn user_lines(&self) -> Result<Vec<UserLine>, String> {
            let line = |(id, text): &(&str, &str)| UserLine {
                id: (*id).into(),
                text: (*text).into(),
            };
            Ok(self.0.iter().map(line).collect())
        }
    }

    #[test]
    fn line_of_equal_texts_gives_the_newest_free_one() {
        let transcript = Lines(&[("a", "yes"), ("b", "yes"), ("c", "yes, go")]);
        let find = |taken: &[String]| line_of(&transcript, "yes", taken).unwrap();

        assert_eq!(find(&[]).as_deref(), Some("b"));
        assert_eq!(find(&["b".into()]).as_deref(), Some("a"));
        assert_eq!(find(&["a".into(), "b".into()]), None);
    }

    // The switch and the choice

    fn new_home() -> PathBuf {
        let home = std::env::temp_dir().join(format!("dtech-aidlc-terminal-{}", util::uniq()));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn events(home: &Path) -> Vec<String> {
        audit::lines(Scope::Machine(home), AUDIT_LOG)
            .unwrap()
            .iter()
            .map(|l| l["event"].as_str().unwrap().to_owned())
            .collect()
    }

    /// From now on no audit line can be written.
    #[cfg(unix)]
    fn break_audit(home: &Path) {
        db::open(home)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER broken BEFORE INSERT ON audit BEGIN SELECT RAISE(ABORT, 'full'); END;",
            )
            .unwrap();
    }

    #[test]
    fn settings_of_an_untouched_home_are_off_and_manual() {
        let found = settings(&new_home()).unwrap();

        assert!(!found.on);
        assert_eq!(found.mode(), Mode::Manual);
    }

    #[test]
    fn set_skip_changes_the_mode_of_new_sessions() {
        let home = new_home();

        set_skip(&home, true, Via::Board).unwrap();
        assert_eq!(settings(&home).unwrap().mode(), Mode::Skip);
        set_skip(&home, false, Via::Board).unwrap();

        assert_eq!(settings(&home).unwrap().mode(), Mode::Manual);
        assert_eq!(
            events(&home),
            ["skip_permissions_on", "skip_permissions_off"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn turn_on_twice_writes_one_audit_line() {
        let home = new_home();

        turn_on(&home, Via::Cli).unwrap();
        turn_on(&home, Via::Cli).unwrap();

        assert!(settings(&home).unwrap().on);
        assert_eq!(events(&home), ["on"]);
    }

    #[cfg(unix)]
    #[test]
    fn turn_on_without_audit_line_stays_off() {
        let home = new_home();
        break_audit(&home);

        assert!(turn_on(&home, Via::Cli).is_err());

        assert!(!settings(&home).unwrap().on);
    }

    #[cfg(unix)]
    #[test]
    fn turn_off_without_audit_line_still_turns_off() {
        let home = new_home();
        turn_on(&home, Via::Cli).unwrap();
        break_audit(&home);

        turn_off(&home, Via::Board).unwrap();

        assert!(!settings(&home).unwrap().on);
    }
}

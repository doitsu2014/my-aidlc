//! Terminal view: the real shell of the hub's machine. The closed frame `/terminal-frame` draws it;
//! this page hands the output to the frame, and keys and size from it to the hub. The token stays
//! in this page. What is shown follows from what the page knows ([`place`], [`notice`]); the
//! `bridge` keeps the output coming, in the browser only.

use super::assistant::icon::{icon, Icon};
use super::assistant::Order;
use super::client::{self, spawn, use_session, CopyButton};
use super::palette::next_tick;
use super::settings::text;
use super::{format, ui};
use leptos::prelude::*;
use serde_json::{json, Value};

const API: &str = "/api/assistant/terminal";
/// While no terminal is open: it can be turned on or opened elsewhere.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// The part of the address that opens Terminal view.
const IN_ADDRESS: &str = "terminal";

/// The two views of the Assistant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Chat,
    Terminal,
}

/// Shows a view, and keeps it for a reload.
pub fn show_view(view: RwSignal<View>, to: View) {
    client::set_hash_part(IN_ADDRESS, to == View::Terminal);
    view.set(to);
}

/// The view that the address asks for. Only in the browser: the server never sees that part.
pub fn view_of_address() -> View {
    if client::hash_has(IN_ADDRESS) {
        View::Terminal
    } else {
        View::Chat
    }
}

#[component]
pub fn ViewSwitch(view: RwSignal<View>) -> impl IntoView {
    let button = move |to: View, label: &'static str| {
        ui! {
            <button type="button" aria-pressed=move || (view.get() == to).to_string()
                on:click=move |_| show_view(view, to)>{label}</button>
        }
    };
    ui! {
        <div class="seg vseg" role="group" aria-label="View">
            {button(View::Chat, "Chat box view")}
            {button(View::Terminal, "Terminal view")}
        </div>
    }
    .into_any()
}

/// What Claude does in the running session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Ready,
    Working,
    /// A permission prompt or a question is open.
    WaitsForPerson,
}

/// Reads it from the answer of `/api/assistant`.
pub fn work_of(page: &Value) -> Work {
    if page["permission"].is_object() || page["question"].is_object() {
        Work::WaitsForPerson
    } else if page["busy"].is_string() {
        Work::Working
    } else {
        Work::Ready
    }
}

// What the page knows

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off,
    NotAvailable,
    Closed,
    Shell,
    Starting,
    Live,
    ByHand,
}

impl State {
    fn parse(name: &str) -> Option<State> {
        Some(match name {
            "off" => State::Off,
            "not_available" => State::NotAvailable,
            "closed" => State::Closed,
            "shell" => State::Shell,
            "starting" => State::Starting,
            "live" => State::Live,
            "by_hand" => State::ByHand,
            _ => return None,
        })
    }

    fn is_open(self) -> bool {
        matches!(
            self,
            State::Shell | State::Starting | State::Live | State::ByHand
        )
    }
}

/// What the mark about permission prompts says: its class and words. The hub names the mode of the
/// session that runs; `None` without one. Only a session that asks looks safe.
pub(super) fn prompts_mark(mode: &Value) -> Option<(&'static str, &'static str)> {
    Some(match mode.as_str()? {
        "manual" => ("badge ok", "Permission prompts: on"),
        "skip" => ("badge err", "Permission prompts skipped"),
        "accept_edits" => ("badge warn", "File edits without asking"),
        "auto" => ("badge err", "Auto mode: acts without asking you"),
        "plan" => ("badge info", "Plan mode"),
        "dont_ask" => ("badge warn", "Refuses instead of asking"),
        // Also a mode that this page does not know.
        _ => ("badge warn", "Permission mode unknown"),
    })
}

/// Why the chat is locked.
#[derive(Clone, Debug, Default, PartialEq)]
struct Lock {
    reason: String,
    message: String,
    /// When it began, if the hub says it.
    at_ms: Option<f64>,
}

/// The hub's answer about the terminal.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    state: State,
    lock: Lock,
    /// Empty without one.
    session: String,
    /// The mode of the session that runs, from the hub; it can differ from the choice.
    mode: Value,
    /// The choice for the next start.
    skips_next: bool,
}

impl Known {
    fn of(answer: &Value) -> Option<Known> {
        let lock = &answer["lock"];
        Some(Known {
            state: State::parse(answer["state"].as_str()?)?,
            lock: Lock {
                reason: text(&lock["reason"]),
                message: text(&lock["message"]),
                at_ms: lock["at_ms"].as_f64(),
            },
            session: text(&answer["session"]),
            mode: answer["mode"].clone(),
            skips_next: answer["skip_permissions"] == true,
        })
    }
}

/// The connection to the hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    Connecting,
    Up,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    SkipPrompts,
    TurnOff,
}

/// Which session to start.
#[derive(Clone, Debug, PartialEq)]
enum Start {
    New,
    Reopen(String),
}

/// What the hub did not do.
#[derive(Clone, Debug, PartialEq)]
enum Refused {
    Open(String),
    /// Another program runs in the terminal.
    Busy(Start),
    Other(String),
}

// What is shown

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Loading,
    Off,
    NotAvailable,
    Closed,
    /// "Turn off" was pressed while no terminal is open.
    AskTurnOff,
    Opening,
    NotOpened(String),
    /// The hub ended the terminal when it restarted.
    Restarted(Option<f64>),
    Terminal,
}

/// Above the open terminal.
#[derive(Clone, Debug, PartialEq)]
enum Notice {
    None,
    Lost,
    AskTurnOff,
    AskSkip,
    /// The choice and the buttons that start, with why the last start failed.
    Start(Option<String>),
    Trust,
    SkipWarning,
    Explain(String),
    ByHand,
    Busy(Start),
    Ended {
        session: String,
        at_ms: Option<f64>,
    },
}

fn place(
    known: Option<&Known>,
    opening: bool,
    question: Option<Question>,
    refused: Option<&Refused>,
) -> Place {
    let Some(known) = known else {
        return Place::Loading;
    };
    match (known.state, refused) {
        (State::Off, _) => Place::Off,
        (State::NotAvailable, _) => Place::NotAvailable,
        (State::Closed, _) if opening => Place::Opening,
        (State::Closed, _) if question == Some(Question::TurnOff) => Place::AskTurnOff,
        (State::Closed, Some(Refused::Open(why))) => Place::NotOpened(why.clone()),
        (State::Closed, _) if known.lock.reason == "hub_restarted" => {
            Place::Restarted(known.lock.at_ms)
        }
        (State::Closed, _) => Place::Closed,
        _ => Place::Terminal,
    }
}

/// `past_end`: the person wants to start anew instead of reopening what ended.
fn notice(
    known: &Known,
    link: Link,
    question: Option<Question>,
    refused: Option<&Refused>,
    past_end: bool,
) -> Notice {
    if link == Link::Lost {
        return Notice::Lost;
    }
    if question == Some(Question::TurnOff) {
        return Notice::AskTurnOff;
    }
    let explains = |reason: &str| {
        (known.lock.reason == reason).then(|| Notice::Explain(known.lock.message.clone()))
    };
    match (known.state, refused) {
        (State::Shell, _) if question == Some(Question::SkipPrompts) => Notice::AskSkip,
        (State::Shell, Some(Refused::Busy(start))) => Notice::Busy(start.clone()),
        (State::Shell, _) => match known.lock.reason.as_str() {
            "ended" if !past_end => Notice::Ended {
                session: known.session.clone(),
                at_ms: known.lock.at_ms,
            },
            "claude_too_old" | "mod_missing" => Notice::Start(Some(known.lock.message.clone())),
            _ => Notice::Start(None),
        },
        (State::Starting, _) => explains("mod_missing").unwrap_or(if known.mode == "skip" {
            Notice::SkipWarning
        } else {
            Notice::Trust
        }),
        (State::ByHand, _) => Notice::ByHand,
        _ => explains("mod_missing").unwrap_or(Notice::None),
    }
}

/// The name of what is shown, as in the approved screens; the page has it in `data-state`.
fn name(place: &Place, notice: &Notice, known: Option<&Known>, work: Work) -> &'static str {
    match (place, notice) {
        (Place::Loading, _) => "loading",
        (Place::Off, _) => "off",
        (Place::NotAvailable, _) => "windows",
        (Place::Closed, _) => "closed",
        (Place::AskTurnOff, _) | (_, Notice::AskTurnOff) => "turn-off",
        (Place::Opening, _) => "opening",
        (Place::NotOpened(_), _) => "open-error",
        (Place::Restarted(_), _) => "restarted",
        (_, Notice::Lost) => "reconnecting",
        (_, Notice::AskSkip) => "skip-confirm",
        (_, Notice::Start(_)) if known.is_some_and(|k| k.skips_next) => "shell-skip",
        (_, Notice::Start(_)) => "shell",
        (_, Notice::Trust) => "trust",
        (_, Notice::SkipWarning) => "skip-first",
        (_, Notice::Explain(_)) => "explain",
        (_, Notice::ByHand) => "by-hand",
        (_, Notice::Busy(_)) => "busy",
        (_, Notice::Ended { .. }) => "ended",
        (_, Notice::None) if work == Work::WaitsForPerson => "permission",
        (_, Notice::None) => match known.is_some_and(|k| k.mode == "skip") {
            true => "session-skip",
            false => "session",
        },
    }
}

/// The marks beside the buttons: their class and words.
fn badges(known: &Known, link: Link, work: Work) -> Vec<(&'static str, &'static str)> {
    if link == Link::Lost {
        return vec![("badge err", "No connection")];
    }
    let mut all = vec![match (known.state, work) {
        (State::Starting, _) => ("badge info", "Claude Code: starting"),
        (State::Live, Work::Ready) => ("badge ok", "Claude Code: ready"),
        (State::Live, Work::Working) => ("badge info", "Claude Code: working"),
        (State::Live, Work::WaitsForPerson) => ("badge warn", "Claude Code: waiting for you"),
        _ => ("badge ok", "Terminal open"),
    }];
    if matches!(known.state, State::Starting | State::Live) {
        all.extend(prompts_mark(&known.mode));
    }
    all
}

/// ` at 09:16`, with the day when it was not today; empty without a time.
pub(super) fn at_clock(at_ms: Option<f64>, now_ms: f64, offset_min: i32) -> String {
    let Some(at_ms) = at_ms else {
        return String::new();
    };
    let (at, now) = (
        format::fmt_ms(at_ms, offset_min),
        format::fmt_ms(now_ms, offset_min),
    );
    let from = if at[..10] == now[..10] { 11 } else { 0 };
    format!(" at {}", &at[from..16])
}

/// A reason of the system can come without its full stop.
fn as_sentence(why: &str) -> String {
    format!("{}.", why.trim_end_matches('.'))
}

/// The first part of a session id: enough to tell two apart.
pub(super) fn short(session: &str) -> String {
    session.chars().take(8).collect()
}

// The output and the input

#[cfg(any(feature = "hydrate", test))]
#[derive(Clone, Debug, PartialEq)]
enum StreamEvent {
    /// `position` is the one after `bytes`.
    Output {
        position: u64,
        bytes: Vec<u8>,
    },
    State(Value),
    /// Older output is gone: what follows starts at `position`.
    Reset {
        position: u64,
    },
}

/// Reads server-sent events from pieces that can end anywhere.
#[cfg(any(feature = "hydrate", test))]
#[derive(Default)]
struct Events {
    rest: Vec<u8>,
}

#[cfg(any(feature = "hydrate", test))]
impl Events {
    fn push(&mut self, piece: &[u8]) -> Vec<StreamEvent> {
        // An end of an event can lie across two pieces.
        let mut from = self.rest.len().saturating_sub(1);
        self.rest.extend_from_slice(piece);
        let mut events = vec![];
        let mut start = 0;
        while let Some(at) = self.rest[from..].windows(2).position(|w| w == b"\n\n") {
            let end = from + at;
            let event = std::str::from_utf8(&self.rest[start..end]).ok();
            events.extend(event.and_then(event_of));
            start = end + 2;
            from = start;
        }
        self.rest.drain(..start);
        events
    }
}

/// `None` for a comment and for an event that this page does not know.
#[cfg(any(feature = "hydrate", test))]
fn event_of(lines: &str) -> Option<StreamEvent> {
    let field = |name: &str| {
        lines
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
    };
    let position = || field("id")?.parse().ok();
    let data = field("data")?;
    match field("event")? {
        "output" => Some(StreamEvent::Output {
            position: position()?,
            bytes: from_base64(data)?,
        }),
        "reset" => Some(StreamEvent::Reset {
            position: position()?,
        }),
        "state" => serde_json::from_str(data).ok().map(StreamEvent::State),
        _ => None,
    }
}

#[cfg(any(feature = "hydrate", test))]
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0_u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

/// What waits to be sent to the terminal, in order. One request at a time, so no key overtakes
/// another one.
#[cfg(any(feature = "hydrate", test))]
#[derive(Debug, Default)]
struct Outbox {
    size: Option<(u32, u32)>,
    text: String,
}

#[cfg(any(feature = "hydrate", test))]
impl Outbox {
    /// The limit of the hub for one input.
    const MAX_BYTES: usize = 64 * 1024;

    /// The next request body.
    fn take(&mut self) -> Option<Value> {
        if let Some((cols, rows)) = self.size.take() {
            return Some(json!({"cols": cols, "rows": rows}));
        }
        if self.text.is_empty() {
            return None;
        }
        let mut end = self.text.len().min(Self::MAX_BYTES);
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        let rest = self.text.split_off(end);
        let first = std::mem::replace(&mut self.text, rest);
        Some(json!({"text": first}))
    }

    /// The terminal did not take `body` yet: it stays the first.
    fn put_back(&mut self, body: &Value) {
        if let Some(text) = body["text"].as_str() {
            self.text.insert_str(0, text);
        }
    }
}

/// How long to wait before try `tries` (from 0) to connect again.
#[cfg(any(feature = "hydrate", test))]
fn pause(tries: u32) -> std::time::Duration {
    const LONGEST_MS: u64 = 10_000;
    std::time::Duration::from_millis((500 << tries.min(10)).min(LONGEST_MS))
}

// The page

/// The state of Terminal view.
#[derive(Clone, Copy)]
struct Terminal {
    session: client::Session,
    known: RwSignal<Option<Known>>,
    link: RwSignal<Link>,
    question: RwSignal<Option<Question>>,
    refused: RwSignal<Option<Refused>>,
    opening: RwSignal<bool>,
    /// The hub carries out a press.
    acting: RwSignal<bool>,
    past_end: RwSignal<bool>,
    /// The next key from the frame is pressed together with Ctrl.
    ctrl: RwSignal<bool>,
    /// The chat that was used last; empty without one.
    last: Signal<String>,
    work: Signal<Work>,
    reads: StoredValue<Order>,
    frame: NodeRef<leptos::html::Iframe>,
    #[cfg(feature = "hydrate")]
    wire: StoredValue<bridge::Wire, LocalStorage>,
}

impl Terminal {
    fn new(last: Signal<String>, work: Signal<Work>) -> Terminal {
        Terminal {
            session: use_session(),
            known: RwSignal::new(None),
            link: RwSignal::new(Link::Connecting),
            question: RwSignal::new(None),
            refused: RwSignal::new(None),
            opening: RwSignal::new(false),
            acting: RwSignal::new(false),
            past_end: RwSignal::new(false),
            ctrl: RwSignal::new(false),
            last,
            work,
            reads: StoredValue::default(),
            frame: NodeRef::new(),
            #[cfg(feature = "hydrate")]
            wire: StoredValue::new_local(bridge::Wire::default()),
        }
    }

    fn place(self) -> Place {
        self.known.with(|known| {
            self.refused.with(|r| {
                place(
                    known.as_ref(),
                    self.opening.get(),
                    self.question.get(),
                    r.as_ref(),
                )
            })
        })
    }

    fn notice(self) -> Notice {
        let (link, question) = (self.link.get(), self.question.get());
        let past_end = self.past_end.get();
        self.known.with(|known| {
            let of = |known| {
                self.refused
                    .with(|r| notice(known, link, question, r.as_ref(), past_end))
            };
            known.as_ref().map_or(Notice::None, of)
        })
    }

    fn name(self) -> &'static str {
        let (place, notice, work) = (self.place(), self.notice(), self.work.get());
        self.known
            .with(|known| name(&place, &notice, known.as_ref(), work))
    }

    fn is_open(self) -> bool {
        self.known
            .with(|k| k.as_ref().is_some_and(|k| k.state.is_open()))
    }

    /// The session that "Reopen the last session" opens.
    fn last_session(self) -> String {
        let known = self
            .known
            .with(|k| k.as_ref().map(|k| k.session.clone()).unwrap_or_default());
        if known.is_empty() {
            self.last.get()
        } else {
            known
        }
    }

    /// Takes over what the hub says. What was about the state before is over.
    fn learn(self, answer: &Value) {
        let Some(new) = Known::of(answer) else {
            return;
        };
        let Some(before) = self.known.try_get_untracked() else {
            return;
        };
        if before.as_ref() == Some(&new) {
            return;
        }
        if before.is_none_or(|b| b.state != new.state) {
            self.refused.set(None);
            self.past_end.set(false);
            let stays = new.state == State::Shell
                || (self.question.get_untracked() == Some(Question::TurnOff)
                    && new.state != State::Off);
            if !stays {
                self.question.set(None);
            }
        }
        self.known.set(Some(new));
    }

    /// One request whose answer is the state of the terminal. An answer that comes after a newer
    /// one is dropped.
    async fn ask(
        self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, client::ApiError> {
        let number = self.reads.try_update_value(Order::ask).unwrap_or_default();
        let answer = self
            .session
            .req(method, &format!("{API}{path}"), body)
            .await?;
        if self.reads.try_update_value(|r| r.store(number)) == Some(true) {
            self.learn(&answer);
        }
        Ok(answer)
    }

    /// A press that asks the hub for something. A second one waits for its answer.
    fn act<F: std::future::Future<Output = Result<(), Refused>> + 'static>(
        self,
        what: impl FnOnce() -> F + 'static,
    ) {
        if self.acting.get_untracked() {
            return;
        }
        self.acting.set(true);
        self.refused.set(None);
        spawn(async move {
            let done = what().await;
            let _ = self.acting.try_set(false);
            if let Err(why) = done {
                let _ = self.refused.try_set(Some(why));
            }
            keep_focus();
        });
    }

    async fn send(self, method: &str, path: &str, body: Value) -> Result<(), Refused> {
        let sent = self.ask(method, path, Some(&body)).await;
        sent.map(|_| ()).map_err(|e| Refused::Other(e.to_string()))
    }

    async fn open_if_closed(self) -> Result<(), Refused> {
        if self
            .known
            .try_with_untracked(|k| k.as_ref().is_some_and(|k| k.state.is_open()))
            == Some(true)
        {
            return Ok(());
        }
        let _ = self.opening.try_set(true);
        // The frame tells the real size as soon as it is there.
        let size = json!({"cols": 80, "rows": 24});
        let opened = self.ask("POST", "/open", Some(&size)).await;
        let _ = self.opening.try_set(false);
        opened
            .map(|_| ())
            .map_err(|e| Refused::Open(as_sentence(&e.to_string())))
    }

    fn open(self) {
        self.act(move || self.open_if_closed());
    }

    fn start(self, which: Start) {
        self.act(move || async move {
            self.open_if_closed().await?;
            let body = match &which {
                Start::New => json!({}),
                Start::Reopen(session) => json!({"chat": session}),
            };
            match self.ask("POST", "/claude", Some(&body)).await {
                Ok(_) => Ok(()),
                Err(client::ApiError::Status(409, body)) if body["error"] == "terminal_busy" => {
                    Err(Refused::Busy(which))
                }
                Err(e) => Err(Refused::Other(e.to_string())),
            }
        });
    }

    fn close(self) {
        self.act(move || self.send("POST", "/close", json!({})));
    }

    fn turn_off(self) {
        self.question.set(None);
        self.act(move || self.send("PUT", "", json!({"on": false})));
    }

    fn set_skip(self, on: bool) {
        self.question.set(None);
        let body = if on {
            json!({"skip_permissions": true, "accept": true})
        } else {
            json!({"skip_permissions": false})
        };
        self.act(move || self.send("PUT", "", body));
    }

    /// Asks first. The focus goes to the answer that changes nothing.
    fn ask_person(self, question: Question) {
        self.question.set(Some(question));
        next_tick(|| client::focus("terminal-keep"));
    }

    fn keep(self, back_to: &'static str) {
        self.question.set(None);
        next_tick(move || client::focus_first_of(&[back_to, "terminal-view"]));
    }

    fn press(self, key: Key) {
        #[cfg(feature = "hydrate")]
        bridge::press(self, key);
        #[cfg(not(feature = "hydrate"))]
        let _ = key;
    }
}

/// When the button that was pressed is gone, the keyboard goes on in Terminal view.
fn keep_focus() {
    #[cfg(feature = "hydrate")]
    next_tick(|| {
        if client::active_element().is_none() {
            client::focus("terminal-view");
        }
    });
}

/// A key of the row for phones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Ctrl,
    /// By the name that the frame knows.
    Named(&'static str),
}

const KEYS: [(Key, &str, &str); 8] = [
    (Key::Named("esc"), "Esc", "Escape"),
    (Key::Named("tab"), "Tab", "Tab"),
    (Key::Ctrl, "Ctrl", "Control, for the next key"),
    (Key::Named("shift-tab"), "Shift+Tab", "Shift and Tab"),
    (Key::Named("up"), "↑", "Arrow up"),
    (Key::Named("down"), "↓", "Arrow down"),
    (Key::Named("left"), "←", "Arrow left"),
    (Key::Named("right"), "→", "Arrow right"),
];

#[component]
pub fn TerminalView(
    /// The chat that was used last; empty without one.
    #[prop(into)]
    last: Signal<String>,
    #[prop(into)] work: Signal<Work>,
    #[prop(into)] open_chat: Callback<()>,
) -> impl IntoView {
    let terminal = Terminal::new(last, work);
    #[cfg(feature = "hydrate")]
    bridge::follow(terminal);
    look_while_closed(terminal);
    ui! { <Screen terminal open_chat/> }
}

/// Reads the state now and then while no terminal is open; the stream of an open one tells it.
fn look_while_closed(terminal: Terminal) {
    let open = Memo::new(move |_| terminal.is_open());
    Effect::new(move |_| {
        if open.get() {
            return;
        }
        let look = move || {
            spawn(async move {
                // An open one says by itself what became of its connection.
                let read = terminal.ask("GET", "", None).await;
                if open.try_get_untracked() == Some(false) {
                    let link = if read.is_ok() { Link::Up } else { Link::Lost };
                    let _ = terminal.link.try_set(link);
                }
            });
        };
        look();
        let look_again = move || {
            if !client::page_hidden() && !terminal.acting.get_untracked() {
                look();
            }
        };
        if let Ok(h) = set_interval_with_handle(look_again, LOOK_EVERY) {
            on_cleanup(move || h.clear());
        }
    });
}

#[component]
fn Screen(terminal: Terminal, open_chat: Callback<()>) -> impl IntoView {
    let place = Memo::new(move |_| terminal.place());
    let body = move || {
        match place.get() {
        Place::Loading => waits("Loading Terminal view"),
        Place::Opening => waits("Opening a terminal"),
        Place::Off => off_panel(),
        Place::NotAvailable => ui! {
            <div class="tpanel">
                <h2>"Terminal view is not available on Windows"</h2>
                <p>"It needs a Unix terminal, so the Assistant chat is locked here too. Old chats can be read. Run the hub in WSL or in Docker to use both."</p>
            </div>
        }
        .into_any(),
        Place::Closed => closed_panel(terminal),
        Place::AskTurnOff => ui! { <div class="tpanel">{ask_turn_off(terminal, false)}</div> }.into_any(),
        Place::NotOpened(why) => ui! {
            <div class="tpanel">
                <h2>"The terminal did not open"</h2>
                <div class="callout err" role="alert">{icon(Icon::Warning)}<div class="cbody"><b>{why}</b>" Nothing was started."</div></div>
                <div class="acts">{primary(terminal, "Try again", move || terminal.open())}</div>
            </div>
        }
        .into_any(),
        Place::Restarted(at_ms) => restarted_panel(terminal, at_ms),
        Place::Terminal => ui! { <OpenTerminal terminal open_chat/> }.into_any(),
    }
    };
    // Without an open terminal; above an open one a notice says it.
    let lost = move || {
        let shows = place.get() != Place::Terminal && terminal.link.get() == Link::Lost;
        shows.then(|| {
            ui! {
                <div class="callout warn" role="status">{icon(Icon::Warning)}
                    <div class="cbody"><b>"No connection to the hub."</b>" This page tries again."</div>
                </div>
            }
        })
    };
    let refused = move || match terminal.refused.get() {
        Some(Refused::Other(why)) => Some(
            ui! { <div class="callout err" role="alert">{icon(Icon::Warning)}<div class="cbody">{why}</div></div> },
        ),
        _ => None,
    };
    ui! {
        <section id="terminal-view" class="tview" aria-label="Terminal view" tabindex="-1" data-state=move || terminal.name()>
            {lost}{refused}{body}
        </section>
    }
    .into_any()
}

fn waits(words: &'static str) -> AnyView {
    ui! { <div class="twait"><p class="chat-live" role="status">{dots()}{words}</p></div> }
        .into_any()
}

pub(super) fn dots() -> AnyView {
    ui! { <span class="chat-dots" aria-hidden="true"><i></i><i></i><i></i></span> }.into_any()
}

fn primary(terminal: Terminal, label: &'static str, press: impl Fn() + 'static) -> AnyView {
    ui! { <button type="button" class="btn btn-primary" disabled=move || terminal.acting.get() on:click=move |_| press()>{label}</button> }
        .into_any()
}

fn turn_off_button(terminal: Terminal, class: &'static str) -> AnyView {
    ui! {
        <button type="button" id="terminal-turn-off" class=class disabled=move || terminal.acting.get()
            on:click=move |_| terminal.ask_person(Question::TurnOff)>"Turn off Terminal view"</button>
    }
    .into_any()
}

fn off_panel() -> AnyView {
    const TURN_ON: &str = "dtech-aidlc terminal on";
    const TURN_ON_DOCKER: &str =
        "docker compose -f deploy/compose.yaml exec aidlc dtech-aidlc terminal on";
    ui! {
        <div class="tpanel">
            <h2>"Terminal view is off"</h2>
            <p>"Terminal view opens a real terminal on this machine, with all rights of the user who runs the hub. There is no sandbox. The Assistant chat needs it."</p>
            <p><b>"Turn it on from the machine itself."</b>" This page cannot do it. That makes misuse of a stolen hub token harder, but does not rule it out: the token can also start stage sessions, and they run commands as the same user. Sign in to the machine and run:"</p>
            <pre class="tcmd" tabindex="0">{TURN_ON}</pre>
            <div class="acts"><CopyButton label="Copy command" text=TURN_ON.to_owned()/></div>
            <p>"On Docker, run it in the folder with the files of the release:"</p>
            <pre class="tcmd" tabindex="0">{TURN_ON_DOCKER}</pre>
            <div class="acts"><CopyButton label="Copy Docker command" text=TURN_ON_DOCKER.to_owned()/></div>
            <div class="callout warn" role="note">{icon(Icon::Warning)}
                <div class="cbody"><b>"Can others reach this hub over the internet?"</b>" Then put a login in front of its address first. Without one, the hub token is the only guard."</div>
            </div>
            <p class="text-muted">"This page changes by itself when it is on."</p>
        </div>
    }
    .into_any()
}

fn closed_panel(terminal: Terminal) -> AnyView {
    ui! {
        <div class="tpanel">
            <h2>"No terminal is open"</h2>
            <p>"The terminal runs on the hub's machine, as the user who runs the hub. It keeps running when you close this page, and ends after 12 hours without use."</p>
            <p>"On Docker it runs inside the container, as the user "<b>"aidlc"</b>"."</p>
            <div class="acts">
                {primary(terminal, "Open terminal", move || terminal.open())}
                {turn_off_button(terminal, "btn btn-danger")}
            </div>
        </div>
    }
    .into_any()
}

fn restarted_panel(terminal: Terminal, at_ms: Option<f64>) -> AnyView {
    let at = at_clock(at_ms, client::now_ms(), client::tz_offset_min());
    ui! {
        <div class="tpanel">
            <h2>"The terminal ended"</h2>
            <p>{format!("The hub restarted{at}. Programs that ran in the terminal were ended too.")}</p>
            <div class="acts">
                {primary(terminal, "Open terminal", move || terminal.open())}
                {reopen_last(terminal)}
            </div>
        </div>
    }
    .into_any()
}

/// Only when there is one.
fn reopen_last(terminal: Terminal) -> AnyView {
    let has_one = move || !terminal.last_session().is_empty();
    let press = move |_| terminal.start(Start::Reopen(untrack(move || terminal.last_session())));
    let button = move || {
        ui! { <button type="button" class="btn" disabled=move || terminal.acting.get() on:click=press>"Reopen the last session"</button> }
    };
    ui! { <Show when=has_one>{button}</Show> }.into_any()
}

/// The open terminal. Its frame stays while the parts around it change.
#[component]
fn OpenTerminal(terminal: Terminal, open_chat: Callback<()>) -> impl IntoView {
    #[cfg(feature = "hydrate")]
    bridge::watch_frame(terminal);
    let now = Memo::new(move |_| terminal.notice());
    let above = move || notice_view(terminal, now.get());
    let is_dim = move || {
        matches!(
            now.get(),
            Notice::Lost | Notice::AskTurnOff | Notice::AskSkip
        )
    };
    ui! {
        <Bar terminal open_chat/>
        {above}
        <div class="tbox" class:dim=is_dim>
            <iframe src="/terminal-frame" sandbox="allow-scripts" title="Terminal" node_ref=terminal.frame></iframe>
        </div>
        {key_row(terminal)}
        <p class="thint">"Press "<kbd class="kbd">"F6"</kbd>" to leave the terminal. Nothing is masked here: keys and passwords show as programs print them."</p>
    }
    .into_any()
}

/// F6 leads here, before the first button.
#[component]
fn Bar(terminal: Terminal, open_chat: Callback<()>) -> impl IntoView {
    let is_live = Memo::new(move |_| {
        terminal
            .known
            .with(|k| k.as_ref().is_some_and(|k| k.state == State::Live))
    });
    let is_lost = Memo::new(move |_| terminal.link.get() == Link::Lost);
    let marks = move || {
        let (link, work) = (terminal.link.get(), terminal.work.get());
        let Some(known) = terminal.known.get() else {
            return ().into_any();
        };
        let shows_id =
            known.state == State::Live && link != Link::Lost && !known.session.is_empty();
        let id =
            shows_id.then(|| ui! { <span>"Session "<code>{short(&known.session)}</code></span> });
        let mark = |(class, words)| ui! { <span class=class>{words}</span> };
        let mut all = badges(&known, link, work).into_iter().map(mark);
        ui! { {all.next()}{id}{all.collect_view()} }.into_any()
    };
    let goes_to_chat = move || is_live.get() && terminal.question.get() != Some(Question::TurnOff);
    let chat = move || {
        ui! {
            <button type="button" class="btn btn-sm btn-primary" on:click=move |_| open_chat.run(())>
                {icon(Icon::Chats)}"Open Chat box view"</button>
        }
    };
    let buttons = move || {
        ui! {
            <Show when=goes_to_chat>{chat}</Show>
            <button type="button" class="btn btn-sm" disabled=move || terminal.acting.get()
                on:click=move |_| terminal.close()>"Close terminal"</button>
            {turn_off_button(terminal, "btn btn-sm btn-danger")}
        }
    };
    ui! {
        <div id="terminal-bar" class="tbar" role="group" aria-label="Terminal controls" tabindex="-1">
            <div class="tstat" role="status">{marks}</div>
            <div class="acts"><Show when=move || !is_lost.get()>{buttons}</Show></div>
        </div>
    }
    .into_any()
}

fn notice_view(terminal: Terminal, notice: Notice) -> AnyView {
    match notice {
        Notice::None => ().into_any(),
        Notice::Lost => warns(ui! {
            <b>"No connection to the hub."</b>" What you type now is not sent. The terminal keeps running; this page tries again."
            <p class="chat-live">{dots()}"Connecting"</p>
        }),
        Notice::AskTurnOff => ask_turn_off(terminal, true),
        Notice::AskSkip => ask_skip(terminal),
        Notice::Start(why) => start_panel(terminal, why),
        Notice::Trust => informs("Claude Code asks this once for a new folder. Answer it in the terminal. The chat opens after that.".to_owned()),
        Notice::SkipWarning => informs("This is a warning of Claude Code itself. Only you can accept it, in the terminal.".to_owned()),
        Notice::Explain(why) => informs(why),
        Notice::ByHand => warns(ui! {
            <b>"This Claude Code was started by hand,"</b>" so the chat cannot follow it, and the choice about permission prompts does not count for it. To use the chat, leave it with "<code>"/exit"</code>" and press Start Claude Code."
        }),
        Notice::Busy(start) => ui! {
            <div class="callout warn" role="alert">{icon(Icon::Warning)}
                <div class="cbody"><b>"Claude Code was not started."</b>" Another program runs in the terminal. End it, then try again."
                    <div class="acts"><button type="button" class="btn btn-sm" on:click=move |_| terminal.start(start.clone())>"Try again"</button></div>
                </div>
            </div>
        }
        .into_any(),
        Notice::Ended { session, at_ms } => ended(terminal, session, at_ms),
    }
}

fn warns(words: impl IntoView + 'static) -> AnyView {
    ui! { <div class="callout warn" role="status">{icon(Icon::Warning)}<div class="cbody">{words}</div></div> }
        .into_any()
}

fn informs(words: String) -> AnyView {
    ui! { <div class="callout info" role="status"><div class="cbody">{words}</div></div> }
        .into_any()
}

/// The end of a session. It can be reopened, or left for a new one.
fn ended(terminal: Terminal, session: String, at_ms: Option<f64>) -> AnyView {
    let at = at_clock(at_ms, client::now_ms(), client::tz_offset_min());
    let id = short(&session);
    let kept = (!id.is_empty()).then(|| ui! { " Session "<code>{id}</code>" is kept." });
    let skips = move || {
        let skips = terminal
            .known
            .with(|k| k.as_ref().is_some_and(|k| k.skips_next));
        skips.then_some(" Permission prompts will be skipped.")
    };
    let reopen = move |_| {
        let last = untrack(move || terminal.last_session());
        terminal.start(Start::Reopen(last));
    };
    let has_one = move || !terminal.last_session().is_empty();
    let reopen_button = move || {
        ui! { <button type="button" class="btn btn-sm btn-primary" disabled=move || terminal.acting.get() on:click=reopen>"Reopen this session"</button> }
    };
    let start_anew = move |_| {
        terminal.past_end.set(true);
        keep_focus();
    };
    warns(ui! {
        <b>{format!("Claude Code ended{at}.")}</b>{kept}{skips}
        <div class="acts">
            <Show when=has_one>{reopen_button}</Show>
            <button type="button" class="btn btn-sm" on:click=start_anew>"Start a new session"</button>
        </div>
    })
}

fn start_panel(terminal: Terminal, why: Option<String>) -> AnyView {
    let skips = Memo::new(move |_| {
        terminal
            .known
            .with(|k| k.as_ref().is_some_and(|k| k.skips_next))
    });
    let switch = move |_| {
        if skips.get_untracked() {
            terminal.set_skip(false);
        } else {
            terminal.ask_person(Question::SkipPrompts);
        }
    };
    let means = move || {
        if skips.get() {
            "On. Claude Code runs commands and changes files without asking you."
        } else {
            "Off. Claude Code asks before it runs a command or changes a file."
        }
    };
    let why = why.map(|why| ui! { <div class="callout warn" role="alert">{icon(Icon::Warning)}<div class="cbody">{why}</div></div> });
    ui! {
        <div class="startp">
            {why}
            <div><b>"Claude Code is not running."</b>" "<span class="text-muted">"Start it here to use the chat."</span></div>
            <div class="choice" class:on=move || skips.get()>
                <button type="button" id="terminal-skip" role="switch" class="switch" class:on=move || skips.get() aria-checked=move || skips.get().to_string()
                    aria-labelledby="terminal-skip-label" aria-describedby="terminal-skip-means" on:click=switch></button>
                <div>
                    <span id="terminal-skip-label"><b>"Skip permission prompts"</b>" "<code>"--dangerously-skip-permissions"</code></span>
                    <small id="terminal-skip-means">{means}" Used when you start or reopen a session from here. Stages never use it."</small>
                </div>
            </div>
            <div class="acts">
                {primary(terminal, "Start Claude Code", move || terminal.start(Start::New))}
                {reopen_last(terminal)}
            </div>
        </div>
    }
    .into_any()
}

fn ask_skip(terminal: Terminal) -> AnyView {
    ui! {
        <div class="callout err" role="alert">{icon(Icon::Warning)}
            <div class="cbody">
                <b>"Let Claude Code work without asking?"</b>
                <ul>
                    <li>"It runs any command and changes any file that the user of the hub can, without a question."</li>
                    <li>"Text in a web page, a log or a task can trick it into harmful commands."</li>
                    <li>"It counts from the next start. A session that runs now does not change."</li>
                </ul>
                <div class="acts">
                    <button type="button" class="btn btn-danger" on:click=move |_| terminal.set_skip(true)>"Skip permission prompts"</button>
                    <button type="button" id="terminal-keep" class="btn" on:click=move |_| terminal.keep("terminal-skip")>"Keep asking"</button>
                </div>
            </div>
        </div>
    }
    .into_any()
}

fn ask_turn_off(terminal: Terminal, is_open: bool) -> AnyView {
    let (what, action) = if is_open {
        (
            " The terminal closes now. Claude Code and the other programs in it end, and the chat locks.",
            "Turn off and close",
        )
    } else {
        (" The chat stays locked.", "Turn off")
    };
    ui! {
        <div class="callout err" role="alert">{icon(Icon::Warning)}
            <div class="cbody">
                <b>"Turn off Terminal view?"</b>{what}" To turn it on again, run "<code>"dtech-aidlc terminal on"</code>" on the machine."
                <div class="acts">
                    <button type="button" class="btn btn-danger" on:click=move |_| terminal.turn_off()>{action}</button>
                    <button type="button" id="terminal-keep" class="btn" on:click=move |_| terminal.keep("terminal-turn-off")>"Cancel"</button>
                </div>
            </div>
        </div>
    }
    .into_any()
}

/// The keys that the keyboard of a phone does not have.
fn key_row(terminal: Terminal) -> AnyView {
    let keys = KEYS
        .map(|(key, label, name)| {
            let pressed = move || (key == Key::Ctrl).then(|| terminal.ctrl.get().to_string());
            // The focus stays where it is, so the keyboard of the phone stays open.
            ui! {
                <button type="button" class="btn btn-sm" aria-label=name aria-pressed=pressed
                    on:mousedown=|ev| ev.prevent_default() on:click=move |_| terminal.press(key)>{label}</button>
            }
        })
        .collect_view();
    ui! { <div class="tkeys" role="group" aria-label="Keys for phones">{keys}</div> }.into_any()
}

/// The stream of the output, and the messages of the frame.
#[cfg(feature = "hydrate")]
mod bridge {
    use super::*;
    use std::time::Duration;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    /// The hub sends at least a comment every 10 seconds. After this the connection is dead.
    const SILENCE_MS: f64 = 25_000.0;
    /// The program in the terminal does not read yet.
    const INPUT_AGAIN: Duration = Duration::from_millis(300);

    #[derive(Default)]
    pub struct Wire {
        /// Grows with each frame that is ready, and with its end. An older stream ends then.
        run: u64,
        ready: bool,
        /// After the last output that the frame got.
        position: u64,
        /// Output up to here is older than the connection.
        old_until: u64,
        stop: Option<web_sys::AbortController>,
        heard_ms: f64,
        size: Option<(u32, u32)>,
        outbox: Outbox,
        sending: bool,
    }

    fn field(object: &JsValue, key: &str) -> JsValue {
        js_sys::Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
    }

    fn message(kind: &str, more: &[(&str, JsValue)]) -> JsValue {
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &"kind".into(), &kind.into());
        for (key, value) in more {
            let _ = js_sys::Reflect::set(&message, &(*key).into(), value);
        }
        message.into()
    }

    fn frame_window(terminal: Terminal) -> Option<web_sys::Window> {
        terminal.frame.try_get_untracked()??.content_window()
    }

    fn post(terminal: Terminal, message: &JsValue) {
        if let Some(window) = frame_window(terminal) {
            // The frame has no origin that could be named.
            let _ = window.post_message(message, "*");
        }
    }

    pub fn press(terminal: Terminal, key: Key) {
        post(
            terminal,
            &match key {
                Key::Ctrl => message("ctrl", &[("on", (!terminal.ctrl.get_untracked()).into())]),
                Key::Named(name) => message("key", &[("name", name.into())]),
            },
        );
    }

    /// Listens to the frame as long as this view is shown.
    pub fn follow(terminal: Terminal) {
        let handle = window_event_listener(leptos::ev::message, move |event| {
            on_message(terminal, &event);
        });
        let silent = move || {
            let stop = terminal.wire.try_with_value(|w| {
                let is_dead = client::now_ms() - w.heard_ms > SILENCE_MS;
                w.stop.clone().filter(|_| is_dead)
            });
            if let Some(stop) = stop.flatten() {
                stop.abort();
            }
        };
        let watch = set_interval_with_handle(silent, Duration::from_secs(5));
        on_cleanup(move || {
            handle.remove();
            if let Ok(watch) = watch {
                watch.clear();
            }
            end_run(terminal);
        });
    }

    /// For the life of one frame.
    pub fn watch_frame(terminal: Terminal) {
        terminal.link.set(Link::Connecting);
        terminal.ctrl.set(false);
        on_cleanup(move || end_run(terminal));
    }

    /// Ends the stream; its task sees that it is not wanted any more.
    fn end_run(terminal: Terminal) {
        let stop = terminal.wire.try_update_value(|w| {
            w.run += 1;
            w.ready = false;
            w.outbox = Outbox::default();
            w.stop.take()
        });
        if let Some(stop) = stop.flatten() {
            stop.abort();
        }
    }

    /// Only from the frame's own window, which has no origin.
    fn on_message(terminal: Terminal, event: &web_sys::MessageEvent) {
        let Some(window) = frame_window(terminal) else {
            return;
        };
        let from_frame = event
            .source()
            .is_some_and(|source| JsValue::from(source) == JsValue::from(window));
        if !from_frame || event.origin() != "null" {
            return;
        }
        let data = event.data();
        match field(&data, "kind").as_string().as_deref() {
            Some("ready") => {
                end_run(terminal);
                let run = terminal.wire.try_update_value(|w| {
                    w.ready = true;
                    w.position = 0;
                    w.run
                });
                if let Some(run) = run {
                    spawn(stay_connected(terminal, run));
                }
            }
            Some("input") => {
                let text = field(&data, "text").as_string().unwrap_or_default();
                // What is typed without a connection is not sent, as the page says.
                if terminal.link.get_untracked() == Link::Up {
                    terminal
                        .wire
                        .try_update_value(|w| w.outbox.text.push_str(&text));
                    send_all(terminal);
                }
            }
            Some("size") => {
                let side = |name| field(&data, name).as_f64().filter(|n| *n >= 1.0);
                if let (Some(cols), Some(rows)) = (side("cols"), side("rows")) {
                    let size = Some((cols as u32, rows as u32));
                    terminal.wire.try_update_value(|w| w.size = size);
                    tell_size(terminal);
                }
            }
            Some("ctrl") => terminal.ctrl.set(field(&data, "on").is_truthy()),
            Some("leave") => client::focus("terminal-bar"),
            _ => {}
        }
    }

    fn tell_size(terminal: Terminal) {
        if terminal.link.get_untracked() == Link::Up {
            terminal.wire.try_update_value(|w| w.outbox.size = w.size);
            send_all(terminal);
        }
    }

    /// Sends what waits, one request after another.
    fn send_all(terminal: Terminal) {
        let starts = terminal
            .wire
            .try_update_value(|w| !std::mem::replace(&mut w.sending, true));
        if starts != Some(true) {
            return;
        }
        spawn(async move {
            while let Some(body) = terminal
                .wire
                .try_update_value(|w| w.outbox.take())
                .flatten()
            {
                let run = terminal.wire.try_with_value(|w| w.run);
                let sent = terminal
                    .session
                    .send("POST", &format!("{API}/input"), &body)
                    .await;
                match sent {
                    Ok(_) => {}
                    Err(client::ApiError::Status(409, e)) if e["error"] == "input_waits" => {
                        client::sleep(INPUT_AGAIN).await;
                        // Not into the next terminal.
                        terminal.wire.try_update_value(|w| {
                            if Some(w.run) == run {
                                w.outbox.put_back(&body);
                            }
                        });
                    }
                    // It may have arrived, so it is not sent again. The stream says what is wrong.
                    Err(_) => {
                        terminal
                            .wire
                            .try_update_value(|w| w.outbox = Outbox::default());
                    }
                }
            }
            terminal.wire.try_update_value(|w| w.sending = false);
        });
    }

    fn is_run(terminal: Terminal, run: u64) -> bool {
        terminal.wire.try_with_value(|w| w.run == run && w.ready) == Some(true)
    }

    /// Reads the output for one frame, and connects again until the terminal or the frame is gone.
    async fn stay_connected(terminal: Terminal, run: u64) {
        let mut tries = 0;
        while is_run(terminal, run) {
            let connected = connect(terminal, run).await;
            if !is_run(terminal, run) {
                return;
            }
            match connected {
                // It ended in order, for example with a new token; the next look says why.
                Ok(()) => tries = 0,
                Err(client::ApiError::Status(_, body)) => {
                    let why = text(&body["message"]);
                    terminal.refused.set(Some(Refused::Other(why)));
                }
                Err(_) => terminal.link.set(Link::Lost),
            }
            client::sleep(pause(tries)).await;
            tries += 1;
        }
    }

    /// One look at the state, then the output until the stream ends.
    async fn connect(terminal: Terminal, run: u64) -> Result<(), client::ApiError> {
        let state = terminal.ask("GET", "", None).await?;
        if !is_run(terminal, run) || !terminal.known.with_untracked(is_open) {
            return Ok(());
        }
        let end = state["position"].as_u64().unwrap_or_default();
        // A hub that restarted counts from 0 again: that is another terminal.
        let is_other = terminal.wire.try_with_value(|w| end < w.position) == Some(true);
        if is_other {
            post(terminal, &message("reset", &[]));
        }
        let stop = web_sys::AbortController::new().map_err(|_| client::ApiError::Network)?;
        let from = terminal.wire.try_update_value(|w| {
            if is_other {
                w.position = 0;
            }
            w.old_until = end;
            w.heard_ms = client::now_ms();
            w.stop = Some(stop.clone());
            w.position
        });
        let path = format!("{API}/stream?from={}", from.unwrap_or_default());
        let reader = terminal.session.stream(&path, &stop).await?;
        if !is_run(terminal, run) {
            stop.abort();
            return Ok(());
        }
        if terminal.link.get_untracked() != Link::Up {
            terminal.link.set(Link::Up);
            terminal.refused.set(None);
        }
        tell_size(terminal);
        let mut events = Events::default();
        loop {
            let piece = JsFuture::from(reader.read())
                .await
                .map_err(|_| client::ApiError::Network)?;
            if !is_run(terminal, run) || field(&piece, "done").is_truthy() {
                return Ok(());
            }
            let bytes = field(&piece, "value").unchecked_into::<js_sys::Uint8Array>();
            terminal
                .wire
                .try_update_value(|w| w.heard_ms = client::now_ms());
            for event in events.push(&bytes.to_vec()) {
                take(terminal, event);
            }
        }
    }

    fn is_open(known: &Option<Known>) -> bool {
        known.as_ref().is_some_and(|k| k.state.is_open())
    }

    fn take(terminal: Terminal, event: StreamEvent) {
        match event {
            StreamEvent::Output { position, bytes } => {
                let is_old = terminal.wire.try_update_value(|w| {
                    w.position = position;
                    position.saturating_sub(bytes.len() as u64) < w.old_until
                });
                let more = [
                    ("bytes", js_sys::Uint8Array::from(&bytes[..]).into()),
                    ("replay", (is_old == Some(true)).into()),
                ];
                post(terminal, &message("output", &more));
            }
            StreamEvent::Reset { position } => {
                terminal.wire.try_update_value(|w| w.position = position);
                post(terminal, &message("reset", &[]));
            }
            StreamEvent::State(state) => {
                // Newer than each answer that was asked for before.
                terminal.reads.try_update_value(|r| {
                    let number = r.ask();
                    r.store(number);
                });
                terminal.learn(&state);
            }
        }
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};

    const ID: &str = "3f2a9c1e-0000-4000-8000-000000000000";
    const CLOSE: &str = "Close terminal";
    const TURN_OFF: &str = "Turn off Terminal view";
    const TO_CHAT: &str = "Open Chat box view";
    const REOPEN: &str = "Reopen the last session";

    /// An answer of the hub.
    fn hub(state: &str, more: Value) -> Value {
        let mut answer = json!({
            "on": true, "available": true, "state": state, "lock": null, "session": null,
            "mode": null, "skip_permissions": false, "position": 0, "viewers": 0,
        });
        for (key, value) in more.as_object().unwrap() {
            answer[key] = value.clone();
        }
        answer
    }

    fn live(mode: &str) -> Value {
        hub("live", json!({"session": ID, "mode": mode}))
    }

    fn lock(reason: &str) -> Value {
        json!({"reason": reason, "message": format!("The hub says {reason}.")})
    }

    /// The page after `answer` and what `then` changes.
    fn shown(answer: Value, then: impl FnOnce(Terminal)) -> String {
        shown_while(answer, Work::Ready, then)
    }

    fn shown_while(answer: Value, work: Work, then: impl FnOnce(Terminal)) -> String {
        render(Mode::Hub, || {
            let last = Signal::derive(|| "an-older-chat".to_owned());
            let terminal = Terminal::new(last, Signal::derive(move || work));
            terminal.learn(&answer);
            terminal.link.set(Link::Up);
            then(terminal);
            ui! { <Screen terminal open_chat=Callback::new(|()| ())/> }
        })
    }

    /// The text of `html`, each tag as nothing.
    fn words(html: &str) -> String {
        let mut words = String::new();
        let mut in_tag = false;
        for c in html.replace("<!>", "").chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                c if !in_tag => words.push(c),
                _ => {}
            }
        }
        words.replace("&#x27;", "'").replace("&amp;", "&")
    }

    /// The buttons outside the row of keys.
    fn buttons(html: &str) -> Vec<String> {
        let (html, _) = html.split_once("class=\"tkeys").unwrap_or((html, ""));
        let inside = |b: &str| {
            let (_, rest) = b.split_once('>').unwrap();
            words(rest.split("</button>").next().unwrap())
        };
        html.split("<button").skip(1).map(inside).collect()
    }

    fn check(state: &str, html: &str, texts: &[&str], actions: &[&str]) {
        assert!(
            html.contains(&format!("data-state=\"{state}\"")),
            "{state}: {html}"
        );
        let all = words(html);
        for text in texts {
            assert!(all.contains(text), "{state}: no \"{text}\" in {all}");
        }
        assert_eq!(buttons(html), actions, "{state}");
    }

    #[test]
    fn view_for_each_state_has_its_text_and_actions() {
        let nothing = |_: Terminal| ();
        let waiting = render(Mode::Hub, || {
            let terminal =
                Terminal::new(Signal::derive(String::new), Signal::derive(|| Work::Ready));
            ui! { <Screen terminal open_chat=Callback::new(|()| ())/> }
        });
        check("loading", &waiting, &["Loading Terminal view"], &[]);
        check(
            "off",
            &shown(hub("off", json!({"on": false})), nothing),
            &[
                "Terminal view is off",
                "with all rights of the user who runs the hub. There is no sandbox.",
                "Turn it on from the machine itself. This page cannot do it.",
                "dtech-aidlc terminal on",
                "Then put a login in front of its address first.",
                "This page changes by itself when it is on.",
            ],
            &["Copy command", "Copy Docker command"],
        );
        check(
            "windows",
            &shown(hub("not_available", json!({"on": false})), nothing),
            &[
                "Terminal view is not available on Windows",
                "Old chats can be read.",
            ],
            &[],
        );
        check(
            "closed",
            &shown(hub("closed", json!({"lock": lock("no_terminal")})), nothing),
            &[
                "No terminal is open",
                "ends after 12 hours without use",
                "On Docker it runs inside the container, as the user aidlc.",
            ],
            &["Open terminal", TURN_OFF],
        );
        check(
            "opening",
            &shown(hub("closed", json!({})), |t| t.opening.set(true)),
            &["Opening a terminal"],
            &[],
        );
        check(
            "open-error",
            &shown(hub("closed", json!({})), |t| {
                t.refused
                    .set(Some(Refused::Open("The shell did not start.".into())));
            }),
            &[
                "The terminal did not open",
                "The shell did not start. Nothing was started.",
            ],
            &["Try again"],
        );
        check(
            "restarted",
            &shown(
                hub("closed", json!({"lock": lock("hub_restarted")})),
                nothing,
            ),
            &[
                "The terminal ended",
                "The hub restarted. Programs that ran in the terminal were ended too.",
            ],
            &["Open terminal", REOPEN],
        );
        let shell = || hub("shell", json!({"lock": lock("no_claude")}));
        check(
            "shell",
            &shown(shell(), nothing),
            &[
                "Terminal open",
                "Claude Code is not running. Start it here to use the chat.",
                "Skip permission prompts --dangerously-skip-permissions",
                "Off. Claude Code asks before it runs a command or changes a file. Used when you start or reopen a session from here. Stages never use it.",
                "Press F6 to leave the terminal.",
                "Nothing is masked here",
            ],
            &[CLOSE, TURN_OFF, "", "Start Claude Code", REOPEN],
        );
        check(
            "shell-skip",
            &shown(hub("shell", json!({"skip_permissions": true})), nothing),
            &["On. Claude Code runs commands and changes files without asking you."],
            &[CLOSE, TURN_OFF, "", "Start Claude Code", REOPEN],
        );
        check(
            "skip-confirm",
            &shown(shell(), |t| t.question.set(Some(Question::SkipPrompts))),
            &[
                "Let Claude Code work without asking?",
                "It runs any command and changes any file that the user of the hub can, without a question.",
                "Text in a web page, a log or a task can trick it into harmful commands.",
                "It counts from the next start. A session that runs now does not change.",
            ],
            &[CLOSE, TURN_OFF, "Skip permission prompts", "Keep asking"],
        );
        let starting = |mode| {
            hub(
                "starting",
                json!({"session": ID, "mode": mode, "lock": lock("starting")}),
            )
        };
        check(
            "trust",
            &shown(starting("manual"), nothing),
            &[
                "Claude Code: starting",
                "Permission prompts: on",
                "Claude Code asks this once for a new folder.",
            ],
            &[CLOSE, TURN_OFF],
        );
        check(
            "skip-first",
            &shown(starting("skip"), nothing),
            &[
                "Claude Code: starting",
                "Permission prompts skipped",
                "This is a warning of Claude Code itself.",
            ],
            &[CLOSE, TURN_OFF],
        );
        check(
            "session",
            &shown(live("manual"), nothing),
            &[
                "Claude Code: ready",
                "Session 3f2a9c1e",
                "Permission prompts: on",
            ],
            &[TO_CHAT, CLOSE, TURN_OFF],
        );
        check(
            "session-skip",
            &shown(live("skip"), nothing),
            &["Claude Code: ready", "Permission prompts skipped"],
            &[TO_CHAT, CLOSE, TURN_OFF],
        );
        check(
            "permission",
            &shown_while(live("manual"), Work::WaitsForPerson, nothing),
            &["Claude Code: waiting for you", "Session 3f2a9c1e"],
            &[TO_CHAT, CLOSE, TURN_OFF],
        );
        check(
            "by-hand",
            &shown(hub("by_hand", json!({"lock": lock("by_hand")})), nothing),
            &[
                "Terminal open",
                "This Claude Code was started by hand, so the chat cannot follow it",
                "leave it with /exit and press Start Claude Code.",
            ],
            &[CLOSE, TURN_OFF],
        );
        check(
            "busy",
            &shown(shell(), |t| t.refused.set(Some(Refused::Busy(Start::New)))),
            &["Claude Code was not started. Another program runs in the terminal. End it, then try again."],
            &[CLOSE, TURN_OFF, "Try again"],
        );
        check(
            "ended",
            &shown(
                hub("shell", json!({"session": ID, "lock": lock("ended")})),
                nothing,
            ),
            &[
                "Terminal open",
                "Claude Code ended. Session 3f2a9c1e is kept.",
            ],
            &[
                CLOSE,
                TURN_OFF,
                "Reopen this session",
                "Start a new session",
            ],
        );
        check(
            "reconnecting",
            &shown(live("manual"), |t| t.link.set(Link::Lost)),
            &[
                "No connection",
                "What you type now is not sent. The terminal keeps running; this page tries again.",
                "Connecting",
            ],
            &[],
        );
        check(
            "turn-off",
            &shown_while(live("manual"), Work::Working, |t| t.question.set(Some(Question::TurnOff))),
            &["Claude Code: working", "Turn off Terminal view? The terminal closes now. Claude Code and the other programs in it end, and the chat locks. To turn it on again, run dtech-aidlc terminal on on the machine."],
            &[CLOSE, TURN_OFF, "Turn off and close", "Cancel"],
        );
    }

    #[test]
    fn view_without_a_followed_session_says_what_the_hub_says() {
        let nothing = |_: Terminal| ();
        let old = hub("shell", json!({"lock": lock("claude_too_old")}));
        assert!(words(&shown(old, nothing)).contains("The hub says claude_too_old."));
        let missing = hub(
            "starting",
            json!({"mode": "manual", "lock": lock("mod_missing")}),
        );
        let html = shown(missing, nothing);
        assert!(words(&html).contains("The hub says mod_missing."), "{html}");
        let failed = shown(live("manual"), |t| {
            t.refused.set(Some(Refused::Other("Not done".into())));
        });
        assert!(words(&failed).contains("Not done"));
    }

    #[test]
    fn new_state_ends_what_was_about_the_old_one() {
        let html = shown(hub("shell", json!({})), |t| {
            t.refused.set(Some(Refused::Busy(Start::New)));
            t.question.set(Some(Question::SkipPrompts));
            t.learn(&live("manual"));
        });
        assert!(html.contains("data-state=\"session\""), "{html}");
    }

    #[test]
    fn stream_parser_with_split_events_gives_the_same_bytes() {
        use dtech_aidlc_core::util::base64;
        let sent: Vec<u8> = (0..=255).chain(*b"\n\n\r\n: id").collect();
        let (first, second) = sent.split_at(100);
        let state = hub("live", json!({"session": ID}));
        let stream = format!(
            "event: state\ndata: {state}\n\n:\n\nevent: reset\nid: 7\ndata: {{\"position\":7}}\n\nevent: output\nid: 107\ndata: {}\n\nevent: newer\ndata: 1\n\nevent: output\nid: {}\ndata: {}\n\n",
            base64(first),
            7 + sent.len(),
            base64(second),
        );
        let want = [
            StreamEvent::State(state),
            StreamEvent::Reset { position: 7 },
            StreamEvent::Output {
                position: 107,
                bytes: first.to_vec(),
            },
            StreamEvent::Output {
                position: 7 + sent.len() as u64,
                bytes: second.to_vec(),
            },
        ];
        for length in 1..=stream.len() {
            let mut events = Events::default();
            let got: Vec<StreamEvent> = stream
                .as_bytes()
                .chunks(length)
                .flat_map(|piece| events.push(piece))
                .collect();
            assert_eq!(got, want, "pieces of {length}");
            assert!(events.rest.is_empty());
        }
    }

    #[test]
    fn outbox_keeps_the_order_and_the_limit_of_the_hub() {
        let long = format!("x{}", "é".repeat(Outbox::MAX_BYTES / 2));
        let mut outbox = Outbox {
            size: Some((100, 30)),
            text: long.clone(),
        };
        assert_eq!(outbox.take(), Some(json!({"cols": 100, "rows": 30})));
        let first = outbox.take().unwrap();
        assert_eq!(first["text"].as_str().unwrap().len(), Outbox::MAX_BYTES - 1);
        outbox.put_back(&first);
        let mut all = String::new();
        while let Some(body) = outbox.take() {
            all += body["text"].as_str().unwrap();
        }
        assert_eq!(all, long);
    }

    #[test]
    fn as_sentence_ends_with_one_full_stop() {
        assert_eq!(as_sentence("No such file"), "No such file.");
        assert_eq!(as_sentence("The hub is stopping."), "The hub is stopping.");
    }

    #[test]
    fn pause_grows_to_ten_seconds() {
        let all: Vec<u128> = [0, 1, 2, 5, 90].map(|n| pause(n).as_millis()).into();
        assert_eq!(all, [500, 1_000, 2_000, 10_000, 10_000]);
    }

    #[test]
    fn at_clock_names_the_day_only_when_it_is_another_one() {
        let hour = 3_600_000.0;
        assert_eq!(at_clock(Some(9.0 * hour), 20.0 * hour, 16), " at 09:16");
        assert_eq!(
            at_clock(Some(9.0 * hour), 30.0 * hour, 0),
            " at 1970-01-01 09:00"
        );
        assert_eq!(at_clock(None, hour, 0), "");
    }

    #[test]
    fn work_of_an_open_prompt_goes_before_the_reply() {
        assert_eq!(work_of(&json!({"busy": null})), Work::Ready);
        assert_eq!(work_of(&json!({"busy": "c"})), Work::Working);
        for prompt in ["permission", "question"] {
            assert_eq!(
                work_of(&json!({"busy": "c", prompt: {}})),
                Work::WaitsForPerson
            );
        }
    }
}

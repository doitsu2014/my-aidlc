//! The Assistant: a chat about the hub whose proposals act only after a person confirms them, its
//! memory, and how busy the machine is.

// Beside this file and not in a folder: the source checks in `src/monitor` read `src/app` file by file.
#[path = "assistant_composer.rs"]
mod composer;
#[path = "assistant_icon.rs"]
pub(super) mod icon;
#[path = "assistant_log.rs"]
mod log;
#[path = "assistant_rail.rs"]
mod rail;

use super::client::{self, page_hidden, spawn, use_session};
use super::images::{Added, Picker, Place};
use super::palette::next_tick;
use super::settings::{rows_of, text};
use super::sidebar::Tasks;
use super::terminal::{self, TerminalView, View, ViewSwitch};
use super::{ui, Modal, PageBar};
use composer::{Composer, NotSent, ProblemNote};
use icon::{icon, Icon};
use leptos::prelude::*;
use log::{Entry, Log, ReplyStatus, ToLatest};
use rail::{MemoryForm, Rail, Side};
use serde_json::{json, Value};

const POLL: std::time::Duration = std::time::Duration::from_millis(700);
/// After a memory read that failed.
const MEMORY_RETRY: std::time::Duration = std::time::Duration::from_secs(2);
/// While a proposal can expire, or its result can become known.
const PROPOSALS: std::time::Duration = std::time::Duration::from_secs(30);
/// While Terminal view is open, which shows what Claude does.
const WORK: std::time::Duration = std::time::Duration::from_secs(2);
const API: &str = "/api/assistant";

/// The state of the page.
#[derive(Clone, Copy)]
struct Chat {
    session: client::Session,
    /// The chat that is shown; empty is a new one.
    id: RwSignal<String>,
    /// The newest answer of [`API`].
    page: RwSignal<Value>,
    messages: RwSignal<Vec<Value>>,
    memory: RwSignal<Vec<Value>>,
    draft: RwSignal<String>,
    /// The images of the next message, with what adds them.
    images: RwSignal<Vec<Added>>,
    picker: Picker,
    /// Why the last press did nothing.
    problem: RwSignal<Option<Problem>>,
    dialog: RwSignal<Option<Dialog>>,
    side: Side,
    /// The message that was sent and is not in `messages` yet.
    pending: RwSignal<Option<Pending>>,
    /// The cards whose decision is under way, each with its chat.
    deciding: RwSignal<Vec<(String, Entry)>>,
    /// The newest reply, once it ended and the memory was read after that.
    settled: RwSignal<Option<i64>>,
    /// "Try again" was pressed, and the page looks whether it still may.
    retrying: RwSignal<bool>,
    /// The answers of [`API`] and of its memory.
    reads: StoredValue<Order>,
    memory_reads: StoredValue<Order>,
    sent: StoredValue<u32>,
    log: NodeRef<leptos::html::Div>,
    /// Whether the end of the conversation is in view, so new text is followed.
    at_end: RwSignal<bool>,
    /// A proposal came while the person looked at an older part.
    new_card: RwSignal<bool>,
    /// How far the conversation was scrolled when it was last looked at.
    top: StoredValue<i32>,
}

/// A message on its way to the hub.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    /// Tells it from the next one.
    serial: u32,
    /// Empty until the hub names the new chat.
    chat: String,
    text: String,
    images: Vec<Added>,
    /// The newest message before it.
    after: i64,
    /// By the clock of this browser; only shown.
    at_ms: f64,
}

impl Pending {
    /// Whether it is one of the hub's messages now.
    fn arrived(&self, messages: &[Value]) -> bool {
        // The text too: the older messages of a chat that was just opened may come after the press.
        messages.iter().any(|m| {
            let newer = m["id"].as_i64().is_some_and(|id| id > self.after);
            newer && m["role"] == "person" && m["text"] == self.text.trim()
        })
    }
}

/// Numbers requests, so that a slow old answer never replaces a newer one: it could show a decided
/// proposal as open again.
#[derive(Default)]
pub(super) struct Order {
    asked: u64,
    stored: u64,
}

impl Order {
    pub(super) fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    fn is_late(&self, number: u64) -> bool {
        number <= self.stored
    }

    /// Whether this answer may be stored.
    pub(super) fn store(&mut self, number: u64) -> bool {
        let new = !self.is_late(number);
        if new {
            self.stored = number;
        }
        new
    }

    /// No answer that is still on its way counts.
    fn forget(&mut self) {
        self.stored = self.asked;
    }
}

/// Whether the newest reply can be asked for again. A second try can propose the same action
/// again, so it stays off when an action of the first one was, or may have been, carried out.
#[derive(Clone, Debug, PartialEq)]
enum Retry {
    /// The newest reply did not fail.
    None,
    /// Without a reason while the page does not know yet.
    Off(Option<Why>),
    Ready {
        reply: i64,
        text: String,
        images: Vec<Added>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    /// This page waits for the answer to a decision.
    Waiting,
    Unknown,
    CarriedOut,
    Open,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Why::Waiting => "Wait for the result of the proposal.",
            Why::Unknown => "A proposal from this reply has an unknown result: it may have happened. Look at the board first. If it is still needed, write a new message.",
            Why::CarriedOut => "A proposal from this reply was already carried out, and trying again could do it twice. Write a new message instead.",
            Why::Open => "Decide the open proposal first.",
        }
    }
}

/// Where a message comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// The message field: it is emptied, and gets the text back when the hub refuses it.
    Field,
    /// "Try again" on a reply: the field keeps what the person typed there.
    Reply,
}

/// The rule of "Try again". `deciding`: a decision in this chat is under way. `settled`: the reply
/// whose memory entries are known.
fn retry(
    chat: &str,
    messages: &[Value],
    proposals: &[Value],
    memory: &[Value],
    deciding: bool,
    settled: Option<i64>,
    busy: bool,
) -> Retry {
    let [.., asked, reply] = messages else {
        return Retry::None;
    };
    let ended_early = reply["state"] == "failed" || reply["state"] == "interrupted";
    if asked["role"] != "person" || reply["role"] != "assistant" || !ended_early {
        return Retry::None;
    }
    let Some(id) = reply["id"]
        .as_i64()
        .filter(|id| !busy && settled == Some(*id))
    else {
        return Retry::Off(None);
    };
    let in_chat = memory.iter().filter(|m| m["chat"] == chat);
    let all: Vec<&Value> = proposals.iter().chain(in_chat).collect();
    // The hub writes one reply at a time, so what came at or after the question is of this reply.
    // Without a time it may be, and that is enough to be careful.
    let of_reply = |p: &&&Value| {
        p["at_ms"]
            .as_i64()
            .is_none_or(|at| Some(at) >= asked["at_ms"].as_i64())
    };
    let outcomes = || all.iter().filter(of_reply).map(|p| outcome(&p["state"]));
    let why = if deciding {
        Some(Why::Waiting)
    } else if outcomes().any(|o| o == Outcome::Unknown) {
        Some(Why::Unknown)
    } else if outcomes().any(|o| o == Outcome::CarriedOut) {
        Some(Why::CarriedOut)
    } else if all.iter().any(|p| outcome(&p["state"]) == Outcome::Open) {
        Some(Why::Open)
    } else {
        None
    };
    match why {
        Some(why) => Retry::Off(Some(why)),
        None => Retry::Ready {
            reply: id,
            text: text(&asked["text"]),
            images: images_of(asked),
        },
    }
}

/// What came of a proposal or a memory entry.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Open,
    CarriedOut,
    Nothing,
    /// It may have happened.
    Unknown,
}

fn outcome(state: &Value) -> Outcome {
    match state.as_str().unwrap_or_default() {
        "open" | "proposed" => Outcome::Open,
        "done" | "saved" => Outcome::CarriedOut,
        "dismissed" | "expired" | "failed" => Outcome::Nothing,
        // `claimed`, and any state this page does not know.
        _ => Outcome::Unknown,
    }
}

/// Whether to say that a reply is written in another chat. Until the hub names a new chat, the
/// reply that is written may be the one of this chat.
fn writes_elsewhere(busy: Option<&str>, id: &str, pending: Option<&Pending>) -> bool {
    let unnamed = pending.is_some_and(|p| p.chat.is_empty());
    !unnamed && busy.is_some_and(|b| b != id)
}

#[derive(Clone, Debug, PartialEq)]
struct Problem {
    text: String,
    /// The AI profile is the cause.
    profile: bool,
    /// The model is not known to see images.
    blind: Option<Blind>,
}

/// A message that was not sent because of images.
#[derive(Clone, Debug, PartialEq)]
struct Blind {
    /// The chat holds images already, and every message sends them again.
    in_chat: bool,
    /// The text of a message that is not in the field: "Try again" sent it.
    text: Option<String>,
}

/// The images of a stored message.
fn images_of(message: &Value) -> Vec<Added> {
    rows_of(&message["images"])
        .iter()
        .map(Added::stored)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    DeleteChat,
    ClearMemory,
    AddMemory,
    /// The entry and its text.
    EditMemory(i64, String),
}

/// `known` with `newer`, which starts at a message that may be known already.
fn merged(mut known: Vec<Value>, newer: Vec<Value>) -> Vec<Value> {
    if let Some(first) = newer.first().and_then(|m| m["id"].as_i64()) {
        known.retain(|m| m["id"].as_i64().is_some_and(|id| id < first));
    }
    known.extend(newer);
    known
}

/// The draft with the message that was not sent before what was typed since.
fn put_back(message: &str, draft: &str) -> String {
    match draft {
        "" => message.to_owned(),
        typed => format!("{message}\n{typed}"),
    }
}

/// The reason of the hub without "Nothing was sent.", which the page says first.
fn why_blind(message: &str) -> String {
    let (reason, _) = message.split_once(". ").unwrap_or((message, ""));
    format!("{}.", reason.trim_end_matches('.'))
}

impl Chat {
    fn new() -> Chat {
        let images = RwSignal::new(Vec::<Added>::new());
        let there = Signal::derive(move || {
            images.with(|all| (all.len(), all.iter().map(|i| i.bytes).sum::<u64>()))
        });
        let done = Callback::new(move |image| images.update(|all| all.push(image)));
        Chat {
            session: use_session(),
            id: RwSignal::new(String::new()),
            page: RwSignal::new(Value::Null),
            messages: RwSignal::new(vec![]),
            memory: RwSignal::new(vec![]),
            draft: RwSignal::new(String::new()),
            images,
            picker: Picker::new(Place::Message, there, done),
            problem: RwSignal::new(None),
            dialog: RwSignal::new(None),
            side: Side::new(),
            pending: RwSignal::new(None),
            deciding: RwSignal::new(vec![]),
            settled: RwSignal::new(None),
            retrying: RwSignal::new(false),
            reads: StoredValue::default(),
            memory_reads: StoredValue::default(),
            sent: StoredValue::new(0),
            log: NodeRef::new(),
            at_end: RwSignal::new(true),
            new_card: RwSignal::new(false),
            top: StoredValue::new(0),
        }
    }

    /// Whether no chat is open: the next message starts one.
    fn is_new(self) -> bool {
        self.id.with(String::is_empty)
    }

    /// The title of the shown chat.
    fn title(self) -> String {
        let title = self.page.with(|p| {
            let chats = p["chats"].as_array().into_iter().flatten();
            self.id.with(|id| {
                chats
                    .into_iter()
                    .find(|c| c["id"] == *id)
                    .map(|c| text(&c["title"]))
            })
        });
        title.unwrap_or_else(|| "New chat".to_owned())
    }

    /// The chat that was used last; empty without one.
    fn last(self) -> String {
        self.page.with(|p| text(&p["chats"][0]["id"]))
    }

    /// Whether a reply is being written, in this chat or in another one.
    fn is_busy(self) -> bool {
        // A read can overtake the message that is being sent.
        self.pending.with(Option::is_some) || self.page.with(|p| p["busy"].is_string())
    }

    /// Reads what is new in the chat. Whether the page now has this answer or a newer one.
    async fn read(self) -> bool {
        let Some(id) = self.id.try_get_untracked() else {
            return false;
        };
        let Some(number) = self.reads.try_update_value(Order::ask) else {
            return false;
        };
        let last = self
            .messages
            .with_untracked(|m| m.last().and_then(|m| m["id"].as_i64()));
        let path = match (id.is_empty(), last) {
            (true, _) => API.to_owned(),
            (false, None) => format!("{API}?chat={id}"),
            (false, Some(last)) => format!("{API}?chat={id}&after={last}"),
        };
        let got = self.session.get(&path).await;
        // The page may be gone, or show another chat by now.
        if self.id.try_get_untracked() != Some(id) {
            return false;
        }
        if self.reads.with_value(|r| r.is_late(number)) {
            return true;
        }
        match got {
            Ok(page) => {
                self.reads.update_value(|r| {
                    r.store(number);
                });
                let newer = rows_of(&page["messages"]);
                // In one go, so nothing shows twice or goes away for a moment.
                self.messages
                    .update(|m| *m = merged(std::mem::take(m), newer));
                self.page.set(page);
                let arrived = |p: &Pending| self.messages.with_untracked(|m| p.arrived(m));
                if self
                    .pending
                    .with_untracked(|p| p.as_ref().is_some_and(arrived))
                {
                    self.pending.set(None);
                }
                return true;
            }
            Err(client::ApiError::Status(404, _)) => self.show(String::new()),
            Err(e) => self.fail("Not updated", &e),
        }
        false
    }

    /// Whether the page now has the memory of this answer or of a newer one.
    async fn read_memory(self) -> bool {
        self.load_memory().await.is_ok()
    }

    async fn load_memory(self) -> Result<(), client::ApiError> {
        let Some(number) = self.memory_reads.try_update_value(Order::ask) else {
            return Ok(());
        };
        let got = self.session.get(&format!("{API}/memory")).await?;
        if self.memory_reads.try_update_value(|r| r.store(number)) == Some(true) {
            let _ = self.memory.try_set(rows_of(&got["entries"]));
        }
        Ok(())
    }

    /// Follows new text while the end of the conversation is in view.
    fn follow_log(self) {
        let Some(el) = self.shown_log() else {
            return;
        };
        // The person, or a focus, may have scrolled up a moment ago: the browser tells it late.
        self.scrolled();
        if self.at_end.get_untracked() {
            el.set_scroll_top(el.scroll_height());
            self.scrolled();
        }
    }

    /// Looks at which part of the conversation is in view.
    fn scrolled(self) {
        let Some(el) = self.shown_log() else {
            return;
        };
        let top = el.scroll_top();
        let ends = el.scroll_height() - top - el.client_height() < 40;
        // New text alone does not leave the end; it is followed in a moment.
        let stays = self.at_end.get_untracked() && top >= self.top.get_value();
        self.top.set_value(top);
        if self.at_end.get_untracked() != (ends || stays) {
            self.at_end.set(ends || stays);
        }
        if ends {
            self.new_card.set(false);
        }
    }

    /// The conversation, unless the side column hides it on a phone.
    fn shown_log(self) -> Option<leptos::web_sys::HtmlDivElement> {
        let log = self.log.try_get_untracked().flatten()?;
        (log.client_height() > 0).then_some(log)
    }

    /// Follows the conversation from now on; what is drawn next moves the view to its end.
    fn to_end(self) {
        self.at_end.set(true);
        self.new_card.set(false);
        self.top.set_value(0);
        next_tick(move || self.follow_log());
    }

    /// Goes to the end of what is drawn, at once: a late move could take the view away from what
    /// the person looks at next.
    fn jump_to_end(self) {
        self.at_end.set(true);
        self.top.set_value(0);
        self.follow_log();
    }

    /// Shows an empty chat, ready to type.
    fn start_new(self) {
        self.side.close();
        self.show(String::new());
        focus_field();
    }

    /// Shows another chat, or a new one.
    fn show(self, id: String) {
        self.reads.update_value(Order::forget);
        self.messages.set(vec![]);
        self.pending.set(None);
        self.settled.set(None);
        self.page.update(|p| p["proposals"] = json!([]));
        self.problem.set(None);
        self.to_end();
        self.id.set(id);
        spawn(async move {
            self.read().await;
        });
    }

    fn fail(self, what: &str, e: &client::ApiError) {
        let profile = matches!(e, client::ApiError::Status(_, body) if body["error"] == "profile");
        let _ = self.problem.try_set(Some(Problem {
            text: format!("{what}: {e}"),
            profile,
            blind: None,
        }));
    }

    /// The model does not see images, or it is not known: says why, and what can be done.
    fn fail_blind(self, e: &client::ApiError, text: Option<String>) {
        let in_chat = self
            .messages
            .try_with_untracked(|all| all.iter().any(|m| !images_of(m).is_empty()));
        let _ = self.problem.try_set(Some(Problem {
            text: why_blind(&e.to_string()),
            profile: false,
            blind: Some(Blind {
                in_chat: in_chat == Some(true),
                text,
            }),
        }));
    }

    /// Sends the text of a message that was not sent, without images; in a new chat when this one
    /// holds some.
    fn send_text_only(self, blind: Blind) {
        let text = blind.text.clone();
        let text = text.unwrap_or_else(|| self.draft.get_untracked());
        if text.trim().is_empty() || self.is_busy() {
            return;
        }
        if blind.in_chat {
            self.show(String::new());
        }
        let mut left_out = vec![];
        if blind.text.is_none() {
            self.draft.set(String::new());
            left_out = self.images.try_update(std::mem::take).unwrap_or_default();
            self.picker.clear();
        }
        self.post(text, vec![], left_out, Source::Field);
    }

    /// Whether the newest reply can be asked for again, as far as the page knows.
    fn retry(self) -> Retry {
        let (busy, settled) = (self.is_busy(), self.settled.get());
        self.id.with(|id| {
            let deciding = self.deciding.with(|all| all.iter().any(|(c, _)| c == id));
            let proposals = self.page.with(|p| rows_of(&p["proposals"]));
            self.messages.with(|messages| {
                self.memory
                    .with(|memory| retry(id, messages, &proposals, memory, deciding, settled, busy))
            })
        })
    }

    /// Sends the message of a reply that ended early again. It reads first: another tab may have
    /// tried it already, or carried out what it proposed.
    fn try_again(self, reply: i64) {
        if self.retrying.get_untracked() {
            return;
        }
        self.retrying.set(true);
        self.problem.set(None);
        let chat = self.id.get_untracked();
        spawn(async move {
            let known = self.load_memory().await;
            let read = self.read().await;
            let _ = self.retrying.try_set(false);
            if self.id.try_get_untracked() != Some(chat) {
                return;
            }
            match (known, untrack(move || self.retry())) {
                // `read` says why itself.
                _ if !read => {}
                (Err(e), _) => self.fail("Not updated", &e),
                (
                    Ok(()),
                    Retry::Ready {
                        reply: now,
                        text,
                        images,
                    },
                ) if now == reply => {
                    self.post(text, images, vec![], Source::Reply);
                }
                // The page shows by now why not.
                _ => {}
            }
        });
    }

    /// Sends the draft. It comes back when the hub refuses it.
    fn send(self) {
        let message = self.draft.get_untracked();
        let empty = message.trim().is_empty() && self.images.with_untracked(Vec::is_empty);
        // An image that is still being added belongs to this message.
        if empty || self.is_busy() || self.picker.adding.get_untracked() {
            return;
        }
        // At once: a second press sends nothing, and what is typed from now on is the next message.
        self.draft.set(String::new());
        let images = self.images.try_update(std::mem::take).unwrap_or_default();
        self.picker.clear();
        self.post(message, images, vec![], Source::Field);
    }

    /// Sends a message. `left_out` are images of the field that do not go with it: they come back
    /// with the text when the hub refuses it.
    fn post(self, message: String, images: Vec<Added>, left_out: Vec<Added>, from: Source) {
        let chat = self.id.get_untracked();
        let mut body = json!({ "text": message });
        if !chat.is_empty() {
            body["chat"] = json!(chat);
        }
        if !images.is_empty() {
            let ids: Vec<&str> = images.iter().map(|i| i.id.as_str()).collect();
            body["images"] = json!(ids);
        }
        let serial = self.sent.get_value() + 1;
        self.sent.set_value(serial);
        self.problem.set(None);
        self.to_end();
        let last = self.messages.with_untracked(|m| m.last().cloned());
        self.pending.set(Some(Pending {
            serial,
            chat,
            text: message.clone(),
            images: images.clone(),
            after: last.and_then(|m| m["id"].as_i64()).unwrap_or_default(),
            at_ms: client::now_ms(),
        }));
        spawn(async move {
            let sent = self
                .session
                .send("POST", &format!("{API}/messages"), &body)
                .await;
            // Not when it arrived already, or another chat is shown by now.
            let waits = self
                .pending
                .try_with_untracked(|p| p.as_ref().is_some_and(|p| p.serial == serial));
            let waits = waits == Some(true);
            match sent {
                Ok(got) if waits => {
                    // Only the name changes, so all of it at once and without `show`.
                    let chat = text(&got["chat"]);
                    self.page.update(|p| p["busy"] = json!(chat));
                    self.pending.update(|p| {
                        if let Some(p) = p {
                            p.chat = chat.clone();
                        }
                    });
                    self.id.set(chat);
                }
                Ok(_) => {}
                Err(e) => {
                    if waits {
                        self.pending.set(None);
                    }
                    let blind = matches!(&e, client::ApiError::Status(_, body) if body["error"] == "images_not_supported");
                    if from == Source::Field {
                        let _ = self.draft.try_update(|d| *d = put_back(&message, d));
                        let _ = self.images.try_update(|now| {
                            *now = [images, left_out, std::mem::take(now)].concat()
                        });
                    }
                    match from {
                        Source::Field if blind => self.fail_blind(&e, None),
                        Source::Reply if blind => self.fail_blind(&e, Some(message)),
                        Source::Field => {
                            self.fail("No reply. Your message is kept", &e);
                        }
                        // The message is in the chat already.
                        Source::Reply => self.fail("No reply", &e),
                    }
                }
            }
            self.read().await;
        });
    }

    /// Whether a decision on this card is under way.
    fn decides(self, card: &Entry) -> bool {
        self.deciding.with(|all| all.iter().any(|(_, c)| c == card))
    }

    /// Writes the person's decision on a card. A second press does nothing until the page read what
    /// came of the first.
    fn decide(self, card: Entry, path: String, body: Value, what: &'static str) {
        if self.decides(&card) {
            return;
        }
        let chat = self.id.get_untracked();
        self.deciding.update(|all| all.push((chat, card.clone())));
        self.write_then("POST", path, body, what, move || {
            let _ = self
                .deciding
                .try_update(|all| all.retain(|(_, c)| *c != card));
        });
    }

    /// One write, then both lists are read again.
    fn write(self, method: &'static str, path: String, body: Value, what: &'static str) {
        self.write_then(method, path, body, what, || {});
    }

    /// `write`, and `then` once both lists were read.
    fn write_then(
        self,
        method: &'static str,
        path: String,
        body: Value,
        what: &'static str,
        then: impl FnOnce() + 'static,
    ) {
        self.problem.set(None);
        let tasks = use_context::<Tasks>();
        spawn(async move {
            let done = self
                .session
                .send(method, &format!("{API}/{path}"), &body)
                .await;
            self.read_memory().await;
            self.read().await;
            then();
            match done {
                Ok(_) => {
                    if let Some(tasks) = tasks {
                        let _ = tasks.reload.try_update(|n| *n += 1);
                    }
                }
                // Last: reading must not hide it.
                Err(e) => self.fail(what, &e),
            }
        });
    }
}

#[component]
pub fn AssistantView() -> impl IntoView {
    let chat = Chat::new();
    let view = RwSignal::new(View::Chat);
    Effect::new(move |_| {
        view.set(terminal::view_of_address());
        spawn(async move {
            chat.read_memory().await;
            chat.read().await;
            // A reload goes on with the chat that was used last.
            if chat.id.try_with_untracked(String::is_empty) == Some(true) {
                let last = untrack(move || chat.last());
                if !last.is_empty() {
                    chat.show(last);
                }
            }
        });
    });
    follow_reply(chat);
    follow_proposals(chat);
    settle(chat);
    follow_work(chat, view);
    let is_terminal = move || view.get() == View::Terminal;
    let terminal = move || {
        ui! {
            <TerminalView last=Signal::derive(move || chat.last())
                work=Signal::derive(move || chat.page.with(terminal::work_of))
                open_chat=move |()| terminal::show_view(view, View::Chat)/>
        }
    };
    let available = Memo::new(move |_| chat.page.with(|p| p["available"] != false));
    let reason = move || chat.page.with(|p| text(&p["reason"]));
    let side_open = move || chat.side.open.get().then_some("");
    let no_field = move || {
        ui! { <p class="m-0 chat-note" role="status">{reason}</p> }
    };
    ui! {
        <main id="view-assistant">
            <PageBar title="Assistant" beside=move || ui! { <ViewSwitch view/> }/>
            <Show when=is_terminal>{terminal}</Show>
            <div class="assistant" data-open=side_open hidden=is_terminal>
                <Rail chat/>
                <section class="chat" aria-label="Chat">
                    <ChatHeader chat/>
                    <Log chat/>
                    <ReplyStatus chat/>
                    <div class="chat-foot">
                        <ToLatest chat/>
                        <div class="chat-composer">
                            <ProblemNote chat id="assistant-problem"/>
                            <Show when=move || available.get() fallback=no_field>
                                <NotSent chat/>
                                <Composer chat/>
                            </Show>
                        </div>
                    </div>
                </section>
            </div>
            <Dialogs chat/>
        </main>
    }
    .into_any()
}

/// Moves the focus to the message field, once what changes is drawn; without a field to "New chat".
fn focus_field() {
    next_tick(|| client::focus_first_of(&["assistant-text", "chat-new"]));
}

/// Reads often while a reply is written.
fn follow_reply(chat: Chat) {
    let busy = Memo::new(move |_| chat.is_busy());
    let reading = StoredValue::new(false);
    Effect::new(move |_| {
        if busy.get() {
            let poll = move || {
                if page_hidden() || reading.get_value() {
                    return;
                }
                reading.set_value(true);
                spawn(async move {
                    chat.read().await;
                    let _ = reading.try_set_value(false);
                });
            };
            if let Ok(h) = set_interval_with_handle(poll, POLL) {
                on_cleanup(move || h.clear());
            }
        }
    });
}

/// Reads now and then while a proposal waits: it expires, and another tab may decide it.
fn follow_proposals(chat: Chat) {
    let waits = Memo::new(move |_| {
        chat.page.with(|p| {
            let all = p["proposals"].as_array().into_iter().flatten();
            let mut states = all.map(|p| outcome(&p["state"]));
            states.any(|o| matches!(o, Outcome::Open | Outcome::Unknown))
        })
    });
    Effect::new(move |_| {
        if waits.get() {
            let look = move || {
                if !page_hidden() {
                    spawn(async move {
                        chat.read().await;
                    });
                }
            };
            if let Ok(h) = set_interval_with_handle(look, PROPOSALS) {
                on_cleanup(move || h.clear());
            }
        }
    });
}

/// Reads now and then while Terminal view is open: the work there changes without this page.
fn follow_work(chat: Chat, view: RwSignal<View>) {
    Effect::new(move |_| {
        if view.get() == View::Terminal {
            let look = move || {
                if !page_hidden() {
                    spawn(async move {
                        chat.read().await;
                    });
                }
            };
            if let Ok(h) = set_interval_with_handle(look, WORK) {
                on_cleanup(move || h.clear());
            }
        }
    });
}

/// Reads the memory entries a reply proposed once it ended, until that works. Only then is known
/// what the reply left behind.
fn settle(chat: Chat) {
    let ended = Memo::new(move |_| {
        if chat.is_busy() {
            return None;
        }
        chat.messages.with(|all| {
            let reply = all.last().filter(|m| m["role"] == "assistant")?;
            reply["id"].as_i64().filter(|_| reply["state"] != "writing")
        })
    });
    Effect::new(move |_| {
        chat.settled.set(None);
        if let Some(reply) = ended.get() {
            read_memory_after(chat, ended, reply);
        }
    });
}

fn read_memory_after(chat: Chat, ended: Memo<Option<i64>>, reply: i64) {
    let is_newest = move || ended.try_get_untracked().flatten() == Some(reply);
    spawn(async move {
        let read = chat.read_memory().await;
        if !is_newest() {
            return;
        }
        if read {
            chat.settled.set(Some(reply));
        } else {
            set_timeout(
                move || {
                    if is_newest() {
                        read_memory_after(chat, ended, reply);
                    }
                },
                MEMORY_RETRY,
            );
        }
    });
}

/// Which chat is shown, and what can be done with it.
#[component]
fn ChatHeader(chat: Chat) -> impl IntoView {
    let details = chat.side.details;
    let toggle = move |_| {
        if details.get_untracked() {
            chat.side.back();
        } else {
            chat.side.show_details();
        }
    };
    let delete = move || {
        ui! {
            <button type="button" id="chat-delete" class="btn btn-ghost" aria-label="Delete chat" title="Delete chat"
                on:click=move |_| chat.dialog.set(Some(Dialog::DeleteChat))>{icon(Icon::Bin)}</button>
        }
    };
    ui! {
        <div class="chat-hd">
            <button type="button" id="chat-list-open" class="btn phone-only" aria-label="Chats" title="Chats"
                on:click=move |_| chat.side.show_chats(false)>{icon(Icon::Chats)}</button>
            <h2 title=move || chat.title()>{move || chat.title()}</h2>
            <button type="button" id="chat-new" class="btn" aria-label="New chat" title="New chat" on:click=move |_| chat.start_new()>
                {icon(Icon::Plus)}<span class="desk-only">"New chat"</span>
            </button>
            <button type="button" id="chat-details" class="btn" aria-label="Memory and resources" title="Memory and resources"
                aria-expanded=move || details.get().to_string() on:click=toggle>
                {icon(Icon::Chip)}<span class="desk-only">"Memory and resources"</span>
            </button>
            <Show when=move || !chat.is_new()>{delete}</Show>
        </div>
    }
    .into_any()
}

#[component]
fn Dialogs(chat: Chat) -> impl IntoView {
    let close = move || chat.dialog.set(None);
    let shows = move |wanted: fn(&Dialog) -> bool| {
        Signal::derive(move || chat.dialog.with(|d| d.as_ref().is_some_and(wanted)))
    };
    let delete = move |()| {
        close();
        let path = format!("chats/{}/delete", chat.id.get_untracked());
        chat.write_then("POST", path, json!({}), "Not deleted", move || {
            if chat.id.try_with_untracked(String::is_empty) == Some(true) {
                focus_field();
            }
        });
    };
    let clear = move |()| {
        close();
        chat.write("POST", "memory/clear".into(), json!({}), "Not cleared");
    };
    ui! {
        <Ask title="Delete this chat" open=shows(|d| *d == Dialog::DeleteChat) close=close action="Delete chat" act=delete
            explains="Deletes its messages and proposals, and what Claude Code kept of it on this machine. What you confirmed stays done."/>
        <Ask title="Clear memory" open=shows(|d| *d == Dialog::ClearMemory) close=close action="Clear all" act=clear
            explains="Removes every entry. A cleared fact can still be in the text of old chats."/>
        <Modal title="Memory entry" narrow=true open=shows(|d| matches!(d, Dialog::AddMemory | Dialog::EditMemory(..))) cancel=move |()| close()>
            <MemoryForm chat/>
        </Modal>
    }
    .into_any()
}

/// A question before something is removed.
#[component]
fn Ask(
    title: &'static str,
    open: Signal<bool>,
    #[prop(into)] close: Callback<()>,
    action: &'static str,
    #[prop(into)] act: Callback<()>,
    explains: &'static str,
) -> impl IntoView {
    ui! {
        <Modal title=title narrow=true open=open cancel=close>
            <div class="modal-bd"><p class="m-0 text-sm">{explains}</p></div>
            <div class="modal-ft">
                <button type="button" class="btn" on:click=move |_| close.run(())>"Cancel"</button>
                <button type="button" class="btn btn-danger" on:click=move |_| act.run(())>{action}</button>
            </div>
        </Modal>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: i64 = 100;

    /// Three messages: an older one, the question at [`ASKED`], and its reply 3 in `state`.
    fn exchange(state: &str) -> Vec<Value> {
        vec![
            json!({"id": 1, "role": "assistant", "state": "done", "at_ms": 10}),
            json!({"id": 2, "role": "person", "state": "done", "text": "Make a task", "at_ms": ASKED}),
            json!({"id": 3, "role": "assistant", "state": state, "at_ms": ASKED}),
        ]
    }

    fn proposal(state: &str, at_ms: i64) -> Value {
        json!({"id": 7, "state": state, "at_ms": at_ms})
    }

    /// The rule for a stopped reply of chat "c" that is settled.
    fn retry_with(proposals: &[Value], memory: &[Value]) -> Retry {
        let messages = exchange("interrupted");
        retry("c", &messages, proposals, memory, false, Some(3), false)
    }

    fn ready() -> Retry {
        Retry::Ready {
            reply: 3,
            text: "Make a task".to_owned(),
            images: vec![],
        }
    }

    fn off(why: Why) -> Retry {
        Retry::Off(Some(why))
    }

    #[test]
    fn retry_is_only_for_a_newest_reply_that_ended_early() {
        let of = |messages: &[Value]| retry("c", messages, &[], &[], false, Some(3), false);

        assert_eq!(of(&exchange("failed")), ready());
        assert_eq!(of(&exchange("interrupted")), ready());
        assert_eq!(of(&exchange("done")), Retry::None);
        assert_eq!(of(&exchange("writing")), Retry::None);
        assert_eq!(of(&[]), Retry::None);
        let mut newer = exchange("failed");
        newer.push(json!({"id": 4, "role": "person", "state": "done", "at_ms": 200}));
        newer.push(json!({"id": 5, "role": "assistant", "state": "done", "at_ms": 200}));
        assert_eq!(of(&newer), Retry::None);
    }

    /// AC9: nothing is done twice.
    #[test]
    fn retry_follows_the_state_of_each_proposal() {
        for (state, want) in [
            ("open", off(Why::Open)),
            ("done", off(Why::CarriedOut)),
            ("claimed", off(Why::Unknown)),
            ("dismissed", ready()),
            ("expired", ready()),
            ("failed", ready()),
            ("a state of a newer hub", off(Why::Unknown)),
        ] {
            let got = retry_with(&[proposal(state, ASKED + 1)], &[]);
            assert_eq!(got, want, "{state}");
        }
    }

    #[test]
    fn retry_counts_a_proposal_of_the_same_moment() {
        assert_eq!(
            retry_with(&[proposal("done", ASKED)], &[]),
            off(Why::CarriedOut)
        );
        assert_eq!(
            retry_with(&[json!({"state": "done"})], &[]),
            off(Why::CarriedOut),
            "without a time"
        );
    }

    #[test]
    fn retry_ignores_an_earlier_exchange_unless_it_waits_for_a_decision() {
        let earlier = ASKED - 1;
        assert_eq!(retry_with(&[proposal("done", earlier)], &[]), ready());
        assert_eq!(retry_with(&[proposal("claimed", earlier)], &[]), ready());
        assert_eq!(
            retry_with(&[proposal("open", earlier)], &[]),
            off(Why::Open)
        );
    }

    #[test]
    fn retry_counts_the_memory_entries_of_this_chat() {
        let entry =
            |state: &str, chat: Value| json!({"state": state, "chat": chat, "at_ms": ASKED + 1});
        for (entry, want) in [
            (entry("proposed", json!("c")), off(Why::Open)),
            (entry("saved", json!("c")), off(Why::CarriedOut)),
            (entry("proposed", json!("other")), ready()),
            (entry("saved", json!("other")), ready()),
            // A person added it.
            (entry("saved", Value::Null), ready()),
        ] {
            assert_eq!(
                retry_with(&[], std::slice::from_ref(&entry)),
                want,
                "{entry}"
            );
        }
    }

    #[test]
    fn retry_gives_the_most_important_reason() {
        let at = ASKED + 1;
        let all = ["open", "done", "claimed"].map(|state| proposal(state, at));
        let (messages, settled) = (exchange("failed"), Some(3));
        // In every order of the proposals.
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let [a, b, c] = order.map(|i| all[i].clone());
            let list = [a, b, c];
            let waits = retry("c", &messages, &list, &[], true, settled, false);
            assert_eq!(waits, off(Why::Waiting));
            assert_eq!(retry_with(&list, &[]), off(Why::Unknown));
            let known: Vec<Value> = list
                .into_iter()
                .filter(|p| p["state"] != "claimed")
                .collect();
            assert_eq!(retry_with(&known, &[]), off(Why::CarriedOut));
        }
    }

    #[test]
    fn retry_waits_until_everything_is_known() {
        let messages = exchange("failed");
        let of = |settled, busy| {
            let open = [proposal("open", ASKED)];
            retry("c", &messages, &open, &[], true, settled, busy)
        };
        assert_eq!(of(Some(3), true), Retry::Off(None), "busy");
        assert_eq!(of(None, false), Retry::Off(None), "memory not read");
        assert_eq!(of(Some(1), false), Retry::Off(None), "another reply");
    }

    /// A slow old answer must not show a decided proposal as open again.
    #[test]
    fn older_answer_is_dropped() {
        let mut order = Order::default();
        let (first, second, third) = (order.ask(), order.ask(), order.ask());
        assert!(order.store(second));
        assert!(!order.store(first));
        assert!(order.store(third));
        let on_its_way = order.ask();
        order.forget();
        assert!(!order.store(on_its_way));
        let next = order.ask();
        assert!(order.store(next));
    }

    #[test]
    fn writes_elsewhere_is_silent_until_the_new_chat_has_an_id() {
        let pending = |chat: &str| Pending {
            serial: 1,
            chat: chat.to_owned(),
            text: "Why?".to_owned(),
            images: vec![],
            after: 0,
            at_ms: 0.0,
        };
        assert!(!writes_elsewhere(Some("new"), "", Some(&pending(""))));
        assert!(!writes_elsewhere(Some("new"), "new", Some(&pending("new"))));
        assert!(!writes_elsewhere(None, "old", None));
        assert!(writes_elsewhere(Some("other"), "", None));
        assert!(writes_elsewhere(Some("other"), "old", None));
    }

    #[test]
    fn merged_replaces_the_message_that_was_being_written() {
        let m = |id: i64, text: &str| json!({"id": id, "text": text});
        let known = vec![m(1, "Why?"), m(2, "Bec")];
        let newer = vec![m(2, "Because"), m(3, "More")];
        assert_eq!(
            merged(known.clone(), newer),
            [m(1, "Why?"), m(2, "Because"), m(3, "More")]
        );
        assert_eq!(merged(known.clone(), vec![]), known);
    }

    #[test]
    fn put_back_loses_nothing_that_was_typed() {
        assert_eq!(put_back("Why?", ""), "Why?");
        assert_eq!(put_back("Why?", "And"), "Why?\nAnd");
    }

    #[test]
    fn why_blind_keeps_the_model_name_whole() {
        assert_eq!(
            why_blind("gpt-4.1 cannot see images. Nothing was sent."),
            "gpt-4.1 cannot see images."
        );
    }
}

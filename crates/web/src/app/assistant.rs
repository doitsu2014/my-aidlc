//! The Assistant: a chat on the Claude Code session that runs in Terminal view. Its proposals act
//! only after a person confirms them. Beside it: its memory, and how busy the machine is.

// Beside this file and not in a folder: the source checks in `src/monitor` read `src/app` file by file.
#[path = "assistant_composer.rs"]
mod composer;
#[path = "assistant_icon.rs"]
pub(super) mod icon;
#[path = "assistant_log.rs"]
mod log;
#[path = "assistant_notice.rs"]
mod notice;
#[path = "assistant_prompt.rs"]
mod prompt;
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
use notice::{NoticeCard, Opening, SessionLine};
use rail::{MemoryForm, Rail, Side};
use serde_json::{json, Value};

/// While Claude works, or a message is on its way.
const POLL: std::time::Duration = std::time::Duration::from_millis(700);
/// Otherwise: a message from the terminal, or the end of the session, shows without a reload.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);
/// After a memory read that failed.
const MEMORY_RETRY: std::time::Duration = std::time::Duration::from_secs(2);
const API: &str = "/api/assistant";

/// The state of the page.
#[derive(Clone, Copy)]
struct Chat {
    session: client::Session,
    view: RwSignal<View>,
    /// The chat that is shown; empty while there is none.
    id: RwSignal<String>,
    /// The newest answer of [`API`].
    page: RwSignal<Value>,
    /// The chat that `page` was asked about.
    of_chat: RwSignal<String>,
    /// Why the newest read failed.
    lost: RwSignal<Option<String>>,
    /// The session that the page saw last: the page follows it to another chat.
    followed: StoredValue<String>,
    /// The session that is being started for a press on this page.
    opening: RwSignal<Option<Opening>>,
    /// The session that a person is asked about before it is started.
    asked: RwSignal<Option<Opening>>,
    /// The history, without the message that came back.
    messages: RwSignal<Vec<Value>>,
    /// The message that Claude did not get. Its text is in the field again.
    returned: RwSignal<Option<Value>>,
    /// The messages whose text was put back into the field.
    given_back: StoredValue<Vec<i64>>,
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
    /// A message of which nobody knows whether the hub has it. Its text is in the field again.
    unsure: StoredValue<Option<Pending>>,
    /// The texts that this page sent, by the number of the message: the hub hides secrets in its own.
    originals: StoredValue<Vec<(i64, String)>>,
    log: NodeRef<leptos::html::Div>,
    /// Whether the end of the conversation is in view, so new text is followed.
    at_end: RwSignal<bool>,
    /// A card came while the person looked at an older part.
    new_card: RwSignal<bool>,
    /// How far the conversation was scrolled when it was last looked at.
    top: StoredValue<i32>,
}

/// A message on its way to the hub.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    /// Tells it from the next one.
    serial: u32,
    text: String,
    images: Vec<Added>,
    /// The messages that were there before it.
    known: Vec<i64>,
    /// By the clock of this browser; only shown.
    at_ms: f64,
}

impl Pending {
    /// Whether it is one of the hub's messages now.
    fn arrived(&self, messages: &[Value]) -> bool {
        self.found(messages).is_some()
    }

    /// Its number, once it is one of the hub's messages.
    fn found(&self, messages: &[Value]) -> Option<i64> {
        messages.iter().find_map(|m| {
            let id = m["id"].as_i64().filter(|id| !self.known.contains(id))?;
            // Without words the hub writes its own, and a secret it hides.
            let same = self.text.trim().is_empty()
                || m["masked"] == true
                || text(&m["text"]).trim() == self.text.trim();
            (m["role"] == "person" && m["from_terminal"] != true && same).then_some(id)
        })
    }
}

/// The numbers of all messages of a page, also of those that came back: the same text can be sent
/// again, and the old one must not count as the new one.
fn ids_of_messages(page: &Value) -> Vec<i64> {
    let all = rows_of(&page["messages"]);
    all.iter().filter_map(|m| m["id"].as_i64()).collect()
}

/// Whether the hub refused the message, so that Claude surely did not get it. A lost answer and an
/// error of the hub leave that open.
fn is_refused(e: &client::ApiError) -> bool {
    match e {
        client::ApiError::Unauthorized => true,
        client::ApiError::Status(status, _) => (400..500).contains(status),
        client::ApiError::Network => false,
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

impl Retry {
    /// With the text as the person wrote it: the message of the hub can have a part hidden.
    fn with_text(self, original: Option<String>) -> Retry {
        match (self, original) {
            (Retry::Ready { reply, images, .. }, Some(text)) => Retry::Ready {
                reply,
                text,
                images,
            },
            (Retry::Ready { .. }, None) => Retry::Off(Some(Why::Hidden)),
            (other, _) => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    /// The hub hides a secret of the message, and this page does not have it.
    Hidden,
    /// This page waits for the answer to a decision.
    Waiting,
    Unknown,
    CarriedOut,
    Open,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Why::Hidden => "Your message holds a secret that is hidden here, so it cannot be sent again as it was. Write it again.",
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

#[derive(Clone, Debug, PartialEq)]
struct Problem {
    text: String,
    /// The AI profile is the cause.
    profile: bool,
    /// The model is not known to see images.
    blind: Option<Blind>,
}

/// A message that was not sent because of its images.
#[derive(Clone, Debug, PartialEq)]
struct Blind {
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

/// The history, and the newest message of it that Claude did not get.
fn without_returned(messages: Vec<Value>) -> (Vec<Value>, Option<Value>) {
    let (mut returned, shown): (Vec<Value>, Vec<Value>) = messages
        .into_iter()
        .partition(|m| m["delivery"] == "not_sent");
    (shown, returned.pop())
}

/// The chat that the page moves to when the session changed: a reload, `/clear` in the terminal
/// and a new session lead to the chat of the session. A person who reads another chat stays there.
fn follows(shown: &str, before: &str, page: &Value) -> Option<String> {
    let session = page["session"].as_str().filter(|s| *s != shown)?;
    let runs = page["mode"].is_string();
    let is_listed = rows_of(&page["chats"]).iter().any(|c| c["id"] == session);
    let was_there = shown.is_empty() || shown == before;
    (runs && is_listed && was_there).then(|| session.to_owned())
}

/// The chat to open first: the one of the session, else the newest that is not read-only.
fn first_chat(page: &Value) -> String {
    let chats = rows_of(&page["chats"]);
    let session = chats.iter().find(|c| c["id"] == page["session"]);
    let newest = || chats.iter().find(|c| c["read_only"] != true);
    let first = session.or_else(newest);
    first.map(|c| text(&c["id"])).unwrap_or_default()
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
    fn new(view: RwSignal<View>) -> Chat {
        let images = RwSignal::new(Vec::<Added>::new());
        let there = Signal::derive(move || {
            images.with(|all| (all.len(), all.iter().map(|i| i.bytes).sum::<u64>()))
        });
        let done = Callback::new(move |image| images.update(|all| all.push(image)));
        Chat {
            session: use_session(),
            view,
            id: RwSignal::new(String::new()),
            page: RwSignal::new(Value::Null),
            of_chat: RwSignal::new(String::new()),
            lost: RwSignal::new(None),
            followed: StoredValue::default(),
            opening: RwSignal::new(None),
            asked: RwSignal::new(None),
            messages: RwSignal::new(vec![]),
            returned: RwSignal::new(None),
            given_back: StoredValue::default(),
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
            unsure: StoredValue::new(None),
            originals: StoredValue::default(),
            log: NodeRef::new(),
            at_end: RwSignal::new(true),
            new_card: RwSignal::new(false),
            top: StoredValue::new(0),
        }
    }

    /// Whether no chat is open.
    fn is_new(self) -> bool {
        self.id.with(String::is_empty)
    }

    fn is_loading(self) -> bool {
        self.page.with(Value::is_null)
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
        let none = if self.is_loading() {
            "Assistant"
        } else {
            "New chat"
        };
        title.unwrap_or_else(|| none.to_owned())
    }

    /// The chat whose session can be reopened; empty without one.
    fn last(self) -> String {
        self.page.with(first_chat)
    }

    /// Whether the running session is the one of the shown chat.
    fn is_session(self) -> bool {
        self.page
            .with(|p| self.id.with(|id| !id.is_empty() && p["session"] == *id))
    }

    /// Whether a session runs or starts, in this chat or in another one.
    fn runs(self) -> bool {
        self.page.with(|p| p["mode"].is_string())
    }

    /// Whether the newest answer is about the shown chat.
    fn is_read(self) -> bool {
        self.of_chat.with(|of| self.id.with(|id| of == id))
    }

    /// Why nobody can write here; empty when the chat is open.
    fn lock(self) -> String {
        self.page.with(|p| text(&p["lock"]["reason"]))
    }

    /// Whether a person can write here.
    fn is_open(self) -> bool {
        !self.is_loading()
            && self.is_read()
            && self.lock().is_empty()
            && self.page.with(|p| p["available"] != false)
    }

    /// Whether Claude works in this chat, or a message is on its way to the hub.
    fn is_busy(self) -> bool {
        self.pending.with(Option::is_some)
            || (self.is_session() && self.page.with(|p| p["busy"].is_string()))
    }

    /// Whether Claude waits for an answer that can only come from a person.
    fn has_prompt(self) -> bool {
        self.is_session() && self.page.with(|p| prompt::open_one(p).is_some())
    }

    fn open_terminal(self) {
        terminal::show_view(self.view, View::Terminal);
        next_tick(|| client::focus("terminal-view"));
    }

    /// Reads what is new in the chat. Whether the page now has this answer or a newer one.
    async fn read(self) -> bool {
        let Some(id) = self.id.try_get_untracked() else {
            return false;
        };
        let Some(number) = self.reads.try_update_value(Order::ask) else {
            return false;
        };
        let path = if id.is_empty() {
            API.to_owned()
        } else {
            format!("{API}?chat={id}")
        };
        let got = self.session.get(&path).await;
        // The page may be gone, or show another chat by now.
        if self.id.try_get_untracked().as_ref() != Some(&id) {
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
                self.lost.set(None);
                self.take(page);
                return true;
            }
            Err(client::ApiError::Status(404, _)) => self.show(String::new()),
            Err(e) => {
                let _ = self.lost.try_set(Some(e.to_string()));
            }
        }
        false
    }

    /// Shows a newer answer of the hub.
    fn take(self, page: Value) {
        let is_first = self.page.with_untracked(Value::is_null);
        let all = rows_of(&page["messages"]);
        let (shown, returned) = without_returned(all.clone());
        // In one go, so nothing shows twice or goes away for a moment.
        if self.messages.with_untracked(|m| *m != shown) {
            self.messages.set(shown);
        }
        if self.page.with_untracked(|p| *p != page) {
            self.page.set(page);
        }
        let found = |p: &Pending| p.found(&all).map(|id| (id, p.text.clone()));
        if let Some(sent) = self.pending.with_untracked(|p| p.as_ref().and_then(found)) {
            self.originals.update_value(|all| all.push(sent));
            self.pending.set(None);
        }
        if let Some(sent) = self.unsure.with_value(|p| p.as_ref().and_then(found)) {
            self.came_after_all(sent);
        }
        let id = self.id.get_untracked();
        if self.of_chat.with_untracked(|of| *of != id) {
            self.of_chat.set(id);
        }
        self.take_back(returned);
        let to = self.page.with_untracked(|p| {
            let before = self.followed.get_value();
            self.followed.set_value(text(&p["session"]));
            match is_first {
                // A reload goes on with the chat that was used last.
                true => Some(first_chat(p)).filter(|id| !id.is_empty()),
                false => self.id.with_untracked(|id| follows(id, &before, p)),
            }
        });
        if let Some(to) = to {
            self.show(to);
        }
    }

    /// The message of a lost answer is there. What the person did not change in the field goes away,
    /// so that it is not sent twice.
    fn came_after_all(self, sent: (i64, String)) {
        self.unsure.set_value(None);
        if self.draft.with_untracked(|d| *d == sent.1) {
            self.draft.set(String::new());
            self.images.set(vec![]);
        }
        self.problem.set(None);
        self.originals.update_value(|all| all.push(sent));
    }

    /// The text of a message as it was written; none when the hub hides a part of it and this page
    /// did not send it.
    fn original(self, message: &Value) -> Option<String> {
        if message["masked"] != true {
            return Some(text(&message["text"]));
        }
        let known = |all: &Vec<(i64, String)>| {
            let found = all.iter().rfind(|(id, _)| message["id"] == *id);
            found.map(|(_, text)| text.clone())
        };
        self.originals.with_value(known)
    }

    /// Puts a message that Claude did not get back into the field, once.
    fn take_back(self, message: Option<Value>) {
        if let Some((m, id)) = message.as_ref().and_then(|m| Some((m, m["id"].as_i64()?))) {
            if !self.given_back.with_value(|all| all.contains(&id)) {
                self.given_back.update_value(|all| all.push(id));
                if let Some(words) = self.original(m) {
                    self.draft.update(|d| *d = put_back(&words, d));
                }
                self.images
                    .update(|now| *now = [images_of(m), std::mem::take(now)].concat());
            }
        }
        if self.returned.with_untracked(|r| *r != message) {
            self.returned.set(message);
        }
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

    /// "New chat": asks first when that ends a session.
    fn start_new(self) {
        self.side.close();
        self.start_or_ask(Opening::New);
    }

    /// Starts a session, and asks first when another one runs.
    fn start_or_ask(self, which: Opening) {
        let (runs, is_session) = untrack(move || (self.runs(), self.is_session()));
        let ends_another = runs && (which == Opening::New || !is_session);
        // The same session goes on afterwards, but not what Claude does now.
        let works = self.page.with_untracked(terminal::work_of) != terminal::Work::Ready;
        if ends_another || (runs && works) {
            self.asked.set(Some(which));
        } else {
            self.start(which, runs);
        }
        next_tick(|| client::focus("chat-notice"));
    }

    /// Starts Claude Code for a new chat or for the history of one, in the terminal that is open
    /// or in a new one. With `end_running` the session that runs ends first: a person agreed.
    fn start(self, which: Opening, end_running: bool) {
        if self.opening.with_untracked(Option::is_some) {
            return;
        }
        self.asked.set(None);
        self.problem.set(None);
        self.opening.set(Some(which.clone()));
        spawn(async move {
            let started = self.open_and_start(&which, end_running).await;
            let is_here = self.id.try_get_untracked().is_some();
            if !is_here {
                return;
            }
            match started {
                Ok(()) if which == Opening::New => self.show(String::new()),
                Ok(()) => {}
                Err(e) => self.fail("Claude Code was not started", &e),
            }
            self.read().await;
            let _ = self.opening.try_set(None);
        });
    }

    async fn open_and_start(
        self,
        which: &Opening,
        end_running: bool,
    ) -> Result<(), client::ApiError> {
        let terminal = format!("{API}/terminal");
        let now = self.session.get(&terminal).await?;
        if now["state"] == "closed" {
            // Its frame tells the real size once somebody looks at it.
            let size = json!({"cols": 80, "rows": 24});
            self.session
                .send("POST", &format!("{terminal}/open"), &size)
                .await?;
        }
        let mut body = json!({});
        if let Opening::Reopen(chat) = which {
            body["chat"] = json!(chat);
        }
        if end_running {
            body["end_running"] = json!(true);
        }
        let started = self
            .session
            .send("POST", &format!("{terminal}/claude"), &body)
            .await;
        started.map(|_| ())
    }

    /// Shows another chat, or a new one.
    fn show(self, id: String) {
        self.reads.update_value(Order::forget);
        self.messages.set(vec![]);
        self.pending.set(None);
        self.returned.set(None);
        self.unsure.set_value(None);
        self.asked.set(None);
        self.settled.set(None);
        self.page.update(|p| {
            if !p.is_null() {
                p["proposals"] = json!([]);
            }
        });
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
        let _ = self.problem.try_set(Some(Problem {
            text: why_blind(&e.to_string()),
            profile: false,
            blind: Some(Blind { text }),
        }));
    }

    /// Sends the text of a message that was not sent, without images.
    fn send_text_only(self, blind: Blind) {
        let text = blind.text.clone();
        let text = text.unwrap_or_else(|| self.draft.get_untracked());
        if text.trim().is_empty() || !self.can_send() {
            return;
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
        let (busy, settled) = (self.is_busy() || !self.is_open(), self.settled.get());
        self.id.with(|id| {
            let deciding = self.deciding.with(|all| all.iter().any(|(c, _)| c == id));
            let proposals = self.page.with(|p| rows_of(&p["proposals"]));
            self.messages.with(|messages| {
                let asked = messages.iter().rfind(|m| m["role"] == "person");
                let original = asked.and_then(|m| self.original(m));
                self.memory.with(|memory| {
                    retry(id, messages, &proposals, memory, deciding, settled, busy)
                        .with_text(original)
                })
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

    /// Whether a message can go out now. Claude may work: then the message waits.
    fn can_send(self) -> bool {
        untrack(move || self.is_open() && !self.has_prompt() && self.pending.with(Option::is_none))
    }

    /// Sends the draft. It comes back when the hub refuses it.
    fn send(self) {
        let message = self.draft.get_untracked();
        let empty = message.trim().is_empty() && self.images.with_untracked(Vec::is_empty);
        // An image that is still being added belongs to this message.
        if empty || !self.can_send() || self.picker.adding.get_untracked() {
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
        self.unsure.set_value(None);
        self.to_end();
        let known = self.page.with_untracked(ids_of_messages);
        let pending = Pending {
            serial,
            text: message.clone(),
            images: images.clone(),
            known,
            at_ms: client::now_ms(),
        };
        self.pending.set(Some(pending.clone()));
        spawn(async move {
            let sent = self
                .session
                .send("POST", &format!("{API}/messages"), &body)
                .await;
            // Not when it arrived already, or another chat is shown by now.
            let waits = self.is_pending(serial);
            match sent {
                Ok(_) => {
                    // The hub has it: it is in the next answer.
                    if self.read().await && self.is_pending(serial) {
                        self.pending.set(None);
                    }
                    return;
                }
                Err(e) if !is_refused(&e) => {
                    self.look_for(pending, left_out, from, &chat).await;
                    return;
                }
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
                            self.fail("Not sent. Your message is still here", &e);
                        }
                        // The message is in the chat already.
                        Source::Reply => self.fail("Not sent", &e),
                    }
                }
            }
            self.read().await;
        });
    }

    /// The answer about a message was lost, so nobody knows whether Claude got it. It is looked for
    /// in the chat before anything is said, because a message that is sent again runs twice.
    async fn look_for(self, sent: Pending, left_out: Vec<Added>, from: Source, chat: &str) {
        self.read().await;
        let Some(now) = self.id.try_get_untracked() else {
            return;
        };
        // A first message gives the chat its id; the page has moved there.
        if chat.is_empty() && !now.is_empty() {
            self.read().await;
        } else if now != chat {
            return;
        }
        self.pending.set(None);
        let shown = self.messages.with_untracked(|m| sent.found(m));
        let found = shown.or_else(|| {
            let returned = self.returned.get_untracked();
            sent.found(returned.as_slice())
        });
        if let Some(id) = found {
            self.originals.update_value(|all| all.push((id, sent.text)));
            return;
        }
        let words = match from {
            Source::Field => "It is not known whether your message was sent, because the answer of the hub was lost. Look in the chat first: if you send it again, Claude may do it twice.",
            Source::Reply => "It is not known whether the message was sent again, because the answer of the hub was lost. Look in the chat first.",
        };
        self.problem.set(Some(Problem {
            text: words.to_owned(),
            profile: false,
            blind: None,
        }));
        if from == Source::Field {
            self.draft.update(|d| *d = put_back(&sent.text, d));
            self.images
                .update(|now| *now = [sent.images.clone(), left_out, std::mem::take(now)].concat());
            self.unsure.set_value(Some(sent));
        }
    }

    fn is_pending(self, serial: u32) -> bool {
        let is = |p: &Option<Pending>| p.as_ref().is_some_and(|p| p.serial == serial);
        self.pending.try_with_untracked(is) == Some(true)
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
    let view = RwSignal::new(View::Chat);
    let chat = Chat::new(view);
    Effect::new(move |_| {
        view.set(terminal::view_of_address());
        spawn(async move {
            chat.read_memory().await;
            chat.read().await;
        });
    });
    follow_session(chat);
    focus_when_open(chat);
    settle(chat);
    let is_terminal = move || view.get() == View::Terminal;
    let terminal = move || {
        ui! {
            <TerminalView last=Signal::derive(move || chat.last())
                work=Signal::derive(move || chat.page.with(terminal::work_of))
                open_chat=move |()| terminal::show_view(view, View::Chat)/>
        }
    };
    let side_open = move || chat.side.open.get().then_some("");
    ui! {
        <main id="view-assistant">
            <PageBar title="Assistant" beside=move || ui! { <ViewSwitch view/> }/>
            <Show when=is_terminal>{terminal}</Show>
            <div class="assistant" data-open=side_open hidden=is_terminal>
                <Rail chat/>
                <section class="chat" aria-label="Chat">
                    <ChatHeader chat/>
                    <SessionLine chat/>
                    <Log chat/>
                    <ReplyStatus chat/>
                    <div class="chat-foot">
                        <ToLatest chat/>
                        <div class="chat-composer">
                            <ProblemNote chat id="assistant-problem"/>
                            <NoticeCard chat/>
                            <NotSent chat/>
                            <Composer chat/>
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
    next_tick(|| {
        client::focus("assistant-text");
        // A locked field takes no focus; the notice above it says what to do.
        if client::focused() != "assistant-text" {
            client::focus("chat-notice");
        }
    });
}

/// Reads the chat again and again: often while Claude works, and else now and then, because a person
/// can write in the terminal, and Claude Code can end there.
fn follow_session(chat: Chat) {
    let pace = Memo::new(move |_| {
        let is_soon = chat.is_busy() || chat.opening.with(Option::is_some);
        if is_soon {
            POLL
        } else {
            LOOK
        }
    });
    let reading = StoredValue::new(false);
    Effect::new(move |_| {
        let look = move || {
            if page_hidden() || reading.get_value() {
                return;
            }
            reading.set_value(true);
            spawn(async move {
                chat.read().await;
                let _ = reading.try_set_value(false);
            });
        };
        if let Ok(h) = set_interval_with_handle(look, pace.get()) {
            on_cleanup(move || h.clear());
        }
    });
}

/// When the chat opens for a person who waited at the notice, the message field is next.
fn focus_when_open(chat: Chat) {
    let is_open = Memo::new(move |_| (!chat.is_loading()).then(|| chat.is_open()));
    Effect::new(move |before: Option<Option<bool>>| {
        let now = is_open.get();
        let waited = ["", "chat-notice"].contains(&client::focused().as_str());
        let shows = chat.view.get_untracked() == View::Chat;
        if before == Some(Some(false)) && now == Some(true) && waited && shows {
            focus_field();
        }
        now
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
    // The hub refuses it as long as the session runs.
    let in_use = move || chat.is_session() && chat.runs();
    let delete = move || {
        let title = move || match in_use() {
            true => "Delete chat: possible when its session has ended",
            false => "Delete chat",
        };
        ui! {
            <button type="button" id="chat-delete" class="btn btn-ghost" aria-label="Delete chat" title=title disabled=in_use
                on:click=move |_| chat.dialog.set(Some(Dialog::DeleteChat))>{icon(Icon::Bin)}</button>
        }
    };
    ui! {
        <div class="chat-hd">
            <button type="button" id="chat-list-open" class="btn phone-only" aria-label="Chats" title="Chats"
                on:click=move |_| chat.side.show_chats(false)>{icon(Icon::Chats)}</button>
            <h2 title=move || chat.title()>{move || chat.title()}</h2>
            <button type="button" id="chat-new" class="btn" aria-label="New chat" title="New chat" disabled=move || !notice::can_start_new(chat) on:click=move |_| chat.start_new()>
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

    /// AC12: "Try again" sends the images of the message with it, also those of one without text.
    #[test]
    fn retry_passes_the_images_on() {
        let image = |id: &str, name: &str| json!({"id": id, "name": name, "bytes": 5});
        for asked in ["Make a task", ""] {
            let mut messages = exchange("failed");
            messages[1]["text"] = json!(asked);
            messages[1]["images"] = json!([image("i1", "a.png"), image("i2", "b.png")]);
            // Those of the reply are not sent.
            messages[2]["images"] = json!([image("i3", "c.png")]);

            let got = retry("c", &messages, &[], &[], false, Some(3), false);

            let Retry::Ready { text, images, .. } = got else {
                panic!("it can be sent again");
            };
            assert_eq!(text, asked);
            let sent: Vec<_> = images.iter().map(|i| (&*i.id, &*i.name)).collect();
            assert_eq!(sent, [("i1", "a.png"), ("i2", "b.png")]);
        }
    }

    /// The hub hides the secret, so only the text that this page sent may go out again.
    #[test]
    fn retry_of_a_hidden_text_needs_the_original() {
        let original = Some("Use key sk-1234".to_owned());
        let Retry::Ready { text, reply, .. } = ready().with_text(original) else {
            panic!("it can be sent again");
        };
        assert_eq!((text.as_str(), reply), ("Use key sk-1234", 3));
        assert_eq!(ready().with_text(None), off(Why::Hidden));
        assert_eq!(off(Why::Open).with_text(None), off(Why::Open));
    }

    /// R4: "Not sent" only when it is sure.
    #[test]
    fn message_is_refused_only_when_the_hub_says_so() {
        use client::ApiError;
        for status in [400, 403, 404, 409] {
            assert!(is_refused(&ApiError::Status(status, json!({}))), "{status}");
        }
        assert!(is_refused(&ApiError::Unauthorized));
        for status in [500, 502, 503] {
            assert!(
                !is_refused(&ApiError::Status(status, json!({}))),
                "{status}"
            );
        }
        assert!(!is_refused(&ApiError::Network));
    }

    #[test]
    fn message_that_came_back_is_not_found_for_the_next_one_with_its_text() {
        let back = json!({"id": 5, "role": "person", "text": "Hi", "delivery": "not_sent"});
        let page = json!({"messages": [back]});
        let pending = Pending {
            serial: 2,
            text: "Hi".to_owned(),
            images: vec![],
            known: ids_of_messages(&page),
            at_ms: 0.0,
        };
        assert_eq!(pending.found(&rows_of(&page["messages"])), None);
    }

    #[test]
    fn pending_message_is_found_by_its_text_or_its_hidden_secret() {
        let pending = Pending {
            serial: 1,
            text: "Hi ".to_owned(),
            images: vec![],
            known: vec![1],
            at_ms: 0.0,
        };
        let row = |id: i64, more: Value| {
            let mut row = json!({"id": id, "role": "person", "text": "Hi"});
            for (name, value) in more.as_object().unwrap() {
                row[name] = value.clone();
            }
            row
        };
        let found = |row: Value| pending.found(&[row]);
        assert_eq!(found(row(2, json!({}))), Some(2));
        assert_eq!(
            found(row(2, json!({"text": "...abcd", "masked": true}))),
            Some(2)
        );
        assert_eq!(found(row(2, json!({"text": "Another"}))), None);
        assert_eq!(found(row(1, json!({}))), None, "it was there before");
        assert_eq!(found(row(2, json!({"from_terminal": true}))), None);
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
    fn page_follows_the_session_unless_another_chat_is_read() {
        let page = |mode: Value| json!({"session": "new", "mode": mode, "chats": [{"id": "new"}, {"id": "old"}]});
        let runs = page(json!("manual"));
        let to_new = Some("new".to_owned());
        assert_eq!(follows("", "", &runs), to_new, "nothing is shown yet");
        assert_eq!(
            follows("old", "old", &runs),
            to_new,
            "/clear in the terminal"
        );
        assert_eq!(follows("other", "old", &runs), None, "another chat is read");
        assert_eq!(follows("new", "new", &runs), None, "it is there");
        assert_eq!(follows("", "", &page(Value::Null)), None, "it has ended");
        let unlisted = json!({"session": "new", "mode": "manual", "chats": []});
        assert_eq!(follows("", "", &unlisted), None, "it has no chat yet");
    }

    #[test]
    fn first_chat_is_the_one_of_the_session_and_never_a_read_only_one() {
        let old = json!({"id": "old", "read_only": true});
        let (a, b) = (json!({"id": "a", "read_only": false}), json!({"id": "b"}));
        let of =
            |session: Value, chats: Value| first_chat(&json!({"session": session, "chats": chats}));
        assert_eq!(of(json!("b"), json!([old, a, b])), "b");
        assert_eq!(of(Value::Null, json!([old, a, b])), "a");
        assert_eq!(of(Value::Null, json!([old])), "");
    }

    #[test]
    fn message_that_came_back_is_not_in_the_history() {
        let sent = json!({"id": 1, "delivery": "delivered"});
        let back = json!({"id": 2, "delivery": "not_sent", "text": "Why?"});
        let got = without_returned(vec![sent.clone(), back.clone()]);
        assert_eq!(got, (vec![sent], Some(back)));
    }

    #[test]
    fn box_with_new_text_keeps_it_when_a_message_comes_back() {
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

//! The conversation: messages, proposals and unsaved memory entries, in the order they came.

use super::host_card::HostCard;
use super::icon::{icon, Icon};
use super::rail::Time;
use super::{images_of, Chat, Pending, Retry};
use crate::app::client::{self, overlay_open, CopyButton, NavLink};
use crate::app::format::short_time;
use crate::app::images::{Added, Thumbs};
use crate::app::logo::Logo;
use crate::app::markdown::MarkdownDoc;
use crate::app::palette::next_tick;
use crate::app::settings::{rows_of, text};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::{json, Value};

/// One thing in the conversation, in the order it came.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Entry {
    Message(i64),
    Action(i64),
    Memory(i64),
    /// The message that is being sent, by its serial number, and the reply to it.
    Pending(u32),
    Thinking(u32),
}

/// The messages, proposals and unsaved memory entries of `chat`, oldest first.
fn entries(chat: &str, messages: &[Value], proposals: &[Value], memory: &[Value]) -> Vec<Entry> {
    let id = |v: &Value| v["id"].as_i64().unwrap_or_default();
    let at = |v: &Value| v["at_ms"].as_i64().unwrap_or_default();
    let unsaved = memory
        .iter()
        .filter(|m| m["state"] == "proposed" && m["chat"] == chat);
    let mut all: Vec<(i64, u8, Entry)> = Vec::new();
    all.extend(messages.iter().map(|m| (at(m), 0, Entry::Message(id(m)))));
    all.extend(proposals.iter().map(|p| (at(p), 1, Entry::Action(id(p)))));
    all.extend(unsaved.map(|m| (at(m), 1, Entry::Memory(id(m)))));
    // Stable: a question and its answer have the same time.
    all.sort_by_key(|(at, kind, _)| (*at, *kind));
    all.into_iter().map(|(_, _, entry)| entry).collect()
}

/// `entries` with the message that is being sent at the end, until it is one of `messages`.
fn with_pending(
    mut entries: Vec<Entry>,
    messages: &[Value],
    pending: Option<&Pending>,
) -> Vec<Entry> {
    if let Some(p) = pending.filter(|p| !p.arrived(messages)) {
        entries.extend([Entry::Pending(p.serial), Entry::Thinking(p.serial)]);
    }
    entries
}

/// What the card of a proposal says: its heading and the label of its button.
fn action_words(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "create_task" => ("Create a task", "Create task"),
        "edit_task" => ("Change a task", "Change task"),
        "start" => ("Start an intent", "Start intent"),
        "run" => ("Run an intent", "Run intent"),
        "retry" => ("Retry an intent", "Retry intent"),
        "pause" => ("Pause an intent", "Pause intent"),
        "answer" => ("Answer an intent", "Send answer"),
        "approve" => ("Approve a stage", "Approve"),
        "reject" => ("Send a stage back", "Send back"),
        "go_back" => ("Go back to an earlier stage", "Go back"),
        _ => ("Unknown proposal", "Confirm"),
    }
}

/// Every field of the stored action with its full text; a field that is not named is shown too.
fn action_fields(action: &Value) -> Vec<(String, String)> {
    const NAMES: [(&str, &str); 11] = [
        ("task", "Task"),
        ("intent", "Intent"),
        ("stage", "Stage"),
        ("to", "Back to"),
        ("title", "Title"),
        ("type", "Type"),
        ("repo_hints", "Repos"),
        ("description", "Description"),
        ("answers", "Answers"),
        ("note", "Note"),
        ("reason", "Reason"),
    ];
    let shown = |v: &Value| {
        let words = match v {
            Value::Array(all) => all.iter().map(text).collect::<Vec<_>>().join(", "),
            // Answers: one line per question, its choices then its text.
            Value::Object(answers) => answers
                .iter()
                .map(|(q, a)| {
                    let mut parts: Vec<String> = a["choices"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(text)
                        .collect();
                    parts.extend(a["text"].as_str().map(str::to_owned));
                    format!("{q}: {}", parts.join("; "))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            other => text(other),
        };
        if words.is_empty() {
            "(empty)".to_owned()
        } else {
            words
        }
    };
    let named = NAMES
        .iter()
        .filter_map(|(key, name)| Some(((*name).to_owned(), shown(action.get(key)?))));
    let other = action.as_object().into_iter().flatten();
    let other = other
        .filter(|(key, _)| *key != "kind" && !NAMES.iter().any(|(name, _)| name == key))
        .map(|(key, v)| (key.clone(), shown(v)));
    named.chain(other).collect()
}

/// What happened with a proposal, for the person.
fn action_state(proposal: &Value) -> String {
    match proposal["state"].as_str().unwrap_or_default() {
        "open" => {
            "Nothing changes until you confirm. Expires 15 minutes after it was proposed.".into()
        }
        "expired" => "Expired after 15 minutes. Nothing changed; ask for it again.".into(),
        "dismissed" => "Dismissed. Nothing changed.".into(),
        "done" => "Done. Confirmed by a person, through the Assistant.".into(),
        "failed" => format!("Not done: {}", text(&proposal["error"])),
        _ => {
            "Result unknown: the hub stopped while it ran. Look at the board before you ask again."
                .into()
        }
    }
}

/// How the card of a proposal looks: each state has its own word, icon and frame.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    pub(super) word: String,
    pub(super) icon: Icon,
    /// Class of the badge.
    pub(super) tone: &'static str,
    /// Class of the card.
    pub(super) frame: &'static str,
}

fn card_look(state: &str) -> Look {
    let (word, icon, tone, frame) = match state {
        "open" => ("Needs your decision", Icon::Ask, "warn", "open"),
        "done" => ("Done", Icon::Check, "ok", "done"),
        "dismissed" => ("Dismissed", Icon::Minus, "", "dismissed"),
        "expired" => ("Expired", Icon::Clock, "", "expired"),
        "failed" => ("Not done", Icon::Cross, "err", "failed"),
        // `claimed`, and any state this page does not know.
        _ => ("Result unknown", Icon::Warning, "warn", "unknown"),
    };
    Look {
        word: word.to_owned(),
        icon,
        tone,
        frame,
    }
}

/// Where to look whether a proposal with an unknown result happened: what it was about, or the
/// board when that is a new task.
fn unknown_link(action: &Value) -> (String, String) {
    let place = match action["kind"].as_str() {
        Some("edit_task" | "start") => "task",
        Some("run" | "retry" | "pause" | "answer" | "approve" | "reject" | "go_back") => "intent",
        _ => "",
    };
    match action[place].as_str().filter(|id| !id.is_empty()) {
        Some(id) => (format!("/board/{place}/{id}"), format!("Open {id}")),
        None => ("/board".to_owned(), "Open the board".to_owned()),
    }
}

/// The page of the task or intent a proposal was about, once it is done.
fn result_link(proposal: &Value) -> Option<(String, String)> {
    let id = proposal["result"].as_str()?;
    let kind = proposal["action"]["kind"].as_str()?;
    let place = match kind {
        "create_task" | "edit_task" => "task",
        _ => "intent",
    };
    Some((format!("/board/{place}/{id}"), format!("Open {id}")))
}

/// The intents a reply names by their page, each once: a gate is decided there.
fn named_intents(reply: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for rest in reply.split("/board/intent/").skip(1) {
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
            .collect();
        if !id.is_empty() && !found.contains(&id) {
            found.push(id);
        }
    }
    found
}

/// What a failed reply said, and why it failed: the hub stores the reason as the last paragraph.
fn split_reason(words: &str) -> (&str, &str) {
    let words = words.trim();
    let (said, why) = words.rsplit_once("\n\n").unwrap_or(("", words));
    (said.trim_end(), why)
}

/// The example prompts of a new chat: what the button says, and the text it puts in the field.
const PROMPTS: [(&str, &str); 4] = [
    ("What waits for me?", "What waits for me?"),
    ("Why is an intent blocked?", "Why is an intent blocked?"),
    (
        "What went wrong in the last failed run?",
        "What went wrong in the last failed run?",
    ),
    ("Make a task for…", "Make a task for: "),
];

/// The draft with an example prompt on a line of its own after what was typed.
pub(super) fn with_prompt(draft: &str, prompt: &str) -> String {
    match draft {
        "" => prompt.to_owned(),
        typed => format!("{typed}\n{prompt}"),
    }
}

/// The conversation. New text is announced when the reply is complete, not at every word.
#[component]
pub(super) fn Log(chat: Chat) -> impl IntoView {
    let shown = Memo::new(move |_| {
        chat.id.with(|id| {
            chat.messages.with(|messages| {
                chat.memory.with(|memory| {
                    let proposals = chat.page.with(|p| rows_of(&p["proposals"]));
                    let known = entries(id, messages, &proposals, memory);
                    chat.pending
                        .with(|p| with_pending(known, messages, p.as_ref()))
                })
            })
        })
    });
    focus_new_card(chat, shown);
    Effect::new(move |_| {
        // All that changes its height or the height of its window.
        shown.track();
        chat.messages.track();
        chat.memory.track();
        chat.page.track();
        chat.draft.track();
        chat.problem.track();
        chat.images.track();
        chat.side.open.track();
        next_tick(move || chat.follow_log());
    });
    // An error ends it: the page may never know more.
    let reading = move || {
        let waits = !chat.is_new() || chat.page.with(Value::is_null);
        shown.with(Vec::is_empty) && waits && chat.problem.with(Option::is_none)
    };
    let welcome = move || shown.with(Vec::is_empty) && chat.is_new() && !reading();
    let row = move |entry: Entry| match entry {
        Entry::Message(id) => ui! { <Message chat id/> }.into_any(),
        Entry::Action(id) if is_host_command(chat, id) => ui! { <HostCard chat id/> }.into_any(),
        Entry::Action(id) => ui! { <ActionCard chat id/> }.into_any(),
        Entry::Memory(id) => ui! { <MemoryCard chat id/> }.into_any(),
        Entry::Pending(_) => ui! { <PendingMessage chat/> }.into_any(),
        Entry::Thinking(_) => ui! { <Thinking chat/> }.into_any(),
    };
    ui! {
        <div class="chat-log" role="log" aria-label="Conversation" tabindex="0" node_ref=chat.log aria-busy=move || chat.is_busy().to_string()
            on:scroll=move |_| chat.scrolled()>
            <Show when=reading><p class="chat-col m-0 text-sm text-muted">"Reading…"</p></Show>
            <Show when=welcome><Welcome chat/></Show>
            <div class="chat-col"><For each=move || shown.get() key=Entry::clone children=row/></div>
        </div>
    }
    .into_any()
}

fn is_host_command(chat: Chat, id: i64) -> bool {
    let proposals = chat.page.with_untracked(|p| rows_of(&p["proposals"]));
    row(&proposals, id)["action"]["kind"] == "host_command"
}

/// A new chat: what the Assistant does, and questions to start with.
#[component]
fn Welcome(chat: Chat) -> impl IntoView {
    let available = move || chat.page.with(|p| p["available"] != false);
    let prompts = move || {
        let all = PROMPTS.map(|(label, prompt)| {
            let fill = move |_| {
                chat.draft.update(|d| *d = with_prompt(d, prompt));
                next_tick(|| client::focus("assistant-text"));
            };
            ui! { <button type="button" class="chat-prompt" on:click=fill>{icon(Icon::Chats)}<span>{label}</span></button> }
        });
        ui! { <div class="chat-prompts">{all.collect_view()}</div> }
    };
    ui! {
        <div class="chat-welcome">
            <Logo/>
            <h3>"What do you want to know about this hub?"</h3>
            <p>"Ask why an intent is blocked, what waits for you, or ask for a task. The Assistant reads this hub and proposes changes; you confirm each one. It cannot decide gates, merge, delete or change settings."</p>
            <Show when=available>{prompts}</Show>
        </div>
    }
    .into_any()
}

/// Leads to the end of the conversation while the person looks at an older part.
#[component]
pub(super) fn ToLatest(chat: Chat) -> impl IntoView {
    let words = move || match chat.new_card.get() {
        true => "New proposal",
        false => "Newest message",
    };
    let go = move |_| {
        chat.jump_to_end();
        // The button goes away.
        if let Some(log) = chat.log.get_untracked() {
            let _ = log.focus();
        }
    };
    ui! {
        <Show when=move || !chat.at_end.get()>
            <button type="button" id="log-latest" class="btn btn-sm chat-latest" on:click=go>{icon(Icon::Down)}{words}</button>
        </Show>
    }
    .into_any()
}

/// Says to a screen reader when a reply starts and how it ends, if that happens while the page is
/// open.
#[component]
pub(super) fn ReplyStatus(chat: Chat) -> impl IntoView {
    let now = Memo::new(move |_| {
        let sent = chat.pending.with(Option::is_some);
        let newest = chat.messages.with(|m| {
            let reply = m.last().filter(|m| m["role"] == "assistant")?;
            Some((reply["id"].as_i64()?, text(&reply["state"])))
        });
        (sent, newest)
    });
    let words = RwSignal::new("");
    Effect::new(move |before: Option<(String, Heard)>| {
        let (sent, newest) = now.get();
        let id = chat.id.get();
        // A new chat that gets its id is the same chat.
        let before = before
            .filter(|(old, _)| *old == id || (old.is_empty() && sent))
            .map(|(_, heard)| heard);
        let (heard, said) = hear(before, sent, newest);
        if let Some(said) = said {
            words.set(said);
        }
        (id, heard)
    });
    ui! { <p class="sr-only" role="status">{words}</p> }.into_any()
}

/// What `ReplyStatus` knows about the shown chat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Heard {
    writes: bool,
    /// The newest reply that ended.
    ended: Option<i64>,
}

/// What is known now, and what to say about the change; nothing about a chat that was just opened.
fn hear(
    before: Option<Heard>,
    sent: bool,
    newest: Option<(i64, String)>,
) -> (Heard, Option<&'static str>) {
    let known = before.unwrap_or_default();
    let writing = newest.as_ref().is_some_and(|(_, state)| state == "writing");
    if sent || writing {
        let said = (before.is_some() && !known.writes).then_some("The Assistant is writing.");
        let heard = Heard {
            writes: true,
            ..known
        };
        return (heard, said);
    }
    let ended = newest.as_ref().map(|(id, _)| *id);
    let said =
        newest
            .filter(|_| known.writes && ended != known.ended)
            .map(|(_, state)| match state.as_str() {
                "failed" => "The reply failed.",
                "interrupted" => "The reply was stopped.",
                _ => "The reply is complete.",
            });
    let heard = Heard {
        writes: false,
        ended,
    };
    (heard, said)
}

/// Moves the focus to a proposal that is new in the open chat, but never away from a person who
/// types or has a dialog open.
fn focus_new_card(chat: Chat, shown: Memo<Vec<Entry>>) {
    Effect::new(move |before: Option<(String, Vec<Entry>)>| {
        let id = chat.id.get_untracked();
        let cards: Vec<Entry> = shown.with(|all| {
            let is_card = |e: &&Entry| matches!(e, Entry::Action(_) | Entry::Memory(_));
            let cards = all.iter().filter(is_card);
            cards.cloned().collect()
        });
        // The first messages of a chat that was opened are not new.
        let same_chat = before.as_ref().is_some_and(|(b, _)| *b == id);
        let new = cards
            .iter()
            .rfind(|c| before.as_ref().is_some_and(|(_, known)| !known.contains(c)));
        let writes = chat.draft.with_untracked(|d| !d.trim().is_empty());
        let new = new.filter(|_| same_chat);
        // Focus scrolls, and nothing may move the view of a person who reads an older part.
        if new.is_some() && !chat.at_end.get_untracked() {
            chat.new_card.set(true);
        } else if let Some(card) = new.filter(|_| !writes && !overlay_open()) {
            let target = card_id(card);
            next_tick(move || client::focus(&target));
        }
        (id, cards)
    });
}

fn card_id(entry: &Entry) -> String {
    match entry {
        Entry::Message(id) => format!("message-{id}"),
        Entry::Action(id) => format!("proposal-{id}"),
        Entry::Memory(id) => format!("fact-{id}"),
        Entry::Pending(serial) => format!("pending-{serial}"),
        Entry::Thinking(serial) => format!("thinking-{serial}"),
    }
}

/// The row with this id, or null when it is gone.
pub(super) fn row(rows: &[Value], id: i64) -> Value {
    let found = rows.iter().find(|r| r["id"] == id);
    found.cloned().unwrap_or_default()
}

/// Who wrote a message and when.
fn who(name: &'static str, at: Signal<f64>) -> impl IntoView {
    ui! { <div class="msg-who"><b>{name}</b>" "<Time at/></div> }
}

/// The name of a message for a screen reader.
fn spoken(name: &'static str, at: Signal<f64>) -> impl Fn() -> String + Send + Sync + 'static {
    move || {
        let time = short_time(at.get(), client::now_ms(), client::tz_offset_min());
        format!("{name}, {time}")
    }
}

fn person(at: Signal<f64>, images: Vec<Added>, words: impl IntoView + 'static) -> AnyView {
    let images = (!images.is_empty()).then(|| ui! { <Thumbs images/> });
    ui! {
        <article class="msg msg-me" aria-label=spoken("You", at)>
            {who("You", at)}
            <div class="msg-body">{images}{words}</div>
        </article>
    }
    .into_any()
}

fn reply(at: Signal<f64>, body: impl IntoView + 'static) -> AnyView {
    ui! {
        <article class="msg" aria-label=spoken("Assistant", at)>
            <span class="msg-logo"><Logo/></span>
            {who("Assistant", at)}
            <div class="msg-body">{body}</div>
        </article>
    }
    .into_any()
}

/// The person's message until the hub has it.
#[component]
fn PendingMessage(chat: Chat) -> impl IntoView {
    // Its text stays the same; the last one is kept while the row goes away.
    let sent = chat.pending.with_untracked(|p| {
        p.as_ref()
            .map(|p| (p.images.clone(), p.text.trim().to_owned()))
    });
    let (images, words) = sent.unwrap_or_default();
    person(sent_at(chat), images, words)
}

#[component]
fn Thinking(chat: Chat) -> impl IntoView {
    reply(sent_at(chat), live("Thinking…"))
}

/// When the message that is being sent was sent, by the clock of this browser.
fn sent_at(chat: Chat) -> Signal<f64> {
    let at = chat.pending.with_untracked(|p| p.as_ref().map(|p| p.at_ms));
    Signal::stored(at.unwrap_or_default())
}

/// A sign that something is being done.
fn live(words: &'static str) -> impl IntoView {
    ui! { <p class="chat-live"><span class="chat-dots" aria-hidden="true"><i></i><i></i><i></i></span>{words}</p> }
}

#[component]
fn Message(chat: Chat, id: i64) -> impl IntoView {
    let message = Memo::new(move |_| chat.messages.with(|m| row(m, id)));
    let at = Signal::derive(move || message.with(|m| m["at_ms"].as_f64().unwrap_or_default()));
    let words = Memo::new(move |_| message.with(|m| text(&m["text"])));
    if message.with_untracked(|m| m["role"] == "person") {
        let images = message.with_untracked(images_of);
        return person(at, images, move || words.get());
    }
    let state = Memo::new(move |_| message.with(|m| text(&m["state"])));
    let is = move |wanted: &'static str| state.with(|s| s == wanted);
    // Apart from the text, so that the text and the moving dots are not drawn again together.
    let doc = move || {
        let said = match is("failed") {
            true => words.with(|w| split_reason(w).0.to_owned()),
            false => words.get(),
        };
        (!said.is_empty()).then(|| ui! { <MarkdownDoc text=said copy=is("done")/> })
    };
    let links = move || {
        let named = words.with(|w| named_intents(w)).into_iter();
        let links = named
            .map(|id| ui! { <NavLink class="btn btn-sm" href=format!("/board/intent/{id}")>{format!("Open {id}")}</NavLink> })
            .collect_view();
        ui! { <div class="acts">{links}</div> }
    };
    let empty = Memo::new(move |_| words.with(String::is_empty));
    let writes = move || {
        is("writing").then(|| match empty.get() {
            true => live("Thinking…"),
            false => live("Writing…"),
        })
    };
    let copy = move || {
        ui! { <div class="msg-tools"><CopyButton label="Copy reply" text=words.get()/></div> }
    };
    let failed = move || {
        ui! {
            <div class="msg-end msg-failed">
                <span class="badge plain err">{icon(Icon::Cross)}"This reply failed."</span>
                <span>{move || words.with(|w| split_reason(w).1.to_owned())}</span>
                <TryAgain chat reply=id/>
            </div>
        }
    };
    let stopped = move || {
        ui! { <div class="msg-end"><span class="badge plain">{icon(Icon::Stop)}"Stopped before the end."</span><TryAgain chat reply=id/></div> }
    };
    let body = ui! {
        {doc}
        {links}
        {writes}
        <Show when=move || is("failed")>{failed}</Show>
        <Show when=move || is("interrupted")>{stopped}</Show>
        <Show when=move || is("done")>{copy}</Show>
    };
    reply(at, body)
}

/// Sends the question of this reply again, while it is the newest one and nothing can happen twice.
#[component]
fn TryAgain(chat: Chat, reply: i64) -> impl IntoView {
    let newest = Memo::new(move |_| {
        let last = chat.messages.with(|m| m.last().map(|m| m["id"] == reply));
        last == Some(true)
    });
    let retry = Memo::new(move |_| match newest.get() {
        true => chat.retry(),
        false => Retry::None,
    });
    let off = move || chat.retrying.get() || retry.with(|r| !matches!(r, Retry::Ready { .. }));
    let why = move || match retry.get() {
        Retry::Off(Some(why)) => why.words(),
        _ => "",
    };
    let again = move |_| {
        chat.try_again(reply);
        client::focus("assistant-text");
    };
    ui! {
        <Show when=move || retry.with(|r| *r != Retry::None)>
            <button type="button" id="retry" class="btn btn-sm" aria-describedby="retry-why" disabled=off on:click=again>{icon(Icon::Again)}"Try again"</button>
            <span id="retry-why" class="text-muted">{why}</span>
        </Show>
    }
    .into_any()
}

/// A proposed change: the full text of every field, and the two decisions while it is open.
#[component]
fn ActionCard(chat: Chat, id: i64) -> impl IntoView {
    let proposal = Memo::new(move |_| chat.page.with(|p| row(&rows_of(&p["proposals"]), id)));
    let decide = move |decision: &'static str, what: &'static str| {
        chat.decide(
            Entry::Action(id),
            format!("actions/{id}"),
            json!({ "decision": decision }),
            what,
        );
        // The buttons go away.
        client::focus(&format!("proposal-{id}"));
    };
    let entry = Entry::Action(id);
    let decides = Memo::new(move |_| chat.decides(&entry));
    // The hub has one state for "confirmed, still running" and "result unknown". While this page
    // waits for its own answer, the card stays as it was.
    let look = Memo::new(move |_| match decides.get() {
        true => card_look("open"),
        false => proposal.with(|p| card_look(p["state"].as_str().unwrap_or_default())),
    });
    let card = move || {
        let p = proposal.get();
        let (words, label) = action_words(p["action"]["kind"].as_str().unwrap_or_default());
        let open = look.get() == card_look("open");
        let heading = match open {
            true => format!("Confirm: {}", words.to_lowercase()),
            false => words.to_owned(),
        };
        let all = action_fields(&p["action"]);
        let about = all.first().map(|(_, value)| value.clone());
        let fields = all
            .into_iter()
            .map(|(name, value)| ui! { <div><dt>{name}</dt><dd>{value}</dd></div> })
            .collect_view();
        let fields = ui! { <dl class="proposal-fields">{fields}</dl> };
        let says = match decides.get() {
            true => "Working…".to_owned(),
            false => action_state(&p),
        };
        let body = if open {
            ui! {
                {fields}
                <p class="m-0 text-xs text-muted">{says}</p>
                <div class="acts">
                    <button type="button" class="btn btn-primary" disabled=decides on:click=move |_| decide("confirm", "Not done")>{label}</button>
                    <button type="button" class="btn" disabled=decides on:click=move |_| decide("dismiss", "Not dismissed")>"Do not"</button>
                </div>
            }
            .into_any()
        } else {
            let link = match look.get() == card_look("claimed") {
                true => Some(unknown_link(&p["action"])),
                false => result_link(&p),
            };
            let link = link.map(
                |(href, label)| ui! { <NavLink class="btn btn-sm" href=href>{label}</NavLink> },
            );
            ui! {
                <p class="m-0">{about}</p>
                <p class="m-0 text-xs text-muted">{says}</p>
                <details><summary>"What was proposed"</summary>{fields}</details>
                <div class="acts">{link}</div>
            }
            .into_any()
        };
        ui! { {card_head(heading, look.get())}<div class="proposal-bd">{body}</div> }.into_any()
    };
    ui! { <article class=move || format!("proposal {}", look.get().frame) id=format!("proposal-{id}") tabindex="-1" aria-label="Proposed change">{card}</article> }.into_any()
}

pub(super) fn card_head(heading: impl IntoView + 'static, look: Look) -> impl IntoView {
    let badge = format!("badge plain {}", look.tone);
    ui! { <div class="proposal-hd"><h3>{heading}</h3><span class=badge>{icon(look.icon)}{look.word}</span></div> }
}

/// A fact the Assistant wants to remember; it is in no prompt before a person saves it.
#[component]
fn MemoryCard(chat: Chat, id: i64) -> impl IntoView {
    let words = move || chat.memory.with(|m| text(&row(m, id)["text"]));
    let decides = Memo::new(move |_| chat.decides(&Entry::Memory(id)));
    let says = move || match decides.get() {
        true => "Working…",
        false => "Once saved, it is part of every new reply.",
    };
    let decide = move |path: String, body: Value, what: &'static str| {
        chat.decide(Entry::Memory(id), path, body, what);
        client::focus("assistant-text");
    };
    let save = move |_| decide("memory".into(), json!({ "proposal": id }), "Not saved");
    let refuse = move |_| decide(format!("memory/{id}/delete"), json!({}), "Not removed");
    ui! {
        <article class="proposal open" id=format!("fact-{id}") tabindex="-1" aria-label="Proposed memory entry">
            {card_head("Confirm: remember this", card_look("open"))}
            <div class="proposal-bd">
                <p class="m-0 whitespace-pre-wrap">{words}</p>
                <p class="m-0 text-xs text-muted">{says}</p>
                <div class="acts">
                    <button type="button" class="btn btn-primary" disabled=decides on:click=save>"Save to memory"</button>
                    <button type="button" class="btn" disabled=decides on:click=refuse>"Do not"</button>
                </div>
            </div>
        </article>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_in_the_order_they_came() {
        let messages = [
            json!({"id": 1, "at_ms": 10}),
            json!({"id": 2, "at_ms": 10}),
            json!({"id": 3, "at_ms": 30}),
        ];
        let proposals = [json!({"id": 7, "at_ms": 20})];
        let memory = [
            json!({"id": 4, "at_ms": 25, "chat": "c", "state": "proposed"}),
            json!({"id": 5, "at_ms": 25, "chat": "other", "state": "proposed"}),
            json!({"id": 6, "at_ms": 25, "chat": "c", "state": "saved"}),
        ];
        assert_eq!(
            entries("c", &messages, &proposals, &memory),
            [
                Entry::Message(1),
                Entry::Message(2),
                Entry::Action(7),
                Entry::Memory(4),
                Entry::Message(3)
            ]
        );
    }

    /// It never shows twice, and never goes away before the hub's message is there.
    #[test]
    fn entries_show_a_pending_message_once() {
        let pending = Pending {
            serial: 4,
            chat: "c".to_owned(),
            text: "Why? ".to_owned(),
            images: vec![],
            after: 2,
            at_ms: 0.0,
        };
        let person = |id: i64| json!({"id": id, "at_ms": id, "role": "person", "text": "Why?"});
        let shown = |messages: &[Value]| {
            with_pending(entries("c", messages, &[], &[]), messages, Some(&pending))
        };
        assert_eq!(
            shown(&[person(1)]),
            [Entry::Message(1), Entry::Pending(4), Entry::Thinking(4)],
            "the same text in an older message is another one"
        );
        assert_eq!(
            shown(&[person(1), person(3)]),
            [Entry::Message(1), Entry::Message(3)]
        );
        let other = json!({"id": 3, "at_ms": 3, "role": "person", "text": "Older"});
        assert_eq!(shown(&[other]).len(), 3, "not this message");
    }

    /// The person confirms what is stored, so nothing of it may be hidden.
    #[test]
    fn action_fields_show_every_field_in_full() {
        let long = "x".repeat(5_000);
        let action = json!({"kind": "edit_task", "task": "t-0001", "title": "", "type": "bug",
            "repo_hints": ["api", "web"], "description": long, "surprise": 1});
        let got = action_fields(&action);
        let got: Vec<(&str, &str)> = got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            got,
            [
                ("Task", "t-0001"),
                ("Title", "(empty)"),
                ("Type", "bug"),
                ("Repos", "api, web"),
                ("Description", long.as_str()),
                ("surprise", "1")
            ]
        );
    }

    #[test]
    fn answer_fields_show_each_question() {
        let action = json!({"kind": "answer", "intent": "export",
            "answers": {"env": {"choices": ["Yes"], "text": "stable"}, "why": {"text": "speed"}},
            "note": "Go on."});
        let got = action_fields(&action);
        let got: Vec<(&str, &str)> = got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            got,
            [
                ("Intent", "export"),
                ("Answers", "env: Yes; stable\nwhy: speed"),
                ("Note", "Go on.")
            ]
        );
        assert_eq!(
            action_words("go_back"),
            ("Go back to an earlier stage", "Go back")
        );
    }

    #[test]
    fn split_reason_takes_the_last_paragraph() {
        let (said, why) = split_reason("First.\n\nSecond.\n\nThe AI call failed: 529");
        assert_eq!(
            (said, why),
            ("First.\n\nSecond.", "The AI call failed: 529")
        );
        assert_eq!(split_reason("No login"), ("", "No login"));
        assert_eq!(split_reason(""), ("", ""));
    }

    #[test]
    fn with_prompt_keeps_what_was_typed() {
        assert_eq!(with_prompt("", "What waits for me?"), "What waits for me?");
        assert_eq!(
            with_prompt("In short:", "What waits for me?"),
            "In short:\nWhat waits for me?"
        );
    }

    /// A screen reader hears what the page saw, and nothing about a chat that was opened.
    #[test]
    fn hear_tells_the_start_and_the_end_of_a_reply() {
        let reply = |id: i64, state: &str| Some((id, state.to_owned()));
        let (opened, said) = hear(None, false, reply(2, "done"));
        assert_eq!(said, None);
        let (writes, said) = hear(Some(opened), true, reply(2, "done"));
        assert_eq!(said, Some("The Assistant is writing."));
        assert_eq!(hear(Some(writes), false, reply(4, "writing")).1, None);
        for (state, want) in [
            ("done", "The reply is complete."),
            ("failed", "The reply failed."),
            ("interrupted", "The reply was stopped."),
        ] {
            assert_eq!(hear(Some(writes), false, reply(4, state)).1, Some(want));
        }
        let refused = hear(Some(writes), false, reply(2, "done"));
        assert_eq!(refused.1, None, "the hub took no message");
    }

    /// AC15: told apart by more than colour.
    #[test]
    fn card_look_differs_in_every_state() {
        let states = ["open", "done", "dismissed", "expired", "failed", "claimed"];
        let looks = states.map(card_look);
        let words = looks.clone().map(|l| l.word);
        assert_eq!(
            words,
            [
                "Needs your decision",
                "Done",
                "Dismissed",
                "Expired",
                "Not done",
                "Result unknown"
            ]
        );
        for (i, a) in looks.iter().enumerate() {
            for b in &looks[i + 1..] {
                assert!(a.icon != b.icon && a.frame != b.frame, "{a:?} {b:?}");
            }
        }
        assert_eq!(card_look("a newer state"), card_look("claimed"));
    }

    #[test]
    fn unknown_link_leads_to_what_the_proposal_was_about() {
        for (action, want) in [
            (json!({"kind": "create_task", "title": "New"}), "/board"),
            (
                json!({"kind": "edit_task", "task": "t-0002"}),
                "/board/task/t-0002",
            ),
            (
                json!({"kind": "start", "task": "t-0003"}),
                "/board/task/t-0003",
            ),
            (
                json!({"kind": "run", "intent": "export"}),
                "/board/intent/export",
            ),
            (
                json!({"kind": "retry", "intent": "export"}),
                "/board/intent/export",
            ),
            (
                json!({"kind": "pause", "intent": "export"}),
                "/board/intent/export",
            ),
        ] {
            assert_eq!(unknown_link(&action).0, want, "{action}");
        }
    }

    #[test]
    fn action_state_says_what_happened() {
        for (state, want) in [
            ("open", "Nothing changes until you confirm."),
            ("expired", "Expired"),
            ("dismissed", "Dismissed. Nothing changed."),
            (
                "done",
                "Done. Confirmed by a person, through the Assistant.",
            ),
            ("failed", "Not done: already running"),
            ("claimed", "Result unknown"),
        ] {
            let p = json!({"state": state, "error": "already running"});
            assert!(action_state(&p).starts_with(want), "{state}");
        }
        let done = json!({"result": "t-0002", "action": {"kind": "create_task"}});
        assert_eq!(result_link(&done).unwrap().0, "/board/task/t-0002");
        let run = json!({"result": "export", "action": {"kind": "run"}});
        assert_eq!(result_link(&run).unwrap().0, "/board/intent/export");
        assert_eq!(result_link(&json!({"action": {"kind": "run"}})), None);
    }

    /// A gate request ends with a link to the page where a person decides it.
    #[test]
    fn named_intents_are_linked_once() {
        let reply = "Decide it at /board/intent/export-csv. See [it](/board/intent/export-csv), /board/intent/b2 or /board/intent/../x.";
        assert_eq!(named_intents(reply), ["export-csv", "b2"]);
        assert_eq!(named_intents("No link"), Vec::<String>::new());
    }
}

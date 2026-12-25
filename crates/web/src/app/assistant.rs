//! The Assistant: a chat about the hub whose proposals act only after a person confirms them, its
//! memory, and how busy the machine is.

use super::client::{self, overlay_open, page_hidden, spawn, use_session, NavLink};
use super::markdown::MarkdownDoc;
use super::palette::next_tick;
use super::resources::Resources;
use super::settings::{rows_of, text};
use super::sidebar::Tasks;
use super::{ui, Field, Modal, PageBar};
use leptos::prelude::*;
use serde_json::{json, Value};

const POLL: std::time::Duration = std::time::Duration::from_millis(700);
const API: &str = "/api/assistant";
/// As the server checks them.
const MESSAGE_CHARS: &str = "8000";
const MEMORY_CHARS: &str = "500";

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
    /// Why the last press did nothing.
    problem: RwSignal<Option<Problem>>,
    dialog: RwSignal<Option<Dialog>>,
    log: NodeRef<leptos::html::Div>,
}

#[derive(Clone, Debug, PartialEq)]
struct Problem {
    text: String,
    /// The AI profile is the cause.
    profile: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    DeleteChat,
    ClearMemory,
    AddMemory,
    /// The entry and its text.
    EditMemory(i64, String),
}

/// One thing in the conversation, in the order it came.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Entry {
    Message(i64),
    Action(i64),
    Memory(i64),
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

/// What the card of a proposal says: its heading and the label of its button.
fn action_words(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "create_task" => ("Create a task", "Create task"),
        "edit_task" => ("Change a task", "Change task"),
        "start" => ("Start an intent", "Start intent"),
        "run" => ("Run an intent", "Run intent"),
        "retry" => ("Retry an intent", "Retry intent"),
        "pause" => ("Pause an intent", "Pause intent"),
        _ => ("Unknown proposal", "Confirm"),
    }
}

/// Every field of the stored action with its full text; a field that is not named is shown too.
fn action_fields(action: &Value) -> Vec<(String, String)> {
    const NAMES: [(&str, &str); 6] = [
        ("task", "Task"),
        ("intent", "Intent"),
        ("title", "Title"),
        ("type", "Type"),
        ("repo_hints", "Repos"),
        ("description", "Description"),
    ];
    let shown = |v: &Value| {
        let words = match v {
            Value::Array(all) => all.iter().map(text).collect::<Vec<_>>().join(", "),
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

/// Where messages, memory and hub text go.
fn provider_notice(profile: Option<&str>) -> String {
    let of = match profile {
        Some(name) => format!("the AI provider of profile \"{name}\""),
        None => "the AI provider of the active profile".to_owned(),
    };
    format!("Messages, memory and the hub text the Assistant reads go to {of}. Known secrets are masked.")
}

impl Chat {
    fn new() -> Chat {
        Chat {
            session: use_session(),
            id: RwSignal::new(String::new()),
            page: RwSignal::new(Value::Null),
            messages: RwSignal::new(vec![]),
            memory: RwSignal::new(vec![]),
            draft: RwSignal::new(String::new()),
            problem: RwSignal::new(None),
            dialog: RwSignal::new(None),
            log: NodeRef::new(),
        }
    }

    /// Whether a reply is being written, in this chat or in another one.
    fn is_busy(self) -> bool {
        self.page.with(|p| p["busy"].is_string())
    }

    /// Reads what is new in the chat.
    async fn read(self) {
        let Some(id) = self.id.try_get_untracked() else {
            return;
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
            return;
        }
        match got {
            Ok(page) => {
                let newer = rows_of(&page["messages"]);
                self.follow_log();
                self.messages
                    .update(|m| *m = merged(std::mem::take(m), newer));
                self.page.set(page);
            }
            Err(client::ApiError::Status(404, _)) => self.show(String::new()),
            Err(e) => self.fail("Not updated", &e),
        }
    }

    async fn read_memory(self) {
        if let Ok(got) = self.session.get(&format!("{API}/memory")).await {
            let _ = self.memory.try_set(rows_of(&got["entries"]));
        }
    }

    /// Keeps the end of the conversation in view, unless the person scrolled up.
    fn follow_log(self) {
        let at_end = self
            .log
            .get_untracked()
            .is_none_or(|el| el.scroll_height() - el.scroll_top() - el.client_height() < 40);
        if at_end {
            next_tick(move || {
                if let Some(el) = self.log.try_get_untracked().flatten() {
                    el.set_scroll_top(el.scroll_height());
                }
            });
        }
    }

    /// Shows another chat, or a new one.
    fn show(self, id: String) {
        self.messages.set(vec![]);
        self.page.update(|p| p["proposals"] = json!([]));
        self.problem.set(None);
        self.id.set(id);
        spawn(self.read());
    }

    fn fail(self, what: &str, e: &client::ApiError) {
        let profile = matches!(e, client::ApiError::Status(_, body) if body["error"] == "profile");
        let _ = self.problem.try_set(Some(Problem {
            text: format!("{what}: {e}"),
            profile,
        }));
    }

    /// Sends the draft. It comes back when the hub refuses it.
    fn send(self) {
        let message = self.draft.get_untracked();
        if message.trim().is_empty() || self.is_busy() {
            return;
        }
        let chat = self.id.get_untracked();
        let mut body = json!({ "text": message });
        if !chat.is_empty() {
            body["chat"] = json!(chat);
        }
        self.problem.set(None);
        // At once: a second press sends nothing, and what is typed from now on is the next message.
        self.draft.set(String::new());
        self.page.update(|p| p["busy"] = json!(chat));
        spawn(async move {
            let sent = self
                .session
                .send("POST", &format!("{API}/messages"), &body)
                .await;
            match sent {
                Ok(got) => {
                    if self.id.try_get_untracked() == Some(chat) {
                        self.id.set(text(&got["chat"]));
                    }
                }
                Err(e) => {
                    let _ = self.draft.try_update(|d| *d = put_back(&message, d));
                    self.fail("No reply. Your message is kept", &e);
                }
            }
            self.read().await;
        });
    }

    /// One write, then both lists are read again.
    fn write(self, method: &'static str, path: String, body: Value, what: &'static str) {
        self.problem.set(None);
        let tasks = use_context::<Tasks>();
        spawn(async move {
            let done = self
                .session
                .send(method, &format!("{API}/{path}"), &body)
                .await;
            self.read_memory().await;
            self.read().await;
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
    Effect::new(move |_| {
        spawn(async move {
            chat.read_memory().await;
            chat.read().await;
            // A reload goes on with the chat that was used last.
            let last = chat.page.try_with_untracked(|p| text(&p["chats"][0]["id"]));
            if let Some(last) = last.filter(|id| !id.is_empty()) {
                if chat.id.try_with_untracked(String::is_empty) == Some(true) {
                    chat.show(last);
                }
            }
        });
    });
    follow_reply(chat);
    let available = Memo::new(move |_| chat.page.with(|p| p["available"] != false));
    let reason = move || chat.page.with(|p| text(&p["reason"]));
    ui! {
        <main id="view-assistant">
            <PageBar title="Assistant"/>
            <div class="page">
                <div class="assistant">
                    <section class="card p-4 chat" aria-label="Chat">
                        <ChatBar chat/>
                        <Log chat/>
                        <Show when=move || available.get() fallback=move || ui! { <p class="m-0 label" role="status">{reason}</p> }>
                            <Composer chat/>
                        </Show>
                    </section>
                    <div class="flex flex-col gap-3 min-w-0">
                        <Resources/>
                        <Memory chat/>
                    </div>
                </div>
            </div>
            <Dialogs chat/>
        </main>
    }
    .into_any()
}

/// Reads often while a reply is written, and the proposed memory entries at its end.
fn follow_reply(chat: Chat) {
    let busy = Memo::new(move |_| chat.is_busy());
    let reading = StoredValue::new(false);
    Effect::new(move |before: Option<bool>| {
        let now = busy.get();
        if now {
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
        } else if before == Some(true) {
            spawn(chat.read_memory());
        }
        now
    });
}

/// Which chat is shown, and what can be done with it.
#[component]
fn ChatBar(chat: Chat) -> impl IntoView {
    let options = move || {
        let chosen = chat.id.get();
        let chats = chat.page.with(|p| rows_of(&p["chats"]));
        let all = chats.into_iter().map(move |c| {
            let id = text(&c["id"]);
            let selected = id == chosen;
            ui! { <option value=id selected=selected>{text(&c["title"])}</option> }
        });
        all.collect_view()
    };
    let new = move |_| {
        chat.show(String::new());
        client::focus("assistant-text");
    };
    ui! {
        <div class="chat-bar">
            <select id="chat-pick" class="select" aria-label="Chat" on:change=move |ev| chat.show(event_target_value(&ev))>
                <option value="" selected=move || chat.id.with(String::is_empty)>"New chat"</option>
                {options}
            </select>
            <button type="button" id="chat-new" class="btn" on:click=new>"New chat"</button>
            <button type="button" id="chat-delete" class="btn btn-ghost" disabled=move || chat.id.with(String::is_empty)
                on:click=move |_| chat.dialog.set(Some(Dialog::DeleteChat))>"Delete chat"</button>
        </div>
    }
    .into_any()
}

/// The conversation. New text is announced when the reply is complete, not at every word.
#[component]
fn Log(chat: Chat) -> impl IntoView {
    let shown = Memo::new(move |_| {
        chat.id.with(|id| {
            chat.messages.with(|messages| {
                chat.memory.with(|memory| {
                    let proposals = chat.page.with(|p| rows_of(&p["proposals"]));
                    entries(id, messages, &proposals, memory)
                })
            })
        })
    });
    focus_new_card(chat, shown);
    let row = move |entry: Entry| match entry {
        Entry::Message(id) => ui! { <Message chat id/> }.into_any(),
        Entry::Action(id) => ui! { <ActionCard chat id/> }.into_any(),
        Entry::Memory(id) => ui! { <MemoryCard chat id/> }.into_any(),
    };
    ui! {
        <div class="chat-log" role="log" aria-label="Conversation" tabindex="0" node_ref=chat.log aria-busy=move || chat.is_busy().to_string()>
            <Show when=move || shown.with(Vec::is_empty)>
                <p class="m-0 text-sm text-muted">"Ask why an intent is blocked, what waits for you, or ask for a task. The Assistant reads this hub and proposes changes; you confirm each one. It cannot decide gates, merge, delete or change settings."</p>
            </Show>
            <For each=move || shown.get() key=Entry::clone children=row/>
        </div>
    }
    .into_any()
}

/// Moves the focus to a proposal that is new in the open chat, but never away from a person who
/// types or has a dialog open.
fn focus_new_card(chat: Chat, shown: Memo<Vec<Entry>>) {
    Effect::new(move |before: Option<(String, Vec<Entry>)>| {
        let id = chat.id.get_untracked();
        let cards: Vec<Entry> = shown.with(|all| {
            let cards = all.iter().filter(|e| !matches!(e, Entry::Message(_)));
            cards.cloned().collect()
        });
        // The first messages of a chat that was opened are not new.
        let same_chat = before.as_ref().is_some_and(|(b, _)| *b == id);
        let new = cards
            .iter()
            .rfind(|c| before.as_ref().is_some_and(|(_, known)| !known.contains(c)));
        let writes = chat.draft.with_untracked(|d| !d.trim().is_empty());
        if let Some(card) = new.filter(|_| same_chat && !writes && !overlay_open()) {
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
    }
}

/// The row with this id, or null when it is gone.
fn row(rows: &[Value], id: i64) -> Value {
    let found = rows.iter().find(|r| r["id"] == id);
    found.cloned().unwrap_or_default()
}

#[component]
fn Message(chat: Chat, id: i64) -> impl IntoView {
    let message = Memo::new(move |_| chat.messages.with(|m| row(m, id)));
    let body = move || {
        let m = message.get();
        let words = text(&m["text"]);
        if m["role"] == "person" {
            return ui! { <div class="msg msg-me"><span class="sr-only">"You: "</span>{words}</div> }
                .into_any();
        }
        let failed = m["state"] == "failed";
        let note = match m["state"].as_str() {
            Some("writing") => "Writing…",
            Some("interrupted") => "Stopped before the end.",
            Some("failed") => "This reply failed.",
            _ => "",
        };
        let links = named_intents(&words)
            .into_iter()
            .map(|id| ui! { <NavLink class="btn btn-sm" href=format!("/board/intent/{id}")>{format!("Open {id}")}</NavLink> })
            .collect_view();
        ui! {
            <div class="msg" class:msg-failed=failed>
                <span class="sr-only">"Assistant: "</span>
                <MarkdownDoc text=words/>
                <div class="acts">{links}</div>
                {(!note.is_empty()).then(|| ui! { <p class="m-0 text-xs text-muted">{note}</p> })}
            </div>
        }
        .into_any()
    };
    body
}

/// A proposed change: the full text of every field, and the two decisions while it is open.
#[component]
fn ActionCard(chat: Chat, id: i64) -> impl IntoView {
    let proposal = Memo::new(move |_| chat.page.with(|p| row(&rows_of(&p["proposals"]), id)));
    let decide = move |decision: &'static str, what: &'static str| {
        chat.write(
            "POST",
            format!("actions/{id}"),
            json!({ "decision": decision }),
            what,
        );
        // The buttons go away.
        client::focus(&format!("proposal-{id}"));
    };
    let card = move || {
        let p = proposal.get();
        let (heading, label) = action_words(p["action"]["kind"].as_str().unwrap_or_default());
        let fields = action_fields(&p["action"])
            .into_iter()
            .map(|(name, value)| ui! { <div><dt>{name}</dt><dd>{value}</dd></div> })
            .collect_view();
        let open = p["state"] == "open";
        let heading = if open {
            format!("Confirm: {}", heading.to_lowercase())
        } else {
            heading.to_owned()
        };
        let buttons = open.then(|| {
            ui! {
                <button type="button" class="btn btn-primary" on:click=move |_| decide("confirm", "Not done")>{label}</button>
                <button type="button" class="btn" on:click=move |_| decide("dismiss", "Not dismissed")>"Do not"</button>
            }
        });
        let link = result_link(&p)
            .map(|(href, label)| ui! { <NavLink class="btn btn-sm" href=href>{label}</NavLink> });
        ui! {
            <h2 class="m-0 text-sm font-semibold">{heading}</h2>
            <dl class="proposal-fields">{fields}</dl>
            <p class="m-0 text-xs text-muted">{action_state(&p)}</p>
            <div class="acts">{buttons}{link}</div>
        }
        .into_any()
    };
    ui! { <article class="proposal" id=format!("proposal-{id}") tabindex="-1" aria-label="Proposed change">{card}</article> }.into_any()
}

/// A fact the Assistant wants to remember; it is in no prompt before a person saves it.
#[component]
fn MemoryCard(chat: Chat, id: i64) -> impl IntoView {
    let words = move || chat.memory.with(|m| text(&row(m, id)["text"]));
    let decide = move |path: String, body: Value, what: &'static str| {
        chat.write("POST", path, body, what);
        client::focus("assistant-text");
    };
    let save = move |_| decide("memory".into(), json!({ "proposal": id }), "Not saved");
    let refuse = move |_| decide(format!("memory/{id}/delete"), json!({}), "Not removed");
    ui! {
        <article class="proposal" id=format!("fact-{id}") tabindex="-1" aria-label="Proposed memory entry">
            <h2 class="m-0 text-sm font-semibold">"Confirm: remember this"</h2>
            <p class="m-0 text-sm whitespace-pre-wrap">{words}</p>
            <p class="m-0 text-xs text-muted">"Once saved, it is part of every new reply."</p>
            <div class="acts">
                <button type="button" class="btn btn-primary" on:click=save>"Save to memory"</button>
                <button type="button" class="btn" on:click=refuse>"Do not"</button>
            </div>
        </article>
    }
    .into_any()
}

/// The message field with Send, and Stop while a reply is written.
#[component]
fn Composer(chat: Chat) -> impl IntoView {
    let busy = Memo::new(move |_| chat.is_busy());
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        chat.send();
        client::focus("assistant-text");
    };
    let keys = move |ev: leptos::ev::KeyboardEvent| {
        if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() {
            ev.prevent_default();
            chat.send();
        }
    };
    let stop = move |_| {
        chat.write("POST", "stop".into(), json!({}), "Not stopped");
        client::focus("assistant-text");
    };
    let notice = move || chat.page.with(|p| provider_notice(p["profile"].as_str()));
    let elsewhere = move || {
        let writes = chat.page.with(|p| p["busy"].as_str().map(str::to_owned));
        let other = writes.is_some_and(|w| chat.id.with(|id| w != *id));
        other.then(|| ui! { <p class="m-0 text-xs text-muted" role="status">"A reply is being written in another chat."</p> })
    };
    let problem = move || {
        chat.problem.get().map(|p| {
            let settings = p.profile.then(|| {
                ui! { " "<a href=chat.session.link("/settings", "ai")>"Open Settings → AI"</a> }
            });
            ui! { <p id="assistant-problem" class="m-0 text-sm text-err-text" role="alert">{p.text}{settings}</p> }
        })
    };
    ui! {
        <form class="chat-form" on:submit=submit>
            {problem}
            {elsewhere}
            <label for="assistant-text" class="label">"Message (Enter sends, Shift+Enter starts a new line)"</label>
            <div class="flex gap-2 items-end">
                <textarea id="assistant-text" class="flex-1 min-w-0" rows="2" maxlength=MESSAGE_CHARS aria-describedby="assistant-notice"
                    placeholder="Ask about this hub, or ask for a change" prop:value=move || chat.draft.get()
                    on:input=move |ev| chat.draft.set(event_target_value(&ev)) on:keydown=keys></textarea>
                <Show when=move || busy.get() fallback=|| ui! { <button type="submit" id="assistant-send" class="btn btn-primary">"Send"</button> }>
                    <button type="button" id="assistant-stop" class="btn" on:click=stop>"Stop"</button>
                </Show>
            </div>
            <p id="assistant-notice" class="m-0 text-xs text-muted">{notice}</p>
        </form>
    }
    .into_any()
}

/// The saved entries.
#[component]
fn Memory(chat: Chat) -> impl IntoView {
    let saved = move || {
        let all = chat.memory.get();
        all.into_iter()
            .filter(|m| m["state"] == "saved")
            .collect::<Vec<_>>()
    };
    let list = move || {
        let rows = saved();
        if rows.is_empty() {
            return ui! { <p class="m-0 label">"Nothing saved."</p> }.into_any();
        }
        let rows = rows
            .into_iter()
            .map(|m| {
                let (id, words) = (m["id"].as_i64().unwrap_or_default(), text(&m["text"]));
                let (edit, remove) = (format!("Edit: {words}"), format!("Remove: {words}"));
                let current = words.clone();
                let on_edit = move |_| chat.dialog.set(Some(Dialog::EditMemory(id, current.clone())));
                let on_remove = move |_| {
                    chat.write("POST", format!("memory/{id}/delete"), json!({}), "Not removed");
                    client::focus("memory-add");
                };
                ui! {
                    <li class="memory-row">
                        <span class="text-sm">{words}</span>
                        <button type="button" class="btn btn-sm btn-ghost" aria-label=edit on:click=on_edit>"Edit"</button>
                        <button type="button" class="btn btn-sm btn-ghost" aria-label=remove on:click=on_remove>"Remove"</button>
                    </li>
                }
            })
            .collect_view();
        ui! { <ul class="memory-list">{rows}</ul> }.into_any()
    };
    ui! {
        <section id="memory" class="card p-4 flex flex-col gap-2" aria-label="Memory">
            <div class="flex flex-wrap items-center gap-2">
                <h2 class="m-0 text-sm font-semibold flex-1">"Memory"</h2>
                <button type="button" id="memory-add" class="btn btn-sm" on:click=move |_| chat.dialog.set(Some(Dialog::AddMemory))>"Add"</button>
                <button type="button" id="memory-clear" class="btn btn-sm" disabled=move || saved().is_empty()
                    on:click=move |_| chat.dialog.set(Some(Dialog::ClearMemory))>"Clear all"</button>
            </div>
            {list}
            <p class="m-0 text-xs text-muted">"Used in every new reply. A cleared fact can still be in the text of old chats; delete those chats too."</p>
        </section>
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
        chat.write("POST", path, json!({}), "Not deleted");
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

/// Adds an entry or changes one. The dialog stays open when the hub refuses the text.
#[component]
fn MemoryForm(chat: Chat) -> impl IntoView {
    let edited = chat.dialog.with_untracked(|d| match d {
        Some(Dialog::EditMemory(id, words)) => Some((*id, words.clone())),
        _ => None,
    });
    let (id, before) = edited.map_or((None, String::new()), |(id, words)| (Some(id), words));
    let words = RwSignal::new(before);
    let error = RwSignal::new(None::<String>);
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let (method, path) = match id {
            Some(id) => ("PUT", format!("{API}/memory/{id}")),
            None => ("POST", format!("{API}/memory")),
        };
        let body = json!({ "text": words.get_untracked() });
        spawn(async move {
            match chat.session.send(method, &path, &body).await {
                Ok(_) => {
                    let _ = chat.dialog.try_set(None);
                    chat.read_memory().await;
                }
                Err(e) => {
                    let _ = error.try_set(Some(format!("Not saved: {e}")));
                }
            }
        });
    };
    ui! {
        <form class="modal-form" on:submit=save>
            <div class="modal-bd">
                <Field label="One fact, at most 500 characters">
                    <textarea id="memory-text" rows="4" maxlength=MEMORY_CHARS prop:value=move || words.get()
                        on:input=move |ev| words.set(event_target_value(&ev))></textarea>
                </Field>
                {move || error.get().map(|e| ui! { <p class="m-0 text-sm text-err-text" role="alert">{e}</p> })}
            </div>
            <div class="modal-ft">
                <button type="button" class="btn" on:click=move |_| chat.dialog.set(None)>"Cancel"</button>
                <button type="submit" class="btn btn-primary">"Save"</button>
            </div>
        </form>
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

    /// AC18: the page names the profile whose provider gets the text.
    #[test]
    fn provider_notice_names_the_profile() {
        let notice = provider_notice(Some("corp"));
        assert!(notice.contains("Messages, memory and the hub text"));
        assert!(notice.contains("AI provider of profile \"corp\""));
        assert!(provider_notice(None).contains("the active profile"));
    }
}

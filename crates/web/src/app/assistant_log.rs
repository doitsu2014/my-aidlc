//! The conversation: messages, proposals and unsaved memory entries, in the order they came.

use super::{Chat, Pending};
use crate::app::client::{self, overlay_open, NavLink};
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
    let row = move |entry: Entry| match entry {
        Entry::Message(id) => ui! { <Message chat id/> }.into_any(),
        Entry::Action(id) => ui! { <ActionCard chat id/> }.into_any(),
        Entry::Memory(id) => ui! { <MemoryCard chat id/> }.into_any(),
        Entry::Pending(_) => ui! { <PendingMessage chat/> }.into_any(),
        Entry::Thinking(_) => ui! { <Thinking/> }.into_any(),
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
        Entry::Pending(serial) => format!("pending-{serial}"),
        Entry::Thinking(serial) => format!("thinking-{serial}"),
    }
}

/// The row with this id, or null when it is gone.
fn row(rows: &[Value], id: i64) -> Value {
    let found = rows.iter().find(|r| r["id"] == id);
    found.cloned().unwrap_or_default()
}

/// The person's message until the hub has it.
#[component]
fn PendingMessage(chat: Chat) -> impl IntoView {
    // Its text stays the same; the last one is kept while the row goes away.
    let words = chat
        .pending
        .with_untracked(|p| p.as_ref().map(|p| p.text.trim().to_owned()));
    ui! { <div class="msg msg-me"><span class="sr-only">"You: "</span>{words}</div> }.into_any()
}

#[component]
fn Thinking() -> impl IntoView {
    ui! { <div class="msg"><span class="sr-only">"Assistant: "</span><p class="m-0 text-xs text-muted">"Thinking…"</p></div> }
        .into_any()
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
        chat.decide(
            Entry::Action(id),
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
        chat.decide(Entry::Memory(id), path, body, what);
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
            after: 2,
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

//! The Assistant: a chat about the hub whose proposals act only after a person confirms them, its
//! memory, and how busy the machine is.

// Beside this file and not in a folder: the source checks in `src/monitor` read `src/app` file by file.
#[path = "assistant_composer.rs"]
mod composer;
#[path = "assistant_log.rs"]
mod log;
#[path = "assistant_rail.rs"]
mod rail;

use super::client::{self, page_hidden, spawn, use_session};
use super::palette::next_tick;
use super::resources::Resources;
use super::settings::{rows_of, text};
use super::sidebar::Tasks;
use super::{ui, Modal, PageBar};
use composer::Composer;
use leptos::prelude::*;
use log::Log;
use rail::{Memory, MemoryForm};
use serde_json::{json, Value};

const POLL: std::time::Duration = std::time::Duration::from_millis(700);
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

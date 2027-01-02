//! The side column: the chats, or what the Assistant remembers and how busy the machine is.

use super::composer::ProblemNote;
use super::icon::{icon, Icon};
use super::notice::can_start_new;
use super::{Chat, Dialog, API};
use crate::app::client::{self, spawn};
use crate::app::format::{fmt_ms, short_time};
use crate::app::palette::next_tick;
use crate::app::resources::Resources;
use crate::app::settings::{rows_of, text};
use crate::app::{ui, Field};
use leptos::prelude::*;
use serde_json::{json, Value};

/// As the server checks it.
const MEMORY_CHARS: &str = "500";

/// How many chats the list shows on desktop before "Show all".
const NEWEST: usize = 5;

/// What the side column shows. On a phone it takes the place of the chat while it is `open`.
#[derive(Clone, Copy)]
pub(super) struct Side {
    pub(super) open: RwSignal<bool>,
    /// Memory and resources instead of the chats.
    pub(super) details: RwSignal<bool>,
    /// Every chat, not only the newest.
    all: RwSignal<bool>,
}

impl Side {
    pub(super) fn new() -> Side {
        Side {
            open: RwSignal::new(false),
            details: RwSignal::new(false),
            all: RwSignal::new(false),
        }
    }

    fn turn_to(self, details: bool) {
        self.details.set(details);
        self.open.set(true);
        next_tick(|| client::focus("rail-title"));
    }

    pub(super) fn show_details(self) {
        self.turn_to(true);
    }

    pub(super) fn show_chats(self, all: bool) {
        self.all.set(all);
        self.turn_to(false);
    }

    /// Shows the conversation again, with the short list of chats beside it.
    pub(super) fn close(self) {
        self.open.set(false);
        self.details.set(false);
        self.all.set(false);
    }

    /// `close`, with the focus back on the button that opened the column.
    pub(super) fn back(self) {
        let opener = match self.details.get_untracked() {
            true => "chat-details",
            false => "chat-list-open",
        };
        self.close();
        client::focus(opener);
        // On a phone it is drawn again first. Otherwise nothing is left to do, and a late focus
        // would take it from a person who went on.
        if client::focused() != opener {
            next_tick(move || client::focus(opener));
        }
    }
}

/// Whether the desktop leaves this chat out until "Show all" is pressed.
fn folded(index: usize, current: bool, all: bool) -> bool {
    !all && !current && index >= NEWEST
}

#[component]
pub(super) fn Rail(chat: Chat) -> impl IntoView {
    let side = chat.side;
    let details = side.details;
    let title = move || match details.get() {
        true => "Memory and resources",
        false => "Chats",
    };
    let all_chats = move || {
        ui! {
            <button type="button" id="rail-all" class="btn btn-ghost btn-sm phone-only" aria-label="All chats" title="All chats" on:click=move |_| side.show_chats(true)>
                {icon(Icon::Chats)}
            </button>
        }
    };
    ui! {
        <aside class="chat-rail" aria-label=title>
            <div class="chat-rail-hd">
                <h2 id="rail-title" tabindex="-1">{title}</h2>
                <Show when=move || details.get()>{all_chats}</Show>
                <Show when=move || details.get()>
                    <button type="button" id="rail-close" class="btn btn-ghost btn-sm desk-only" on:click=move |_| side.back()>"Back to chat"</button>
                </Show>
                <button type="button" id="rail-new" class="btn btn-ghost phone-only" aria-label="New chat" title="New chat" disabled=move || !can_start_new(chat)
                    on:click=move |_| chat.start_new()>{icon(Icon::Plus)}</button>
                <button type="button" id="rail-back" class="btn btn-ghost phone-only" aria-label="Back to chat" on:click=move |_| side.back()>"Back"</button>
            </div>
            <div class="chat-rail-bd">
                <ProblemNote chat id="rail-problem"/>
                <div hidden=move || details.get()><ChatList chat/></div>
                // Both stay in the page: the numbers of the machine are read on.
                <div hidden=move || !details.get()><Memory chat/><Resources/></div>
            </div>
        </aside>
    }
    .into_any()
}

/// Every chat, the last used first. The desktop folds the older ones with CSS; a phone shows all.
#[component]
fn ChatList(chat: Chat) -> impl IntoView {
    let all = chat.side.all;
    let chats = Memo::new(move |_| chat.page.with(|p| rows_of(&p["chats"])));
    let ids = move || chats.with(|c| c.iter().map(|c| text(&c["id"])).collect::<Vec<_>>());
    let is_folded =
        move |index: usize, id: &str| folded(index, chat.id.with(|shown| shown == id), all.get());
    let first_folded = move || {
        let ids = ids();
        ids.iter()
            .enumerate()
            .find_map(|(i, id)| is_folded(i, id).then(|| row_id(id)))
    };
    let show_all = move |_| {
        let first = first_folded();
        all.set(true);
        next_tick(move || client::focus(&first.unwrap_or_default()));
    };
    let row = move |id: String| {
        let of_chat = StoredValue::new(id.clone());
        let found = Memo::new(move |_| {
            let is_this = |c: &Value| of_chat.with_value(|id| c["id"] == *id);
            chats.with(|all| {
                let index = all.iter().position(is_this).unwrap_or_default();
                (index, all.get(index).cloned().unwrap_or_default())
            })
        });
        let current = Memo::new(move |_| chat.id.with(|id| of_chat.with_value(|c| c == id)));
        let fold = move || found.with(|(index, _)| folded(*index, current.get(), all.get()));
        let title = move || found.with(|(_, c)| text(&c["title"]));
        let at = move || found.with(|(_, c)| c["updated_ms"].as_f64().unwrap_or_default());
        let is_old = move || found.with(|(_, c)| c["read_only"] == true);
        let old = move || is_old().then(|| ui! { <small>"Read-only, from before 2.44.0"</small> });
        let open = move |_| {
            chat.side.close();
            chat.show(of_chat.get_value());
            next_tick(move || {
                if let Some(log) = chat.log.try_get_untracked().flatten() {
                    let _ = log.focus();
                }
            });
        };
        ui! {
            <li class:chat-fold=fold>
                <button type="button" id=row_id(&id) class="chat-row" aria-current=move || current.get().then_some("true") title=title on:click=open>
                    <span>{title}</span>" "<Time at=Signal::derive(at)/>{old}
                </button>
            </li>
        }
    };
    let more = move || {
        let label = move || format!("Show all {} chats", chats.with(Vec::len));
        ui! { <button type="button" id="rail-more" class="btn btn-ghost btn-sm" on:click=show_all>{label}</button> }
    };
    ui! {
        <ul class="chat-list"><For each=ids key=String::clone children=row/></ul>
        <Show when=move || first_folded().is_some()>{more}</Show>
    }
    .into_any()
}

fn row_id(chat: &str) -> String {
    format!("chat-{chat}")
}

/// A short local time, with the full one as its title.
#[component]
pub(super) fn Time(#[prop(into)] at: Signal<f64>) -> impl IntoView {
    let full = move || fmt_ms(at.get(), client::tz_offset_min());
    let short = move || short_time(at.get(), client::now_ms(), client::tz_offset_min());
    ui! { <time title=full>{short}</time> }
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
                        {words}
                        <div class="acts">
                            <button type="button" class="btn btn-sm btn-ghost" aria-label=edit on:click=on_edit>"Edit"</button>
                            <button type="button" class="btn btn-sm btn-ghost" aria-label=remove on:click=on_remove>"Remove"</button>
                        </div>
                    </li>
                }
            })
            .collect_view();
        ui! { <ul class="memory-list">{rows}</ul> }.into_any()
    };
    ui! {
        <section id="memory" class="chat-block" aria-label="Memory">
            <div class="flex flex-wrap items-center gap-2">
                <h3 class="flex-1">"Memory"</h3>
                <button type="button" id="memory-add" class="btn btn-sm" on:click=move |_| chat.dialog.set(Some(Dialog::AddMemory))>"Add"</button>
                <button type="button" id="memory-clear" class="btn btn-sm" disabled=move || saved().is_empty()
                    on:click=move |_| chat.dialog.set(Some(Dialog::ClearMemory))>"Clear all"</button>
            </div>
            {list}
            <p class="m-0 text-xs text-muted">"Used from the next start of Claude Code. The session that runs now keeps the memory it started with. A cleared fact can still be in the text of old chats; delete those chats too."</p>
        </section>
    }
    .into_any()
}

/// Adds an entry or changes one. The dialog stays open when the hub refuses the text.
#[component]
pub(super) fn MemoryForm(chat: Chat) -> impl IntoView {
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

    /// AC2, AC4: the five newest and the current one, until all are asked for.
    #[test]
    fn folded_leaves_the_newest_and_the_current_chat() {
        let shown = |current: usize, all: bool| -> Vec<usize> {
            (0..9).filter(|i| !folded(*i, *i == current, all)).collect()
        };
        assert_eq!(shown(0, false), [0, 1, 2, 3, 4]);
        assert_eq!(shown(7, false), [0, 1, 2, 3, 4, 7]);
        assert_eq!(shown(7, true).len(), 9);
    }
}

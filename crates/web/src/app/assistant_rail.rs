//! What the Assistant remembers.

use super::{Chat, Dialog, API};
use crate::app::client::{self, spawn};
use crate::app::settings::text;
use crate::app::{ui, Field};
use leptos::prelude::*;
use serde_json::json;

/// As the server checks it.
const MEMORY_CHARS: &str = "500";

/// The saved entries.
#[component]
pub(super) fn Memory(chat: Chat) -> impl IntoView {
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

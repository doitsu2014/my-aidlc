//! The message field with Send and Stop, and where the text goes.

use super::icon::{icon, Icon};
use super::{writes_elsewhere, Blind, Chat};
use crate::app::client;
use crate::app::images::{PickerNotes, Thumbs, ACCEPT};
use crate::app::settings::{rows_of, text};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::json;

/// As the server checks it.
const MESSAGE_CHARS: &str = "8000";
const INPUT: &str = "assistant-images";

/// Where messages, memory and hub text go, and what of it is masked: only what the tools of the
/// Assistant read (`masked` in `assistant_tools.rs`).
fn provider_notice(profile: Option<&str>) -> String {
    let of = match profile {
        Some(name) => format!("profile \"{name}\""),
        None => "the active profile".to_owned(),
    };
    format!("Your messages and saved memory go to the AI provider of {of} as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked. Images go there too, and nothing in them is masked. Check them for passwords, keys and personal data.")
}

/// Why the last press did nothing.
#[component]
pub(super) fn ProblemNote(chat: Chat, id: &'static str) -> impl IntoView {
    move || {
        chat.problem.get().map(|p| {
            if let Some(blind) = p.blind {
                return ui! { <NotSeen chat id reason=p.text blind/> }.into_any();
            }
            let settings = p.profile.then(|| {
                ui! { " "<a href=chat.session.link("/settings", "ai")>"Open Settings → AI"</a> }
            });
            ui! { <div id=id class="callout err" role="alert">{icon(Icon::Warning)}<span>{p.text}{settings}</span></div> }.into_any()
        })
    }
}

/// Nothing was sent, because the model is not known to see images. The text and the images are
/// still in the field, so the link leaves this page open.
#[component]
fn NotSeen(chat: Chat, id: &'static str, reason: String, blind: Blind) -> impl IntoView {
    let unknown = chat
        .page
        .with_untracked(|p| p["sees_images"]["value"] == "unknown");
    let (what, label) = match blind.in_chat {
        true => (
            " This chat holds images, and every message sends them again.",
            "Send without images in a new chat",
        ),
        false if unknown => (
            " Run its Test in Settings, or send without the images.",
            "Send without images",
        ),
        false => (
            " Use another profile, or send without the images.",
            "Send without images",
        ),
    };
    let in_field = blind.text.is_none();
    let off = move || chat.is_busy() || (in_field && chat.draft.with(|d| d.trim().is_empty()));
    let send = move |_| {
        chat.send_text_only(blind.clone());
        client::focus("assistant-text");
    };
    ui! {
        <div id=id class="callout warn" role="alert">
            {icon(Icon::Warning)}
            <div class="flex flex-col gap-2 min-w-0">
                <div><b>"Not sent. "</b>{reason}{what}</div>
                <div class="flex flex-wrap items-center gap-3">
                    <button type="button" class="btn btn-sm" disabled=off on:click=send>{label}</button>
                    <a href=chat.session.link("/settings", "ai") target="_blank" rel="noopener" aria-label="Open AI Profile in a new tab">"Open AI Profile"</a>
                </div>
            </div>
        </div>
    }
}

/// The values of the AI profile that a reply does not send, and the model that is the cause.
#[component]
pub(super) fn NotSent(chat: Chat) -> impl IntoView {
    let texts = Memo::new(move |_| chat.page.with(|p| rows_of(&p["not_sent"])));
    (move || {
        let texts = texts.get();
        (!texts.is_empty()).then(|| {
            let lines: Vec<_> = texts.iter().map(|t| ui! { <span>{text(t)}</span> }).collect();
            ui! { <div id="assistant-not-sent" class="callout warn flex-col" role="status">{lines}</div> }
        })
    })
    .into_any()
}

/// The message field with Send, and Stop while a reply is written.
#[component]
pub(super) fn Composer(chat: Chat) -> impl IntoView {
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
    let picker = chat.picker;
    let remove = Callback::new(move |id: String| {
        chat.images.update(|all| all.retain(|i| i.id != id));
        client::focus("assistant-text");
    });
    let thumbs = move || {
        let images = chat.images.get();
        (!images.is_empty()).then(|| ui! { <Thumbs images remove/> })
    };
    let send = move || {
        ui! { <button type="submit" id="assistant-send" class="btn btn-primary chat-round" aria-label="Send" title="Send" disabled=move || picker.adding.get()>{icon(Icon::Up)}</button> }
    };
    let notice = move || chat.page.with(|p| provider_notice(p["profile"].as_str()));
    let elsewhere = move || {
        let other = chat.page.with(|p| {
            let busy = p["busy"].as_str();
            chat.id.with(|id| {
                chat.pending
                    .with(|sent| writes_elsewhere(busy, id, sent.as_ref()))
            })
        });
        other.then(|| ui! { <p class="m-0 text-xs text-muted" role="status">"A reply is being written in another chat."</p> })
    };
    ui! {
        <form class="chat-form" on:submit=submit on:drop=move |ev| picker.dropped(&ev) on:dragover=move |ev| picker.dragged(&ev)>
            {elsewhere}
            <label for="assistant-text" class="sr-only">"Message (Enter sends, Shift+Enter starts a new line)"</label>
            <PickerNotes picker id="assistant-refused"/>
            {thumbs}
            <div class="chat-box">
                <button type="button" id="assistant-add" class="btn btn-ghost chat-round" aria-label="Add images"
                    title="Add images: up to 5, PNG, JPEG or WebP. You can also paste or drop them." on:click=move |_| client::click(INPUT)>{icon(Icon::Picture)}</button>
                <input type="file" id=INPUT accept=ACCEPT multiple hidden aria-label="Images" on:change=move |_| picker.picked(INPUT)/>
                // The hidden copy of the text sets the height: the page's policy allows no style from a script.
                <div class="chat-grow" data-value=move || chat.draft.get()>
                    <textarea id="assistant-text" rows="1" maxlength=MESSAGE_CHARS aria-describedby="assistant-notice"
                        placeholder="Ask about this hub, or ask for a change" prop:value=move || chat.draft.get()
                        on:input=move |ev| chat.draft.set(event_target_value(&ev)) on:keydown=keys on:paste=move |ev| picker.pasted(&ev)></textarea>
                </div>
                <Show when=move || busy.get() fallback=send>
                    <button type="button" id="assistant-stop" class="btn chat-round" aria-label="Stop" title="Stop" on:click=stop>{icon(Icon::Stop)}</button>
                </Show>
            </div>
            <div class="chat-hint">
                <p id="assistant-notice">{notice}</p>
                <span class="chat-keys"><span class="kbd">"Enter"</span>" sends, "<span class="kbd">"Shift+Enter"</span>" new line"</span>
            </div>
        </form>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC18: the whole text, because every word of it is a promise about what leaves the machine.
    #[test]
    fn provider_notice_names_the_profile() {
        assert_eq!(
            provider_notice(Some("machine")),
            "Your messages and saved memory go to the AI provider of profile \"machine\" as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked. Images go there too, and nothing in them is masked. Check them for passwords, keys and personal data."
        );
        assert_eq!(
            provider_notice(None),
            "Your messages and saved memory go to the AI provider of the active profile as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked. Images go there too, and nothing in them is masked. Check them for passwords, keys and personal data."
        );
    }
}

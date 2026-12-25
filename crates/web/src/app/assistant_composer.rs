//! The message field with Send and Stop, and where the text goes.

use super::icon::{icon, Icon};
use super::{writes_elsewhere, Chat};
use crate::app::client;
use crate::app::ui;
use leptos::prelude::*;
use serde_json::json;

/// As the server checks it.
const MESSAGE_CHARS: &str = "8000";

/// Where messages, memory and hub text go.
fn provider_notice(profile: Option<&str>) -> String {
    let of = match profile {
        Some(name) => format!("the AI provider of profile \"{name}\""),
        None => "the AI provider of the active profile".to_owned(),
    };
    format!("Messages, memory and the hub text the Assistant reads go to {of}. Known secrets are masked.")
}

/// Why the last press did nothing.
#[component]
pub(super) fn ProblemNote(chat: Chat, id: &'static str) -> impl IntoView {
    move || {
        chat.problem.get().map(|p| {
            let settings = p.profile.then(|| {
                ui! { " "<a href=chat.session.link("/settings", "ai")>"Open Settings → AI"</a> }
            });
            ui! { <div id=id class="callout err" role="alert">{icon(Icon::Warning)}<span>{p.text}{settings}</span></div> }
        })
    }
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
        <form class="chat-form" on:submit=submit>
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

#[cfg(test)]
mod tests {
    use super::*;

    /// AC18: the page names the profile whose provider gets the text.
    #[test]
    fn provider_notice_names_the_profile() {
        let notice = provider_notice(Some("corp"));
        assert!(notice.contains("Messages, memory and the hub text"));
        assert!(notice.contains("AI provider of profile \"corp\""));
        assert!(provider_notice(None).contains("the active profile"));
    }
}

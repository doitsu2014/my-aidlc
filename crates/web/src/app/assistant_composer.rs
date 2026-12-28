//! The message field with Send and Stop, and where the text goes.

use super::icon::{icon, Icon};
use super::{writes_elsewhere, Chat};
use crate::app::client;
use crate::app::settings::{rows_of, text};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::json;

/// As the server checks it.
const MESSAGE_CHARS: &str = "8000";

/// Where messages, memory and hub text go, and what of it is masked: only what the tools of the
/// Assistant read (`masked` in `assistant_tools.rs`).
fn provider_notice(profile: Option<&str>) -> String {
    let of = match profile {
        Some(name) => format!("profile \"{name}\""),
        None => "the active profile".to_owned(),
    };
    format!("Your messages and saved memory go to the AI provider of {of} as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked.")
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
    let send = || {
        ui! { <button type="submit" id="assistant-send" class="btn btn-primary chat-round" aria-label="Send" title="Send">{icon(Icon::Up)}</button> }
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
            <label for="assistant-text" class="sr-only">"Message (Enter sends, Shift+Enter starts a new line)"</label>
            <div class="chat-box">
                // The hidden copy of the text sets the height: the page's policy allows no style from a script.
                <div class="chat-grow" data-value=move || chat.draft.get()>
                    <textarea id="assistant-text" rows="1" maxlength=MESSAGE_CHARS aria-describedby="assistant-notice"
                        placeholder="Ask about this hub, or ask for a change" prop:value=move || chat.draft.get()
                        on:input=move |ev| chat.draft.set(event_target_value(&ev)) on:keydown=keys></textarea>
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
            "Your messages and saved memory go to the AI provider of profile \"machine\" as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked."
        );
        assert_eq!(
            provider_notice(None),
            "Your messages and saved memory go to the AI provider of the active profile as they are, with nothing masked. Hub text the Assistant reads goes there too, with known secrets masked."
        );
    }
}

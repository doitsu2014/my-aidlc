//! Why the chat is locked, what became of the last message, and the question before a session ends:
//! one notice above the message field. Also the line that says how the session is.

use super::icon::{icon, Icon};
use super::Chat;
use crate::app::client;
use crate::app::settings::text;
use crate::app::terminal::{self, Work};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::Value;

/// A session to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Opening {
    New,
    /// The chat whose session goes on.
    Reopen(String),
}

/// What a button of the notice does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    /// Starts it; a person is asked first when that ends another session.
    Start(Opening),
    /// Starts it although a session runs, and ends that one.
    EndAndStart(Opening),
    Cancel,
    OpenTerminal,
    HowToTurnOn,
}

/// The notice above the message field.
#[derive(Clone, Debug, Default, PartialEq)]
struct Notice {
    /// Class of its colour.
    tone: &'static str,
    /// It is read out at once.
    is_alert: bool,
    /// Something is being done: the words stand beside moving dots.
    waits: bool,
    heading: String,
    words: String,
    /// The buttons, the main one first when `has_main`.
    acts: Vec<(Act, &'static str)>,
    has_main: bool,
}

/// What the page knows, as far as the notice needs it.
struct Known<'a> {
    page: &'a Value,
    /// Empty when no chat is shown.
    chat: &'a str,
    opening: Option<&'a Opening>,
    asked: Option<&'a Opening>,
    /// The message that Claude did not get.
    returned: Option<&'a Value>,
    /// Its text is in the field again. Not when the hub hides a secret in it.
    has_text: bool,
    /// The next message is on its way to the hub. The hub keeps the returned one until it has it.
    is_sending: bool,
    newest: Option<&'a Value>,
    now_ms: f64,
    offset_min: i32,
}

const TO_TERMINAL: (Act, &str) = (Act::OpenTerminal, "Open Terminal view");

fn notice(known: &Known) -> Option<Notice> {
    let page = known.page;
    if page.is_null() {
        return None;
    }
    let is_session = !known.chat.is_empty() && page["session"] == known.chat;
    if let Some(asked) = known.asked {
        return Some(question(asked, is_session, terminal::work_of(page)));
    }
    let reason = page["lock"]["reason"].as_str().unwrap_or_default();
    let is_starting = reason == "starting" && !known.chat.is_empty();
    if let Some(opening) = known.opening {
        return Some(being_started(opening));
    } else if is_starting {
        return Some(being_started(&Opening::Reopen(known.chat.to_owned())));
    }
    if !reason.is_empty() {
        return Some(locked(reason, known));
    }
    if page["available"] == false {
        return Some(Notice {
            tone: "warn",
            heading: text(&page["reason"]),
            ..Notice::default()
        });
    }
    if let Some(message) = known.returned.filter(|_| !known.is_sending) {
        return Some(came_back(&message["reason"], known.chat, known.has_text));
    }
    let is_unsure = known
        .newest
        .is_some_and(|m| m["delivery"] == "not_confirmed");
    is_unsure.then(|| Notice {
        tone: "warn",
        heading: "Your last message may not have arrived.".into(),
        acts: vec![TO_TERMINAL],
        ..Notice::default()
    })
}

fn question(asked: &Opening, is_session: bool, work: Work) -> Notice {
    let (heading, label) = match asked {
        Opening::New => ("Start a new chat?", "Start new chat"),
        Opening::Reopen(_) if is_session => (
            match work {
                Work::WaitsForPerson => "Claude waits for your answer. Reopen this session?",
                Work::Working => "Claude is working. Reopen this session?",
                Work::Ready => "Reopen this session?",
            },
            "Reopen this session",
        ),
        Opening::Reopen(_) => ("Continue this chat?", "Continue this chat"),
    };
    let words = match (asked, is_session) {
        (Opening::New, true) => "Claude Code ends this session and starts a new one in the same terminal. This chat stays in the list, and you can open it again.",
        (Opening::New, false) => "Claude Code ends the session that runs and starts a new one in the same terminal. Its chat stays in the list, and you can open it again.",
        (Opening::Reopen(_), true) => "Claude Code ends and breaks off what it does now. Then it opens this session again, with its messages.",
        (Opening::Reopen(_), false) => "Claude Code ends the session that runs and opens this one in the same terminal. The other chat stays in the list, and you can open it again.",
    };
    Notice {
        tone: "warn",
        heading: heading.into(),
        words: words.into(),
        acts: vec![
            (Act::EndAndStart(asked.clone()), label),
            (Act::Cancel, "Cancel"),
        ],
        has_main: true,
        ..Notice::default()
    }
}

fn being_started(opening: &Opening) -> Notice {
    let words = match opening {
        Opening::New => "Starting Claude Code".to_owned(),
        Opening::Reopen(chat) => format!("Reopening session {}", terminal::short(chat)),
    };
    Notice {
        tone: "info",
        waits: true,
        words,
        ..Notice::default()
    }
}

/// Whether a session can be started on this machine now.
fn can_run(page: &Value) -> bool {
    page["state"] != "off" && page["state"] != "not_available"
}

fn locked(reason: &str, known: &Known) -> Notice {
    let lock = &known.page["lock"];
    let at = terminal::at_clock(lock["at_ms"].as_f64(), known.now_ms, known.offset_min);
    let (start, label) = match known.chat {
        "" => (Opening::New, "Start Claude Code"),
        chat => (Opening::Reopen(chat.to_owned()), "Reopen this session"),
    };
    let start = (Act::Start(start), label);
    let warns = |heading: String, acts: Vec<(Act, &'static str)>| Notice {
        tone: "warn",
        heading,
        has_main: matches!(acts.first(), Some((Act::Start(_), _))),
        acts,
        ..Notice::default()
    };
    match reason {
        "off" => warns(
            "Terminal view is off.".into(),
            vec![(Act::HowToTurnOn, "How to turn it on")],
        ),
        "no_terminal" | "no_claude" => {
            warns("Claude Code is not running.".into(), vec![start, TO_TERMINAL])
        }
        "starting" => warns(
            "Claude Code has not started a session yet.".into(),
            vec![TO_TERMINAL],
        ),
        "by_hand" => warns(
            "Claude Code was started by hand.".into(),
            vec![TO_TERMINAL],
        ),
        "ended" => warns(
            format!("Claude Code ended{at}. You can still read this chat."),
            vec![start, TO_TERMINAL],
        ),
        "hub_restarted" => warns(
            format!("The hub restarted{at}, and this ended the terminal. You can still read this chat."),
            vec![start],
        ),
        "claude_too_old" => warns(text(&lock["message"]), vec![start, TO_TERMINAL]),
        "mod_missing" => Notice {
            tone: "err",
            is_alert: true,
            heading: match known.page["state"] == "live" {
                true => "The chat lost its connection to Claude Code.",
                false => "The session did not open within 20 seconds.",
            }
            .into(),
            words: "Claude Code may ask something in Terminal view, or its hooks or mods are switched off.".into(),
            acts: vec![(start.0, "Try again"), TO_TERMINAL],
            ..Notice::default()
        },
        "old_chat" if !can_run(known.page) => Notice {
            tone: "info",
            heading: "This chat is read-only.".into(),
            words: match known.page["state"] == "off" {
                true => "It is from before Terminal view. Terminal view is off, so no new chat can start.",
                false => "It is from before Terminal view. Terminal view is not available on this system, so no new chat can start.",
            }
            .into(),
            ..Notice::default()
        },
        "old_chat" => Notice {
            tone: "info",
            heading: "This chat is read-only.".into(),
            words: "It is from before Terminal view. Start a new chat to go on.".into(),
            acts: vec![(Act::Start(Opening::New), "New chat")],
            ..Notice::default()
        },
        "other_chat" => Notice {
            tone: "info",
            heading: "Claude Code runs another chat now.".into(),
            words: "You can read this one. To write here, continue it.".into(),
            acts: vec![(start.0, "Continue this chat")],
            ..Notice::default()
        },
        // `not_available`, and any reason this page does not know.
        _ => warns(text(&lock["message"]), vec![TO_TERMINAL]),
    }
}

/// A message that Claude did not get; its text is in the field again.
fn came_back(reason: &Value, chat: &str, has_text: bool) -> Notice {
    let why = text(&reason["message"]);
    const HIDDEN: &str = "It holds a secret that is hidden here, so its text is not back in the box. Write it again.";
    let still = if has_text {
        "Your message is still here."
    } else {
        HIDDEN
    };
    match reason["code"].as_str() {
        Some("stopped") => Notice {
            heading: "Stopped.".into(),
            words: match has_text {
                true => why,
                false => format!("Your waiting message was not sent. {HIDDEN}"),
            },
            ..Notice::default()
        },
        Some("esc") => Notice {
            tone: "warn",
            is_alert: true,
            heading: "Not sent.".into(),
            words: format!("{why} {still}"),
            acts: vec![
                (
                    Act::Start(Opening::Reopen(chat.to_owned())),
                    "Reopen this session",
                ),
                TO_TERMINAL,
            ],
            ..Notice::default()
        },
        _ => Notice {
            tone: "warn",
            is_alert: true,
            heading: "Not sent.".into(),
            words: format!("{why} {still}"),
            ..Notice::default()
        },
    }
}

#[component]
pub(super) fn NoticeCard(chat: Chat) -> impl IntoView {
    let now = Memo::new(move |_| {
        let (opening, asked) = (chat.opening.get(), chat.asked.get());
        let returned = chat.returned.get();
        let newest = chat.messages.with(|m| m.last().cloned());
        let is_sending = chat.pending.with(Option::is_some);
        chat.page.with(|page| {
            chat.id.with(|id| {
                notice(&Known {
                    page,
                    chat: id,
                    opening: opening.as_ref(),
                    asked: asked.as_ref(),
                    returned: returned.as_ref(),
                    has_text: returned.as_ref().is_none_or(|m| chat.original(m).is_some()),
                    is_sending,
                    newest: newest.as_ref(),
                    now_ms: client::now_ms(),
                    offset_min: client::tz_offset_min(),
                })
            })
        })
    });
    let card = move || now.get().map(|notice| drawn(chat, notice));
    // It takes the focus when the button that was pressed goes away.
    ui! { <div id="chat-notice" class="chat-notice" tabindex="-1">{card}</div> }.into_any()
}

fn drawn(chat: Chat, notice: Notice) -> AnyView {
    let role = if notice.is_alert { "alert" } else { "status" };
    let class = format!("callout {}", notice.tone);
    if notice.waits {
        return ui! { <div class=class role=role><p class="chat-live">{terminal::dots()}{notice.words}</p></div> }
            .into_any();
    }
    let has_main = notice.has_main;
    let acts = notice.acts.into_iter().enumerate();
    let acts = acts
        .map(|(i, (act, label))| {
            let class = match has_main && i == 0 {
                true => "btn btn-sm btn-primary",
                false => "btn btn-sm",
            };
            ui! { <button type="button" class=class on:click=move |_| carry_out(chat, act.clone())>{label}</button> }
        })
        .collect_view();
    let sign = (!notice.tone.is_empty()).then(|| icon(Icon::Warning));
    ui! {
        <div class=class role=role>
            {sign}
            <div class="cbody"><b>{notice.heading}</b>" "{notice.words}<div class="acts">{acts}</div></div>
        </div>
    }
    .into_any()
}

fn carry_out(chat: Chat, act: Act) {
    match act {
        Act::Start(opening) => chat.start_or_ask(opening),
        Act::EndAndStart(opening) => {
            chat.start(opening, true);
            client::focus("chat-notice");
        }
        Act::Cancel => {
            chat.asked.set(None);
            client::focus_first_of(&["chat-new"]);
        }
        Act::OpenTerminal | Act::HowToTurnOn => chat.open_terminal(),
    }
}

/// The heading and the words of a chat without messages.
pub(super) fn welcome_words(page: &Value) -> (&'static str, &'static str) {
    match page["lock"]["reason"].as_str().unwrap_or_default() {
        "off" => ("The chat is locked", "The chat runs on a Claude Code session in Terminal view, and Terminal view is off on this machine. Old chats can still be read."),
        "not_available" => ("The chat is locked", "The chat runs on a Claude Code session in Terminal view, and Terminal view is not available on this system. Old chats can still be read."),
        "no_terminal" => ("No Claude Code session", "No terminal is open. Start Claude Code to open one and use the chat."),
        "no_claude" | "ended" | "hub_restarted" => ("No Claude Code session", "Claude Code does not run in a terminal. Start it to use the chat."),
        "starting" => ("Claude Code is starting", "It may ask something first, for example whether you trust its work folder. Answer that in Terminal view."),
        "by_hand" => ("This session cannot be shown here", "Claude Code runs in the terminal, but it was started with claude. The chat can follow only a session that was started with the button or with dtech-aidlc-web claude."),
        "claude_too_old" => ("This Claude Code is too old", "The chat needs a newer version. Update Claude Code, then start it again."),
        "mod_missing" => ("The chat is not connected", "Claude Code was started, but it did not report to the hub."),
        _ => ("What should we do?", "This is the same session as in Terminal view. Claude can work on this machine with your rights. Changes to tasks and intents are proposals that you confirm here."),
    }
}

/// Whether "New chat" can do something: not while nothing can be started, and not where the notice
/// already has the button that starts a session.
pub(super) fn can_start_new(chat: Chat) -> bool {
    if chat.is_loading() || chat.opening.with(Option::is_some) {
        return false;
    }
    match chat.lock().as_str() {
        "" | "ended" | "hub_restarted" | "old_chat" | "other_chat" => {
            chat.page.with(|p| p["available"] != false && can_run(p))
        }
        "no_terminal" | "no_claude" | "claude_too_old" | "mod_missing" => !chat.is_new(),
        _ => false,
    }
}

/// The marks under the title: their class and words.
fn marks(page: &Value, chat: &str) -> Vec<(&'static str, &'static str)> {
    if page.is_null() {
        return vec![];
    }
    let first = match page["lock"]["reason"].as_str().unwrap_or_default() {
        "" => match terminal::work_of(page) {
            Work::Ready => ("badge ok", "Claude Code: ready"),
            Work::Working => ("badge info", "Claude Code: working"),
            Work::WaitsForPerson => ("badge warn", "Claude Code: waiting for you"),
        },
        "ended" | "hub_restarted" => ("badge", "Claude Code: ended"),
        "old_chat" => ("badge", "Read-only"),
        "starting" if !chat.is_empty() => ("badge", "Claude Code: ended"),
        _ => ("badge", "Locked"),
    };
    // That it asks is nothing to warn of; every other mode is said here too.
    let differs = page["mode"] != "manual" && page["session"] == chat;
    let mode = differs.then(|| terminal::prompts_mark(&page["mode"]));
    std::iter::once(first).chain(mode.flatten()).collect()
}

/// How the session of this chat is, and which one it is.
#[component]
pub(super) fn SessionLine(chat: Chat) -> impl IntoView {
    let marks = Memo::new(move |_| chat.page.with(|p| chat.id.with(|id| marks(p, id))));
    let shown = move || {
        let all = marks.get().into_iter();
        all.map(|(class, words)| ui! { <span class=class>{words}</span> })
            .collect_view()
    };
    let session = move || {
        let has_one = !chat.is_new() && !chat.is_loading() && chat.lock() != "old_chat";
        has_one.then(|| {
            let id = chat.id.get();
            ui! { <span title=id.clone()>"Session "<code>{terminal::short(&id)}</code></span> }
        })
    };
    ui! { <div class="chat-session">{shown}{session}</div> }.into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of<'a>(page: &'a Value, chat: &'a str) -> Known<'a> {
        Known {
            page,
            chat,
            opening: None,
            asked: None,
            returned: None,
            has_text: true,
            is_sending: false,
            newest: None,
            now_ms: 0.0,
            offset_min: 0,
        }
    }

    fn locked_by(reason: &str, chat: &str) -> Notice {
        let page = json!({"session": "c", "lock": {"reason": reason, "message": "From the hub."}});
        notice(&of(&page, chat)).unwrap()
    }

    fn labels(notice: &Notice) -> Vec<&'static str> {
        notice.acts.iter().map(|(_, label)| *label).collect()
    }

    /// AC3: every reason says why, and offers what helps.
    #[test]
    fn notice_for_each_lock_reason_has_its_text_and_actions() {
        for (reason, chat, heading, acts) in [
            (
                "off",
                "",
                "Terminal view is off.",
                vec!["How to turn it on"],
            ),
            (
                "not_available",
                "",
                "From the hub.",
                vec!["Open Terminal view"],
            ),
            (
                "no_terminal",
                "",
                "Claude Code is not running.",
                vec!["Start Claude Code", "Open Terminal view"],
            ),
            (
                "no_claude",
                "",
                "Claude Code is not running.",
                vec!["Start Claude Code", "Open Terminal view"],
            ),
            (
                "starting",
                "",
                "Claude Code has not started a session yet.",
                vec!["Open Terminal view"],
            ),
            (
                "by_hand",
                "",
                "Claude Code was started by hand.",
                vec!["Open Terminal view"],
            ),
            (
                "claude_too_old",
                "",
                "From the hub.",
                vec!["Start Claude Code", "Open Terminal view"],
            ),
            (
                "mod_missing",
                "c",
                "The session did not open within 20 seconds.",
                vec!["Try again", "Open Terminal view"],
            ),
            (
                "ended",
                "c",
                "Claude Code ended. You can still read this chat.",
                vec!["Reopen this session", "Open Terminal view"],
            ),
            (
                "hub_restarted",
                "c",
                "The hub restarted, and this ended the terminal. You can still read this chat.",
                vec!["Reopen this session"],
            ),
            (
                "old_chat",
                "old",
                "This chat is read-only.",
                vec!["New chat"],
            ),
            (
                "other_chat",
                "b",
                "Claude Code runs another chat now.",
                vec!["Continue this chat"],
            ),
            (
                "a newer reason",
                "c",
                "From the hub.",
                vec!["Open Terminal view"],
            ),
        ] {
            let got = locked_by(reason, chat);
            assert_eq!(
                (got.heading.as_str(), labels(&got)),
                (heading, acts),
                "{reason}"
            );
        }
    }

    #[test]
    fn notice_names_the_time_of_the_end() {
        let page = json!({"session": "c", "lock": {"reason": "ended", "at_ms": 33_360_000.0}});
        let got = notice(&of(&page, "c")).unwrap();
        assert_eq!(
            got.heading,
            "Claude Code ended at 09:16. You can still read this chat."
        );
    }

    #[test]
    fn notice_asks_before_a_session_ends() {
        let page = json!({"session": "c", "mode": "manual", "lock": null});
        let ask = |asked: &Opening, chat: &str| {
            let asked = Some(asked);
            notice(&Known {
                asked,
                ..of(&page, chat)
            })
            .unwrap()
        };
        let new = ask(&Opening::New, "c");
        assert_eq!(new.heading, "Start a new chat?");
        assert_eq!(labels(&new), ["Start new chat", "Cancel"]);
        let other = ask(&Opening::Reopen("b".into()), "b");
        assert_eq!(other.heading, "Continue this chat?");
        assert_eq!(
            other.acts[0].0,
            Act::EndAndStart(Opening::Reopen("b".into()))
        );
    }

    #[test]
    fn notice_of_a_message_that_came_back_says_why() {
        let page = json!({"session": "c", "mode": "manual", "lock": null});
        let back = |code: &str| {
            let returned = json!({"reason": {"code": code, "message": "Why."}});
            notice(&Known {
                returned: Some(&returned),
                ..of(&page, "c")
            })
            .unwrap()
        };
        let stopped = back("stopped");
        assert_eq!(
            (stopped.heading.as_str(), stopped.words.as_str()),
            ("Stopped.", "Why.")
        );
        let esc = back("esc");
        assert!(esc.is_alert && esc.words.ends_with("Your message is still here."));
        assert_eq!(labels(&esc), ["Reopen this session", "Open Terminal view"]);
        assert_eq!(labels(&back("refused")), Vec::<&str>::new());
        assert_eq!(notice(&of(&page, "c")), None, "nothing to say");
    }

    #[test]
    fn notice_of_a_message_that_came_back_goes_when_the_next_one_is_sent() {
        let page = json!({"session": "c", "mode": "manual", "lock": null});
        let returned = json!({"reason": {"code": "refused", "message": "Why."}});
        let shown = |is_sending| {
            notice(&Known {
                returned: Some(&returned),
                is_sending,
                ..of(&page, "c")
            })
        };
        assert!(shown(false).is_some(), "its text is in the field");
        assert_eq!(shown(true), None, "the field is empty by now");
    }

    #[test]
    fn notice_asks_before_work_of_the_same_session_is_broken_off() {
        for (page, heading) in [
            (
                json!({"session": "c", "busy": "c"}),
                "Claude is working. Reopen this session?",
            ),
            (
                json!({"session": "c", "permission": {}}),
                "Claude waits for your answer. Reopen this session?",
            ),
        ] {
            let asked = Opening::Reopen("c".into());
            let got = notice(&Known {
                asked: Some(&asked),
                ..of(&page, "c")
            })
            .unwrap();
            assert_eq!(got.heading, heading);
            assert_eq!(labels(&got), ["Reopen this session", "Cancel"]);
        }
    }

    #[test]
    fn notice_of_a_hidden_message_does_not_say_that_its_text_is_back() {
        let page = json!({"session": "c", "mode": "manual", "lock": null});
        for code in ["stopped", "esc", "refused"] {
            let returned =
                json!({"reason": {"code": code, "message": "Why. It is back in the box."}});
            let got = notice(&Known {
                returned: Some(&returned),
                has_text: false,
                ..of(&page, "c")
            })
            .unwrap();
            assert!(got.words.ends_with("Write it again."), "{}", got.words);
            assert!(!got.words.contains("still here"), "{}", got.words);
        }
    }

    #[test]
    fn notice_of_a_lost_connection_names_no_20_seconds() {
        let page = json!({"session": "c", "state": "live", "lock": {"reason": "mod_missing"}});
        let got = notice(&of(&page, "c")).unwrap();
        assert_eq!(got.heading, "The chat lost its connection to Claude Code.");
    }

    #[test]
    fn notice_of_an_old_chat_offers_no_new_one_that_cannot_start() {
        for (state, why) in [
            ("off", "Terminal view is off"),
            ("not_available", "not available"),
        ] {
            let page = json!({"state": state, "lock": {"reason": "old_chat"}});
            let got = notice(&of(&page, "old")).unwrap();
            assert_eq!(labels(&got), Vec::<&str>::new());
            assert!(got.words.contains(why), "{}", got.words);
        }
    }

    #[test]
    fn notice_shows_that_a_session_is_being_reopened() {
        let chat = "3f2a9c1e-0000";
        let page = json!({"session": chat, "mode": "manual", "lock": {"reason": "starting"}});
        let got = notice(&of(&page, chat)).unwrap();
        assert!(
            got.waits && got.words == "Reopening session 3f2a9c1e",
            "{got:?}"
        );
    }

    #[test]
    fn marks_say_how_the_session_is() {
        let words = |page: Value| {
            marks(&page, "c")
                .into_iter()
                .map(|(_, w)| w)
                .collect::<Vec<_>>()
        };
        assert_eq!(words(json!({"lock": null})), ["Claude Code: ready"]);
        assert_eq!(
            words(json!({"lock": null, "busy": "c"})),
            ["Claude Code: working"]
        );
        assert_eq!(
            words(json!({"lock": null, "busy": "c", "question": {}})),
            ["Claude Code: waiting for you"]
        );
        assert_eq!(
            words(json!({"lock": {"reason": "ended"}})),
            ["Claude Code: ended"]
        );
        assert_eq!(
            words(json!({"lock": {"reason": "old_chat"}})),
            ["Read-only"]
        );
        assert_eq!(words(json!({"lock": {"reason": "off"}})), ["Locked"]);
        assert_eq!(
            words(json!({"lock": null, "mode": "skip", "session": "c"})),
            ["Claude Code: ready", "Permission prompts skipped"]
        );
        assert_eq!(
            words(json!({"lock": null, "mode": "auto", "session": "c"})),
            ["Claude Code: ready", "Auto mode: acts without asking you"]
        );
        assert_eq!(
            words(json!({"lock": null, "mode": "manual", "session": "c"})),
            ["Claude Code: ready"]
        );
        assert_eq!(words(Value::Null), Vec::<&str>::new());
    }
}

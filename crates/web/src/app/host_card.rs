//! The card of a host command: what would run, where and as whom, and what came of it. A command
//! runs only after "Run this command", with exactly the text this card shows.

use super::icon::{icon, Icon};
use super::log::{card_head, row, with_prompt, Entry, Look};
use super::{Chat, API};
use crate::app::client::{self, page_hidden, spawn, CopyButton, NavLink};
use crate::app::palette::next_tick;
use crate::app::settings::{rows_of, text};
use crate::app::ui;
use leptos::prelude::*;
use serde_json::{json, Value};

/// How often a running command is looked at.
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// The state of the card: the one of the command once it was confirmed, else of the proposal.
fn state_of(proposal: &Value) -> String {
    let ran = proposal["host"]["state"].as_str();
    text(&ran.map_or_else(|| proposal["state"].clone(), Value::from))
}

/// Each state has its own word, icon and frame. A state this page does not know is unknown.
fn look(state: &str, exit: Option<i64>) -> Look {
    let (word, icon, tone, frame) = match state {
        "open" => ("Needs your decision".into(), Icon::Ask, "warn", "open"),
        "running" => ("Running".into(), Icon::Again, "info", "running"),
        "done" => match exit {
            Some(0) => ("Done, exit code 0".into(), Icon::Check, "ok", "done"),
            Some(n) => (
                format!("Done, exit code {n}"),
                Icon::Warning,
                "warn",
                "done",
            ),
            None => ("Done".into(), Icon::Check, "ok", "done"),
        },
        "stopped" => ("Stopped".into(), Icon::Stop, "warn", "ended"),
        "timed_out" => ("Time limit reached".into(), Icon::Clock, "warn", "ended"),
        "output_limit" => ("Output limit reached".into(), Icon::Down, "warn", "ended"),
        "interrupted" => ("Interrupted".into(), Icon::Warning, "warn", "unknown"),
        "failed" => ("Not run".into(), Icon::Cross, "err", "failed"),
        "dismissed" => ("Dismissed".into(), Icon::Minus, "", "dismissed"),
        "expired" => ("Expired".into(), Icon::Clock, "", "expired"),
        _ => ("Result unknown".into(), Icon::Ask, "warn", "unknown"),
    };
    Look {
        word,
        icon,
        tone,
        frame,
    }
}

/// `90` as "90 seconds", `120` as "2 minutes".
fn length(seconds: u64) -> String {
    let (n, unit) = match seconds {
        s if s > 0 && s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// What a person needs to know beside the command, in full.
fn facts(action: &Value, machine: &Value) -> Vec<(&'static str, String)> {
    let limit = action["limit_s"].as_u64().unwrap_or_default();
    let (user, on) = (text(&machine["user"]), text(&machine["machine"]));
    vec![
        ("Runs in", text(&action["folder"])),
        ("Runs as", format!("{user}, on {on}")),
        ("Shell", text(&machine["shell"])),
        ("Time limit", length(limit)),
        ("Reason given", text(&action["reason"])),
    ]
}

/// What happened, for a command that has no plain result.
fn explains(state: &str, error: &str, reason: &str) -> Option<String> {
    let ended = "All its processes have ended.";
    let whole = error.contains("could not be ended");
    Some(match state {
        "stopped" | "timed_out" | "output_limit" if whole => error.to_owned(),
        "stopped" | "timed_out" | "output_limit" => format!("{error} {ended}"),
        "failed" => error.to_owned(),
        "interrupted" => {
            let who = match reason {
                "supervisor_lost" => "The process that watches this command ended unexpectedly.",
                _ => "The hub stopped while this command ran.",
            };
            let rest = if whole { error } else { ended };
            format!("{who} {rest} What it had already changed stays.")
        }
        "dismissed" => "Dismissed. Nothing ran.".to_owned(),
        "expired" => "Expired after 15 minutes. Nothing ran; ask for it again.".to_owned(),
        "open" | "running" | "done" => return None,
        _ => "Look at the folder before you ask for it again: it may have run.".to_owned(),
    })
}

/// The exact command and what is known about it. Nothing is cut: a person decides by it.
#[component]
fn Command(action: Value, machine: Value) -> impl IntoView {
    let facts = facts(&action, &machine)
        .into_iter()
        .map(|(name, value)| ui! { <div><dt>{name}</dt><dd>{value}</dd></div> })
        .collect_view();
    ui! {
        <div>
            <div class="text-xs text-muted">"Exact command"</div>
            <pre class="host-cmd" tabindex="0" aria-label="Exact command">{text(&action["command"])}</pre>
        </div>
        <dl class="proposal-fields">{facts}</dl>
    }
}

/// A proposed host command and, once it was confirmed, its result.
#[component]
pub(super) fn HostCard(chat: Chat, id: i64) -> impl IntoView {
    let proposal = Memo::new(move |_| chat.page.with(|p| row(&rows_of(&p["proposals"]), id)));
    let action = Memo::new(move |_| proposal.with(|p| p["action"].clone()));
    let machine = Memo::new(move |_| chat.page.with(|p| p["machine"].clone()));
    let state = Memo::new(move |_| proposal.with(state_of));
    let exit = Memo::new(move |_| proposal.with(|p| p["host"]["exit"].as_i64()));
    let ran = Memo::new(move |_| proposal.with(|p| p["host"].is_object()));
    // The newest answer about the confirmed command: seconds, output, what went wrong.
    let run = RwSignal::new(Value::Null);
    follow(chat, id, state, ran, run);

    let entry = Entry::Action(id);
    let decides = Memo::new(move |_| chat.decides(&entry));
    let card = format!("proposal-{id}");
    let to_card = {
        let card = card.clone();
        move || client::focus(&card)
    };
    let decide = {
        let to_card = to_card.clone();
        move |body: Value, what: &'static str| {
            chat.decide(Entry::Action(id), format!("actions/{id}"), body, what);
            // The buttons go away.
            to_card();
        }
    };
    let head = move || {
        card_head(
            "Run a command on this machine",
            look(&state.get(), exit.get()),
        )
    };
    let command = move || ui! { <Command action=action.get() machine=machine.get()/> };
    let waiting = move || {
        // Exactly what is on the card now.
        let shown = action.with(
            |a| json!({"command": a["command"], "folder": a["folder"], "limit_s": a["limit_s"]}),
        );
        let (run, not) = (decide.clone(), decide.clone());
        let confirm = move |_| {
            let body = json!({"decision": "confirm", "shown": shown.clone()});
            run(body, "Not run")
        };
        let dismiss = move |_| not(json!({"decision": "dismiss"}), "Not dismissed");
        let says = move || match decides.get() {
            true => "Checking the protection…",
            false => "Nothing runs until you confirm. Expires 15 minutes after it was proposed.",
        };
        ui! {
            <p class="m-0 text-xs text-muted">{says}</p>
            <div class="acts">
                <button type="button" class="btn btn-primary" disabled=decides on:click=confirm>"Run this command"</button>
                <button type="button" class="btn" disabled=decides on:click=dismiss>"Do not"</button>
            </div>
        }
    };
    let is = move |wanted: &'static str| state.with(|s| s == wanted);
    let stopping = RwSignal::new(false);
    let running = move || {
        let to_card = to_card.clone();
        let stop = move |_| {
            stopping.set(true);
            let path = format!("host-actions/{id}/stop");
            chat.write_then("POST", path, json!({}), "Not stopped", move || {
                let _ = stopping.try_set(false);
            });
            to_card();
        };
        let seconds = move || run.with(|r| length(r["seconds"].as_u64().unwrap_or_default()));
        ui! {
            <p class="m-0">"Running for "{seconds}</p>
            <OutputText run label="Output so far" none="No output to show yet."/>
            <p class="m-0 text-xs text-muted">"The newest 512 bytes show only when it ends, so that no part of a secret shows."</p>
            <div class="acts"><button type="button" class="btn btn-danger" disabled=stopping on:click=stop>{icon(Icon::Stop)}"Stop"</button></div>
        }
    };
    let note = move || {
        let error = proposal.with(|p| text(&p["error"]));
        let reason = proposal.with(|p| text(&p["reason"]));
        let state = state.get();
        let words = explains(&state, &error, &reason)?;
        let failed = state == "failed";
        let code = (failed || state == "interrupted")
            .then(|| ui! { <span class="text-xs">" Code: "{reason}</span> });
        let link = failed.then(|| {
            ui! { <div class="acts"><NavLink class="btn btn-sm" href="/settings#host-control">"Open Settings, Host control"</NavLink></div> }
        });
        let class = if failed { "host-note bad" } else { "host-note" };
        Some(ui! { <div class=class><p class="m-0">{words}{code}</p>{link}</div> })
    };
    let has_ended = move || ran.get() && !is("running") && !is("failed");
    let body = move || {
        if is("open") {
            waiting().into_any()
        } else if is("running") {
            running().into_any()
        } else {
            ui! { {note}<Show when=has_ended><Result chat id run/></Show> }.into_any()
        }
    };
    // Said when it changes, and not at every second.
    let said = move || look(&state.get(), exit.get()).word;
    let class = move || format!("proposal host {}", look(&state.get(), exit.get()).frame);
    ui! {
        <article class=class id=card tabindex="-1" aria-label="Proposed host command">
            {head}
            <p class="sr-only" role="status">{said}</p>
            <div class="proposal-bd">{command}{body}</div>
        </article>
    }
    .into_any()
}

/// Reads the confirmed command: once when its state changes, and every second while it runs.
fn follow(chat: Chat, id: i64, state: Memo<String>, ran: Memo<bool>, run: RwSignal<Value>) {
    let read = move || {
        spawn(async move {
            let path = format!("{API}/host-actions/{id}");
            let Ok(got) = chat.session.get(&path).await else {
                return;
            };
            let ended = got["state"] != "running";
            let _ = run.try_set(got);
            // The page has the state of the card.
            if ended && state.try_with_untracked(|s| s == "running") == Some(true) {
                chat.read().await;
            }
        });
    };
    Effect::new(move |_| {
        if !ran.get() {
            return;
        }
        read();
        if state.with(|s| s == "running") {
            let look = move || {
                if !page_hidden() {
                    read();
                }
            };
            if let Ok(h) = set_interval_with_handle(look, LOOK) {
                on_cleanup(move || h.clear());
            }
        }
    });
}

/// The output as text; how much is missing is a line in it.
#[component]
fn OutputText(run: RwSignal<Value>, label: &'static str, none: &'static str) -> impl IntoView {
    let output = Memo::new(move |_| run.with(|r| text(&r["output"])));
    let empty = move || output.with(String::is_empty);
    ui! {
        <Show when=move || !empty() fallback=move || ui! { <p class="m-0 text-xs text-muted">{none}</p> }>
            <pre class="host-out" tabindex="0" aria-label=label>{output}</pre>
        </Show>
    }
}

/// The output of an ended command, and what a person can do with it.
#[component]
fn Result(chat: Chat, id: i64, run: RwSignal<Value>) -> impl IntoView {
    let output = Memo::new(move |_| run.with(|r| text(&r["output"])));
    let took = move || run.with(|r| length(r["seconds"].as_u64().unwrap_or_default()));
    let ask = move |_| {
        let words = format!("Read the result of host command {id} and explain it.");
        chat.draft.update(|d| *d = with_prompt(d, &words));
        next_tick(|| client::focus("assistant-text"));
    };
    let copy = move || {
        let whole = output.get();
        (!whole.is_empty()).then(|| ui! { <CopyButton label="Copy output" text=whole/> })
    };
    ui! {
        <OutputText run label="Output" none="No output."/>
        <p class="m-0 text-xs text-muted">"Took "{took}". Known secrets are masked."</p>
        <div class="acts">{copy}<button type="button" class="btn btn-sm" on:click=ask>"Ask about this result"</button></div>
        <p class="m-0 text-xs text-muted">"The Assistant reads the output only after your next message in this chat. It then goes to your AI provider."</p>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATES: [&str; 11] = [
        "open",
        "running",
        "done",
        "stopped",
        "timed_out",
        "output_limit",
        "interrupted",
        "failed",
        "dismissed",
        "expired",
        "claimed",
    ];

    /// AC26: a state is in words, and no two look the same.
    #[test]
    fn each_state_has_its_own_word_and_icon() {
        let looks = STATES.map(|s| look(s, None));
        for (i, a) in looks.iter().enumerate() {
            assert!(!a.word.is_empty());
            for b in &looks[i + 1..] {
                assert_ne!(a.word, b.word);
                assert!(
                    a.icon != b.icon || a.frame != b.frame,
                    "{} {}",
                    a.word,
                    b.word
                );
            }
        }
        assert_eq!(look("done", Some(3)).word, "Done, exit code 3");
        assert_eq!(look("later", None).word, "Result unknown");
    }

    /// The command's own state counts: an older hub calls a running one "claimed".
    #[test]
    fn state_is_the_one_of_the_command_once_it_was_confirmed() {
        let open = json!({"state": "open", "host": null});
        assert_eq!(state_of(&open), "open");
        let runs = json!({"state": "claimed", "host": {"state": "running"}});
        assert_eq!(state_of(&runs), "running");
    }

    #[test]
    fn length_is_in_whole_minutes_or_in_seconds() {
        let all = [0, 1, 59, 60, 90, 120, 1_800].map(length);
        let want = [
            "0 seconds",
            "1 second",
            "59 seconds",
            "1 minute",
            "90 seconds",
            "2 minutes",
            "30 minutes",
        ];
        assert_eq!(all, want);
    }

    /// A process that is still there is never hidden behind "All its processes have ended".
    #[test]
    fn explains_says_when_a_process_is_left() {
        let left = "Stopped by a person after 4 seconds. Some of its processes could not be ended.";
        assert_eq!(explains("stopped", left, "").unwrap(), left);
        let left = "Some of its processes could not be ended.";
        let words = explains("interrupted", left, "supervisor_lost").unwrap();
        assert!(
            words.contains(left) && !words.contains("All its"),
            "{words}"
        );
        let words = explains("timed_out", "Stopped.", "").unwrap();
        assert!(words.ends_with("All its processes have ended."));
        for state in STATES {
            let plain = matches!(state, "open" | "running" | "done");
            assert_eq!(explains(state, "x", "").is_none(), plain, "{state}");
        }
    }
}

#[cfg(all(test, feature = "ssr"))]
mod ssr_tests {
    use super::*;
    use crate::app::{render, Mode};

    /// AC5: a command of 8,000 characters and every other field are on the card in full, as text.
    #[test]
    fn command_is_shown_whole() {
        let command = format!("echo '<b>' {}END", "x".repeat(7_986));
        assert_eq!(command.len(), 8_000);
        let action = json!({"kind": "host_command", "command": command,
            "folder": "/home/me/files", "limit_s": 90, "reason": "Because of this."});
        let machine = json!({"user": "me", "machine": "box", "shell": "/bin/bash"});
        let html = render(Mode::Hub, move || ui! { <Command action machine/> });
        assert!(html.contains("&lt;b&gt;") && !html.contains("<b>"));
        assert!(html.contains(&format!("{}END<", "x".repeat(7_986))));
        for words in [
            "/home/me/files",
            "me, on box",
            "/bin/bash",
            "90 seconds",
            "Because of this.",
        ] {
            assert!(html.contains(words), "{words}");
        }
    }
}

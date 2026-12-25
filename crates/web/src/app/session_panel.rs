//! The hub session of an intent on the Run log tab: context, state, model and compactions of the
//! main session and of each subagent that works.

use super::client::spawn;
use super::format::{compact_off_text, compaction_text, context_text, dur};
use super::intent_state::IntentUi;
use super::settings::{rows_of, text};
use super::ui;
use leptos::prelude::*;
use serde_json::{json, Value};

const POLL: std::time::Duration = std::time::Duration::from_millis(1500);

/// Reads the session view at each load of the page and change of the run's state, and every 1.5 s while it runs.
pub fn follow(cx: IntentUi) {
    let state = Memo::new(move |_| cx.intent.with(|s| text(&s["runner"]["state"])));
    let running = Memo::new(move |_| state.with(|s| s == "running"));
    Effect::new(move |_| {
        state.track();
        if cx.loads.get() > 0 {
            read(cx);
        }
    });
    Effect::new(move |_| {
        if running.get() {
            if let Ok(h) = set_interval_with_handle(move || read(cx), POLL) {
                on_cleanup(move || h.clear());
            }
        }
    });
}

/// One read; a failed one keeps what is shown, the next one follows.
pub fn read(cx: IntentUi) {
    spawn(async move {
        if let Ok(view) = cx.session().get(&cx.path("session")).await {
            // The page may be gone by now.
            let _ = cx.live.try_set(view);
        }
    });
}

#[component]
pub fn SessionPanel(cx: IntentUi) -> impl IntoView {
    let session = move || {
        cx.live.with(|live| {
            let session = &live["session"];
            let reason = live["reason"]
                .as_str()
                .map(|r| ui! { <p id="session-reason" class="m-0 label">{r.to_owned()}</p> });
            let agents = rows_of(&session["agents"])
                .iter()
                .map(|a| agent(a, session["session"].as_str()))
                .collect_view();
            ui! { {reason}{agents} }.into_any()
        })
    };
    let error = RwSignal::new(None::<String>);
    let state = Memo::new(move |_| {
        let result = cx.live.with(|live| {
            let parts = [
                compaction_text(&live["request"]),
                compact_off_text(live).map(|why| format!("Compact is not available: {why}")),
            ];
            parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
        });
        error.get().unwrap_or(result)
    });
    ui! {
        <section id="session" class="session" aria-label="Session">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <h3 class="m-0 text-sm font-semibold">"Session"</h3>
                <CompactButton cx error/>
            </div>
            <p id="compact-state" class="m-0 label" role="status">{state}</p>
            {session}
        </section>
    }
    .into_any()
}

/// Asks the working agents to compact; off while that is not possible.
#[component]
fn CompactButton(cx: IntentUi, error: RwSignal<Option<String>>) -> impl IntoView {
    let busy = RwSignal::new(false);
    let off = move || {
        busy.get()
            || cx
                .live
                .with(|live| !live.is_object() || live["compact_reason"].is_string())
    };
    let click = move |_| {
        busy.set(true);
        error.set(None);
        let path = cx.path("compact");
        spawn(async move {
            let got = cx.session().send("POST", &path, &json!({})).await;
            // The page may be gone by now.
            if busy.try_set(false).is_some() {
                return;
            }
            match got {
                Ok(view) => cx.live.set(view),
                Err(e) => {
                    error.set(Some(format!("Not requested: {e}")));
                    read(cx);
                }
            }
        });
    };
    ui! { <button type="button" id="compact" class="btn btn-sm" title="Asks the working agent to summarize its context at its next step. The stage keeps running." disabled=off on:click=click>"Compact"</button> }
        .into_any()
}

/// One agent; only the main session has a session id.
fn agent(a: &Value, session: Option<&str>) -> AnyView {
    let known = |v: &Value| v.as_str().unwrap_or("unknown").to_owned();
    let elapsed = a["elapsed_ms"]
        .as_f64()
        .map_or_else(|| "unknown".to_owned(), dur);
    let fact =
        |label: &'static str, value: String| ui! { <div><dt>{label}</dt><dd>{value}</dd></div> };
    let meter = a["percent"].as_u64().map(|p| {
        let label = format!("Context of {}", known(&a["name"]));
        ui! { <progress class="session-meter" max="100" value=p.min(100).to_string() aria-label=label></progress> }
    });
    let id = session
        .filter(|_| a["id"] == "main")
        .map(|s| ui! { <div><dt>"Session id"</dt><dd class="font-mono">{s.to_owned()}</dd></div> });
    ui! {
        <div class="session-agent">
            <div class="flex flex-wrap items-center gap-2">
                <strong class="text-sm">{known(&a["name"])}</strong>
                <span class="text-sm text-muted">{known(&a["state"])}</span>
            </div>
            {meter}
            <dl class="facts">
                {fact("Context", context_text(a))}
                {fact("Model", known(&a["model"]))}
                {fact("Running time", elapsed)}
                {fact("Compactions", a["compactions"].as_u64().map_or_else(|| "unknown".to_owned(), |n| n.to_string()))}
                {id}
            </dl>
        </div>
    }
    .into_any()
}

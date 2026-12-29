//! Settings, Updates: whether a newer version exists, the update of a direct install, and the
//! command for a hub in Docker. The hub does the work and says how far it is; this page asks it
//! again until that ends, also while the hub restarts, with the token it holds.

use super::client::{self, spawn, use_session, ApiError, CopyButton, Session};
use super::format::{fmt_ms, parse_ts, short_time};
use super::settings::{heading_with, text};
use super::{ui, APP_VERSION};
use leptos::prelude::*;
use serde_json::{json, Value};
use std::time::Duration;

/// How often the page asks while a check or an update runs, or while the hub does not answer.
const POLL: Duration = Duration::from_secs(1);
/// The part that says what happened. It has the focus after a press.
const STATE: &str = "update-state";

/// `GET /api/update` as last read. It is above the pages, because the sidebar shows it too.
#[derive(Clone, Copy)]
pub struct UpdateInfo(pub RwSignal<Option<Value>>);

impl UpdateInfo {
    pub async fn read(self, session: Session) -> Result<(), ApiError> {
        let view = session.get("/api/update").await?;
        // An equal answer builds nothing again, so a screen reader hears each state once.
        if self.0.with_untracked(|old| old.as_ref() != Some(&view)) {
            self.0.set(Some(view));
        }
        Ok(())
    }

    /// The version that a person can update to.
    pub fn offered(self) -> Option<String> {
        self.0
            .with(|v| v.as_ref().filter(|v| is_available(v)).map(latest))
    }
}

fn is_available(view: &Value) -> bool {
    view["news"] == "available"
}

fn is_updating(view: &Value) -> bool {
    view["update"]["state"] == "running"
}

fn latest(view: &Value) -> String {
    text(&view["latest"])
}

#[component]
pub fn UpdatesPanel() -> impl IntoView {
    let session = use_session();
    let info = expect_context::<UpdateInfo>();
    let problem = RwSignal::new(None::<ApiError>);
    let refused = RwSignal::new(None::<String>);
    let read = move || {
        spawn(async move {
            let _ = problem.try_set(info.read(session).await.err());
        });
    };
    let is_followed = Memo::new(move |_| {
        let is_busy = |v: &Value| v["checking"] == true || is_updating(v);
        info.0.with(|v| v.as_ref().is_some_and(is_busy))
            || problem.with(|p| *p == Some(ApiError::Network))
    });
    Effect::new(move |_| read());
    Effect::new(move |_| {
        if is_followed.get() {
            if let Ok(h) = set_interval_with_handle(read, POLL) {
                on_cleanup(move || h.clear());
            }
        }
    });
    let send = move |path: &'static str, body: Value| {
        refused.set(None);
        spawn(async move {
            match session.send("POST", path, &body).await {
                Ok(_) => read(),
                Err(e) => {
                    let _ = refused.try_set(Some(e.to_string()));
                }
            }
        });
    };
    let install = Callback::new(move |version: String| {
        send("/api/update/install", json!({ "version": version }));
        // The button goes away.
        client::focus(STATE);
    });
    let check = Callback::new(move |()| send("/api/update/check", json!({})));
    let trouble = move || {
        problem
            .get()
            .map(|e| trouble(&e, info.0.with(Option::is_some)))
    };
    ui! {
        {heading_with("Updates", ui! { <span class="badge plain">{move || info.0.with(|v| format!("This hub: {}", running(v.as_ref())))}</span> })}
        {trouble}
        <UpdateView view=info.0 refused install check/>
    }
}

/// The version of the hub: the one it says, else the one this page came with.
fn running(view: Option<&Value>) -> String {
    let said = view.and_then(|v| v["running"].as_str());
    said.unwrap_or(APP_VERSION).to_owned()
}

/// Why the page could not ask the hub. `is_known`: it did before.
fn trouble(e: &ApiError, is_known: bool) -> impl IntoView {
    let words = match e {
        ApiError::Network if is_known => {
            "The hub does not answer. This page reconnects by itself.".to_owned()
        }
        e => e.to_string(),
    };
    ui! { <p id="update-trouble" class="m-0 callout warn" role="status">{words}</p> }
}

/// The panel for one answer of the hub.
#[component]
fn UpdateView(
    #[prop(into)] view: Signal<Option<Value>>,
    /// Why the hub refused the last press.
    #[prop(into)]
    refused: Signal<Option<String>>,
    install: Callback<String>,
    check: Callback<()>,
) -> impl IntoView {
    // Without what changes during a check: the rest is not built again for it.
    let shown = Memo::new(move |_| {
        let mut shown = view.get()?;
        shown["checking"] = Value::Null;
        Some(shown)
    });
    let is_idle = Memo::new(move |_| view.with(|v| v.as_ref().is_some_and(|v| !is_updating(v))));
    let is_checking = move || view.with(|v| v.as_ref().is_some_and(|v| v["checking"] == true));
    let state = move || {
        let Some(v) = shown.get() else {
            return ui! { <p class="m-0 text-muted">"Reading…"</p> }.into_any();
        };
        if is_updating(&v) {
            return progress(&v["update"]).into_any();
        }
        let refused = refused.get().map(|why| {
            ui! { <div class="callout err font-normal text-text"><p class="m-0"><b>"Not updated."</b>" "{sentence(&why)}</p></div> }
        });
        ui! { {last_update(&v)}{refused}{news(&v)} }.into_any()
    };
    let offer = move || {
        let v = shown.get().filter(|v| is_available(v) && !is_updating(v))?;
        Some(match v["kind"].as_str() {
            Some("direct") => direct(latest(&v), install).into_any(),
            Some("docker") => docker(&v["docker"]).into_any(),
            _ => other(&v).into_any(),
        })
    };
    ui! {
        <div id=STATE tabindex="-1" role="status" class="flex flex-col gap-3">{state}</div>
        {offer}
        <Show when=move || is_idle.get()>
            <div class="flex flex-wrap gap-x-3 gap-y-2 items-center">
                <button id="update-check" type="button" class="btn" on:click=move |_| check.run(())>"Check now"</button>
                <span class="text-xs text-muted" role="status">{move || if is_checking() { "Checking…" } else { "The hub asks GitHub once a day. It sends no hub data." }}</span>
            </div>
        </Show>
    }
}

/// How far a running update is.
fn progress(update: &Value) -> impl IntoView {
    let (step, steps) = (text(&update["step"]), text(&update["steps"]));
    let words = format!(
        "Updating to {}: {} (step {step} of {steps})",
        text(&update["to"]),
        text(&update["label"])
    );
    ui! {
        <p class="m-0">{words}</p>
        <progress class="update-progress" max=steps value=step aria-label="Update progress"></progress>
        <p class="m-0 text-sm text-muted">"New sessions and commands wait until this ends."</p>
    }
}

/// How the last update ended, if that is not long ago.
fn last_update(v: &Value) -> Option<AnyView> {
    let update = &v["update"];
    let to = text(&update["to"]);
    match update["state"].as_str()? {
        "done" => {
            // This page is still the one of the version before.
            let reload = (to != APP_VERSION).then(|| {
                ui! { <div><button id="update-reload" type="button" class="btn btn-sm" on:click=move |_| client::reload_page()>"Reload this page"</button></div> }
            });
            Some(ui! {
                <div class="callout ok flex-col">
                    <p class="m-0"><b>{format!("Updated to {to}.")}</b>" Restart open Claude Code sessions, and run "<code>"dtech-aidlc install"</code>" in each project."</p>
                    {reload}
                </div>
            }
            .into_any())
        }
        "failed" => {
            let again =
                (is_available(v) && v["kind"] == "direct").then_some(" Press Update to try again.");
            let what = format!(
                "The update to {to} failed. Version {} is still running.",
                running(Some(v))
            );
            Some(
                ui! {
                    <div class="callout err font-normal text-text"><p class="m-0 break-words min-w-0"><b>{what}</b>" "{sentence(&text(&update["reason"]))}{again}</p></div>
                }
                .into_any(),
            )
        }
        _ => None,
    }
}

/// What the checks found.
fn news(v: &Value) -> impl IntoView {
    let at = |key: &str| {
        v[key]
            .as_str()
            .and_then(|ts| when(ts, client::now_ms(), client::tz_offset_min()))
    };
    let failed = v["error"].as_str().map(|why| {
        let last = at("good_at").map_or_else(
            || "No check has worked yet.".to_owned(),
            |at| format!("Last good check: {at}."),
        );
        let words = format!(
            "The check failed: {} The hub keeps working. {last}",
            sentence(why)
        );
        ui! { <p class="m-0 callout warn">{words}</p> }
    });
    let version = latest(v);
    let found = match v["news"].as_str() {
        // The failed check, or the update that just ended, says more.
        Some("up_to_date" | "not_checked") if failed.is_some() || v["update"]["state"] == "done" => {
            ().into_any()
        }
        Some("up_to_date") => {
            let at = at("checked_at").map(|at| format!(" Checked {at}."));
            ui! { <p class="m-0 callout ok">{format!("You have the latest version.{}", at.unwrap_or_default())}</p> }.into_any()
        }
        Some("not_ready") => ui! {
            <div class="callout info"><p class="m-0"><b>{format!("Version {version} is published, but its files are not ready yet.")}</b>" Check again later. "{notes(v)}</p></div>
        }
        .into_any(),
        Some("available") => {
            ui! { <p class="m-0"><b>{format!("Version {version} is available.")}</b>" "{notes(v)}</p> }.into_any()
        }
        _ => ui! { <p class="m-0 text-muted">"This hub has not looked for a newer version yet."</p> }.into_any(),
    };
    ui! { {failed}{found} }
}

fn notes(v: &Value) -> impl IntoView {
    let href = v["notes"].as_str().map(str::to_owned);
    href.map(|href| {
        ui! { <a href=href target="_blank" rel="noopener noreferrer">"Release notes"</a> }
    })
}

fn direct(version: String, install: Callback<String>) -> impl IntoView {
    let label = format!("Update to {version}");
    ui! {
        <p class="m-0 text-sm text-muted">"The hub downloads it, checks it, and restarts. Tasks, intents, chats and settings stay. The page reconnects by itself."</p>
        <div><button id="update-install" type="button" class="btn btn-primary" on:click=move |_| install.run(version.clone())>{label}</button></div>
    }
}

fn docker(docker: &Value) -> impl IntoView {
    let command = text(&docker["command"]);
    let port = command.contains("AIDLC_PORT=").then(|| {
        ui! { <p class="m-0 text-xs text-muted">"The port in the command is the one this hub uses now."</p> }
    });
    ui! {
        <p class="m-0">"This hub runs in Docker, so update it on the Docker host. Run this in the folder of your my-aidlc checkout:"</p>
        <pre id="update-command" class="command">{command.clone()}</pre>
        <div class="flex flex-wrap gap-2 items-center"><CopyButton label="Copy command" text=command/></div>
        {port}
        <div class="callout warn flex-col">
            <p class="m-0"><b>"Did you start this hub with "<code>"AIDLC_REPOS"</code>"?"</b>" Then put the same value in front of the command. The hub cannot see it. Without it, the container uses another folder and the board can look empty. To look it up, read the line that ends in "<code>"-> /repos"</code>":"</p>
            <pre id="update-lookup" class="command">{text(&docker["lookup"])}</pre>
        </div>
        <p class="m-0 text-sm text-muted">"Running sessions stop at the restart. Data in the volumes stays."</p>
    }
}

fn other(v: &Value) -> impl IntoView {
    ui! {
        <div class="callout info"><p class="m-0 break-words min-w-0"><b>"This hub cannot update itself."</b>" "{sentence(&text(&v["reason"]))}" "<a href=text(&v["manual"]) target="_blank" rel="noopener noreferrer">"Update by hand"</a></p></div>
    }
}

/// `text` with a full stop at its end.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.ends_with(['.', '!', '?']) {
        return text.to_owned();
    }
    format!("{text}.")
}

/// `today, 16:02`, `yesterday, 16:02` or `22 Dec, 16:02`, in local time.
fn when(ts: &str, now: f64, offset_min: i32) -> Option<String> {
    let ms = parse_ts(ts)?;
    let time = fmt_ms(ms, offset_min)[11..16].to_owned();
    let day = match short_time(ms, now, offset_min) {
        day if day == time => "today".to_owned(),
        day if day == "Yesterday" => "yesterday".to_owned(),
        day => day,
    };
    Some(format!("{day}, {time}"))
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::{render, Mode};

    /// The answer of a hub 2.43.0 that knows of 2.44.0, with the fields of `change`.
    fn view(change: Value) -> Value {
        let mut view = json!({"running": "2.43.0", "kind": "direct", "reason": null, "news": "available",
            "latest": "2.44.0", "notes": "/notes", "manual": "/by-hand",
            "docker": null, "checking": false, "checked_at": "2026-12-29T09:02:00Z",
            "good_at": "2026-12-29T09:02:00Z", "error": null, "update": null});
        for (key, value) in change.as_object().unwrap() {
            view[key] = value.clone();
        }
        view
    }

    fn html_of(view: Value, refused: Option<&str>) -> String {
        let refused = refused.map(str::to_owned);
        let html = render(Mode::Hub, move || {
            ui! { <UpdateView view=Signal::stored(Some(view)) refused=Signal::stored(refused)
            install=Callback::new(|_: String| {}) check=Callback::new(|()| {})/> }
        });
        // The class of `ui!` on each tag is not what these tests are about.
        html.replace("<!>", "").replace(" class=\"ui\"", "")
    }

    fn html(change: Value) -> String {
        html_of(view(change), None)
    }

    #[test]
    fn available_offers_the_button_of_a_direct_install() {
        let html = html(json!({}));
        for part in [
            "Version 2.44.0 is available.",
            "href=\"/notes\"",
            ">Update to 2.44.0</button>",
            ">Check now</button>",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
    }

    #[test]
    fn up_to_date_says_when_it_was_checked() {
        let html = html(json!({"news": "up_to_date", "latest": null}));
        assert!(
            html.contains("You have the latest version. Checked "),
            "{html}"
        );
        assert!(!html.contains("update-install"), "{html}");
    }

    #[test]
    fn failed_check_says_why_and_when_it_last_worked() {
        let failed = |good_at: Value| {
            html(
                json!({"news": "up_to_date", "latest": null, "error": "GitHub could not be reached (timeout)", "good_at": good_at}),
            )
        };
        let html = failed(json!("2026-12-28T09:02:00Z"));
        assert!(html.contains("The check failed: GitHub could not be reached (timeout). The hub keeps working. Last good check: "), "{html}");
        assert!(!html.contains("You have the latest version"), "{html}");
        assert!(failed(Value::Null).contains("No check has worked yet."));
    }

    #[test]
    fn files_that_are_not_ready_offer_no_update() {
        let html = html(json!({"news": "not_ready"}));
        assert!(html.contains("its files are not ready yet"), "{html}");
        assert!(!html.contains("update-install"), "{html}");
    }

    #[test]
    fn refused_press_shows_the_reason_and_keeps_the_button() {
        let why = "A session is running: \"Export report\" (build). Wait until the work ends or pause it, then press Update again.";
        let html = html_of(view(json!({})), Some(why));
        assert!(
            html.contains("<b>Not updated.</b>") && html.contains("Export report"),
            "{html}"
        );
        assert!(html.contains("update-install"), "{html}");
    }

    #[test]
    fn running_update_shows_only_its_progress() {
        let html = html(
            json!({"update": {"state": "running", "to": "2.44.0", "step": 2, "steps": 5, "label": "checking the download"}}),
        );
        assert!(
            html.contains("Updating to 2.44.0: checking the download (step 2 of 5)"),
            "{html}"
        );
        assert!(
            html.contains("max=\"5\"") && html.contains("value=\"2\""),
            "{html}"
        );
        assert!(!html.contains("<button"), "{html}");
    }

    #[test]
    fn finished_update_says_what_is_left_to_do() {
        let done = |to: &str| {
            html(
                json!({"running": to, "news": "up_to_date", "latest": null, "update": {"state": "done", "to": to}}),
            )
        };
        let html = done("99.0.0");
        assert!(
            html.contains("<b>Updated to 99.0.0.</b>") && html.contains("dtech-aidlc install"),
            "{html}"
        );
        assert!(
            html.contains("update-reload"),
            "this page is of another version: {html}"
        );
        assert!(!html.contains("You have the latest version"), "{html}");
        assert!(!done(APP_VERSION).contains("update-reload"));
    }

    #[test]
    fn failed_update_says_why_and_can_be_tried_again() {
        let html = html(
            json!({"update": {"state": "failed", "to": "2.44.0", "reason": "The download does not match its checksum"}}),
        );
        assert!(
            html.contains("The update to 2.44.0 failed. Version 2.43.0 is still running."),
            "{html}"
        );
        assert!(
            html.contains("does not match its checksum. Press Update to try again."),
            "{html}"
        );
        assert!(html.contains("update-install"), "{html}");
    }

    #[test]
    fn docker_shows_the_command_and_no_button() {
        let command = "AIDLC_PORT=7499 AIDLC_VERSION=2.44.0 docker compose up -d";
        let html = html(
            json!({"kind": "docker", "docker": {"command": command, "lookup": "docker inspect x"}}),
        );
        for part in [
            command,
            "docker inspect x",
            "AIDLC_REPOS",
            "Copy command",
            "The port in the command",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(!html.contains("update-install"), "{html}");
    }

    #[test]
    fn install_that_cannot_update_itself_says_why() {
        let html = html(json!({"kind": "other", "reason": "The programs are in a build folder."}));
        assert!(
            html.contains("The programs are in a build folder.")
                && html.contains("href=\"/by-hand\""),
            "{html}"
        );
        assert!(!html.contains("update-install"), "{html}");
    }

    #[test]
    fn when_names_the_day() {
        let now = parse_ts("2026-12-29T12:00:00Z").unwrap();
        let of = |ts: &str| when(ts, now, 60).unwrap();
        assert_eq!(of("2026-12-29T09:02:00Z"), "today, 10:02");
        assert_eq!(of("2026-12-28T09:02:00Z"), "yesterday, 10:02");
        assert_eq!(of("2026-12-22T09:02:00Z"), "22 Dec, 10:02");
        assert_eq!(when("", now, 60), None);
    }
}

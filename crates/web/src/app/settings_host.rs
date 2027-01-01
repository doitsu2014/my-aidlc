//! Settings, Host control: whether the Assistant may propose shell commands for this machine, the
//! folders they can use, and what was run.

use super::client::{self, spawn, use_session, ApiError, Session};
use super::format::fmt_ms;
use super::palette::next_tick;
use super::settings::{rows_of, text};
use super::{or_error, ui};
use leptos::prelude::*;
use serde_json::{json, Value};

const API: &str = "/api/settings/host-control";

/// What the badge says, with its class.
fn status(v: &Value) -> (&'static str, &'static str) {
    match (v["available"] == true, v["on"] == true) {
        (false, _) => ("Not available", "badge err"),
        (true, true) => ("On", "badge ok"),
        (true, false) => ("Off", "badge"),
    }
}

fn access_words(access: &Value) -> &'static str {
    match access.as_str() {
        Some("write") => "Read and write",
        _ => "Read",
    }
}

/// The outcome of a command in the audit, with its class.
fn outcome(line: &Value) -> (String, &'static str) {
    let words = match line["outcome"].as_str() {
        Some("done") => {
            let exit = line["exit"].as_i64().unwrap_or_default();
            let class = if exit == 0 { "text-ok" } else { "text-warn" };
            return (format!("Exit code {exit}"), class);
        }
        Some("failed") => return (format!("Not run: {}", text(&line["reason"])), "err"),
        Some("stopped") => "Stopped",
        Some("timed_out") => "Time limit reached",
        Some("output_limit") => "Output limit reached",
        Some("interrupted") => "Interrupted",
        Some(_) => "Result unknown",
        None => "Running",
    };
    (words.to_owned(), "text-warn")
}

/// `2026-12-29 16:10:05` without its seconds.
fn to_the_minute(time: String) -> String {
    time.chars().take(16).collect()
}

/// The state of the section.
#[derive(Clone, Copy)]
struct Page {
    session: Session,
    /// The newest answer of [`API`].
    view: RwSignal<Option<Result<Value, ApiError>>>,
    /// The write that is under way, in words for the person.
    working: RwSignal<Option<&'static str>>,
    problem: RwSignal<String>,
}

impl Page {
    fn read(self) {
        spawn(async move {
            let got = self.session.get(API).await;
            let _ = self.view.try_set(Some(got));
        });
    }

    /// Writes, and shows the setting as it is then. `then` runs only when it was written.
    fn write(
        self,
        method: &'static str,
        path: String,
        body: Value,
        working: &'static str,
        then: impl FnOnce() + 'static,
    ) {
        self.problem.set(String::new());
        self.working.set(Some(working));
        spawn(async move {
            let done = self.session.send(method, &path, &body).await;
            let _ = self.working.try_set(None);
            match done {
                Ok(v) => {
                    let _ = self.view.try_set(Some(Ok(v)));
                    then();
                }
                Err(e) => {
                    let _ = self.problem.try_set(e.to_string());
                }
            }
        });
    }

    fn put(self, body: Value, working: &'static str, then: impl FnOnce() + 'static) {
        self.write("PUT", API.to_owned(), body, working, then);
    }
}

#[component]
pub(super) fn HostPanel() -> impl IntoView {
    let page = Page {
        session: use_session(),
        view: RwSignal::new(None),
        working: RwSignal::new(None),
        problem: RwSignal::new(String::new()),
    };
    Effect::new(move |_| page.read());
    let body = move || {
        page.view
            .get()
            .map(|r| or_error(r, |view| ui! { <HostView page view/> }))
    };
    let badge = move || {
        let known = page.view.with(|v| v.as_ref()?.as_ref().ok().map(status));
        known.map(|(word, class)| ui! { <span id="host-state" class=class>{word}</span> })
    };
    let working = move || page.working.get().unwrap_or_default();
    ui! {
        <div id="host-control" class="flex flex-col gap-2.5 md:gap-4">
            <div class="card-hd -mx-4 -mt-4"><h2 id="host-title" tabindex="-1" class="m-0 text-sm font-semibold">"Host control"</h2><span class="flex-1"></span>{badge}</div>
            <p class="m-0 text-sm">"The Assistant can propose shell commands for this machine. Each one runs only after a person confirms the exact command."</p>
            {body}
            <div>
                <p class="m-0 text-sm text-muted" role="status">{working}</p>
                <p id="host-problem" class="m-0 text-sm err" role="alert">{page.problem}</p>
            </div>
        </div>
    }
}

/// The setting as the hub sent it.
#[component]
fn HostView(page: Page, view: Value) -> impl IntoView {
    let (on, available) = (view["on"] == true, view["available"] == true);
    let user = text(&view["user"]);
    let before = (available && !on).then(|| {
        ui! {
            <div class="host-note"><b>"Before you turn it on"</b><ul class="m-0 pl-5 list-disc">
                <li>"Commands run as "<code>{user}</code>", without administrator rights."</li>
                <li>"They see programs, a few system files and the folders below. The Assistant can read the output in your next message, so it can go to your AI provider."</li>
                <li>"They cannot use the network, Docker, the hub, or your GitHub, SSH and AI logins. "<code>"git clone"</code>", "<code>"chmod"</code>", "<code>"kill"</code>" and "<code>"ps"</code>" do not work."</li>
            </ul></div>
        }
    });
    let not = (!available).then(|| {
        ui! {
            <div class="host-note bad"><p class="m-0"><b>"Commands cannot be kept away from the hub token on this machine, so none can run."</b></p>
                <p class="m-0">{text(&view["reason"])}" "<span class="text-xs">"Code: "{text(&view["code"])}</span></p></div>
        }
    });
    let actions = if on {
        ui! { <TurnOff page checked=view["checked_ms"].as_f64() available/> }.into_any()
    } else if available {
        ui! { <TurnOn page/> }.into_any()
    } else {
        ().into_any()
    };
    let recent = rows_of(&view["recent"]);
    let recent = (on || !recent.is_empty()).then(|| ui! { <Recent lines=recent/> });
    ui! {
        {before}
        {not}
        <Folders page work=text(&view["work_folder"]) folders=rows_of(&view["folders"])/>
        <p class="m-0 text-xs text-muted">"If you run a file from a \"Read and write\" folder yourself, it runs with your full rights. Look at it first. In a \"Read\" folder a command can still change the mode, times and group of your files, but not their content."</p>
        {actions}
        {recent}
    }
}

/// What focus goes to after a button went away.
fn to_title() {
    next_tick(|| client::focus("host-title"));
}

#[component]
fn TurnOn(page: Page) -> impl IntoView {
    let accepts = RwSignal::new(false);
    let off = move || !accepts.get() || page.working.with(Option::is_some);
    let press = move |_| {
        let body = json!({"on": true, "accept": true});
        page.put(body, "Checking the protection…", to_title);
    };
    ui! {
        <label class="flex gap-2 items-start text-sm"><input id="host-accept" type="checkbox" class="mt-1" bind:checked=accepts/>
            <span>"I understand that confirmed commands can change or delete files in the folders above."</span></label>
        <div><button id="host-on" type="button" class="btn btn-primary" disabled=off on:click=press>"Turn on host control"</button></div>
    }
}

#[component]
fn TurnOff(page: Page, checked: Option<f64>, available: bool) -> impl IntoView {
    let busy = move || page.working.with(Option::is_some);
    let press = move |_| page.put(json!({"on": false}), "Turning off…", to_title);
    let check = move |_| {
        let done = || next_tick(|| client::focus("host-check"));
        let path = format!("{API}/check");
        page.write("POST", path, json!({}), "Checking the protection…", done);
    };
    let checked = checked.map(|ms| {
        ui! { <span class="text-xs text-ok">"Protection checked "{to_the_minute(fmt_ms(ms, client::tz_offset_min()))}": all checks passed"</span> }
    });
    ui! {
        <div class="flex flex-wrap gap-2 items-center">
            <button id="host-off" type="button" class="btn btn-danger" disabled=busy on:click=press>"Turn off"</button>
            {available.then(|| ui! { <button id="host-check" type="button" class="btn" disabled=busy on:click=check>"Check protection"</button> })}
            {checked}
        </div>
    }
}

/// The folders commands can use, and the form to add one.
#[component]
fn Folders(page: Page, work: String, folders: Vec<Value>) -> impl IntoView {
    let path = RwSignal::new(String::new());
    let access = RwSignal::new("read".to_owned());
    // Only what the hub takes: the page may have more, such as a problem.
    let plain = |f: &Value| json!({"path": f["path"], "access": f["access"]});
    let listed = StoredValue::new(folders.iter().map(plain).collect::<Vec<_>>());
    let set = move |list: Vec<Value>, then: fn()| {
        page.put(json!({ "folders": list }), "Saving…", then);
    };
    let add = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let new = path.with_untracked(|p| p.trim().to_owned());
        if new.is_empty() {
            return page.problem.set("Enter a full path.".to_owned());
        }
        let mut list = listed.get_value();
        list.push(json!({"path": new, "access": access.get_untracked()}));
        set(list, || next_tick(|| client::focus("host-folder")));
    };
    let rows = folders
        .into_iter()
        .map(|f| {
            let folder = text(&f["path"]);
            let gone = f["path"].clone();
            let remove = move |_| {
                let mut list = listed.get_value();
                list.retain(|l| l["path"] != gone);
                set(list, || next_tick(|| client::focus("host-folder")));
            };
            let problem = f["problem"].as_str().map(|p| {
                ui! { <div class="err text-xs">"Not used: "{p.to_owned()}</div> }
            });
            ui! {
                <tr><td data-label="Folder" class="whitespace-normal"><code class="host-path">{folder.clone()}</code>{problem}</td><td data-label="Access">{access_words(&f["access"])}</td>
                    <td><button type="button" class="btn btn-sm" aria-label=format!("Remove {folder}") on:click=remove>"Remove"</button></td></tr>
            }
        })
        .collect_view();
    ui! {
        <table class="stacked tight w-full border-collapse">
            <caption class="text-left text-xs text-muted">"Folders that commands may use"</caption>
            <thead><tr><th>"Folder"</th><th>"Access"</th><th>"Action"</th></tr></thead>
            <tbody>
                <tr><td data-label="Folder" class="whitespace-normal"><code class="host-path">{work}</code></td><td data-label="Access">"Read and write"</td><td class="text-muted">"Always there"</td></tr>
                {rows}
            </tbody>
        </table>
        <form class="flex flex-wrap gap-2 items-end" on:submit=add>
            <label class="flex flex-col gap-1 text-xs text-muted grow">"Add a folder"<input id="host-folder" type="text" class="font-mono" placeholder="/full/path" autocomplete="off" bind:value=path/></label>
            <select id="host-access" aria-label="Access" on:change=move |ev| access.set(event_target_value(&ev))>
                <option value="read">"Read"</option><option value="write">"Read and write"</option>
            </select>
            <button id="host-add" type="submit" class="btn" disabled=move || page.working.with(Option::is_some)>"Add"</button>
        </form>
    }
}

/// The last commands from the audit, the newest first, each with its whole text.
#[component]
fn Recent(lines: Vec<Value>) -> impl IntoView {
    let none = lines.is_empty();
    let rows = lines
        .into_iter()
        .map(|l| {
            let (words, class) = outcome(&l);
            let time = to_the_minute(client::local(&text(&l["at"])));
            ui! {
                <tr><td data-label="Time">{time}</td><td data-label="Person">{text(&l["by"])}</td>
                    <td data-label="Command" class="whitespace-normal"><code class="host-line">{text(&l["command"])}</code></td><td data-label="Outcome" class=class>{words}</td></tr>
            }
        })
        .collect_view();
    ui! {
        <section aria-labelledby="host-recent" class="flex flex-col gap-2">
            <h3 id="host-recent" class="m-0 text-sm font-semibold">"Recent host actions"</h3>
            {match none {
                true => ui! { <p class="m-0 text-sm text-muted">"None yet."</p> }.into_any(),
                false => ui! {
                    <table class="stacked tight w-full border-collapse"><thead><tr><th>"Time"</th><th>"Person"</th><th>"Command"</th><th>"Outcome"</th></tr></thead><tbody>{rows}</tbody></table>
                }.into_any(),
            }}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_in_words_for_every_state() {
        let of = |available: bool, on: bool| status(&json!({"available": available, "on": on})).0;
        assert_eq!([of(true, false), of(true, true)], ["Off", "On"]);
        assert_eq!([of(false, false), of(false, true)], ["Not available"; 2]);
    }

    #[test]
    fn outcome_is_in_words_for_every_end() {
        let of = |line: Value| outcome(&line).0;
        assert_eq!(of(json!({"outcome": "done", "exit": 2})), "Exit code 2");
        let failed = json!({"outcome": "failed", "reason": "tidy_failed"});
        assert_eq!(of(failed), "Not run: tidy_failed");
        assert_eq!(of(json!({"event": "confirmed"})), "Running");
        let ends = [
            "stopped",
            "timed_out",
            "output_limit",
            "interrupted",
            "later",
        ];
        let words = ends.map(|o| of(json!({ "outcome": o })));
        for (i, word) in words.iter().enumerate() {
            assert!(!words[i + 1..].contains(word), "{word}");
        }
    }
}

#[cfg(all(test, feature = "ssr"))]
mod ssr_tests {
    use super::*;
    use crate::app::{render, Mode};

    fn html(edit: fn(&mut Value)) -> String {
        let mut view = json!({"on": false, "available": true, "code": null, "reason": null,
            "checked_ms": null, "work_folder": "/home/me/dtech-aidlc-files", "user": "me",
            "folders": [{"path": "/srv/reports", "access": "read"}], "recent": []});
        edit(&mut view);
        render(Mode::Hub, move || {
            let page = Page {
                session: use_session(),
                view: RwSignal::new(None),
                working: RwSignal::new(None),
                problem: RwSignal::new(String::new()),
            };
            ui! { <HostView page view/> }
        })
    }

    /// The three states of the mockup.
    #[test]
    fn view_offers_only_what_the_state_allows() {
        let off = html(|_| {});
        assert!(off.contains("Before you turn it on") && off.contains("host-on"));
        assert!(off.contains("/home/me/dtech-aidlc-files") && off.contains("Remove /srv/reports"));
        assert!(!off.contains("host-off") && !off.contains("Recent host actions"));

        let on = html(|v| {
            v["on"] = json!(true);
            v["recent"] = json!([{"at": "2026-12-29T16:10:05.000Z", "by": "ann",
                "command": "df -h <x>", "outcome": "done", "exit": 0}]);
        });
        assert!(on.contains("host-off") && on.contains("host-check") && !on.contains("host-on"));
        assert!(on.contains("df -h &lt;x&gt;") && on.contains("Exit code 0"));

        let not = html(|v| {
            v["available"] = json!(false);
            v["reason"] = json!("No Landlock here.");
            v["code"] = json!("landlock_missing");
        });
        assert!(not.contains("No Landlock here.") && not.contains("landlock_missing"));
        assert!(!not.contains("host-on") && !not.contains("host-off"));
    }

    /// AC44: a file that a command wrote is outside the sandbox when a person runs it.
    #[test]
    fn view_warns_about_a_file_that_is_run_later_in_every_state() {
        let warning =
            "If you run a file from a \"Read and write\" folder yourself, it runs with your full rights.";
        for (state, page) in [
            ("off", html(|_| {})),
            ("on", html(|v| v["on"] = json!(true))),
            ("not available", html(|v| v["available"] = json!(false))),
        ] {
            let page = page.replace("&quot;", "\"");
            assert!(page.contains(warning), "{state}: {page}");
        }
    }

    /// Host control that was on when the protection went away can still be turned off.
    #[test]
    fn view_can_turn_off_what_is_not_available_any_more() {
        let html = html(|v| {
            v["on"] = json!(true);
            v["available"] = json!(false);
        });
        assert!(html.contains("host-off") && !html.contains("host-check"));
    }
}

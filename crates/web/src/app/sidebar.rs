//! The left sidebar: brand, the screens of this mode, the repo switcher, the Mode, GitHub and
//! connection badges and the theme switch. Board appears only in a hub.

use super::client::{self, use_session, ApiError, Conn, NavLink};
use super::format::{needs_you, RailState};
use super::palette::{self, Overlay, OverlaySignal};
use super::ui;
use super::APP_VERSION;
use super::{use_mode, Mode, StageRail};
use leptos::prelude::*;
use leptos_router::hooks::use_location;
use serde_json::Value;

/// The Repo filter shared by the switcher and the Monitor ("" is All repos).
#[derive(Clone, Copy)]
pub struct RepoFilter(pub RwSignal<String>);

/// The hub from `/api/app` (`{root, name, description}`), once loaded.
#[derive(Clone, Copy)]
pub struct HubInfo(pub RwSignal<Option<Value>>);

/// The hub's `/api/tasks` list, fetched once per navigation (and per `reload` bump) by the
/// sidebar, and read by the Board and the Needs-you count. `None` until the first load.
#[derive(Clone, Copy)]
pub struct Tasks {
    pub list: RwSignal<Option<Result<Value, ApiError>>>,
    pub reload: RwSignal<u32>,
}

/// One intent of the Monitor's sidebar list: its key (`repo/id` under All repos), id, repo, events
/// in the range and the rail of its intents-table row.
#[derive(Clone, PartialEq)]
pub struct SideIntent {
    pub key: String,
    pub id: String,
    pub repo: String,
    pub count: usize,
    pub stage: &'static str,
    pub state: RailState,
}

/// The Monitor writes `rows` and owns `trace`, the picked intent key; both are empty off `/monitor`.
#[derive(Clone, Copy)]
pub struct MonitorIntents {
    pub rows: RwSignal<Vec<SideIntent>>,
    pub trace: RwSignal<String>,
}

/// One screen in the sidebar nav (and in the palette's Actions).
#[derive(Debug, PartialEq, Eq)]
pub struct NavPage {
    pub label: &'static str,
    pub href: &'static str,
    /// A glyph, rendered `aria-hidden`.
    pub icon: &'static str,
}

const BOARD: NavPage = NavPage {
    label: "Board",
    href: "/board",
    icon: "▦",
};
const MONITOR: NavPage = NavPage {
    label: "Monitor",
    href: "/monitor",
    icon: "◔",
};
const SETTINGS: NavPage = NavPage {
    label: "Settings",
    href: "/settings",
    icon: "⚙",
};
static REPO_PAGES: [NavPage; 3] = [
    MONITOR,
    NavPage {
        label: "Extensions",
        href: "/extensions",
        icon: "⧉",
    },
    SETTINGS,
];
static HUB_PAGES: [NavPage; 4] = [
    BOARD,
    MONITOR,
    NavPage {
        label: "Extensions",
        href: "/board/extensions",
        icon: "⧉",
    },
    SETTINGS,
];

/// The screens of a mode, in nav order. Mode 1 has no Board (D4).
pub fn pages(mode: Mode) -> &'static [NavPage] {
    match mode {
        Mode::Repo => &REPO_PAGES,
        Mode::Hub => &HUB_PAGES,
    }
}

/// The `href` of the nav entry for `path`: a board page is Board, `/` is the mode's home, the
/// hub's extensions page is Extensions. `""` when no entry matches.
pub fn current_page(path: &str, mode: Mode) -> &'static str {
    let at = if path.starts_with("/board") && path != "/board/extensions" {
        "/board"
    } else if path == "/" {
        match mode {
            Mode::Hub => "/board",
            Mode::Repo => "/monitor",
        }
    } else {
        path
    };
    pages(mode)
        .iter()
        .find(|p| p.href == at)
        .map_or("", |p| p.href)
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let mode = use_mode();
    let session = use_session();
    let HubInfo(hub) = expect_context::<HubInfo>();
    // The hub name titles the page (client only).
    Effect::new(move |_| {
        if mode == Mode::Hub {
            super::client::spawn(async move {
                if let Ok(app) = session.get("/api/app").await {
                    hub.set(Some(app["hub"].clone()));
                }
            });
        }
    });
    Effect::new(move |_| {
        if let Some(name) = hub
            .get()
            .and_then(|h| h["name"].as_str().map(str::to_owned))
        {
            set_document_title(&format!("{name} · dtech-aidlc"));
        }
    });
    let path = use_location().pathname;
    // `/` redirects to `/board`: the same page, so no second fetch.
    let at = Memo::new(move |_| {
        path.with(|p| {
            if p == "/" {
                "/board".to_owned()
            } else {
                p.clone()
            }
        })
    });
    let Tasks { list, reload } = expect_context::<Tasks>();
    // ponytail: two quick refreshes can resolve out of order (display only); add a generation counter if seen
    Effect::new(move |_| {
        if mode != Mode::Hub {
            return;
        }
        // Read, not only tracked: an unread memo never computes, so it would not follow the path.
        at.with(|_| ());
        reload.track();
        super::client::spawn(async move {
            list.set(Some(session.get("/api/tasks").await));
        });
    });
    let nav = pages(mode)
        .iter()
        .map(|p| {
            let href = p.href;
            let current = Signal::derive(move || path.with(|at| current_page(at, mode)) == href);
            ui! {
                <NavLink href=href current=current>
                    <span aria-hidden="true" class="w-4 text-center">{p.icon}</span>{p.label}
                    {(href == "/board").then(|| ui! { <NeedsYouCount/> })}
                </NavLink>
            }
        })
        .collect_view();
    let brand = move || {
        hub.get()
            .and_then(|h| h["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "dtech-aidlc".to_owned())
    };
    let brand_title = move || {
        hub.get()
            .and_then(|h| h["description"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let overlays = expect_context::<OverlaySignal>();
    let drawer = move || overlays.0.get() == Some(Overlay::Drawer);
    Effect::new(move |_| {
        if drawer() {
            palette::next_tick(|| client::focus("drawer-close"));
        }
    });
    // A nav link navigates: the focus goes to the new page title, not back to the menu button.
    let leave_drawer = move |_| {
        if overlays.0.get_untracked() == Some(Overlay::Drawer) {
            palette::leave(overlays);
            palette::next_tick(|| client::focus("page-title"));
        }
    };
    ui! {
        <Show when=drawer>
            <div class="drawer-backdrop" aria-hidden="true" on:click=move |_| palette::close(overlays)></div>
        </Show>
        <aside id="sidebar" class="side lg:sticky top-0 h-screen overflow-y-auto" class:open=drawer aria-label="Sidebar"
            role=move || drawer().then_some("dialog") aria-modal=move || drawer().then_some("true")>
            <div class="flex items-center gap-2.5 px-2 pt-1.5 pb-3">
                <span class="logo" aria-hidden="true">"ai"</span>
                <span class="font-semibold tracking-tight" title=brand_title>{brand}</span>
                <button id="drawer-close" type="button" class="btn btn-ghost ml-auto lg:hidden" on:click=move |_| palette::close(overlays)>
                    <span aria-hidden="true">"✕"</span><span class="sr-only">"Close navigation"</span>
                </button>
            </div>
            <RepoSwitcher/>
            <nav aria-label="Screens" class="nav" on:click=leave_drawer>{nav}</nav>
            <MonitorIntentsList/>
            <div class="side-foot">
                <div class="flex flex-wrap gap-1.5">
                    <ModeBadge/>
                    {(mode == Mode::Hub).then(|| ui! { <GitHubBadge/> })}
                    <ConnectionBadge/>
                    <VersionBadge/>
                </div>
                <super::theme::ThemeSwitch/>
            </div>
        </aside>
    }
}

/// The Monitor's newest intents: id, events in the range and the done-or-current rail. A click picks
/// the intent (filters Events, opens the Timeline); it never navigates. Nothing off `/monitor`.
#[component]
fn MonitorIntentsList() -> impl IntoView {
    let MonitorIntents { rows, trace } = expect_context::<MonitorIntents>();
    move || {
        rows.with(|rows| {
            (!rows.is_empty()).then(|| {
                let items = rows
                    .iter()
                    .map(|r| {
                        let SideIntent { key, id, repo, count, stage, state } = r.clone();
                        let (cur, pick) = (key.clone(), key.clone());
                        let title = (key != id).then_some(repo);
                        ui! {
                            <button type="button" class="side-item flex-col items-stretch" title=title
                                aria-current=move || (trace.get() == cur).then_some("true") on:click=move |_| trace.set(pick.clone())>
                                <span class="flex items-center gap-2">
                                    <span class="truncate text-text text-[12.5px]">{id}</span>
                                    <span class="ml-auto text-xs text-subtle">{count}</span>
                                </span>
                                <StageRail stage state/>
                            </button>
                        }
                    })
                    .collect_view();
                ui! {
                    <div class="side-sec text-xs font-semibold uppercase tracking-wide text-subtle">"Intents"</div>
                    <nav aria-label="Intents" class="flex flex-col gap-0.5">{items}</nav>
                }
            })
        })
    }
}

/// The number of Needs-you items on the Board nav link and the menu button; absent at 0, before
/// the first load and on an error.
#[component]
pub(crate) fn NeedsYouCount() -> impl IntoView {
    let Tasks { list, .. } = expect_context::<Tasks>();
    let n = move || {
        list.with(|l| match l {
            Some(Ok(v)) => needs_you(v).len(),
            _ => 0,
        })
    };
    move || {
        (n() > 0).then(
            || ui! { <span class="count"><span class="sr-only">"Needs you: "</span>{n()}</span> },
        )
    }
}

/// `<select id="repo">` and the `#repo-list` chips, over the same registry rows and the same
/// `RepoFilter`: "All repos", then the repos (missing ones disabled; hubs by name).
#[component]
fn RepoSwitcher() -> impl IntoView {
    let session = use_session();
    let RepoFilter(repo) = expect_context::<RepoFilter>();
    let rows =
        LocalResource::new(move || async move { session.get("/api/settings/registry").await.ok() });
    let roots = move || {
        rows.get()
            .flatten()
            .map(|v| v["roots"].as_array().cloned().unwrap_or_default())
            .unwrap_or_default()
    };
    let options = move || {
        roots()
            .into_iter()
            .map(|r| {
                let name = r["name"].as_str().unwrap_or("").to_owned();
                let missing = r["status"] == "missing";
                let label = r["hub_name"].as_str().unwrap_or(&name).to_owned() + if missing { " (missing)" } else { "" };
                let title = r["description"].as_str().unwrap_or("").to_owned();
                ui! { <option value=name.clone() disabled=missing title=title selected=move || repo.get() == name>{label}</option> }
            })
            .collect_view()
    };
    let chip = move |name: String, label: String, missing: bool| {
        let pick = name.clone();
        ui! {
            <button type="button" class="chip aria-pressed:bg-accent-dim aria-pressed:border-accent aria-pressed:text-text" disabled=missing
                aria-pressed=move || (repo.get() == name).to_string() on:click=move |_| repo.set(pick.clone())>{label}</button>
        }
    };
    let chips = move || {
        roots()
            .into_iter()
            .map(|r| {
                let name = r["name"].as_str().unwrap_or("").to_owned();
                let label = r["hub_name"].as_str().unwrap_or(&name).to_owned();
                chip(name, label, r["status"] == "missing")
            })
            .collect_view()
    };
    ui! {
        <select id="repo" aria-label="Repo" on:change=move |ev| repo.set(event_target_value(&ev))>
            <option value="">"All repos"</option>
            <Suspense>{options}</Suspense>
        </select>
        <nav aria-label="Repos" id="repo-list" class="flex flex-wrap gap-1 py-2">
            {chip(String::new(), "All repos".to_owned(), false)}
            <Suspense>{chips}</Suspense>
        </nav>
    }
}

#[component]
fn ModeBadge() -> impl IntoView {
    let text = match use_mode() {
        Mode::Hub => "Mode: hub",
        Mode::Repo => "Mode: repo",
    };
    ui! { <span id="pill-mode" class="badge plain">{text}</span> }
}

/// GitHub auth state of the hub (method and sign-in), from `/api/settings/github`.
#[component]
fn GitHubBadge() -> impl IntoView {
    let session = use_session();
    let st =
        LocalResource::new(move || async move { session.get("/api/settings/github").await.ok() });
    let text = move || match st.get().flatten() {
        None => "GitHub: …".to_owned(),
        Some(v) if v["method"] == "B" => format!(
            "GitHub: PAT {}",
            if v["b"]["set"] == true {
                "set"
            } else {
                "not set"
            }
        ),
        Some(v) if v["a"]["logged_in"] == true => "GitHub: signed in".to_owned(),
        Some(_) => "GitHub: not signed in".to_owned(),
    };
    ui! { <span id="pill-github" class="badge"><Suspense fallback=|| "GitHub: …">{text}</Suspense></span> }
}

/// The last `/api` call: connected, signed out (401) or offline.
#[component]
fn ConnectionBadge() -> impl IntoView {
    let session = use_session();
    let conn = move || session.conn.get();
    let text = move || match conn() {
        Conn::Unknown => "connecting",
        Conn::Ok => "connected",
        Conn::Unauthorized => "signed out",
        Conn::Offline => "offline",
    };
    ui! {
        <span id="pill-conn" class="badge" role="status" class:ok=move || conn() == Conn::Ok
            class:err=move || conn() == Conn::Unauthorized class:warn=move || conn() == Conn::Offline>{text}</span>
    }
}

/// The build version of this hub, `v2.31.0`, as one text node.
#[component]
fn VersionBadge() -> impl IntoView {
    ui! { <span id="app-version" class="badge plain" title="Hub build version">{format!("v{APP_VERSION}")}</span> }
}

fn set_document_title(title: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(d) = web_sys::window().and_then(|w| w.document()) {
        d.set_title(title);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = title;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hrefs(mode: Mode) -> Vec<&'static str> {
        pages(mode).iter().map(|p| p.href).collect()
    }

    #[test]
    fn pages_repo_mode_has_no_board() {
        assert_eq!(hrefs(Mode::Repo), ["/monitor", "/extensions", "/settings"]);
    }

    #[test]
    fn pages_hub_mode_starts_with_board() {
        assert_eq!(
            hrefs(Mode::Hub),
            ["/board", "/monitor", "/board/extensions", "/settings"]
        );
    }

    #[test]
    fn current_page_root_is_board_in_hub_and_monitor_in_repo() {
        assert_eq!(current_page("/", Mode::Hub), "/board");
        assert_eq!(current_page("/", Mode::Repo), "/monitor");
    }

    #[test]
    fn current_page_task_and_intent_are_board() {
        assert_eq!(current_page("/board/task/t-0001", Mode::Hub), "/board");
        assert_eq!(current_page("/board/intent/a", Mode::Hub), "/board");
        assert_eq!(current_page("/settings", Mode::Hub), "/settings");
    }

    #[test]
    fn current_page_board_extensions_is_extensions() {
        assert_eq!(
            current_page("/board/extensions", Mode::Hub),
            "/board/extensions"
        );
        assert_eq!(current_page("/extensions", Mode::Repo), "/extensions");
        assert_eq!(current_page("/board", Mode::Repo), "");
    }
}

#[cfg(all(test, feature = "ssr"))]
mod count_tests {
    use super::*;
    use crate::app::{render, Mode};

    fn count_html(list: Option<Result<Value, ApiError>>) -> String {
        render(Mode::Hub, move || {
            provide_context(Tasks {
                list: RwSignal::new(list),
                reload: RwSignal::new(0),
            });
            ui! { <NeedsYouCount/> }
        })
    }

    fn waiting(runner: &str) -> Value {
        serde_json::json!([{"id": "t-0001", "title": "T", "intents": ["a", "b"], "suggest_done": false,
            "intents_detail": [
                {"id": "a", "title": "A", "stage": "build", "status": "pending", "repos": [], "runner": runner},
                {"id": "b", "title": "B", "stage": "plan", "status": "pending", "repos": [], "runner": "blocked"}]}])
    }

    #[test]
    fn needs_you_count_shows_two() {
        let html = count_html(Some(Ok(waiting("awaiting_approval"))));
        let at = html
            .find("count")
            .unwrap_or_else(|| panic!("no count: {html}"));
        assert!(html[at..].contains(">2<"), "{html}");
        assert!(html.contains("Needs you: "), "{html}");
    }

    #[test]
    fn needs_you_count_hidden_at_zero_none_and_error() {
        let quiet = serde_json::json!([{"id": "t-0001", "title": "T", "intents": [], "suggest_done": false,
            "intents_detail": []}]);
        for list in [Some(Ok(quiet)), None, Some(Err(ApiError::Network))] {
            let html = count_html(list);
            assert!(!html.contains("count"), "{html}");
        }
    }
}

#[cfg(all(test, feature = "ssr"))]
mod list_tests {
    use super::*;
    use crate::app::format::RailState;
    use crate::app::{render, Mode};

    fn list_html(rows: Vec<SideIntent>, trace: &str) -> String {
        let trace = trace.to_owned();
        render(Mode::Repo, move || {
            provide_context(MonitorIntents {
                rows: RwSignal::new(rows),
                trace: RwSignal::new(trace),
            });
            ui! { <MonitorIntentsList/> }
        })
    }

    #[test]
    fn monitor_intents_list_renders_id_count_rail_and_current() {
        let row = SideIntent {
            key: "a".into(),
            id: "a".into(),
            repo: "r".into(),
            count: 3,
            stage: "build",
            state: RailState::Current,
        };
        let html = list_html(vec![row], "a");
        for want in [
            "Intents",
            ">a<",
            ">3<",
            "aria-label=\"build 3/6\"",
            "aria-current=\"true\"",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        assert!(!html.contains("title="), "{html}");
    }

    #[test]
    fn monitor_intents_list_without_rows_renders_nothing() {
        let html = list_html(Vec::new(), "");
        assert!(!html.contains("Intents"), "{html}");
        assert!(!html.contains("<nav"), "{html}");
    }
}

#[cfg(all(test, feature = "ssr"))]
mod version_tests {
    use super::*;
    use crate::app::{render, Mode};

    /// The text of the `#app-version` element.
    fn badge_text(html: &str) -> String {
        let at = html.find("id=\"app-version\"").expect("version badge");
        let tag = &html[at..];
        let inner = &tag[tag.find('>').unwrap() + 1..tag.find("</span>").unwrap()];
        inner.replace("<!>", "")
    }

    #[test]
    fn sidebar_in_hub_and_repo_mode_shows_app_version_badge() {
        for mode in [Mode::Hub, Mode::Repo] {
            let html = render(mode, || {
                crate::app::theme::provide_theme();
                crate::app::palette::provide_overlays();
                provide_context(leptos_router::location::RequestUrl::new("/"));
                provide_context(RepoFilter(RwSignal::new(String::new())));
                provide_context(HubInfo(RwSignal::new(None)));
                provide_context(Tasks {
                    list: RwSignal::new(None),
                    reload: RwSignal::new(0),
                });
                provide_context(MonitorIntents {
                    rows: RwSignal::new(Vec::new()),
                    trace: RwSignal::new(String::new()),
                });
                ui! { <leptos_router::components::Router><Sidebar/></leptos_router::components::Router> }
            });
            assert_eq!(
                badge_text(&html),
                format!("v{}", env!("CARGO_PKG_VERSION")),
                "{html}"
            );
        }
    }
}

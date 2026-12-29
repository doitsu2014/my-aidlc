//! The left sidebar: brand, the screens of this mode, the Mode, GitHub, connection and version
//! badges and the theme switch. Board appears only in a hub. It grows only by a new screen: what
//! belongs to one page is on that page.

use super::client::{self, use_session, ApiError, Conn, NavLink};
use super::format::needs_you;
use super::palette::{self, Overlay, OverlaySignal};
use super::settings_update::UpdateInfo;
use super::ui;
use super::APP_VERSION;
use super::{use_mode, Mode};
use leptos::prelude::*;
use leptos_router::hooks::use_location;
use serde_json::Value;

/// The repo that Monitor shows ("" is All repos). It is here, above the pages, because the command
/// palette sets it too.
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
static HUB_PAGES: [NavPage; 5] = [
    BOARD,
    NavPage {
        label: "Assistant",
        href: "/assistant",
        icon: "✎",
    },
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
    // The hub looks once a day; what it knows is read when a page opens.
    let updates = expect_context::<UpdateInfo>();
    Effect::new(move |_| {
        at.with(|_| ());
        super::client::spawn(async move {
            let _ = updates.read(session).await;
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
                <super::logo::Logo/>
                <span class="font-semibold tracking-tight" title=brand_title>{brand}</span>
                <button id="drawer-close" type="button" class="btn btn-ghost ml-auto lg:hidden" on:click=move |_| palette::close(overlays)>
                    <span aria-hidden="true">"✕"</span><span class="sr-only">"Close navigation"</span>
                </button>
            </div>
            <nav aria-label="Screens" class="nav" on:click=leave_drawer>{nav}</nav>
            <div class="side-foot">
                <div class="flex flex-wrap gap-1.5">
                    <ModeBadge/>
                    {(mode == Mode::Hub).then(|| ui! { <GitHubBadge/> })}
                    <ConnectionBadge/>
                    <VersionBadge/>
                    <UpdateLink/>
                </div>
                <super::theme::ThemeSwitch/>
            </div>
        </aside>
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

/// The way to Settings, Updates, when a newer version can be installed.
#[component]
fn UpdateLink() -> impl IntoView {
    let session = use_session();
    let updates = expect_context::<UpdateInfo>();
    let overlays = expect_context::<OverlaySignal>();
    let navigate = client::use_navigate_keep_hash();
    let open = Callback::new(move |()| {
        if overlays.0.get_untracked() == Some(Overlay::Drawer) {
            palette::leave(overlays);
        }
        super::settings::open_section(&navigate, "updates");
    });
    move || {
        updates.offered().map(|version| {
            let href = session.link("/settings", "updates");
            ui! { <a id="update-link" class="btn btn-sm" href=href title=format!("Version {version} is available")
                on:click=move |ev| { ev.prevent_default(); open.run(()); }>"Update"<span class="sr-only">{format!(" to {version}")}</span></a> }
        })
    }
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
            [
                "/board",
                "/assistant",
                "/monitor",
                "/board/extensions",
                "/settings"
            ]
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

    fn sidebar_html(mode: Mode) -> String {
        sidebar_with(mode, None)
    }

    /// `update`: what the hub says about newer versions.
    fn sidebar_with(mode: Mode, update: Option<Value>) -> String {
        render(mode, move || {
            crate::app::theme::provide_theme();
            crate::app::palette::provide_overlays();
            provide_context(leptos_router::location::RequestUrl::new("/"));
            provide_context(HubInfo(RwSignal::new(None)));
            provide_context(Tasks {
                list: RwSignal::new(None),
                reload: RwSignal::new(0),
            });
            provide_context(UpdateInfo(RwSignal::new(update)));
            ui! { <leptos_router::components::Router><Sidebar/></leptos_router::components::Router> }
        })
    }

    #[test]
    fn sidebar_links_to_a_version_that_can_be_installed() {
        let html = |news: &str| {
            let update = serde_json::json!({"news": news, "latest": "2.44.0"});
            sidebar_with(Mode::Hub, Some(update))
        };
        let link = html("available");
        assert!(link.contains("id=\"update-link\""), "{link}");
        assert!(link.contains("href=\"/settings#updates\""), "{link}");
        assert!(link.contains(" to 2.44.0"), "{link}");
        for news in ["up_to_date", "not_ready", "not_checked"] {
            assert!(!html(news).contains("update-link"), "{news}");
        }
    }

    /// AC7: only Monitor filters by repo.
    #[test]
    fn sidebar_has_no_repo_filter() {
        let html = sidebar_html(Mode::Hub);
        for gone in [
            "<select",
            "aria-label=\"Repos\"",
            "All repos",
            "aria-label=\"Intents\"",
        ] {
            assert!(!html.contains(gone), "{gone}: {html}");
        }
    }

    #[test]
    fn sidebar_in_hub_and_repo_mode_shows_app_version_badge() {
        for mode in [Mode::Hub, Mode::Repo] {
            let html = sidebar_html(mode);
            assert_eq!(
                badge_text(&html),
                format!("v{}", env!("CARGO_PKG_VERSION")),
                "{html}"
            );
        }
    }
}

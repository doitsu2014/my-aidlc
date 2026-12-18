//! The left sidebar: brand, the screens of this mode, the repo switcher, the Mode, GitHub and
//! connection badges and the theme switch. Board appears only in a hub.

use super::client::{use_session, Conn, NavLink};
use super::ui;
use super::{use_mode, Mode};
use leptos::prelude::*;
use leptos_router::hooks::use_location;
use serde_json::Value;

/// The Repo filter shared by the switcher and the Monitor ("" is All repos).
#[derive(Clone, Copy)]
pub struct RepoFilter(pub RwSignal<String>);

/// The hub from `/api/app` (`{root, name, description}`), once loaded.
#[derive(Clone, Copy)]
pub struct HubInfo(pub RwSignal<Option<Value>>);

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
    let nav = pages(mode)
        .iter()
        .map(|p| {
            let href = p.href;
            let current = Signal::derive(move || path.with(|at| current_page(at, mode)) == href);
            ui! {
                <NavLink href=href current=current>
                    <span aria-hidden="true" class="w-4 text-center">{p.icon}</span>{p.label}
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
    ui! {
        <aside id="sidebar" class="side sticky top-0 h-screen overflow-y-auto" aria-label="Sidebar">
            <div class="flex items-center gap-2.5 px-2 pt-1.5 pb-3">
                <span class="logo" aria-hidden="true">"ai"</span>
                <span class="font-semibold tracking-tight" title=brand_title>{brand}</span>
            </div>
            <RepoSwitcher/>
            <nav aria-label="Screens" class="nav">{nav}</nav>
            <div class="side-foot">
                <div class="flex flex-wrap gap-1.5">
                    <ModeBadge/>
                    {(mode == Mode::Hub).then(|| ui! { <GitHubBadge/> })}
                    <ConnectionBadge/>
                </div>
                <super::theme::ThemeSwitch/>
            </div>
        </aside>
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

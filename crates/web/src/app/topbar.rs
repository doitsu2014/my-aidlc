//! The single top bar: brand, Board · Monitor · Extensions · Settings, the Repo picker and the
//! Mode, GitHub and connection pills. Board appears only in a hub.

use super::client::{use_session, Conn, NavLink};
use super::ui;
use super::{use_mode, Mode};
use leptos::prelude::*;
use leptos_router::hooks::use_location;
use serde_json::Value;

/// The Repo filter shared by the picker and the Monitor ("" is All repos).
#[derive(Clone, Copy)]
pub struct RepoFilter(pub RwSignal<String>);

/// The hub from `/api/app` (`{root, name, description}`), once loaded.
#[derive(Clone, Copy)]
pub struct HubInfo(pub RwSignal<Option<Value>>);

#[component]
pub fn TopBar() -> impl IntoView {
    let mode = use_mode();
    let session = use_session();
    let repo = RwSignal::new(String::new());
    provide_context(RepoFilter(repo));
    let hub = RwSignal::new(None::<Value>);
    provide_context(HubInfo(hub));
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
    // The nav item of the current page: a board page is Board, the extensions page is Extensions.
    let current = move |href: &'static str| {
        Signal::derive(move || {
            let p = path.get();
            let at = if p.starts_with("/board") && p != "/board/extensions" {
                "/board".to_owned()
            } else if p == "/" {
                if mode == Mode::Hub {
                    "/board"
                } else {
                    "/monitor"
                }
                .to_owned()
            } else {
                p
            };
            at == href
        })
    };
    let extensions = if mode == Mode::Hub {
        "/board/extensions"
    } else {
        "/extensions"
    };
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
        <header id="topbar" class="sticky top-0 z-10 border-b border-border bg-bg">
            <div class="px-4 py-2 flex flex-wrap gap-x-4 gap-y-2 items-center">
                <span class="text-base font-semibold tracking-tight" title=brand_title>{brand}</span>
                <nav aria-label="Screens" class="flex gap-1">
                    {(mode == Mode::Hub).then(|| ui! { <NavLink href="/board" class="tab" current=current("/board")>"Board"</NavLink> })}
                    <NavLink href="/monitor" class="tab" current=current("/monitor")>"Monitor"</NavLink>
                    <NavLink href=extensions class="tab" current=current(extensions)>"Extensions"</NavLink>
                    <NavLink href="/settings" class="tab" current=current("/settings")>"Settings"</NavLink>
                </nav>
                <RepoPicker/>
                <span class="flex-1"></span>
                <ModePill/>
                {(mode == Mode::Hub).then(|| ui! { <GitHubPill/> })}
                <ConnectionPill/>
            </div>
        </header>
    }
}

/// `<select id="repo">`: "All repos", then the registry rows (missing ones disabled; hubs by name).
#[component]
fn RepoPicker() -> impl IntoView {
    let session = use_session();
    let RepoFilter(repo) = expect_context::<RepoFilter>();
    let rows =
        LocalResource::new(move || async move { session.get("/api/settings/registry").await.ok() });
    let options = move || {
        let roots = rows
            .get()
            .flatten()
            .map(|v| v["roots"].as_array().cloned().unwrap_or_default())
            .unwrap_or_default();
        roots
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
    ui! {
        <select id="repo" aria-label="Repo" on:change=move |ev| repo.set(event_target_value(&ev))>
            <option value="">"All repos"</option>
            <Suspense>{options}</Suspense>
        </select>
    }
}

#[component]
fn ModePill() -> impl IntoView {
    let text = match use_mode() {
        Mode::Hub => "Mode: hub",
        Mode::Repo => "Mode: repo",
    };
    ui! { <span id="pill-mode" class="pill">{text}</span> }
}

/// GitHub auth state of the hub (method and sign-in), from `/api/settings/github`.
#[component]
fn GitHubPill() -> impl IntoView {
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
    ui! { <span id="pill-github" class="pill"><Suspense fallback=|| "GitHub: …">{text}</Suspense></span> }
}

/// The last `/api` call: connected, signed out (401) or offline.
#[component]
fn ConnectionPill() -> impl IntoView {
    let session = use_session();
    let conn = move || session.conn.get();
    let text = move || match conn() {
        Conn::Unknown => "connecting",
        Conn::Ok => "connected",
        Conn::Unauthorized => "signed out",
        Conn::Offline => "offline",
    };
    ui! {
        <span id="pill-conn" class="pill" role="status">
            <span class="dot" class:dot-done=move || conn() == Conn::Ok class:bg-err=move || conn() == Conn::Unauthorized class:bg-warn=move || conn() == Conn::Offline></span>
            {text}
        </span>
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

//! The Leptos UI: rendered on the server (SSR), then hydrated in the browser. Data comes from the
//! `/api` routes on the client only (`client::Session::req`), so the server render shows the
//! loading state and never reads the token.

pub mod board;
#[cfg(feature = "hydrate")]
pub mod chart;
pub mod client;
pub mod extensions;
pub mod format;
pub mod monitor;
pub mod palette;
pub mod settings;
pub mod sidebar;
pub mod theme;

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

/// `view!` with a class on every element (`ui`). Any global class turns off Leptos's static-HTML
/// shortcut, which builds static subtrees in the browser through `template.innerHTML`: a Trusted
/// Types sink that `require-trusted-types-for 'script'; trusted-types 'none'` blocks. Every view
/// in `src/app` uses this macro; `app_sources_are_csp_safe` and `site_js_has_no_html_sinks` check it.
macro_rules! ui {
    ($($t:tt)*) => { ::leptos::prelude::view! { class="ui", $($t)* } };
}
pub(crate) use ui;

/// Mode 1 (one telemetry dashboard over the registered repos) or a hub with its board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Repo,
    Hub,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Repo => "repo",
            Mode::Hub => "hub",
        }
    }

    pub fn parse(s: &str) -> Mode {
        if s == "hub" {
            Mode::Hub
        } else {
            Mode::Repo
        }
    }
}

/// The mode the page was served in (server context, or the `dtech-mode` meta on the client).
pub fn use_mode() -> Mode {
    use_context::<Mode>().unwrap_or(Mode::Repo)
}

/// The whole document. The page CSP (with this response's nonce) is set by the server.
pub fn shell(options: LeptosOptions, mode: Mode) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en" class="dark">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <meta name="dtech-mode" content=mode.as_str()/>
                <script nonce=use_nonce()>{theme::PRE_HYDRATE_JS}</script>
                <title>"dtech-aidlc"</title>
                <link rel="stylesheet" href="/pkg/dtech-aidlc-web.css"/>
                <script src="/chart.umd.min.js" defer></script>
                <HydrationScripts options/>
            </head>
            <body>
                <App/>
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    let mode = use_mode();
    client::provide_session();
    theme::provide_theme();
    palette::provide_overlays();
    provide_context(sidebar::RepoFilter(RwSignal::new(String::new())));
    provide_context(sidebar::HubInfo(RwSignal::new(None)));
    let home = move || match mode {
        Mode::Hub => ui! { <HubHome/> }.into_any(),
        Mode::Repo => ui! { <monitor::MonitorView/> }.into_any(),
    };
    ui! {
        <Router>
            <div class="grid grid-cols-[232px_1fr] min-h-screen">
                <sidebar::Sidebar/>
                <div class="flex flex-col min-w-0">
                    <client::SignInNotice/>
                    <Routes fallback=|| ()>
                        <Route path=path!("/") view=home/>
                        <Route path=path!("/monitor") view=monitor::MonitorView/>
                        <Route path=path!("/settings") view=|| ui! { <settings::SettingsView/> }/>
                        <Route path=path!("/extensions") view=extensions::ExtensionsView/>
                        <Route path=path!("/board") view=board::BoardView/>
                        <Route path=path!("/board/task/:id") view=board::TaskView/>
                        <Route path=path!("/board/intent/:id") view=board::IntentView/>
                        <Route path=path!("/board/extensions") view=extensions::ExtensionsView/>
                    </Routes>
                </div>
                <palette::Overlays/>
            </div>
        </Router>
    }
}

/// `/` in a hub: the board, and the address becomes `/board` (the token fragment kept).
#[component]
fn HubHome() -> impl IntoView {
    let navigate = leptos_router::hooks::use_navigate();
    Effect::new(move |_| {
        let hash = client::location_hash();
        navigate(
            &format!("/board{hash}"),
            leptos_router::NavigateOptions {
                replace: true,
                scroll: false,
                ..Default::default()
            },
        );
    });
    ui! { <board::BoardView/> }
}

/// The parent page in a breadcrumb.
#[derive(Clone, Copy)]
pub struct Crumb {
    pub label: &'static str,
    pub href: &'static str,
}

/// The bar above every page body: the breadcrumb (`#page-title` is its leaf), the palette
/// trigger and the page's actions; then the page's status line, when it has one.
#[component]
pub fn PageBar(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] parent: Option<Crumb>,
    #[prop(optional)] msg: Option<RwSignal<String>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    // Absent only in component tests that render a view without `App`.
    let overlays = use_context::<palette::OverlaySignal>();
    let open_palette = move |_| {
        if let Some(o) = overlays {
            palette::open(o, palette::Overlay::Palette);
        }
    };
    let parent = parent.map(|Crumb { label, href }| {
        ui! { <client::NavLink href=href>{label}</client::NavLink><span aria-hidden="true">"/"</span> }
    });
    ui! {
        <header id="pagebar" class="pagebar">
            <nav aria-label="Breadcrumb" class="crumbs">
                {parent}
                <h1 id="page-title" tabindex="-1" class="m-0 text-base font-semibold tracking-tight text-text">{move || title.get()}</h1>
            </nav>
            <span class="flex-1"></span>
            <button id="palette-open" type="button" class="btn btn-ghost" aria-keyshortcuts="Meta+K Control+K" on:click=open_palette>
                "Jump to…"<span class="kbd">"⌘K"</span>
            </button>
            {children.map(|c| c())}
        </header>
        {msg.map(|msg| ui! { <div class="px-4 pt-2"><Status msg/></div> })}
    }
}

/// A titled card section.
#[component]
pub fn Card(
    #[prop(into)] title: String,
    #[prop(optional, into)] id: Option<String>,
    children: Children,
) -> impl IntoView {
    ui! {
        <section id=id class="card p-4 flex flex-col gap-4 min-w-0">
            <h2 class="card-title m-0">{title}</h2>
            {children()}
        </section>
    }
}

/// A labelled form field.
#[component]
pub fn Field(
    #[prop(into)] label: String,
    #[prop(optional)] grow: bool,
    children: Children,
) -> impl IntoView {
    ui! { <label class="field" class:grow=grow>{label}{children()}</label> }
}

/// A status line (`role="status"`) that shows `msg`.
#[component]
pub fn Status(msg: RwSignal<String>) -> impl IntoView {
    ui! { <p class="m-0 text-sm text-muted" role="status">{move || msg.get()}</p> }
}

/// A modal dialog over the page while `open` is true.
#[component]
pub fn Modal(
    #[prop(into)] title: String,
    #[prop(into)] open: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let children = StoredValue::new(children);
    ui! {
        <Show when=move || open.get()>
            <div class="fixed inset-0 z-20 flex items-start justify-center overflow-auto bg-black/60 p-6">
                <div role="dialog" aria-modal="true" class="card p-4 flex flex-col gap-4 w-full max-w-3xl">
                    <h2 class="card-title m-0">{title.get_value()}</h2>
                    {children.with_value(|c| c())}
                </div>
            </div>
        </Show>
    }
}

/// A view of an `/api` result: the content, or the error text.
pub fn or_error<T: IntoView + 'static>(
    r: Result<serde_json::Value, client::ApiError>,
    f: impl FnOnce(serde_json::Value) -> T,
) -> AnyView {
    match r {
        Ok(v) => f(v).into_any(),
        Err(e) => ui! { <p class="m-0 err">{e.to_string()}</p> }.into_any(),
    }
}

/// The server render of one component, with the contexts the page provides (tests).
#[cfg(all(test, feature = "ssr"))]
pub(crate) fn render<V: IntoView + 'static>(mode: Mode, f: impl FnOnce() -> V) -> String {
    Owner::new().with(|| {
        provide_context(mode);
        client::provide_session();
        f().to_html()
    })
}

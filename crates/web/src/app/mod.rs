//! The Leptos UI: rendered on the server (SSR), then hydrated in the browser. Data comes from the
//! `/api` routes on the client only (`client::Session::req`), so the server render shows the
//! loading state and never reads the token.

pub mod client;
pub mod topbar;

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
    let home = move || match mode {
        Mode::Hub => ui! { <ViewRoot id="view-board"/> }.into_any(),
        Mode::Repo => ui! { <ViewRoot id="view-monitor"/> }.into_any(),
    };
    ui! {
        <Router>
            <div class="min-h-screen flex flex-col">
                <topbar::TopBar/>
                <client::SignInNotice/>
                <Routes fallback=|| ()>
                    <Route path=path!("/") view=home/>
                    <Route path=path!("/monitor") view=|| ui! { <ViewRoot id="view-monitor"/> }/>
                    <Route path=path!("/settings") view=|| ui! { <ViewRoot id="view-settings"/> }/>
                    <Route path=path!("/extensions") view=|| ui! { <ViewRoot id="view-extensions"/> }/>
                    <Route path=path!("/board") view=|| ui! { <ViewRoot id="view-board"/> }/>
                    <Route path=path!("/board/task/:id") view=|| ui! { <ViewRoot id="view-task"/> }/>
                    <Route path=path!("/board/intent/:id") view=|| ui! { <ViewRoot id="view-intent"/> }/>
                    <Route path=path!("/board/extensions") view=|| ui! { <ViewRoot id="view-extensions"/> }/>
                </Routes>
            </div>
        </Router>
    }
}

/// An empty view root; each screen replaces its own in a later step.
#[component]
fn ViewRoot(id: &'static str) -> impl IntoView {
    ui! { <main id=id class="px-4 py-6 flex flex-col gap-6"></main> }
}

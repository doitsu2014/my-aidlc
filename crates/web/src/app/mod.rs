//! The Leptos UI: rendered on the server (SSR), then hydrated in the browser. Data comes from the
//! `/api` routes on the client only (`client::Session::req`), so the server render shows the
//! loading state and never reads the token.

pub mod board;
pub mod changes;
#[cfg(feature = "hydrate")]
pub mod chart;
pub mod client;
pub mod editor;
pub mod extensions;
pub mod format;
pub mod intent_status;
pub mod logo;
pub mod markdown;
pub mod mermaid;
pub mod mermaid_link;
pub mod monitor;
pub mod palette;
pub mod settings;
pub mod sidebar;
pub mod stage_cards;
pub mod task_delete;
pub mod task_table;
pub mod theme;

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;

/// The hub's version: the one `dtech-aidlc --version` prints (same workspace version, in `ssr` and `hydrate`).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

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
                <script nonce=use_nonce()>{editor::LOADER_JS}</script>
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
    theme::provide_vim();
    markdown::provide_md_view();
    mermaid::provide_mermaid();
    palette::provide_overlays();
    provide_context(sidebar::RepoFilter(RwSignal::new(String::new())));
    provide_context(sidebar::HubInfo(RwSignal::new(None)));
    provide_context(sidebar::Tasks {
        list: RwSignal::new(None),
        reload: RwSignal::new(0),
    });
    provide_context(task_table::BoardState::new());
    provide_context(sidebar::MonitorIntents {
        rows: RwSignal::new(Vec::new()),
        trace: RwSignal::new(String::new()),
    });
    let palette::OverlaySignal(overlay) = expect_context::<palette::OverlaySignal>();
    // The open drawer is modal: the page behind it takes no focus or clicks.
    let drawer_open = move || (overlay.get() == Some(palette::Overlay::Drawer)).then_some("");
    let home = move || match mode {
        Mode::Hub => ui! { <HubHome/> }.into_any(),
        Mode::Repo => ui! { <monitor::MonitorView/> }.into_any(),
    };
    ui! {
        <Router>
            <div class="grid lg:grid-cols-[232px_1fr] min-h-screen">
                <sidebar::Sidebar/>
                <div class="flex flex-col min-w-0" inert=drawer_open>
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
                    <mermaid::MermaidHost/>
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
            <NavToggle/>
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

/// The menu button that opens the sidebar drawer below 1024 px, with the Needs-you count.
#[component]
fn NavToggle() -> impl IntoView {
    let overlays = use_context::<palette::OverlaySignal>();
    let expanded = move || {
        overlays
            .is_some_and(|o| o.0.get() == Some(palette::Overlay::Drawer))
            .to_string()
    };
    let open = move |_| {
        if let Some(o) = overlays {
            palette::open(o, palette::Overlay::Drawer);
        }
    };
    ui! {
        <button id="nav-open" type="button" class="btn btn-ghost nav-toggle lg:hidden" aria-controls="sidebar"
            aria-expanded=expanded on:click=open>
            <span aria-hidden="true">"☰"</span><span class="sr-only">"Navigation"</span>
            {(use_context::<sidebar::Tasks>().is_some()).then(|| ui! { <sidebar::NeedsYouCount/> })}
        </button>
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

/// A modal dialog over the page while `open` is true; `narrow` for short forms (480px).
#[component]
pub fn Modal(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] open: Signal<bool>,
    #[prop(optional)] narrow: bool,
    /// For a document form (task content): 880 px.
    #[prop(optional)]
    wide: bool,
    children: ChildrenFn,
) -> impl IntoView {
    // The dialog's accessible name: its own heading.
    let name = StoredValue::new(format!(
        "dialog-{}",
        title.get_untracked().to_lowercase().replace(' ', "-")
    ));
    let children = StoredValue::new(children);
    ui! {
        <Show when=move || open.get()>
            <div class="fixed inset-0 z-20 flex items-start justify-center overflow-auto bg-black/60 p-6">
                <div role="dialog" aria-modal="true" aria-labelledby=name.get_value() class="card p-4 flex flex-col gap-4 w-full" class:max-w-3xl=!narrow && !wide class:modal-narrow=narrow class:modal-wide=wide>
                    <h2 id=name.get_value() class="card-title m-0">{move || title.get()}</h2>
                    {children.with_value(|c| c())}
                </div>
            </div>
        </Show>
    }
}

/// `text` with its `` `quoted` `` parts as code.
pub(crate) fn quoted(text: &str) -> AnyView {
    text.split('`')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(i, part)| {
            let part = part.to_owned();
            if i % 2 == 1 {
                ui! { <code>{part}</code> }.into_any()
            } else {
                part.into_any()
            }
        })
        .collect_view()
        .into_any()
}

/// What the keyboard may do in a dialog.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Keys {
    /// The dialog is closed.
    Off,
    /// Work runs that cannot be cancelled: the focus stays, Escape does nothing.
    Busy,
    On,
}

/// Keeps Tab among `controls` (ids, in page order) while the dialog is open, and runs `cancel` on
/// Escape, wherever the focus is.
pub(crate) fn dialog_keys(
    controls: &'static [&'static str],
    keys: impl Fn() -> Keys + 'static,
    cancel: impl Fn() + 'static,
) {
    #[cfg(feature = "hydrate")]
    {
        let overlays = use_context::<palette::OverlaySignal>();
        let handle = window_event_listener(leptos::ev::keydown, move |ev| {
            let covered = overlays.is_some_and(|o| o.0.get_untracked().is_some());
            let keys = keys();
            if covered || keys == Keys::Off {
                return;
            }
            match ev.key().as_str() {
                "Tab" => {
                    ev.prevent_default();
                    let usable: Vec<&str> = controls
                        .iter()
                        .copied()
                        .filter(|id| client::is_usable(id))
                        .collect();
                    if let Some(id) = next_control(&usable, &client::focused(), ev.shift_key()) {
                        client::focus(id);
                    }
                }
                "Escape" if keys == Keys::On => {
                    ev.prevent_default();
                    cancel();
                }
                _ => {}
            }
        });
        on_cleanup(move || handle.remove());
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (controls, keys, cancel);
}

/// The control after `focused`, or before it with `back`; past an end it starts at the other one.
#[cfg_attr(not(any(test, feature = "hydrate")), expect(dead_code))]
fn next_control<'a>(controls: &[&'a str], focused: &str, back: bool) -> Option<&'a str> {
    let at = controls.iter().position(|id| *id == focused);
    let n = controls.len();
    let next = match (at, back) {
        (None, false) => 0,
        (None, true) => n.checked_sub(1)?,
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
    };
    controls.get(next).copied()
}

/// Previous / Next of a paged table, with its status text. The buttons stay in the page while the
/// table changes, so the keyboard keeps its place.
#[component]
pub fn Pager(
    /// The accessible name.
    label: &'static str,
    window: Memo<format::PageWindow>,
    page: RwSignal<usize>,
    #[prop(into)] status: Signal<String>,
    /// The ids of the status text and the two buttons.
    ids: [&'static str; 3],
    /// Runs after a page change.
    #[prop(optional, into)]
    moved: Option<Callback<()>>,
) -> impl IntoView {
    let [status_id, prev_id, next_id] = ids;
    let first = move || window.get().page == 0;
    let last = move || window.get().page + 1 >= window.get().pages;
    let go = move |to: usize| {
        page.set(to);
        if let Some(moved) = moved {
            moved.run(());
        }
        // A button that is now disabled gives the focus to the other one.
        let w = window.get_untracked();
        if w.page == 0 {
            palette::next_tick(move || client::focus(next_id));
        } else if w.page + 1 >= w.pages {
            palette::next_tick(move || client::focus(prev_id));
        }
    };
    ui! {
        <nav aria-label=label class="flex items-center gap-3 flex-wrap">
            <span id=status_id aria-live="polite">{move || status.get()}</span>
            <button id=prev_id type="button" class="btn" disabled=first on:click=move |_| go(window.get_untracked().page.saturating_sub(1))>"Previous"</button>
            <button id=next_id type="button" class="btn" disabled=last on:click=move |_| go(window.get_untracked().page + 1)>"Next"</button>
        </nav>
    }
}

/// The six-segment stage rail of one intent. Segment hues come from CSS (`.rail i:nth-child`);
/// the aria label carries stage, position and state, so the state is not colour-only.
#[component]
pub fn StageRail(#[prop(into)] stage: String, state: format::RailState) -> impl IntoView {
    let (segs, label) = format::rail(&stage, state);
    ui! {
        <div class="rail" role="img" aria-label=label>
            {segs.into_iter().map(|c| ui! { <i class=c></i> }).collect_view()}
        </div>
    }
}

/// A runner, stage or outcome state as a v4 badge. No state is the not-run state, `pending`.
#[component]
pub fn Badge(#[prop(into)] state: String) -> impl IntoView {
    let label = if state.is_empty() {
        "pending".to_owned()
    } else {
        state
    };
    let class = format::badge_class(&label);
    ui! { <span class=class>{label}</span> }
}

/// A stage as a `.stage` chip; the hue comes from CSS `.stage[data-stage]`, never from Rust. No
/// stage is a muted dash; a name outside the six stages is plain muted text, never a blank chip.
#[component]
pub fn StageChip(#[prop(into)] stage: String) -> impl IntoView {
    if format::STAGES.contains(&stage.as_str()) {
        let label = stage.clone();
        ui! { <span class="stage" data-stage=stage>{label}</span> }.into_any()
    } else if stage.is_empty() {
        ui! { <span class="text-subtle">"—"</span> }.into_any()
    } else {
        ui! { <span class="text-muted">{stage}</span> }.into_any()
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

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::format::RailState;
    use super::*;

    /// The class attribute values of every `<tag` in `html`, in order.
    fn classes_of(html: &str, tag: &str) -> Vec<String> {
        html.split(tag)
            .skip(1)
            .map(|el| {
                let el = &el[..el.find('>').unwrap()];
                let at = el.find("class=\"").map_or(el.len(), |i| i + 7);
                el[at..].split('"').next().unwrap_or("").to_owned()
            })
            .collect()
    }

    #[test]
    fn next_control_goes_around_in_both_directions() {
        let ids = ["ack", "cancel", "discard"];
        for (focused, back, next) in [
            ("ack", false, "cancel"),
            ("discard", false, "ack"),
            ("ack", true, "discard"),
            ("elsewhere", false, "ack"),
            ("elsewhere", true, "discard"),
        ] {
            assert_eq!(next_control(&ids, focused, back), Some(next), "{focused}");
        }
        for back in [false, true] {
            assert_eq!(next_control(&["one"], "one", back), Some("one"));
            assert_eq!(next_control(&[], "", back), None);
        }
    }

    #[test]
    fn app_version_equals_workspace_package_version() {
        let manifest = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"),
        )
        .unwrap();
        let version = manifest
            .lines()
            .skip_while(|l| l.trim() != "[workspace.package]")
            .skip(1)
            .take_while(|l| !l.starts_with('['))
            .find_map(|l| l.strip_prefix("version = "))
            .map(|v| v.trim().trim_matches('"'));
        assert_eq!(version, Some(APP_VERSION));
    }

    #[test]
    fn stage_rail_deploy_waiting_renders_six_segments_and_label() {
        let html = render(
            Mode::Hub,
            || ui! { <StageRail stage="deploy" state=RailState::Waiting/> },
        );
        let rail = &classes_of(&html, "<div")[0];
        assert!(rail.split_whitespace().any(|c| c == "rail"), "{html}");
        assert!(html.contains("role=\"img\""), "{html}");
        assert!(
            html.contains("aria-label=\"deploy 5/6, awaiting you\""),
            "{html}"
        );
        let segs = classes_of(&html, "<i");
        assert_eq!(segs.len(), 6, "{html}");
        assert!(segs[4].split_whitespace().any(|c| c == "wait"), "{html}");
    }

    #[test]
    fn badge_empty_state_shows_pending() {
        let html = render(Mode::Hub, || ui! { <Badge state=""/> });
        let class = &classes_of(&html, "<span")[0];
        let words: Vec<&str> = class.split_whitespace().filter(|w| *w != "ui").collect();
        assert_eq!(words, ["badge"], "{html}");
        assert!(html.contains(">pending<"), "{html}");
    }

    #[test]
    fn badge_running_is_info_live() {
        let html = render(Mode::Hub, || ui! { <Badge state="running"/> });
        let class = &classes_of(&html, "<span")[0];
        let words: Vec<&str> = class.split_whitespace().filter(|w| *w != "ui").collect();
        assert_eq!(words, ["badge", "info", "live"], "{html}");
        assert!(html.contains(">running<"), "{html}");
    }

    #[test]
    fn stage_chip_renders_known_empty_and_other() {
        let words = |html: &str| -> Vec<String> {
            classes_of(html, "<span")[0]
                .split_whitespace()
                .filter(|w| *w != "ui")
                .map(str::to_owned)
                .collect()
        };
        let known = render(Mode::Hub, || ui! { <StageChip stage="build"/> });
        assert_eq!(words(&known), ["stage"], "{known}");
        assert!(known.contains("data-stage=\"build\""), "{known}");
        assert!(known.contains(">build<"), "{known}");

        let empty = render(Mode::Hub, || ui! { <StageChip stage=""/> });
        assert_eq!(words(&empty), ["text-subtle"], "{empty}");
        assert!(empty.contains('—'), "{empty}");

        let other = render(Mode::Hub, || ui! { <StageChip stage="review"/> });
        assert_eq!(words(&other), ["text-muted"], "{other}");
        assert!(other.contains(">review<"), "{other}");
        assert!(!other.contains("data-stage"), "{other}");
    }

    fn nav_toggle_html(open: Option<palette::Overlay>) -> String {
        render(Mode::Hub, move || {
            provide_context(palette::OverlaySignal(RwSignal::new(open)));
            provide_context(sidebar::Tasks {
                list: RwSignal::new(Some(Ok(serde_json::json!([{"id": "t-0001", "title": "T",
                    "intents": ["a"], "suggest_done": false, "intents_detail": [
                    {"id": "a", "title": "A", "stage": "plan", "status": "ready", "repos": [],
                     "runner": "awaiting_approval"}]}])))),
                reload: RwSignal::new(0),
            });
            ui! { <NavToggle/> }
        })
    }

    #[test]
    fn nav_toggle_closed_is_collapsed_with_needs_you_count() {
        let html = nav_toggle_html(None);
        for want in [
            "id=\"nav-open\"",
            "aria-controls=\"sidebar\"",
            "aria-expanded=\"false\"",
            "lg:hidden",
            "Needs you: ",
            ">1<",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
    }

    #[test]
    fn nav_toggle_with_drawer_open_is_expanded() {
        let html = nav_toggle_html(Some(palette::Overlay::Drawer));
        assert!(html.contains("aria-expanded=\"true\""), "{html}");
        let other = nav_toggle_html(Some(palette::Overlay::Palette));
        assert!(other.contains("aria-expanded=\"false\""), "{other}");
    }

    #[test]
    fn modal_narrow_toggles_width() {
        let dialog = |narrow: bool| {
            let html = render(Mode::Hub, move || {
                ui! { <Modal title="T" open=Signal::stored(true) narrow>"x"</Modal> }
            });
            classes_of(&html, "<div")[1].clone()
        };
        let narrow = dialog(true);
        assert!(
            narrow.contains("modal-narrow") && !narrow.contains("max-w-3xl"),
            "{narrow}"
        );
        let wide = dialog(false);
        assert!(
            wide.contains("max-w-3xl") && !wide.contains("modal-narrow"),
            "{wide}"
        );
    }
}

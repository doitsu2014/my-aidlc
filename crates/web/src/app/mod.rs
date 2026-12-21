//! The Leptos UI: rendered on the server (SSR), then hydrated in the browser. Data comes from the
//! `/api` routes on the client only (`client::Session::req`), so the server render shows the
//! loading state and never reads the token.

pub mod board;
#[cfg(feature = "hydrate")]
pub mod chart;
pub mod client;
pub mod editor;
pub mod extensions;
pub mod format;
pub mod markdown;
pub mod mermaid;
pub mod monitor;
pub mod palette;
pub mod settings;
pub mod sidebar;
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
    #[prop(into)] title: String,
    #[prop(into)] open: Signal<bool>,
    #[prop(optional)] narrow: bool,
    /// For a document form (task content): 880 px.
    #[prop(optional)]
    wide: bool,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let children = StoredValue::new(children);
    ui! {
        <Show when=move || open.get()>
            <div class="fixed inset-0 z-20 flex items-start justify-center overflow-auto bg-black/60 p-6">
                <div role="dialog" aria-modal="true" class="card p-4 flex flex-col gap-4 w-full" class:max-w-3xl=!narrow && !wide class:modal-narrow=narrow class:modal-wide=wide>
                    <h2 class="card-title m-0">{title.get_value()}</h2>
                    {children.with_value(|c| c())}
                </div>
            </div>
        </Show>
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

/// The six-step stepper of the intent header: number, stage name and the stage row's status
/// (` · <policy>` and ` · rev <short>` when it has them); the row's note is the step's title.
/// Step classes follow the rail of the same stage and state.
#[component]
pub fn Stepper(
    #[prop(into)] stage: String,
    state: format::RailState,
    rows: Vec<serde_json::Value>,
) -> impl IntoView {
    fn non_empty(v: &serde_json::Value) -> Option<&str> {
        v.as_str().filter(|s| !s.is_empty())
    }
    let (segs, _) = format::rail(&stage, state);
    let steps = format::STAGES
        .iter()
        .zip(segs)
        .enumerate()
        .map(|(i, (name, seg))| {
            let (class, current) = match seg {
                "done" => ("step done", None),
                "" => ("step", None),
                _ => ("step cur", Some("step")),
            };
            let line_class = match seg {
                "wait" => "s text-warn",
                "blocked" => "s text-err",
                _ => "s",
            };
            let row = rows.iter().find(|r| r["stage"] == *name);
            let line = row
                .map(|r| {
                    let mut line = settings::text(&r["status"]);
                    if let Some(p) = non_empty(&r["policy"]) {
                        line += &format!(" · {p}");
                    }
                    if let Some(rev) = non_empty(&r["revision"]) {
                        line += &format!(" · rev {}", format::short(Some(rev)));
                    }
                    line
                })
                .unwrap_or_default();
            let note = row.and_then(|r| non_empty(&r["note"])).map(str::to_owned);
            ui! {
                <li class=class aria-current=current title=note>
                    <div class="n">{format!("{:02}", i + 1)}</div>
                    <div class="t">{*name}</div>
                    <div class=line_class>{line}</div>
                </li>
            }
        })
        .collect_view();
    ui! { <ol class="stepper list-none m-0 p-0">{steps}</ol> }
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
    use super::format::{RailState, STAGES};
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

    fn stage_rows(status: &str) -> Vec<serde_json::Value> {
        STAGES
            .iter()
            .map(|s| serde_json::json!({"stage": s, "status": status, "policy": "human"}))
            .collect()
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

    /// The step classes of a rendered stepper, each without the `ui` marker class.
    fn steps(html: &str) -> Vec<Vec<String>> {
        classes_of(html, "<li")
            .iter()
            .map(|c| {
                c.split_whitespace()
                    .filter(|w| *w != "ui")
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn stepper_deploy_waiting_marks_four_done_and_current() {
        let html = render(Mode::Hub, || {
            ui! { <Stepper stage="deploy" state=RailState::Waiting rows=stage_rows("ready")/> }
        });
        let steps = steps(&html);
        assert_eq!(steps.len(), 6, "{html}");
        for step in &steps[..4] {
            assert_eq!(step, &["step", "done"], "{html}");
        }
        assert_eq!(steps[4], ["step", "cur"], "{html}");
        assert_eq!(steps[5], ["step"], "{html}");
        assert_eq!(html.matches("aria-current=\"step\"").count(), 1, "{html}");
        let fifth = html.split("<li").nth(5).unwrap();
        assert!(fifth.contains("aria-current=\"step\""), "{html}");
        assert!(
            fifth.contains("text-warn") && fifth.contains("ready · human"),
            "{html}"
        );
        assert_eq!(html.matches("text-warn").count(), 1, "{html}");
    }

    #[test]
    fn stepper_build_current_marks_two_done() {
        let html = render(Mode::Hub, || {
            ui! { <Stepper stage="build" state=RailState::Current rows=stage_rows("pending")/> }
        });
        let steps = steps(&html);
        assert_eq!(steps.len(), 6, "{html}");
        assert_eq!(steps[..2], [["step", "done"], ["step", "done"]], "{html}");
        assert_eq!(steps[2], ["step", "cur"], "{html}");
        for step in &steps[3..] {
            assert_eq!(step, &["step"], "{html}");
        }
        assert!(
            !html.contains("text-warn") && !html.contains("text-err"),
            "{html}"
        );
    }

    #[test]
    fn stepper_row_with_revision_and_note_shows_rev_and_title() {
        let mut rows = stage_rows("approved");
        rows[2] = serde_json::json!({"stage": "build", "status": "pending", "policy": "human",
            "revision": "fnv1a64:1c0e9a8b7c6d", "note": "rejected: fix X"});
        let html = render(Mode::Hub, || {
            ui! { <Stepper stage="build" state=RailState::Current rows/> }
        });
        let third = html.split("<li").nth(3).unwrap();
        assert!(third.contains("pending · human · rev 1c0e9a8b7c"), "{html}");
        assert!(third.contains("title=\"rejected: fix X\""), "{html}");
        assert_eq!(html.matches("title=").count(), 1, "{html}");
        assert_eq!(html.matches(" · rev ").count(), 1, "{html}");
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

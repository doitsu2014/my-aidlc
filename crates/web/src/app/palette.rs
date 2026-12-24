//! Global keyboard: `⌘K` / `Ctrl+K` opens the command palette, `?` the shortcuts dialog, `Esc`
//! closes either. `A` / `R` belong to the intent page's decision card and `N` (New task) to the
//! Board; each listens for its keys itself and ignores them while any dialog is open. The decisions (`shortcut`, `items`, `filter`)
//! are plain functions; the DOM glue runs only after hydration. Keys typed in an editable element
//! are never taken.

use super::client::{self, use_navigate_keep_hash, use_session};
use super::sidebar::{pages, RepoFilter};
use super::theme::{self, ThemeSignal};
use super::{settings, ui, use_mode, Modal, Mode};
use leptos::prelude::*;
use serde_json::Value;
use std::time::Duration;

/// The overlay on top of the page; one at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Palette,
    Shortcuts,
    /// The sidebar as a drawer below 1024 px (the page bar's menu button opens it).
    Drawer,
    /// A page's own `aria-modal` dialog (any `Modal`). Found in the DOM by `modal_open`; never
    /// stored in `OverlaySignal`.
    Dialog,
}

#[derive(Clone, Copy)]
pub struct OverlaySignal(pub RwSignal<Option<Overlay>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    OpenPalette,
    OpenShortcuts,
    Close,
    Approve,
    FocusReason,
    NewTask,
}

/// A key press, as the global handler sees it.
pub struct KeyPress<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
}

/// The global shortcut of a key press. `None` for every other key (arrows included) and for any
/// key typed in an editable element; only `Escape` acts while an overlay is open.
pub fn shortcut(k: &KeyPress, in_editable: bool, open: Option<Overlay>) -> Option<Shortcut> {
    if open.is_some() {
        return (k.key == "Escape").then_some(Shortcut::Close);
    }
    if in_editable {
        return None;
    }
    match k.key {
        "k" | "K" if (k.meta || k.ctrl) && !k.alt => Some(Shortcut::OpenPalette),
        // Shift is ignored: most layouts need it for `?`.
        "?" if !(k.ctrl || k.meta || k.alt) => Some(Shortcut::OpenShortcuts),
        "a" | "A" if !(k.ctrl || k.meta || k.alt) => Some(Shortcut::Approve),
        "r" | "R" if !(k.ctrl || k.meta || k.alt) => Some(Shortcut::FocusReason),
        "n" | "N" if !(k.ctrl || k.meta || k.alt) => Some(Shortcut::NewTask),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Tasks,
    Intents,
    Repos,
    Settings,
    Actions,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Tasks => "Tasks",
            Section::Intents => "Intents",
            Section::Repos => "Repos",
            Section::Settings => "Settings",
            Section::Actions => "Actions",
        }
    }
}

/// What an entry does when it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An app path.
    Go(String),
    /// A Settings tab key.
    SettingsTab(&'static str),
    /// A registry repo name, for the Repo filter.
    Repo(String),
    ToggleTheme,
    ShowShortcuts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub section: Section,
    pub label: String,
    pub target: Target,
}

/// The palette entries of a mode, in section order. `tasks` is the `/api/tasks` list and
/// `registry` the `/api/settings/registry` reply; either may be missing (not loaded or failed).
/// Mode 1 gets no Board, task or intent entry (D4).
pub fn items(mode: Mode, tasks: Option<&Value>, registry: Option<&Value>) -> Vec<PaletteItem> {
    let item = |section, label: String, target| PaletteItem {
        section,
        label,
        target,
    };
    let rows = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    if mode == Mode::Hub {
        let tasks = rows(tasks);
        for t in &tasks {
            let (id, title) = (settings::text(&t["id"]), settings::text(&t["title"]));
            out.push(item(
                Section::Tasks,
                format!("{id} {title}"),
                Target::Go(format!("/board/task/{id}")),
            ));
        }
        for t in &tasks {
            let title = settings::text(&t["title"]);
            for intent in rows(Some(&t["intents"])).iter().filter_map(Value::as_str) {
                out.push(item(
                    Section::Intents,
                    format!("{intent} · {title}"),
                    Target::Go(format!("/board/intent/{intent}")),
                ));
            }
        }
    }
    for r in rows(registry.map(|r| &r["roots"])) {
        if r["status"] != "missing" {
            let name = settings::text(&r["name"]);
            let label = r["hub_name"]
                .as_str()
                .map_or_else(|| name.clone(), str::to_owned);
            out.push(item(Section::Repos, label, Target::Repo(name)));
        }
    }
    for (key, label) in settings::tabs(mode) {
        out.push(item(
            Section::Settings,
            (*label).to_owned(),
            Target::SettingsTab(key),
        ));
    }
    for p in pages(mode) {
        out.push(item(
            Section::Actions,
            format!("Go to {}", p.label),
            Target::Go(p.href.to_owned()),
        ));
    }
    out.push(item(
        Section::Actions,
        "Switch to light/dark theme".to_owned(),
        Target::ToggleTheme,
    ));
    out.push(item(
        Section::Actions,
        "Keyboard shortcuts".to_owned(),
        Target::ShowShortcuts,
    ));
    out
}

/// The indices of the entries whose label contains `query`, ignoring case, in order.
pub fn filter(items: &[PaletteItem], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.label.to_lowercase().contains(&query))
        .map(|(n, _)| n)
        .collect()
}

/// The rows of the "Keyboard shortcuts" dialog: keys, then what they do. Later phases add theirs.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("⌘K / Ctrl+K", "Open the command palette"),
    ("?", "Show this list"),
    ("Esc", "Close"),
    ("↑ ↓ Enter", "Choose in the palette"),
    (
        "← → Home End",
        "Move between tabs (intent, Monitor, Settings)",
    ),
    ("A", "Approve the open gate (intent page)"),
    ("R", "Reject: opens the reason (intent page)"),
    ("N", "New task (Board)"),
];

pub fn provide_overlays() {
    provide_context(OverlaySignal(RwSignal::new(None)));
}

// The element that had the focus when the first overlay opened, to get it back on close. Wasm is
// single-threaded, and both the global keys and the page bar button open overlays.
#[cfg(feature = "hydrate")]
thread_local! {
    static RETURN_TO: std::cell::RefCell<Option<web_sys::HtmlElement>> =
        const { std::cell::RefCell::new(None) };
}

/// Opens `which`; the focused element is remembered if no overlay was open.
pub fn open(OverlaySignal(overlay): OverlaySignal, which: Overlay) {
    #[cfg(feature = "hydrate")]
    if overlay.get_untracked().is_none() {
        use wasm_bindgen::JsCast;
        let active = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
        RETURN_TO.with(|r| *r.borrow_mut() = active);
    }
    overlay.set(Some(which));
}

/// Closes the overlay and gives the focus back to the remembered element (Esc, Close). After
/// the current task: the drawer keeps the page `inert` until the close has rendered.
pub fn close(OverlaySignal(overlay): OverlaySignal) {
    overlay.set(None);
    #[cfg(feature = "hydrate")]
    if let Some(el) = RETURN_TO.with(|r| r.borrow_mut().take()) {
        next_tick(move || {
            let _ = el.focus();
        });
    }
}

/// Closes the overlay for a navigation: the focus goes to the new page, not back.
pub(crate) fn leave(OverlaySignal(overlay): OverlaySignal) {
    overlay.set(None);
    #[cfg(feature = "hydrate")]
    RETURN_TO.with(|r| r.borrow_mut().take());
}

/// Runs `f` after the current task (the new route has rendered by then).
pub(crate) fn next_tick(f: impl FnOnce() + 'static) {
    set_timeout(f, Duration::ZERO);
}

/// The global keys, the palette and the shortcuts dialog; closed in the server render.
#[component]
pub fn Overlays() -> impl IntoView {
    let OverlaySignal(overlay) = expect_context::<OverlaySignal>();
    #[cfg(feature = "hydrate")]
    global_keys(OverlaySignal(overlay));
    ui! {
        <Show when=move || overlay.get() == Some(Overlay::Palette)><Palette/></Show>
        <ShortcutsHelp/>
    }
}

/// Whether keys typed in an element are text, not shortcuts: an input, textarea, select,
/// contenteditable element or Markdown editor host (keys from inside its shadow root reach the
/// window retargeted to the host).
pub fn editable_target(tag: &str, content_editable: bool, editor_host: bool) -> bool {
    matches!(tag, "INPUT" | "TEXTAREA" | "SELECT") || content_editable || editor_host
}

/// Whether a key event comes from an editable element (`editable_target`).
#[cfg(feature = "hydrate")]
pub fn in_editable(ev: &leptos::ev::KeyboardEvent) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        .is_some_and(|el| {
            editable_target(
                &el.tag_name(),
                el.is_content_editable(),
                el.has_attribute("data-dtech-editor"),
            )
        })
}

/// Whether any `aria-modal` dialog is in the DOM. `Modal` and the palette mount theirs only while
/// open.
#[cfg(feature = "hydrate")]
pub fn modal_open() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector("[aria-modal=\"true\"]").ok().flatten())
        .is_some()
}

/// One window `keydown` listener. It acts only on a global shortcut (and then prevents the
/// default); every other key, arrows, `A`/`R` and keys in editable elements included, is left alone.
#[cfg(feature = "hydrate")]
fn global_keys(overlays: OverlaySignal) {
    let _ = window_event_listener(leptos::ev::keydown, move |ev| {
        let key = ev.key();
        let press = KeyPress {
            key: &key,
            ctrl: ev.ctrl_key(),
            meta: ev.meta_key(),
            alt: ev.alt_key(),
        };
        let Some(action) = shortcut(&press, in_editable(&ev), overlays.0.get_untracked()) else {
            return;
        };
        match action {
            Shortcut::OpenPalette => open(overlays, Overlay::Palette),
            Shortcut::OpenShortcuts => open(overlays, Overlay::Shortcuts),
            Shortcut::Close => close(overlays),
            // The decision card's own listener handles these, only while it is shown.
            Shortcut::Approve | Shortcut::FocusReason | Shortcut::NewTask => return,
        }
        ev.prevent_default();
    });
}

/// The command palette: a combobox over the entries of `items`, filtered as you type.
#[component]
fn Palette() -> impl IntoView {
    let overlays = expect_context::<OverlaySignal>();
    let theme_signal = expect_context::<ThemeSignal>();
    let RepoFilter(repo) = expect_context::<RepoFilter>();
    let mode = use_mode();
    let session = use_session();
    let navigate = use_navigate_keep_hash();
    let data = LocalResource::new(move || async move {
        let registry = session.get("/api/settings/registry").await.ok();
        let tasks = match mode {
            Mode::Hub => session.get("/api/tasks").await.ok(),
            Mode::Repo => None,
        };
        (tasks, registry)
    });
    let query = RwSignal::new(String::new());
    let selected = RwSignal::new(0usize);
    let shown = Memo::new(move |_| {
        let (tasks, registry) = data.get().unwrap_or_default();
        let all = items(mode, tasks.as_ref(), registry.as_ref());
        query.with(|q| {
            filter(&all, q)
                .into_iter()
                .map(|i| all[i].clone())
                .collect::<Vec<_>>()
        })
    });
    Effect::new(move |_| next_tick(|| client::focus("palette-input")));
    let run = move |target: Target| match target {
        Target::Go(path) => {
            leave(overlays);
            navigate(&path);
            next_tick(|| client::focus("page-title"));
        }
        Target::SettingsTab(key) => {
            leave(overlays);
            navigate("/settings");
            next_tick(move || {
                let tab = format!("tab-{key}");
                client::click(&tab);
                client::focus(&tab);
            });
        }
        Target::Repo(name) => {
            repo.set(name);
            leave(overlays);
            navigate("/monitor");
            next_tick(|| client::focus("page-title"));
        }
        Target::ToggleTheme => {
            theme::apply(theme_signal, theme_signal.0.get_untracked().toggled());
            close(overlays);
        }
        Target::ShowShortcuts => overlays.0.set(Some(Overlay::Shortcuts)),
    };
    // Escape is handled by the global keys.
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let n = shown.with(Vec::len);
        match ev.key().as_str() {
            "ArrowDown" | "ArrowUp" if n > 0 => {
                ev.prevent_default();
                let step = if ev.key() == "ArrowDown" { 1 } else { n - 1 };
                selected.update(|i| *i = (*i + step) % n);
            }
            // The input is the only stop; the arrows choose.
            "Tab" => ev.prevent_default(),
            "Enter" => {
                ev.prevent_default();
                if let Some(item) = shown.with(|s| s.get(selected.get_untracked()).cloned()) {
                    run(item.target);
                }
            }
            _ => {}
        }
    };
    let rows = move || {
        let sel = selected.get();
        let mut section = None;
        shown
            .get()
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let head = (section != Some(item.section)).then(|| {
                    section = Some(item.section);
                    ui! { <li role="presentation" class="px-2 pt-2 pb-1 text-xs font-semibold uppercase tracking-wide text-muted">{item.section.label()}</li> }
                });
                ui! {
                    {head}
                    <li role="option" id=format!("palette-opt-{i}") aria-selected=(i == sel).to_string()
                        class="px-2 py-1.5 rounded-md text-sm text-muted aria-selected:bg-accent-dim aria-selected:text-text">{item.label}</li>
                }
            })
            .collect_view()
    };
    let active =
        move || (!shown.with(Vec::is_empty)).then(|| format!("palette-opt-{}", selected.get()));
    ui! {
        <div class="modal-back palette">
            <div role="dialog" aria-modal="true" aria-label="Command palette" class="card p-3 modal">
                <input id="palette-input" type="text" role="combobox" aria-expanded="true" aria-controls="palette-list"
                    aria-autocomplete="list" aria-activedescendant=active aria-label="Jump to" placeholder="Jump to…" autocomplete="off"
                    prop:value=move || query.get() on:input=move |ev| { query.set(event_target_value(&ev)); selected.set(0); } on:keydown=on_key/>
                <ul id="palette-list" role="listbox" aria-label="Results" class="list-none m-0 p-0 min-h-0 overflow-auto">{rows}</ul>
            </div>
        </div>
    }
}

/// The "Keyboard shortcuts" dialog; its Close button gets the focus on open.
#[component]
fn ShortcutsHelp() -> impl IntoView {
    let overlays = expect_context::<OverlaySignal>();
    let open = Signal::derive(move || overlays.0.get() == Some(Overlay::Shortcuts));
    Effect::new(move |_| {
        if open.get() {
            next_tick(|| client::focus("shortcuts-close"));
        }
    });
    let rows = || {
        SHORTCUTS
            .iter()
            .map(|(keys, what)| ui! { <tr><td><span class="kbd">{*keys}</span></td><td>{*what}</td></tr> })
            .collect_view()
    };
    ui! {
        <Modal title="Keyboard shortcuts" open narrow=true cancel=move |()| close(overlays)>
            <div class="modal-bd"><table class="keys"><tbody>{rows}</tbody></table></div>
            <div class="modal-ft"><button id="shortcuts-close" type="button" class="btn" on:click=move |_| close(overlays)>"Close"</button></div>
        </Modal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(key: &str, ctrl: bool, meta: bool, alt: bool) -> Option<Shortcut> {
        shortcut(
            &KeyPress {
                key,
                ctrl,
                meta,
                alt,
            },
            false,
            None,
        )
    }

    #[test]
    fn k_with_meta_opens_palette() {
        assert_eq!(key("k", false, true, false), Some(Shortcut::OpenPalette));
    }

    #[test]
    fn upper_k_with_ctrl_opens_palette() {
        assert_eq!(key("K", true, false, false), Some(Shortcut::OpenPalette));
    }

    #[test]
    fn k_with_ctrl_alt_is_none() {
        assert_eq!(key("k", true, false, true), None);
    }

    #[test]
    fn k_in_editable_is_none() {
        let k = KeyPress {
            key: "k",
            ctrl: false,
            meta: true,
            alt: false,
        };
        assert_eq!(shortcut(&k, true, None), None);
    }

    #[test]
    fn escape_with_palette_open_closes_even_in_editable() {
        let esc = KeyPress {
            key: "Escape",
            ctrl: false,
            meta: false,
            alt: false,
        };
        assert_eq!(
            shortcut(&esc, true, Some(Overlay::Palette)),
            Some(Shortcut::Close)
        );
        assert_eq!(shortcut(&esc, false, None), None);
    }

    #[test]
    fn question_mark_opens_shortcuts() {
        assert_eq!(key("?", false, false, false), Some(Shortcut::OpenShortcuts));
        assert_eq!(key("?", true, false, false), None);
    }

    #[test]
    fn question_mark_in_editable_is_none() {
        let q = KeyPress {
            key: "?",
            ctrl: false,
            meta: false,
            alt: false,
        };
        assert_eq!(shortcut(&q, true, None), None);
    }

    #[test]
    fn a_and_upper_a_approve() {
        assert_eq!(key("a", false, false, false), Some(Shortcut::Approve));
        assert_eq!(key("A", false, false, false), Some(Shortcut::Approve));
    }

    #[test]
    fn r_and_upper_r_focus_reason() {
        assert_eq!(key("r", false, false, false), Some(Shortcut::FocusReason));
        assert_eq!(key("R", false, false, false), Some(Shortcut::FocusReason));
    }

    fn plain(key: &str) -> KeyPress<'_> {
        KeyPress {
            key,
            ctrl: false,
            meta: false,
            alt: false,
        }
    }

    #[test]
    fn a_in_editable_is_none() {
        assert_eq!(shortcut(&plain("a"), true, None), None);
        assert_eq!(shortcut(&plain("r"), true, None), None);
    }

    #[test]
    fn a_with_ctrl_meta_or_alt_is_none() {
        assert_eq!(key("a", true, false, false), None);
        assert_eq!(key("a", false, true, false), None);
        assert_eq!(key("a", false, false, true), None);
        assert_eq!(key("r", false, true, false), None);
    }

    #[test]
    fn a_with_overlay_open_is_none() {
        for o in [Overlay::Palette, Overlay::Shortcuts, Overlay::Drawer] {
            assert_eq!(shortcut(&plain("a"), false, Some(o)), None);
            assert_eq!(shortcut(&plain("r"), false, Some(o)), None);
        }
    }

    #[test]
    fn drawer_open_takes_only_escape() {
        for k in ["a", "r", "n", "?"] {
            assert_eq!(
                shortcut(&plain(k), false, Some(Overlay::Drawer)),
                None,
                "{k}"
            );
        }
        let cmd_k = KeyPress {
            key: "k",
            ctrl: false,
            meta: true,
            alt: false,
        };
        assert_eq!(shortcut(&cmd_k, false, Some(Overlay::Drawer)), None);
        assert_eq!(
            shortcut(&plain("Escape"), false, Some(Overlay::Drawer)),
            Some(Shortcut::Close)
        );
    }

    #[test]
    fn a_and_r_with_dialog_open_is_none() {
        for k in ["a", "A", "r", "R"] {
            assert_eq!(shortcut(&plain(k), false, Some(Overlay::Dialog)), None);
        }
        assert_eq!(shortcut(&plain("a"), false, None), Some(Shortcut::Approve));
        assert_eq!(
            shortcut(&plain("r"), false, None),
            Some(Shortcut::FocusReason)
        );
    }

    #[test]
    fn editable_target_editor_host_is_editable() {
        assert!(editable_target("DIV", false, true));
        assert!(!editable_target("DIV", false, false));
        for tag in ["INPUT", "TEXTAREA", "SELECT"] {
            assert!(editable_target(tag, false, false), "{tag}");
        }
        assert!(editable_target("DIV", true, false));
    }

    /// AC8: keys typed in a Markdown editor (retargeted to its host) never trigger a shortcut.
    #[test]
    fn shortcuts_never_fire_from_editor() {
        let press = |key, ctrl, meta| KeyPress {
            key,
            ctrl,
            meta,
            alt: false,
        };
        for p in ["a", "A", "r", "R", "n", "N", "?"]
            .map(|k| press(k, false, false))
            .into_iter()
            .chain([press("k", false, true), press("k", true, false)])
        {
            assert_eq!(
                shortcut(&p, editable_target("DIV", false, true), None),
                None,
                "{}",
                p.key
            );
        }
    }

    #[test]
    fn shortcuts_list_a_and_r() {
        let keys: Vec<&str> = SHORTCUTS.iter().map(|(k, _)| *k).collect();
        assert!(keys.contains(&"A") && keys.contains(&"R"), "{keys:?}");
    }

    #[test]
    fn n_and_upper_n_new_task() {
        assert_eq!(key("n", false, false, false), Some(Shortcut::NewTask));
        assert_eq!(key("N", false, false, false), Some(Shortcut::NewTask));
    }

    #[test]
    fn n_in_editable_is_none() {
        assert_eq!(shortcut(&plain("n"), true, None), None);
        assert_eq!(shortcut(&plain("N"), true, None), None);
    }

    #[test]
    fn n_with_ctrl_meta_or_alt_is_none() {
        assert_eq!(key("n", true, false, false), None);
        assert_eq!(key("n", false, true, false), None);
        assert_eq!(key("n", false, false, true), None);
    }

    #[test]
    fn n_with_overlay_or_dialog_is_none() {
        for o in [Overlay::Palette, Overlay::Shortcuts, Overlay::Dialog] {
            assert_eq!(shortcut(&plain("n"), false, Some(o)), None);
            assert_eq!(shortcut(&plain("N"), false, Some(o)), None);
        }
    }

    #[test]
    fn shortcuts_list_n() {
        assert!(SHORTCUTS.contains(&("N", "New task (Board)")));
    }

    #[test]
    fn arrows_home_end_are_none() {
        for k in [
            "ArrowLeft",
            "ArrowRight",
            "Home",
            "End",
            "ArrowUp",
            "ArrowDown",
        ] {
            assert_eq!(key(k, false, false, false), None, "{k}");
        }
    }

    fn registry() -> Value {
        json!({"roots": [
            {"name": "api", "status": "ok"},
            {"name": "gone", "status": "missing"},
            {"name": "hub", "hub_name": "Acme Hub", "status": "ok"},
        ]})
    }

    fn tasks() -> Value {
        json!([{"id": "t-0001", "title": "Ship it", "intents": ["a"]}])
    }

    #[test]
    fn items_repo_mode_has_no_board_targets() {
        let all = items(Mode::Repo, Some(&tasks()), Some(&registry()));
        assert!(all
            .iter()
            .all(|i| !matches!(i.section, Section::Tasks | Section::Intents)));
        assert!(!all
            .iter()
            .any(|i| matches!(&i.target, Target::Go(p) if p.starts_with("/board"))));
    }

    #[test]
    fn items_repo_mode_settings_are_access_and_registry() {
        let tabs: Vec<Target> = items(Mode::Repo, None, None)
            .into_iter()
            .filter(|i| i.section == Section::Settings)
            .map(|i| i.target)
            .collect();
        assert_eq!(
            tabs,
            [
                Target::SettingsTab("access"),
                Target::SettingsTab("registry")
            ]
        );
    }

    #[test]
    fn items_hub_mode_has_task_and_intent_targets() {
        let all = items(Mode::Hub, Some(&tasks()), Some(&registry()));
        let task = all
            .iter()
            .find(|i| i.target == Target::Go("/board/task/t-0001".into()))
            .expect("task entry");
        assert_eq!(
            (task.section, task.label.as_str()),
            (Section::Tasks, "t-0001 Ship it")
        );
        let intent = all
            .iter()
            .find(|i| i.target == Target::Go("/board/intent/a".into()))
            .expect("intent entry");
        assert_eq!(
            (intent.section, intent.label.as_str()),
            (Section::Intents, "a · Ship it")
        );
        let sections: Vec<Section> = all.iter().map(|i| i.section).collect();
        let mut sorted = sections.clone();
        sorted.sort_by_key(|s| *s as u8);
        assert_eq!(sections, sorted, "section order");
    }

    #[test]
    fn items_skip_missing_repos() {
        let repos: Vec<(String, Target)> = items(Mode::Repo, None, Some(&registry()))
            .into_iter()
            .filter(|i| i.section == Section::Repos)
            .map(|i| (i.label, i.target))
            .collect();
        assert_eq!(
            repos,
            [
                ("api".to_owned(), Target::Repo("api".into())),
                ("Acme Hub".to_owned(), Target::Repo("hub".into())),
            ]
        );
    }

    #[test]
    fn filter_is_case_insensitive_and_keeps_order() {
        let all = items(Mode::Hub, None, None);
        let hits = filter(&all, "go TO");
        assert!(!hits.is_empty() && hits.windows(2).all(|w| w[0] < w[1]));
        assert!(hits.iter().all(|&i| all[i].label.starts_with("Go to ")));
        assert_eq!(filter(&all, "").len(), all.len());
        assert!(filter(&all, "no such entry").is_empty());
    }
}

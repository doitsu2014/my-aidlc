# Spec: v4 UI P1: tokens and shell

Source: [intent.md](intent.md) (plan [v4-ui-redesign P1](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), design [docs/design/](../../../docs/design/README.md), decisions D1 and D4, gaps G3 and G4). Scope is P1 only: no page body redesign, no G1 change, no Needs-you count, no Vim, no CSP change, no route change.

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| R1 | `crates/web/style/tailwind.css` carries every custom property in the two theme blocks of `docs/design/tokens.css` (`:root` Graphite and `:root[data-theme="light"]` Porcelain). Each uses the Tailwind name from the mapping table in Design, and each value equals the `tokens.css` value after that renaming. The `r-*` radii exist only in the default theme, and light inherits them, as in `tokens.css`. All theme variables ship in the built CSS, so the CSS keeps them even when no class in `src/app` uses them yet. | Problem "v3 look". Outcome "v4 Graphite and Porcelain token values". Signals "Tokens and classes present" and AC-P1-02 |
| R2 | `tailwind.css` defines the v4 component classes `.btn`, `.btn-primary`, `.btn-danger`, `.btn-ghost`, `.seg`, `.badge` (+ `.plain .ok .warn .err .info .accent .live`), `.chip`, `.callout` (+ `.warn .err .info .accent`), `.card`, `.card-hd`, `.card-ft` and `.kbd`. Every `var(--…)` that a class references is defined. The v3 `.pill` and `.tab` are removed, because only the top bar used them. Page bodies change only as far as needed to keep rendering as before: `.card` call sites get their padding as a utility, and the v3 always-warn `.callout` becomes `callout warn`. Buttons with `aria-pressed="true"` keep AA contrast on the new accent. | Outcome "component classes … page bodies keep their v3 layout". Signal "Tokens and classes present" |
| R3 | One left `Sidebar` replaces `TopBar` on every page route each mode serves (4 in Mode 1, 7 in Mode 2). It holds the brand, the nav with icons, the repo switcher (`<select id="repo">`) and the repo list, the mode and connection badges (both modes), the GitHub badge (Mode 2 only) and the theme switch. Mode 1 has no Board link. `id="topbar"` no longer exists. | Problem "Top tab bar". Outcome rows 1 and 2. AC-P1-01, signal "Sidebar content" |
| R4 | Every page view starts with a `PageBar`: a breadcrumb (`nav aria-label="Breadcrumb"`, leaf `h1 id="page-title"`), the palette trigger, and that page's actions. Board, Task and Intent move their `PageHead` content into it. Monitor's Refresh moves into it. | Outcome "page bar above its body". Signal "Page bar" |
| R5 | The theme switch in the sidebar sets `data-theme` on `<html>` and stores `localStorage["dtech-aidlc.theme"]` (`dark` or `light`). An inline script that carries the response's nonce applies the stored theme before first paint. The Monitor-only toggle is removed, and the Monitor charts redraw when the shared theme changes. | Problem "Theme toggle on one page, not saved". Open question 2. AC-P1-02 and AC-P1-03 |
| R6 | `token_stays_in_the_header` is narrowed so that it still proves the token is never stored. Browser storage may be mentioned only in `src/app/theme.rs`. That file may touch only the `dtech-aidlc.theme` key, never `sessionStorage`, and never the session or token. Every other check in the test stays. | Open question 1. AC-P1-03 ("a test still proves the token is never stored") |
| R7 | `⌘K` / `Ctrl+K` opens a keyboard-only command palette with the sections Tasks, Intents, Repos, Settings and Actions. Its entries are built on the client from `/api/tasks` (Mode 2 only) and `/api/settings/registry`, plus static lists, filtered by mode (D4: no Board, task or intent entries in Mode 1). Arrow keys select an entry. Enter runs it and moves focus to the new page's title. Esc closes the palette and puts focus back where it was. | Problem "No global keyboard navigation". Outcome "⌘K". AC-P1-04 |
| R8 | `?` opens a "Keyboard shortcuts" dialog unless the focus is in an editable element (input, textarea, select, contenteditable). Global shortcuts never fire inside editable elements, and the handler never handles or stops arrow keys, so the Settings tablist arrows still work. | Outcome "`?` opens a dialog". AC-P1-07 |
| R9 | The `CSP` constant, the `page_csp` format string, the routes each mode serves, the API and the CLI do not change. The existing CSP tests pass with their assertions unchanged. New UI code uses `ui!` (the plain `view! {` count stays 2) and contains no `style=`, `.style(` or `url(`. | Outcome "CSP, workflow rules, API and CLI behaviour are unchanged". AC-P1-05 |
| R10 | The tests tied to the top bar move to the sidebar with the same checks: `topbar()`, `TOPBAR_RS`, `pages_and_top_nav`, `hub_js_hub_mode_only`, `board_routes_hub_vs_mode1` and `topbar_pills_render`. None of them is dropped. | Intent "Note for Design" |
| R11 | `text`, `muted` and `accent` on `bg` and `surface` meet WCAG AA (4.5:1) in both themes. The PR includes the contrast table. | AC-P1-06 |
| R12 | The phase gate passes, the PR has the visual check, and the architecture, security and README text that describes the top bar, the Monitor theme toggle or the storage ban is updated. | Signals "Gate" and "Visual check". Plan "Cross-cutting rules" |

## Design

All changes are in the front end of `crates/web` (the UI adapter). `crates/core`, the CLI, `/api` and the parity table do not change. Pure decisions such as nav entries, the current page, key-to-shortcut mapping, palette entries, filtering and theme parsing are plain functions with unit tests. The DOM glue stays behind `#[cfg(feature = "hydrate")]`, as in today's `client.rs` and `monitor.rs`.

### Files

| File | Change |
|---|---|
| `crates/web/style/tailwind.css` | Change `@theme` to `@theme static` (see "Tokens"). Set every token to its Graphite value, and every light override in `:root[data-theme="light"]` to its Porcelain value. Add the non-utility tokens to `@layer base`. Port the R2 classes to `@layer components`, plus the shell classes `.side`, `.nav`, `.side-sec`, `.side-foot`, `.crumbs`, `.pagebar` (the design's `.topbar`, renamed) and `.logo`. Delete `.pill` and `.tab`. `.dot*`, `.badge-ok`, `.badge-err`, `.card-title`, `.field`, `.side-item` and the other v3 classes stay until P2-P6. |
| `crates/web/src/app/topbar.rs` | **Deleted.** |
| `crates/web/src/app/sidebar.rs` | **New.** Moved from `topbar.rs`: `RepoFilter`, `HubInfo`, `set_document_title` and the `/api/app` hub-name effect. Adds `Sidebar`, `RepoSwitcher` (the `<select id="repo">` and a `nav aria-label="Repos" id="repo-list"` of `.chip` buttons, both from one registry `LocalResource` and setting the same `RepoFilter`), `ModeBadge`, `GitHubBadge`, `ConnectionBadge`, `pub fn pages(mode) -> &'static [NavPage]` and `pub fn current_page(path, mode) -> &'static str` (the existing `current` closure, made pure). |
| `crates/web/src/app/theme.rs` | **New.** The only file allowed to touch browser storage. Holds `THEME_KEY`, `PRE_HYDRATE_JS`, `Theme`, `ThemeSignal`, `provide_theme()`, `apply()` and `ThemeSwitch` (see "Theme"). |
| `crates/web/src/app/palette.rs` | **New.** `Overlay`, `OverlaySignal`, `provide_overlays()`, `GlobalKeys`, `Palette`, `ShortcutsHelp`, `SHORTCUTS`, and the pure functions `shortcut(…)`, `items(…)` and `filter(…)` with their unit tests (see "Keyboard"). |
| `crates/web/src/app/mod.rs` | Module list: `topbar` out; `sidebar`, `theme` and `palette` in. `shell`: inline theme script (see "Theme"). `App`: provides `RepoFilter`, `HubInfo`, `ThemeSignal` and `OverlaySignal`, and lays out the grid `Sidebar` + main column (`SignInNotice`, `Routes`) + `palette::Overlays`. New shared `PageBar` component. `Card` and `Modal` add `p-4` to `.card`. |
| `crates/web/src/app/client.rs` | Adds `pub fn click(id: &str)`, a twin of `focus`, used by the palette to select a Settings tab. No token change. |
| `crates/web/src/app/board.rs` | `PageHead` is removed. `BoardView`, `TaskView` and `IntentView` use `PageBar` (same title signals, same `msg` status line, same actions; the "← Board" link becomes the breadcrumb parent). Imports `sidebar::HubInfo`. `card callout` becomes `card callout warn` (line 52). `.card` call sites get `p-4`. |
| `crates/web/src/app/monitor.rs` | Removes the `dark` signal, the `#theme` button and `set_theme`. `draw_charts` tracks `ThemeSignal` instead. `#refresh` moves into `PageBar`. Imports from `sidebar`. `.card` call sites get `p-4`. |
| `crates/web/src/app/settings.rs`, `extensions.rs` | `PageBar` at the top of the view. Import `HubInfo` from `sidebar`. `.card` call sites get `p-4`. |
| `crates/web/Cargo.toml` | Adds the `web-sys` feature `Storage`, plus any element or event feature the hydrate build reports missing. |
| `crates/web/src/monitor/server.rs` (tests only) | `topbar_pills_render` becomes `sidebar_badges_render`. New tests: `every_page_renders_in_the_shell`, `pre_hydrate_theme_script_carries_the_nonce`, `tailwind_tokens_match_design`, `tailwind_classes_match_design`, `cards_keep_their_padding` and (`#[cfg(site_embedded)]`) `site_css_has_both_themes`. `page_csp`, `pages_are_csp_safe`, `app_sources_are_csp_safe` and `site_css_is_csp_safe` are not edited. |
| `crates/web/src/monitor/http.rs` (tests only) | `topbar()` becomes `sidebar()`, and `TOPBAR_RS` becomes `SIDEBAR_RS` with the same three markers. `pages_and_top_nav` becomes `pages_and_sidebar_nav`. `hub_js_hub_mode_only` and `board_routes_hub_vs_mode1` call `sidebar()`. `hub_js_strings` adds the `BOARD_RS` marker `card callout warn`. `token_stays_in_the_header` is narrowed (see "Storage guard"). The `CSP` constant, `assets_are_csp_safe` and `ext_js_served_and_csp_safe` are not edited. |
| `docs/architecture/05-apps.md`, `docs/architecture/06-security.md`, `README.md` | The file table gets rows for `sidebar.rs`, `theme.rs` and `palette.rs` and loses the `topbar.rs` row. The `monitor.rs` row loses "theme toggle". In "v4 UI impact" point 2, the sentence "no inline script to apply the saved theme" becomes the nonce decision. The threat row "Token theft" says the guard allows only `theme.rs` and only the theme key. README line 87: "Repo filter in the sidebar". |

### Tokens (R1)

Mapping from `tokens.css` to `tailwind.css`. The test `tailwind_tokens_match_design` applies this same mapping, so there is one rule, not a hand-kept list:

| `tokens.css` name | `tailwind.css` name | Where | Tailwind utility |
|---|---|---|---|
| `bg surface surface-2 surface-3 border border-strong text muted subtle accent accent-2 accent-hover on-accent accent-dim accent-ring ok ok-dim warn warn-dim err err-dim info info-dim st-plan st-design st-build st-test st-deploy st-maintain` | `--color-<name>` | `@theme static`; light values in `:root[data-theme="light"]` | `bg-*`, `text-*`, `border-*` |
| `r-sm r-md r-lg r-xl` (6, 8, 12, 16 px) | `--radius-sm/md/lg/xl` | `@theme static` only. Light inherits them; the light block must not define them | `rounded-sm/md/lg/xl` |
| `shadow-1 shadow-2` | `--shadow-1`, `--shadow-2` | `@theme static`; light overrides in the light block | `shadow-1`, `shadow-2` |
| `hi card-fill accent-fill glow` | same name (`--hi`, …) | `@layer base` `:root`; light overrides in the light block | none (used by the component classes) |
| `font-sans font-mono` | same name | `@theme static` | `font-sans`, `font-mono` |

- Values are copied verbatim. Inside a value, `var(--x)` is renamed with the same mapping: for example, `--shadow-1: 0 0 0 1px var(--color-border), 0 1px 2px rgba(0,0,0,.5)`.
- `@theme static` is required. The site built today (Tailwind 4.2.1) drops unused theme variables: `target/site/pkg/dtech-aidlc-web.css` has no `--color-series-4` to `-8`, although `monitor.rs:1039` reads them at run time. Without `static`, `--color-st-*` would be dropped until P2 uses them. As a side effect, this also fixes the missing series colours.
- The existing `@layer base` light block keeps its selector. The `@layer base` cascade layer comes after Tailwind's `theme` layer, so the light values win. That is the mechanism the v3 file already uses.
- `body` gets `background: var(--glow), var(--color-bg); background-attachment: fixed`. Other base rules stay.
- The base rule `button[aria-pressed="true"]` changes from `bg-accent text-on-accent` to `bg-accent-dim border-accent text-text`. White on the Graphite accent `#818cf8` is 2.98:1 and fails AA. The rule is still used by the Monitor and Intent toggle rows until P5 replaces them with `.seg`.

### Component classes (R2)

- The classes are ported from `tokens.css` lines 101-162 as plain CSS in `@layer components`. Tokens are renamed by the mapping above (`var(--surface-2)` becomes `var(--color-surface-2)`, and `var(--r-md)` becomes `var(--radius-md)`). `@keyframes pulse` is renamed `badge-pulse`, so it cannot clash with Tailwind's own `pulse`.
- Comments from the mockups are not copied. `tokens.css:165` has a `style=` example.
- The v3 `.card` added a border and `p-4`; the v4 `.card` has neither (its body padding comes from `card-hd`/`card-ft`, or from a utility). Every `class="card …"` in `src/app` (43 sites, plus `Card` and `Modal` in `mod.rs`) gets `p-4`, so the bodies keep their spacing.
- The standalone `.err` text utility stays. On `.badge.err` and `.callout.err` it only repeats the red text, as v3's `card callout err` did.
- Bare `<button class="btn-primary">` sites keep working, because the base `button` rule still supplies the padding and border. Adding `.btn` to them belongs to the page phases.

### Shell layout (R3, R4)

- `App` renders `<div class="grid grid-cols-[232px_1fr] min-h-screen">`. Inside it go `<sidebar::Sidebar/>`, then `<div class="flex flex-col min-w-0">` with `<client::SignInNotice/>` and the unchanged `<Routes>`, and then `<palette::Overlays/>`.
- Each view's `<main id="view-*">` (the ids stay) starts with `<PageBar …/>` and wraps its existing body in `<div class="… existing padding and gap …">`.
- `Sidebar`: `<aside id="sidebar" class="side" aria-label="Sidebar">`. It contains:
  - The brand: a `.logo` and the hub name, or "dtech-aidlc", with `title` set to the description.
  - `RepoSwitcher`.
  - `<nav aria-label="Screens" class="nav">`: one `NavLink` per `pages(mode)` entry, with an `aria-hidden` glyph icon and `aria-current` from `current_page`.
  - A `.side-foot` with `ModeBadge` (`id="pill-mode"`, `.badge plain`, "Mode: hub/repo"), `GitHubBadge` (Mode 2 only, `id="pill-github"`, same texts as today), `ConnectionBadge` (`id="pill-conn"`, `role="status"`, `.badge` with `ok`/`err`/`warn` from `Conn`) and `theme::ThemeSwitch`.
  - The badge ids stay, so the DOM contract and the moved tests stay stable; only their classes change.
- `pages(mode)`:
  - Mode 1: Monitor `/monitor`, Extensions `/extensions`, Settings `/settings`.
  - Mode 2: Board `/board`, Monitor, Extensions `/board/extensions`, Settings.
  - The palette's Actions use the same list, so nav and palette cannot disagree.
- `PageBar` in `mod.rs`:

  ```rust
  #[component]
  pub fn PageBar(
      #[prop(into)] title: Signal<String>,
      #[prop(optional)] parent: Option<Crumb>,
      #[prop(optional)] msg: Option<RwSignal<String>>,
      #[prop(optional)] children: Option<Children>,
  ) -> impl IntoView

  pub struct Crumb { pub label: &'static str, pub href: &'static str }
  ```

  It renders `<header id="pagebar" class="pagebar">` with `<nav aria-label="Breadcrumb" class="crumbs">` (an optional parent `NavLink`, a `/` separator and `<h1 id="page-title" tabindex="-1">`). After the breadcrumb come a spacer, `<button id="palette-open" class="btn btn-ghost" aria-keyshortcuts="Meta+K Control+K">` ("Jump to…" plus a `.kbd`, which opens the palette) and `children`. When `msg` is given, the existing status line follows.
- Page titles:

  | View | Title | Parent | Actions |
  |---|---|---|---|
  | Monitor | "Monitor" | none | `#refresh` |
  | Settings | "Settings" | none | none |
  | Extensions | "Extensions" | none | none |
  | Board | "Board · name" | none | "+ New task" (as today) |
  | Task | today's task title | Board | today's actions |
  | Intent | today's intent title | Board | today's actions (Stages/Telemetry toggle, …) |

### Theme (R5) and the answer to open question 2

**Decision: apply the stored theme before first paint with an inline script that carries the page nonce. The CSP does not change.** The ground for this decision:

- `page_csp(nonce)` already allows `'nonce-<n>'` scripts. Leptos's own hydration script is such an inline script today.
- `use_nonce()` is already in context while `shell` renders. The `leptos/nonce` feature is on, and the router's context closure reads it (`server.rs:73`).
- `pages_are_csp_safe` already accepts an inline `<script>` that carries that response's nonce.
- Leptos does not escape the children of `<script>`. The script text contains no `&`, `<`, `>`, `"`, `style=`, ` on…=`, `url(`, `eval(`, `console` or `http`, so it passes both page and source guards whether or not it is escaped.

```rust
// theme.rs
pub const THEME_KEY: &str = "dtech-aidlc.theme";
/// Runs before first paint (inline, with this response's nonce): only the exact value
/// `light` changes anything; a missing, blocked or odd value keeps dark.
pub const PRE_HYDRATE_JS: &str = "try{if(localStorage.getItem('dtech-aidlc.theme')==='light')document.documentElement.setAttribute('data-theme','light')}catch(e){}";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme { Dark, Light }
impl Theme {
    pub fn as_str(self) -> &'static str;          // "dark" | "light"
    pub fn parse(stored: Option<&str>) -> Theme;  // Some("light") -> Light, else Dark
}
#[derive(Clone, Copy)]
pub struct ThemeSignal(pub RwSignal<Theme>);
```

- `shell` adds `<script nonce=use_nonce()>{theme::PRE_HYDRATE_JS}</script>` as the first child of `<head>` after the metas, before the stylesheet. It is a parser-blocking inline script, so `data-theme` is set before the first paint: no flash of the wrong theme.
  - `shell` stays the one plain `view!`. It is not hydrated, so the extra head node cannot cause a hydration mismatch.
  - Trusted Types do not cover parser-inserted inline scripts, `setAttribute('data-theme', …)` or `localStorage`.
- `provide_theme()` (called in `App`) creates `ThemeSignal(Dark)`, which matches the server render. After hydration, an `Effect` reads `data-theme` from `document.documentElement` (already set by the script) and sets the signal. This is the same "read after hydration" pattern as the `SettingsView` deep link, so the SSR markup and the first client render agree.
- `apply(theme)` (hydrate only) sets `data-theme` to `theme.as_str()`, then calls `local_storage().set_item(THEME_KEY, theme.as_str())`. Storage errors are ignored: in private mode the choice holds until a reload. Then it sets the signal.
- `ThemeSwitch` renders `<div class="seg" role="group" aria-label="Theme">` with `<button id="theme-dark">Dark</button><button id="theme-light">Light</button>`, using `aria-pressed` from the signal. A click calls `apply`.
- Monitor: `draw_charts(model, theme, metric)` calls `theme.track()`, where `dark.track()` was before. `apply` writes the attribute before it sets the signal, so the charts read the new CSS variables.

### Storage guard (R6) and the answer to open question 1

**Decision:** keep `token_stays_in_the_header` as it is and narrow only its storage strings. They become an allowlist of one file and one key:

1. For every file in `src/app` other than `theme.rs`: none of `local_storage`, `session_storage`, `localStorage`, `sessionStorage` (unchanged ban).
2. For `theme.rs`:
   - It contains neither `session_storage` nor `sessionStorage`.
   - It contains none of `use_session`, `Session`, `.token`, `token`, `bearer`, `Bearer` or `client::`.
   - Every line that mentions `local_storage`, `localStorage`, `set_item`, `get_item` or `getItem` also mentions `THEME_KEY` or `'dtech-aidlc.theme'`.
   - `set_item(` occurs exactly once, and the literal `"dtech-aidlc.theme"` occurs exactly once (the `THEME_KEY` definition).
   - `PRE_HYDRATE_JS` contains `'` + `THEME_KEY` + `'`, so the script and the Rust side use the same key.
3. Everything else stays as it is: the `console`/`logging`/`log!` bans in every file, the `.token.` ban outside `client.rs`, the exact list of two token-signal reads in `client.rs`, and the check that no served page echoes the token.

Together these prove the token is never stored. Only `client.rs` reads the token signal, `client.rs` cannot touch storage, and the one file that can touch storage cannot reach the session and writes one fixed key.

### Keyboard, palette and help (R7, R8)

```rust
// palette.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay { Palette, Shortcuts }
#[derive(Clone, Copy)]
pub struct OverlaySignal(pub RwSignal<Option<Overlay>>);  // one overlay at most
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut { OpenPalette, OpenShortcuts, Close }
pub struct KeyPress<'a> { pub key: &'a str, pub ctrl: bool, pub meta: bool, pub alt: bool }
/// None for every other key (arrows included) and for any key typed in an editable element.
pub fn shortcut(k: &KeyPress, in_editable: bool, open: Option<Overlay>) -> Option<Shortcut>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section { Tasks, Intents, Repos, Settings, Actions }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target { Go(String), SettingsTab(&'static str), Repo(String), ToggleTheme, ShowShortcuts }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem { pub section: Section, pub label: String, pub target: Target }
pub fn items(mode: Mode, tasks: Option<&Value>, registry: Option<&Value>) -> Vec<PaletteItem>;
pub fn filter(items: &[PaletteItem], query: &str) -> Vec<usize>; // case-insensitive substring, order kept
```

- `shortcut` rules:
  - `Close`: `Escape` while an overlay is open, even inside the palette input.
  - Otherwise: `None` when an overlay is open or `in_editable` is true.
  - `OpenPalette`: `k`/`K` with `meta || ctrl` and not `alt`.
  - `OpenShortcuts`: `?` with no `ctrl`, `meta` or `alt` (Shift is ignored: on most layouts `?` needs it).
  - Everything else gives `None`.
- `GlobalKeys` (hydrate only) registers one `window_event_listener(ev::keydown, …)`. `in_editable` is true when the event target is an `INPUT`, `TEXTAREA` or `SELECT`, or is contenteditable.
  - On `Some(_)`, it calls `prevent_default()` and acts.
  - On `None`, it does nothing (no `prevent_default`, no `stop_propagation`). This keeps the Settings tablist `on:keydown` and every input untouched.
- On open, the handler stores `document.activeElement` in a local `StoredValue`. `Close` sets the overlay to `None` and focuses the stored element again.
- `items(mode, …)`, in this order:
  - **Tasks** (Mode 2 only): `"{id} {title}"` to `Go("/board/task/{id}")`.
  - **Intents** (Mode 2 only, ids from each task's `intents`): `"{intent} · {task title}"` to `Go("/board/intent/{intent}")`.
  - **Repos** (registry `roots`, minus `status == "missing"`): `hub_name` or `name` to `Repo(name)`.
  - **Settings**: `settings::tabs(mode)` to `SettingsTab(key)`, so Mode 1 gets only Access and Registry.
  - **Actions**: "Go to {label}" for each `sidebar::pages(mode)`, "Switch to light/dark theme" (`ToggleTheme`) and "Keyboard shortcuts" (`ShowShortcuts`).
  - The function never makes a `/board` target in Mode 1.
- `Palette` (rendered only while `Overlay::Palette` is open): `<div role="dialog" aria-modal="true" aria-label="Command palette">` with `<input id="palette-input" role="combobox" aria-expanded="true" aria-controls="palette-list" aria-activedescendant=…>`, focused on open, and `<ul id="palette-list" role="listbox">`. Each section has a heading row (`role="presentation"`), and each entry is an `<li role="option" id="palette-opt-{i}" aria-selected=…>`, styled with `aria-selected:` utilities (no inline style).
  - Data: on open, a `LocalResource` fetches `/api/settings/registry`, plus `/api/tasks` in Mode 2. A failed fetch leaves that section empty, and the static sections still work.
  - Keys on the input: `ArrowDown`/`ArrowUp` move the selection (with wrap). `Enter` runs the selected entry and closes the palette.
  - `Go(path)`: `use_navigate_keep_hash()(path)` (the token fragment is kept), then `client::focus("page-title")` on the next tick.
  - `SettingsTab(key)`: go to `/settings`, then `client::click("tab-{key}")` on the next tick (the tab gets focus).
  - `Repo(name)`: set `RepoFilter` and go to `/monitor`.
  - `ToggleTheme`: `theme::apply`, then focus back to the stored element.
  - `ShowShortcuts`: switch to `Overlay::Shortcuts`.
- `ShortcutsHelp`: the existing `Modal` titled "Keyboard shortcuts", showing a table from `SHORTCUTS: &[(&str, &str)]`:
  - "⌘K / Ctrl+K": open the palette
  - "?": this list
  - "Esc": close
  - "↑ ↓ Enter": choose in the palette
  - "← → Home End": move between Settings tabs

  It has a Close button that gets focus on open. Later phases append their keys to `SHORTCUTS`.
- The palette and the dialog are closed in the server render, so they add nothing to SSR pages.

### Data changes

None. No schema, API, route, CLI or `core` change. The only new browser state is the `localStorage` key `dtech-aidlc.theme` with the value `dark` or `light`.

## Diagrams

Actors and goals:

```mermaid
flowchart LR
  Owner["Hub owner (Mode 2)"]
  Reviewer["Reviewer (Mode 2)"]
  Dev["Developer (Mode 1)"]
  G1["Navigate from the sidebar"]
  G2["Switch theme, kept after reload"]
  G3["Jump with the Cmd-K palette"]
  G4["See shortcuts with ?"]
  G5["Reach Board, tasks and intents"]
  Owner --> G1
  Owner --> G2
  Owner --> G3
  Owner --> G4
  Owner --> G5
  Reviewer --> G3
  Reviewer --> G5
  Dev --> G1
  Dev --> G2
  Dev --> G3
  Dev --> G4
```

Components and modules after P1 (same names as the Design section):

```mermaid
flowchart TD
  Shell["mod.rs shell: head with nonce theme script"]
  App["mod.rs App: provides RepoFilter, HubInfo, ThemeSignal, OverlaySignal"]
  Sidebar["sidebar.rs Sidebar"]
  RepoSwitcher["sidebar.rs RepoSwitcher: select and repo list"]
  Badges["sidebar.rs ModeBadge, GitHubBadge, ConnectionBadge"]
  ThemeSwitch["theme.rs ThemeSwitch"]
  Routes["Routes: Monitor, Settings, Extensions, Board, Task, Intent views"]
  PageBar["mod.rs PageBar: breadcrumb, palette trigger, actions"]
  Overlays["palette.rs Overlays: GlobalKeys, Palette, ShortcutsHelp"]
  Storage["localStorage key dtech-aidlc.theme"]
  Api["/api/tasks and /api/settings/registry"]
  Shell --> App
  App --> Sidebar
  App --> Routes
  App --> Overlays
  Sidebar --> RepoSwitcher
  Sidebar --> Badges
  Sidebar --> ThemeSwitch
  Routes --> PageBar
  PageBar -->|"palette-open click"| Overlays
  ThemeSwitch -->|"apply"| Storage
  Overlays -->|"fetch on open"| Api
  Overlays -->|"ToggleTheme"| ThemeSwitch
```

Page load with the stored theme (open question 2):

```mermaid
sequenceDiagram
  participant Browser
  participant Server as server.rs router
  participant Shell as mod.rs shell
  participant Script as inline theme script
  participant Wasm as hydrated App
  Browser->>Server: GET /monitor
  Server->>Shell: render with use_nonce
  Shell-->>Server: head with script nonce n, then link to css
  Server-->>Browser: 200 with page_csp n, unchanged format
  Browser->>Script: run before first paint, nonce n allowed
  Script->>Browser: read localStorage dtech-aidlc.theme
  Script->>Browser: set data-theme light only when value is light
  Browser->>Browser: first paint in the stored theme
  Browser->>Wasm: hydrate, ThemeSignal starts Dark like SSR
  Wasm->>Browser: Effect reads data-theme and sets ThemeSignal
```

Theme toggle:

```mermaid
sequenceDiagram
  actor User
  participant Switch as theme.rs ThemeSwitch
  participant Html as html element
  participant Store as localStorage
  participant Signal as ThemeSignal
  participant Charts as monitor.rs draw_charts
  User->>Switch: click Light
  Switch->>Html: setAttribute data-theme light
  Switch->>Store: set_item THEME_KEY light
  Switch->>Signal: set Light
  Signal->>Charts: tracked change, redraw with new CSS variables
```

Command palette:

```mermaid
sequenceDiagram
  actor User
  participant Keys as palette.rs GlobalKeys
  participant Overlay as OverlaySignal
  participant Palette as palette.rs Palette
  participant Api as /api via Session
  participant Router as use_navigate_keep_hash
  User->>Keys: keydown Cmd-K or Ctrl-K outside an input
  Keys->>Keys: shortcut returns OpenPalette, remember active element
  Keys->>Overlay: set Palette
  Overlay->>Palette: render and focus palette-input
  Palette->>Api: GET /api/settings/registry and in Mode 2 GET /api/tasks
  Api-->>Palette: rows
  Palette->>Palette: items by mode, filter by query
  User->>Palette: ArrowDown then Enter
  Palette->>Overlay: set None
  Palette->>Router: go to the target path, token hash kept
  Palette->>User: focus page-title of the new page
  Note over User,Keys: Esc instead of Enter closes and focuses the remembered element
```

Overlay state (new UI state):

```mermaid
stateDiagram-v2
  [*] --> Closed
  Closed --> PaletteOpen: "Cmd-K or Ctrl-K, not in an editable element"
  Closed --> ShortcutsOpen: "? key, not in an editable element"
  PaletteOpen --> Closed: "Esc, restore focus"
  PaletteOpen --> Closed: "Enter on a Go entry, focus page-title"
  PaletteOpen --> ShortcutsOpen: "Enter on Keyboard shortcuts"
  ShortcutsOpen --> Closed: "Esc or Close, restore focus"
```

## Acceptance criteria

All `cargo test` commands run from the repo root. "The 11 pairs" means the 4 Mode 1 routes and the 7 Mode 2 routes in the intent's Outcome table.

- **AC1 (R1; signals "Tokens and classes present" and AC-P1-02)**
  - Command: `cargo test --locked -p dtech-aidlc-web tailwind_tokens_match_design`.
  - Expected: passes. The test parses the two theme blocks of `docs/design/tokens.css` and of `crates/web/style/tailwind.css` (`@theme static` + base `:root`, and `:root[data-theme="light"]`). For every token it asserts that the mapped name is defined with the mapped value in the default theme, and in the light block when `tokens.css` overrides it there.
  - It asserts that `--radius-*` is not defined in the light block.
  - It names `border-strong`, `subtle`, `accent-2`, `accent-hover`, `accent-ring`, `info`, `info-dim`, `st-*`, `accent-fill`, `shadow-1`, `hi`, `card-fill` and `r-sm/md/lg` explicitly.
  - It asserts the four AC-P1-02 values: default `--color-bg: #09090b` and `--color-accent: #818cf8`; light `#f7f7f8` and `#4f46e5`.
- **AC2 (R1; AC-P1-02)**
  - Given the site built by `cargo leptos build --release`, when `cargo test --locked -p dtech-aidlc-web site_css_has_both_themes` runs (`cfg(site_embedded)`), then the embedded CSS contains `--color-bg:#09090b`, `--color-accent:#818cf8` and `--color-st-maintain:` in the theme layer. The `[data-theme=light]` rule contains `--color-bg:#f7f7f8` and `--color-accent:#4f46e5` (whitespace removed before matching).
  - The PR also shows `getComputedStyle(document.documentElement).getPropertyValue('--color-bg')` in DevTools for both themes.
- **AC3 (R2; signal "Tokens and classes present")**
  - Command: `cargo test --locked -p dtech-aidlc-web tailwind_classes_match_design`.
  - Expected: passes. `tailwind.css` has a rule for each of `.btn`, `.btn-primary`, `.btn-danger`, `.btn-ghost`, `.seg`, `.badge`, `.badge.plain`, `.badge.ok`, `.badge.warn`, `.badge.err`, `.badge.info`, `.badge.accent`, `.badge.live`, `.chip`, `.callout`, `.callout.warn`, `.callout.err`, `.callout.info`, `.callout.accent`, `.card`, `.card-hd`, `.card-ft` and `.kbd`.
  - Every `var(--name)` in the file is defined in the default theme of the file.
  - There is no `.pill {` and no `.tab {`.
- **AC4 (R2)**
  - Command: `cargo test --locked -p dtech-aidlc-web cards_keep_their_padding`.
  - Expected: passes. Every `class="card` attribute in `src/app/*.rs` also has a `p-` padding utility.
  - Given a hub with no repos, when `/board` renders on the client, then the empty-hub notice has the classes `card callout warn` (the source line `board.rs` "card callout warn" is asserted in `hub_js_strings`).
- **AC5 (R3; AC-P1-01)**
  - Command: `cargo test --locked -p dtech-aidlc-web every_page_renders_in_the_shell`.
  - Expected: passes. For each of the 11 pairs, the 200 body has exactly one `id="sidebar"` and no `id="topbar"`.
  - The sidebar of each Mode 1 page has no `href="/board`. The sidebar of each Mode 2 page has exactly one `href="/board"`.
  - `pages_show_only_their_view` passes unchanged, including the 404 rows `/board`, `/board/task/a` and `/board/intent/a` in Mode 1, and `/extensions` in Mode 2.
- **AC6 (R3; signal "Sidebar content")**
  - Command: `cargo test --locked -p dtech-aidlc-web sidebar_badges_render`.
  - Expected: passes. For each of the 11 pairs, the sidebar contains `<select id="repo"` (first option `value=""`, "All repos"), `id="repo-list"`, `id="pill-mode"`, `id="pill-conn"` and `aria-label="Theme"`.
  - It shows "Mode: hub" in Mode 2 and "Mode: repo" in Mode 1. `id="pill-github"` is present on every Mode 2 page and absent on every Mode 1 page.
- **AC7 (R4; signal "Page bar")**
  - Given each of the 11 pairs, when it is rendered on the server, then the body has `id="pagebar"`, `aria-label="Breadcrumb"`, `id="page-title"` and `id="palette-open"` (asserted in `every_page_renders_in_the_shell`).
  - The task and intent pages' breadcrumbs contain `href="/board"`. The Monitor page bar contains `id="refresh"`.
  - The PR has a screenshot of a page action in the page bar.
- **AC8 (R5; AC-P1-03, theme half)**
  - Command: `cargo test --locked -p dtech-aidlc-web pre_hydrate_theme_script_carries_the_nonce`.
  - Expected: passes. On each of the 11 pairs, the body contains `<script nonce="{n}">` + `theme::PRE_HYDRATE_JS` + `</script>` before `<link rel="stylesheet"`, where `n` is the nonce of that response's CSP.
  - Command: `cargo test --locked -p dtech-aidlc-web theme::`.
  - Expected: passes. `Theme::parse(Some("light")) == Light`. `Theme::parse` of `Some("dark")`, `None` or `Some("x")` is `Dark`. `as_str` round-trips.
  - `grep -n 'id="theme"\|set_theme\|Dark: on' crates/web/src/app/monitor.rs` prints nothing.
  - Recorded manual check in the PR:
    1. Click Light; DevTools → Application → Local Storage shows exactly one key, `dtech-aidlc.theme`, with the value `light`.
    2. Reload: the page paints light with no dark flash, and the Light button is pressed.
    3. The same check for Dark.
- **AC9 (R6; AC-P1-03, token half)**
  - Command: `cargo test --locked -p dtech-aidlc-web token_stays_in_the_header`.
  - Expected: passes, and its source asserts every rule under "Storage guard":
    - no storage API outside `theme.rs`;
    - no session storage and no session or token reference in `theme.rs`;
    - every storage line in `theme.rs` names `THEME_KEY` or `'dtech-aidlc.theme'`;
    - one `set_item(`;
    - the unchanged two-line token-read list in `client.rs`;
    - no page echoes the token.
- **AC10 (R7; AC-P1-04)**
  - Command: `cargo test --locked -p dtech-aidlc-web palette::`.
  - Expected: passes. The tests cover `shortcut`:
    - `k` with `meta` gives `OpenPalette`; `K` with `ctrl` gives `OpenPalette`;
    - `k` with `ctrl` and `alt` gives `None`;
    - `k` with `meta` and `in_editable` gives `None`;
    - `Escape` with the palette open gives `Close`, even when `in_editable`.
  - The tests cover `items`:
    - `items(Mode::Repo, …)` has no Tasks or Intents entry and no `Go` target that starts with `/board`;
    - its Settings entries are only `access` and `registry`;
    - `items(Mode::Hub, tasks, registry)` has `Go("/board/task/t-0001")` and `Go("/board/intent/a")`;
    - missing repos are left out.
  - `filter` is case-insensitive and keeps the order.
  - Recorded keyboard-only walkthrough in the PR (macOS ⌘K and Linux or Windows Ctrl+K):
    1. The shortcut opens the palette, with focus in the palette input.
    2. ↓ moves the selection.
    3. Enter navigates, and focus lands on `#page-title`.
    4. Reopen, then Esc: the palette closes and focus is back on the element that had it.
- **AC11 (R8; AC-P1-07)**
  - Command: `cargo test --locked -p dtech-aidlc-web palette::` (the `shortcut` cases).
  - Expected:
    - `?` with no modifiers and not editable gives `OpenShortcuts`;
    - `?` with `in_editable` gives `None`;
    - `ArrowLeft`, `ArrowRight`, `Home` and `End` give `None`.
  - `format::tests::next_tab_keys` passes unchanged.
  - Recorded check in the PR:
    1. `?` with the focus on the page body opens "Keyboard shortcuts".
    2. Typing `?` in a text input inserts `?` and opens nothing.
    3. ←/→ in the Settings tablist still move between tabs.
- **AC12 (R9; AC-P1-05)**
  - Command: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E "^[-+].*(const CSP|default-src 'none'; script-src 'self')"`.
  - Expected: no output (the `CSP` constant and the `page_csp` format string are unchanged).
  - Command: `cargo test --locked -p dtech-aidlc-web -- pages_are_csp_safe app_sources_are_csp_safe site_css_is_csp_safe assets_are_csp_safe ext_js_served_and_csp_safe`.
  - Expected: all pass. `git diff main` shows no change inside those five test functions. `app_sources_are_csp_safe` still asserts `plain_views == 2`.
- **AC13 (R10)**
  - Command: `grep -rn 'topbar\|TOPBAR_RS\|TopBar' crates/web/src`.
  - Expected: no output.
  - Command: `cargo test --locked -p dtech-aidlc-web -- pages_and_sidebar_nav hub_js_hub_mode_only hub_js_strings board_routes_hub_vs_mode1 sidebar_badges_render`.
  - Expected: all pass. They check the same things as before, now within `<aside id="sidebar">…</aside>`:
    - nav links;
    - `#repo` inside the bar, with "All repos" first;
    - Board link counts 0 and 1;
    - no `/board` in the Mode 1 sidebar;
    - `SIDEBAR_RS` markers `set_document_title(&format!("{name} · dtech-aidlc"))`, `h["name"].as_str()` and `r["hub_name"]`;
    - the badge ids.
- **AC14 (R11; AC-P1-06)**
  - Given the PR, then it has a contrast table with these ratios, all at least 4.5:1:
    - Graphite: text 18.10 / 17.16, muted 7.76 / 7.36, accent 6.67 / 6.32 (on bg / surface).
    - Porcelain: text 18.45 / 19.75, muted 6.88 / 7.37, accent 5.87 / 6.29.
  - `grep -n 'aria-pressed="true"' crates/web/style/tailwind.css` shows the base rule using `bg-accent-dim` and `text-text`, not `text-on-accent`.
- **AC15 (R12; signal "Gate")**
  - Commands: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release`.
  - Expected: each exits 0.
- **AC16 (R12; signal "Visual check")**
  - Given the PR, then it has dark and light screenshots of the shell (Board, Monitor and Settings in Mode 2, and Monitor in Mode 1), each next to the matching `docs/design/pages/*.html` state.
- **AC17 (R12)**
  - Command: `grep -n 'topbar.rs\|theme toggle (not saved)\|no inline script' docs/architecture/05-apps.md`.
  - Expected: no output.
  - `grep -n 'theme.rs' docs/architecture/05-apps.md docs/architecture/06-security.md` shows the new rows.
  - `grep -n 'top bar' README.md` prints nothing.

## Risks

- **critical (security), needs human sign-off: an inline script under the page nonce.**
  - P1 adds the first hand-written inline script. `docs/architecture/05-apps.md` ("no inline script to apply the saved theme before hydrate") currently says this would not happen.
  - The CSP text is unchanged, and Leptos already relies on the same nonce.
  - Mitigations:
    - the script is a compile-time constant with no interpolation;
    - only the exact value `light` changes anything;
    - it writes only one attribute;
    - `pages_are_csp_safe` keeps proving that every inline script carries the response's nonce.
  - The fallback, if the owner refuses: drop the inline script and apply the theme in the post-hydrate `Effect`. This flashes dark for one paint on light reloads. It is the flash the intent's open question asked about, and it is acceptable only if the owner says so.
- **critical (security), needs human sign-off: the token storage guard is narrowed.** One file now may use `localStorage`. The guard's strength now rests on the source rules listed under "Storage guard": a file allowlist plus a key allowlist, and the separation between `theme.rs` and `client.rs`. A later phase (P6, `dtech-aidlc.vim`) has to extend the key allowlist on purpose, never the file allowlist.
- **Accessibility, regulated by the plan's cross-cutting rules, for owner review:**
  - `.btn-primary` is white on `--accent-fill` (`#7c83f7` → `#6366f1`), about 3.3-4.5:1 in Graphite. That is under 4.5:1 for 13 px text. The values come from `tokens.css`, and R1 requires copying them verbatim. AC-P1-06 does not cover this pair.
  - `subtle` is 2.6-3.8:1, so it must stay on ids and decoration only.
  - Changing `tokens.css` is a design decision outside P1.
  - The base `aria-pressed` rule is fixed in P1 because it would otherwise regress (2.98:1).
- **Compatibility (visual):**
  - The `--radius-sm/md/lg/xl` overrides change every `rounded-*` utility in page bodies (for example, `rounded-md` goes from 6 to 8 px).
  - `.chip` becomes mono with a square border.
  - `.card` loses its border and gains a shadow.
  - All of these are the "pick up new tokens" the intent expects. The screenshots in AC16 are the check.
- **Compatibility (behaviour):**
  - `Ctrl+K` / `⌘K` outside inputs now opens the palette instead of the browser's search-bar shortcut.
  - Inside inputs, the global shortcuts are ignored on purpose. This matches `design-system.html` ("suspended while an editor has focus") and the plan rule "never fire inside inputs".
- **Hydration:** the theme switch's pressed state renders Dark on the server. On a light reload it flips to Light right after hydration, and the colours are already right. Reading storage during render would mismatch the server HTML, so the read happens in an `Effect`.
- **Source guards are text-based:**
  - New code and comments must not contain `view! {`, `style=`, `.style(`, `url(`, `http://`, `console` or `log!` anywhere in `src/app`. Copying `tokens.css` comments, for example, would add `style=`.
  - The `?` and `⌘K` handler must not call `stop_propagation`.
- **Build:** `@theme static` makes the CSS larger, by all tokens (about 60 variables). It also changes behaviour for the series colours that were silently dropped before. That is a fix, but it changes Monitor chart colours 4-8 from empty to their defined values.
- **Data:** none. No schema, API or CLI change. The palette makes up to two GET requests per opening, with the same auth as today.

## Skills applied

- **rust-engineering:**
  - Leptos SSR plus hydrate, with browser-only code behind `#[cfg(feature = "hydrate")]`.
  - Signals and contexts only where distant components share state (`ThemeSignal`, `OverlaySignal`, `RepoFilter`, `HubInfo`).
  - `LocalResource` for client data.
  - No new crate; only a `web-sys` feature is added.
  - The gate includes `cargo leptos build --release`.
- **clean-architecture:**
  - The change stays in the web UI adapter. `core`, the use cases, the API and the CLI are untouched, so CLI/web parity holds.
  - No new layer or port: the change does not need one.
- **clean-code:**
  - Enums instead of string or boolean flags (`Theme`, `Overlay`, `Shortcut`, `Section`, `Target`).
  - One source for nav entries (`sidebar::pages`), used by both the nav and the palette.
  - The dead v3 `.pill`, `.tab` and the Monitor toggle are deleted rather than left behind.
  - No drive-by restyling of page bodies.
- **clean-test:**
  - Behaviour tests through public functions and SSR pages: `shortcut`, `items`, `filter`, `Theme::parse`, and the shell, sidebar, page bar and nonce-script tests on the 11 pairs.
  - The moved tests keep their checks.
  - The source guards are deterministic.
  - Browser-only behaviour (focus, storage, first paint) is covered by recorded manual checks, as the intent allows.

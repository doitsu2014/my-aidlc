# Plan: v4 UI P1: tokens and shell

From: intent.md, spec.md (approved revision fnv1a64:9553ebe427736145:44091), read on 2026-12-18 on branch `feat/v4-ui-p1-tokens-and-shell` (base `55e6142`).

Scope: the web UI adapter only (`crates/web`: `style/tailwind.css`, `src/app/*`, tests in `src/monitor/{http,server}.rs`, `Cargo.toml`) plus three doc files. `crates/core`, the CLI, `/api`, the routes and the CSP do not change. Skills applied: rust-engineering (SSR + hydrate split, browser code behind `#[cfg(feature = "hydrate")]`, no new crate), clean-architecture (no new layer: pure decisions are plain functions in the UI adapter, DOM glue is the adapter edge), clean-code (enums over flags, one nav list, dead v3 code deleted), clean-test (each step names the behavior its test proves; pure functions get unit tests, the shell gets SSR tests through the real router, browser-only behavior gets recorded manual checks).

Conventions for every step:
- **Commit**: one commit per step, message `v4-ui-p1-tokens-and-shell step N: <what>`, ending with the attribution line. No push, no PR (Deploy does that).
- **Step check** (the extension's rule, run before a step is reported done): `cargo fmt --all --check`; `cargo clippy --locked -p dtech-aidlc-web --all-targets -- -D warnings`; for steps that add hydrate code, also `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`; the step's narrow `cargo test --locked -p dtech-aidlc-web <filter>`; and `cargo leptos build --release` (every step is a web change).
- `.cargo/config.toml` forces `DTECH_AIDLC_HOME=target/test-home` (and `LEPTOS_OUTPUT_NAME`) for every process cargo runs. Tests and `cargo run` never touch `~/.dtech-aidlc`. Manual checks (step 13) need registered repos and a hub, so they create them under `target/test-home` with `cargo run -p dtech-aidlc -- …`, or run the installed binary with an explicit scratch `DTECH_AIDLC_HOME`.
- **Known flaky test**: `github::tests::login_device_parses_code` (`crates/core/src/github.rs:1022`) also fails on untouched `main`. This intent does not fix it or touch it. Step 0 records the failure on the base commit, and step 12 shows it is the only failure.
- **Source guards are text-based** (`app_sources_are_csp_safe`, `token_stays_in_the_header`). In every new or edited file under `src/app`, code, comments and test code must not contain `view! {`, `style=`, `.style(`, `url(`, `http://`, `https://`, `eval(`, `inner_html`, `console` or `log!`. In `theme.rs`, they must also not contain `token` (including `tokens`), `Session`, `use_session`, `bearer`/`Bearer` or `client::`.

## Steps

0. **Baseline (no commit).** On the branch head, before any change: run `cargo test --locked --workspace --no-fail-fast` and keep the summary. Expected: the only failure is `github::tests::login_device_parses_code`. Also run `cargo leptos build --release` once, so `target/site` exists for the `site_embedded` tests. This is the reference for step 12.

1. **Graphite and Porcelain tokens (R1; AC1, AC14 grep part).** Layer: UI adapter style plus its tests. *Test first.*
   - Test: add `tailwind_tokens_match_design` to the `server.rs` tests module. It reads `docs/design/tokens.css` and `crates/web/style/tailwind.css` from `CARGO_MANIFEST_DIR` (`../../docs/design/tokens.css`, `style/tailwind.css`).
     - A small parser in the test, `decls(css, header) -> Vec<(name, value)>`, works like this. It strips `/* */` comments. It finds the block that starts at `header` (exactly `:root {`, `:root[data-theme="light"] {` or `@theme static {`) and reads it to its matching `}`. It splits the body on `;`, not on lines: `tokens.css` puts two declarations on one line (`--ok: …;   --ok-dim: …;`), and `--glow` spans two lines. It keeps only names that start with `--`, and it collapses runs of whitespace in each value to one space.
     - One function, `mapped(name)`, implements the spec's mapping table: a colour name becomes `--color-<name>`, `r-sm/md/lg/xl` becomes `--radius-<x>`, and every other name keeps its name. The same function renames every `var(--x)` inside a value.
     - Default theme of `tailwind.css` = the `@theme static` block plus every `:root {` block (the base `:root` holds `--hi`, `--card-fill`, `--accent-fill` and `--glow`). Light = the `:root[data-theme="light"] {` block.
     - Assertions: every `tokens.css` `:root` token, mapped, is in the default theme with the mapped value. Every token in the `tokens.css` light block is in the light block with the mapped value. No `--radius-` name is in the light block.
     - It names explicitly `border-strong`, `subtle`, `accent-2`, `accent-hover`, `accent-ring`, `info`, `info-dim`, `st-plan` to `st-maintain`, `accent-fill`, `shadow-1`, `hi`, `card-fill` and `r-sm/md/lg` (so a parser bug cannot pass the test without checking them). It also asserts the four AC-P1-02 values: default `--color-bg: #09090b` and `--color-accent: #818cf8`, light `#f7f7f8` and `#4f46e5`.
     - Run it and see it fail on the v3 file.
   - Change `tailwind.css`:
     - `@theme {` becomes `@theme static {`. Every colour token gets its Graphite value, and the new colour tokens, `--radius-sm/md/lg/xl`, `--shadow-1/2` and `--font-sans/mono` are added, all verbatim from `tokens.css` with renamed `var()`s.
     - The `--color-series-*` tokens stay as they are (not part of R1).
     - The base `:root` gets `--hi`, `--card-fill`, `--accent-fill` and `--glow`.
     - The light block gets every Porcelain value, including `--shadow-1/2`, `--hi`, `--card-fill`, `--accent-fill` and `--glow`, and no radius.
     - `body` gets `background: var(--glow), var(--color-bg); background-attachment: fixed`.
     - `button[aria-pressed="true"]` (both selectors) becomes `@apply bg-accent-dim border-accent text-text`.
     - The header comment is updated (v4 tokens from `docs/design/tokens.css`; the theme is stored, see theme.rs). It contains no `url(`.
   - Proves: the CSS carries the design tokens exactly, in both themes, and the light theme inherits the radii.
   - Check: `cargo test --locked -p dtech-aidlc-web tailwind_tokens_match_design`, the step check, and `grep -n 'aria-pressed="true"' crates/web/style/tailwind.css`.

2. **v4 component classes, card padding, `callout warn` (R2; AC3 class part, AC4).** Layer: UI adapter style and views, plus tests. *Test first.*
   - Tests (`server.rs`):
     - `tailwind_classes_match_design` asserts a rule selector for each of the 23 selectors in AC3. It finds the selector text followed by optional whitespace and `{`, or as one item of a selector list. It also checks that every `var(--name)` anywhere in `tailwind.css` is defined in the default theme, using the same parser as step 1 (moved into a shared test helper in the same module). The "no `.pill {` / `.tab {`" assertion is added in step 4, when the top bar that uses them goes.
     - `cards_keep_their_padding` walks `app_sources()`. For every `class="…"` attribute value whose whitespace-split tokens contain the **whole word** `card` (so `card-title`, `card-hd` and similar do not count), it asserts that some token starts with `p-`. It also asserts that at least 26 such attributes were found (today's count of whole-word `card` attributes), so the test cannot pass on zero.
     - In `http.rs`, `hub_js_strings` adds the `BOARD_RS` marker `card callout warn`.
     - Run them and see them fail.
   - Change:
     - Port `tokens.css` lines 101-162 to `@layer components` as plain CSS: `.btn`, `:hover`, `:disabled`, `.btn-primary`, `.btn-danger`, `.btn-ghost`, `.kbd`, `.seg` and its buttons, `.card`, `.card-hd`, `.card-ft`, `.callout` and its 4 variants, `.badge` and its `::before`, its 6 variants and `.live`, and `.chip`. Tokens are renamed (`var(--surface-2)` becomes `var(--color-surface-2)`, `var(--r-md)` becomes `var(--radius-md)`), and `@keyframes pulse` becomes `badge-pulse`. No mockup comments are copied.
     - The v3 `.card`, `.chip`, `.btn-primary` and `.callout` rules are replaced by the v4 ones. `.card-title`, `.dot*`, `.badge-ok/err`, `.field`, `.side-item`, `.subtab` and the other v3 classes stay.
     - Every whole-word `card` class attribute in `board.rs`, `monitor.rs`, `settings.rs`, `extensions.rs` and `mod.rs` (`Card`, `Modal`) gets `p-4`.
     - `board.rs:52` becomes `class="card callout warn p-4 flex flex-wrap gap-2 items-center"`. `p-4` goes after `warn`, so the marker `card callout warn` stays contiguous.
     - `board.rs:740` `card callout err` gets `p-4`.
   - Proves: the v4 class set exists with no undefined variable, every card keeps the v3 spacing, and the v3 always-warn callout keeps its warn look.
   - Check: `cargo test --locked -p dtech-aidlc-web -- tailwind_classes_match_design cards_keep_their_padding hub_js_strings`, and the step check.

3. **Nav decisions as pure functions (R3).** Layer: UI adapter, pure. Can start right after step 0, alongside steps 1-2 (it only creates a file).
   - Create `src/app/sidebar.rs` with only:
     - `pub struct NavPage { pub label: &'static str, pub href: &'static str, pub icon: &'static str }`;
     - `pub fn pages(mode) -> &'static [NavPage]`: Mode 1 has Monitor `/monitor`, Extensions `/extensions` and Settings `/settings`; Mode 2 has Board `/board`, Monitor, Extensions `/board/extensions` and Settings. Icons are glyph characters (rendered `aria-hidden`);
     - `pub fn current_page(path, mode) -> &'static str`: the existing `current` closure from `topbar.rs:47-64`, made pure. It returns the matching `href` from `pages(mode)`, or `""`.
   - Add `pub mod sidebar;` to `mod.rs`.
   - Unit tests in `sidebar.rs`:
     - `pages_repo_mode_has_no_board`;
     - `pages_hub_mode_starts_with_board`;
     - `current_page_root_is_board_in_hub_and_monitor_in_repo`;
     - `current_page_task_and_intent_are_board`;
     - `current_page_board_extensions_is_extensions`.
   - Proves: the nav list per mode (D4: no Board in Mode 1) and the current-page rule, the one source that both the nav and the palette use.
   - Check: `cargo test --locked -p dtech-aidlc-web sidebar::`, and the step check.

4. **Sidebar replaces TopBar; top-bar tests move (R3, R10; AC5 sidebar part, AC6, AC13, AC3 pill/tab part).** Layer: UI adapter components, plus tests. *Tests first, because the move is risky.*
   - Tests:
     - In `http.rs`, `topbar()` becomes `pub(crate) fn sidebar(page) -> &str`. It finds `id="sidebar"` and reads to `</aside>`.
     - `TOPBAR_RS` becomes `SIDEBAR_RS = include_str!("../app/sidebar.rs")`, with the same three markers in `hub_js_strings`.
     - `pages_and_top_nav` becomes `pages_and_sidebar_nav`, with the same assertions and the message `#repo inside #sidebar`.
     - `hub_js_hub_mode_only` and `board_routes_hub_vs_mode1` (`http.rs:2273`) call `sidebar()`.
     - In `server.rs`, `topbar_pills_render` becomes `sidebar_badges_render`. It loops over the 11 pairs, checks on `sidebar(body)` every item in AC6, and checks `pill-github` present in Mode 2 and absent in Mode 1. The `aria-label="Theme"` assertion is added in step 8.
     - Add `every_page_renders_in_the_shell` (11 pairs): exactly one `id="sidebar"`; no `id="topbar"`; no `href="/board` inside the Mode 1 sidebar; exactly one `href="/board"` inside the Mode 2 sidebar. The page-bar assertions are added in step 5.
     - `tailwind_classes_match_design` adds "no `.pill {`, no `.tab {`".
     - Shared fixture: the 11 pairs are one `const`/fn in the `server.rs` tests, the same rows as `pages_show_only_their_view`, which itself stays unedited.
   - Change:
     - `sidebar.rs` gains, moved from `topbar.rs`: `RepoFilter`, `HubInfo`, `set_document_title` and the `/api/app` hub-name effect (the code text stays the same, so the three `SIDEBAR_RS` markers hold).
     - It adds `Sidebar`: `<aside id="sidebar" class="side" aria-label="Sidebar">` with the brand (`.logo` plus the hub name or "dtech-aidlc", `title` = the description), `RepoSwitcher`, `<nav aria-label="Screens" class="nav">` (one `NavLink` per `pages(mode)`, an `aria-hidden` icon span, `current` from `current_page`), and `.side-foot` with `ModeBadge`, `GitHubBadge` (Mode 2), `ConnectionBadge` and a placeholder for step 8.
     - `RepoSwitcher` uses one registry `LocalResource`. It renders `<select id="repo" aria-label="Repo">` with "All repos" first (the `RepoPicker` code), then `<nav aria-label="Repos" id="repo-list">` with `.chip` buttons: "All repos" plus one per root, missing ones disabled. Each button has `aria-pressed` from `RepoFilter` and sets `RepoFilter` on click.
     - The badges keep their ids `pill-mode`, `pill-github` and `pill-conn`, the same texts, and `role="status"` on the connection badge. `ModeBadge` is `badge plain`. `GitHubBadge` is a `badge`. `ConnectionBadge` is a `badge` with `class:ok`, `class:err` or `class:warn` from `Conn`, and its own `.dot` is dropped.
     - `mod.rs`: `pub mod topbar;` is removed. `App` creates and provides `RepoFilter` and `HubInfo` (previously provided inside `TopBar`). It renders `<div class="grid grid-cols-[232px_1fr] min-h-screen">` with `<sidebar::Sidebar/>` and `<div class="flex flex-col min-w-0">` (with `SignInNotice` and the unchanged `Routes`).
     - `topbar.rs` is deleted.
     - `board.rs`, `monitor.rs` and `settings.rs` import `HubInfo`/`RepoFilter` from `sidebar`.
     - `tailwind.css`: delete `.pill` and `.tab`. Add the shell classes `.side`, `.logo`, `.nav a` (+ `:hover`), `.side-sec` and `.side-foot` from `tokens.css` 211-223. The current-item selector is `.nav a[aria-current="true"]`, because `NavLink` renders `aria-current="true"`/`"false"`, not `"page"` (see Risks).
     - Stale comments: `board.rs:87` ("loaded by the top bar") becomes "loaded by the sidebar". `http.rs:4109` and `:4200` doc comments name the sidebar.
     - Then `grep -rn 'topbar\|TOPBAR_RS\|TopBar' crates/web/src` prints nothing, and `grep -rni 'top bar' crates/web/src` is also empty.
   - Proves: every page in each mode renders in one sidebar shell, there is no Board link in Mode 1, the repo picker and the badges keep their DOM contract, and none of the v3 top-bar checks is dropped.
   - Check: `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell sidebar_badges_render pages_and_sidebar_nav hub_js_hub_mode_only hub_js_strings board_routes_hub_vs_mode1 pages_show_only_their_view tailwind_classes_match_design`, the AC13 grep, and the step check.

5. **PageBar on every view (R4; AC7, AC5 page-bar part).** Layer: UI adapter components, plus tests. *Test first.*
   - Test: `every_page_renders_in_the_shell` adds, for each of the 11 pairs: `id="pagebar"`, `aria-label="Breadcrumb"`, `id="page-title"` and `id="palette-open"`. Inside `<header id="pagebar"…</header>`, the task and intent pages contain `href="/board"`, and the Monitor pages contain `id="refresh"`. See it fail.
   - Change:
     - `mod.rs` adds `#[derive(Clone, Copy)] pub struct Crumb { pub label: &'static str, pub href: &'static str }` and `PageBar(title: Signal<String> (into), parent: Option<Crumb>, msg: Option<RwSignal<String>>, children: Option<Children>)`.
     - It renders `<header id="pagebar" class="pagebar">` with `<nav aria-label="Breadcrumb" class="crumbs">` (the optional parent `NavLink`, a `/` separator in an `aria-hidden` span, and `<h1 id="page-title" tabindex="-1" class="m-0 text-base font-semibold tracking-tight">`), then a `flex-1` spacer, then `<button id="palette-open" type="button" class="btn btn-ghost" aria-keyshortcuts="Meta+K Control+K">"Jump to…"<span class="kbd">"⌘K"</span></button>` (no handler yet; wired in step 10), then `children`.
     - When `msg` is given, the existing `Status` line follows below the header (`px-4 pt-2`).
     - `tailwind.css` adds `.pagebar` (the design's `.topbar`, renamed) and `.crumbs` (+ `b`) from `tokens.css` 225-227.
     - Views: each `<main id="view-*">` keeps its id, loses its padding classes, starts with `PageBar`, and wraps its old body in `<div class="px-4 py-6 flex flex-col gap-6">` (`gap-4` for Settings).
       - Monitor: title "Monitor", children `#refresh` (moved out of the toolbar row; `#msg`, `#tz`, `#auto` and the theme button stay until step 8).
       - Settings: "Settings". Extensions: "Extensions".
       - Board: `title=Signal::derive(… "Board · {name}")`, `msg`, child "+ New task".
       - Task and Intent: today's `title` and `msg`, `parent=Crumb { label: "Board", href: "/board" }`, and children = today's actions without the "← Board" `NavLink`.
     - `board.rs`'s `PageHead` is deleted.
   - Proves: every page has a breadcrumb with the page title and the palette trigger, and each page's actions are in the page bar.
   - Check: `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell settings_view_is_mode1_subset settings_has_one_tabpanel hub_js_strings`, and the step check.

6. **Theme module and the narrowed storage guard (R5 core, R6; AC9, AC8 unit part).** Layer: UI adapter (`theme.rs` is the only browser-storage edge), plus tests. *Test first. This step and step 7 are the riskiest.*
   - Test: rewrite only the storage part of `token_stays_in_the_header` (`http.rs:4034`):
     - every file except `theme.rs`: the four storage words are banned (unchanged);
     - every file including `theme.rs`: `console`, `leptos::logging` and `log!` are banned, and `.token.` is banned outside `client.rs` (unchanged);
     - `theme.rs` (read with `read_to_string`, so the test fails while the file is missing):
       - no `session_storage` or `sessionStorage`;
       - none of `use_session`, `Session`, `.token`, `token`, `bearer`, `Bearer` or `client::`;
       - every line that contains `local_storage`, `localStorage`, `set_item`, `get_item` or `getItem` also contains `THEME_KEY` or `'dtech-aidlc.theme'`;
       - `set_item(` occurs exactly once;
       - the literal `"dtech-aidlc.theme"` occurs exactly once;
       - `crate::app::theme::PRE_HYDRATE_JS` contains `format!("'{}'", THEME_KEY)`;
     - the two-line `client.rs` token-read list, the `replace_token` check and the "no page echoes the token" loops are unchanged.
     - See it fail (no `theme.rs`).
   - Change:
     - New `src/app/theme.rs` (no `token` word anywhere in it, comments included) with `THEME_KEY`, `PRE_HYDRATE_JS` (the exact string in the spec), `enum Theme { Dark, Light }`, `as_str` and `parse(Option<&str>)`, `#[derive(Clone, Copy)] pub struct ThemeSignal(pub RwSignal<Theme>)`, and `provide_theme()`.
     - `provide_theme()` provides `ThemeSignal(Dark)`. Under hydrate, it adds an `Effect` that reads `data-theme` from `document.documentElement` and sets the signal with `Theme::parse`.
     - `apply(signal, theme)` (hydrate body; a no-op under SSR) sets `data-theme`, then stores the key, then sets the signal.
     - The storage write sits in one small helper marked `#[rustfmt::skip]`, whose single line holds both `local_storage()` and `set_item(THEME_KEY, …)`. rustfmt's `chain_width` would otherwise split the chain over lines and break the line-based guard. The helper is short and has a comment saying why. Storage errors are ignored with `let _ =`.
     - `mod.rs`: `pub mod theme;`, and `App` calls `theme::provide_theme()`.
     - `Cargo.toml`: the `web-sys` feature `Storage`.
     - Unit tests in `theme.rs`: `parse_light_is_light`; `parse_dark_none_or_other_is_dark`; `as_str_round_trips`.
   - Proves: only `theme.rs` can touch storage, and only the one theme key. It cannot reach the session. So the bearer is still never stored. Theme parsing defaults to dark.
   - Check: `cargo test --locked -p dtech-aidlc-web -- token_stays_in_the_header theme::`, the wasm clippy, and the step check.

7. **Pre-hydrate theme script under the page nonce (R5, R9; AC8 nonce part, AC12).** Layer: UI adapter (`shell`), plus tests. *Test first.*
   - Test: `pre_hydrate_theme_script_carries_the_nonce` (`server.rs`). For each of the 11 pairs, it takes `n = nonce(csp)` and asserts that the body contains `format!("<script nonce=\"{n}\">{}</script>", theme::PRE_HYDRATE_JS)`, and that its index is before the index of `<link rel="stylesheet"`. See it fail.
   - Change: in `shell`, after the three metas and before `<link rel="stylesheet">`, add `<script nonce=use_nonce()>{theme::PRE_HYDRATE_JS}</script>`. `shell` stays the one plain `view!` (the count stays 2). `page_csp` and `http::CSP` are not touched.
   - Proves: the stored theme is applied before first paint by a script the existing CSP already allows, with no CSP change.
   - Check: `cargo test --locked -p dtech-aidlc-web -- pre_hydrate_theme_script_carries_the_nonce pages_are_csp_safe app_sources_are_csp_safe`, the AC12 `git diff main … | grep` command, and the step check.
   - If the SSR output is escaped or gets a hydration marker inside `<script>`, stop and report it (see Risks). Do not work around it with `inner_html` (banned) or a CSP change.

8. **Theme switch in the sidebar; Monitor toggle removed (R5; AC8 grep, AC6 Theme part).** Layer: UI adapter components. *Test alongside.*
   - Test: `sidebar_badges_render` adds `aria-label="Theme"` inside `sidebar(body)` for the 11 pairs.
   - Change:
     - `theme.rs` adds `ThemeSwitch`: `<div class="seg" role="group" aria-label="Theme">` with `<button id="theme-dark" type="button">` and `<button id="theme-light" type="button">`, each with `aria-pressed` from `ThemeSignal`, and a click calls `apply`. It goes into the sidebar's `.side-foot` in place of the step 4 placeholder.
     - `monitor.rs`:
       - remove the `dark` signal, the `theme` closure, the `#theme` button and `set_theme` with its doc comment;
       - `draw_charts(model, theme: ThemeSignal, metric)` calls `theme.0.track()` where `dark.track()` was;
       - `MonitorView` takes `expect_context::<ThemeSignal>()` (App always provides it).
   - Proves: there is one theme control on every page, and the charts redraw on the shared theme. `apply` writes the attribute before it sets the signal, so `css_var` reads the new values.
   - Check: `cargo test --locked -p dtech-aidlc-web sidebar_badges_render`, `grep -n 'id="theme"\|set_theme\|Dark: on' crates/web/src/app/monitor.rs` (empty), the wasm clippy, and the step check.

9. **Keyboard and palette decisions as pure functions (R7, R8; AC10 and AC11 unit parts).** Layer: UI adapter, pure. *Test first.* Can run in parallel with steps 4-8 in a separate worktree once step 3 is committed (it needs `sidebar::pages` and `settings::tabs`; it adds a new file and one `pub mod` line).
   - New `src/app/palette.rs` with the spec types: `Overlay`, `OverlaySignal(pub RwSignal<Option<Overlay>>)`, `Shortcut`, `KeyPress<'a>`, `Section`, `Target`, `PaletteItem`, `SHORTCUTS: &[(&str, &str)]` (the five rows), and:
     - `shortcut(k, in_editable, open)`: `Escape` while an overlay is open gives `Close`. Otherwise, an open overlay or `in_editable` gives `None`. `k`/`K` with `meta || ctrl` and `!alt` gives `OpenPalette`. `?` with no `ctrl`, `meta` or `alt` gives `OpenShortcuts`. Everything else gives `None`.
     - `items(mode, tasks, registry)`, in the spec order:
       - Tasks: `"{id} {title}"` to `Go("/board/task/{id}")`;
       - Intents: from each task's `intents` string ids, `"{intent} · {task title}"` to `Go("/board/intent/{intent}")`;
       - Repos: the registry `roots` minus `status == "missing"`, labelled `hub_name` or `name`, to `Repo(name)`;
       - Settings: `settings::tabs(mode)` to `SettingsTab(key)`;
       - Actions: "Go to {label}" per `sidebar::pages(mode)`, then "Switch to light/dark theme" (`ToggleTheme`) and "Keyboard shortcuts" (`ShowShortcuts`).
       - Tasks and Intents only in `Mode::Hub`.
     - `filter(items, query) -> Vec<usize>`: case-insensitive substring on `label`, order kept. An empty query gives all indices.
   - Unit tests (`palette::tests`), one behavior each:
     - `k_with_meta_opens_palette`, `upper_k_with_ctrl_opens_palette`, `k_with_ctrl_alt_is_none`, `k_in_editable_is_none`, `escape_with_palette_open_closes_even_in_editable`;
     - `question_mark_opens_shortcuts`, `question_mark_in_editable_is_none`, `arrows_home_end_are_none` (`ArrowLeft`, `ArrowRight`, `Home`, `End`, also `ArrowUp`/`ArrowDown`);
     - `items_repo_mode_has_no_board_targets` (no Tasks/Intents section, no `Go` starting with `/board`), `items_repo_mode_settings_are_access_and_registry`, `items_hub_mode_has_task_and_intent_targets` (an inline JSON task `t-0001` with intents `["a"]` gives `Go("/board/task/t-0001")` and `Go("/board/intent/a")`), `items_skip_missing_repos`;
     - `filter_is_case_insensitive_and_keeps_order`.
   - Proves: the keyboard and palette rules, including "never inside editable elements" and "arrows untouched" (Settings tablist safety), and the Mode 1 filtering (D4).
   - Check: `cargo test --locked -p dtech-aidlc-web -- palette:: format::tests::next_tab_keys`, and the step check.

10. **Overlays: global keys, palette, shortcuts dialog (R7, R8).** Layer: UI adapter components (DOM glue behind `hydrate`). *Test alongside;* the browser behavior is proven in step 13.
    - `client.rs` adds `pub fn click(id: &str)`, a twin of `focus` that calls `HtmlElement::click()`. No token-related change.
    - `mod.rs`:
      - `Modal`'s `open: RwSignal<bool>` becomes `#[prop(into)] open: Signal<bool>`. This is **the bridge** between `Option<Overlay>` and `Modal`. Every existing call site passes an `RwSignal<bool>`, which converts with `into`, so `<Modal title=title open>` and the `hub_js_strings` marker stay as they are. `Modal` only reads `open`, so nothing else changes.
      - `App` calls `palette::provide_overlays()` and renders `<palette::Overlays/>` after the main column (it is `fixed`, so it takes no grid cell).
      - `PageBar`'s `#palette-open` gets `on:click` that opens `Overlay::Palette` through the same `palette::open` as the shortcut. It uses `use_context::<OverlaySignal>()`, so `render()`-based SSR tests without the context still work.
    - `palette.rs` components:
      - `provide_overlays()`.
      - `open(overlays, which)` and `close(overlays)`. `open` remembers `document.activeElement`. `close` sets `None` and focuses the remembered element.
        - Where the remembered element lives: a hydrate-only, module-private `thread_local!` `RefCell<Option<web_sys::HtmlElement>>` (wasm is single-threaded). The spec says "a local `StoredValue`", but a `StoredValue` would need its own context type for the `PageBar` trigger to reach it. The behavior is the same. See Risks.
      - `GlobalKeys` (hydrate) registers one `window_event_listener(ev::keydown, …)`:
        - It builds `KeyPress` and `in_editable` (the target's tag is `INPUT`, `TEXTAREA` or `SELECT`, or it is content-editable).
        - On `Some(_)`, it calls `prevent_default()` and then `open`/`close`.
        - On `None`, it does nothing: no `prevent_default`, never `stop_propagation`.
      - `Palette` follows the spec markup: `role="dialog"`, `aria-modal`, `aria-label="Command palette"`, `#palette-input` as a combobox with `aria-activedescendant`, `#palette-list` as a listbox, section headings `role="presentation"`, and options `palette-opt-{i}` with `aria-selected` and `aria-selected:` utilities.
        - On mount, it focuses `palette-input` (`set_timeout` zero).
        - One `LocalResource` fetches `/api/settings/registry`, plus `/api/tasks` in Mode 2. A failed fetch leaves its section empty.
        - The query resets the selection to 0.
        - `ArrowDown`/`ArrowUp` wrap. `Enter` runs the target:
          - `Go`: `use_navigate_keep_hash()(path)`, then `client::focus("page-title")` on the next tick.
          - `SettingsTab`: go to `/settings`, then `client::click` and `client::focus` on `tab-{key}`.
          - `Repo`: set `RepoFilter`, then go to `/monitor`.
          - `ToggleTheme`: `theme::apply`, then `close`.
          - `ShowShortcuts`: set `Overlay::Shortcuts`.
        - Escape is left to `GlobalKeys`.
      - `ShortcutsHelp`: `<Modal title="Keyboard shortcuts" open=Signal::derive(move || overlay.get() == Some(Overlay::Shortcuts))>` with a table from `SHORTCUTS` and `<button id="shortcuts-close">` (focused on open, calls `close`).
      - The palette and the dialog are closed in SSR.
    - `tailwind.css`: no new class is needed beyond utilities. The scrim uses `fixed inset-0 bg-black/60`, as `Modal` does.
    - `Cargo.toml`: add any `web-sys` features the wasm clippy reports missing (expected: `HtmlElement`, `Element`, `EventTarget`, if leptos does not already enable them).
    - Proves (automated): the SSR pages are unchanged by the overlays (closed), the shell tests still pass, the CSP sources stay safe, and the hydrate build compiles.
    - Check: `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell pages_are_csp_safe app_sources_are_csp_safe hub_js_strings token_stays_in_the_header palette::`, the wasm clippy, and the step check.

11. **Docs (R12; AC17).** Layer: docs. Can run in parallel with any step (separate worktree; docs only).
    - `docs/architecture/05-apps.md`:
      - line 66: remove the `topbar.rs` row, and add rows for `sidebar.rs` (sidebar, repo switcher, badges, nav list), `theme.rs` (theme switch, the only storage use, one key) and `palette.rs` (⌘K palette, `?` shortcuts, global keys);
      - line 68: `monitor.rs` loses "the theme toggle (not saved)";
      - line 73: mention `@theme static` and the stored theme;
      - line 84 (point 2): replace "no inline script to apply the saved theme before hydrate" with the nonce decision and the narrowed guard (one file, one key).
    - `docs/architecture/06-security.md:40`: the "Token theft" row says the guard allows browser storage only in `theme.rs` and only for the key `dtech-aidlc.theme`.
    - `README.md:87`: "a Repo filter in the sidebar".
    - Proves: the docs match the code.
    - Check: the three AC17 `grep` commands.

12. **Phase gate, matching CI (R9, R12; AC12, AC15, AC2).** No new code; fix and re-run as needed (fixes go into the step they belong to, or a `step 12: gate fixes` commit).
    - `cargo fmt --all --check`. This is not in `ci.yml`, but rust-engineering requires it.
    - `cargo build --locked --workspace`.
    - `cargo test --locked --workspace --no-fail-fast`. Expected: the only failure is `github::tests::login_device_parses_code`, which is the same as the step 0 baseline. Then `cargo test --locked --workspace -- --skip login_device_parses_code` exits 0.
    - `cargo clippy --locked --workspace --all-targets -- -D warnings`.
    - `cargo leptos build --release`.
    - `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`.
    - `cargo test -p dtech-aidlc-web --locked`, with the site embedded. This runs `site_css_is_csp_safe` and `site_js_has_no_html_sinks`, and the new `site_css_has_both_themes`, which is added in this step (or in step 1, under `#[cfg(site_embedded)]`). That test removes all whitespace from the embedded CSS, then asserts `--color-bg:#09090b`, `--color-accent:#818cf8` and `--color-st-maintain:`, and, in the text after `[data-theme=light]` (quoted or not), `--color-bg:#f7f7f8` and `--color-accent:#4f46e5`.
    - AC12: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E "^[-+].*(const CSP|default-src 'none'; script-src 'self')"` prints nothing, and `git diff main` shows no hunk inside the five CSP test functions.
    - AC13 and AC17 greps again.

13. **Recorded checks and PR evidence (R5, R7, R8, R11, R12; AC2, AC7, AC8, AC10, AC11, AC14, AC16).** No code. Run the release build with a scratch home: a Mode 1 home with two registered repos, and a hub with one repo, one task `t-0001` and one intent. Record each check below as a screenshot or short screen recording for the PR, plus a written log.
    - AC2: in DevTools, `getComputedStyle(document.documentElement).getPropertyValue('--color-bg')` and `--color-accent`, with `data-theme` unset and with `data-theme="light"`.
    - AC7: a screenshot of the Monitor page bar with Refresh, and of the Intent page bar with the Stages/Telemetry toggle.
    - AC8:
      1. Click Light. Local Storage shows exactly one key, `dtech-aidlc.theme`, set to `light`.
      2. Reload: the page paints light with no dark flash, and the Light button is pressed.
      3. The same for Dark.
    - AC10, keyboard only, ⌘K on macOS and Ctrl+K on Linux or Windows:
      1. The shortcut opens the palette, with focus in the input.
      2. ↓ moves the selection.
      3. Enter navigates, and focus is on `#page-title`.
      4. Reopen, then Esc: focus is back on the element that had it.
    - AC11:
      1. `?` on the page body opens "Keyboard shortcuts".
      2. `?` typed in a text input inserts `?` and opens nothing.
      3. ←/→ in the Settings tablist still move between tabs.
    - AC14: a contrast table computed from the token values with the WCAG relative-luminance formula, using a throwaway script in the scratchpad, not committed. Expected ratios: Graphite text 18.10/17.16, muted 7.76/7.36, accent 6.67/6.32; Porcelain text 18.45/19.75, muted 6.88/7.37, accent 5.87/6.29.
    - AC16: dark and light screenshots of Board, Monitor and Settings in Mode 2, and of Monitor in Mode 1, each next to the matching `docs/design/pages/*.html` state.

## Files touched

- `crates/web/style/tailwind.css`: `@theme static`; Graphite/Porcelain tokens; base `:root` extras; body glow; `aria-pressed` base rule; the v4 component classes; the shell classes (`.side`, `.logo`, `.nav`, `.side-sec`, `.side-foot`, `.pagebar`, `.crumbs`); `.pill`/`.tab` deleted (steps 1, 2, 4, 5).
- `crates/web/src/app/topbar.rs`: deleted (step 4).
- `crates/web/src/app/sidebar.rs`: new. `NavPage`, `pages`, `current_page` with unit tests, `RepoFilter`, `HubInfo`, `set_document_title`, the hub-name effect, `Sidebar`, `RepoSwitcher` and the badges (steps 3, 4, 8).
- `crates/web/src/app/theme.rs`: new. The only storage file: `THEME_KEY`, `PRE_HYDRATE_JS`, `Theme`, `ThemeSignal`, `provide_theme`, `apply`, `ThemeSwitch`, with unit tests (steps 6, 8).
- `crates/web/src/app/palette.rs`: new. Overlay state, the pure `shortcut`/`items`/`filter` with unit tests, `GlobalKeys`, `Palette`, `ShortcutsHelp`, `Overlays` (steps 9, 10).
- `crates/web/src/app/mod.rs`: module list; `shell` inline nonce script; `App` provides the contexts and renders the grid shell plus overlays; `PageBar`, `Crumb`; `Card`/`Modal` get `p-4`; `Modal` `open` becomes `Signal<bool>` (steps 2-10).
- `crates/web/src/app/client.rs`: `click(id)` (step 10).
- `crates/web/src/app/board.rs`: `PageHead` removed, `PageBar` used; `HubInfo` from `sidebar`; `card callout warn p-4`; `p-4` on cards; stale comment (steps 2, 4, 5).
- `crates/web/src/app/monitor.rs`: imports from `sidebar`; `#refresh` moved to `PageBar`; the theme toggle removed; `draw_charts` tracks `ThemeSignal`; `p-4` on cards (steps 2, 4, 5, 8).
- `crates/web/src/app/settings.rs`, `crates/web/src/app/extensions.rs`: `PageBar`; `HubInfo` from `sidebar` (settings); `p-4` on cards (steps 2, 4, 5).
- `crates/web/Cargo.toml`: `web-sys` features `Storage`, plus any element or event feature the wasm build reports (steps 6, 10).
- `crates/web/src/monitor/server.rs` (tests only): `sidebar_badges_render` (renamed); new `every_page_renders_in_the_shell`, `pre_hydrate_theme_script_carries_the_nonce`, `tailwind_tokens_match_design`, `tailwind_classes_match_design`, `cards_keep_their_padding`, `site_css_has_both_themes`. `page_csp` and the four CSP tests there are not edited (steps 1, 2, 4, 5, 7, 8, 12).
- `crates/web/src/monitor/http.rs` (tests only): `sidebar()` (pub(crate)), `SIDEBAR_RS`, `pages_and_sidebar_nav`, the moved `hub_js_hub_mode_only` and `board_routes_hub_vs_mode1` lines, the `hub_js_strings` marker, the narrowed `token_stays_in_the_header`, stale comments. The `CSP` constant, `assets_are_csp_safe` and `ext_js_served_and_csp_safe` are not edited (steps 2, 4, 6).
- `docs/architecture/05-apps.md`, `docs/architecture/06-security.md`, `README.md`: the text about the top bar, the theme toggle and the storage guard (step 11).
- `.dtech-aidlc/intents/v4-ui-p1-tokens-and-shell/plan.md`: this plan. Updated in the same commit as any deviation.

## Risks

**What could break**
- **Token safety (security, needs owner sign-off; already flagged critical in the spec).** Narrowing `token_stays_in_the_header` lets one file use `localStorage`. The guard now rests on text rules: one file, one key, `theme.rs` cannot reach the session, and only `client.rs` reads the token. A careless edit could weaken it, such as a comment that names `THEME_KEY` next to an unrelated storage call. Mitigations: the rule "`set_item(` exactly once", the rule "literal `"dtech-aidlc.theme"` exactly once", and review of the whole of `theme.rs` (it stays small).
- **Inline script under the nonce (security, needs owner sign-off).** It is the first hand-written inline script. The script is a compile-time constant with no interpolation, `pages_are_csp_safe` keeps checking that every script carries the nonce, and the CSP text is unchanged (AC12). If the owner refuses it, the spec's fallback applies: apply the theme in the post-hydrate `Effect` only, which flashes dark on light reloads. That is a spec change, so it needs acceptance.
- **Leptos rendering of `<script>` children.** If tachys escapes the text or adds a hydration marker (`<!>`) inside `<script>`, the script breaks or AC8's exact-string test fails. Step 7 is test-first, so this shows up at once. The script text has no `& < > "`, so escaping is a no-op. A marker should not appear for a single static child of a non-hydrated `view!`. If one does, stop and report it. The workarounds (`inner_html`, a new script route, a CSP change) are all outside the spec.
- **Line-based guard against rustfmt.** rustfmt's `chain_width` splits long storage chains over lines, so a line would mention `local_storage` without `THEME_KEY`. The plan keeps that one helper on one line with `#[rustfmt::skip]`, and step 6's check runs `cargo fmt --check` before the test. Rejected alternative: changing the rule to per statement (split on `;`). It survives formatting without the attribute, but the spec text says "every line", so it would need the spec changed and accepted again.
- **The `?`/⌘K handler versus local key handling.** A `prevent_default` or `stop_propagation` on the wrong key would break the Settings tablist arrows or typing. Mitigations: `shortcut` returns `None` for arrows, Home/End and anything typed in editable elements (unit-tested), and `GlobalKeys` does nothing on `None`. The `Escape` handling is shared between the window listener and the palette input: the input handler ignores Escape. `⌘K`/`Ctrl+K` outside inputs now replaces the browser's search-bar shortcut (accepted in the spec).
- **Focus after navigation.** `client::focus("page-title")` "on the next tick" can run before the new route has rendered. Then it focuses the old title, which is then removed, and focus falls to `body`. The step 13 walkthrough checks this. If it fails, the fix is a short retry (`set_timeout` with a small delay) inside the palette. A `PageBar` mount effect would be a design change, to be reported.
- **Visual regressions in page bodies.** The radius overrides (`rounded-md` goes from 6 to 8 px), the square mono `.chip`, the borderless shadowed `.card`, and the `aria-pressed` rule all change. Cards keep their padding through `p-4` (AC4 test). The base `button` rule still pads bare `btn-primary` buttons. AC16 screenshots are the check. `@theme static` makes Monitor series colours 4-8 appear (they were dropped before); that is a fix, but it is visible.
- **Hydration mismatch.** The theme switch renders Dark on the server. The client reads `data-theme` only in an `Effect`, so the first client render matches SSR. The palette and the dialog are closed in SSR. The sidebar chip list renders inside `Suspense`, as the select does today.
- **Context access.** `MonitorView` now needs `ThemeSignal`, and `PageBar`'s trigger needs `OverlaySignal`. `App` provides both, and `generate_route_list(App)` renders `App` too. `PageBar` uses `use_context`, so the `render()`-based `settings_view_is_mode1_subset` keeps working without new contexts.
- **Text source guards.** One stray `style=`, `url(`, `view! {`, `console` or `token` (in `theme.rs`) in new code or comments fails `app_sources_are_csp_safe` or `token_stays_in_the_header`. The conventions above list the words. The step checks catch them early.
- **Flaky core test.** `github::tests::login_device_parses_code` fails on untouched `main`, so `cargo test --workspace` (AC15) does not exit 0 in this environment for a reason outside this intent. The Test stage gets the step 0 baseline and the `--skip` run as evidence. It is not fixed here.
- **`fmt` is not in CI.** `ci.yml` runs build, test, clippy (host and wasm) and `cargo leptos build`, but not `cargo fmt --check`. The plan runs fmt anyway (rust-engineering). Nothing changes in CI.

**Riskiest step**: steps 6 and 7 together (the guard narrowing and the inline nonce script). Both touch the security boundary and need owner sign-off. Both are test-first and small. Step 10 has the most behavior that only a browser can prove, and it is covered by step 13.

**Places where the plan reads the spec narrowly (no scope change, flagged for the reviewer):**
- `.nav a[aria-current="page"]` from `tokens.css` is ported as `[aria-current="true"]`, because the existing `NavLink` renders `"true"`/`"false"`. Changing `NavLink` would touch every link and its tests.
- The "local `StoredValue`" for the element to refocus becomes a hydrate-only module `thread_local!` in `palette.rs`. Both the keyboard path and the `PageBar` button path reach it without a new context type. The observable behavior is identical (AC10 step 4).
- `SettingsTab` both clicks and focuses `tab-{key}` (spec: "the tab gets focus"; `click()` alone does not move focus).
- `Modal`'s `open` becomes `Signal<bool>` (into), which bridges `Option<Overlay>` to the existing `Modal` with no sync effects.
- AC4's "`class="card` attribute" is implemented as the whole-word class `card` (spec reviewer note), so `card-title` sites need no padding.
- None of these needs a spec change. If the reviewer reads any of them as one, the plan stops at that step and asks.

**Options rejected**
- A separate `/theme.js` file instead of an inline script. It would be CSP-safe with `'self'` and no nonce, but it adds a route, and R9 freezes the routes.
- Two-way sync effects between a `RwSignal<bool>` and `OverlaySignal` for `ShortcutsHelp`. They risk loops and are more code than widening `Modal`'s prop.
- Keeping `.pill`/`.tab` "for later" (dead code; R2 deletes them), and recolouring `--color-series-*` (not in R1; no drive-by).
- A Playwright end-to-end suite for the palette and the theme. The intent and spec accept recorded manual checks, and adding a browser test toolchain is out of P1 scope.
- Copying the `tokens.css` comments into `tailwind.css`. Line 165 contains `style=` and would trip the guards.
- Hand-listing the tokens in the test. The test applies the one mapping function to `tokens.css`, so a new design token is checked automatically.

**Parallel work**: step 3 can run alongside steps 1-2. Step 9 can run in its own worktree once step 3 is committed. Step 11 can run in its own worktree at any time. Every other step touches the same view files and test modules (`mod.rs`, `board.rs`, `monitor.rs`, `http.rs` and `server.rs` tests), so they run in order to avoid conflicts.

## Proof

| Step | Requirement | Acceptance criterion | Proof (command or evidence) | Behavior proven |
|---|---|---|---|---|
| 0 | gate baseline | AC15 | `cargo test --locked --workspace --no-fail-fast` on the base commit: only `login_device_parses_code` fails | the flaky test predates this change |
| 1 | R1, R11 | AC1, AC14 (grep) | `cargo test --locked -p dtech-aidlc-web tailwind_tokens_match_design`; `grep -n 'aria-pressed="true"' crates/web/style/tailwind.css` shows `bg-accent-dim … text-text` | the tokens equal the design in both themes; radii are inherited; the pressed buttons keep AA contrast |
| 2 | R2 | AC3 (classes, vars), AC4 | `cargo test --locked -p dtech-aidlc-web -- tailwind_classes_match_design cards_keep_their_padding hub_js_strings` | every v4 class exists, no undefined `var()`, cards keep their padding, and `card callout warn` is in the source |
| 3 | R3 | AC5 (nav rule) | `cargo test --locked -p dtech-aidlc-web sidebar::` | the nav entries per mode and the current page |
| 4 | R3, R10 | AC5, AC6, AC13, AC3 (no `.pill`/`.tab`) | `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell sidebar_badges_render pages_and_sidebar_nav hub_js_hub_mode_only hub_js_strings board_routes_hub_vs_mode1 pages_show_only_their_view tailwind_classes_match_design`; `grep -rn 'topbar\|TOPBAR_RS\|TopBar' crates/web/src` prints nothing | one sidebar on the 11 pairs, no Board in Mode 1, badges and repo picker, moved checks intact, 404 rows unchanged |
| 5 | R4 | AC7 | `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell settings_view_is_mode1_subset settings_has_one_tabpanel`; the step 13 screenshot | breadcrumb, title, palette trigger, Board parent on task and intent, Refresh in the Monitor page bar |
| 6 | R5, R6 | AC8 (unit), AC9 | `cargo test --locked -p dtech-aidlc-web -- token_stays_in_the_header theme::` | storage only in `theme.rs`, only one key, no session reach, so the token is never stored; `Theme::parse` defaults to dark |
| 7 | R5, R9 | AC8 (nonce), AC12 | `cargo test --locked -p dtech-aidlc-web -- pre_hydrate_theme_script_carries_the_nonce pages_are_csp_safe app_sources_are_csp_safe`; the AC12 `git diff main … \| grep -E …` prints nothing | the theme script runs before the CSS under this response's nonce; the CSP is unchanged; plain `view!` count stays 2 |
| 8 | R5, R3 | AC8 (grep), AC6 (Theme) | `cargo test --locked -p dtech-aidlc-web sidebar_badges_render`; `grep -n 'id="theme"\|set_theme\|Dark: on' crates/web/src/app/monitor.rs` prints nothing | one theme switch on every page; the Monitor toggle is gone |
| 9 | R7, R8 | AC10 (unit), AC11 (unit) | `cargo test --locked -p dtech-aidlc-web -- palette:: format::tests::next_tab_keys` | the shortcut rules, D4 palette filtering, filter order, Settings arrows untouched |
| 10 | R7, R8, R9 | AC10, AC11 (wiring), AC12 | `cargo test --locked -p dtech-aidlc-web -- every_page_renders_in_the_shell pages_are_csp_safe app_sources_are_csp_safe hub_js_strings token_stays_in_the_header palette::`; wasm clippy; browser behavior in step 13 | the overlays add nothing to SSR and stay CSP-safe; the hydrate build compiles |
| 11 | R12 | AC17 | `grep -n 'topbar.rs\|theme toggle (not saved)\|no inline script' docs/architecture/05-apps.md` (empty); `grep -n 'theme.rs' docs/architecture/05-apps.md docs/architecture/06-security.md` (rows); `grep -n 'top bar' README.md` (empty) | the docs match the shell |
| 12 | R9, R12 | AC2, AC12, AC15 | fmt check; `cargo build --locked --workspace`; `cargo test --locked --workspace --no-fail-fast` (only the known flaky test fails, as on `main`) plus the `--skip login_device_parses_code` run exits 0; `cargo clippy --locked --workspace --all-targets -- -D warnings`; `cargo leptos build --release`; wasm clippy; `cargo test -p dtech-aidlc-web --locked` with the site embedded (`site_css_has_both_themes`, `site_css_is_csp_safe`, `site_js_has_no_html_sinks`) | CI-equivalent gate; the built CSS ships both themes and `st-*` |
| 13 | R5, R7, R8, R11, R12 | AC2 (DevTools), AC7 (screenshot), AC8 (manual), AC10 (walkthrough), AC11 (recorded), AC14 (table), AC16 (screenshots) | screenshots, recordings and a written log attached to the PR, as listed in step 13 | first paint in the stored theme, exactly one storage key, palette open/navigate/Esc focus behavior, `?` not firing in inputs, Settings arrows, AA contrast, visual parity with `docs/design/pages/*.html` |

Every requirement maps to a step: R1 → 1; R2 → 2, 4; R3 → 3, 4, 8; R4 → 5; R5 → 6, 7, 8; R6 → 6; R7 → 9, 10; R8 → 9, 10; R9 → 7, 10, 12; R10 → 4; R11 → 1, 13; R12 → 11, 12, 13. Every acceptance criterion AC1-AC17 has a command or evidence item in the table above.

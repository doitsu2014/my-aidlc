# Intent: v4 UI P1: tokens and shell

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P1: tokens and shell**. The design lives in [docs/design/](../../../docs/design/README.md), and `tokens.css` is the token source. Decisions D1 and D4 apply.

The web app (`dtech-aidlc-web`, 2.19.0) still has the v3 look and v3 navigation:

- **v3 look.** `crates/web/style/tailwind.css` keeps the v3 values: teal accent `--color-accent: #4fd1c5` on navy `--color-bg: #0f1419` (lines 11 and 18), and light `#f6f8fa` / `#0f7b72` (lines 41 and 48). The v4 Graphite (`#09090b`, accent `#818cf8`) and Porcelain (`#f7f7f8`, accent `#4f46e5`) themes, the extra tokens, the stage hues and the component classes exist only in `docs/design/tokens.css`.
- **Top tab bar.** `crates/web/src/app/topbar.rs` (`TopBar`, lines 85-94) renders Board / Monitor / Extensions / Settings as horizontal tabs, followed by `RepoPicker`, `ModePill`, `GitHubPill` (Mode 2 only) and `ConnectionPill`. The v4 design moves navigation into a left sidebar with a repo switcher, status and the theme switch (`docs/design/README.md`, "What changes from v3"). Pages have no breadcrumb bar.
- **Theme toggle on one page, not saved.** The only theme control is on Monitor, and it is not saved: "Dark is the default; the button switches `data-theme` on `<html>` (not saved: no storage)" (`crates/web/src/app/monitor.rs:980`). Every reload and every other page falls back to dark.
- **No global keyboard navigation.** There is no global keydown handler, no `⌘K` palette and no shortcut help in `crates/web/src`. The only key handling is local: the Settings tablist uses arrow keys to move between tabs (`crates/web/src/app/settings.rs:48`, bound with `on:keydown` at line 80). The new global `?` and `⌘K` handling has to work alongside it.

Every later v4 phase (P2-P6) builds on these tokens and this shell, so P1 has to land first (plan, "Phases ship in order").

Proposed by the requester (the solution shape; it is designed in the Design stage): port the Graphite and Porcelain tokens and the component classes into `tailwind.css`. Replace `TopBar` with a `Sidebar` plus a per-page `PageBar`. Put the theme switch in the sidebar and store it in `localStorage["dtech-aidlc.theme"]` (G3/D1). Build a `⌘K` palette from data that is already loaded (G4), and a `?` shortcuts dialog.

Open questions for Design:
1. **An existing test forbids storage.** `token_stays_in_the_header` (`crates/web/src/monitor/http.rs:4034`) fails if any file in `crates/web/src/app/` contains `localStorage`, `local_storage`, `sessionStorage` or `session_storage`. D1 allows storage for the theme only. How should that guard be narrowed so that it still proves the token is never stored?
2. **Theme before hydrate.** G3 says to read the stored theme before hydrate, so the page does not flash the wrong theme. Page routes are served with `page_csp(nonce)` (`crates/web/src/monitor/server.rs:52-53`: `script-src 'self' 'nonce-<n>' 'wasm-unsafe-eval'`), and `pages_are_csp_safe` accepts inline scripts that carry that response's nonce. The `CSP` constant (`http.rs:17`) is only the fallback that `secure()` applies when a handler set no CSP (`server.rs:195-199`). Can a pre-hydrate theme read use the existing nonce without changing the CSP? It must also pass the source guards in Q1 and in `app_sources_are_csp_safe`. If it cannot, is a brief flash on first paint acceptable?

## Who
- **Hub owner / tech lead (Mode 2).** Uses Board, Monitor, Extensions and Settings every day. Gets the sidebar, a saved theme, the palette and the shortcuts.
- **Reviewer (Mode 2).** Needs to reach gates and intents quickly. Benefits from the `⌘K` palette and consistent navigation.
- **Developer (Mode 1).** Gets the same shell with Monitor, Extensions and Settings, and no Board (D4).
- The personas come from `docs/brd/00-overview.md`, section 4.
- **Asked by:** the repo owner, who wrote the v4 plan and design. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- Every page route that a mode serves renders inside one left-sidebar shell. The routes are mode-specific and stay as they are today (`page_or_asset`, `crates/web/src/monitor/server.rs:121-128`; test `pages_show_only_their_view`, `server.rs:516-564`):

  | Mode | Page routes served | `/` renders |
  |---|---|---|
  | Mode 1 (repo) | `/`, `/monitor`, `/settings`, `/extensions` | Monitor |
  | Mode 2 (hub) | `/`, `/monitor`, `/settings`, `/board`, `/board/task/:id`, `/board/intent/:id`, `/board/extensions` | Board |

  `/board*` stays 404 in Mode 1 and `/extensions` stays 404 in Mode 2. The v3 top tab bar is gone. Mode 1 has no Board link.
- The sidebar holds the brand, the navigation with icons, the repo switcher and repo list, and the status badges. The repo picker, the mode badge and the connection badge are available in both modes. The GitHub badge is available in Mode 2, as it is today.
- Every page in each mode has a page bar above its body with a breadcrumb and that page's actions.
- The app uses the v4 Graphite (dark, default) and Porcelain (light) token values from `docs/design/tokens.css`, including the added tokens and the component classes the plan lists. Page bodies keep their v3 layout but pick up the new tokens. `tailwind.css` already defines `.card`, `.chip`, `.btn-primary` and `.callout` with v3 meaning (lines 80, 85, 91 and 104; for example v3 `.callout` is always the warn style). Replacing them with the v4 classes may touch page bodies only as far as needed to keep them rendering as before.
- The theme switch is in the sidebar and available on every page. The choice survives a reload. The Monitor-only toggle no longer exists.
- From any page, `⌘K` / `Ctrl+K` opens a keyboard-only palette (Tasks, Intents, Repos, Settings, Actions). The palette navigates and then returns focus to the page.
- `?` opens a dialog that lists the shortcuts, but never while the user is typing in an input. Arrow-key navigation in the Settings tablist still works.
- The CSP, workflow rules, API and CLI behaviour are unchanged.

## Signals of success
One signal for each acceptance criterion in the plan, plus the scope items and the phase gate:

- **AC-P1-01**: Each page route in the Outcome table renders inside the sidebar shell, in the mode that serves it: the 4 Mode 1 routes in Mode 1 and the 7 Mode 2 routes in Mode 2. An SSR test checks the shell markup on each of those 11 mode/route pairs and checks that Mode 1 has no Board link. The 404 checks for routes a mode does not serve (`/board*` in Mode 1, `/extensions` in Mode 2) still pass unchanged.
- **Sidebar content**: an SSR test checks, on the routes each mode serves, that the shell markup has the repo picker, the mode badge and the connection badge in both modes, and the GitHub badge in Mode 2 only (absent in Mode 1). The same test checks that the markup no longer has the v3 top bar (`id="topbar"`).
- **Page bar**: an SSR test checks that each of the 11 mode/route pairs from AC-P1-01 renders a page bar with a breadcrumb. A screenshot in the PR shows a page action placed in the page bar.
- **Tokens and classes present**: a test or a `grep` in the PR shows that `crates/web/style/tailwind.css` defines each of `border-strong`, `subtle`, `accent-2`, `accent-hover`, `accent-ring`, `info`, `info-dim` and `st-plan`/`st-design`/`st-build`/`st-test`/`st-deploy`/`st-maintain` in both the dark and the light theme. Each value must equal the value in `docs/design/tokens.css`. The same check shows that the file defines `.btn`, `.btn-primary`, `.btn-danger`, `.btn-ghost`, `.seg`, `.badge` with its `tokens.css` variants (`.plain`, `.ok`, `.warn`, `.err`, `.info`, `.accent`, `.live`), `.chip`, `.callout` with its variants (`.warn`, `.err`, `.info`, `.accent`), `.card`, `.card-hd`, `.card-ft` and `.kbd`. It also shows that every custom property those shipped classes reference is defined in both themes. In `tokens.css` that includes `accent-fill`, `shadow-1`, `hi`, `card-fill` and `r-sm`/`r-md`/`r-lg`, none of which `tailwind.css` defines today.
- **AC-P1-02**: With `data-theme` unset, the computed `--color-bg` is `#09090b` and `--color-accent` is `#818cf8`. With `data-theme="light"`, they are `#f7f7f8` and `#4f46e5`. A wasm or SSR test reads all four values.
- **AC-P1-03**: The theme choice survives a reload. Toggling writes `localStorage["dtech-aidlc.theme"]` and no other storage key. A test or a recorded manual check shows the key and its value. A test still proves the token is never stored.
- **AC-P1-04**: `⌘K` (macOS) or `Ctrl+K` (Linux/Windows) opens the palette. Esc closes it, Enter navigates to the selected item, and focus returns to the page. A test or a recorded keyboard-only walkthrough shows all four.
- **AC-P1-05**: The `CSP` constant (`crates/web/src/monitor/http.rs:17`) and the `page_csp` format string (`crates/web/src/monitor/server.rs:53`) are unchanged in the PR diff. The existing CSP tests in `server.rs` (`pages_are_csp_safe`, `app_sources_are_csp_safe`, `site_css_is_csp_safe`) and `http.rs` (`assets_are_csp_safe`, `ext_js_served_and_csp_safe`) pass without changes to their assertions.
- **AC-P1-06**: `text`, `muted` and `accent` on `bg` and `surface` meet WCAG AA contrast (4.5:1 for body text) in both themes. The PR includes the contrast table.
- **AC-P1-07**: `?` with nothing focused opens the shortcuts dialog. Typing `?` in an input or textarea does not. Arrow keys in the Settings tablist still move between tabs. A test or a recorded check shows all three.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.
- **Visual check**: the PR has dark and light screenshots of the shell next to the matching `docs/design/pages/*.html` state (plan, "Cross-cutting rules").

## Out of scope
- Page body redesigns. These are the stage rail and stepper (P2), the Board and Needs-you inbox (P3), the Intent page (P4), Monitor (P5), and Extensions, Settings and the Vim editor (P6).
- The Needs-you count in the sidebar and the G1 change to `/api/tasks` (`intents_detail` on the list). Both belong to P3.
- The Vim editor and the `dtech-aidlc.vim` storage key (P6).
- Web fonts. The app uses system fonts only (`style-src 'self'`).
- Mobile layouts below 1024 px.
- Any CSP change. This means no loosening of `script-src`, `style-src` or trusted-types, and no string `style` attributes set from Rust.
- Palette search across artifact contents, a server-side search endpoint, and any CLI counterpart (D2; the palette is a view only).
- Any change to which routes each mode serves. The 404s in the Outcome table stay.
- Open questions: see the two listed under Problem (the storage guard test, and applying the theme before hydrate).
- Note for Design: existing tests tied to the v3 top bar have to be updated or replaced when `TopBar` goes. These are `topbar()` and its uses in `crates/web/src/monitor/http.rs` (lines 2273, 3928, 4190 and 4201), `TOPBAR_RS = include_str!("../app/topbar.rs")` (line 4105, which stops compiling if the file is deleted), and `topbar_pills_render` (`server.rs:568`). The checks they make (badges present, repo picker inside the bar, source guards) should carry over to the sidebar, not be dropped.

# Intent: v4 UI P1: tokens and shell

Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P1: tokens and shell**. Design source: [docs/design/](../../../docs/design/README.md) (`tokens.css` is the token source). Decisions D1 and D4 apply.

## Problem
The web app (`dtech-aidlc-web`, 2.19.0) still has the v3 look and v3 navigation. The plan's "Current state" table records it:

- **v3 look.** `crates/web/style/tailwind.css` keeps v3 values: teal accent `--color-accent: #4fd1c5` on navy `--color-bg: #0f1419` (lines 11, 18), light theme `#f6f8fa` / `#0f7b72` (lines 41, 48). The v4 Graphite (`#09090b`) and Porcelain (`#f7f7f8`) themes, the indigo/violet brand and the stage hues exist only in `docs/design/tokens.css`.
- **Top tab bar.** `crates/web/src/app/topbar.rs` (`TopBar`, lines 85-88) renders Board / Monitor / Extensions / Settings as horizontal tabs. The v4 design puts navigation in a left sidebar with repo switcher, status badges and theme switch (`docs/design/README.md`, "What changes from v3").
- **Theme toggle on one page and not saved.** The only theme control is on Monitor and does not persist: "Dark is the default; the button switches `data-theme` on `<html>` (not saved: no storage)" (`crates/web/src/app/monitor.rs:980`). Every reload and every other page falls back to dark.
- **No global keyboard navigation.** There is no `⌘K` palette and no shortcut help; no keydown handling exists for either in `crates/web/src`.

Every later v4 phase (P2-P6) builds on these tokens and this shell, so P1 must land first (plan, "Phases ship in order").

Proposed by requester (solution shape, recorded here, designed in the Design stage): port Graphite/Porcelain tokens and component classes into `tailwind.css`; replace `TopBar` with a `Sidebar` plus per-page `PageBar`; theme switch in the sidebar stored in `localStorage["dtech-aidlc.theme"]` (G3/D1); `⌘K` palette built from already-loaded data (G4); `?` shortcuts dialog.

Open questions for Design:
1. **Existing test forbids storage.** `token_stays_in_the_header` (`crates/web/src/monitor/http.rs`, around line 4009) fails if any file in `crates/web/src/app/` contains `localStorage` or `local_storage`. D1 allows storage for the theme only. How should that guard be narrowed so it still proves the token is never stored?
2. **Theme before hydrate.** G3 says to read the stored theme before hydrate to avoid a flash of the wrong theme. Under `script-src 'self'` with no inline scripts, how is that done without changing the CSP? If it can't be done, is a brief flash on first paint acceptable?

## Who
- **Hub owner / tech lead (Mode 2).** Uses Board, Monitor, Extensions and Settings daily. Gets the sidebar, persistent theme, palette and shortcuts.
- **Reviewer (Mode 2).** Needs to reach gates and intents quickly. Benefits from the `⌘K` palette and consistent navigation.
- **Developer (Mode 1).** Gets the same shell with Monitor, Extensions and Settings, and no Board (D4).
- Personas from `docs/brd/00-overview.md` section 4.
- **Asked by:** the repo owner, who wrote the v4 plan and design. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- Every route in Mode 1 and Mode 2 renders inside one left-sidebar shell. The v3 top tab bar is gone. Mode 1 shows no Board link.
- The app uses the v4 Graphite (dark, default) and Porcelain (light) token values and component classes from `docs/design/tokens.css`. Page bodies keep their v3 layout but pick up the new tokens.
- The theme switch is in the sidebar and available on every page. The choice survives a reload. The Monitor-only toggle no longer exists.
- From any page, `⌘K` / `Ctrl+K` opens a keyboard-only palette (Tasks, Intents, Repos, Settings, Actions) that navigates and returns focus.
- `?` opens a dialog that lists the shortcuts, but never while the user is typing in an input.
- The CSP, workflow rules, API and CLI behaviour are unchanged.

## Signals of success
One per acceptance criterion in the plan, plus the phase gate:

- **AC-P1-01**: Every route (`/`, `/monitor`, `/settings`, `/extensions`, `/board`, `/board/task/:id`, `/board/intent/:id`, `/board/extensions`) renders inside the sidebar shell in Mode 1 and Mode 2. Mode 1 has no Board link. An SSR test checks the shell markup on each route in both modes and checks that the Board link is absent in Mode 1.
- **AC-P1-02**: With `data-theme` unset, the computed `--color-bg` is `#09090b`. With `data-theme="light"` it is `#f7f7f8`. A wasm or SSR test reads it.
- **AC-P1-03**: The theme choice survives a reload. Toggling writes `localStorage["dtech-aidlc.theme"]` and no other storage key. A test or recorded manual check shows the key and value, and shows that the token is still never stored.
- **AC-P1-04**: `⌘K` (macOS) or `Ctrl+K` (Linux/Windows) opens the palette. Esc closes it, Enter navigates to the selected item, and focus returns to the page. A test or a recorded keyboard-only walkthrough shows all four.
- **AC-P1-05**: The served CSP header is byte-for-byte equal to the current `CSP` constant (`crates/web/src/monitor/http.rs:17`). The existing CSP tests in `server.rs` and `http.rs` pass unchanged.
- **AC-P1-06**: `text`, `muted` and `accent` on `bg` and `surface` meet WCAG AA contrast (4.5:1 for body text) in both themes. The PR includes the contrast table.
- **AC-P1-07**: `?` with nothing focused opens the shortcuts dialog. Typing `?` in an input or textarea does not. A test or recorded check shows both.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.
- **Visual check**: the PR has dark and light screenshots of the shell next to the matching `docs/design/pages/*.html` state (plan, "Cross-cutting rules").

## Out of scope
- Page body redesigns: stage rail and stepper (P2), Board and Needs-you inbox (P3), Intent page (P4), Monitor (P5), Extensions, Settings and Vim editor (P6).
- The Needs-you count in the sidebar and the G1 change to `/api/tasks` (`intents_detail` on the list). Both belong to P3.
- The Vim editor and the `dtech-aidlc.vim` storage key (P6).
- Web fonts. The app uses system fonts only (`style-src 'self'`).
- Mobile layouts below 1024 px.
- Any CSP change: no loosening of `script-src`, `style-src` or trusted-types, and no string `style` attributes set from Rust.
- Palette search across artifact contents, a server-side search endpoint, and any CLI counterpart (D2; the palette is a view only).
- Open questions: see the two listed under Problem (the storage guard test, and applying the theme before hydrate).

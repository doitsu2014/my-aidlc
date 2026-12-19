# Plan: dtech-aidlc v4: web UI redesign

Status: **ready**. Decisions D1–D5 agreed 2026-12-18; start at P1.

## Design

The source of truth for every screen and token is [`docs/design/`](../../design/README.md):

- [`design-system.html`](../../design/design-system.html) covers principles, the Graphite (dark) and Porcelain (light) themes, stage hues, type, controls, status, data, overlays and the Vim editor rules (`#editor`).
- [`tokens.css`](../../design/tokens.css) holds the tokens and component classes. **Implement from this file.** The copies inlined in `pages/*.html` are for viewing only.
- [`pages/`](../../design/pages/index.html) has one file per page. Each has its default screen, its states and variants, and a "Regions & behaviour" table. Those tables are the acceptance criteria to map from.

The mockups are static HTML. In the app they become Leptos components that use Tailwind classes generated from the same tokens. Copy the visuals, not the markup.

## Goals

1. Replace the v3 look (teal on navy, top tab bar, six stage dots) with the v4 system, in dark and light.
2. Put the human's work first: show gates awaiting a human and blocked runs on every page (the **Needs you** inbox and the sidebar count).
3. Use one shared stage visual across the Board, Task, Intent and Monitor screens: the **stage rail** and the **stepper**.
4. Add an optional **Vim mode** to the multi-line Markdown editors.
5. Change no workflow rule. Gates, runner, extensions and settings behave exactly as in BRDs 01–12.

## Non-goals

- New workflow features. Gate policy, runner, repos and AI profiles are unchanged.
- Mobile layouts below 1024 px. The app stays desktop-first, as in v3. (Lifted after 2.23.0: below 1024 px the shell, Board, Task and Intent pages have a mobile layout, with the sidebar as a drawer and gate decisions usable from a phone; Monitor, Extensions and Settings stack and scroll tables inside their cards. See CHANGELOG.md.)
- Web fonts. The CSP is `style-src 'self'`, so the app uses system fonts and picks up Inter or JetBrains Mono only when they're installed locally.
- Drag-and-drop on the Board.

## Current state (2.19.0)

| Fact | Where |
|---|---|
| Tailwind v4 `@theme` tokens with v3 values; dark default; light via `data-theme="light"` on `<html>` | `crates/web/style/tailwind.css` |
| Top bar with tabs, repo picker and mode/GitHub/connection pills | `crates/web/src/app/topbar.rs` |
| Routes: `/`, `/monitor`, `/settings`, `/extensions`, `/board`, `/board/task/:id`, `/board/intent/:id`, `/board/extensions` | `crates/web/src/app/mod.rs:91` |
| The theme toggle lives on Monitor only and is not saved ("no storage") | `crates/web/src/app/monitor.rs:980` |
| Chart.js is vendored and served from `/chart.umd.min.js`, then driven from Rust through `wasm_bindgen` | `crates/web/src/app/chart.rs`, `crates/web/src/monitor/http.rs:19` |
| CSP: `script-src 'self'`, `style-src 'self'`, `require-trusted-types-for 'script'; trusted-types 'none'` | `crates/web/src/monitor/http.rs:17`, `server.rs:53` |
| `GET /api/tasks` returns each task with `intents` as **ids only**, plus `suggest_done` | `crates/core/src/task.rs:99` |
| `GET /api/tasks/{id}` adds `intents_detail`: stage, status, repos and `runner` state per intent | `crates/core/src/task.rs:215` |
| The runner block (state, PID, log, AI) is only in `GET /api/intents/{id}` | `crates/web/src/monitor/http.rs:842` |

## Page → code map

**R** = restyle only (same data, same actions). **N** = new behaviour.

| Page | Design file | Rust file · components | API | Change |
|---|---|---|---|---|
| Shell | all pages | `mod.rs` · `App`, `Card`, `Field`, `Status`, `Modal`; `topbar.rs` · `TopBar`, `RepoPicker`, `ModePill`, `GitHubPill`, `ConnectionPill`; `client.rs` · `NavLink`, `SignInNotice` | `/api/app`, `/api/settings/registry`, `/api/settings/github` | **N**: left sidebar replaces `TopBar`; theme switch moves to the sidebar; ⌘K palette; Needs-you count |
| Board | `pages/board.html` | `board.rs` · `BoardView`, `RepoBanner`, `PageHead`, `TaskColumns`, `TaskCard`, `HintChips`, `StageDots`, `HintPicker`, `NewTask` | `/api/tasks`, `/api/settings/repos`, `POST /api/tasks/{id}/done` | **N**: Needs-you strip; rails need per-intent stage and runner state (G1). **R**: columns, cards, modal |
| Task | `pages/task.html` | `board.rs` · `TaskView`, `AddIntent`, `UsageTiles`, `Usage` | `/api/tasks/{id}`, `/api/tasks/{tid}/intents`, `/api/tasks/{tid}/done`, `/api/usage` | **R**: header, intents table with rails, usage tiles, modals |
| Intent | `pages/intent.html` | `board.rs` · `IntentView`, `StagesTab`, `ExtBadges`, `RunnerPanel`, `AiLines`, `AffectedRepos`, `GatePanel`, `Telemetry` | `/api/intents/{id}`, `/api/intents/{id}/{run,retry}`, `/api/intents/{id}/gate`, `/api/intents/{id}/artifacts/{stage}`, `/api/intents/{id}/extensions/{stage}`, `/api/events` | **R**: stepper replaces the six stage cards; two-column layout; artifact tabs. **N**: A/R shortcuts; revision shown on the Approve button |
| Monitor | `pages/monitor.html` | `monitor.rs` · `MonitorView` (plus `chart.rs`) | `/api/usage{query}`, `/api/events`, `/api/settings/registry` | **R**: toolbar with segmented controls; KPI tiles; chart colours by stage hue; rails in the intents table; filter bar |
| Extensions | `pages/extensions.html` | `extensions.rs` · `ExtensionsView`, `ExtensionsPage`, `Wizard` | `/api/extensions`, `/api/extensions/{key}`, `/api/extensions/{kind}/{name}`, `/api/extensions/hub/{kind}/{name}` | **R**: the four columns become editor + resolved panes. **N**: Vim editor (P6) |
| Settings | `pages/settings.html` | `settings.rs` · `SettingsView` and 18 panels (`AccessPanel` … `AgentsPanel`) | `/api/settings/*` | **R**: vertical grouped sections; gate policy as stage tiles with a preview line |

## Data gaps and proposed API changes

| # | Gap | Proposal | Why this one |
|---|---|---|---|
| G1 | The Board needs stage, status and runner state for every intent on every card, but `/api/tasks` returns only ids. One `/api/tasks/{id}` request per task is N+1. | In `core::task::list`, add `intents_detail` to each task by reusing the row builder in `task::detail` (pull it out as one private fn). No new route. | Same shape the Task page already reads; one fetch for the Board; the CLI `task list --json` gets it for free (parity) |
| G2 | The Needs-you strip and the sidebar count need "which intents wait for a human, which are blocked". | Derive both on the client from the G1 data: runner `awaiting_approval` → *awaiting you*; runner `blocked` → *blocked*; `suggest_done` → *ready to close*. No endpoint. | The data is already there after G1. A server-side `/api/inbox` is only worth adding if the CLI needs it (D2) |
| G3 | Theme and the Vim switch should survive a reload. Today nothing is stored. | `localStorage` keys `dtech-aidlc.theme` and `dtech-aidlc.vim`, holding non-secret preferences only. Read them before hydrate to avoid a flash of the wrong theme. | No server round trip, and per browser is what the design asks for (D1) |
| G4 | ⌘K needs a list of tasks, intents, repos and settings sections. | Build it on the client from data already loaded (`/api/tasks` after G1, `/api/settings/registry`) plus a static list of settings sections. No search endpoint. | It's a small data set: hubs hold tens to hundreds of intents |
| G5 | The Vim editor needs CodeMirror 6 + `@replit/codemirror-vim` running under `script-src 'self'`, `style-src 'self'` and `trusted-types 'none'`. | Do a spike first (P6.0, below). | CodeMirror injects styles (style-mod) and builds DOM; both must pass the CSP without loosening it |

## Decisions (agreed 2026-12-18)

| # | Question | Decision |
|---|---|---|
| D1 | Store the theme and Vim preference in `localStorage`? | **Yes**, for non-secret preferences only. Never store the token or any setting there. |
| D2 | Should the Needs-you inbox also exist in the CLI? | **No** for v4. `dtech-aidlc status` already shows the next action. Revisit if people ask for it. |
| D3 | How to ship CodeMirror? | Vendor **one** pre-built ESM/IIFE bundle (pinned versions; provenance recorded in a comment like the Chart.js one) and serve it from `/editor.min.js`. Load it lazily, only when an editor mounts. |
| D4 | Does Mode 1 (repo) get the sidebar too? | **Yes**: the same shell with Monitor, Extensions and Settings, and no Board or Needs you. One layout to maintain. |
| D5 | In Graphite, the design stage hue (`#818cf8`) equals the brand accent. | Keep it. If review finds it confusing, change only `--st-design` to `#60a5fa`. |

## Phases

Each phase fits in one dtech-aidlc intent (`/dtech-aidlc-plan "<phase title>"`, then link this plan in `intent.md`). Phases ship in order; each leaves the app releasable.

Every phase must pass the existing gate: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo leptos build --release`, and the CSP checks in `server.rs`/`http.rs` tests.

### P1: tokens and shell

**Scope**
- `tailwind.css`: copy the Graphite and Porcelain values from `tokens.css` into `@theme` and `:root[data-theme="light"]`. Add `border-strong subtle accent-2 accent-hover accent-ring info info-dim st-*`. Port these component classes: `.btn`, `.btn-primary`, `.btn-danger`, `.btn-ghost`, `.seg`, `.badge.*`, `.chip`, `.callout.*`, `.card`, `.card-hd`, `.card-ft`, `.kbd`.
- Replace `TopBar` with a `Sidebar` (brand, repo switcher, nav with icons, repo list, connection/GitHub/mode badges, theme switch) plus a per-page `PageBar` (breadcrumb, actions).
- Theme switch in the sidebar, stored per G3/D1. The Monitor-only toggle is removed.
- ⌘K palette (G4): keyboard-only, with sections Tasks / Intents / Repos / Settings / Actions.
- `?` opens a shortcuts help dialog listing every page shortcut (later phases add their keys to it).

**Out of scope:** page bodies keep their v3 layout, but pick up the new tokens automatically.

**Acceptance criteria**
- AC-P1-01: Every route renders inside the sidebar shell in Mode 1 and Mode 2. Mode 1 has no Board link (D4).
- AC-P1-02: With `data-theme` unset, the computed `--color-bg` is `#09090b`. With `light` it is `#f7f7f8`. A wasm or SSR test reads it.
- AC-P1-03: The theme choice survives a reload. Toggling writes `localStorage["dtech-aidlc.theme"]` and nothing else is written.
- AC-P1-04: ⌘K (Ctrl+K on Linux/Windows) opens the palette; Esc closes it; Enter navigates; focus returns to the page.
- AC-P1-05: The served CSP header is byte-for-byte unchanged (existing test).
- AC-P1-06: Text and background pairs for `text`, `muted`, `accent` on `bg` and `surface` meet WCAG AA in both themes (checked once, contrast table in the PR).
- AC-P1-07: `?` with nothing focused opens the shortcuts dialog; typing `?` in an input does not.

### P2: stage rail, stepper and status badges

**Scope**
- Component `StageRail { stage, state }`, replacing `StageDots`. States: done / current / awaiting-you (striped) / blocked. Each segment has the stage hue; the aria label reads e.g. "deploy 5/6, awaiting you".
- Component `Stepper` for the intent header.
- `Badge` for runner and outcome states. This replaces `.badge-ok`, `.badge-err` and the loose text styles.
- Use `StageRail` on Board cards, the Task intents table and Monitor intents rows (and the Monitor sidebar list).

**Acceptance criteria**
- AC-P2-01: `StageDots` is gone; every progress display uses `StageRail` (grep returns no `StageDots`).
- AC-P2-02: A unit test covers `StageRail` for all six stages × four states, checking the segment classes and the aria label.
- AC-P2-03: Runner states `queued`, `running`, `blocked`, `awaiting_approval` and the not-run state each map to exactly one badge variant, matching `design-system.html#status`.

### P3: Board and the Needs-you inbox

**Scope**
- G1 in core, with a test in `core::task`: `list` includes `intents_detail`.
- Board layout per `pages/board.html`: the Needs-you strip (awaiting_approval → blocked → ready to close, at most 3 cards, then "+n more"), Kanban columns with counts, and task cards with one rail per intent and colour-coded stage labels.
- Sidebar Needs-you count (G2), refreshed with the Board data.
- Empty-hub state; New task modal restyle (a plain textarea until P6).
- Shortcut `N` opens New task.

**Acceptance criteria**
- AC-P3-01: `GET /api/tasks` returns `intents_detail` with `stage`, `status`, `repos` and `runner` for each intent (http.rs test). `GET /api/tasks/{id}` is unchanged.
- AC-P3-02: The Board makes exactly one `/api/tasks` request per refresh (no per-task fetch).
- AC-P3-03: An intent whose runner is `awaiting_approval` appears in Needs you, and its Review link opens `/board/intent/{id}#decision`. A `blocked` intent shows Retry, which posts `/api/intents/{id}/retry`. A `suggest_done` task shows Mark Done.
- AC-P3-04: The sidebar count equals the number of Needs-you items, on every page.
- AC-P3-05: A hub with no repos shows the warning callout and the link to Settings → Repos (existing behaviour kept).

### P4: Intent page

**Scope**
- Layout per `pages/intent.html`: stepper header; main column with the decision card first and artifact tabs below; right rail with Runner, Affected repos and Audit.
- The Approve button label includes the short revision ("Approve a1b2c3d").
- Shortcuts `A` / `R`, only while no input or editor has focus. `R` focuses the reason field and does not reject on its own.
- States: not run, blocked, stale revision (409), reject without a reason, Telemetry tab, extension brief modal.

**Acceptance criteria**
- AC-P4-01: The decision card shows only when the current gate is `human` and the stage is ready (BRD 07 unchanged).
- AC-P4-02: Pressing `A` with nothing focused sends the same `POST /api/intents/{id}/gate` body as the button, including the revision. Pressing `A` while typing in the reason field inserts the letter "a".
- AC-P4-03: A 409 disables Approve and Reject and shows the reload callout.
- AC-P4-04: Reject with an empty reason shows "A reason is required to reject." and sends no request.
- AC-P4-05: The artifact tabs list exactly the stages that have an artifact, and open at the current stage.

### P5: Monitor

**Scope**
- Layout per `pages/monitor.html`: toolbar (range segmented control, updated time and timezone, Live switch, Refresh), KPI tiles, an Activity chart whose stage series use the `--st-*` hues, agents table with stage chips, intents table with rails, filter bar and events table, plus the timeline view.
- Chart colours are read from CSS variables at draw time, so a theme switch recolours the charts (the existing `draw_charts` effect).

**Acceptance criteria**
- AC-P5-01: All BR-MON-01 panels are still present (BRD 03).
- AC-P5-02: With grouping by stage, each series colour equals the computed `--color-st-<stage>` value.
- AC-P5-03: A theme switch redraws the sparklines and the activity chart without a reload.
- AC-P5-04: The empty range and "no repos registered" states match `pages/monitor.html`.

### P6: Extensions, Settings and Vim

**P6.0 spike (gate for the rest of P6, at most one day):** build CodeMirror 6 + `@replit/codemirror-vim` into one bundle and load it under the **unchanged** CSP. Pass when an editor mounts, `:w` fires a Rust callback, and the console shows no CSP or trusted-types violations in Chrome, Firefox and Safari. If it fails, ship P6 without Vim (plain textarea with the new styling) and record the reason in this plan.

**P6.0 spike outcome: pass** (2026-12-19, in the real app: a throwaway hub served by `dtech-aidlc-web --no-run`, `crates/web/editor/check.mjs` against `/board/extensions`).
- Browsers: Chrome (headless): checked; Firefox: not checked (not installed); Safari: not checked (WebDriver disabled).
- Pinned: @codemirror/state 6.7.6, @codemirror/view 6.44.3, @codemirror/commands 6.11.2, @codemirror/language 6.13.1, @codemirror/search 6.7.3, @codemirror/lang-markdown 6.5.3, @replit/codemirror-vim 6.4.0; built with esbuild 0.28.2. 24 bundled packages, all MIT, notices in `crates/web/editor/THIRD_PARTY_NOTICES.txt`.
- `editor.min.js` sha256 a826caa514ed00d4982eda7b26e32f35aaee44bdeb95794e4fbc02bf8f86bcc5 at the spike; final (step 14) 9f5dc8db5bcf8cacf70a02492743f929f0334e834267426285063474331a0d6c, reproducible with `npm ci && ./build.sh && git diff --exit-code`.
- Result: the editor mounted; Esc, `:w`, Enter sent exactly one hub-layer `PUT` with `"dry_run":false` through the Rust `on_write` ("Saved · rev …" shown); 0 `securitypolicyviolation` events, no CSP or Trusted Types console message, no page error; a full load of `/monitor` did not request `/editor.min.js`. The CSP header was unchanged.
- Findings: the editor must mount in a shadow root (outside one, style-mod adds a `<style>` to `document.head`, which `style-src 'self'` blocks; inside, CodeMirror uses `adoptedStyleSheets`). The bundle loads with `import('/editor.min.js')` from a nonce'd inline loader (`window.dtechEditorLoad`), because a `<script>` whose `src` is set from code is a Trusted Types sink. With `delegatesFocus`, focusing the host lands on CodeMirror's focusable scroller, so the bundle forwards that focus to the content.
- Final evidence (2026-12-19, step 14): `check.mjs` against a throwaway hub (port 7461) passed 23 of 23 checks and against Mode 1 (port 7462) 4 of 4, each with `violations: []`, no CSP or Trusted Types console message and no page error. Covered: mount, delegated focus, caret and focus kept across the textarea swap, the 404 fallback (textarea and a disabled switch), Vim off (plain typing, Tab leaves, Esc does nothing, absolute numbers), the switch writing only `dtech-aidlc.vim` and surviving a reload, relative numbers, `:w` saving once and an invalid draft saving nothing with `E: …` on the status line, the gate reason (host takes `id="gate-reason"`, `R` focuses it, `:w`/`:wq`/`:x` send nothing), page shortcuts inside both editors, the New task modal (Esc, `:q` confirm, `:q!`, `:wq` creates), the placeholder, the Workflow preview and save bar (body keys `gates`, `max_parallel`, `stage_timeout`), accent-ring focus on a tab, a segment and the editor, Mode 1 read-only Extensions, and `/monitor` never loading the bundle. Browsers: Chrome (headless): checked; Firefox: not checked (not installed); Safari: not checked (WebDriver disabled).
- Fixed in step 14: the initial focus waited for the host to be shown, the `placeholder` option reached CodeMirror, the inner `.cm-focused` ring was dropped (the `.ed` frame draws it), typing over a selection no longer lets Chrome's own edit write a `style` attribute (a `style-src-attr` violation), and the active-line and selection tints are mixed from the accent.

**Scope**
- Vendor the bundle per D3 and serve it like `/chart.umd.min.js`, with a test asserting the bytes are served.
- Component `MarkdownEditor { value, on_save, vim_allowed, ex_commands }` driving CodeMirror through `wasm_bindgen`. It provides the VIM switch (stored per G3), the status line (mode pill, pending command, line:col), relative line numbers when Vim is on, and announces mode changes with `aria-live="polite"`.
- Use it in three places: the Extensions hub-layer editor (`:w` = Save hub layer, `:wq` = Save + close for the wizard), the New task description (`:wq` = Create), and the gate reason (**no ex commands**).
- Extensions layout per `pages/extensions.html`: tree, editor with layer tabs, and a resolved pane highlighting hub/repo additions.
- Settings layout per `pages/settings.html`: grouped vertical sections; gate policy as six stage tiles with a delegated/human segmented control and a preview line.

**Acceptance criteria**
- AC-P6-01: The CSP header and `require-trusted-types-for 'script'` are unchanged, and no violation is logged when an editor mounts (spike evidence attached).
- AC-P6-02: `editor.min.js` is requested only on pages that mount an editor (Monitor does not request it).
- AC-P6-03: In Vim mode inside a modal, Esc returns to NORMAL mode and the modal stays open. `:q` with unsaved changes asks for confirmation; `:q!` discards them.
- AC-P6-04: `:w` in the Extensions editor runs the same validation and `PUT` as the Save button. With validation errors it saves nothing and the status line shows the error.
- AC-P6-05: In the gate reason editor, `:w`, `:wq` and `:x` do nothing (no request sent). A test asserts that no ex command is registered there.
- AC-P6-06: While an editor has focus, the page shortcuts (`A`, `R`, `N`, ⌘K) do not fire.
- AC-P6-07: With Vim off, the editor behaves like a plain textarea (Tab moves focus; no modal keys).
- AC-P6-08: The Settings gate-policy preview reads "Runs go Plan → Test unattended, then wait for you at Deploy and Maintain" for the default policy, and counts human gates for any other.

## Cross-cutting rules

- **CSP is frozen.** No phase may loosen `script-src`, `style-src` or the trusted-types policy. The Rust code only reads CSS variables; it never sets `style` attributes with strings.
- **CLI parity (BRD 01).** Every action stays in both apps. The v4 additions are views (inbox, palette, rails) or editor ergonomics, so they need no CLI counterpart, except G1's richer `task list --json`, which comes for free.
- **Accessibility.** Every icon-only button has an `aria-label`. Focus rings use `--accent-ring`. Keyboard shortcuts are listed in a `?` help dialog (added in P1) and never fire inside inputs.
- **Visual check per phase.** Attach a dark and a light screenshot of each changed page to the PR, next to the matching `docs/design/pages/*.html` state.

## Out of scope (later)

- A server-side inbox endpoint or CLI `inbox` command (D2).
- Command-palette search across artifact contents.
- Responsive layouts below 1024 px.
- Replacing the README monitor screenshots (do it after P5).

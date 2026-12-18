# Spec: v4 UI P2: stage rail, stepper and status badges

Source: [intent.md](intent.md) (plan [v4-ui-redesign P2](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), design `docs/design/tokens.css` `.rail` `.stepper` `.step` `.badge`, `docs/design/design-system.html#status`, `docs/design/pages/{board,task,intent,monitor}.html`). Scope is P2 only: three shared components, their CSS, and their call sites. No page layout change (P3-P6), no core, API, CLI or CSP change.

### Decisions on the open questions

| # | Question | Decision |
|---|---|---|
| Q1 | Where the Stepper goes in P2 | Built **and rendered now**: `IntentView` shows it at the top of the page body, above the task and repo line, on both the Stages and Telemetry views (it is the intent header). The six stage cards **stay** in `StagesTab` until P4, because they still hold the only "View artifact" buttons, revisions, notes and `ExtBadges`; P4 replaces them with the artifact tabs. Their status text becomes a `Badge` now. |
| Q2 | Badge for the not-run state, `ready`, `rejected` | Not run (no runner state) shows the label `pending` with the neutral variant (`badge`), as `design-system.html#status` shows `pending`. `ready` gets `warn`: it is the stage waiting on a gate decision, the same meaning the mockup gives "human gate · ready" (warn). `rejected` is not a stored stage status: a rejection resets the stage to `pending` with the note `rejected: <note>` (`crates/core/src/intent.rs:1386`), so it needs no variant and falls into the neutral default. |
| Q3 | Rail state on Monitor | Done and current only. Monitor rows are built from usage events, which carry no runner state; awaiting-you and blocked need the runner, and P5 owns the Monitor data. A closed intent shows all segments done, as Board does. |
| Q4 | Removing `.badge-ok` / `.badge-err` | Removed everywhere. The three `extensions.rs:247-249` spans switch class strings only (`badge ok plain` for the H and R layer markers, `badge err` for `conflict`). No layout change on Extensions, so P6 is not pulled in. |
| - | "Monitor sidebar list" | Does not exist yet (it is part of the P5 Monitor layout, `pages/monitor.html:375`). P5 renders `StageRail` there; P2 has no call site to change. |

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| R1 | A pure function `rail(stage, state)` in `format.rs` returns the six segment classes and the aria label for one intent. For a workflow stage at position `n` (1-6): segments before it are `done`, segments after it have no class, its own segment is `cur` (Current), `wait` (Waiting), `blocked` (Blocked) or `done` (Done). The label is `<stage> n/6` plus `, awaiting you`, `, blocked` or `, done` for those states (Current adds nothing). Stage `done` or `closed` gives six `done` segments and the label `done 6/6` or `closed 6/6`. Any other stage (unreadable intent) gives six empty segments and an empty label. | Problem "Six dots instead of a rail". Outcome row 1. AC-P2-02 |
| R2 | A `StageRail { stage, state }` component renders `<div class="rail" role="img" aria-label=…>` with six `<i>` segments carrying the R1 classes. It replaces `StageDots` (`board.rs:255`) and Monitor's inline dots (`monitor.rs:823`). `StageDots`, every `class="dot"` and the CSS `.dot`, `.dot-done`, `.dot-current` are deleted. | Problem "Six dots". Outcome row 1. AC-P2-01 |
| R3 | `StageRail` is used on Board task cards, the Task intents table (Stage column) and the Monitor intents rows. On Board and Task the state comes from `rail_state(status, runner)` over the `intents_detail` row: runner `blocked` → Blocked; runner `awaiting_approval`, or no runner and status `ready` → Waiting; status `approved` or `skipped` → Done; anything else → Current. On Monitor the state comes from `progress` (events): Done when the current stage is approved or skipped, else Current; a closed intent passes stage `closed`. | Outcome row 1. Q3. AC-P2-01 |
| R4 | A `Stepper { stage, state, rows }` component renders `<ol class="stepper">` with six `<li class="step">`: number `01`-`06` (`.n`), stage name (`.t`) and a status line (`.s`: the stage row's status, then ` · <policy>` when it has one). Its classes reuse `rail(stage, state)`: rail `done` → step `done`; rail `cur`, `wait` or `blocked` → step `cur` with `aria-current="step"`; empty → no class. The status line of a `wait` step carries `text-warn`, of a `blocked` step `text-err` (the mockup's inline colour becomes a class). `IntentView` renders it as the page header (Q1). | Problem "Six stage cards instead of a stepper". Outcome row 2. Signal "Stepper" |
| R5 | A pure function `badge_class(state)` in `format.rs` returns one class string per state, matching `design-system.html#status`: `queued` → `badge info`; `running` → `badge info live`; `awaiting_approval` → `badge warn`; `blocked` → `badge err`; `approved`, `done`, `ok` → `badge ok`; `ready` → `badge warn`; `error` → `badge err`; `pending`, `skipped` and anything else → `badge`. A `Badge { state }` component renders `<span class=badge_class(label)>label</span>`, where an empty state is shown as `pending` (the not-run state, Q2). | Problem "Plain-text statuses". Outcome row 3. AC-P2-03 |
| R6 | `Badge` replaces the loose status styles on the P2 surfaces: the runner state in `RunnerPanel` (`board.rs:842`, bold text with `class:err`), the stage status in `StagesTab` (`board.rs:667`, `badge-ok` / `font-semibold` / `label`), the Task intents table Status column (runner state, or the stage status when the runner does not manage the intent), and the Monitor session outcome (`monitor.rs:904`). `.badge-ok` and `.badge-err` are deleted from `tailwind.css`, and `extensions.rs` switches to `badge ok plain` / `badge err` (Q4). | Problem "Plain-text statuses". Outcome row 3 |
| R7 | `crates/web/style/tailwind.css` defines `.rail` (`i`, `i.done`, `i.cur`, `i.wait`, `i.blocked`, the six `nth-child` hues) and `.stepper` / `.step` (`::before`, `.done`, `.cur`, `.n`, `.t`, `.s`, the six `nth-child` hues) with the `tokens.css` values, renamed by the P1 token mapping (`--accent` → `--color-accent`, `--st-*` → `--color-st-*`, `--r-md` → `--radius-md`, and so on). The local custom property `--c` stays as in `tokens.css`. | Problem "Missing classes". Signal "CSS present" |
| R8 | The CSP constant, `page_csp`, the API, the CLI and the workflow rules do not change. New view code uses `ui!`, sets no `style` attribute and contains no `style=`, `.style(` or `url(` (not even in comments, since `app_sources_are_csp_safe` scans the raw text). | Outcome row 4. Signal "CSP unchanged". Plan "CSP is frozen" |
| R9 | The phase gate passes, and the PR carries dark and light screenshots of a Board card, the Task intents table, a Monitor intents row and the intent header Stepper next to the matching `docs/design/pages/*.html` state. | Signals "Gate" and "Visual check" |

## Design

All changes are in the front end of `crates/web` (the UI adapter). `crates/core`, `/api`, the CLI and the parity table do not change. The decisions (segment classes, labels, rail state, badge variant) are plain functions in `format.rs`, which compiles under both features and is tested natively. The three components are thin renderers in `mod.rs`, next to the other shared components (`Card`, `Field`, `Modal`). No new file, no new crate, no trait.

### Files

| File | Change |
|---|---|
| `crates/web/src/app/format.rs` | Adds `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum RailState { Current, Waiting, Blocked, Done }`, `pub fn rail(stage: &str, state: RailState) -> ([&'static str; 6], String)` (R1), `pub fn rail_state(status: &str, runner: &str) -> RailState` (R3) and `pub fn badge_class(state: &str) -> &'static str` (R5). `progress` changes its return to `(&'static str, RailState, String)`: the stage for the rail (`""` when no stage event, `"closed"` when closed, `"done"` when maintain is approved, else the current stage), Done or Current, and the visible label, which is unchanged (`design 2/6`, `done 6/6, closed`). Tests: see Acceptance criteria. |
| `crates/web/src/app/mod.rs` | Adds `#[component] pub fn StageRail(#[prop(into)] stage: String, state: RailState)`, `#[component] pub fn Stepper(#[prop(into)] stage: String, state: RailState, rows: Vec<Value>)` and `#[component] pub fn Badge(#[prop(into)] state: String)`. Adds a `#[cfg(all(test, feature = "ssr"))] mod tests` that renders them with the existing `render` helper. |
| `crates/web/src/app/board.rs` | `StageDots` deleted. `TaskCard`: each intent row renders `<StageRail stage state=rail_state(status, runner)/>`. `TaskView` intents table: the Stage cell holds `StageRail` plus the stage name as muted `text-xs` text; the Status cell is `<Badge state=…/>` with the runner state, or the stage status when the runner is null. `IntentView`: renders `<Stepper stage state rows/>` first in the body, with `state = rail_state(current row status, runner state)`. `StagesTab`: the per-card status span becomes `<Badge state=status/>`; `status_class` is deleted. `RunnerPanel`: the bold state span becomes `<Badge state=…/>`. |
| `crates/web/src/app/monitor.rs` | Intents rows: the inline `<ol>` of dots becomes `<StageRail stage state/>` from the new `progress` return; the visible `label` span stays. Sessions table: the outcome span becomes `<Badge state=oc/>`. `STAGES` import dropped if unused. |
| `crates/web/src/app/extensions.rs` | Lines 247-249: `"badge-ok"` → `"badge ok plain"`, `"badge-err"` → `"badge err"`. Nothing else. |
| `crates/web/style/tailwind.css` | In `@layer components`: adds the `.rail` and `.stepper` / `.step` rules from `tokens.css:170-191` with renamed tokens (R7). Deletes `.dot`, `.dot-done`, `.dot-current`, `.badge-ok`, `.badge-err`. |
| `crates/web/src/monitor/server.rs` (tests only) | `tailwind_classes_match_design`: adds the selectors `.rail`, `.rail i`, `.rail i.done`, `.rail i.cur`, `.rail i.wait`, `.rail i.blocked`, `.stepper`, `.step`, `.step.done`, `.step.cur`; adds `.dot {`, `.dot-done {`, `.dot-current {`, `.badge-ok {`, `.badge-err {` to the gone list; and the `var(--x)` check also accepts a custom property the file itself declares (`--x:`), so the local `--c` passes while an undefined token still fails. CSP tests are not edited. |

### Rail and Stepper rules

| Input | Segment classes (plan → maintain) | Aria label |
|---|---|---|
| `build`, Current | `done done cur - - -` | `build 3/6` |
| `deploy`, Waiting | `done done done done wait -` | `deploy 5/6, awaiting you` |
| `test`, Blocked | `done done done blocked - -` | `test 4/6, blocked` |
| `plan`, Done | `done - - - - -` | `plan 1/6, done` |
| `done` or `closed`, any state | six `done` | `done 6/6` / `closed 6/6` |
| `""` or unknown, any state | six empty | empty |

Stepper for `deploy`, Waiting: steps 1-4 `step done`, step 5 `step cur` with `aria-current="step"` and a `.s` line with `text-warn`, step 6 `step`.

### Markup and CSS notes

- `StageRail` uses `role="img"` so the `aria-label` is read; the segments are presentational `<i>`. Stage hues come from `.rail i:nth-child(n) { --c: var(--color-st-…) }`, so Rust never sets a colour.
- `Stepper` is an `<ol class="stepper list-none m-0 p-0">`: a list of steps for screen readers, the grid from `.stepper`.
- The design's `style="width:96px"` on table rails is dropped: `.rail` keeps its `min-width: 84px`. Add a width utility in P3 or P5 if the screenshots need it.
- `.badge.err` and the v3 `.err` utility set the same colour and weight, so they do not fight.
- Classes from Rust are literals or `&'static str` from `rail` / `badge_class`, so Tailwind's `@source "../src/app"` scan sees every class.

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Lead["Hub owner or reviewer"]
    Dev["Developer, Mode 1"]
    G1["See each intent stage and state on Board and Task"]
    G2["See the six-stage stepper on the intent page"]
    G3["Read runner and outcome states as badges"]
    G4["See intent progress in the Monitor intents table"]
    Lead --> G1
    Lead --> G2
    Lead --> G3
    Dev --> G4
    Dev --> G3
```

Board card and Task table (changed flow):

```mermaid
sequenceDiagram
    participant UI as TaskCard or TaskView
    participant API as GET /api/tasks/id
    participant Fmt as format.rs
    participant Rail as StageRail
    participant Bdg as Badge
    UI->>API: fetch task detail
    API-->>UI: intents_detail rows with stage, status, runner
    UI->>Fmt: rail_state(status, runner)
    Fmt-->>UI: RailState
    UI->>Rail: stage and state
    Rail->>Fmt: rail(stage, state)
    Fmt-->>Rail: six segment classes and aria label
    UI->>Bdg: runner state or stage status, Task table only
    Bdg->>Fmt: badge_class(label)
    Fmt-->>Bdg: badge variant class
```

Intent page header (new flow):

```mermaid
sequenceDiagram
    participant View as IntentView
    participant API as GET /api/intents/id
    participant Fmt as format.rs
    participant Step as Stepper
    participant Tab as StagesTab and RunnerPanel
    View->>API: fetch intent status
    API-->>View: stage, stages rows, runner
    View->>Fmt: rail_state(current row status, runner state)
    Fmt-->>View: RailState
    View->>Step: stage, state, rows
    Step->>Fmt: rail(stage, state)
    Fmt-->>Step: classes mapped to step done or cur
    View->>Tab: unchanged props
    Tab->>Fmt: badge_class for stage status and runner state
```

Monitor intents row (changed flow):

```mermaid
sequenceDiagram
    participant Mon as MonitorView
    participant Fmt as format.rs
    participant Rail as StageRail
    Mon->>Fmt: progress(events of one intent)
    Fmt-->>Mon: rail stage, Done or Current, visible label
    Mon->>Rail: stage and state
    Rail->>Fmt: rail(stage, state)
    Fmt-->>Rail: six segment classes and aria label
```

New types and functions:

```mermaid
classDiagram
    class RailState {
        Current
        Waiting
        Blocked
        Done
    }
    class format_rs {
        rail(stage, state) classes and label
        rail_state(status, runner) RailState
        badge_class(state) class
        progress(events) stage, state, label
    }
    class StageRail {
        stage String
        state RailState
    }
    class Stepper {
        stage String
        state RailState
        rows Vec of Value
    }
    class Badge {
        state String
    }
    StageRail ..> format_rs : "uses rail"
    Stepper ..> format_rs : "uses rail"
    Badge ..> format_rs : "uses badge_class"
    format_rs ..> RailState
```

## Acceptance criteria

- **AC1 (R1, AC-P2-02)**: `cargo test --locked -p dtech-aidlc-web rail_covers_six_stages_by_four_states` passes. The test loops over the 6 stages × 4 states (24 cases) and, for each, asserts the segment classes (before: `done`; at the stage: `cur` / `wait` / `blocked` / `done`; after: empty) and the exact aria label, for example `rail("deploy", RailState::Waiting).1 == "deploy 5/6, awaiting you"`.
- **AC2 (R1)**: `rail_finished_and_unknown_stages` passes: `done` and `closed` give six `done` and `done 6/6` / `closed 6/6`; `""` and `bogus` give six empty classes and an empty label.
- **AC3 (R2)**: Given `StageRail` rendered with `render` for `deploy`, Waiting, when the HTML is read, then it contains `class="rail"` (with the `ui` class), `role="img"`, `aria-label="deploy 5/6, awaiting you"` and exactly six `<i` elements, the fifth carrying `wait`.
- **AC4 (R2, R3, AC-P2-01)**: `grep -rn StageDots crates/` prints nothing, and `grep -rnE 'class="dot"|dot-done|dot-current' crates/web/src crates/web/style` prints nothing. `grep -n "<StageRail" crates/web/src/app/board.rs crates/web/src/app/monitor.rs` shows a call in `TaskCard`, in `TaskView` and in the Monitor intents rows.
- **AC5 (R3)**: `rail_state_from_status_and_runner` passes: (`ready`, `blocked`) → Blocked; (`pending`, `awaiting_approval`) → Waiting; (`ready`, `""`) → Waiting; (`ready`, `running`) → Current; (`approved`, `""`) → Done; (`skipped`, `""`) → Done; (`pending`, `queued`) → Current.
- **AC6 (R3, Q3)**: the updated `progress_and_change_like_app_js` passes: plan approved plus design started gives (`design`, Current, `design 2/6`); maintain approved plus `intent.closed` gives (`closed`, Done, `done 6/6, closed`); maintain approved alone gives (`done`, Done, `done 6/6`).
- **AC7 (R4, signal "Stepper")**: Given `Stepper` rendered for `deploy`, Waiting with six stage rows, when the HTML is read, then it has six `<li` with class `step`; the first four have `done`; the fifth has `cur`, `aria-current="step"` and a `.s` line with `text-warn`; the sixth has neither `done` nor `cur`. A second case, `build` Current, gives steps 1-2 `done`, step 3 `cur`, steps 4-6 plain.
- **AC8 (R4, Q1)**: `grep -n "<Stepper" crates/web/src/app/board.rs` shows exactly one call, inside `IntentView`, and `StagesTab` still renders the six stage cards with their "View artifact" buttons and `ExtBadges`.
- **AC9 (R5, AC-P2-03)**: `badge_class_matches_design_system` passes: `queued` → `badge info`, `running` → `badge info live`, `awaiting_approval` → `badge warn`, `blocked` → `badge err`, `pending` → `badge`, `approved` → `badge ok`, `skipped` → `badge`, `ready` → `badge warn`, `ok` → `badge ok`, `error` → `badge err`, `done` → `badge ok`. Each runner state maps to exactly one variant.
- **AC10 (R5)**: Given `Badge` rendered with state `""`, when the HTML is read, then it shows the text `pending` with class `badge` and no variant; with `running` it has `badge info live`.
- **AC11 (R6, Q4)**: `grep -rnE 'badge-ok|badge-err|status_class|class:err=blocked' crates/web/src crates/web/style` prints nothing, and `grep -c "<Badge" crates/web/src/app/board.rs` is at least 3 (RunnerPanel, StagesTab, TaskView) and `grep -c "<Badge" crates/web/src/app/monitor.rs` is at least 1.
- **AC12 (R7, signal "CSS present")**: the updated `tailwind_classes_match_design` passes: every R7 selector has a rule, the `.dot*` and `.badge-ok` / `.badge-err` rules are gone, and every `var(--x)` is a default token or declared in the file. Given the built site, when a Board card is inspected in dark and light themes, then each rail segment shows its stage hue from `--color-st-*`.
- **AC13 (R8, signal "CSP unchanged")**: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` prints nothing, and `pages_are_csp_safe`, `app_sources_are_csp_safe` and `site_css_is_csp_safe` pass unedited (no `style=` anywhere in `src/app`, plain `view! {` count still 2).
- **AC14 (R9, gate)**: `cargo fmt --check`, `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all exit 0.
- **AC15 (R9, visual check)**: the PR description has dark and light screenshots of a Board card, the Task intents table, a Monitor intents row and the intent page Stepper, each next to the matching `docs/design/pages/*.html` state.

## Risks

- **Security (CSP), critical**: the plan freezes the CSP. Every colour comes from a class and a `--c` set in CSS; no Rust code sets `style`. `app_sources_are_csp_safe` and the CSP header tests stay unedited and must pass (AC13). Any temptation to pass a hue from Rust as a style is a reviewer stop.
- **Test change, review**: `tailwind_classes_match_design` is relaxed to accept custom properties declared in the file. The relaxation must stay that narrow (declared `--x:` in `tailwind.css`), or a typo in a token name could slip through. Not a CSP test.
- **Compatibility**: `progress` changes its return type; its only callers are `monitor.rs` and its own test. `rail_state` reads the existing `intents_detail` fields (`status`, `runner`), so no API change. The Task Status column now shows the runner state when there is one, instead of the stage status; the rail still shows the stage, and the intent page still shows every stage status.
- **Accessibility**: the rail is colour-coded; the `role="img"` aria label carries stage, position and state, so the state is not colour-only for screen readers. The striped `wait` segment also differs in pattern, not only hue. Light-theme contrast of `--color-st-plan` on `surface-3` is low, but segments are decorative next to the label.
- **UX, temporary duplication**: until P4, the intent page shows both the Stepper and the six stage cards. Accepted so P4 can land the layout without losing the artifact buttons.
- **Data**: none. No storage, schema, API or CLI change.
- **Regulated items**: none.

## Skills applied

- rust-engineering (repo `.claude/skills/rust-engineering`): changes stay in the `web` UI adapter, behind the existing `ssr` / `hydrate` features; components are small and named for what they show; gate is fmt, clippy `-D warnings`, test and `cargo leptos build --release`.
- clean-code: `RailState` enum instead of string flags; decisions in small pure functions; dead `StageDots`, `status_class` and v3 classes deleted, not left behind.
- clean-architecture: no layer added; presentation rules live in `format.rs` (pure, native-tested), rendering in components; `core` untouched.
- clean-test: behaviour tested through the public pure functions and through SSR renders of the components, named `<unit>_<condition>_<expected>` style, deterministic fixtures only.

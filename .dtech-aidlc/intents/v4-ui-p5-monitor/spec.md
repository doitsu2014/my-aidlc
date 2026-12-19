# Spec: v4 UI P5: Monitor

Source: [intent.md](intent.md) (plan [v4-ui-redesign P5](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), design [pages/monitor.html](../../../docs/design/pages/monitor.html) "Regions & behaviour" and "States & variants", requirements [BRD 03](../../../docs/brd/03-monitor.md) BR-MON-01..07). Parent: `v4-ui-p3-board-and-the-needs-you-inbox`. P2's `StageRail`, `Badge`, `format::progress`, `format::rail` and `format::change` are reused unchanged. Scope: the `/monitor` view, one sidebar section, one small shared component, one CSS rule set and two pure helpers. No core, API, CLI, CSP, telemetry or workflow change.

### Decisions on the open questions

| # | Question | Decision |
|---|---|---|
| Q1 | Where the Sessions panel goes | **Kept as its own card, last on the page, after Events.** It gets the v4 card header: "Sessions", a muted hint "latest snapshot per session, main transcript", and the existing `#sessions-q` search. Columns, search and the hide-when-empty rule do not change. It goes last because the design ties Intents to Events ("Click a row to filter events"), so those two stay next to each other. Sessions is a secondary token-audit view that no other panel drives. |
| Q2 | Rail state on Monitor | **Keep P2's rule: done or current only, in both modes.** Monitor reads neither `sidebar::Tasks` nor `rail_state`. Three reasons. (1) The rail's stage comes from telemetry, which refreshes every 5 s, while `/api/tasks` refreshes only on navigation. Combining them can put a `blocked` segment on a stage the events no longer show as current. (2) Only the hub root's intents can be matched in `/api/tasks`. Under All repos one table would then mix two rail meanings. (3) Repo mode has no source at all. The design's `blocked` rail is illustrative. Errors are already visible as the `has-error` row and the red Errors cell. BR-MON-06 is not changed by P5 (see Risks). |
| Q3 | Sidebar intents list | **Contents:** the intents of the Monitor's own intents table (attributed intents only, never `(unattributed)` or `(shared)`). Each row shows the id, the event count in the range and a `StageRail` built from the same `(stage, state)` as the table row. **Order:** newest last event in the range first. Ties sort by key, ascending. **Count:** at most 8 (`SIDE_MAX`), with no "more" link, because the table lists all of them. **Filters:** the list follows the range and the Repo filter, because it is derived from the same `Model`. Under All repos the key is `repo/id`, and the row's `title` is the repo. **Click:** the same as an intents-table row click: it sets the picked intent, which filters Events and opens the Timeline. The picked row has `aria-current="true"`. It never navigates. In a hub, the Board link stays on the table's id cell (BR-MON-05). **Data, no new API:** a context `sidebar::MonitorIntents { rows, trace }` is provided by `App`. `MonitorView` writes `rows` and owns `trace` (the picked intent). The sidebar renders the rows and writes `trace` on click. `MonitorView` clears both on unmount, so the section shows only on `/monitor`. |
| Q4 | Agents-table stage chip for rows without a stage | A new `StageChip { stage }` component. The six known stages render the `.stage` chip. An empty stage renders a muted `—` with no chip. That covers the "(no agent)" row, which `compute` already gives an empty stage. Any other non-empty stage renders as plain muted text, so nothing is lost and no colourless chip appears. The Agent cell of that row reads `(no agent)` in muted text, as in the design. |
| T | Test harness for AC-P5-02/03 | The repo has **no browser or wasm test harness**: no `wasm-bindgen-test` in `crates/web/Cargo.toml` and no Playwright. Adding one, with a headless browser in CI, is out of proportion for two checks. So: (a) **unit tests** cover the colour choice: the pure `format::series_var` picks the CSS variable, and a `compute` test proves Tokens never uses stage hues. (b) The **Test stage runs a headless-Chrome script** against a live server, as P4 did (`check.mjs` over the DevTools protocol). It compares `Chart.getChart(<canvas>).data.datasets[i].borderColor` with `getComputedStyle(document.documentElement).getPropertyValue(<var>)` in both themes, and counts `/api/events` and `/api/usage` requests around a theme switch. (c) The PR carries **screenshots**. A script over the DevTools protocol is not subject to the page CSP. |
| D | Breadcrumb "Monitor / id ✕ clear" in the design | `PageBar`'s parent crumb is static, so the picked intent and its "✕ clear" button go in the **Timeline card header** instead, and `PageBar` is not changed. The behaviour is the same (see and clear the selection). This is a small visual difference from the design, for acceptance at the gate. |

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| R1 | **Every BR-MON-01 panel is kept and mapped to one element** on `/monitor` in both modes:<br>- tiles → `#tiles`, four cards: Sessions, Agent time, Tokens, Errors, with canvases `spark-sessions`, `spark-ms`, `spark-tokens`, `spark-errors`<br>- Activity chart → canvas `#chart`<br>- agents and models → `table#agents`<br>- sessions → `section#sessions` with `#sessions-q`<br>- intents → `table#intents`<br>- events with filters → `section#events` with `#trace`, `#f-outcome`, `#f-event`, `#f-agent`, `#f-text`, `#f-clear` and `#count` "Showing n of m events"<br>- timeline → `section#timeline`<br>- auto refresh → `#auto` Live switch (5 s)<br>- theme → the sidebar `ThemeSwitch` (`#theme-dark`, `#theme-light`)<br>- timezone → `#updated` "Updated hh:mm · UTC±n"<br>- the 5000-event cap → `#cap`<br>Columns that the design omits but v3 had are kept: agents "Time (ms)", intents "Cache write", events "Via", timeline via. | Outcome 2. AC-P5-01. BR-MON-01 |
| R2 | **Toolbar in the `PageBar`** (its `children`, after "Jump to…"): the range `.seg` (7d, 30d, 90d, All; 30d by default; `toggles()` now renders `class="seg"`), `<span id="updated" role="status">` from a new pure `format::updated_label(ms, offset_min) -> String` ("Updated 15:55 · UTC+7"; minutes only when non-zero: "UTC+5:30", "UTC-3:30", "UTC+0"), the Live switch `<button id="auto" type="button" role="switch" class="switch" class:on aria-checked aria-label="Live (refresh every 5 s)">` followed by a muted "Live", and `#refresh` (`btn`, "↻ Refresh"). Load errors go to `PageBar`'s `msg` (the existing `Status`). The cap warning is `<p id="cap" class="callout warn" hidden=…>` "Latest 5000 events only, older data may be missing." at the top of the body, shown when `events.len() == LIMIT`. `format::tz_label`, the `tz` signal and the separate `#tz` and `#msg` spans are removed. The range keeps applying to every panel. | Outcome 1. Problem "Toolbar". BR-MON-01 (auto refresh, timezone) |
| R3 | **KPI tiles**: four v4 cards. Each has a label, the value (full value as `title`), the change from `format::change` (Errors inverted, unchanged) and a sparkline. Sparkline colours come from `--color-accent` (Sessions), `--color-info` (Agent time), `--color-st-plan` (Tokens) and `--color-err` (Errors), as `pages/monitor.html` draws them. All four are read with `css_var` at draw time. | Outcome 1, 3. AC-P5-03 |
| R4 | **Activity stage hues.** A pure `format::series_var(by_stage: bool, index: usize, top: usize, name: &str) -> String`. When `index >= top` it returns `--color-series-other`. When `by_stage` and `name` is in `STAGES` it returns `--color-st-<name>`. Otherwise it returns `--color-series-<index + 1>`. `Model` gains `by_stage: bool`, which `compute` sets to `metric == "ms" && group == "stage"`. So Tokens (series per session) never uses stage hues, even when the `group` signal still holds `stage`. `draw_charts` uses `css_var(&series_var(m.by_stage, si, m.top, &name))`. The Group-by and Metric groups are `.seg`. With Tokens, the Group-by buttons stay disabled (unchanged). | Outcome 3. AC-P5-02 |
| R5 | **Theme redraw without refetch.** `draw_charts` keeps tracking `ThemeSignal` and `model`, and reads every colour (series, sparklines, text, muted, border, surface) with `css_var` inside the effect. A theme switch redraws the four sparklines and the Activity chart with the new theme's computed values. It makes no `/api/events` or `/api/usage` request and does not reload the page. | Outcome 3. AC-P5-03 |
| R6 | **`StageChip`** (`app/mod.rs`, Q4): `stage ∈ STAGES` → `<span class="stage" data-stage=stage>{stage}</span>`. `""` → `<span class="text-subtle">—</span>`. Anything else → `<span class="text-muted">{stage}</span>`. The hue comes from CSS (`.stage[data-stage]`), never from Rust. `board.rs` (inbox card, `board.rs:236`) uses it instead of its inline chip markup. | Outcome 1. Problem "Panels". Plan reuse rule |
| R7 | **Agents and models**: the v4 card (`card-hd` "Agents and models"). Columns: Stage (`StageChip`), Agent (`(no agent)` muted when there is none), Model (mono, muted), Events, Errors (`err` class when > 0) and Time (ms). The row data and order from `compute` are unchanged. | Outcome 1. Q4 |
| R8 | **Intents table**: the v4 card. The header is "Intents" with a muted hint "Click a row to filter events · progress and tokens are all-time". Columns are unchanged (`intent_columns`: 10 under All repos). `IntentRow` gains `stage: &'static str`, `state: RailState` and `label: String`, which `compute` fills once with `format::progress`. The row renders `<StageRail stage state/>` plus the label from these fields, so the sidebar (R11) uses the same values. A row click sets the picked intent. The hub `NavLink` to `/board/intent/{id}` is unchanged (BR-MON-05). Owner rows are unchanged. | Outcome 1. Problem "Panels". BR-MON-05 |
| R9 | **Events card with the filter bar in its header** (`card-hd`): the selects `#trace`, `#f-outcome`, `#f-event` and `#f-agent`, each with an `aria-label` (Intent, Outcome, Event, Agent) and a first option "Intent: all" (and so on); the search `#f-text`; `#f-clear` "Clear" (resets the four filters, the search and the picked intent); and `#count` "Showing n of m events". In the table (`event_columns`, unchanged): Stage → `StageChip`, Outcome → `Badge` (empty cell when the outcome is empty), Time and Model in mono muted, and `has-error` rows. Still the newest 1000. | Outcome 1. AC-P5-01. BR-MON-01 |
| R10 | **Timeline**: when an intent is picked, `section#timeline` is the **first card of the page body** (the design's "Intent selected" state). Its header has "Timeline", the intent id in bold, "n events · k errors" (muted) and `#timeline-clear` "✕ clear" (ghost, small), which clears the picked intent (decision D). Each run of one span is a group. The group header is a `StageChip` of the span name (the text "(no stage)" when it has none), then a muted "hh:mm · length d". Each group has a table with: time, gap, event, agent, model, via, outcome `Badge`, ms. The `compute` logic is unchanged. Only the render changes: a head row starts a group. | Outcome 1. BR-MON-01 (timeline) |
| R11 | **Sidebar intents list** (Q3). `sidebar.rs` adds `pub struct SideIntent { key, id, repo, count, stage: &'static str, state: RailState }` and `#[derive(Clone, Copy)] pub struct MonitorIntents { pub rows: RwSignal<Vec<SideIntent>>, pub trace: RwSignal<String> }`, which `App` provides. `monitor.rs` adds a pure `fn side_intents(intents: &[IntentRow]) -> Vec<SideIntent>`: newest `last` first (by `parse_ts`), ties by key, at most `SIDE_MAX = 8`. One `Effect` writes `rows` from the model. `on_cleanup` clears `rows` and `trace`. `Filters.trace` moves to `MonitorIntents.trace` (one source of truth, no sync effects). `compute`'s `Inputs` gains `trace: &str`. The stale-selection effect clears `trace`. A new `MonitorIntentsList` component in `Sidebar` sits after the Screens nav. With no rows it renders nothing. Otherwise it renders a `side-sec` heading "Intents" and `<nav aria-label="Intents">`, with one `<button type="button" class="side-item" aria-current=…>` per row: the id (truncated, `title` = repo under All repos), the count (subtle, right-aligned) and `<StageRail stage state/>`. A click does `trace.set(key)`. | Outcome 1. Problem "Sidebar intents list". P2 deferral |
| R12 | **Rail state on Monitor** (Q2): done or current only. `monitor.rs` and `MonitorIntentsList` take `(stage, state)` only from `format::progress`. Neither reads `sidebar::Tasks` or calls `format::rail_state`. | Intent "Out of scope" (runner-derived rails). P2 Q3 |
| R13 | **Empty states.** *Empty range* (`chart_empty`: events exist but none are in the range): the Activity card hides the canvas wrapper and shows `#range-empty`, centred: "No events in this range" (`h2`), "Nothing ran in the last {n} days." (muted, `n` = 7, 30 or 90) and `#show-all` "Show All" (`btn`), which sets the range to All. *No repos* (the registry has no roots): the dashboard wrapper is `hidden`, and `#no-repos` (a card, centred) shows "No repos registered", "Run this in a repo to start collecting telemetry:" and `<code class="chip">dtech-aidlc install</code>`. `NOREPOS` is removed. Both use the `hidden` attribute, so the server render contains both, hidden. | Outcome 4. AC-P5-04 |
| R14 | **No API, CLI, CSP or inline-style change.** `crates/web/style/tailwind.css` adds `.switch`, `.switch::after`, `.switch.on` and `.switch.on::after` (from `pages/monitor.html:142-145`, with tokens renamed to `--color-surface-3`, `--color-border-strong`, `--color-muted`, `--color-accent` and `--color-on-accent`). Everything else uses existing classes (`.seg`, `.card`, `.card-hd`, `.stage`, `.badge`, `.rail`, `.chip`, `.callout`, `.side-sec`, `.side-item`, `.has-error`, `.chg-*`) and Tailwind utilities. Rust sets no `style` attribute. Chart.js colours come only from CSS variables. `CSP`, `page_csp`, the routes in `monitor/http.rs`, `crates/core` and `crates/cli` are unchanged. | Outcome 5. Plan cross-cutting rules |
| R15 | **Gate and visual check.** `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` pass. The PR has dark and light screenshots of four states, each next to the matching `pages/monitor.html` state: default, intent selected with timeline, empty range, and no repos registered. | Signals of success |

## Design

### Files

| File | Change |
|---|---|
| `crates/web/src/app/format.rs` | Adds `series_var` (R4) and `updated_label` (R2). Deletes `tz_label` and its test (its only caller goes). Unit tests in the existing `tests` module. |
| `crates/web/src/app/monitor.rs` | `Filters` loses `trace`. `Inputs` gains `trace`. `Model` gains `by_stage`. `IntentRow` gains `stage`, `state`, `label` (R8). New `side_intents` and `SIDE_MAX` (R11). `MonitorView`: toolbar in the `PageBar` (R2), `updated`/`no_repos` signals and a `capped` memo, `msg` passed to `PageBar`, body order `#cap`, `#timeline`, `#tiles`, Activity + Agents, Intents, Events, Sessions (R1, R10), empty states (R13), rows/trace via `MonitorIntents` (R11). `toggles()` uses `class="seg"`. `draw_charts`: the sparkline vars (R3) and `series_var` (R4). Removes `NOREPOS` and the `tz` signal. New `#[cfg(all(test, feature = "ssr"))] mod tests` for `compute` and `side_intents`. These strings stay, because http tests grep them: `"/api/usage{query}"`, `intent_columns(&repo.get())`, `event_columns(&repo.get())`, `hub_root.as_deref() == Some(row_repo.as_str())`, `<NavLink href=format!("/board/intent/{id}")>`. |
| `crates/web/src/app/sidebar.rs` | `SideIntent`, `MonitorIntents`, the `MonitorIntentsList` component, rendered in `Sidebar` after the Screens nav (R11). An SSR test. |
| `crates/web/src/app/mod.rs` | `App` provides `sidebar::MonitorIntents`. New `StageChip` component (R6) and its SSR test. |
| `crates/web/src/app/board.rs` | `board.rs:236`: the inbox chip uses `<StageChip stage/>` (R6). No other change. |
| `crates/web/style/tailwind.css` | `.switch` rules (R14). |
| `crates/web/src/monitor/server.rs` (tests only) | `tailwind_classes_match_design` adds `.switch` to its selector list. The CSP tests are not edited. |
| `crates/web/src/monitor/http.rs` (tests only) | A new test, `monitor_page_has_every_br_mon_01_panel` (AC1), and the SSR checks of AC3, AC14 and AC15. Existing tests are not edited. |
| Not changed | `/api/*` handlers and routes, `CSP`, `page_csp`, `crates/core`, `crates/cli` (`dtech-aidlc monitor`, BR-MON-07), `chart.rs`, `theme.rs`, `format::progress`, `rail`, `rail_state`, `badge_class`, `change`, `StageRail`, `Badge`, `PageBar`. |

### Interfaces

```rust
// format.rs
pub fn series_var(by_stage: bool, index: usize, top: usize, name: &str) -> String;
pub fn updated_label(ms: f64, offset_min: i32) -> String; // "Updated 15:55 · UTC+7"

// sidebar.rs
#[derive(Clone, PartialEq)]
pub struct SideIntent { pub key: String, pub id: String, pub repo: String, pub count: usize,
                        pub stage: &'static str, pub state: RailState }
#[derive(Clone, Copy)]
pub struct MonitorIntents { pub rows: RwSignal<Vec<SideIntent>>, pub trace: RwSignal<String> }

// mod.rs
#[component] pub fn StageChip(#[prop(into)] stage: String) -> impl IntoView;

// monitor.rs (private)
const SIDE_MAX: usize = 8;
fn side_intents(intents: &[IntentRow]) -> Vec<SideIntent>;
```

### Page body order

`#cap` (hidden unless capped) → `#timeline` (hidden unless picked) → `#tiles` → grid [Activity | Agents and models] → Intents → Events (filter bar in its header) → Sessions. When `no_repos` is true, `#no-repos` is shown instead of all of these. The toolbar stays.

### Data

Read-only, as before: `/api/settings/registry`, `/api/events?limit=5000[&root=]`, `/api/usage[?root=]`. No new request. The sidebar list reuses the Monitor's loaded data. The theme switch triggers no fetch.

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Dev["Developer, Mode 1"]
    Owner["Hub owner, Mode 2"]
    G1["Read KPIs and activity by stage"]
    G2["Find one intent's events and timeline"]
    G3["Switch theme, charts recolour"]
    G4["Recover from an empty range"]
    G5["Register a first repo"]
    G6["Open the intent on the Board"]
    Dev --> G1
    Dev --> G2
    Dev --> G3
    Dev --> G4
    Dev --> G5
    Owner --> G1
    Owner --> G2
    Owner --> G3
    Owner --> G6
```

Load, compute and draw (changed: toolbar text, side rows, colour vars):

```mermaid
sequenceDiagram
    participant MV as "MonitorView"
    participant API as "Server api"
    participant M as "Memo compute"
    participant DC as "draw_charts"
    participant MI as "MonitorIntents"
    participant SB as "MonitorIntentsList"
    MV->>API: "GET /api/settings/registry"
    API-->>MV: "roots, empty sets no_repos"
    MV->>API: "GET /api/events?limit=5000 and root"
    MV->>API: "GET /api/usage and root"
    API-->>MV: "events and usage rows"
    MV->>MV: "updated = updated_label(now, offset)"
    M->>M: "compute with range, repo, trace, metric, group"
    M-->>DC: "Model with by_stage, main, sparks"
    DC->>DC: "css_var(series_var(by_stage, si, top, name))"
    DC->>DC: "Chart.js draw on canvas chart and sparks"
    M-->>MV: "Model intents"
    MV->>MI: "rows.set(side_intents(intents))"
    MI-->>SB: "render id, count, StageRail"
```

Theme switch (no refetch):

```mermaid
sequenceDiagram
    actor U as "User"
    participant TS as "ThemeSwitch"
    participant TH as "theme apply"
    participant DC as "draw_charts effect"
    participant CJ as "Chart.js"
    U->>TS: "click Light"
    TS->>TH: "apply(Light)"
    TH->>TH: "set data-theme on html, then ThemeSignal"
    TH-->>DC: "ThemeSignal changed"
    DC->>DC: "css_var reads new computed colours"
    DC->>CJ: "destroy and redraw 4 sparklines and Activity"
    Note over DC,CJ: "No api events or usage request, no reload"
```

Picking an intent from the sidebar or the intents table:

```mermaid
sequenceDiagram
    actor U as "User"
    participant SB as "MonitorIntentsList"
    participant IT as "Intents table row"
    participant MI as "MonitorIntents trace"
    participant MV as "MonitorView"
    U->>SB: "click row key"
    SB->>MI: "trace.set(key)"
    U->>IT: "or click row"
    IT->>MI: "trace.set(key)"
    MI-->>MV: "Memo recomputes"
    MV->>MV: "Timeline first card, Events filtered, trace select shows key"
    MI-->>SB: "aria-current on the picked row"
    U->>MV: "click clear or Clear"
    MV->>MI: "trace.set(empty)"
```

Shared state added by this change:

```mermaid
classDiagram
    class MonitorIntents {
        +RwSignal rows
        +RwSignal trace
    }
    class SideIntent {
        +String key
        +String id
        +String repo
        +usize count
        +str stage
        +RailState state
    }
    class IntentRow {
        +String key
        +usize count
        +str stage
        +RailState state
        +String label
    }
    class Model {
        +bool by_stage
        +Vec intents
    }
    Model "1" --> "many" IntentRow
    IntentRow ..> SideIntent : "side_intents"
    MonitorIntents "1" --> "many" SideIntent
```

## Acceptance criteria

The SSR checks run in `cargo test --locked --workspace`. "Browser" items are run by the Test stage in headless Chrome over the DevTools protocol, against a live server with fixture telemetry (decision T), in dark and light, at 1440 px.

- **AC1 (R1, AC-P5-01)**: The new test `monitor_page_has_every_br_mon_01_panel` (`monitor/http.rs`) requests `GET /monitor` in Mode 1 and in a hub. Each page contains every id listed in R1 (`tiles`, `spark-sessions`, `spark-ms`, `spark-tokens`, `spark-errors`, `chart`, `agents`, `sessions`, `sessions-q`, `intents`, `events`, `trace`, `f-outcome`, `f-event`, `f-agent`, `f-text`, `f-clear`, `count`, `timeline`, `auto`, `theme-dark`, `theme-light`, `updated`, `cap`), and `#tiles` holds the four labels Sessions, Agent time, Tokens and Errors. Browser: each element is present and works (each is exercised by AC3-AC13). The PR checklist maps each BR-MON-01 item to its id.
- **AC2 (R2)**: The unit test `updated_label_formats_local_time_and_offset` gives `updated_label(<2026-01-01T08:55:00Z in ms>, 420)` == `"Updated 15:55 · UTC+7"`. Offsets `330` → ends with `"UTC+5:30"`, `-210` → `"UTC-3:30"`, `0` → `"UTC+0"`. `grep -rn "tz_label\|NOREPOS\|Auto-refresh (5 s)" crates/web/src` prints nothing.
- **AC3 (R2)**: SSR (`monitor_toolbar_is_seg_switch_and_refresh`). Inside `id="pagebar"` the page has a `class="seg" role="group" aria-label="Range"` with the buttons 7d, 30d, 90d and All, and only 30d has `aria-pressed="true"`. It has `id="auto"` with `role="switch"`, `aria-checked="true"` and a class containing `switch` and `on`, then `id="updated"` and `id="refresh"`. `#cap` is rendered `hidden` with "Latest 5000 events only, older data may be missing.". Browser: with Live on, `/api/events` is requested about every 5 s. After clicking `#auto`, `aria-checked="false"` and no `/api/events` request is made for 12 s. `#refresh` then makes exactly one. `#updated` matches `^Updated \d\d:\d\d · UTC[+-]\d+(:\d\d)?$`.
- **AC4 (R3)**: Browser, in dark and in light: `Chart.getChart('spark-sessions' | 'spark-ms' | 'spark-tokens' | 'spark-errors').data.datasets[0].borderColor` equals the computed `--color-accent`, `--color-info`, `--color-st-plan` and `--color-err`. The existing `change` tests pass unchanged (Errors inverted).
- **AC5 (R4, AC-P5-02)**: Unit tests in `format.rs`. `series_var(true, i, 8, STAGES[i])` == `--color-st-<STAGES[i]>` for all six stages. `series_var(true, 8, 8, "Other")` == `--color-series-other`. `series_var(false, 0, 8, "plan")` == `--color-series-1`. `series_var(false, 7, 7, "x")` == `--color-series-other`. A `monitor.rs` test, `compute_by_stage_only_for_agent_time`: `metric "ms", group "stage"` → `by_stage == true` and every series name is in `STAGES` or is `Other`; `metric "tokens", group "stage"` → `by_stage == false`. Browser, dark and light: with Stage and Agent time, every dataset `d` of `Chart.getChart('chart')` has `d.borderColor` == the computed `--color-st-<d.label>` (`--color-series-other` for `Other`). After clicking Tokens, the Agent and Stage buttons of the Group-by `.seg` are `disabled`.
- **AC6 (R5, AC-P5-03)**: Browser. Turn Live off and wait 6 s, then read the `performance` resource entries for `/api/events` and `/api/usage` (count N) and set `window.__mark = 1`. Click `#theme-light`. Within 1 s, the five charts' colours (AC4 and AC5 values) equal the light computed values and differ from the dark ones for the `--color-st-*`, `--color-accent` and `--color-err` series. The entry count is still N, and `window.__mark === 1` (no reload). Clicking `#theme-dark` gives the same result in reverse.
- **AC7 (R6, Q4)**: The SSR test `stage_chip_renders_known_empty_and_other` (`mod.rs`) renders `<StageChip stage="build"/>` → contains `class="stage" data-stage="build"` and `>build<`. `""` → contains `—` and no `class="stage"`. `"review"` → contains `review` and no `class="stage"`. `grep -n 'class="stage"' crates/web/src/app/*.rs` matches only `mod.rs`.
- **AC8 (R7)**: The `monitor.rs` test `compute_agent_without_name_has_empty_stage_and_sorts_last`. Given ops events `{agent:"builder", stage:"build"}` and `{stage:"build"}` with no agent, the agents rows are `["build","builder",…]` then `["", "(no agent)", …]`. Browser: the agents table shows stage chips, a muted `—` and `(no agent)` for that row, and the Errors cells above 0 carry the class `err`.
- **AC9 (R8)**: The existing tests `intents_table_shows_usage` (10 header cells), `repo_column_only_under_all_repos` and the `MONITOR_RS` source checks for the hub `NavLink` pass unedited. Browser: clicking an intents row sets `#trace` to its key, shows `#timeline` and makes `#count`'s n equal that intent's events in range. In a hub, the id cell of a hub-root row links to `/board/intent/<id>`.
- **AC10 (R9)**: SSR: the selects carry `aria-label` Intent, Outcome, Event and Agent, `#f-clear` reads "Clear", and `#count` reads "Showing 0 of 0 events". Browser: the events Stage cells are `.stage` chips, and Outcome cells are `.badge ok` or `.badge err`. Outcome error plus a search term lowers the count. `#f-clear` resets the four selects, the search and the picked intent (the timeline hides).
- **AC11 (R10)**: Browser: after picking an intent, `#timeline` is the first `section` of the page body (after the hidden `#cap`). It shows the id, `"<n> events · <k> errors"` matching that intent's rows, and one `.stage` chip per span group. `#timeline-clear` hides it and sets `#trace` to all.
- **AC12 (R1, R10, Q1)**: SSR: `section#sessions` exists after `section#events` in page order (byte index) and contains `#sessions-q` and the header "Sessions". Browser: with session usage in range, typing part of a session id into `#sessions-q` leaves only the matching rows.
- **AC13 (R11, Q3)**: Unit tests in `monitor.rs`. `side_intents_newest_first_capped_at_eight`: 10 intents with distinct `last` → 8 rows, newest first. `side_intents_rail_matches_intents_row`: for each row, `(stage, state)` equals the `IntentRow` with the same key. The SSR test in `sidebar.rs`, `monitor_intents_list_renders_id_count_rail_and_current`, provides `MonitorIntents` with one row `{id "a", count 3, stage "build", Current}` and `trace "a"`. It renders "Intents", `>a<`, `>3<`, `aria-label="build 3/6"` and `aria-current="true"`. With no rows it renders no "Intents" heading. Browser: on `/monitor`, the sidebar rows (at most 8) match the newest intents of the table. Each row's rail `aria-label` equals the table row's rail. Clicking a row sets `#trace` to its key and shows `#timeline`. Choosing 7d drops intents with no event in 7 days. Choosing one repo in the switcher shows only that repo's intents. On `/settings` the sidebar has no "Intents" section.
- **AC14 (R12, Q2)**: `grep -nE "Tasks|rail_state" crates/web/src/app/monitor.rs` prints nothing, and `MonitorIntentsList` does not read `Tasks`. Browser, in both modes: `document.querySelectorAll('#view-monitor .rail i.wait, #view-monitor .rail i.blocked, nav[aria-label="Intents"] .rail i.wait, nav[aria-label="Intents"] .rail i.blocked').length === 0`.
- **AC15 (R13, AC-P5-04)**: SSR: the page contains `#range-empty` with "No events in this range" and `#show-all` "Show All", and `#no-repos` with "No repos registered", "Run this in a repo to start collecting telemetry:" and `<code class="chip">dtech-aidlc install</code>`, both hidden. Browser: with only events older than 7 days, choosing 7d shows `#range-empty` with "Nothing ran in the last 7 days." and hides the canvas. Clicking `#show-all` sets All to `aria-pressed="true"`, hides `#range-empty` and shows the chart. With a registry with no roots, `#no-repos` is visible and `#tiles` is not. The screenshots of both states sit next to `pages/monitor.html` "States & variants".
- **AC16 (R14)**: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs` changes no line outside `#[cfg(test)]` modules. The CSP tests pass with unchanged assertions. `tailwind_classes_match_design` lists `.switch` and passes. `git diff main -- crates/web/src/app | grep '^+' | grep -c 'style='` prints `0`. `git diff main -- crates/web/src/app | grep '^+' | grep -E 'class="rail"|"badge '` prints nothing. `git diff --stat main -- crates/core crates/cli` is empty, and the `monitor` CLI tests pass.
- **AC17 (R15)**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` each exit 0. The PR has 8 screenshots: default, intent selected, empty range and no repos, each in dark and light, next to the matching mockup state.

## Risks

- **BR-MON-06 (runner state on intent rows), for review, critical for acceptance.** P5 keeps P2's done/current rails (Q2), so Monitor still shows no runner state. This is the state before P5, not a regression. BRD 03 marks BR-MON-06 as Done, which overstates it. The repo owner should accept Q2 at the gate, or open a follow-up intent: a runner-state source shared by both modes would need an API decision.
- **Design deviations, for acceptance at the gate.** The crumb "Monitor / id ✕ clear" moves into the Timeline header (decision D). Sessions is placed last (Q1). Columns the design omits are kept: agents Time, intents Cache write, events and timeline Via. Nothing v2/v3 offered is lost. The page is a little denser than the mockup.
- **Selection now lives in context.** `Filters.trace` moves to `MonitorIntents.trace`. If `on_cleanup` did not clear it, a stale selection could survive navigation. AC13 checks the list is gone on `/settings`. The R11 cleanup also resets `trace`.
- **Colour parsing.** `chart::rgba` parses `#rrggbb` only. The new sparkline tokens (`--color-accent`, `--color-info`, `--color-st-plan`) are hex in both themes today. A future token written as `rgb()` or `oklch()` would make the fills black. AC4, AC5 and AC6 would catch it in the browser run.
- **No automated browser test in CI** (decision T). AC4-AC6 and the browser parts of the other ACs depend on the Test-stage script and the screenshots. The pure helpers and the SSR tests are the regression net in CI.
- **Security and CSP: no change.** No new route, parameter, `inner_html` or `style` attribute. The sidebar renders intent ids from telemetry as text nodes (Leptos escapes them). `/api/*` `root=` validation (BR-MON-04, AC-MON-03) is untouched.
- **Data and compatibility.** Read-only over the same endpoints. There are no schema, CLI or telemetry changes. The `#tz` and `#msg` ids go away. No test or script outside `monitor.rs` uses them (checked by grep).

## Skills applied

- rust-engineering: pure helpers in `format.rs`; clippy, fmt, test and `cargo leptos build --release` as the gate; no `unwrap` outside tests.
- clean-architecture, scaled to the change: no new layer; logic stays in pure functions (`series_var`, `updated_label`, `side_intents`, `compute`), and components only render.
- clean-code: one source of truth for the picked intent; dead `tz_label` and `NOREPOS` removed; `StageChip` replaces duplicated chip markup; no speculative abstractions.
- clean-test: behaviour-named unit tests for the pure helpers, SSR render tests for components, and browser checks at the Test stage for computed colours and network behaviour. No Playwright or wasm harness is added (decision T).

# Intent: v4 UI P5: Monitor

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P5: Monitor** (scope and AC-P5-01..04). Target design: [docs/design/pages/monitor.html](../../../docs/design/pages/monitor.html). Its "Regions & behaviour" table and "States & variants" are the basis for acceptance. Requirements kept: [BRD 03](../../../docs/brd/03-monitor.md) BR-MON-01 (and BR-MON-02..07 unchanged). Parent: `v4-ui-p3-board-and-the-needs-you-inbox`.

P1-P4 moved the shell, rails, Board and Intent page to v4. `/monitor` still has the v3 body (`crates/web/src/app/monitor.rs`, `MonitorView`). The differences from `pages/monitor.html`:
- **Toolbar**: range is an `aria-pressed` button row (`toggles`, `monitor.rs:861`), not a `.seg` control. Auto refresh is a checkbox labelled "Auto-refresh (5 s)" (`monitor.rs:865`), not a Live switch. Refresh sits in the PageBar. The updated time and timezone are two separate spans. The design has one line: "Updated hh:mm · UTC±n".
- **Activity chart**: with Group by Stage, series colours come from `--color-series-<n>` (`draw_charts`, `monitor.rs:1021`). They do not use the stage hues `--color-st-<stage>` (`crates/web/style/tailwind.css:39-44`). The design says "Stage grouping uses the stage hues". Colours are already read from CSS variables at draw time, and the effect tracks the theme signal (`monitor.rs:991`). So the theme redraw exists, but there is no test for it.
- **Panels**: the KPI tiles, agents table (no stage chips), intents table and events filter bar use v3 classes. The intents table already uses P2's `StageRail` (`monitor.rs:822`).
- **Sidebar intents list**: the design shows an "Intents" list in the Monitor sidebar, each with an event count and a rail (`monitor.html:373-377`). P2 deferred it to P5 (P2 `spec.md` Q3 row "Monitor sidebar list"). It does not exist yet.
- **Empty states**: the empty range shows one muted line, "No events in this range. Pick All." (`monitor.rs:876`). The design has a centred card with "No events in this range", "Nothing ran in the last 7 days." and a "Show All" button. The no-repos state is a status text (`NOREPOS`, `monitor.rs:19`). The design has a "No repos registered" card that shows the `dtech-aidlc install` command.

Proposed by the requester (the plan fixes the shape and Design works out the details): the layout above, stage series in `--st-*` hues, the sidebar intents list with `StageRail`, reuse of P2's `StageRail`/`Badge` and the existing helpers, and no new API unless one is proven necessary.

Open questions for Design:
1. **Sessions panel.** BR-MON-01 lists "sessions", and today there is a Sessions table with search (`monitor.rs:889`). `pages/monitor.html` has no sessions panel. Where does it go? AC-P5-01 says it cannot be dropped.
2. **Rail state on Monitor.** P2 decided that Monitor rails show done/current only, because usage events carry no runner state (P2 `spec.md` Q3). The mockup shows a `blocked` rail (`monitor.html:422`). In a hub, `/api/tasks` (P3 G1) already returns `runner` per intent with no API change. In repo mode (Mode 1) there is no such list. Should P5 use it in hub mode, or keep done/current everywhere? The default is to keep P2's rule.
3. **Sidebar list contents.** Which intents appear and in what order (most events? most recent?), how many, does it follow the range and Repo filter, and does a click do the same as an intents-table row click (filter events, open timeline)?
4. **Agents table stage chip** for rows without a stage ("— (no agent)" row in the mockup).

## Who
- **Developers (Mode 1) and hub owners (Mode 2)** who read telemetry on `/monitor` (BRD 03 section 5).
- **Asked by:** the repo owner, who wrote the v4 plan and design. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- `/monitor` matches `pages/monitor.html` in dark and light, in both modes: toolbar (range `.seg`, "Updated hh:mm · UTC±n", Live switch, Refresh), four KPI tiles with sparklines, the Activity chart, the agents table with stage chips, the intents table with rails, the filter bar and events table, the timeline view, and the sidebar intents list with `StageRail`.
- Every BR-MON-01 capability still works. Nothing v2/v3 offered is lost.
- Stage-grouped activity reads in the same stage colours as the rails everywhere else, and follows the theme without a reload.
- An empty range and a machine with no repos registered each show the designed state, so the next step is obvious.
- The API, CLI (`dtech-aidlc monitor`, BR-MON-07), workflow rules and CSP do not change. No code sets a `style` attribute string from Rust.

## Signals of success
- **AC-P5-01**: each BR-MON-01 panel is present and works: tiles (sessions, agent time, tokens, errors), Activity chart, agents and models, sessions, intents, events with filters (intent, outcome, event, agent, search; "Showing n of m"; Clear), timeline, auto refresh (Live, 5 s), theme, timezone. The 5000-event cap warning still shows when the limit is hit. A test or a checklist in the PR maps each item to its element.
- **AC-P5-02**: with Group by Stage and metric Agent time, each dataset's `borderColor` equals the computed `--color-st-<stage>` value for its stage, in both themes. Checked by a wasm or browser test that reads `getComputedStyle`. Tokens still disables Stage grouping.
- **AC-P5-03**: switching the theme recolours the four sparklines and the Activity chart without a reload. After the switch, the chart colours equal the new theme's computed values, and no `/api/events` or `/api/usage` request is made.
- **AC-P5-04**: an empty range shows "No events in this range" with the "Show All" button, and clicking it selects All. A registry with no roots shows the "No repos registered" card with `dtech-aidlc install`. Both match `pages/monitor.html` "States & variants".
- **Sidebar list**: on `/monitor`, the sidebar shows an Intents list. Each row has the intent id, its event count and a `StageRail` whose aria label matches the intents-table row for the same intent.
- **Reuse**: `StageRail` and `Badge` from P2 are used. Grep finds no new rail or badge markup and no new `/api/` route in `crates/web/src/monitor/http.rs`.
- **Unchanged parity**: the existing `monitor` CLI tests and the `/api/events` and `/api/usage` http tests (`root=` validation, AC-MON-01..04) pass unchanged.
- **Visual check**: the PR has dark and light screenshots of the default state, intent selected with timeline, empty range and no repos registered, each next to the matching `pages/monitor.html` state.
- **CSP unchanged**: `CSP` (`crates/web/src/monitor/http.rs`) and `page_csp` (`crates/web/src/monitor/server.rs`) are unchanged in the diff, and their tests pass with unchanged assertions. Grep finds no new `style=` string set from Rust. Chart.js colours come from CSS variables only.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.

## Out of scope
- **P6**: Extensions, Settings and the Vim editor. Replacing the README monitor screenshots (plan: "do it after P5").
- New API routes or fields, and changes to `/api/events` or `/api/usage` or the telemetry schema. This holds unless Design proves one is needed, which would need an explicit decision.
- Changes to the `dtech-aidlc monitor` CLI output (BR-MON-07), workflow rules, the runner or gate semantics. Any CSP change.
- Runner-derived rail states (awaiting-you, blocked) on Monitor, unless open question 2 is answered yes for hub mode using only existing data.
- Layouts below 1024 px (plan non-goals). Web fonts.
- Open questions 1-4 under Problem are for Design to answer.

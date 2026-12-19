# Plan: v4 UI P5: Monitor

From: intent.md (revision fnv1a64:bc962ad40510eaa4:7746), spec.md (revision fnv1a64:585cee2226a7f75d:32381, approved at the design gate). Base: branch `doitsu2014/v4-ui-p3-p5-p6` at `0494ed7` (P3 committed; P2's `StageRail`, `Badge`, `format::progress`/`rail`/`change` present). Skills applied: rust-engineering, clean-code, clean-architecture, clean-test (project extension `.dtech-aidlc/agents/dtech-aidlc-builder.md`).

Scope is the web crate's presentation layer only (`crates/web/src/app`, `crates/web/style/tailwind.css`, and new tests inside the `#[cfg(test)]` modules of `crates/web/src/monitor/{http,server}.rs`). No change to `crates/core`, `crates/cli`, `/api/*` routes or handlers, `CSP`, `page_csp`, `chart.rs`, `theme.rs`, `PageBar`, `StageRail`, `Badge`. Every commit message is `v4-ui-p5-monitor step <n>: <intent>` and ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

House rules that every step must respect (existing tests enforce them):
- Every view uses the `ui!` macro, never `view!` (`app_sources_are_csp_safe` counts exactly 2 plain `view!`).
- No `style=`, `.style(`, `inner_html`, `http://`, `https://` or `url(` anywhere in `crates/web/src/app/*.rs`, **including comments and test strings** (`app_sources_are_csp_safe`).
- Every `class="… card …"` literal carries a `p-*` word (`cards_keep_their_padding`): v4 cards with a header are `class="card p-0 …"` + `<div class="card-hd">` + a body `<div class="p-4">`, as `board.rs:1335` does.
- The `ui!` macro adds a `ui` marker class to every element, so SSR tests compare class *words* with `ui` dropped (the `classes_of` helper in `app::tests`), plus attributes, not a literal `class="x"` substring.
- `monitor.rs` keeps these exact strings (http tests grep them): `"/api/usage{query}"`, `intent_columns(&repo.get())`, `event_columns(&repo.get())`, `hub_root.as_deref() == Some(row_repo.as_str())`, `<NavLink href=format!("/board/intent/{id}")>`. `id="intents"` stays on the `<table>` and `id="events"` on the Events `<section>`, so `intents_table_shows_usage` and `repo_column_only_under_all_repos` (first `</tr>` after the id) pass unedited.
- `monitor.rs` must not contain the words `Tasks` or `rail_state` anywhere, comments and tests included (AC14 grep).
- A private struct field must land in the same step as its first non-test reader, or clippy's `dead_code` fails the step.

## Steps

Steps 1, 2 and 3 are independent and can run in parallel worktrees (2 and 3 both edit `crates/web/src/app/mod.rs`, in different places: `StageChip` after `Badge`, and one `provide_context` line in `App`; the merge is trivial). Steps 4-10 all edit `crates/web/src/app/monitor.rs` and run in order after 1-3. Step 11 (gate) and step 12 (browser and visual proof) run last. A single builder runs 1 → 12.

**1. `.switch` CSS (R14). Layer: web style. Test-first.**
- `crates/web/src/monitor/server.rs` test `tailwind_classes_match_design`: add `".switch"` to the selector list. Run it, see it fail.
- `crates/web/style/tailwind.css`, `@layer components`, after the `.seg` rules: the four rules from `docs/design/pages/monitor.html:142-145` with tokens renamed: `.switch { position: relative; display: inline-block; flex: none; width: 30px; height: 18px; padding: 0; border-radius: 99px; background: var(--color-surface-3); border: 1px solid var(--color-border-strong); cursor: pointer; }`, `.switch::after { …; background: var(--color-muted); transition: .15s; }`, `.switch.on { background: var(--color-accent); border-color: var(--color-accent); }`, `.switch.on::after { left: 14px; background: var(--color-on-accent); }`. (`display`/`padding`/`cursor` added because the element is a `<button>`, not a `<span>`.)
- Proves: the selector exists in the stylesheet; the CSP file checks still pass.

**2. `StageChip` component (R6, Q4, AC7). Layer: web presentation (shared component). Test-first.**
- `crates/web/src/app/mod.rs` `tests`: `stage_chip_renders_known_empty_and_other`. `<StageChip stage="build"/>` → the span's class words (without `ui`) are `["stage"]`, `data-stage="build"`, `>build<`. `""` → contains `—`, class words `["text-subtle"]`, no `stage` word. `"review"` → contains `>review<`, class words `["text-muted"]`, no `data-stage`.
- `mod.rs`, after `Badge`: `#[component] pub fn StageChip(#[prop(into)] stage: String) -> impl IntoView` with three arms: `format::STAGES.contains(&stage.as_str())` → `<span class="stage" data-stage=stage.clone()>{stage}</span>`; empty → `<span class="text-subtle">"—"</span>`; else `<span class="text-muted">{stage}</span>`. Doc comment: the hue comes from CSS `.stage[data-stage]`, never from Rust.
- `crates/web/src/app/board.rs:235-236`: `let chip = ui! { <StageChip stage/> };` (drop `stage_label`), import `StageChip`.
- Proves: the three branches; the Board inbox still renders `data-stage="deploy"` (existing `needs_you_awaiting_card_links_review_to_decision` unedited).

**3. `MonitorIntents` context and the sidebar Intents list (R11 component half, Q3, AC13 SSR). Layer: web presentation (sidebar) + `App` wiring. Test-first. Inert until step 4 writes rows.**
- `crates/web/src/app/sidebar.rs`: `#[derive(Clone, PartialEq)] pub struct SideIntent { pub key: String, pub id: String, pub repo: String, pub count: usize, pub stage: &'static str, pub state: RailState }` and `#[derive(Clone, Copy)] pub struct MonitorIntents { pub rows: RwSignal<Vec<SideIntent>>, pub trace: RwSignal<String> }`, each with a one-line doc (the Monitor writes `rows` and owns `trace`, the picked intent key; empty off `/monitor`).
- `#[component] fn MonitorIntentsList()`: `expect_context::<MonitorIntents>()`. `move ||` closure: no rows → nothing. Otherwise `<div class="side-sec text-xs font-semibold uppercase tracking-wide text-subtle">"Intents"</div>` and `<nav aria-label="Intents" class="flex flex-col gap-0.5">` with one `<button type="button" class="side-item flex-col items-stretch" aria-current=move || (trace.get() == key).then_some("true") title=(key != id).then(|| repo.clone()) on:click=move |_| trace.set(key.clone())>` per row, holding `<span class="flex items-center gap-2"><span class="truncate text-text text-[12.5px]">{id}</span><span class="ml-auto text-xs text-subtle">{count}</span></span>` and `<StageRail stage state/>`. (`key != id` is exactly "under All repos", so no extra context read.) It never reads `Tasks` or calls `rail_state` (R12).
- `Sidebar`: render `<MonitorIntentsList/>` right after `<nav aria-label="Screens" …>`.
- `crates/web/src/app/mod.rs` `App`: `provide_context(sidebar::MonitorIntents { rows: RwSignal::new(Vec::new()), trace: RwSignal::new(String::new()) });`.
- Tests, new `#[cfg(all(test, feature = "ssr"))] mod list_tests` in `sidebar.rs` (render helper like `count_tests`): `monitor_intents_list_renders_id_count_rail_and_current` (one row `{key "a", id "a", repo "r", count 3, stage "build", Current}`, `trace "a"` → contains `Intents`, `>a<`, `>3<`, `aria-label="build 3/6"`, `aria-current="true"`, no `title=`), `monitor_intents_list_without_rows_renders_nothing` (no `Intents`, no `<nav`).
- Proves: the list renders id, count, rail and current marker from the context alone; empty context renders nothing.

**4. Picked intent moves to `MonitorIntents`; intent rows carry their rail; `side_intents` (R8 data, R11 data, R12, Q2, Q3, AC8, AC13 unit). Layer: web presentation logic (`compute` is pure) + `MonitorView` wiring. Test-first. Riskiest step.**
- New `#[cfg(all(test, feature = "ssr"))] mod tests` at the end of `monitor.rs`, with a tiny `ev(serde_json::Value) -> Value` helper and an `inputs(&events, metric, group, trace)` helper (`repo ""` → All repos keys, `range 0`, `now` fixed, `offset 0`, empty usage). Tests written first:
  - `compute_agent_without_name_has_empty_stage_and_sorts_last` (AC8): ops events `{agent:"builder", stage:"build"}` and `{stage:"build"}` → `agents[0][..2] == ["build","builder"]`, `agents[1][..2] == ["", "(no agent)"]`.
  - `compute_intent_rows_carry_progress_rail` : an intent with a `stage:"design"` event → row `stage == "design"`, `state == Current`, `label == "design 2/6"`.
  - `compute_trace_input_filters_events_and_builds_timeline`: two intents, `trace` = one key → `m.events` only that intent's, `m.timeline` non-empty; `trace ""` → timeline empty.
  - `side_intents_newest_first_capped_at_eight`: 10 `IntentRow`s with distinct `last` → 8 rows, `last` descending; equal `last` sorts by key ascending.
  - `side_intents_rail_matches_intents_row`: for each side row, `(stage, state)` equals the `IntentRow` with the same key.
- `Filters` loses `trace`. `Inputs` gains `trace: &'a str`; `compute` uses it where it used `f.trace`.
- `IntentRow` gains `stage: &'static str, state: RailState, label: String`, filled once in `compute` with `progress(&refs)`. `intents_rows` renders `<StageRail stage=*stage state=*state/>` and `{label.clone()}` from the row (no `progress` call in the view).
- `const SIDE_MAX: usize = 8;` and pure `fn side_intents(intents: &[IntentRow]) -> Vec<SideIntent>`: sort by `parse_ts(&last).unwrap_or(f64::NEG_INFINITY)` descending (`total_cmp`), then key ascending; take `SIDE_MAX`; map to `SideIntent { key, id, repo, count, stage, state }`.
- `MonitorView`: `let MonitorIntents { rows: side_rows, trace } = expect_context();`. One `Effect` writes `side_rows.set(model.with(|m| side_intents(&m.intents)))`. `on_cleanup(move || { side_rows.set(Vec::new()); trace.set(String::new()); })`. The stale-selection effect checks `trace` (untracked) against `trace_options` and clears it. The `Memo` reads `trace.get()` and passes `trace: &trace`. `#trace` select `on:change` → `trace.set(..)`, its options' `selected` compare with `trace`. Intents row click → `trace.set(k2.clone())`. `#f-clear` → `filters.set(Filters::default()); trace.set(String::new())`. `#timeline` `hidden` reads `trace`. Markup otherwise unchanged in this step.
- Proves: unit tests above; the existing http tests (`intents_table_shows_usage`, `repo_column_only_under_all_repos`, `hub_js_strings`) pass unedited.

**5. Stage hues, sparkline colours, `.seg` toggles (R3, R4, R5, AC4/AC5/AC6 code half). Layer: web pure helper + hydrate-only chart glue. Test-first.**
- `format.rs`: `pub fn series_var(by_stage: bool, index: usize, top: usize, name: &str) -> String` — `index >= top` → `"--color-series-other"`; `by_stage && STAGES.contains(&name)` → `format!("--color-st-{name}")`; else `format!("--color-series-{}", index + 1)`. Test `series_var_picks_stage_hue_series_or_other` with the five AC5 cases (all six stages at `i`, `(true, 8, 8, "Other")`, `(false, 0, 8, "plan")`, `(false, 7, 7, "x")`).
- `monitor.rs`: `Model` gains `by_stage: bool`, set in `compute` to `metric == "ms" && group == "stage"`. Test `compute_by_stage_only_for_agent_time`: `ms`+`stage` → `by_stage` and every `main` name ∈ `STAGES ∪ {"Other"}`; `tokens`+`stage` → `!by_stage`.
- `draw_charts`: sparkline vars `["--color-accent", "--color-info", "--color-st-plan", "--color-err"]`; dataset colour `css_var(&series_var(m.by_stage, *si, m.top, name))`. The effect keeps `theme.0.track()` and reads every colour with `css_var` inside it (R5, unchanged structure).
- `toggles()`: `<div class="seg" role="group" aria-label=label>`. The Group-by `disabled` signal is unchanged (Tokens disables it).
- Proves: the colour-variable choice (pure) and that Tokens never takes stage hues. Hydrate compile proven by the wasm clippy run.

**6. Toolbar in the `PageBar` (R2, AC2, AC3). Layer: web pure helper + view. Test-first.**
- `format.rs`: `pub fn updated_label(ms: f64, offset_min: i32) -> String` → `format!("Updated {} · UTC{sign}{h}{mm}", &fmt_ms(ms, offset_min)[11..16])` with `mm` = `:{:02}` only when minutes ≠ 0. Test `updated_label_formats_local_time_and_offset` (AC2 values). Delete `tz_label` and its two assertions in `format::tests`.
- `MonitorView`: remove the `tz` signal, `#tz`, `#msg` and the old toolbar row. New `updated: RwSignal<String>` and `capped = Memo::new(move |_| events.with(|e| e.len() == LIMIT))`. `load` on success sets `updated` from `updated_label(now_ms(), tz_offset_min())` and clears `msg`; errors still go to `msg`; the empty registry still sets the old `NOREPOS` text into `msg` in this step (removed in step 7).
- `<PageBar title="Monitor" msg=msg>` children, in order: `toggles("Range", …)`; `<span id="updated" class="text-xs text-subtle" role="status">`; `<button id="auto" type="button" role="switch" class="switch" class:on=move || auto.get() aria-checked=move || auto.get().to_string() aria-label="Live (refresh every 5 s)" on:click=move |_| auto.update(|a| *a = !*a)></button>`; `<span class="text-xs text-muted">"Live"</span>`; `<button id="refresh" type="button" class="btn" on:click=move |_| load()>"↻ Refresh"</button>`.
- Body top: `<p id="cap" class="callout warn m-0" hidden=move || !capped.get()>"Latest 5000 events only, older data may be missing."</p>`.
- Module doc line 3: "every 5 s while Live is on".
- New test in `crates/web/src/monitor/http.rs` `tests`: `monitor_toolbar_is_seg_switch_and_refresh` — inside the `id="pagebar"` header: an element with class word `seg`, `role="group"`, `aria-label="Range"`, buttons `7d`, `30d`, `90d`, `All`, exactly one `aria-pressed="true"` and it is on `30d`; `id="auto"` with `role="switch"`, `aria-checked="true"`, class words `switch` and `on`; byte order `id="updated"` < `id="auto"` < `id="refresh"`; `id="cap"` rendered with `hidden` and the cap text.
- Proves: the label format and the toolbar's server render.

**7. Empty states (R13, AC15). Layer: web view.**
- `MonitorView`: `no_repos: RwSignal<bool>` set by `load` from `registry.is_empty()`; delete `NOREPOS` and its `msg` use. The body content after `#cap` is wrapped in `<div class="flex flex-col gap-6" hidden=no_repos>`; next to it `<section id="no-repos" class="card p-8 flex flex-col items-center gap-2 text-center" hidden=move || !no_repos.get()>` with `<h2 class="m-0 text-base font-semibold">"No repos registered"</h2>`, `<p class="m-0 text-sm text-muted">"Run this in a repo to start collecting telemetry:"</p>`, `<code class="chip">"dtech-aidlc install"</code>`. The toolbar stays.
- Activity card: the canvas wrapper gets `hidden=move || model.with(|m| m.chart_empty)`; `<div id="range-empty" class="flex flex-col items-center gap-2 py-10 text-center" hidden=move || !model.with(|m| m.chart_empty)>` with `<h2 …>"No events in this range"</h2>`, `<p class="m-0 text-sm text-muted">{move || format!("Nothing ran in the last {} days.", range.get())}</p>`, `<button id="show-all" type="button" class="btn" on:click=move |_| range.set("0".into())>"Show All"</button>`. The old "No events in this range. Pick All." line is removed.
- New http test `monitor_empty_states_render_hidden`: `#range-empty` with "No events in this range" and `#show-all` "Show All"; `#no-repos` with the three texts and a `<code` with class word `chip` and `dtech-aidlc install`; both carry `hidden`.
- Proves: both designed states are in the server render, hidden by default.

**8. KPI tiles, Activity and Agents cards (R3 markup, R7, AC8 render half). Layer: web view.**
- Tiles: keep four `card p-4 tile` with label, value (`title` full value), `chg` and canvas ids; label in `tile-label` (unchanged ids and data).
- Activity: `<section class="card p-0 min-w-0">` with `<div class="card-hd"><h2 class="card-title m-0">"Activity"</h2><span class="flex-1"></span>`, the "Tokens are per session" hint, Group-by `.seg`, Metric `.seg``</div>` and the body `<div class="p-4">` (range-empty + canvas).
- Agents and models: `card p-0` + `card-hd` "Agents and models"; rows: `<td><StageChip stage=a[0].clone()/></td>`, Agent cell `class:text-subtle=a[1] == "(no agent)"`, Model `class="font-mono text-muted"`, Events, Errors `class="num" class:err=a[4] != "0"`, Time (ms). Row data and order from `compute` unchanged.
- Proves: existing tests (`cards_keep_their_padding`, `app_sources_are_csp_safe`, `tailwind_classes_match_design`) pass; chips and `err` cells are checked in the browser (step 12).

**9. Intents, Events, Sessions and page order (R1, R8 header, R9, Q1, AC1, AC10, AC12). Layer: web view.**
- Intents: `card p-0` + `card-hd` with "Intents" and a muted hint "Click a row to filter events · progress and tokens are all-time"; `table#intents` and its rows unchanged (10 columns under All repos, the hub `NavLink`, owner rows).
- Events: `<section id="events" class="card p-0 min-w-0">` whose `card-hd flex-wrap` holds `<h2>"Events"</h2>`, the selects `#trace` (`aria-label="Intent"`, first option `"Intent: all"`), `#f-outcome` (`Outcome`, `"Outcome: all"`), `#f-event` (`Event`, `"Event: all"`), `#f-agent` (`Agent`, `"Agent: all"`), `#f-text` (search, `aria-label="Search events"`), `#f-clear` (`btn btn-ghost btn-sm`, "Clear"), a spacer and `#count`. The old `section#filters` goes. Rows: time and model `class="font-mono text-muted"`, Stage `<StageChip stage=text(&e["stage"])/>`, Outcome `<Badge state=…/>` when non-empty else an empty `<td>`, `has-error`. Still the newest 1000.
- Sessions: `<section id="sessions" class="card p-0" hidden=…>` with `card-hd`: "Sessions", muted hint "latest snapshot per session, main transcript", `#sessions-q`; columns, search and hide rule unchanged.
- Body order: `#cap`, `#timeline`, `#tiles`, grid [Activity | Agents], Intents, Events, Sessions (inside the `no_repos` wrapper from step 7; `#cap` before it).
- New http tests: `monitor_page_has_every_br_mon_01_panel` (AC1: `GET /monitor` in `fixture(&[])` and `fixture_hub(&[])`; every R1 id present; `#tiles` slice holds Sessions, Agent time, Tokens, Errors); `monitor_events_filter_bar_labels_and_count` (AC10: the four `aria-label`s, `>Clear<` on `#f-clear`, `Showing 0 of 0 events`); `monitor_sessions_card_is_last` (AC12: byte index of `id="sessions"` > `id="events"`, the slice contains `id="sessions-q"` and `>Sessions<`).
- Proves: every BR-MON-01 element is in both modes' render; the filter bar contract; Sessions kept and last.

**10. Timeline card (R10, decision D, AC11). Layer: web presentation logic + view. Test-first.**
- `Model.timeline` becomes groups: `Vec<(Vec<String>, Vec<(bool, Vec<String>)>)>` — head `[span name or "(no stage)", "<hh:mm> · length <d>"]`, then the rows `[time, gap, event, agent, model, via, outcome, ms]` with the row's error flag. The run-splitting logic is unchanged; only the shape and two strings change: the head time is `fmt_ms(t0, offset)[11..16]`, and the row outcome is the raw `text(&e["outcome"])` (so it can feed `Badge`; the error flag still marks the row).
- Test `compute_timeline_groups_runs_of_one_span` (first): events with spans `plan, plan, build` and one without a span → 3 groups, heads `plan`, `build`, `(no stage)`, row counts `2, 1, 1`, an error event's flag `true` and outcome `error`.
- View: `<section id="timeline" class="card p-0" hidden=move || trace.with(String::is_empty)>`; `card-hd`: `"Timeline"`, `<b>{trace}</b>`, muted `"{n} events · {k} errors"` (n = rows in all groups, k = flagged rows), spacer, `<button id="timeline-clear" type="button" class="btn btn-ghost btn-sm" on:click=move |_| trace.set(String::new())>"✕ clear"</button>`. Body: one block per group: `<StageChip stage=name/>` (renders "(no stage)" as muted text) + muted head time, then a `<table>` with time, gap, event, agent, model (`font-mono text-muted`), via, outcome (`Badge` or empty), ms; `has-error` rows.
- Proves: grouping and head strings (unit); the card is first and clears (browser, step 12).

**11. Gate (R15, AC2, AC7, AC14, AC16, AC17).** From the worktree root, in order, all exit 0; fix and re-run in the step that caused a failure:
1. `cargo fmt --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo clippy --locked -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`
4. `cargo leptos build --release`
5. `cargo test --locked --workspace` (after the leptos build so the site checks run). Known pre-existing flake: `dtech-aidlc-core` `github::tests::login_device_parses_code`. If it fails, re-run it alone and run `--no-fail-fast` to show every other test green; report it as the known flake, not a pass.
6. Greps, each prints nothing (or `0`): `grep -rn "tz_label\|NOREPOS\|Auto-refresh (5 s)" crates/web/src`; `grep -n 'class="stage"' crates/web/src/app/*.rs | grep -v '/mod.rs:'`; `grep -nE "Tasks|rail_state" crates/web/src/app/monitor.rs`; `git diff 0494ed7 -- crates/web/src/app | grep '^+' | grep -c 'style='` → `0`; `git diff 0494ed7 -- crates/web/src/app | grep '^+' | grep -E 'class="rail"|"badge '`; `git diff --stat 0494ed7 -- crates/core crates/cli`; `git diff 0494ed7 -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs` shows added lines only inside the `#[cfg(test)]` modules (inspect the hunk headers) and no line with `const CSP`, `page_csp`, `style-src`, `script-src` or `trusted-types`.
7. CLI parity: `cargo test --locked -p dtech-aidlc --test registry --test central_db` (the `monitor` CLI tests) pass — already in item 5, listed for the PR checklist.
No commit unless a fix was needed (then the fix's commit names its step).

**12. Browser and visual proof (AC3-AC6, AC8-AC15 browser parts, AC17). Evidence only; nothing is committed.** Everything lives under `/private/tmp/claude-501/p5-loop/` (`fixture/`, `home-hub/`, `home-m1/`, `home-old/`, `home-empty/`, `chrome/`, `shots/`, `scripts/`), never in the repo.
- Safety: never touch the user's server on `127.0.0.1:7420`. Use ports 7451-7454 (check `lsof -i :7451 -i :7452 -i :7453 -i :7454` first). Every CLI and server command sets `DTECH_AIDLC_HOME=/private/tmp/claude-501/p5-loop/<home>` on the same command line and only acts on scratch repos/hubs; no `report`/`approve`/`decide` on this repo's intents and no dtech-aidlc MCP workflow calls. Always serve with `--no-run` (the startup line must say the runner is not started); `pgrep -fl "claude -p"` before and after shows no new process. Stop servers and Chrome at the end.
- Build: after step 11's `cargo leptos build --release`, `cargo build --locked --release -p dtech-aidlc-web --features ssr` (the server embeds the new site) and `cargo build --locked --release -p dtech-aidlc`.
- Fixture: scratch git repos `fixture/api` and `fixture/web`, each registered with `target/release/dtech-aidlc install` (run inside the repo, `home-m1`). Hub: `target/release/dtech-aidlc init --hub fixture/hub --name "P5 check"` in `home-hub`. Seed telemetry with `sqlite3 $DTECH_AIDLC_HOME/dtech-aidlc.db` (run `.schema events` and `.schema usage_turns` first; `root` = `realpath` of the repo, `json` = the full event object, columns copied from it): ≥ 10 intents with distinct last events over the last 30 days (one only 10 days old, so 7d drops it), events in all six stages with agents and models, spans per stage, one agentless event, two `outcome:"error"` events, a `gate.approved` on one intent's maintain (done rail), `session.usage` events with `session_id` and the four token fields, and `usage_turns` rows with `owner` = intent id. The same seed goes into the hub root (`home-hub`). `home-old`: one repo whose events are all 10-20 days old. `home-empty`: no registry roots.
- Serve: hub `target/release/dtech-aidlc-web --port 7451 --hub "P5 check" --no-run` (`home-hub`); Mode 1 data on 7452 (`home-m1`); Mode 1 old on 7453 (`home-old`); Mode 1 empty on 7454 (`home-empty`). Token from the printed link.
- Headless Chrome (`"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --remote-debugging-port=<p> --user-data-dir=/private/tmp/claude-501/p5-loop/chrome`), viewport 1440×900, driven by `scripts/check.mjs` (Node, CDP over WebSocket, `Network.enable` to log requests; computed values `.trim()`med; `performance.setResourceTimingBufferSize(10000)` before counting). Each check runs on 7452 and 7451 (both modes), dark and light:
  - AC3: Live on → `/api/events` about every 5 s; click `#auto` → `aria-checked="false"`, zero `/api/events` for 12 s; click `#refresh` → exactly one; `#updated` matches `^Updated \d\d:\d\d · UTC[+-]\d+(:\d\d)?$`.
  - AC4: `Chart.getChart('spark-…').data.datasets[0].borderColor` equals the computed `--color-accent`, `--color-info`, `--color-st-plan`, `--color-err`.
  - AC5: click Stage (Agent time) → every dataset `d` of `Chart.getChart('chart')` has `borderColor` = computed `--color-st-<d.label>` (`--color-series-other` for `Other`); click Tokens → Group-by buttons `disabled`.
  - AC6: Live off, wait 6 s, count resource entries for `/api/events` and `/api/usage` (N), `window.__mark = 1`, click `#theme-light`; within 1 s the five charts' colours equal the light computed values and differ from dark for the `--color-st-*`, `--color-accent`, `--color-err` series; count still N; `window.__mark === 1`. Then `#theme-dark`, same in reverse.
  - AC8: agents table has `.stage` chips, a muted `—` and `(no agent)` row, `.err` on Errors cells > 0.
  - AC9/AC13: click an intents row → `#trace` value is its key, `#timeline` visible, `#count` n = that intent's in-range events; hub-root rows' id links to `/board/intent/<id>`. Sidebar `nav[aria-label="Intents"]` rows ≤ 8, match the newest table rows, each rail `aria-label` equals the table row's; clicking one sets `#trace` and shows `#timeline`; 7d drops the 10-day-old intent; choosing one repo in `#repo` shows only its intents; on `/settings` there is no `nav[aria-label="Intents"]`.
  - AC10: Stage cells are `.stage`, Outcome cells `.badge.ok`/`.badge.err`; Outcome error + a search term lowers `#count`; `#f-clear` resets the four selects, the search and the picked intent (timeline hidden).
  - AC11: after picking, `#timeline` is the first `section` of the body after the hidden `#cap`; header shows the id and `"<n> events · <k> errors"` matching its rows; one `.stage` chip per span group; `#timeline-clear` hides it and `#trace` returns to all.
  - AC12: typing part of a session id into `#sessions-q` leaves only matching rows.
  - AC14: `document.querySelectorAll('#view-monitor .rail i.wait, #view-monitor .rail i.blocked, nav[aria-label="Intents"] .rail i.wait, nav[aria-label="Intents"] .rail i.blocked').length === 0` in both modes.
  - AC15: on 7453 choose 7d → `#range-empty` visible with "Nothing ran in the last 7 days.", canvas hidden; `#show-all` → All `aria-pressed="true"`, `#range-empty` hidden, chart shown. On 7454 `#no-repos` visible, `#tiles` not.
- Screenshots (AC17): 8 app shots — default (7452), intent selected with timeline (7452), empty range (7453, 7d), no repos (7454) — each dark and light, next to the matching `docs/design/pages/monitor.html` state captured from `file://…/docs/design/pages/monitor.html` (main frame and the `#states` cards; light via `document.documentElement.dataset.theme='light'`). App light: `localStorage['dtech-aidlc.theme']='light'` on the app origin, reload, assert `document.documentElement.dataset.theme === 'light'` before capture (dark: not `light`). Files `shots/<state>-<dark|light>[-mock].png`. For every pair, `shasum` of dark and light must differ and a look confirms the theme changed. List file names and hashes for the PR at Deploy.

## Files touched

- `crates/web/style/tailwind.css` — `.switch` rules (step 1).
- `crates/web/src/monitor/server.rs` (test module only) — `.switch` in `tailwind_classes_match_design` (step 1).
- `crates/web/src/app/mod.rs` — `StageChip` + SSR test (step 2); `App` provides `MonitorIntents` (step 3).
- `crates/web/src/app/board.rs` — inbox chip uses `StageChip` (step 2).
- `crates/web/src/app/sidebar.rs` — `SideIntent`, `MonitorIntents`, `MonitorIntentsList`, its place in `Sidebar`, SSR tests (step 3).
- `crates/web/src/app/format.rs` — `series_var` (step 5), `updated_label`, `tz_label` removed (step 6), unit tests.
- `crates/web/src/app/monitor.rs` — steps 4-10: selection in context, `IntentRow` rail fields, `side_intents`/`SIDE_MAX`, `Model.by_stage`, `draw_charts` vars, `.seg` toggles, toolbar, `#cap`, empty states, v4 cards, page order, timeline groups; new `tests` module.
- `crates/web/src/monitor/http.rs` (test module only) — `monitor_toolbar_is_seg_switch_and_refresh` (6), `monitor_empty_states_render_hidden` (7), `monitor_page_has_every_br_mon_01_panel`, `monitor_events_filter_bar_labels_and_count`, `monitor_sessions_card_is_last` (9).
- `.dtech-aidlc/intents/v4-ui-p5-monitor/plan.md` — only if pass 2 deviates (same commit as the deviation).
- Not changed: `crates/core`, `crates/cli`, `/api/*` handlers and routes, `CSP`, `page_csp`, `chart.rs`, `theme.rs`, `PageBar`, `StageRail`, `Badge`, `format::progress`/`rail`/`rail_state`/`badge_class`/`change`.

## Risks

What could break:
- **Selection in shared context (step 4).** `trace` now outlives `MonitorView`. If `on_cleanup` did not clear `rows` and `trace`, a stale selection or list would survive navigation (AC13 browser checks `/settings`). Setting App-owned signals in `on_cleanup` is safe (they are not disposed with the view). The sidebar renders before `MonitorView`; both server and first client render have empty rows, so there is no hydration mismatch.
- **HTML-scanning tests.** `intents_table_shows_usage` and `repo_column_only_under_all_repos` read from the first `id="intents"`/`id="events"` to the first `</tr>`; moving the filter bar into the Events header puts selects (no `</tr>`) before the thead, which still contains `events-repo`. Keep the ids on the same elements. `cards_keep_their_padding` (a `p-*` word on every `card`, count ≥ 26) and `app_sources_are_csp_safe` (no `style=`, `url(`, `https://` even in test strings) are easy to trip with v4 markup.
- **Hydrate-only code** (`draw_charts`) is not compiled by `cargo test`; the wasm clippy run (gate item 3, and after steps 5-10) is its only compile check before the leptos build.
- **Colour parsing.** `chart::rgba` parses `#rrggbb` only; the new sparkline tokens are hex in both themes today. AC4-AC6 in the browser would catch a future `rgb()`/`oklch()` token.
- **Chart in a hidden wrapper.** Hiding the canvas wrapper on an empty range draws Chart.js into a 0-size box; the next model change (Show All) redraws it. AC15 browser checks the chart shows again.
- **BR-MON-06** stays as before P5 (done/current rails only, Q2); for the owner at the gate, as the spec says.

Riskiest step: **4** (cross-component reactive state, the stale-selection effect, cleanup). Second: **9** (the largest markup rewrite, scanned by several HTML tests).

Deviations from the spec's literal text, for acceptance at this plan gate:
1. **Class assertions.** AC3 and AC7 quote `class="seg"` / `class="stage"` substrings, but the `ui!` macro adds a `ui` marker class to every element, so the rendered attribute is not exactly that. The SSR tests compare class words without `ui` (the existing `classes_of` pattern) plus the other attributes. The AC7 source grep (`class="stage"` only in `mod.rs`) is unaffected.
2. **Diff base for AC16.** `main` does not yet contain P3 (12 commits that change `http.rs`, `server.rs` and `crates/core`), so `git diff main` would report P3's lines. The gate diffs against `0494ed7`, the P5 base; after P3 merges, `main` gives the same result.
3. **Timeline model shape (step 10).** R10 says "the `compute` logic is unchanged, only the render changes". Grouping in the view would mean re-parsing `"start …"` strings, so `Model.timeline` becomes a list of groups with the same runs, the head time as `hh:mm` and the raw outcome (for `Badge`). The run-splitting logic is unchanged; a unit test pins it.
4. **Toolbar order in AC3.** AC3's prose lists `#auto` then `#updated`; R2 and the mockup put "Updated" before the switch. The test asserts `#updated` < `#auto` < `#refresh` (R2 order).
5. **`by_stage` lands in step 5, not with the other `compute` changes in step 4**, because a private field without a non-test reader fails clippy's `dead_code`.

Options rejected:
- A `wasm-bindgen-test` or Playwright harness for AC-P5-02/03: out of proportion (spec decision T); the headless-Chrome script and pure-helper tests cover it.
- Runner-derived rails from `sidebar::Tasks` in hub mode (Q2): mixes refresh rates and rail meanings; spec keeps done/current.
- Keeping `Filters.trace` and syncing it to the context with effects: two sources of truth and effect loops; one `RwSignal` in `MonitorIntents` instead.
- Changing `PageBar` for the "Monitor / id ✕ clear" crumb: the selection and clear go in the Timeline header (decision D).
- A separate `format.rs`-only step: each helper lands with its first caller (no dead code between commits).
- `Badge` for the agents Errors cell: AC16 forbids new `"badge ` strings; the `err` class carries it.
- New CSS for the sidebar rows: `.side-item` + utilities (`flex-col items-stretch`), as `extensions.rs:245` uses `.side-item`.
- Reading `RepoFilter` in the sidebar list to decide the `title`: `key != id` already means "All repos".

## Proof

| AC | Proof (step) |
|---|---|
| AC1 (R1, AC-P5-01) | `monitor_page_has_every_br_mon_01_panel` (9); browser checks AC3-AC15 (12); the PR checklist maps each BR-MON-01 item to its id (R1 list) |
| AC2 (R2) | `format::tests::updated_label_formats_local_time_and_offset` (6); gate grep (11) |
| AC3 (R2) | `monitor_toolbar_is_seg_switch_and_refresh` (6); browser Live/Refresh/`#updated` (12) |
| AC4 (R3) | browser sparkline colours (12); existing `change` tests unchanged |
| AC5 (R4, AC-P5-02) | `format::tests::series_var_picks_stage_hue_series_or_other`, `monitor::tests::compute_by_stage_only_for_agent_time` (5); browser stage colours and Tokens disabling (12) |
| AC6 (R5, AC-P5-03) | browser theme switch, no refetch, no reload (12) |
| AC7 (R6, Q4) | `app::tests::stage_chip_renders_known_empty_and_other` (2); `needs_you_awaiting_card_links_review_to_decision` unedited; gate grep (11) |
| AC8 (R7) | `monitor::tests::compute_agent_without_name_has_empty_stage_and_sorts_last` (4); browser agents table (12) |
| AC9 (R8) | `monitor::tests::compute_intent_rows_carry_progress_rail` (4); `intents_table_shows_usage`, `repo_column_only_under_all_repos`, `hub_js_strings` unedited; browser row click and hub link (12) |
| AC10 (R9) | `monitor_events_filter_bar_labels_and_count` (9); browser chips, badges, filters, Clear (12) |
| AC11 (R10) | `monitor::tests::compute_timeline_groups_runs_of_one_span` (10); browser timeline first, counts, clear (12) |
| AC12 (R1, Q1) | `monitor_sessions_card_is_last` (9); browser session search (12) |
| AC13 (R11, Q3) | `monitor::tests::{side_intents_newest_first_capped_at_eight, side_intents_rail_matches_intents_row, compute_trace_input_filters_events_and_builds_timeline}` (4); `sidebar::list_tests::{monitor_intents_list_renders_id_count_rail_and_current, monitor_intents_list_without_rows_renders_nothing}` (3); browser list, click, range, repo, `/settings` (12) |
| AC14 (R12, Q2) | gate grep (11); browser `.rail i.wait/.blocked` count 0 in both modes (12) |
| AC15 (R13, AC-P5-04) | `monitor_empty_states_render_hidden` (7); browser empty range and no repos (12) |
| AC16 (R14) | `tailwind_classes_match_design` with `.switch` (1); `app_sources_are_csp_safe`, CSP tests unedited; gate greps against `0494ed7` (11) |
| AC17 (R15) | gate items 1-5 (11); 8 screenshot pairs with differing dark/light hashes (12) |

Per-step test commands (each run before the step's commit; read the output):
- Step 1: `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design` (fails first, then passes).
- Step 2: `cargo test --locked -p dtech-aidlc-web --lib -- stage_chip needs_you_` (the new test fails first).
- Step 3: `cargo test --locked -p dtech-aidlc-web --lib -- sidebar::` (new tests fail first), then `cargo test --locked -p dtech-aidlc-web --lib pages_and_sidebar_nav`.
- Steps 4-10: the step's new tests by name first (fail, then pass), then `cargo test --locked -p dtech-aidlc-web --lib` (all web lib tests, including the http SSR and source checks) and the wasm clippy command (gate item 3).
- Step 11: the full gate. Step 12: `scripts/check.mjs` output (every check named with pass/fail) and the screenshot list with hashes.

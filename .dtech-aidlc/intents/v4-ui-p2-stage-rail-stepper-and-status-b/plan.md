# Plan: v4 UI P2: stage rail, stepper and status badges

From: intent.md, spec.md <!-- spec revision fnv1a64:41f2edc147164572:21366, approved at the design gate; code read at df7f4a9 (Release 2.20.0) -->

Skills applied: rust-engineering, clean-code, clean-architecture, clean-test (`.claude/skills/`). Every step stays in the `crates/web` UI adapter (presentation layer). `crates/core`, `/api`, the CLI, the parity table and the CSP do not change. Decisions live in pure functions in `crates/web/src/app/format.rs` (compiled under `ssr` and `hydrate`, tested natively); components in `crates/web/src/app/mod.rs` only render them. All view code uses `ui!`, never `view!`, and contains no `style=`, `.style(` or `url(` (also not in comments or tests under `src/app`: `app_sources_are_csp_safe` scans the raw text and counts plain `view! {` = 2).

Commit after each step: `v4-ui-p2-stage-rail-stepper-and-status-b step <n>: <what>`.

## Steps

**1. Pure rail and badge rules (`format.rs`; test-first).** Layer: web UI adapter, presentation rules.
Write the four tests first, see them fail to compile, then add:
- `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum RailState { Current, Waiting, Blocked, Done }`.
- `pub fn rail(stage: &str, state: RailState) -> ([&'static str; 6], String)`: `done`/`closed` → `(["done"; 6], "<stage> 6/6")`; stage not in `STAGES` (incl. `""`) → `([""; 6], String::new())`; otherwise at index `at`: `segs[..at] = "done"`, `segs[at]` = `cur` / `wait` / `blocked` / `done`, later segments `""`; label `"<stage> <at+1>/6"` + `""` / `", awaiting you"` / `", blocked"` / `", done"`.
- `pub fn rail_state(status: &str, runner: &str) -> RailState`, in this order: runner `blocked` → Blocked; runner `awaiting_approval`, or runner `""` and status `ready` → Waiting; status `approved`/`skipped` → Done; else Current.
- `pub fn badge_class(state: &str) -> &'static str`: `queued` → `badge info`; `running` → `badge info live`; `awaiting_approval` | `ready` → `badge warn`; `blocked` | `error` → `badge err`; `approved` | `done` | `ok` → `badge ok`; anything else (`pending`, `skipped`, `rejected`, `unreadable`, …) → `badge`.
Doc comments say *why* (Q2: `ready` is the gate wait; `rejected` is never stored).
Tests (in the existing `#[cfg(test)] mod tests`): `rail_covers_six_stages_by_four_states` (loop 6 stages × 4 states, assert every segment class and the exact label; include the literal `rail("deploy", RailState::Waiting).1 == "deploy 5/6, awaiting you"`), `rail_finished_and_unknown_stages`, `rail_state_from_status_and_runner` (the 7 AC5 cases), `badge_class_matches_design_system` (the 11 AC9 cases).
Command: `cargo test --locked -p dtech-aidlc-web --lib format::tests`.

**2. Rail and stepper CSS + CSS test (`tailwind.css`, `monitor/server.rs` tests).** Layer: web style. Can run in parallel with step 1 (separate worktree; no shared file).
- In `@layer components` of `crates/web/style/tailwind.css`, after `.chip`, add the `.rail` and `.stepper`/`.step` rules from `docs/design/tokens.css:170-191` with P1 names: `--surface-3` → `--color-surface-3`, `--surface-2` → `--color-surface-2`, `--surface` → `--color-surface`, `--border` → `--color-border`, `--accent` → `--color-accent`, `--err` → `--color-err`, `--warn` → `--color-warn`, `--subtle` → `--color-subtle`, `--muted` → `--color-muted`, `--st-<x>` → `--color-st-<x>`, `--r-md` → `--radius-md`; `--font-mono` and the local `--c` stay. Selectors: `.rail`, `.rail i`, `.rail i.done`, `.rail i.cur`, `.rail i.blocked`, `.rail i.wait`, `.rail i:nth-child(1..6){--c:…}`, `.stepper`, `.step`, `.step::before`, `.step.done::before`, `.step.cur`, `.step.cur::before`, `.step .n`, `.step .t`, `.step .s`, `.step:nth-child(1..6){--c:…}`. Do not delete `.dot*` / `.badge-ok` / `.badge-err` yet (still used until step 7).
- `tailwind_classes_match_design` (`crates/web/src/monitor/server.rs:1224`): add the selectors `.rail`, `.rail i`, `.rail i.done`, `.rail i.cur`, `.rail i.wait`, `.rail i.blocked`, `.stepper`, `.step`, `.step.done`, `.step.cur` to the required list; change the `var(--x)` assertion to `default.contains_key(name) || css.contains(&format!("{name}:"))` (a custom property the file itself declares, here `--c:`), message unchanged in spirit. Nothing else in the file changes; CSP tests are not touched.
Command: `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design` (proves the classes exist and every `var()` resolves; first run it before the CSS edit to see the new selectors fail).

**3. `StageRail`, `Stepper`, `Badge` components (`mod.rs`; test-first).** Layer: web UI adapter, components. Depends on step 1.
- `#[component] pub fn StageRail(#[prop(into)] stage: String, state: RailState)`: `let (segs, label) = rail(&stage, state);` renders `<div class="rail" role="img" aria-label=label>` with six `<i class=c></i>` (`segs.map(...)` / `collect_view`).
- `#[component] pub fn Stepper(#[prop(into)] stage: String, state: RailState, rows: Vec<Value>)`: `<ol class="stepper list-none m-0 p-0">` with one `<li>` per `STAGES[i]` zipped with `rail(&stage, state).0[i]`: rail `done` → `class="step done"`; `cur`/`wait`/`blocked` → `class="step cur"` and `aria-current="step"` (`Option<&str>`, absent otherwise); `""` → `class="step"`. Children: `<div class="n">{format!("{:02}", i + 1)}</div>`, `<div class="t">{stage}</div>`, `<div class=s_class>{status line}</div>` where the status line is the row (found by `r["stage"] == STAGES[i]`) `status`, plus `" · <policy>"` when `policy` is a non-empty string, and `s_class` is `"s text-warn"` for `wait`, `"s text-err"` for `blocked`, else `"s"` (all literals, so Tailwind's scan sees them).
- `#[component] pub fn Badge(#[prop(into)] state: String)`: `label = if state.is_empty() { "pending" } else { state }`; `<span class=badge_class(&label)>{label}</span>`.
- `#[cfg(all(test, feature = "ssr"))] mod tests` at the end of `mod.rs`, using the existing `render(Mode::Hub, || ui! { … })` helper (not `view!`): `stage_rail_deploy_waiting_renders_six_segments_and_label` (AC3: `class="ui rail"`-or-equivalent containing `rail`, `role="img"`, `aria-label="deploy 5/6, awaiting you"`, `matches("<i").count() == 6`, the fifth `<i` carries `wait`), `stepper_deploy_waiting_marks_four_done_and_current` and `stepper_build_current_marks_two_done` (AC7: six `<li`, class checks per item, `aria-current="step"` once, `text-warn` on the fifth `.s`; split the HTML on `<li` to check per item), `badge_empty_state_shows_pending` and `badge_running_is_info_live` (AC10).
Command: `cargo test --locked -p dtech-aidlc-web --lib app::tests`.

**4. Board card and Task table use the rail and badge (`board.rs`).** Layer: web UI adapter, pages. Depends on step 3.
- `TaskCard` (`board.rs:210`): replace `<StageDots stage=…/>` with `<StageRail stage=text(&i["stage"]) state=rail_state(&text(&i["status"]), &text(&i["runner"]))/>` (`intents_detail.runner` is the runner state string or null; `text(null)` is `""`).
- Delete `StageDots` (`board.rs:253-271`).
- `TaskView` intents table (`board.rs:495`): Stage cell → `<td><div class="flex items-center gap-2"><StageRail stage=… state=…/><span class="text-xs text-muted">{stage}</span></div></td>`; Status cell → `<td><Badge state=…/></td>` with the runner state when non-empty, else the stage status.
- Imports: `use super::format::{dur, full, rail_state, short, STAGES}` (keep `STAGES` only if still used: `AiLines` uses it), `use super::{…, Badge, StageRail}`.
Proof: `cargo build --locked -p dtech-aidlc-web` and `cargo test --locked -p dtech-aidlc-web` green; `grep -rn StageDots crates/` empty; `grep -n "<StageRail" crates/web/src/app/board.rs` shows the TaskCard and TaskView calls.

**5. Intent header Stepper, stage and runner badges (`board.rs`).** Layer: web UI adapter, pages. Depends on step 3; same file as step 4, so run after it.
- `IntentView` body (`board.rs:606-622`): compute `rows = rows_of(&s["stages"])`, `cur_status = rows.iter().find(|r| r["stage"] == s["stage"]).map(|r| text(&r["status"])).unwrap_or_default()`, `state = rail_state(&cur_status, &text(&s["runner"]["state"]))`, and render `<Stepper stage=text(&s["stage"]) state rows/>` before `{info}`, outside the Stages/Telemetry `<Show>`, so both views show it.
- `StagesTab` (`board.rs:666-678`): delete `status_class`; the status line becomes `<span><Badge state=status/></span>` (the wrapper keeps the badge from stretching in the flex column). The six cards, "View artifact", revision, note and `ExtBadges` stay (Q1).
- `RunnerPanel` (`board.rs:842`): `<span class="font-semibold" class:err=blocked>…</span>` → `<Badge state=text(&run["state"])/>`; `blocked` stays for the Retry button.
Proof: `cargo test --locked -p dtech-aidlc-web` green; `grep -n "<Stepper" crates/web/src/app/board.rs` shows exactly one call (IntentView); `grep -c "<Badge" crates/web/src/app/board.rs` ≥ 3; `grep -nE 'status_class|class:err=blocked' crates/web/src/app/board.rs` empty; `grep -n "<ExtBadges\|View artifact" crates/web/src/app/board.rs` still present.

**6. Monitor progress drives the rail; session outcome is a badge (`format.rs`, `monitor.rs`; test-first).** Layer: web UI adapter. Depends on steps 1 and 3; can run in parallel with steps 4-5 (separate worktree, no shared file) but is small enough to run after them.
- Update `progress_and_change_like_app_js` first to the new shape: plan approved + design started → `("design", RailState::Current, "design 2/6")`; maintain approved + `intent.closed` → `("closed", RailState::Done, "done 6/6, closed")`; maintain approved alone → `("done", RailState::Done, "done 6/6")`. The `change(...)` assertions stay.
- `progress` returns `(&'static str, RailState, String)`: rail stage = `"closed"` when an ok `intent.closed` exists, else `"done"` when the current stage is maintain and approved/skipped, else `STAGES[c]`, else `""` (no stage event); state = Done when the current stage is approved or skipped, else Current (Q3); the label logic is unchanged. Update its doc comment.
- `monitor.rs:822-836`: `let (stage, state, label) = progress(&refs);` and the cell becomes `<td><div class="flex items-center gap-2"><StageRail stage state/><span class="label">{label}</span></div></td>`; the `dots` line and the inline `<ol>` go. `STAGES` stays imported (used at lines 120, 278, 363).
- `monitor.rs:904`: `<span class=if oc == "error" {…}>{oc.clone()}</span>` → `<Badge state=oc.clone()/>`.
Command: `cargo test --locked -p dtech-aidlc-web --lib format::tests::progress_and_change_like_app_js`, then `cargo test --locked -p dtech-aidlc-web`.

**7. Remove the v3 classes (`extensions.rs`, `tailwind.css`, `server.rs` test).** Layer: web UI adapter and style. Depends on steps 4-6 (last users of `.dot*` and `.badge-ok/-err` gone).
- `extensions.rs:247-249`: `"badge-ok"` → `"badge ok plain"` (both H and R markers), `"badge-err"` → `"badge err"`. Nothing else.
- `tailwind.css`: delete `.dot`, `.dot-done`, `.dot-current`, `.badge-ok`, `.badge-err` (lines 178-180, 190-191).
- `tailwind_classes_match_design`: add `.dot {`, `.dot-done {`, `.dot-current {`, `.badge-ok {`, `.badge-err {` to the `gone` list. *Deviation (found while building):* the last four are written as `concat!(".dot", "-done {")` and so on, with a one-line comment. Written as plain literals they sit in `crates/web/src/monitor/server.rs`, so the AC4 and AC11 greps over `crates/web/src` (which must print nothing) would match them. The strings the test checks are unchanged.
Command: `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design`; then the AC4 and AC11 greps (see Proof) print nothing.

**8. Gate and visual check.** No code change unless a check fails (a fix goes in its own commit naming the step it fixes). Run the full gate and take the screenshots listed under Proof; the screenshots go in a scratch directory and into the PR description, never into the repo.

Parallelism: steps 1 and 2 in parallel; steps 4-5 and step 6 in parallel after step 3. The diff is small, so a single worktree run in order 1-8 is the default; parallel worktrees only save minutes.

## Files touched

- `crates/web/src/app/format.rs` — `RailState`, `rail`, `rail_state`, `badge_class`; `progress` returns rail stage, state and label; tests (steps 1, 6).
- `crates/web/src/app/mod.rs` — `StageRail`, `Stepper`, `Badge` components and their SSR tests (step 3).
- `crates/web/src/app/board.rs` — `StageDots` and `status_class` deleted; `TaskCard`, `TaskView`, `IntentView`, `StagesTab`, `RunnerPanel` call sites (steps 4, 5).
- `crates/web/src/app/monitor.rs` — intents row rail and session outcome badge (step 6).
- `crates/web/src/app/extensions.rs` — three class strings at lines 247-249 (step 7).
- `crates/web/style/tailwind.css` — add `.rail`, `.stepper`, `.step` rules; delete `.dot*`, `.badge-ok`, `.badge-err` (steps 2, 7).
- `crates/web/src/monitor/server.rs` — tests only: `tailwind_classes_match_design` selectors, gone list, declared-custom-property rule (steps 2, 7).
- `.dtech-aidlc/intents/v4-ui-p2-stage-rail-stepper-and-status-b/plan.md` — only if the build deviates from this plan.

## Risks

What could break:
- **CSP (critical).** A hue or width passed from Rust as a `style` would break the frozen CSP. Every colour comes from `.rail i:nth-child(n)` / `.step:nth-child(n)` setting `--c` in CSS. `app_sources_are_csp_safe` also fails on a `view! {` or `style=` written in the new `mod.rs` tests, so tests use `ui!` and never mention those strings. The CSP constant, `page_csp` and the CSP tests are not edited (AC13).
- **Test relaxation.** The `var(--x)` check now accepts names declared in `tailwind.css` itself. Kept to `css.contains("{name}:")`, so a misspelt token (`--color-st-buld`) still fails because nothing declares it.
- **`progress` return type.** Only callers are `monitor.rs:822` and its own test (the CLI has its own `progress` in `crates/cli/src/monitor.rs`, untouched). A closed intent with no stage events now shows six done segments instead of six empty ones; this matches the spec's "a closed intent shows all segments done".
- **Visible behaviour changes on purpose.** Task table Status shows the runner state when there is one (spec R6). Monitor session outcomes other than `ok`/`error` (if any) change from the green badge to the neutral one, since `badge_class` maps unknown states to `badge`.
- **Global class collisions.** `badge err` also matches the v3 `.err` utility (same colour and weight, no fight). `.done`, `.cur`, `.wait`, `.blocked`, `.n`, `.t`, `.s` exist only as compound selectors under `.rail i` / `.step`; there is no global rule with those names today (checked `tailwind.css`).
- **Layout.** `.rail` is a grid with `min-width: 84px`; inside flex rows it sizes to 84px. The mockups' `width:96px` is dropped (spec). The badge inside a `flex-col` card is wrapped in a `<span>` so it does not stretch. Screenshots catch any surprise.
- **Hydrate build.** The new code compiles under `hydrate` too; CI also runs the wasm clippy, so the plan runs it locally.

Riskiest step: **step 3** (`Stepper`). It combines the rail mapping, the per-row status line, `aria-current` and the warn/err class, and is the only new component with conditional attributes; its SSR tests are written first. Step 2's test relaxation is second: reviewers should check it stays narrow.

Options considered and rejected:
- Passing stage hues from Rust (`style="--c:…"` as in the mockup comment) — breaks CSP; CSS `nth-child` does it with no Rust.
- A `Rail` trait or a separate `components.rs` / new crate — one implementation each, the spec says no new file; components sit next to `Card`/`Field`/`Modal`.
- A `BadgeVariant` enum — the output is a class string consumed only by `Badge`; a `&'static str` per state is the shortest form and keeps literals visible to Tailwind's scan.
- Replacing the six stage cards with the Stepper now — loses the only "View artifact", revision, note and `ExtBadges` UI before P4 (Q1).
- Showing awaiting-you/blocked on Monitor rails — Monitor rows come from usage events without runner state; P5 owns that data (Q3).
- Keeping `.badge-ok`/`.badge-err` for Extensions — leaves dead v3 classes; the three-string swap does not change the Extensions layout (Q4).
- Adding `width:96px` utilities to table rails — the spec defers it to P3/P5.

## Proof

Per step (each test states the behaviour it proves):
- Step 1 (test-first): `cargo test --locked -p dtech-aidlc-web --lib format::tests` — `rail_covers_six_stages_by_four_states` proves every segment class and aria label for 24 stage × state cases (AC1, AC-P2-02); `rail_finished_and_unknown_stages` proves done/closed are six done and unknown stages are empty (AC2); `rail_state_from_status_and_runner` proves the runner/status precedence (AC5); `badge_class_matches_design_system` proves one variant per state as in `design-system.html#status` (AC9, AC-P2-03).
- Step 2: `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design` proves each R7 selector has a rule and every `var()` resolves to a token or a declared custom property (AC12, first half).
- Step 3 (test-first): `cargo test --locked -p dtech-aidlc-web --lib app::tests` proves `StageRail` renders `rail`, `role="img"`, the label and six segments with `wait` fifth (AC3); `Stepper` marks done/cur/plain steps, one `aria-current="step"`, `text-warn` on the waiting step (AC7); `Badge` shows `pending` with neutral `badge` for an empty state and `badge info live` for `running` (AC10).
- Steps 4-5: build and `cargo test --locked -p dtech-aidlc-web` green; `grep -rn StageDots crates/` empty; `grep -n "<StageRail" crates/web/src/app/board.rs crates/web/src/app/monitor.rs` shows TaskCard, TaskView and (after step 6) Monitor (AC4); `grep -n "<Stepper" crates/web/src/app/board.rs` exactly one, in `IntentView`, and `StagesTab` still has "View artifact" and `<ExtBadges` (AC8).
- Step 6 (test-first): `cargo test --locked -p dtech-aidlc-web --lib format::tests::progress_and_change_like_app_js` proves the Monitor rail stage/state/label for in-progress, done and closed intents (AC6).
- Step 7: `grep -rnE 'class="dot"|dot-done|dot-current' crates/web/src crates/web/style` and `grep -rnE 'badge-ok|badge-err|status_class|class:err=blocked' crates/web/src crates/web/style` print nothing; `grep -c "<Badge" crates/web/src/app/board.rs` ≥ 3 and `grep -c "<Badge" crates/web/src/app/monitor.rs` ≥ 1 (AC4, AC11); `tailwind_classes_match_design` passes with the gone list (AC12).

Step 8, the plan's gate (all must exit 0, run from the repo root, in this order so the embedded-site tests run on the fresh build):
1. `cargo fmt --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo leptos build --release`
4. `cargo test --locked --workspace` (includes `pages_are_csp_safe`, `app_sources_are_csp_safe` unedited; then `cargo test --locked -p dtech-aidlc-web` so `site_css_is_csp_safe` runs against the embedded site, AC13)
5. CI parity: `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`
6. AC13 diff check: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` prints nothing.

Visual check (AC12 second half, AC15), dark and light, all files in a scratch dir (for example `$TMPDIR/p2-shots/`), never in the repo:
- Fixture: `export DTECH_AIDLC_HOME=<scratch>/home`; `dtech-aidlc init --hub <scratch>/hub --name "P2 check"`; in the hub `dtech-aidlc task new "P2 check"` and `dtech-aidlc start "<idea>" --task t-0001` three or more times; advance them with `dtech-aidlc approve`/`skip`/`report`/`close` so there is one intent mid-flow (Current), one with its stage `ready` (Waiting) and one closed. Blocked needs a runner state; show it only if it can be produced in the scratch hub without running `claude -p`, else say so in the PR.
- Serve: `target/release/dtech-aidlc-web --port 7431` with the scratch `DTECH_AIDLC_HOME`; confirm the startup line shows `runner: 0 queued` (nothing is run; stop if it is not 0). Take the token from the printed link.
- Capture with headless Chrome (`"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --remote-debugging-port=<p> --user-data-dir=<scratch>/chrome`) driven by a short Node 24 script in the scratch dir (global `WebSocket`, CDP `Page.navigate`, `Runtime.evaluate`, `Page.captureScreenshot`). Dark is the default; for light set `localStorage['dtech-aidlc.theme']='light'` on the app origin and reload; for the mockups set `document.documentElement.dataset.theme='light'`.
- Pairs (app page next to mockup, each dark and light): `/board` task card ↔ `docs/design/pages/board.html` (irow rails); `/board/task/t-0001` intents table ↔ `docs/design/pages/task.html`; `/monitor` intents row ↔ `docs/design/pages/monitor.html` (intents table); `/board/intent/<waiting id>` Stepper ↔ `docs/design/pages/intent.html` stepper. Check each rail segment shows its `--color-st-*` hue in both themes, the waiting segment is striped, badges use their variants.
- The screenshots go into the PR description at Deploy (AC15).

*Deviations in step 8 (found while building; no code change):*
- `cargo leptos build --release` links the server before the site files exist, so its binary has no embedded UI ("UI assets not embedded"). For the visual check the server was rebuilt afterwards with `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr` (the README's two-step install does the same thing).
- `task`-linked `start` enqueues every intent (`queued`, which spawns `claude -p`). So the fixture changed only the scratch `$DTECH_AIDLC_HOME/dtech-aidlc.db` `runner` rows: it deleted them (not managed) for the Current, Waiting and closed intents, and set one row to `blocked` (the runner leaves it alone) for the Blocked case. The server ran with `--no-run` ("runner: not started"), which is stricter than checking for "runner: 0 queued".
- `cargo test --locked --workspace` fails on one test, `dtech-aidlc-core` `github::tests::login_device_parses_code`. It fails the same way at the base commit df7f4a9 on this machine, and this change does not touch `crates/core` or `tests/fixtures`. Every other test binary passes (`--no-fail-fast`).

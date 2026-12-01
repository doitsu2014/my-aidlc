# Plan: Enhance UX/UI of monitor dashboard

## Steps
<!-- 1. Step — what changes. Mark steps that can run in parallel. -->

Each step is one commit: `enhance-ux-ui-of-monitor-dashboard: step N <name>`.

1. **Asset guard test, test first (R9, AC18, critical risks).** Add one `#[cfg(test)] mod tests` at the end of `rust-cli/monitor/http.rs` with two tests over the embedded `INDEX`, `APP_JS`, `APP_CSS`:
   - `assets_are_csp_safe`: fails on `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `style=`, `.style.`, `http://`, `https://`, `url(`, `@import`, or a `<script` tag without `src=` before its `>`.
   - `token_stays_in_the_header`: in `APP_JS`, every line that names `token` is a `//` comment, the `location.hash` read, or the `'Bearer ' + token` header. `APP_JS` has no `console.`, `localStorage`, `sessionStorage`. (Covers the token risk: no token in a link, `title`, `#msg` or the console.)
   Prove red first: run the tests on the current assets. `assets_are_csp_safe` fails, because the comment in `app.js` line 3 holds the word `innerHTML`. Then reword that comment ("No HTML string parsing anywhere") so both tests are green. Do not touch routes, headers, `CSP` or `ct_eq`.
2. **Test log fixture (parallel with step 1).** Write `.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl`, about 22 events with only today's fields (`v, ts, event, trace_id, span_id, stage, agent, model, via, origin, outcome, ms`). It stands in for F56 in every AC.
   - `full-loop-demo`: `intent.started`, then for each of the six stages `stage.next` and `gate.approved`, except `test`, which has `stage.skipped`; ends with `intent.closed`; 0 errors. Holds the event with `ts` `2026-12-01T08:52:27.272Z` (AC11). Gaps of seconds, minutes and over 1 hour, so all duration formats show (AC4).
   - `error-cases`: 7 events, all in `plan`, 5 with `outcome: "error"` (AC1, AC2 `plan 1/6`). Its planner events use `model: "opus"`; `full-loop-demo` planner uses `sonnet`, so one agent ran with two models (AC5, AC6 without a hand edit).
   - `no-such-intent`: 1 event, `outcome: "error"`, no `stage`, `agent` or `model` (unknown intent; tests "(no agent)" row and empty cells, AC16).
   - Mix `via: "mcp"` and `via: "cli"`.
   **Decision (default, change at review):** the owner's 56-event sample is not in the repo, so this synthetic file replaces F56. It keeps the three intent names and the error counts (5 and 1) from the spec. Every other expected number comes from the jq commands in the ACs run on this file, not from "56". F1000 = `for i in $(seq 50); do cat sample.jsonl; done | head -n 1000`. The file sits in the intent folder, not in `rust-cli/`, so the code diff stays the four Design files (AC20).
3. **Page layout (R1-R8 markup).** Rewrite `index.html` in the Design order: header (`h1`, `#tz`, `#auto`, `#refresh`, `#msg`), `#summary` (`#s-total`, `#s-errors`, `#s-rate`), a grid with `#intents` and `#agents`, `#filters` (`#trace`, `#f-outcome`, `#f-event`, `#f-agent`, `#f-text`, `#f-clear`, `#count`), `#timeline` (`hidden`, with an empty `<ol>`), `#events` inside `.scroll` with no Origin column. Still one `<script src="/app.js" defer>` and one `<link href="/app.css">`.
4. **Style (R7).** Rewrite `app.css` per Design "Style": theme variables (light, dark under `prefers-color-scheme`), 16 px base, styled controls with `:focus-visible`, `main` max-width 90rem, the two-table grid, `width: auto` tables in `overflow-x: auto` boxes, tabular numbers, sticky `#events thead th`, `.scroll` (70vh), `.has-error`, `ol.stages` with `done` / `current` / `todo` blocks, timeline `li.span` / `li.step`.
5. **app.js core: load, time, summary, events, filters, refresh state (R4, R5, R6, R8, R10).** Rewrite inside the IIFE: same token read and same `fetch('/api/events?limit=1000')`, no `&trace=`. Add `fmt(ts)` (`YYYY-MM-DD HH:MM:SS`, local), `#tz` text (`UTC+07:00` from `getTimezoneOffset`), duration format (`850 ms`, `12 s`, `14 m 38 s`, `2 h 5 m`), `load()` (skips when `#auto` is off unless called by `#refresh`; keeps chosen select values; `#msg` = `Updated <fmt(now)>`, plus "latest 1000 only" at exactly 1000), `render()`, `matches(e)`, `#summary`, `#events` (newest first, empty cells, `has-error` + `! error`), `#count`, `#f-clear`. DOM only through `createElement`, `textContent`, `className`, `hidden`, `new Option`.
6. **app.js intents table (R1).** `progress(list)` per the Rules (highest stage = current; ok `gate.approved` / `stage.skipped` marks it done; ok `intent.closed` adds "closed"). Render `ol.stages` (six `li` with `title`) plus text `plan 1/6` / `done 6/6`; error cell `! 5 errors` with row class `has-error`, `0` with no mark.
7. **app.js agents table (R3).** One row per (agent, model) in stage order, then model name; "(no agent)" row for events with no agent; Events, Errors, Time (ms) sums over all loaded events.
8. **app.js timeline (R2).** When `#trace` has a value: show `#timeline`; steps sorted by `ts` (stable sort keeps file order on ties); a `li.span` heading each time `span_id` changes (span name, start time, span length); each `li.step` shows time, `+gap`, event, agent, model, via, outcome, ms. Hidden when `#trace` is "all".
9. **Full check (all ACs).** Run every AC in the order below under "Test approach". Fix in the step's file and re-commit. Update this plan if any step changed.

**Build notes (what changed while building, 2026-12-01):**
- No commits. The owner asked the builder not to commit in this pass, so all steps sit in the working tree, uncommitted.
- Steps 5-8 were written as one rewrite of `app.js` (one small file), then checked part by part in the browser.
- `sample.jsonl` has 23 events. Beyond the list in step 2, it holds one designer `stage.reported` (so AC8 has a non-zero count) and one `stage.reported` error in `error-cases`. `test` has `stage.next` plus `stage.skipped`. `intent.closed` has no stage, as `intent.rs` writes it, so it lands in the "(no agent)" row with the `no-such-intent` event.
- `#events` is the section (it holds `.scroll` and the table), so `#events thead th`, `#events td` and `#events .scroll` all match. `#intents` and `#agents` are the tables.
- The Events `ms` cell uses the duration format (Design "Durations"); the Agents "Time (ms)" cell is the raw sum, so it compares to jq (AC5).
- The tables get a fresh `tbody` swapped in at once, so the `.scroll` box keeps its scroll position across the 5 s refresh (Risk "Refresh vs reading").
- The progress text adds ", closed" after an ok `intent.closed`, e.g. `done 6/6, closed`.

Parallel: steps 1 and 2 can run in parallel. Steps 3-8 share ids across `index.html`, `app.css` and `app.js`, and each file is small, so run them in order in one worktree. A second worktree costs more than it saves here.

## Files touched
<!-- path — reason -->

- `rust-cli/monitor/http.rs` — step 1: one test module only (AC18 guard, token guard). No change to routes, headers or `CSP`.
- `rust-cli/monitor/assets/index.html` — step 3: new layout.
- `rust-cli/monitor/assets/app.css` — step 4: rewrite.
- `rust-cli/monitor/assets/app.js` — step 1 (comment reword), steps 5-8: render rewrite.
- `.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl` — step 2: test log fixture (Decision, default). Not code, not served, not read by `cargo test`.

Not touched: `rust-cli/telemetry.rs`, `rust-cli/intent.rs`, `rust-cli/monitor/mod.rs`, `Cargo.toml`, MCP server, CLI. No new dependency, no new route, no new test harness.

## Test approach
<!-- Which test proves each step. Test-first for risky behavior. -->

**Automatic (every step 1 and 3-8):** `cargo test --locked monitor::http` (the two guard tests), then before step 9 the full `cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings`, as in CI.

**Test first, the two critical risks (step 1):**
- CSP regression: run `assets_are_csp_safe` before any rewrite and see it fail on the current `app.js` comment. Then also add `innerHTML`, `style="x"` and `<script>` one at a time to a scratch copy of an asset string inside a throwaway test run, see each one fail, and revert. Only then commit the green test.
- Token leakage: same method for `token_stays_in_the_header`: add a scratch line `$('msg').textContent = token` and `console.log(token)`, see it fail, revert.

**Browser checks (steps 3-8, and all of step 9).** Set-up per the spec, with `L` = `sample.jsonl` copied to `T/.dtech-aidlc/telemetry/events-2026-12-01.jsonl`, then `cargo run -- monitor --port 4567` in `T`. Read values from the DOM with the Orca browser (`orca-cli` skill). Expected numbers come from the jq commands in each AC run on `L`.

| Step | Proves | AC |
|---|---|---|
| 1 | assets keep CSP rules; token stays in the header | AC18 |
| 2 | `jq -s length L`, error counts 5 and 1, two planner models, a `stage.skipped`, an event with no agent | inputs for AC1-AC17 |
| 3 | page loads, console has no CSP violation, no Origin header | AC16, AC19 (console part) |
| 4 | 16 px, styled controls, sticky header, no page scroll at 1440 / 600 px, contrast light and dark | AC12, AC13, AC14, AC15 |
| 5 | summary, filters, count, clear, one time format, `#tz`, pause and refresh | AC7, AC8, AC9, AC10, AC11, AC17 |
| 6 | progress bar and error marks | AC1, AC2 |
| 7 | agent and model rows equal jq | AC5, AC6 |
| 8 | timeline count, order, span headings, gaps | AC3, AC4 |
| 9 | all of the above, plus constraints and speed | AC19 (`curl` 401 and CSP header), AC20 (`git diff --name-only main -- rust-cli` lists only the four files; `telemetry.rs` and `intent.rs` diff empty; jq key set unchanged), AC21 (F1000, DevTools Performance under 1 s) |

How step 9 ran the browser checks: the Orca browser's `eval` read the DOM and set controls (with `change` / `input` events); Orca `click` drove `#auto` and `#refresh`; `orca network` counted `/api/events` requests (AC17) and `orca console` showed no CSP error (AC19). AC15 used WCAG contrast computed from the computed colours, in light and dark (`set media`), not the DevTools contrast tool. AC21 used the Performance API (navigation and resource entries, plus timed `render()` calls), not the DevTools Performance panel. With the 23-event sample, AC9's clear check reads `Showing 23 of 23 events`.

AC11 needs a UTC+07:00 clock. On another zone, check the same rule with that zone's offset and say so in the test report.

Skipped: a JS unit test harness for `progress`, `matches` and `fmt`. It needs Node or a new file outside the four Design files. The jq-backed browser checks above cover the same rules. Add one when the logic grows.

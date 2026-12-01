# Spec: Enhance UX/UI of monitor dashboard

## Requirements
<!-- R1, R2, ... Each traces to the intent's Problem or Outcome. -->

- **R1 Intent overview.** Each row in the Intents table shows how far the intent went through the six stages (plan, design, build, test, deploy, maintain), and marks errors with a label and an icon, not only a number. Traces to: Outcome 1; Problem "Stage is plain text", "Errors are a number only". Signals 1, 2.
- **R2 Timeline of one intent.** When a person picks an intent, the page shows all of its events in time order. The page groups them by `span_id` (one group per stage) and shows the gap since the previous step. Traces to: Outcome 2; Problem "does not show the flow of one intent as a timeline"; runbook line 252 (gap before `gate.approved`). Signal 4.
- **R3 Agent and model view.** The page shows, for each agent, each model that ran it, with event count, error count and total `ms`. Traces to: Outcome 3; Problem "model per event, but not as one view per agent", "no time (ms) by stage, agent or model". Signals 7, 8.
- **R4 Filters.** A person can narrow the Events table by outcome, event name, agent and free text. The page shows "Showing X of Y events". One button clears all filters. Traces to: Outcome 4; Problem "No filter ... No search". Signal 5.
- **R5 Summary.** The page shows total events, error count and error rate. Traces to: Problem "No summary numbers". Signal 6.
- **R6 One time format.** Every time on the page uses one format and one time zone, and the page names the zone. Traces to: Outcome 5; Problem "raw UTC string while the header shows local time". Signal 3.
- **R7 Readable layout.** Body text 16 px. Styled buttons, selects and inputs. Sticky table header. No horizontal page scroll at 600 px and at 1440 px; no stretched columns at 1440 px. Readable light and dark themes (contrast at least 4.5:1). No Origin column, and empty cells instead of "-". Traces to: Outcome 6; Problem "unstyled controls", "text is small", "large gaps", "no sticky header", "many cells show -", "Origin always shows claude-session". Signals 9, 10, 11, 12.
- **R8 Refresh state.** The page shows when it last refreshed and lets a person pause the 5-second auto-refresh. Traces to: Problem "refreshes every 5 seconds"; open question 1.
- **R9 Constraints kept.** Read-only, 127.0.0.1 only, token required, current CSP unchanged, no new telemetry field or data source, existing tests pass. Traces to: intent "Constraints that stay true". Signal 13. **critical**
- **R10 Speed.** With 1000 events the page loads, and a filter responds, in under 1 second. Traces to: Problem "reads at most 1000 events". Signal 14.

## Design
<!-- Modules, files, interfaces, data changes. Fit the existing code. -->

### Files that change
| File | Change |
|---|---|
| `rust-cli/monitor/assets/index.html` | New page layout (sections below). Still one `<script src="/app.js" defer>` and one `<link href="/app.css">`. No inline script, no `style=` attribute. |
| `rust-cli/monitor/assets/app.css` | Rewrite: theme variables, 16 px base, styled controls, layout grid, sticky header, row and stage-bar classes. |
| `rust-cli/monitor/assets/app.js` | Rewrite of the render part. Same token handling and same `fetch('/api/events?limit=1000')` call. |
| `rust-cli/monitor/http.rs` | No change to routes, headers or `CSP`. Add one `#[cfg(test)]` test that checks the three embedded assets (see R9). |

No change to `rust-cli/telemetry.rs`, `rust-cli/intent.rs`, `rust-cli/monitor/mod.rs`, the MCP server, or the CLI. No new file is served (a new file would need a new route in `route()`). No new dependency, no CDN, no build step.

### Data flow (unchanged interface)
- The page calls `GET /api/events?limit=1000` with `Authorization: Bearer <token>` (token from the URL fragment, as now). `route()` in `http.rs` checks host, origin and token, then `telemetry::query()` reads the newest 1000 events from `.dtech-aidlc/telemetry/events-*.jsonl` (last 31 files), oldest first.
- Change from today: the page no longer sends `&trace=`. It fetches once and does all grouping and filtering in the browser on the in-memory array. Reason: every view counts from the same set, so the timeline step count always equals the Intents table count (signal 4).
- Fields used (all exist today): `ts, event, trace_id, span_id, stage, agent, model, via, origin, outcome, ms`. No new field.

### app.js structure
Plain functions inside the existing IIFE. Only `createElement`, `textContent`, `className`, `hidden`, `new Option`. No `innerHTML`, no `el.style`, no `setAttribute('style')`.
- `load()`: fetch, store `events`, rebuild the option lists of `#trace`, `#f-event`, `#f-agent` (keep the chosen value, as today), set `#msg` to `Updated <fmt(now)>`, then `render()`. Skips when `#auto` is not checked (the Refresh button always loads).
- `render()`: builds every view from `events` plus the current control values. Called by `load()` and by every control change (no request on filter change).
- `fmt(ts)`: one time format, `YYYY-MM-DD HH:MM:SS` in the browser's local time zone. Used for every time on the page, including `#msg`.
- `progress(list)`: stage position of one intent (rule below).
- `matches(e)`: the filter test (rule below).
- Durations (`ms`, gaps) show as `850 ms`, `12 s`, `14 m 38 s`, `2 h 5 m`.

### Page layout (index.html)
Top to bottom. `<main>` has `max-width: 90rem` and is centred.
1. **Header**: `h1`, `#tz` ("Times: local, UTC+07:00"), `#auto` checkbox "Auto-refresh (5 s)" (checked by default), `#refresh` button, `#msg` (`role="status"`).
2. **Summary** (`#summary`): three stat tiles, `#s-total` (events), `#s-errors` (errors), `#s-rate` (error rate, one decimal, `%`). Counted over all loaded events, not the filtered set.
3. **Two tables side by side** (CSS grid, `repeat(auto-fit, minmax(26rem, 1fr))`, so they stack on a narrow window):
   - `#intents`: Intent, Progress, Last event, Events, Errors.
   - `#agents`: Stage, Agent, Model, Events, Errors, Time (ms). One row per (agent, model) pair, in stage order, then model name. Events with no agent are one row "(no agent)". The Events column sums to `#s-total`.
4. **Filters** (`#filters`, one row, wraps on narrow windows): `#trace` (intent, existing id), `#f-outcome` (all / ok / error), `#f-event`, `#f-agent`, `#f-text` (`type="search"`), `#f-clear` button, `#count` ("Showing X of Y events").
5. **Timeline** (`#timeline`, `hidden` unless `#trace` has a value): an `<ol>` of the chosen intent's events, sorted by `ts` ascending (ties keep file order). A group heading (`li.span`) starts each time `span_id` changes: span name, start time, span length. Each step (`li.step`): time, gap since the previous step (`+14 m 38 s`), event, agent, model, via, outcome, ms.
6. **Events** (`#events`): Time, Event, Intent, Stage, Agent, Model, Via, Outcome, ms. Newest first. Inside a `.scroll` box (`max-height: 70vh; overflow: auto`) so the header can stick and a wide table scrolls inside its box, not the page.

### Rules
- **Stage progress (`progress`)**: telemetry only. Take the highest stage (by the six-stage order) that any event of the intent names = *current*. Every stage before it = *done*. The current stage is also *done* if it has an ok `gate.approved` or ok `stage.skipped`. Later stages = *todo*. An ok `intent.closed` adds the label "closed". Render: an `<ol class="stages">` of six `<li>` (classes `done`, `current`, `todo`, each with `title` = stage name) plus text, e.g. `design 2/6` or `done 6/6`. Done = filled block, current = outlined block, todo = faint block, so shape, not colour alone, tells the state. With the sample: `full-loop-demo` shows 6/6 done; `error-cases` shows `plan 1/6`.
- **Error marking**: an intent row with errors > 0, and an event row with `outcome == "error"`, gets class `has-error`: a 4 px left border in the error colour, and the cell text `! 5 errors` / `! error` in the error colour, bold. A row with 0 errors shows `0` with no mark.
- **Filter (`matches`)**: all filters AND together, and AND with `#trace`. Free text: case-insensitive substring over `event, trace_id, span_id, stage, agent, model, via, origin, outcome` joined with spaces (missing fields as empty). `#f-clear` resets all five controls. `#count` shows the number of rendered rows of `#events tbody`.
- **Missing values**: an empty cell, not "-".

### Style (app.css)
- `:root { color-scheme: light dark; font: 16px/1.5 system-ui, sans-serif }`. No text below 14 px (stage labels 14 px; body and table text 16 px).
- Theme variables, light by default, dark under `@media (prefers-color-scheme: dark)`:

  | Variable | Light | Dark | Contrast on bg |
  |---|---|---|---|
  | `--bg` | `#ffffff` | `#191919` | - |
  | `--text` | `#191919` | `#efefef` | 17.6 / 15.3 |
  | `--muted` | `#595959` | `#a8a8a8` | 7.0 / 7.4 |
  | `--error` | `#b3261e` | `#ff8a80` | 6.5 / 7.7 (5.9 / 6.8 on surface-2) |
  | `--border` | `#d0d0d0` | `#3a3a3a` | - (lines only) |
  | `--surface-2` | `#f4f4f4` | `#242424` | - (tiles, controls, sticky header) |
- Controls (`button, select, input`): `font: inherit`, padding `.4rem .7rem`, 1 px `--border`, radius 6 px, `--surface-2` background, visible `:focus-visible` outline.
- Tables: `width: auto` (no stretch), `white-space: nowrap`, numbers right-aligned with `font-variant-numeric: tabular-nums`. Each table sits in a box with `overflow-x: auto`.
- `#events thead th { position: sticky; top: 0; background: var(--surface-2) }`.

### Decisions (default, change at review)
1. **Stage progress comes from telemetry events only**, not `state.json`. Reason: `state.json` would be a new data source for the monitor, which the intent puts out of scope without the owner's decision. Limit: an intent whose events fall outside the newest 1000 shows a partial bar.
2. **Time zone: the browser's local time**, one format `YYYY-MM-DD HH:MM:SS`, with the UTC offset named in the header (`#tz`). Seconds only; gaps use the full `ms` value. The raw ISO string is not shown.
3. **Keep the 1000-event limit.** No server change. When the page gets exactly 1000 events, `#msg` adds "latest 1000 only". Reading older days needs no new code later (`limit` already accepts up to 5000).
4. **Remove the Origin column.** The value is still in the data and the free-text filter still matches it.
5. **Agent with several models: one row per (agent, model) pair** in `#agents`, each with its own counts and ms. No "latest model wins" rule.
6. **Keep the 5-second auto-refresh, add a pause checkbox** (`#auto`, on by default), and show the last refresh time. Theme follows the OS setting (`prefers-color-scheme`); no manual theme switch.
7. **No charts.** Stat tiles and tables carry every number the intent asks for; a six-block CSS bar shows stage progress. Charts add code and need inline styles or a library, which the CSP and the intent rule out.

Skipped: clicking an intent row to open its timeline (the `#trace` select does it), sorting by column, highlighting the longest gap. Add when a user asks.

## Diagrams
<!-- Mermaid code blocks. Use case for actors and goals; sequence for each new or changed flow.
     Add class / ER / state only when the design changes them. If none fit, write "none" and why. -->

Use case (Mermaid has no use-case type; a flowchart stands in):

```mermaid
flowchart LR
  user([Person running dtech-aidlc monitor])
  user --> uc1[See intents, stage progress, errors<br/>#intents, #summary]
  user --> uc2[Follow one intent in time order<br/>#trace, #timeline]
  user --> uc3[See which model ran each agent<br/>#agents]
  user --> uc4[Find events by outcome, event, agent, text<br/>#filters, #events]
  user --> uc5[Pause or refresh<br/>#auto, #refresh]
```

Sequence: page load and refresh (changed: no `&trace=`, one render for all views).

```mermaid
sequenceDiagram
  actor P as Person
  participant B as Browser (app.js)
  participant H as http.rs route()
  participant T as telemetry::query()
  participant F as events-*.jsonl
  P->>B: open http://127.0.0.1:port/#token=...
  B->>H: GET / , /app.css , /app.js
  H-->>B: index.html, app.css, app.js (same CSP header)
  loop every 5 s while #auto is checked, or on #refresh
    B->>H: GET /api/events?limit=1000 (Authorization: Bearer token)
    H->>H: check Host, Origin, token (401 if wrong)
    H->>T: query(root, "limit=1000")
    T->>F: read newest 31 files
    F-->>T: lines
    T-->>H: {"events": [...newest 1000, oldest first]}
    H-->>B: 200 JSON
    B->>B: load(): store events, rebuild options, #msg = Updated fmt(now)
    B->>B: render(): #summary, #intents, #agents, #timeline, #events, #count
  end
```

Sequence: filter or pick an intent (new: no request).

```mermaid
sequenceDiagram
  actor P as Person
  participant B as Browser (app.js)
  P->>B: change #trace, #f-outcome, #f-event, #f-agent or #f-text
  B->>B: render(): rows of #events where matches(e)
  B->>B: #count = Showing X of Y events
  alt #trace has a value
    B->>B: #timeline shown: steps sorted by ts, grouped by span_id, gaps
  else
    B->>B: #timeline hidden
  end
  P->>B: click #f-clear
  B->>B: reset all five controls, render() shows Y of Y
```

State: stage block in the Progress column (new derived state, computed by `progress`).

```mermaid
stateDiagram-v2
  [*] --> todo
  todo --> current: an event of this intent names this stage (highest so far)
  current --> done: ok gate.approved or ok stage.skipped for this stage
  current --> done: an event names a later stage
  done --> [*]
```

Class / ER: none. No data model, struct or file format changes.

## Acceptance criteria
<!-- AC1 (R1): Given / When / Then, or command + expected result. -->

Set-up for all checks. `T` is a temp project. `F56` is the owner's sample log (56 events, 3 intents: `full-loop-demo`, `error-cases`, `no-such-intent`). `F1000` is made with `for i in $(seq 18); do cat F56; done | head -n 1000 > F1000`. Copy one of them to `T/.dtech-aidlc/telemetry/events-2026-12-01.jsonl`, then run `dtech-aidlc monitor --port 4567` in `T` and open the printed URL. `L` = that `.jsonl` file. "Page value" means read from the DOM (DevTools console or the Orca browser).

- **AC1 (R1)**: Given F56. When the page loads. Then rows `error-cases` and `no-such-intent` in `#intents` have class `has-error` and show `! 5 errors` and `! 1 error`; row `full-loop-demo` has no `has-error` and shows `0`. The counts equal `jq -s 'group_by(.trace_id)|map({t:.[0].trace_id,n:length,e:(map(select(.outcome=="error"))|length)})' L`.
- **AC2 (R1)**: Given F56. Then the `full-loop-demo` row has 6 `li.done` in `ol.stages` and the text `done 6/6`; the `error-cases` row has 1 `li.current` (title `plan`), 5 `li.todo`, and the text `plan 1/6`.
- **AC3 (R2)**: Given F56. When `#trace` = `full-loop-demo`. Then `#timeline` is visible; the count of `#timeline li.step` equals that row's Events value in `#intents`; step times are in ascending order; a `li.span` heading appears each time `span_id` changes. When `#trace` = all, `#timeline` is hidden.
- **AC4 (R2)**: Given F56 and the `full-loop-demo` timeline. Then the gap shown on each `gate.approved` step equals its `ts` minus the previous step's `ts` (check 2 steps by hand against L).
- **AC5 (R3)**: Given F56. Then each `#agents` row (Agent, Model, Events, Errors, Time ms) equals `jq -s 'group_by([.agent,.model])|map({a:.[0].agent,m:.[0].model,n:length,e:(map(select(.outcome=="error"))|length),ms:(map(.ms)|add)})' L`, and the Events column sums to `jq -s length L`.
- **AC6 (R3)**: Given a copy of F56 where one `dtech-aidlc-planner` line has `"model":"opus"` instead of `"sonnet"`. Then `#agents` shows two planner rows, one per model, and their Events values sum to the planner total from jq.
- **AC7 (R4)**: Given F56. When `#f-outcome` = error. Then `#events tbody tr` count = `jq -s 'map(select(.outcome=="error"))|length' L`, and `#count` shows the same X.
- **AC8 (R4)**: Given F56. When `#f-event` = `stage.reported` and `#f-agent` = `dtech-aidlc-designer`. Then the row count = `jq -s 'map(select(.event=="stage.reported" and .agent=="dtech-aidlc-designer"))|length' L`.
- **AC9 (R4)**: Given F56. When `#f-text` = `DEMO`. Then the row count = `jq -s 'map(select([.event,.trace_id,.span_id,.stage,.agent,.model,.via,.origin,.outcome]|map(.//"")|join(" ")|ascii_downcase|contains("demo")))|length' L`. When `#f-clear` is clicked, all five controls reset and `#count` shows `Showing 56 of 56 events`.
- **AC10 (R5)**: Given F56. Then `#s-total` = `jq -s length L`, `#s-errors` = `jq -s 'map(select(.outcome=="error"))|length' L`, and `#s-rate` = errors / total x 100, rounded to one decimal, with `%`.
- **AC11 (R6)**: Given F56 and a laptop at UTC+07:00. Then every time text on the page (`#events`, `#intents`, `#timeline`, `#msg`) matches `^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$` after its label, no text node on the page ends in `Z` and matches the ISO pattern, `#tz` reads `UTC+07:00`, and the event with `ts` `2026-12-01T08:52:27.272Z` shows `2026-12-01 15:52:27`.
- **AC12 (R7)**: `getComputedStyle(document.body).fontSize` and `getComputedStyle(document.querySelector('#events td')).fontSize` are `16px`. `#refresh`, `#trace` and `#f-text` have a non-default border, padding and background (computed values equal the CSS in Design).
- **AC13 (R7)**: Given F1000. When `#events .scroll` is scrolled down 2000 px. Then the top of `#events thead th` equals the top of the `.scroll` box (header still visible).
- **AC14 (R7)**: At window width 1440 px and 600 px: `document.documentElement.scrollWidth <= window.innerWidth`. At 1440 px, `#intents` and `#events` are narrower than their containers or have no column wider than its widest cell + 2 rem (no stretched gaps; screenshot check).
- **AC15 (R7)**: In light and in dark (DevTools "Emulate prefers-color-scheme"), the computed contrast of `color` on the page background is at least 4.5:1 for `body`, a `--muted` cell and a `has-error` cell. (Values in the Design table; check with the DevTools contrast tool.)
- **AC16 (R7)**: `#events thead` has no "Origin" header, and an event with no `model` shows an empty cell (no "-").
- **AC17 (R8)**: When `#auto` is unchecked, no `/api/events` request is made for 15 s (DevTools Network). When `#refresh` is clicked, one request is made and `#msg` shows `Updated <time>` in the AC11 format. When `#auto` is checked again, requests resume every 5 s.
- **AC18 (R9)**: `cargo test` passes, including the new test in `rust-cli/monitor/http.rs` that fails if `index.html`, `app.js` or `app.css` contains any of: `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `style=`, `.style.`, `http://`, `https://`, `url(`, `@import`, or a `<script` tag without `src=`.
- **AC19 (R9)**: `curl -s -o /dev/null -w '%{http_code}' -H 'Host: 127.0.0.1:4567' http://127.0.0.1:4567/api/events` prints `401`. `curl -sI http://127.0.0.1:4567/ | grep -c "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'"` prints `1`. With the page open, the DevTools console shows no CSP violation, and the Network panel shows only requests to `127.0.0.1:4567`.
- **AC20 (R9)**: `git diff --name-only main` lists only the four files in Design. `git diff main -- rust-cli/telemetry.rs rust-cli/intent.rs` is empty. After using the page, `jq -s 'map(keys)|add|unique' L` is the same as before.
- **AC21 (R10)**: Given F1000. Then the time from navigation start to the first full render (DevTools Performance) is under 1 s, and typing one character in `#f-text` updates `#events` in under 1 s (Performance panel, one interaction).

## Risks
<!-- Security, data, compatibility. Mark regulated / critical items. -->

- **critical - CSP regression.** The CSP has `require-trusted-types-for 'script'; trusted-types 'none'` and `style-src 'self'`. Any `innerHTML`, inline `<script>`, `style=` attribute or `el.style` write breaks the page or weakens it. Mitigation: DOM building only with `createElement`/`textContent`/classes; AC18 test guards the assets; AC19 checks the header and the console. Human review needed before merge.
- **critical - token handling.** The token stays in the URL fragment and the `Authorization` header only. The new code must not put it in a link, a `title`, `#msg` or the console. No change to `route()` or `ct_eq`. AC19 checks the 401.
- **Data.** No new field, event or file is read or written (AC20). Free-text search runs in the browser only; nothing goes back to the server. Titles, notes and artifact text are still not in the log, so the page cannot show them.
- **Partial view.** The page sees only the newest 1000 events. An older intent can show a partial progress bar or a short timeline. `#msg` says "latest 1000 only" when the cap is hit. Decision 3 can raise `limit` later with no server change.
- **Time zone.** Local time makes two people in different zones see different clock values. `#tz` names the offset. Across a DST change, `#tz` shows today's offset while older rows use their own correct local time.
- **Refresh vs reading.** A re-render every 5 s can move the view. Mitigation: control values are kept across loads; `#auto` lets a person pause.
- **Compatibility.** Uses only `position: sticky`, CSS grid, `prefers-color-scheme`, `type="search"` and `Intl`-free date getters, all in current Chrome, Firefox and Safari. No browser support change for the CLI. The JSON API is unchanged, so any other reader of `/api/events` is not affected.
- **Stage rule mismatch.** `progress` is a rule over events, not the real `state.json`. If the owner later wants exact state, that is a new data source (Decision 1). Not regulated.

## Skills applied
<!-- Skill names (and versions if known), or "none". -->

- `dataviz` (bundled skill, Claude Code 2.1.333): form choice (stat tiles and tables, no chart, for headline numbers and many classes); status colour never alone (icon + label + border for errors); text in text colours, not series colours; selected dark-mode values checked against the dark surface; contrast 4.5:1 for body text; table view first. Base surfaces and text inks taken from its reference palette (`#ffffff`/`#191919`, `#191919`/`#efefef`); its critical red (`#dc3c3d`, 4.41:1) is below 4.5:1 on white, so the error text uses darker `#b3261e`. No categorical palette, so the palette validator does not apply.
- `ponytail` (full, session mode): no framework, no new files, no new route, no chart library; one fetch and in-browser grouping; one guard test for the assets; skipped extras listed under Design.
- No organization security, brand, compliance or architecture skill exists in this workspace. Security rules come from the intent constraints and the `CSP` in `rust-cli/monitor/http.rs`.

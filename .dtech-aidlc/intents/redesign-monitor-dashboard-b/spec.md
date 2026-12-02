# Spec: Redesign monitor dashboard

## Requirements

Each R traces to the intent's Problem (P) or Outcome (O).

- **R1 Layout and theme** (P: plain theme; O: looks like the reference board). The page is a two-column grid: a 264 px sidebar and a main column. Dark is the default (`#060606`, accent `#5fe08a`). Light follows the OS setting. Cards have a gradient. Numbers use `"JetBrains Mono", ui-monospace, Menlo, monospace`. No font is loaded. No theme button (see Open question 3).
- **R2 Chart.js, same origin** (P: no charts; constraint: no CDN). One vendored file, `chart.umd.min.js` (Chart.js 4.6.2), is embedded with `include_str!` and served on a new route `/chart.umd.min.js`. No other library, no new crate.
- **R3 Four tiles** (P: tiles show no trend; O: totals and up/down). Tiles: Sessions, Agent time, Tokens, Errors. Each has a number, a Chart.js sparkline (`<canvas>`) and a % change against the previous equal period.
- **R4 Range picker** (P: no time filter; O: limit the page to 7, 30 or 90 days). Buttons 7d, 30d, 90d, All. The range filters tiles, chart, sidebar counts and all tables by `ts` in the browser. Default: 30d.
- **R5 Stacked area chart** (P: no charts; O: spread over agents or stages). One Chart.js stacked area chart with an Agent time / Tokens toggle and an Agent / Stage switch.
- **R6 Sidebar** (O: see every intent, its colour and stage progress without scrolling). The sidebar lists every intent in the loaded data with a colour dot and stage progress. A click sets the existing Intent filter.
- **R7 Sessions table** (O: find a session and see its outcome). Each row has an outcome badge. A search box hides rows that do not match.
- **R8 More data** (P: page reads at most 1000 events). The page asks for `limit=5000` and shows a note when 5000 events come back.
- **R9 Security stays** (O: all current rules hold). CSP is unchanged. `assets_are_csp_safe` keeps the full ban list for `index.html`, `app.js`, `app.css`, and gives the vendored file its own check. Chart.js works under the CSP with no console errors. The page stays read-only on 127.0.0.1 with the per-run token.
- **R10 Current behaviour stays** (constraint). The 9-column table `id="intents"` stays. Filters, timeline, events table, agents table, token header rule and 5 s refresh stay.
- **R11 Credit.** Chart.js keeps its own MIT banner; the page footer reads `Charts: Chart.js (MIT).`
- **R12 Generated CSS** (constraint). `tailwind.css` is the source. `app.css` is rebuilt and committed. Its first line stays the Tailwind banner.
- **R13 Proof with data** (signal 1). A small script makes about 60 days of fake events. The page loaded with it is compared with the reference board's `board.png`. Then one check with this repo's real data.

## Design

### Files changed

| File | Change |
|---|---|
| `rust-cli/monitor/assets/chart.umd.min.js` | New. Chart.js 4.6.2 `dist/chart.umd.min.js`, unchanged bytes (212 619 B, sha256 `3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113`). |
| `rust-cli/monitor/http.rs` | `const CHART_JS = include_str!("assets/chart.umd.min.js")` after `APP_CSS` (line 23). New route arm `("/chart.umd.min.js", None)` in `route()` (line 330 area), content type `text/javascript; charset=utf-8`, no auth (same as `/app.js`). `CSP` (line 19) is not touched. Tests change (see below). |
| `rust-cli/monitor/assets/index.html` | New markup (sidebar, range picker, 4 tiles, chart card, sessions card with search). `<script src="/chart.umd.min.js" defer>` goes before `/app.js` (deferred scripts run in order). `<table id="intents">` keeps 9 `<th>`. |
| `rust-cli/monitor/assets/app.js` | New code for range, tiles, sparklines, chart, sidebar, badges, search. `limit=5000`. |
| `rust-cli/monitor/assets/tailwind.css` | New theme variables and component classes. |
| `rust-cli/monitor/assets/app.css` | Generated. |
| `.dtech-aidlc/intents/redesign-monitor-dashboard-b/make-sample.mjs` | New. Sample data script (R13). Not shipped in the binary. |
| `CHANGELOG.md`, `docs/runbook.md` (monitor paragraph, about line 258) | One entry each: new look, range picker, route, `limit=5000`. The version bump (2.3.0, minor) follows the repo's release step. |

No change to `Cargo.toml` dependencies, `telemetry.rs`, `store.rs`, `session_usage.rs`, or the API. The binary grows by about 207 KB.

### Colours (R1, one source of truth)

Colours live in `tailwind.css` as CSS variables. `app.js` reads them with `getComputedStyle(document.documentElement)` and never hard-codes a colour. This keeps light and dark in one place and needs no `.style.`.

- `@theme static` holds the dark values (default). `@layer base { @media (prefers-color-scheme: light) { :root {...} } }` holds the light values. `color-scheme: dark light`.
- Tokens reused from `hooks/band/board.ts`: dark `bg #060606`, `panel #0c0c0c`, card gradient `#0f0f0f` to `#090909`, `line #1c1c1b`, `text #f3f2ee`, `muted #8d8b84`, `ok #5fe08a`, `bad #ff6b5b`, `okbg #122016`, `badbg #2a1210`. Light: `bg #f5f5f3`, `card #fff`, `line #ebeae6`, `text #1d1c1a`, `ok #2f7d3b`, `bad #b4401b`, `okbg #e8f5e9`, `badbg #fcebe4`.
- One change from the reference board: light `muted` is `#66645e` (5.9:1 on white), not `#77756f` (4.2:1 on `#f5f5f3`). The page keeps its rule that measured text is 4.5:1 or more.
- Series colours `--series-1` to `--series-8` (dark): the reference PALETTE `#5fe08a #7c8cff #2fd4c0 #ff8a3d #ff6fb5 #ffd166 #4cc3ff #b26bff`.
- Series colours (light): `#1fa04f #5566e8 #0f9d8c #d9660f #d63e92 #b8860b #1d8fc9 #8a45d6`. Reason: the reference board's palette on white fails the `dataviz` contrast check (1.4 to 3.0:1). This set passes all five checks (measured: `ALL CHECKS PASS`, CVD worst 9.7).
- Dark set measured with `validate_palette.js --mode dark`: chroma, CVD (12.3), normal-vision (17.4) and contrast pass. The lightness band fails for 6 of 8 colours (too bright). Accepted: it is the reference board's look on near-black, and the legend, tooltip and tables give the labels.
- Colour follows the entity: agent colour = its index in the agent list sorted by stage (the order of `#f-agent` today); stage colour = its index in `STAGES`; session colour (Tokens mode) = rank by tokens. A 9th entity folds into one grey "Other" series. A range change never repaints a series.
- Sidebar dots, badges and legend swatches are set by CSS classes (`dot-0` to `dot-7`, `badge-ok`, `badge-err`) that `tailwind.css` defines. `app.js` must not write styles: `.style.` and `style=` stay banned. Tailwind utilities are scanned from `index.html` only, so every class `app.js` sets is defined in `@layer components`, as today.
- Gradients and glow: `createLinearGradient` in a scriptable `backgroundColor` and a small inline Chart.js plugin that sets `ctx.shadowBlur` in `beforeDatasetDraw` and restores it in `afterDatasetDraw`. No `url(` in our files. Tailwind gradient utilities emit `linear-gradient(...)`, not `url(`.

### Page layout (R1, R3 to R7)

```
grid lg:grid-cols-[264px_minmax(0,1fr)]            (stacks below lg)
  aside   : title, "All intents" item, intent items (dot, name, stage squares, label), credit text
  main    : header  (range 7d 30d 90d All | Refresh | Auto-refresh | status text | tz)
            tiles   grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
            row     xl:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)]  -> chart card | Agents and models table
            sessions card (search, outcome badge)
            Intents table (id="intents", 9 columns) | filters | timeline | events table
```

The 1.4fr / 1fr row and the 4-tile row match `board.ts` (lines 126 and 149). Each `<canvas>` sits in a `relative` div with a fixed Tailwind height (`h-10` for sparklines, `h-72` for the chart), because Chart.js `responsive: true` reads the parent size; `maintainAspectRatio: false`.

### Data and range logic (R3, R4, R8) in `app.js`

- `load()` fetches `/api/events?limit=5000` and `/api/usage`. The status text adds `(latest 5000 only, older data may be missing)` when `events.length === 5000`.
- `range` is `7`, `30`, `90` or `0` (All). Buttons carry `aria-pressed`. `bounds(now)` returns `cur = [now - D, now]` and `prev = [now - 2D, now - D)`. All has no `prev`.
- Ranged views drop events with no valid `ts`. All keeps every event (as today).
- Workflow operations = events where `event !== 'session.usage'` (same rule as today's tiles).
- **Sessions** (Open question 1): distinct `session_id` of `session.usage` events with `ts` in the period. Sparkline = distinct sessions with a snapshot per bucket.
- **Agent time**: sum of `ms` of operations in the period. Shown with the existing `dur()`; the exact `ms` is in the tile `title`. Sparkline = `ms` per bucket.
- **Errors**: operations with `outcome === 'error'`. Sparkline = errors per bucket. A rise is bad, so its change text uses the `bad` colour and a fall uses `ok`. For the other tiles a rise uses `ok`. Change text always has an arrow and a sign (`▲ +12%`), never colour alone.
- **Tokens**: input + output tokens. A snapshot holds a running total per session and replaces the older one. So the amount in a period = per session, for each snapshot in order of `ts`, `max(0, total - total of the previous known snapshot)`; the first known snapshot counts in full. Deltas are computed over all loaded events, then summed inside the period, so the edges of a range are right. A snapshot with a `null` count adds nothing (unknown, not zero). Cache read and cache write stay in the tables.
- **% change** = `(cur - prev) / prev * 100`. If `prev` is 0 and `cur` is above 0 the text is `new`. If both are 0, or the range is All, the text is `–`.
- **Buckets**: one per day. If the data in the current period spans 2 days or less, one per hour (so a one-day file such as `sample.jsonl` still draws a line). Labels are category strings (`MM-DD` or `HH:00`). Chart.js's time scale is not used because it needs a date adapter, which would be a second library.
- Tables follow the range: agents, sessions (newest snapshot per session inside the range), events, and the Intents table's `Events`, `Errors` and `Last event` cells. Intents with no event in the range are omitted from the table (not from the sidebar). `Progress` and the four token columns stay all-time (they come from all events and from `/api/usage`, which has no time filter); the card title says so.
- The events table renders at most the newest 1000 rows. The existing count text says `Showing 1000 of N events`. This keeps the 5 s rebuild cheap with 5000 events.
- Empty range: the chart card shows the text `No events in this range. Pick All.`

### Chart (R5)

- `type: 'line'`, `fill: true`, y scale `stacked: true`, `tension: 0.35`, line width 2, `pointRadius: 0`, hover radius 4 with a 2 px surface ring. `animation: false` (the page refreshes every 5 s). Tooltip `mode: 'index', intersect: false` (shared crosshair tooltip). Built-in legend, at the top, `usePointStyle`.
- Toggle **Agent time / Tokens** (`aria-pressed` buttons). Switch **Agent / Stage**.
  - Agent time mode: series by agent or by stage, values = `ms` per bucket.
  - Tokens mode: session snapshots carry no agent and no stage, so the Agent / Stage switch is disabled (`disabled`, with a note `Tokens are per session`). Series = sessions: top 7 by tokens plus `Other`. Values = token deltas per bucket.
- Canvas has `role="img"` and an `aria-label` that names the metric and grouping. The agents and sessions tables are the table view.
- Chart objects are created once (5: four sparklines, one chart) and updated with `chart.update('none')`; they are not recreated on each 5 s refresh. Colours are re-read at each render, and `matchMedia('(prefers-color-scheme: dark)')` `change` calls `render()`, so a theme change repaints the canvases.
- If `window.Chart` is missing, the numbers and tables still render and the canvases stay empty.

### Sidebar (R6)

Items for every `trace_id` in the loaded events, sorted by last event, newest first. Dot: the intent's index in first-seen order gives `dot-0` to `dot-7`; from the 9th intent on the dot is grey. Stage progress reuses `progress()` (the `ol.stages` squares and the label). A click sets `#trace` and calls `render()`, the same as the Intent select today (events table and timeline). Tiles and chart stay whole-project, because session snapshots and usage have no intent. `All intents` clears the filter. Items are `<button>` elements.

### Sessions table (R7)

The `Status` column becomes `Outcome`: a badge with the snapshot's `outcome` (`ok` or `error`). A non-available row also keeps the text `usage_status (usage_reason)` beside the badge. The search box matches `session_id`, `checkpoint`, `outcome` and `usage_status`, case-insensitive; non-matching rows are not built.

### Tests in `http.rs` (R2, R9)

`assets_are_csp_safe` keeps its loop over `index.html`, `app.js` and `app.css` exactly. It adds a vendored check in the same test:

1. `CHART_JS` starts with the exact banner `/*!\n * Chart.js v4.6.2\n * https://www.chartjs.org\n * (c) 2026 Chart.js Contributors\n * Released under the MIT License\n */`.
2. The text after the banner contains none of `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `new Function`, `style=`, `http://`, `url(`, `@import`.
3. After removing the one string `https://github.com/kurkle/color#readme`, the text has no `https://`.
4. `.style.` is allowed in the vendored file only (CSSOM writes are allowed by `style-src 'self'`). It stays banned in the three own files.

A new small test serves `/chart.umd.min.js` through `route()`: status 200, content type `text/javascript`, body starts with the banner; the same path with `?x=1` gives 404. `intents_table_shows_usage` and `token_stays_in_the_header` are not changed. New `app.js` code must obey `token_stays_in_the_header`: no whole word `token` outside the two allowed lines, no `console.`, no `localStorage`, no `sessionStorage`. Provenance goes in a comment above `CHART_JS`: `npm pack chart.js@4.6.2`, the sha256 above, and the update steps (Open question 4).

### Chart.js under the CSP (R9)

Checked on the vendored file: no `innerHTML`, `outerHTML`, `eval(`, `url(`, `style=`, `cssText`, `setAttribute("style"`, `new Function` (the three `Function(` hits are `_tickFormatFunction`), no `<style>` element, `document.` used only for `getElementById`. It loads no image or font. It writes `canvas.style.height/width/display` and `style.setProperty("direction", ...)`: CSSOM writes, allowed by `style-src 'self'`. Trusted Types applies only to DOM string sinks, which it does not use. Risk: `responsive` resize. A canvas parent with no fixed height can make a resize loop. The design sets fixed heights and `maintainAspectRatio: false`. The final proof is a browser console with no CSP or Trusted Types message (AC12).

### Sample data (R13)

`make-sample.mjs <dir>` (Node, already needed for the Tailwind build) writes `<dir>/.dtech-aidlc/telemetry/events-sample.jsonl`: about 60 days back from now, 8 intents with stage events across the six agents, about 10% `error` outcomes, and `session.usage` snapshots for about 15 sessions with growing token totals. The monitor reads `telemetry.db` in its working directory; on first open it imports `events-*.jsonl` once (`store.rs` `import_legacy`). So: run the script into an empty temp folder, run `target/debug/dtech-aidlc monitor` in that folder, open the printed URL. Limit: the JSONL import does not fill `usage_turns`, so the Intents table token columns say `unknown` with this feed. The tiles, chart and Sessions table use `session.usage` events and are filled. The per-intent token columns are checked in the real-data step.

### Open questions: recommendations (the owner decides at the gate)

1. **Sessions tile.** Count distinct `session_id` of `session.usage` events in the period (from `/api/events`). Reason: it follows the range filter, and `/api/usage` has no `ts` filter.
2. **Sidebar vs 9-column table.** Keep both. Reason: the sidebar is the quick view and filter; the table keeps the exact token columns that `intents_table_shows_usage` pins.
3. **Theme button.** No button; follow the OS setting only. Reason: it needs no storage (`localStorage` is banned by `token_stays_in_the_header`) and no new state.
4. **Vendored Chart.js updates.** Manual: the owner (or the release step) checks `npm view chart.js version` and the GitHub security advisories at each release of dtech-aidlc, then re-vendors with `npm pack chart.js@X`, updates the banner and sha256 in the `http.rs` comment and the test. Reason: the test pins the exact version, so a silent change cannot pass CI, and no new tooling is needed.

### Build

From the repo root (the command in the `tailwind.css` header):

```
T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify; rm -rf "$T"
```

Commit `tailwind.css`, `index.html` and `app.css` together.

## Diagrams

Use case:

```mermaid
flowchart LR
  U([Person running dtech-aidlc monitor])
  U --> A[See totals and change per period]
  U --> B[Pick 7d / 30d / 90d / All]
  U --> C[See agent time or tokens over time]
  U --> D[See every intent and its stage progress]
  U --> E[Find a session and its outcome]
  U --> F[Filter events by intent]
  O([Owner]) --> G[Compare with reference board.png]
```

Page load and render (changed flow):

```mermaid
sequenceDiagram
  participant B as Browser
  participant H as http.rs route()
  participant T as telemetry.rs
  B->>H: GET /
  H-->>B: index.html
  B->>H: GET /app.css
  B->>H: GET /chart.umd.min.js
  H-->>B: CHART_JS (include_str, text/javascript)
  B->>H: GET /app.js
  B->>H: GET /api/events?limit=5000 (Bearer token)
  H->>T: query(limit=5000)
  T-->>B: events
  B->>H: GET /api/usage (Bearer token)
  H->>T: usage()
  T-->>B: usage per intent
  Note over B: app.js render(): range filter, tiles, buckets, Chart.js update('none'), sidebar, tables
  B->>B: click 7d / 30d / 90d / All, toggle, switch: render() again (no new request)
```

Modules (same names as Design):

```mermaid
flowchart TD
  http["http.rs: route(), INDEX, APP_JS, APP_CSS, CHART_JS"] --> idx[index.html]
  http --> js[app.js]
  http --> css[app.css]
  http --> chart[chart.umd.min.js]
  twcss[tailwind.css] -->|"Tailwind CLI 4.3.5"| css
  idx --> chart
  idx --> js
  js -->|"window.Chart"| chart
  js -->|"getComputedStyle: --series-N, --color-*"| css
```

No class, ER or state diagram: no data model or state machine changes.

## Acceptance criteria

- **AC1 (R2, R9).** Given the repo, when `cargo test --locked monitor::http` runs, then all tests in `http.rs` pass, including `assets_are_csp_safe`, `intents_table_shows_usage`, `token_stays_in_the_header`, and the new route test.
- **AC2 (R9).** Given a temporary line `// innerHTML` appended to `app.js`, when `cargo test --locked assets_are_csp_safe` runs, then it fails with `app.js contains innerHTML`. Revert the line after.
- **AC3 (R9).** Given a temporary `innerHTML` appended to `chart.umd.min.js`, when the same test runs, then it fails on the vendored check. Revert after. Given the original file, the test passes.
- **AC4 (R2).** Given a running monitor, when `curl -s -D- http://127.0.0.1:PORT/chart.umd.min.js` is sent with `Host: 127.0.0.1:PORT`, then the answer is 200, `Content-Type: text/javascript; charset=utf-8`, the `Content-Security-Policy` header is the same as for `/app.js`, and the body starts with `/*!` and `Chart.js v4.6.2`. The same path with `?x=1` answers 404.
- **AC5 (R2).** Given the repo, when `shasum -a 256 rust-cli/monitor/assets/chart.umd.min.js` runs, then the value is `3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113`, and a fresh `npm pack chart.js@4.6.2` in an empty folder gives a `dist/chart.umd.min.js` with the same value. `git diff main -- Cargo.toml Cargo.lock` shows no dependency change, and `grep -rn "cdn\|jsdelivr\|unpkg" rust-cli/monitor/assets/index.html rust-cli/monitor/assets/app.js` finds nothing.
- **AC6 (R3).** Given the page loaded with data, when the page is at rest, then there are 4 tiles labelled Sessions, Agent time, Tokens, Errors; each holds one `<canvas>` (and the page has no `<svg>` in the tiles or chart card) and a change text (`▲`, `▼`, `new` or `–`).
- **AC7 (R3, R4).** Given a feed with `.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl` (a one-day file; copy it as `events-sample.jsonl` into an empty temp project), when the range is All, then the Errors tile reads 6 and the Agent time tile `title` reads `2,455 ms`.
- **AC8 (R4).** Given the sample data of about 60 days, when 7d, 30d, 90d and All are clicked in turn, then the tile numbers, the chart, the Agents table and the Events count text change for each, and the 7d and All Events totals differ. The clicked button has `aria-pressed="true"`.
- **AC9 (R4).** Given the 30d range, when a tile is read, then its change equals `(cur - prev) / prev * 100` for the 30 days before the last 30 days (check one tile by hand from the Events table). Given range All, then the change text is `–`.
- **AC10 (R5).** Given any data, when the Agent time / Tokens toggle is clicked, then the chart legend names change from agents to sessions and the y values change. When Agent time is on and the Agent / Stage switch is clicked, then the legend changes between agent names and stage names. In Tokens mode the switch is disabled.
- **AC11 (R6).** Given data with N intents, when the page loads, then the sidebar has N items, each with a dot and a stage label (for example `design 2/6`), and the first 8 dots differ in colour. When an item is clicked, then the Intent select shows that intent, the Timeline card appears, and the Events table shows only that intent.
- **AC12 (R9).** Given the page open in Chrome with DevTools, when the tiles and the chart are drawn and a range and a toggle are clicked, then the Console has no message that contains `Content Security Policy`, `Refused`, `TrustedScript` or `Trusted Type`, and the Network tab shows no request to any host other than 127.0.0.1.
- **AC13 (R7).** Given the sample data, when the Sessions card is read, then every row has a badge with the text `ok` or `error`. When `error` is typed in the search box, then only rows with `error` remain; when the box is cleared, then all rows return.
- **AC14 (R8).** Given a database with at least 5000 events, when the page loads, then the status text contains `latest 5000 only`. Given fewer than 5000 events, then it does not. Check the request with the Network tab: `/api/events?limit=5000`.
- **AC15 (R1).** Given the page open, when the OS appearance is set to dark and then to light (and the page reloaded each time), then the page is near-black with a green accent in dark and `#f5f5f3` with white cards in light, no text is unreadable, and chart axes, legend and grid change with the theme without a reload after switching the OS setting.
- **AC16 (R1).** Given the series palettes, when `node <dataviz skill>/scripts/validate_palette.js "#1fa04f,#5566e8,#0f9d8c,#d9660f,#d63e92,#b8860b,#1d8fc9,#8a45d6" --mode light` runs, then it prints `ALL CHECKS PASS`. When it runs on the dark set with `--mode dark --surface "#0f0f0f"`, then the CVD, normal-vision and contrast lines are `PASS` (the lightness band `FAIL` is the accepted exception).
- **AC17 (R1).** Given the page, when a number is inspected in the browser, then its computed `font-family` begins with `"JetBrains Mono"`, and no request loads a font.
- **AC18 (R10).** Given the page, when `grep -c 'id="intents"' rust-cli/monitor/assets/index.html` runs, then it prints 1; the table has the 9 headers, the four Input / Output / Cache read / Cache write columns show numbers or `unknown`, the Intent / Outcome / Event / Agent / text filters, Clear filters, Refresh and Auto-refresh still work, and `grep -n "Bearer" rust-cli/monitor/assets/app.js` still shows the token only in the header.
- **AC19 (R12).** Given the build command run from the repo root, when `head -c 17 rust-cli/monitor/assets/app.css` runs, then it prints `/*! tailwindcss v`; `git status` shows `tailwind.css`, `index.html` and `app.css` changed together; and a second run of the build gives no further diff.
- **AC20 (R11).** Given the page, when the sidebar footer is read, then it contains `Chart.js (MIT)`, and `grep -c "https://" rust-cli/monitor/assets/index.html rust-cli/monitor/assets/app.js` prints 0 for both. `head -6 rust-cli/monitor/assets/chart.umd.min.js` shows the Chart.js MIT banner.
- **AC21 (R13).** Given `node .dtech-aidlc/intents/redesign-monitor-dashboard-b/make-sample.mjs "$D"` run on an empty `$D`, when the monitor runs in `$D`, then the page shows about 8 intents, data across about 60 days, and non-zero values in all four tiles. A screenshot is saved next to the reference board's `assets/band/board.png`. The owner confirms sidebar, 4 tiles, area chart, range picker and theme match in kind; then the owner checks the page with this repo's real data and says yes.
- **AC22 (R8, R10).** Given 5000 events, when the page refreshes, then the Events table has at most 1000 rows and the count text says `Showing 1000 of N events` (N is the number in range).
- **AC23 (R5).** Given the page open for 30 s with auto-refresh on, when `document.querySelectorAll('canvas').length` is run in the DevTools console, then it returns 5 (no leak), and the chart does not animate on refresh.

## Risks

- **critical (human review): CSP test is relaxed for one file.** `assets_are_csp_safe` now allows `.style.` and one `https://` string in a vendored 207 KB minified file. If the vendored check is weak, a bad update could slip in. Mitigation: exact banner and version, a longer ban list than the generic one (adds `new Function`), exact `https://` allow-string, sha256 recorded, and AC2/AC3 mutation checks. A reviewer must read the new test and compare the file with a fresh `npm pack`.
- **critical (human review): supply chain.** The file came from an untrusted download. The builder must re-download in an empty folder and compare the sha256 (AC5) before committing it. Nothing from the package is run.
- **security: CSP and Trusted Types.** CSP is unchanged. Chart.js uses CSSOM writes only (allowed). Resize loops are a risk if a canvas parent has no fixed height; mitigated in Design and checked in AC12. If a later Chart.js version adds `innerHTML` or inline `<style>`, the vendored check fails the test.
- **security: token.** New `app.js` code must not put the token into a title, link or log. `token_stays_in_the_header` and the `console.` ban still guard this.
- **compatibility: licence text.** The settled plan keeps Chart.js's own banner only. MIT asks for the permission text with copies of the software. The banner says MIT; adding the 1 KB `LICENSE.md` of Chart.js is a small follow-up if the owner wants it. Not in scope here.
- **compatibility: colours.** the reference board's dark palette fails the `dataviz` lightness band for 6 of 8 colours, and its light use fails contrast on white. Dark uses it as it is; light uses a darker set (AC16). Light `muted` text is darker than the reference board's to keep 4.5:1.
- **data: Tokens meaning.** Tokens = input + output, from session snapshot deltas; cache tokens are left out so the tile is not dominated by cache reads. In Tokens mode the chart splits by session, not by agent or stage, because snapshots carry neither. The owner should confirm both at the gate. If events older than the newest 5000 are missing, the first visible snapshot of a session counts in full, so the Tokens number can be too high for a long range.
- **data: mixed time basis.** Intents-table `Progress` and token columns are all-time, while its counts follow the range (the card title says so). `/api/usage` cannot be filtered by time without an API change (out of scope).
- **data: window of 5000.** On a busy project the oldest events are cut. The note (R8) shows this. 90d and All may then show less than the real history.
- **performance.** 5000 events every 5 s is about 1.5 MB of JSON and a full re-render. The 1000-row cap on the Events table and chart updates without animation keep it cheap. Not measured; AC23 and the real-data check cover it.
- **sample data.** The JSONL feed does not fill `usage_turns`, so the per-intent token columns show `unknown` in the side-by-side screenshot. This is a known limit of the demo, not of the page.
- **binary size.** +207 KB.

## Skills applied

- `dataviz` (bundled with Claude Code 2.1.334): form choice (stat tiles with sparklines, stacked area), fixed-order categorical hues, 8 colours then `Other`, light and dark as separate selected sets, the palette validator `validate_palette.js` run on the reference board's palette and on the darker light set, thin 2 px lines, hover tooltip, legend for 2 or more series, table view (the agents and sessions tables), change text with arrow and sign, not colour alone, no dual axis.
- lean mode: no new abstraction, no new crate, no second library, reuse of `progress()`, `fill()`, `options()`, `dur()` and the Tailwind build.
- `artifact-design`: not applied. It is for claude.ai Artifacts; this is a page served by the local Rust monitor.
- Organization brand, security and compliance skills: none were available in this session.

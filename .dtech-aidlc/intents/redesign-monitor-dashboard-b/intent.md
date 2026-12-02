# Intent: Redesign monitor dashboard

## Problem
The owner saw the reference board (MIT) and said it looks much nicer than our monitor ("nhìn fancy quá"). Next to it, `dtech-aidlc monitor` looks plain and is hard to scan:

- The page has 3 number tiles (Events, Errors, Error rate). They show no trend and no change over time (`rust-cli/monitor/assets/index.html` lines 22-25).
- The page has no charts. Intents, agents, sessions and events show as stacked tables (`index.html` lines 28-55).
- You cannot pick a time range. The filters are Intent, Outcome, Event, Agent and text search (`index.html` lines 41-49). The page reads at most 1000 events (`app.js` line 222).
- The theme is plain: background `#0d1015` (dark) or `#f6f7f9` (light), accent `#2563eb`.

The reference board has a dark theme (`#060606`, accent `#5fe08a`, an 8-colour palette, a mono font for numbers), stat tiles with sparklines, a stacked area chart and a range picker.

Proposed by requester (agreed scope):
- Left sidebar that lists intents with colour dots and stage progress.
- 4 stat tiles with a Chart.js sparkline and % change against the previous period: Sessions, Agent time (from `ms`), Tokens, Errors (from `outcome`).
- Chart.js stacked area chart by agent or by stage, with an Agent time / Tokens toggle.
- 7d / 30d / 90d / All range picker, added new (the page has no time filter today). It filters events by `ts` in the browser; no Rust change.
- Outcome badges and a search box in the sessions table.
- New theme: near-black background, gradient cards, glow. Keep light and dark modes. Numbers use `font-family: "JetBrains Mono", ui-monospace, Menlo, monospace` (local fonts only; the page loads no font).
- Charts use Chart.js 4.x (MIT), vendored as one file and served from the same origin. Keep its MIT credit. No CDN. No other new JS, CSS or font library. No new crate.
- Rebuild and commit `app.css`.
- The page asks for `limit=5000` events (the server maximum, `rust-cli/telemetry.rs` line 40) and shows a note when it hits the limit. No `since=` in Rust.
- Owner's go-back note, word for word: "Show chart from chart library not use svg".

Constraints that stay true (from `rust-cli/monitor/http.rs`):
- CSP (line 19) blocks inline script, inline style, outside fonts and outside requests.
- Test `assets_are_csp_safe` bans these strings in `index.html`, `app.js` and `app.css`: `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `style=`, `.style.`, `http://`, `https://`, `url(`. the reference board builds its board with HTML template strings and inline `<style>`, so we cannot copy its code as it is. Our own files keep this rule. No `url(#id)` gradients in our code.
- Chart.js 4.6.2 `dist/chart.umd.min.js` (207 KB) has no `innerHTML`, `url(` or `eval(`, but has 6 `.style.` and 2 `https://` (licence and comment text). As a served asset it fails `assets_are_csp_safe` (line 417) today. The test must treat the vendored file as a known exception, like the `app.css` banner, and keep the full check on our own files. Chart.js draws on canvas, sets styles through the CSSOM (allowed by `style-src 'self'`), and makes gradients with `createLinearGradient`, so the board look needs no `url(`. The binary grows by about 207 KB.
- `app.css` must start with the `/*! tailwindcss v… | MIT License | https://tailwindcss.com */` banner (line 432).
- Test `intents_table_shows_usage` needs a table `id="intents"` with 9 header cells, including Input, Output, Cache read and Cache write.
- The page stays read-only, on 127.0.0.1, with the per-run token.

## Who
- Users: people who run `dtech-aidlc monitor` to watch intents move through the loop.
- Asked by and decides: the dtech-aidlc owner (ductranhuu).
- Related intents: `enhance-ux-ui-of-monitor-dashboard` (shipped 2.0.3, owns `sample.jsonl`) and `show-usage-per-intent-in-dashboard-and-s` (2.2.0, usage per intent).

## Outcome
- At first look, a person can see the totals for the chosen period and whether each one went up or down since the previous period.
- A person can see how agent time and tokens spread across agents or stages over time.
- A person can limit the whole page to the last 7, 30 or 90 days, or show all data.
- A person can see every intent, its colour and how far it went through the stages, without scrolling the main view.
- A person can find a session and see its outcome at a glance.
- The page looks like the reference board, in dark and in light mode.
- All current security rules and data still hold.

## Signals of success
1. Side-by-side check: a screenshot of the page loaded with about 60 days of fake events, sessions and usage (made by a small script), next to the reference board's `assets/band/board.png`. The owner confirms these parts match in kind: sidebar, 4 tiles, area chart, range picker, theme. Then the owner checks the page once with this repo's real data. Pass = owner says yes to both.
2. The page shows 4 tiles, labelled Sessions, Agent time, Tokens and Errors. Each has a Chart.js sparkline (a `<canvas>`, not an `<svg>`) and a % change value.
3. With `.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl`: Errors = 6, and Agent time = the sum of `ms` in the file. A person or a test can check both.
4. Clicking 7d, 30d, 90d and All changes the tiles, the chart and the tables to that range. On a data set that spans more than 7 days, 7d and All show different totals.
5. The Agent time / Tokens toggle and the agent / stage switch each redraw the Chart.js area chart with a different series.
6. The sidebar lists every intent in the loaded data, each with a colour dot and stage progress.
7. In the sessions table, each row shows an outcome badge, and typing in the search box hides rows that do not match.
8. With OS dark mode on and off (and with the theme switch, if any), the page renders the dark and the light theme. No text is unreadable in either.
9. `cargo test` passes, including all current `http.rs` tests (`assets_are_csp_safe`, `intents_table_shows_usage` and the others).
10. `git diff` adds no dependency to `Cargo.toml` or `Cargo.lock`. The only new library file is the vendored Chart.js 4.x file with its MIT header. The diff adds no other JS, CSS or font library, and no fetch to an outside host (the page source has no CDN URL).
11. The committed `app.css` first line starts with `/*! tailwindcss v`.
12. (Dropped: the owner removed the credit line.)
13. With the tiles and the area chart on screen, the browser console shows no CSP or Trusted Types errors.
14. `assets_are_csp_safe` still bans all listed strings in `index.html`, `app.js` and `app.css`, and the vendored Chart.js file passes its own check in the same test. If someone adds `innerHTML` to `app.js`, the test still fails.
15. When the server returns 5000 events (the limit), the page shows a note that data may be cut.

## Out of scope
- Cost in $. It needs a model price table; separate intent.
- Activity heatmap and streak.
- Share card.
- The reference band.
- Any change to the data the monitor collects, or to the API.

Open questions:
- What is a "session" for the Sessions tile: a distinct `session_id` from `/api/usage`, or something from `/api/events`?
- The sidebar shows intents, but the test needs the 9-column Intents table. Do we keep both?
- the reference board's light theme has a theme button. Do we add one, or follow the OS setting only, as today?
- How do we keep the vendored Chart.js file up to date (who checks for new versions and security fixes, and how often)?

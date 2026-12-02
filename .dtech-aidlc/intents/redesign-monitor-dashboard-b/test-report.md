# Test report: Redesign monitor dashboard

Scratch dir used below: `S=/private/tmp/claude-501/-Users-ductranhuu-workspaces-doitsu-technology-my-aidlc/14e20af4-c545-44ce-9e19-b9bfe3317a03/scratchpad`.
All checks were run by the tester in this session. The builder's report was not used as evidence.

## Commands run

Repo root unless noted. Exit codes are real.

- `git status --short > $S/status-before.txt` — 0 (baseline; same output after every mutation and at the end)
- `cargo test --locked` — 0
- `cargo test --locked monitor::http` — 0
- `cargo build --locked` — 0
- `shasum -a 256 rust-cli/monitor/assets/chart.umd.min.js` — 0 (`3f288f4f...e113`)
- `git diff --quiet main -- Cargo.toml Cargo.lock` — 0 (no change)
- `grep -rn "cdn\|jsdelivr\|unpkg" rust-cli/monitor/assets/index.html rust-cli/monitor/assets/app.js` — 1 (no match, expected)
- `head -c 17 rust-cli/monitor/assets/app.css` — 0 (`/*! tailwindcss v`)
- `grep -c "https://" index.html app.js` — 0 matches in both files (grep exit 1 for a zero count; the output reads `0` and `0`)
- `grep -c 'id="intents"' index.html` — 0 (prints 1)
- `grep -n "Bearer" app.js` — 0 (lines 513 and 521, both `headers: { Authorization: ...}`)
- `find ~/.claude ~/.config -name 'validate_palette*'` — 0, no output (file not on this machine)
- AC2 mutation: `printf '\n// innerHTML\n' >> app.js`; `cargo test --locked assets_are_csp_safe` — 101 (fails, expected); `app.js` restored from backup
- AC3 mutation: `printf '\ninnerHTML\n' >> chart.umd.min.js`; same test — 101 (fails, expected); file restored from backup
- Revert proof: sha256 of `app.js` and `chart.umd.min.js` equal to before; `cargo test --locked assets_are_csp_safe` — 0 (passes on originals); `git status --short` equals baseline
- `npm pack chart.js@4.6.2` in an empty folder, untar, `shasum -a 256 package/dist/chart.umd.min.js` — 0 (`3f288f4f...e113`)
- Tailwind rebuild (command from the `tailwind.css` header: `npm i --no-save` tailwindcss@4.3.5 and @tailwindcss/cli@4.3.5 in a temp dir, then `tailwindcss -i tailwind.css -o app.css --minify`) — 0; sha256 of `app.css`, `tailwind.css`, `index.html` identical before and after
- `node make-sample.mjs $S/D` — 0 (285 events)
- Live monitors from `target/debug/dtech-aidlc monitor --port N` in temp projects: 8791 (sample, 285 events), 8792 (`enhance-ux-ui-of-monitor-dashboard/sample.jsonl`), 8793 (5200 generated events), 8794 (this repo, real data)
- `curl -s -D- -H "Host: 127.0.0.1:8791" http://127.0.0.1:8791/chart.umd.min.js` — 0 (200); same with `?x=1` — 0 (HTTP 404)
- `curl` of `/app.js` headers and `/api/events?limit=5000` with bearer token — 0
- Orca browser (`orca tab create`, `wait`, `eval`, `console`, `network`, `exec "set media light|dark"`) — 0 on each call used for the results below
- All four monitor processes killed (`pgrep -fl "dtech-aidlc monitor"` prints nothing); Orca tabs closed
- Final `git status --short` equals baseline (config.json change untouched, no source file changed)

## Results

- `cargo test --locked`: 97 passed, 0 failed, 0 ignored (31 + 3 + 4 + 4 + 4 + 16 + 3 + 15 + 17 across all test binaries). Exit 0. This matches the builder's total.
- `cargo test --locked monitor::http`: 5 passed, 0 failed (`assets_are_csp_safe`, `chart_js_is_served`, `intents_table_shows_usage`, `token_stays_in_the_header`, `authenticated_session_queries_preserve_route_protections`).
- `cargo build --locked`: exit 0.
- Mutation proofs fail with the expected text: `app.js contains innerHTML` (http.rs:457) and `chart.umd.min.js contains innerHTML` (http.rs:473).
- Browser results come from the Orca embedded browser (not Chrome DevTools). Console entries: 0 on all four pages. Network: only `127.0.0.1` URLs (`/api/events?limit=5000`, `/api/usage`).
- Acceptance criteria: 22 pass, 0 fail, 1 not checked (AC16).

## Acceptance criteria check

- AC1 — pass — `cargo test --locked monitor::http`: 5 passed, 0 failed, including `assets_are_csp_safe`, `intents_table_shows_usage`, `token_stays_in_the_header`, `chart_js_is_served`.
- AC2 — pass — With `// innerHTML` appended to `app.js`, the test panicked at http.rs:457 with `app.js contains innerHTML`, exit 101. Reverted; sha256 identical; test passes again.
- AC3 — pass — With `innerHTML` appended to `chart.umd.min.js`, the test panicked at http.rs:473 with `chart.umd.min.js contains innerHTML`, exit 101. Reverted; sha256 identical; the original file passes.
- AC4 — pass — `/chart.umd.min.js`: HTTP 200, `Content-Type: text/javascript; charset=utf-8`, CSP header byte-identical to `/app.js` (`default-src 'none'; script-src 'self'; ... require-trusted-types-for 'script'; trusted-types 'none'`), body starts `/*!` then ` * Chart.js v4.6.2`, body sha256 equals the file's. `?x=1` gives 404.
- AC5 — pass — sha256 `3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113` for the repo file and for a fresh `npm pack chart.js@4.6.2` `dist/chart.umd.min.js`. `git diff main -- Cargo.toml Cargo.lock` is empty. The grep for `cdn|jsdelivr|unpkg` in `index.html` and `app.js` finds nothing.
- AC6 — pass — Page at rest: 4 tiles (Sessions, Agent time, Tokens, Errors), each with 1 `<canvas>` and 0 `<svg>`; change text `▼ -50%`, `▲ +100%`, `new`, `–` seen. 5 canvases in total (4 sparklines + 1 chart).
- AC7 — pass — `sample.jsonl` copied as `events-sample.jsonl` into an empty temp project (port 8792), range All: Errors tile 6, Agent time tile `title` = `2,455 ms`.
- AC8 — pass — On the 60-day sample, clicking 7d, 30d, 90d, All changed tiles (for example Sessions 0, 5, 15, 15), the Agents table and the count text (`Showing 22 of 22`, `124 of 124`, `285 of 285`, `285 of 285`). 7d (22) and All (285) differ. Each clicked button had `aria-pressed="true"` alone.
- AC9 — pass — 30d: Errors `▲ +100%`. Hand check from `/api/events` JSON: errors 16 in the last 30 days, 8 in the 30 days before, (16-8)/8 = +100%. Agent time `▼ -19%`; hand check 4,171,661 vs 5,131,263 ms = -18.7%, which rounds to -19%. Range All shows `–` on all four tiles.
- AC10 — pass — Metric Agent time to Tokens: legend changed from 6 agent names to 5 session names (`sess-11-` ...); y sums changed (e.g. 795,258 to 283,050). Stage switch changed the legend to `plan, design, build, test, deploy, maintain`. In Tokens mode both group buttons have `disabled`.
- AC11 — pass — Sidebar: 9 items (All intents + 8 intents), each with a dot and stage label such as `design 2/6`; 8 dot colours all distinct (`rgb(178,107,255)`, `rgb(76,195,255)`, `rgb(255,209,102)`, `rgb(255,111,181)`, `rgb(255,138,61)`, `rgb(47,212,192)`, `rgb(124,140,255)`, `rgb(95,224,138)`). Clicking an item set `#trace` to `enhance-monitor-charts`, Timeline went from `display:none` to `block`, and the count read `Showing 12 of 124 events` (12 events for that intent in the API data).
- AC12 — pass, with a caveat — Page loaded, 7d/30d/90d/All and metric/group toggles clicked, theme switched: Orca console had 0 entries on 4 pages; network showed only `http://127.0.0.1:PORT/...` requests. The caveat: this is Orca's embedded browser, not Chrome DevTools, and I did not prove its console capture on a deliberate CSP error.
- AC13 — pass — Sessions card: 5 rows, badges `ok` and `error`. Typing `error` left 1 row, and that row contains `error`. Clearing the box returned 5 rows.
- AC14 — pass — 5200 generated events (port 8793): `msg` = `Updated ... (latest 5000 only, older data may be missing)`. The 285-event sample: `msg` = `Updated ...` with no such text. Network request seen: `/api/events?limit=5000`.
- AC15 — pass (look is owner evidence) — Dark: `body` background `rgb(6, 6, 6)`. Light via `set media light`: `rgb(245, 245, 243)` = `#f5f5f3`. Chart colours switched with no reload: tick `#8d8b84` to `#66645e`, grid `#1c1c1b` to `#ebeae6`, legend `#f3f2ee` to `#1d1c1a`; back to dark restored them. Green accent and white cards were not read by me; the owner's side-by-side look (see AC21) covers that.
- AC16 — not checked — `find ~/.claude ~/.config -name 'validate_palette*'` found nothing; the dataviz `validate_palette.js` is not on this machine. No result invented.
- AC17 — pass — Computed `font-family` of `#val-sessions`: `"JetBrains Mono", ui-monospace, Menlo, monospace`. `@font-face` count is 0 in `app.css`, `tailwind.css`, `index.html`; no font request in the network log.
- AC18 — pass (see Gaps for what I did not click) — `grep -c 'id="intents"' index.html` prints 1. Table has 9 headers: Intent, Progress, Last event, Events, Errors, Input, Output, Cache read, Cache write. Outcome filter `error`: 34 of 285 rows; Clear filters: 285; text filter `planner`: 53; cleared: 285. Auto-refresh on: the `Updated` time moved from 15:19:30 to 15:20:00 and 15 `/api/events` fetches were logged. `Bearer` appears only at app.js:513 and :521, both in the `Authorization` header.
- AC19 — pass — `head -c 17 app.css` prints `/*! tailwindcss v`. `git status` shows `tailwind.css`, `index.html`, `app.css` modified together. The rebuild with the header command (tailwindcss 4.3.5) left all three files byte-identical (sha256 equal), so a second run gives no further diff.
- AC20 — pass — Sidebar footer text: `Charts: Chart.js (MIT).` `grep -c "https://"` is 0 for `index.html` and 0 for `app.js`. `head -6 chart.umd.min.js` shows `Chart.js v4.6.2`, `Released under the MIT License`. (`app.css` has 1 `https://`, the Tailwind banner URL; this is outside the AC.)
- AC21 — pass for the checks I ran; the owner has said "good" for the look only — `make-sample.mjs` on an empty dir wrote 285 events; page shows 8 intents, data across about 60 days, and non-zero values in all four tiles for 30d, 90d and All (30d: Sessions 5, Agent time 1 h 9 m, Tokens 994.8K, Errors 16; 7d has Sessions 0 and Tokens 0 because the sample is sparse in that week). Owner evidence, not my check: the owner opened `shot-demo-90d-dark.jpg` and `shot-demo-90d-light.jpg` next to the reference board's `board.png` and replied "good"; that covers the side-by-side look. Real data check (this repo, monitor on port 8794): page loaded, 5 canvases, 5 sidebar items, console 0 entries, only 127.0.0.1 requests. 30d tiles: Sessions 4 `new`, Agent time 292 ms `new`, Tokens 331K `new`, Errors 0 `–`; All: same values with `–`. Cross-check against `/api/events?limit=5000` (112 events): 4 sessions in `session.usage` events; Tokens from my own per-session delta sum of input + output = 330,967, which shows as 331K; Agent time = 1,965 ms total minus 1,673 ms on `session.usage` events = 292 ms, which matches because the page leaves `session.usage` out of operations; Errors 0 because the one `outcome:"error"` event is a `session.usage` event. All tile values are consistent with the API. The owner's "yes" on the real-data page is not recorded in this session.
- AC22 — pass — 5200 events (port 8793) at range All: count text `Showing 1000 of 5000 events`, 1000 rows in `#events tbody`.
- AC23 — pass — Page open with auto-refresh on (`#auto` checked): `document.querySelectorAll('canvas').length` = 5 at the start and 5 after 32 s (the `Updated` time moved from 15:19:30 to 15:20:00, so refreshes ran). Chart option `animation` is `false`.

## Gaps

- AC16 not checked: `validate_palette.js` is not on this machine. The light and dark series palettes are unvalidated by the dataviz script. A later run needs the script (Claude Code 2.1.334 dataviz skill).
- AC21: the owner's yes on the real-data page is still open. The screenshots were not opened by me (a hook may block reading images); the side-by-side look rests on owner evidence only. I did not check that the screenshot files sit next to `board.png`.
- AC12 and AC15 used the Orca embedded browser, not Chrome with DevTools. The console log read as empty on 4 pages, but I did not test that it captures a CSP error. The Network tab check came from `orca network`.
- AC15: accent green and white card colour not read by computed style; only body background and chart colours were measured.
- AC18: I did not click the Refresh button, the Intent and Event/Agent dropdown filters one by one (Outcome and text filters and Clear filters worked), or read the Input/Output/Cache cells for `unknown` or numbers (the 9 headers are present). Auto-refresh worked.
- AC21 data limit: the sample JSONL does not fill `usage_turns`, so the sample page may show `unknown` token cells in the Intents table (known limit from the spec).
- Orca closed my first browser tabs by itself twice (tab list came back empty); I reopened them. No effect on results.
- Flaky tests: none seen (suite run twice for `monitor::http`, once in full, all green). Missing coverage: no automated test for `app.js` logic (tiles, range, chart); it was checked by hand in the browser only.
- `.dtech-aidlc/config.json` has an unrelated local change (agent model names). I did not touch it.

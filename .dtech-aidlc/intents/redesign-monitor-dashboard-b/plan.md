# Plan: Redesign monitor dashboard

Scratch dir used below: `S=/private/tmp/claude-501/-Users-ductranhuu-workspaces-doitsu-technology-my-aidlc/14e20af4-c545-44ce-9e19-b9bfe3317a03/scratchpad`.
Run every cargo and node command from the repo root. Commit message form: `redesign-monitor-dashboard-b step N: ...`.

## Steps

DOM contract (fixed now so steps 3 and 4 can run in parallel). Ids in `index.html`, used by `app.js`:
`range` (buttons `data-range="7|30|90|0"`), `tiles` (4 cards `tile-sessions|tile-ms|tile-tokens|tile-errors`, each with `<span id="val-…">`, `<span id="chg-…">`, `<canvas id="spark-…">`),
`chart` (canvas), `metric` (2 buttons `data-metric="ms|tokens"`), `group` (2 buttons `data-group="agent|stage"`), `side` (intent list), `sessions-q` (search),
and the current ids kept: `intents`, `trace`, filters, `agents`, sessions table, events table, `msg`. Classes set by `app.js` and defined in `tailwind.css` `@layer components`:
`dot-0..7`, `dot-other`, `badge-ok`, `badge-err`, `chg-up`, `chg-down`.

1. **Vendor Chart.js 4.6.2 (supply chain).** In a new empty dir under `$S`, run `npm pack chart.js@4.6.2` and unpack it with `tar -xzf` (nothing from the package is run). Check `shasum -a 256 package/dist/chart.umd.min.js` is `3f288f4f26882c26b58931fb586a9b4f30370b5de38d69dc005b0bd05b08e113` and equals the copy at `$S/libs/chart.js-4.6.2/package/dist/chart.umd.min.js`. Copy it unchanged to `rust-cli/monitor/assets/chart.umd.min.js`. Stray file `3f288f4f` in the intent folder: it does not exist (the folder holds only `intent.md`, `spec.md`, `state.json`, and `find` finds no such file), so there is nothing to delete; re-check with `ls` at the end. Do not commit yet; commit with step 2.
2. **Route and tests in `http.rs` (test-first).**
   a. Write tests first, plus `const CHART_JS: &str = include_str!("assets/chart.umd.min.js");` (needed to compile) with a provenance comment: `npm pack chart.js@4.6.2`, the sha256, and the manual update steps (owner checks `npm view chart.js version` and advisories at each release, re-vendors, updates banner and sha256 here and in the test).
   b. `assets_are_csp_safe`: keep the loop over `index.html`, `app.js`, `app.css` exactly. Add the vendored check: exact 5-line banner; text after the banner has none of `innerHTML outerHTML insertAdjacentHTML document.write eval( new Function style= http:// url( @import`; after removing `https://github.com/kurkle/color#readme` there is no `https://`; `.style.` is allowed only here.
   c. New test `chart_js_is_served`: build a `Ctx` like the existing session test; `GET /chart.umd.min.js` gives 200, `text/javascript` content type, body starts with the banner; `/chart.umd.min.js?x=1` gives 404.
   d. Run `cargo test --locked monitor::http`. Expected: `chart_js_is_served` is red (404). Then add the route arm `("/chart.umd.min.js", None) => return Response::ok("text/javascript; charset=utf-8", CHART_JS.to_owned())` after `/app.js` and see it go green. `CSP` is not touched.
   e. Mutation proof: append `// innerHTML` to `app.js`, run `cargo test --locked assets_are_csp_safe`, see `app.js contains innerHTML`; revert with `git checkout -- rust-cli/monitor/assets/app.js`. Append `innerHTML` to `chart.umd.min.js` (after step 2 commit, or before commit with a copy from `$S`), see the vendored check fail, restore the file and re-check the sha256.
   f. Commit `chart.umd.min.js` and `http.rs`.
3. **Front-end markup and theme (`index.html` + `tailwind.css`)** [parallel with step 4 and 5 after the DOM contract]. New layout: `lg:grid-cols-[264px_minmax(0,1fr)]` sidebar plus main; header (range, Refresh, Auto-refresh, status, tz); 4 tiles; chart card (metric toggle, group switch, `h-72` relative parent); Agents table; sessions card with search; Intents table `id="intents"` with 9 `<th>` and the 4 token headers; filters, timeline, events table as today. `<script src="/chart.umd.min.js" defer>` before `/app.js`. Sparkline parents `relative h-10`. Sidebar footer: `Charts: Chart.js (MIT).` as plain text. No `style=`, no `https://`, no `url(`, no `<svg>`. `tailwind.css`: dark default in `@theme static` (`#060606`, accent `#5fe08a`, panel, line, text, muted, ok, bad, okbg, badbg), light in `@layer base { @media (prefers-color-scheme: light) { :root { … } } }` (muted `#66645e`), `--series-1..8` for both modes, `color-scheme: dark light`, mono font stack, gradient cards, component classes from the contract. Keep the existing header comment with the build command.
4. **`app.js` logic and charts** [parallel with step 3]. Keep `dur()`, `fill()`, `options()`, `progress()`, the token header rule, the 5 s refresh. Add: `limit=5000` and the `latest 5000 only` note; `range` state (default 30) with `aria-pressed`; `bounds(now)`; ops = events where `event !== 'session.usage'`; Sessions, Agent time, Errors, Tokens per spec (snapshot deltas over all loaded events, `null` adds nothing); `% change` text (`▲ +12%`, `▼`, `new`, `–`; Errors inverted colour class); buckets (day, or hour when the period spans 2 days or less) with `MM-DD` / `HH:00` labels; 5 Chart.js objects created once, `update('none')`, `animation:false`; colours read with `getComputedStyle` from `--series-N` and `--color-*`, 9th entity folds to grey `Other`; gradient via `createLinearGradient` and a small glow plugin (`shadowBlur` set and restored); `matchMedia` change calls `render()`; `window.Chart` missing means tables still render; sidebar from every `trace_id` (first-seen dot index, newest-first order, click sets `#trace` and calls `render()`, `All intents` clears); sessions `Outcome` badge and search over `session_id`, `checkpoint`, `outcome`, `usage_status`; tables follow range; events table capped at 1000 rows with `Showing 1000 of N events`; empty range text. No `innerHTML`, `style=`, `.style.`, `http://`, `https://`, `console.`, `localStorage`, `url(`; the word `token` only on the two allowed lines. Before coding the Tokens tile, check the real field names (`input_tokens`, `output_tokens`) in `rust-cli/telemetry.rs` and `store.rs`.
5. **Sample data script** [parallel, independent of 3 and 4]. `.dtech-aidlc/intents/redesign-monitor-dashboard-b/make-sample.mjs <dir>` writes `<dir>/.dtech-aidlc/telemetry/events-sample.jsonl`: about 60 days, 8 intents with stage events across the six agents, about 10% `error`, `session.usage` snapshots for about 15 sessions with growing totals. Use the same event field names as `sample.jsonl`. Plain Node, no dependency. Commit it alone.
6. **Build `app.css` and commit with steps 3 and 4.** From the repo root run the exact command from the `tailwind.css` header (same one the repo used for 2.0.5 and later; see `CHANGELOG.md` 2.0.5 and Tailwind CLI 4.3.5):
   `T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify; rm -rf "$T"`
   Run it a second time and confirm `git diff` shows no new change. Check `head -c 17 app.css` prints `/*! tailwindcss v`. Run `cargo test --locked monitor::http`. Commit `tailwind.css`, `index.html`, `app.js` (if ready) and `app.css` together.
7. **Docs.** `CHANGELOG.md`: one entry (new look, range picker, route `/chart.umd.min.js`, `limit=5000`, binary +207 KB). `docs/runbook.md` monitor paragraph (about line 258): same facts in 2 lines. Do not bump `Cargo.toml` (see Open point below). Commit.
8. **Verify, fix, final commit.** Full `cargo test --locked`. Build `cargo build --locked`. Run the AC checks in the table below. Browser and screenshot work (AC12, AC15, AC17, AC21, AC23 and the visual parts of AC6, AC8, AC10, AC11, AC13) is done in step 8 with Orca's embedded browser (`orca-cli` skill): open the printed URL (the token sits in the `#` hash), take screenshots, read the console. Put the screenshot in `$S`, then open it and `board.png` (the reference screenshot in `$S`) with Read and compare sidebar, tiles, area chart, range picker, theme. Dark and light: use the browser's colour-scheme emulation if the tool has it; if not, flip macOS appearance and reload. If the console cannot be read through the tool, report AC12 as not verified and ask the owner to check DevTools. The owner's yes (side-by-side and real data) is a gate item, not mine to claim.

Parallel groups: **A** = steps 3, 4, 5 (after the DOM contract above; step 1-2 can also run alongside A because they only touch `http.rs` and the vendored file). **B** = step 6 and 7 need 3 (and 4 for the app.js bans) done. Step 8 is last. In practice: one worktree for steps 1-2, one for step 5, one for 3+4 (3 and 4 share the contract and both land before 6).

## Files touched

- `rust-cli/monitor/assets/chart.umd.min.js` — new, vendored Chart.js 4.6.2, unchanged bytes.
- `rust-cli/monitor/http.rs` — `CHART_JS` const, new route arm, CSP test extended with vendored check, new `chart_js_is_served` test. `CSP` not touched.
- `rust-cli/monitor/assets/index.html` — new markup, script tag.
- `rust-cli/monitor/assets/app.js` — range, tiles, charts, sidebar, badges, search, `limit=5000`.
- `rust-cli/monitor/assets/tailwind.css` — theme variables, series colours, component classes.
- `rust-cli/monitor/assets/app.css` — generated.
- `.dtech-aidlc/intents/redesign-monitor-dashboard-b/make-sample.mjs` — new, demo data (not in the binary).
- `.dtech-aidlc/intents/redesign-monitor-dashboard-b/plan.md` — this file.
- `CHANGELOG.md`, `docs/runbook.md` — one entry each.
- Not touched: `Cargo.toml`, `Cargo.lock`, `telemetry.rs`, `store.rs`, `session_usage.rs`.

## Test approach

Test-first only for the risky part: the CSP test (step 2). Red first (`chart_js_is_served` 404), then green, then two mutation runs (AC2, AC3) so we see the test can fail. Everything else is checked after it is written, with the command in the table. `B` means a browser check.

| AC | Step | Check |
|---|---|---|
| AC1 | 2, 6, 8 | `cargo test --locked monitor::http`, then full `cargo test --locked` |
| AC2 | 2 | mutation: append `// innerHTML` to `app.js`, test fails with `app.js contains innerHTML`, revert |
| AC3 | 2 | mutation on `chart.umd.min.js`, test fails; original passes |
| AC4 | 2, 8 | `curl -s -D-` against `cargo run -- monitor` with `Host: 127.0.0.1:PORT`; compare CSP header with `/app.js`; `?x=1` gives 404. The unit test `chart_js_is_served` covers it earlier. |
| AC5 | 1, 8 | `shasum -a 256`; fresh `npm pack` in empty dir; `git diff main -- Cargo.toml Cargo.lock` empty; `grep -rn "cdn\|jsdelivr\|unpkg"` on `index.html` and `app.js` empty |
| AC6 | 3, 4, 8 | B: 4 tiles, 5 canvases, no `<svg>`; `grep -c '<svg' index.html` is 0; change text visible |
| AC7 | 4, 8 | copy `enhance-ux-ui-of-monitor-dashboard/sample.jsonl` as `events-sample.jsonl` into an empty temp project, run the monitor, range All: B read Errors = 6 and Agent time `title` = `2,455 ms`. Counts already verified from the file: 23 events, 6 errors, 2455 ms, 0 usage events (so the Sessions tile is 0 here; that is right). |
| AC8 | 4, 8 | B with `make-sample.mjs` data: click 7d, 30d, 90d, All; numbers, chart, Agents table, Events count change; `aria-pressed` set |
| AC9 | 4, 8 | B: one tile checked by hand against the Events table for 30d; All shows `–` |
| AC10 | 4, 8 | B: toggle and switch change legend and values; switch disabled in Tokens mode |
| AC11 | 4, 8 | B: sidebar has N items, 8 distinct dots, click sets the Intent select and shows the timeline |
| AC12 | 4, 8 | B: Console has no `Content Security Policy`, `Refused`, `TrustedScript`, `Trusted Type`; Network shows only 127.0.0.1. If the tool cannot read the console, mark not verified. |
| AC13 | 4, 8 | B: every sessions row has `ok` or `error` badge; type `error` and rows filter; clear and they return |
| AC14 | 4, 8 | B: make a temp project with 5001 events (a one-line shell loop writing JSONL); status says `latest 5000 only`; the sample (fewer) does not; Network shows `/api/events?limit=5000` |
| AC15 | 3, 8 | B: dark and light screenshots after OS or emulated switch; axes, legend and grid change on the OS change without reload |
| AC16 | 3, 8 | `node <dataviz skill dir>/scripts/validate_palette.js "<light 8>" --mode light` prints `ALL CHECKS PASS`; dark set with `--mode dark --surface "#0f0f0f"`; find the skill's `scripts/` path at run time |
| AC17 | 3, 8 | B: computed `font-family` of a number starts with `"JetBrains Mono"`; no font request in Network |
| AC18 | 3, 4, 8 | `grep -c 'id="intents"' index.html` is 1; `intents_table_shows_usage` and `token_stays_in_the_header` pass; `grep -n "Bearer" app.js` shows one line; B: filters, Clear filters, Refresh, Auto-refresh work |
| AC19 | 6 | `head -c 17 app.css`; second build run gives no diff; `git status` shows the three files together |
| AC20 | 3, 8 | `grep -c "https://"` on `index.html` and `app.js` prints 0; `head -6 chart.umd.min.js` shows the banner; B: footer text read |
| AC21 | 5, 8 | `node make-sample.mjs "$D"` into an empty dir, run the monitor there; B: about 8 intents, 60 days, 4 non-zero tiles; screenshot next to `board.png`. Owner confirmation and the real-data check are gate items. |
| AC22 | 4, 8 | B: with 5001 events the Events table has at most 1000 rows and says `Showing 1000 of N events` (count rows with a console expression in the browser) |
| AC23 | 4, 8 | B: after 30 s with auto-refresh, `document.querySelectorAll('canvas').length` is 5 and the chart does not animate |

Browser checks (B) are done in step 8 with Orca's embedded browser, by screenshot and DOM reads, compared with `board.png` by eye. Pure-text checks (AC1-5, 16, 18-20) use shell commands and cargo only.

## Open points for the owner or caller

- The stray `3f288f4f` file is not in the intent folder (nothing to delete).
- Version bump: the spec says 2.3.0 "follows the release step", but AC5 wants no `Cargo.lock` change. This plan leaves `Cargo.toml` and `Cargo.lock` alone and writes the CHANGELOG entry under a `## 2.3.0` heading; the release step bumps the version.
- Chart.js MIT permission text: only the banner ships (spec risk, accepted). Adding Chart.js `LICENSE.md` stays a follow-up.

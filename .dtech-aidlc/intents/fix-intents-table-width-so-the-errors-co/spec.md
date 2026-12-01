# Spec: Fix Intents table width so the Errors column shows, and use Tailwind CSS to mark up the monitor dashboard

## Requirements
- **R1 Errors column visible.** At 1440 px, the Intents table fits in its box: no scroll inside the box, Errors header and cells fully inside. This also holds with an intent id of 60 characters. Traces to: Problem 1; Outcome 1; Signals 1, 2.
- **R2 Narrow window.** At 600 px the page has no horizontal page scroll. The Intents box may scroll sideways (Decision 5). Traces to: Outcome 1; Signals 2, 3.
- **R3 Tailwind markup.** `index.html` uses Tailwind utility classes. The served `/app.css` is Tailwind output, built from a committed source file. Traces to: Problem 2; Outcome 2; Signal 8.
- **R4 Same look and function as 2.0.3.** Same colors (light and dark), fonts, spacing, controls, sticky header and behavior. All parent acceptance criteria (AC1 to AC21) still pass. Traces to: Outcome 2; Signal 4.
- **R5 Rules kept.** CSP header byte-identical. No outside request, no inline script or style, no `innerHTML`. Read-only, `127.0.0.1` only, token model unchanged, no new telemetry. The asset guard tests still run on the served files and are not weaker. Traces to: Outcome 3; Signals 5, 6, 7, 10.
- **R6 Install unchanged.** `cargo install --path . --locked` works with no Node and no network for CSS. No `build.rs`. Only a person who changes styles needs the Tailwind CLI. Traces to: Who ("anyone who builds or installs"); Signal 9.

## Design

### Measured before design (2.0.3 assets, headless Chrome, sample log, scroll bars hidden)
| Case | Intents table | Intents box | Agents table | Box scrolls? |
|---|---|---|---|---|
| 1440 px, sample ids (max 14 chars) | 704 px | 692 px | 558 px | yes (12 px) |
| 1440 px, plus one 60-char id | 1042 px | 692 px | 558 px | yes |
| 1440 px, 60-char id, builder idea `minmax(26rem, max-content)` | 1042 px | 826 px | 558 px | yes, idea fails |
| 1440 px, sample ids, flex-wrap rule below | 704 px | 765 px | 558 px | no, side by side |
| 1440 px, 60-char id, flex-wrap rule below | 1042 px | 1408 px | 558 px | no, tables stack |
| 600 px, any id, flex-wrap rule below | 704 / 1042 px | 568 px | 558 px | yes (Decision 5); page: no |

The parent build saw 685 px because a real browser shows a 15 px page scroll bar. 704 + 558 + 24 gap = 1286 px, which still fits in 1393 px.

### Root cause and fix (R1, R2)
The grid makes two equal columns (`minmax(26rem, 1fr)`), so each table gets half the width, whatever its size. Fix: the two-table wrapper becomes a wrapping flex row. Each section takes its content width and grows to fill (`flex-auto`). When the two tables do not fit on one line, the second one goes below. `min-w-0` on each section keeps a wide table from pushing the page wider; then its box scrolls (only when one table alone is wider than the page).
- Wrapper: `<div class="flex flex-wrap gap-x-6">` (was `class="grid"`). The class `grid` must go: in Tailwind it means `display: grid`.
- Each of the two sections: `class="flex-auto min-w-0"`.
- Each table box: `class="overflow-x-auto"` (was `box`).

### Files that change
| File | Change |
|---|---|
| `rust-cli/monitor/assets/tailwind.css` | **New.** Tailwind source. Not served, not embedded. |
| `rust-cli/monitor/assets/app.css` | **Replaced** by the minified Tailwind output. Same path, same route, same `include_str!`. |
| `rust-cli/monitor/assets/index.html` | Old semantic classes replaced by utility classes. Ids, element order and text unchanged. |
| `rust-cli/monitor/http.rs` | Only `assets_are_csp_safe` in `mod tests` changes (see Guard). `CSP`, routes, headers and `token_stays_in_the_header` unchanged. |
| `README.md` | Develop section: one line with the rebuild command. |

Not changed: `app.js`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml`, all other Rust files. No `build.rs`.

### `tailwind.css` (source)
- Header comment: the exact rebuild command and the pinned version.
- Imports only `tailwindcss/theme.css` (layer theme) and `tailwindcss/utilities.css` (layer utilities), with the layer order declared first. **No preflight**: 2.0.3 used browser defaults (heading sizes, bold, margins, list style), so keeping them keeps the look with fewer classes and a smaller file.
- Automatic source detection off (`source(none)`); one `@source "./index.html"`. `app.js` is not scanned, so words in JS do not make stray rules.
- `@theme` sets `--font-sans: system-ui, sans-serif` and six colors with the 2.0.3 light values: `--color-bg #ffffff`, `--color-fg #191919`, `--color-muted #595959`, `--color-error #b3261e`, `--color-line #d0d0d0`, `--color-surface-2 #f4f4f4`.
- `@layer base`: dark values of the same six variables under `@media (prefers-color-scheme: dark)` (`#191919`, `#efefef`, `#a8a8a8`, `#ff8a80`, `#3a3a3a`, `#242424`); `color-scheme: light dark`; the `th, td` rule; the controls rule (`button, select, input:not([type="checkbox"])`); `:focus-visible`. These apply to elements that `app.js` makes, so a base rule is the one place to style them.
- Classes that `app.js` sets stay by name and get their style here with `@apply`: `num`, `err`, `has-error` (row left border), `stages` with `done` / `current`, `label`, and `#timeline li.span` / `li.step`. Same values as 2.0.3 `app.css`.

### `index.html` markup
- `body`, `main`, `header`, `h1`, `h2`, `#summary`, tiles, `#filters`, the two-table wrapper and boxes get utility classes with the 2.0.3 values (examples: `main` → `max-w-360 mx-auto px-4 pb-4`; tile → `bg-surface-2 rounded-md px-4 py-2 min-w-32`; muted text → `text-muted`).
- Static numeric headers: `text-right tabular-nums` instead of `num`.
- `#events` header row: `*:sticky *:top-0 *:bg-surface-2` on its `<tr>`.
- `#events` box keeps the hook class `scroll` (parent AC13 selects `#events .scroll`) next to `max-h-[70vh] overflow-auto`. All ids stay.
- No `style=` attribute, no `<style>`, no inline script. `<link rel="stylesheet" href="/app.css">` unchanged.

### Build of `app.css`
- Tool: Tailwind CLI **4.3.5**, pinned. Preferred: the standalone binary `tailwindcss-<os>-<arch>` from the v4.3.5 GitHub release (no Node). Same output: `npx @tailwindcss/cli@4.3.5`.
- Command, run from the repo root: `tailwindcss -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify`.
- The output always starts with `/*! tailwindcss v4.3.5 | MIT License | https://tailwindcss.com */` (checked in the 4.3.5 package: the compiler adds it). Minify drops all other comments.

### Guard change (`assets_are_csp_safe`, R5) — **critical**, human review
The licence banner has `https://`, so the test fails on Tailwind output. Removing the banner would drop the MIT notice, so the banner stays and the test changes like this:
1. `app.css` must start with `/*! tailwindcss v`. If not, fail (proves Tailwind output, Signal 8).
2. Cut `app.css` at the first `*/`. The cut part must equal `/*! tailwindcss v<digits and dots> | MIT License | https://tailwindcss.com */`. If not, fail.
3. Run the full banned list (unchanged, all 11 strings) and the inline `<script` check on the rest of `app.css`.
4. `index.html` and `app.js`: checked exactly as today, whole text, no exception.

So the only allowed `https://` is in that one fixed banner text at byte 0. CSS can still not load anything: `url(`, `@import`, `http://`, `https://` stay banned in every rule, and the CSP (`default-src 'none'`, `style-src 'self'`) blocks it anyway.

### Interfaces and data
No change. Routes `/`, `/app.js`, `/app.css`, `/api/events`, the token check, the headers and the event JSON stay the same. No new telemetry field or event.

### Decisions (default, change at review)
1. **Why Tailwind.** Decision (default, change at review): the goal is "utility classes in the markup, so style changes are easier". So "done" means: `index.html` uses utilities, `app.css` is generated, the look does not change.
2. **Build tool.** Decision (default, change at review): Tailwind CLI 4.3.5 (standalone binary preferred, `npx` allowed), needed only by a person who changes styles. `cargo install` needs no Node and no download. No `build.rs`.
3. **Generated CSS.** Decision (default, change at review): `app.css` is committed. No CI build step: it would need a binary download in CI, and CI is Rust-only today. Drift is caught by the rebuild-and-diff check (AC9) in this intent and by the same command in README Develop for later changes. Add a CI step when drift happens once.
4. **CSP and guard.** Decision (default, change at review): CSP stays byte-identical. The guard changes only as in "Guard change": one exact banner allowed at the start of `app.css`; `index.html` and `app.js` rules unchanged.
5. **600 px.** Decision (default, change at review): at 600 px the Intents box may scroll sideways (the table is 704 px, the page 568 px); the page must not. At 1440 px the box must not scroll, also with a 60-char id.
6. **Scope.** Decision (default, change at review): `app.js` does not change; its class names stay and get their style in `tailwind.css` with `@apply`. `app.css` is replaced by the generated file; the old hand-written rules move into `tailwind.css`.

Skipped: preflight, a CI stale check, a class-by-class test of `app.css`. Add when the owner asks or drift happens.

## Diagrams

Use case (flowchart, Mermaid has no use-case type):
```mermaid
flowchart LR
  user([Dashboard user]) --> view[View intents, agents, events]
  view --> errs[See Errors column with no box scroll]
  dev([Style changer]) --> edit[Edit index.html / tailwind.css]
  edit --> rebuild[Rebuild app.css with Tailwind CLI 4.3.5]
  inst([Installer]) --> install[cargo install --path . --locked, no Node]
```

Style change and check (new flow):
```mermaid
sequenceDiagram
  actor Dev as Style changer
  participant Src as tailwind.css + index.html
  participant CLI as Tailwind CLI 4.3.5
  participant Css as app.css (committed)
  participant Test as cargo test (assets_are_csp_safe)
  Dev->>Src: edit classes / theme
  Dev->>CLI: tailwindcss -i tailwind.css -o app.css --minify
  CLI->>Src: read @source index.html
  CLI->>Css: write banner + minified CSS
  Dev->>Test: cargo test --locked
  Test->>Css: banner exact at byte 0, rest passes banned list
  Test-->>Dev: pass, commit Src and Css together
```

Install and serve (changed only in where `app.css` comes from):
```mermaid
sequenceDiagram
  actor Inst as Installer
  participant Cargo as cargo install
  participant Http as monitor/http.rs
  actor Browser
  Inst->>Cargo: cargo install --path . --locked
  Cargo->>Http: include_str! index.html, app.js, app.css (committed files)
  Browser->>Http: GET / and GET /app.css (127.0.0.1)
  Http-->>Browser: INDEX / APP_CSS, same CSP header
  Browser->>Http: GET /api/events, Authorization: Bearer token
  Http-->>Browser: events JSON (unchanged)
```

Class, ER, state: none. No type, data or state changes.

## Acceptance criteria
Set-up: as in the parent spec. `T` is a temp project; copy `.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl` to `T/.dtech-aidlc/telemetry/events-2026-12-01.jsonl` (= `L`), run `dtech-aidlc monitor --port 4567` in `T`, open the URL. "Long id" = after `grep '"outcome":"error"' L | head -1 | jq -c '.trace_id="a-very-long-intent-id-for-width-testing-of-the-errors-column"' >> L` (60 chars). `BOX` = this console check:
`(()=>{const t=document.querySelector('#intents'),b=t.parentElement,r=b.getBoundingClientRect().right;return [b.scrollWidth===b.clientWidth,[...t.rows].every(x=>x.lastElementChild.getBoundingClientRect().right<=r+0.5)]})()`
"Base" = the same check on 2.0.3 assets (`git worktree add /tmp/base a09119a`, `cargo run` there).

- **AC1 (R1)**: Window 1440 px (real browser, scroll bar shown), sample log. `BOX` returns `[true,true]`. No scroll bar shows on the Intents box.
- **AC2 (R1)**: Window 1440 px, long id. `BOX` returns `[true,true]` (the tables stack).
- **AC3 (R1)**: Window 1440 px, sample log. `#intents` and `#agents` have the same `getBoundingClientRect().top` (still side by side).
- **AC4 (R2)**: Window 600 px, sample log and long id. `document.documentElement.scrollWidth <= innerWidth` is `true`. At 1440 px also `true`.
- **AC5 (R3)**: `head -c 70 rust-cli/monitor/assets/app.css` starts with `/*! tailwindcss v4.3.5 | MIT License | https://tailwindcss.com */`. `grep -c 'class="' rust-cli/monitor/assets/index.html` > 0 and `grep -cE 'class="(box|grid|tile|muted)"' rust-cli/monitor/assets/index.html` prints `0`.
- **AC6 (R3, R4)**: `grep -cE '@apply|@theme|@source|@import' rust-cli/monitor/assets/app.css` prints `0` (served file is built output, not source).
- **AC7 (R4)**: For light and dark (DevTools "Emulate prefers-color-scheme"), at 1440 px, this probe gives the same JSON on Base and on the new build: for `body, h1, h2, header, #summary > div, #summary strong, #intents th, #intents td, #refresh, #f-outcome, #f-text, #events thead th, .err, .has-error > td:first-child, ol.stages li.done, #tz`, read `fontSize, lineHeight, fontWeight, color, backgroundColor, paddingTop, paddingRight, paddingBottom, paddingLeft, borderBottomWidth, borderLeftWidth, borderTopLeftRadius, position` from `getComputedStyle` of the first match.
- **AC8 (R4)**: Parent AC1 to AC21 pass, run with the same method as the parent `test-report.md`. (Parent AC20 is read as: telemetry files unchanged and `jq -s 'map(keys)|add|unique' L` same before and after.)
- **AC9 (R3, R6)**: `tailwindcss -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify` (v4.3.5), then `git diff --exit-code rust-cli/monitor/assets/app.css` exits `0`.
- **AC10 (R5)**: `curl -sI http://127.0.0.1:4567/ | grep -i '^content-security-policy'` prints the same line on Base and on the new build (string compare). `git diff main -- rust-cli/monitor/http.rs` changes only lines after `#[cfg(test)]`.
- **AC11 (R5)**: With the page open for 15 s, the DevTools Network panel shows only requests to `127.0.0.1:4567`, and the console shows no CSP violation.
- **AC12 (R5)**: `cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings` pass. `cargo test assets_are_csp_safe` and `cargo test token_stays_in_the_header` each run at least 1 test and pass.
- **AC13 (R5)**: Guard not weaker. Each of these one-time edits makes `cargo test assets_are_csp_safe` fail (then revert): (a) add `https://x` after the banner in `app.css`; (b) add `url(` after the banner; (c) change the banner end to `| https://evil.example */`; (d) delete the banner; (e) add `https://x` to `index.html`; (f) add `.style.` to `app.js`.
- **AC14 (R5)**: `git diff --name-only main` lists only the five files in "Files that change". `git diff main -- rust-cli/monitor/assets/app.js rust-cli/telemetry.rs Cargo.toml Cargo.lock .github` is empty. `grep -c 'style=' rust-cli/monitor/assets/index.html` prints `0`.
- **AC15 (R6)**: `test ! -e build.rs && echo ok` prints `ok`. `env PATH="$HOME/.cargo/bin:/usr/bin:/bin" sh -c 'command -v node || echo no-node; cargo install --path . --locked --root "$(mktemp -d)"'` prints `no-node` and exits `0`.

## Risks
- **Guard change — critical, human review.** `assets_are_csp_safe` gets one exception: the fixed Tailwind banner at byte 0 of `app.css`. A wrong cut (for example, `contains` in place of "starts with", or a loose pattern) would let a URL in. AC13 proves it holds. `index.html` and `app.js` checks do not change.
- **Security, CSP.** No change to the `CSP` string; AC10 compares it. Built CSS is same-origin; `url(`, `@import` and remote URLs stay banned, and `default-src 'none'` blocks loads anyway.
- **Supply chain.** The Tailwind binary or npm package runs only on a style changer's machine, never at install or in CI. Pin 4.3.5; record the binary's SHA-256 in the plan Build notes. The output is reviewed through AC5, AC6, AC9, AC13.
- **Stale CSS (drift).** A class added to `index.html` without a rebuild has no style. No CI check (Decision 3); AC9 here and the README command later. Commit `tailwind.css`, `index.html` and `app.css` together.
- **Review of a one-line file.** Minified `app.css` is hard to read in a diff. Review `tailwind.css` and `index.html`; AC9 proves `app.css` matches them.
- **Browser support (compatibility).** Tailwind v4 output uses cascade layers and `@property`; it targets Safari 16.4+, Chrome 111+, Firefox 128+. Older browsers may show the page with less style. Data and function are not affected.
- **Licence.** The MIT banner stays in the served file, as Tailwind's licence asks.
- **Look drift.** Utilities may give small differences (line height, radius). AC7 compares computed styles with 2.0.3 in light and dark.
- **Data and telemetry.** None. No data, field, event or route change (AC8, AC14).

## Skills applied
- ponytail (full mode, active in this session): fewest files, `app.js` unchanged, no preflight, no CI step, no `build.rs`.
- No brand, security, compliance, UX or architecture skill is in the organization skill list for this repo. The parent spec rules (CSP, colors and contrast, read-only, token) are used as the constraints.

# Intent: Fix Intents table width so the Errors column shows, and use Tailwind CSS to mark up the monitor dashboard

Parent intent: `enhance-ux-ui-of-monitor-dashboard` (shipped in 2.0.3, commit d32948c).

## Problem
Two requests, one bug and one change of tool.

**1. The Errors column is cut off (bug).** The parent build found it. At 1440 px window width the Intents table is 704 px wide, but its grid column is 685 px. The Errors column falls outside the box, so a person must scroll inside the table box to see it. A longer intent id makes it worse. Errors are the main signal of the Intents table (parent intent, signal 1), so the cut hides the most useful column.
- Where: `.grid { grid-template-columns: repeat(auto-fit, minmax(26rem, 1fr)); }` in `rust-cli/monitor/assets/app.css` (line 24), and `.box { overflow-x: auto; }`.
- The builder suggested `minmax(26rem, max-content)`. It is untested. It is a fix idea, not a decision.
- The 704 px and 685 px numbers come from the parent build; they are not written in `plan.md` Build notes. Re-measure them before the design stage.

**2. Use Tailwind CSS for the markup (proposed by requester).** Request text: "please use tailwindcss to markup the monitor dashboard". The reason is not given. The dashboard today is three embedded files (`index.html`, `app.css`, `app.js`, 293 lines in all) served with `include_str!` from `rust-cli/monitor/http.rs`.

**The Tailwind request clashes with current rules.** Facts from the code:
- The CSP is `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; ...` (`CSP` in `http.rs`, line 19). It allows no outside request and no inline style. The Tailwind Play CDN (a `<script>` from a CDN that adds `<style>` at run time) cannot run under it.
- Proper Tailwind needs a build step (Tailwind CLI through npm, or the standalone binary) that makes one static CSS file. The repo is pure Rust: one dependency (`serde_json`), `cargo install --path . --locked`, no Node. CI (`.github/workflows/ci.yml`) installs only Rust 1.100.
- The test `assets_are_csp_safe` in `http.rs` fails if an asset contains `style=`, `.style.`, `url(`, `@import`, `http://` or `https://`. Generated Tailwind CSS may carry some of these (for example a licence comment with a URL). Not checked yet.
- The parent intent said "no UI libraries that need a build step". The owner now asks for Tailwind, so this request overrides that rule for this intent. The other constraints stay.

## Who
- Users: anyone who runs `dtech-aidlc monitor` (the owner and project teams).
- Also affected: anyone who builds or installs dtech-aidlc from source, if a new build tool enters the chain.
- Asked by: the dtech-aidlc owner (Duc Tran Huu).
- Decides: the owner.

## Outcome
- The Errors column of the Intents table is fully visible, with no scroll inside the table box, at normal window widths, also with long intent ids.
- The monitor dashboard markup uses Tailwind CSS, and the dashboard looks and works as it does in 2.0.3 (the owner's real goal for Tailwind is an open question below).
- The dashboard keeps its rules: read-only, `127.0.0.1` only, per-run token, no outside request, no inline script or style, no new telemetry data.

## Signals of success
1. At 1440 px width, with the sample log (`.dtech-aidlc/intents/enhance-ux-ui-of-monitor-dashboard/sample.jsonl`), the Intents table `scrollWidth` equals its box `clientWidth` and the Errors header and its cells are fully inside the box. No inner scroll bar shows.
2. Same check at 600 px width, and with a test intent id of at least 60 characters (or the longest real id in the log). The Errors column is reachable without scrolling the table box sideways, or the owner agrees to another rule for narrow windows (open question 4).
3. There is no horizontal page scroll at 1440 px and at 600 px (parent signal 11 still holds).
4. All 14 signals of the parent intent still pass, checked with the same method as in the parent `test-report.md`.
5. The `Content-Security-Policy` header value is the same as in 2.0.3 (string compare), unless the owner approves a change in answer to open question 1.
6. Browser network log: every request goes to `127.0.0.1`. No request to a CDN. No CSP violation in the console.
7. `cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings` pass. The asset guard tests (`assets_are_csp_safe`, `token_stays_in_the_header`) still run on the served files and are not weakened. If the owner allows a change to them, the change is listed in the spec.
8. The served page uses Tailwind: the served CSS comes from Tailwind output, and `index.html` uses Tailwind utility classes. A reviewer can check this in the diff and in the served files.
9. `cargo install --path . --locked` still works on a machine with no Node (or whatever build tool the owner allows in open question 2), using the repo as checked in.
10. Telemetry log: no new field and no new event (compare a log written before and after).

## Out of scope
- Any other UX change beyond the table width and the move to Tailwind. No new feature, filter, chart or column.
- Any new telemetry, write action, remote access or change to the token model.
- Changes to the MCP server, the CLI or the telemetry code.
- Choosing how to meet the Tailwind request. That is a design question.

Open questions for the owner (not answered here):
1. **Why Tailwind?** Same style as your other projects? Easier to change styles later? Something else? The answer sets the real goal and what "done" means.
2. **Build step.** Tailwind needs a build tool that the repo does not have today. Is a new dev/CI tool accepted? Which kind: Node with npm, or the standalone Tailwind binary? Should it be needed only by people who change the CSS, or by everyone who runs `cargo install`?
3. **Generated CSS.** Is the built CSS file committed to the repo, or built in CI or `build.rs` on every build? Committed CSS keeps `cargo install` free of Node. Building it each time does not.
4. **CSP and guard tests.** The Play CDN cannot work under the current CSP. May the CSP stay exactly as it is (the safe default here)? If the generated CSS trips the `assets_are_csp_safe` guard, may the guard change, and how?
5. **Narrow windows.** At 600 px, should the Errors column always show without scroll, or may the table box scroll sideways there?
6. **Scope of "markup".** Does Tailwind cover `index.html` only, or also the classes that `app.js` sets on rows and cells? Is `app.css` removed or kept?

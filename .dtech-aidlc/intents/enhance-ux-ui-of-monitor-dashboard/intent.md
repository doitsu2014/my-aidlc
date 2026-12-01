# Intent: Enhance UX/UI of monitor dashboard

## Problem
The `dtech-aidlc monitor` page shows the telemetry, but it is hard to read and hard to use. The runbook says to use it "to see where intents wait: a long gap before `gate.approved` is a review bottleneck" (`docs/runbook.md`, line 252). The page does not make that easy.

Evidence from the current page (screenshot, 56 events) and the code (`rust-cli/monitor/assets/index.html`, `app.css`, `app.js`):

- Controls (Intent select, Refresh button) look like unstyled browser defaults. Text is small.
- The "Intents" table has five columns spread over a very wide page with large gaps. Stage is plain text. There is no view of how far each intent went through the six stages.
- Errors are a number only. In the sample, `error-cases` has 5 errors in 7 events and `no-such-intent` has 1 in 1. Neither row is marked.
- The "Events" table has 10 columns and about 56 rows, newest first. Time is a raw UTC string (`2026-12-01T08:52:27.272Z`) while the header shows local time (`3:52:55 PM`).
- Only an `error` outcome has a colour. Many cells show "-". The Origin column always shows `claude-session`.
- No filter by outcome, event or agent. No search. No grouping by intent or trace. `trace_id` and `span_id` are in the telemetry, but the page does not show the flow of one intent as a timeline.
- No summary numbers: error rate, or time (ms) by stage, agent or model.
- No sticky table header. The header row scrolls away.
- The page reads at most 1000 events (`limit=1000` in `app.js`). It refreshes every 5 seconds.

The owner wants to see the whole loop (logs and traces of the full process) and which model runs for which agent. The current page shows the model per event, but not as one view per agent.

Proposed by requester: "Enhance UX/UI of monitor dashboard". No specific design was given.

## Who
- Users: anyone who runs `dtech-aidlc monitor` to watch intents move through the loop (the owner and project teams).
- Asked by: the dtech-aidlc owner (Duc Tran Huu).
- Decides: the owner.

## Outcome
- A person can open the page and see, without reading raw rows, which intents exist, which stage each one is in, and which ones have errors.
- A person can follow one intent through the whole loop in time order.
- A person can see which model ran for which agent.
- A person can find events by outcome, event name, agent or text.
- Times use one format and one time zone on the whole page.
- The page is easy to read at normal viewing distance and uses the screen width well, on a laptop and on a narrow window.

Constraints that stay true (do not change):
- The dashboard is read-only and listens on 127.0.0.1 only.
- The per-run token is still required.
- No new data is collected. Titles, notes and artifact text are still never written to telemetry.
- The page still works under the current security rules: no inline script, no `innerHTML`, no outside network requests (see `CSP` in `rust-cli/monitor/http.rs`).

## Signals of success
Each signal below is checked by opening the page with the sample log (56 events, 3 intents) and, where noted, a log with 1000 events.

1. Error rows and error counts are visibly marked (not only by number). In the sample, the `error-cases` and `no-such-intent` rows are marked, and `full-loop-demo` (0 errors) is not.
2. Each intent row shows its position in the six stages (plan, design, build, test, deploy, maintain). The `full-loop-demo` row shows all stages done. The `error-cases` row shows it stopped at plan.
3. All times on the page (table, header, any timeline) use one format and one time zone. No raw `...Z` ISO string is shown as the main time value.
4. Choosing one intent shows its events as a time-ordered timeline built from `trace_id` and `span_id`. The step count matches the event count in the Intents table for that intent.
5. A person can narrow events by outcome, by event name and by agent, and by free text. After a filter, the shown count equals the number of matching rows. Clearing the filter restores all rows.
6. The page shows a summary with total events, error count and error rate. The numbers equal a count made directly from the `.jsonl` log.
7. The page shows, for each agent, which model(s) ran it and how many events. The result equals a count made directly from the `.jsonl` log.
8. The page shows time (ms) grouped by stage, agent or model. The result equals a sum made directly from the `.jsonl` log.
9. The table header stays visible when the event list scrolls.
10. Body text is at least 16 px (computed font size), and buttons and selects are styled (not browser default look).
11. At a window width of 1440 px and at 600 px, there is no horizontal page scroll caused by wide gaps. At 1440 px, table columns are not stretched with large empty gaps.
12. Light and dark colour themes both give readable text (contrast ratio at least 4.5:1 for body text).
13. Checks on the constraints pass: no request from the page leaves 127.0.0.1; a request without the token is refused; the page still loads with the current security header; no new field appears in the telemetry log file; the existing monitor tests still pass.
14. With 1000 events, the page loads and a filter responds in under 1 second on a normal laptop.

## Out of scope
- Any new telemetry field, new event, or new data source. Any write action (approve, start, edit) from the page.
- Remote access, login, user accounts, or any change to the token model.
- Charts or UI libraries that need an outside network or a build step. (Whether to add any chart at all is a design question.)
- Changes to the MCP server or the CLI commands other than the monitor page.
- Export, alerts and notifications.

Open questions (not answered here):
- The request says "no auto-refresh" and "no dark mode". The code already refreshes every 5 seconds (`setInterval(load, 5000)`) and sets `color-scheme: light dark` in `app.css`. Check the real behaviour in the screenshot environment. Is the need a visible refresh state and a pause control, or a manual theme choice, or neither?
- Is the 1000-event limit enough? Should the page read older days of telemetry?
- Which time zone should the page use: local, or UTC with a label?
- Which columns matter? Is Origin (always `claude-session`) hidden by default, or removed?
- How should the page show the model for an agent when the same agent ran with different models over time?
- Is "stage progress" based on the telemetry events only, or on `state.json`? Reading `state.json` would be new data for the monitor and needs the owner's decision.

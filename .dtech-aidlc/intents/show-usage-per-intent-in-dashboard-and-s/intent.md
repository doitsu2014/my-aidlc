# Intent: Show usage per intent in dashboard and store telemetry logs and traces in SQLite

## Problem
The requester wrote:

> "Usage view should be show in intent, aggregation and report for one intent. Current behavior, it is isolated on dashboard / monitor."
>
> "I want to store those data, and query those data from sqlite db instead of json file as current behavior"

**1. Usage is not tied to an intent.**
- `dtech-aidlc monitor` shows token usage only in a separate "Session token usage" card, one row per `session_id` (`rust-cli/monitor/assets/index.html` line 37, `app.js` lines 137-145).
- The Intents table groups events by `trace_id` and shows progress, last event, event count and error count. It has no token columns (`app.js` lines 108-118).
- The data has no link between the two. In `.dtech-aidlc/telemetry/events-2026-12-02.jsonl`, 0 of 16 workflow events have a `session_id`, and 0 of 15 `session.usage` events have a `trace_id`. `session_usage.rs` line 51 writes `session.usage` with no intent field.
- So no one can answer "how many tokens did intent X use?" from the dashboard or the data.

**2. Telemetry lives in JSONL files.**
- `rust-cli/telemetry.rs` appends each event to `.dtech-aidlc/telemetry/events-<date>.jsonl` (lines 2, 42, 56).
- `telemetry::query` reads every file whole (`read_to_string`), filters line by line on `trace` or `session`, and caps results at `limit` (default 1000, max 5000, line 14). The monitor's `/api/events` uses it (`monitor/http.rs` line 350).
- Each query scans all files. Aggregation such as totals per intent runs in browser JS over at most 5000 events.
- Current scale is small: one file, 31 lines, 11,855 bytes, 2 sessions. No one has reported a speed problem. The ask is about storage and query, not a measured slowdown.

**Proposed by requester:** use a SQLite database in place of the JSON files.

**Open question in the Problem:** a session can span many intents, and an intent can span many sessions. How should one session's tokens be split across intents? Unknown. See Out of scope.

## Who
- **Asked and decides:** the requester, who maintains dtech-aidlc and runs the monitor.
- **Affected:** anyone who runs `dtech-aidlc monitor` or `telemetry collect-session` in a project, and anyone who reads `.dtech-aidlc/telemetry/` directly.

## Outcome
- For one intent, a person can see its total token usage (input, output, cache read, cache write) in the monitor, in the same place as the intent's progress. They can also get a report for that one intent.
- Usage stays honest: unknown counts stay unknown, not zero, as they are today.
- Telemetry events (logs and traces, including `session.usage`) are stored in and read from a SQLite database. The monitor reads from that database, not from JSONL files.
- What happens to existing JSONL data follows one stated, written-down choice.

## Signals of success
1. **Per-intent totals shown.** For an intent with known usage, the monitor's intent view shows input, output, cache read and cache write totals. Check: open the monitor on a test project with 2+ intents that have usage.
2. **Totals match the store.** For each intent, the four totals in the monitor equal a SQL `SUM` over that intent's rows in the SQLite file (run with the `sqlite3` CLI). Expected difference: 0.
3. **One-intent report.** A command or view gives one intent's usage and events alone. Its totals equal the totals in signal 2.
4. **Unknown is not zero.** An intent whose only usage row has `null` counts shows "unknown", not `0`. A test checks this.
5. **No double count.** `session.usage` snapshots replace each other today. A test with 3 snapshots for one session gives the newest snapshot's numbers, not their sum.
6. **Writes go to SQLite.** After one `dtech-aidlc` stage command and one `telemetry collect-session` run on a clean project, the new events are rows in the SQLite file, and no new `events-*.jsonl` line appears (unless the chosen JSONL policy keeps an export).
7. **Reads come from SQLite.** With all `events-*.jsonl` files removed, the monitor still shows the same events, intents and usage.
8. **Old data handled as chosen.** The chosen JSONL policy (see Out of scope) is written in the spec and CHANGELOG, and a test proves it on the current `events-2026-12-02.jsonl` (31 events).
9. **No regression.** `cargo test` passes, including the existing `/api/events` auth, host, origin, method and bad-input checks in `monitor/http.rs` lines 373-395. `DTECH_AIDLC_TELEMETRY=off` still writes nothing.

## Out of scope
- New usage sources, such as subagent transcripts (`<session>/subagents/*.jsonl`). They stay uncounted, as in 2.0.8.
- Cost in money. This intent covers token counts only.
- Remote or shared databases, sync between machines, and retention or cleanup rules.
- Redesign of other monitor cards beyond what per-intent usage needs.

**Open questions (do not guess, the requester decides):**
1. How to link usage to an intent: record the intent on each `session.usage` event, or match by time window, or something else?
2. When one session spans several intents, how to split its tokens: whole session to each intent, split by time, or show as shared?
3. Existing JSONL files: migrate into SQLite once, keep them read-only beside the database, or drop them?
4. Keep a JSONL export (for `grep`, backups or other tools), or SQLite only?
5. SQLite dependency: the crate today depends only on `serde_json` (`Cargo.toml`). Which is fine: a bundled SQLite crate, the system SQLite library, or the `sqlite3` CLI?
6. Where the database file lives (for example under `.dtech-aidlc/telemetry/`) and whether git should ignore it.
7. Does "report for one intent" mean a monitor view, a CLI command, an MCP tool, or more than one?

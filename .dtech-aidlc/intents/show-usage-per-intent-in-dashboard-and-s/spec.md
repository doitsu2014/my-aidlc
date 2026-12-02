# Spec: Show usage per intent in dashboard and store telemetry logs and traces in SQLite

## Requirements

Each R traces to the intent's Problem (P1 usage not tied to an intent, P2 telemetry in JSONL) or Outcome (O1 per-intent totals and report, O2 honest unknown, O3 SQLite store and reads, O4 stated JSONL choice).

**Scope change (decided after the plan gate, overrides intent.md).** The intent.md "Out of scope" line says subagent transcripts (`<session>/subagents/*.jsonl`) stay uncounted. That line is void. This intent counts them (R3). The tester must check R3 and must not fail the build for counting subagents. Every other "Out of scope" line still holds (no money cost, no remote DB, no retention rules, no redesign of other cards).

- **R1 (P1, O1) Link by transcript.** `dtech-aidlc telemetry collect-session --hook` (Stop and SessionEnd) finds intent ids in the session transcript: in each turn's `/dtech-aidlc-* <id>` slash command, and in dtech-aidlc tool calls (MCP tools `mcp__dtech-aidlc__*` and Bash calls of the `dtech-aidlc` CLI). No current-intent file. No time-window matching.
- **R2 (P1, O1) Split per turn.** Usage is split per turn using the delta of the running totals (the snapshot totals are cumulative). A turn that names one intent goes to that intent. A turn that names no id goes to the last intent this session named. If none yet, it goes to `(unattributed)`. A turn that names two or more intents goes to `(shared)`. Invariant: sum of intent rows + `(unattributed)` + `(shared)` = session total, difference 0.
- **R3 (scope change, O1) Count subagent transcripts.** Each `<session>/subagents/*.jsonl` file is counted. The intent id in the subagent's first prompt picks the owner: one id gives that intent, none gives `(unattributed)`, two or more give `(shared)`. No double count with the main transcript.
- **R4 (P2, O3) Writes go to SQLite.** `telemetry::record` writes each event (workflow events and `session.usage`) as a row in a SQLite database. It appends no new `events-*.jsonl` line.
- **R5 (P2, O3) Reads come from SQLite.** `telemetry::query` and the monitor `/api/events` read from the database. Same query keys (`trace`, `session`, `limit`), same limits, same JSON shape. With all `events-*.jsonl` files removed, the monitor shows the same events.
- **R6 (P1, O1) Usage in the Intents table.** The monitor Intents table shows input, output, cache read and cache write totals per intent, in the same row as progress. Rows for `(unattributed)` and `(shared)` show after the intents.
- **R7 (O1) Report for one intent.** `dtech-aidlc usage <id> [--json]` and `GET /api/usage?trace=<id>` give one intent's totals, its sessions, and its event and error counts. Totals equal the totals in the Intents table.
- **R8 (O2) Honest counts.** An unknown count (`null`) stays unknown: never `0` in the database, API, CLI or monitor. A session's later snapshot replaces its earlier rows, so 3 snapshots give the newest numbers, not their sum. A rerun of the collector adds nothing.
- **R9 (O4) Old JSONL data.** Existing `events-*.jsonl` files are imported once into the database and left in place, untouched. The choice is written in this spec and in the CHANGELOG.
- **R10 (no regression) Keep today's guards.** `DTECH_AIDLC_TELEMETRY=off` writes and reads no transcript and no database. A write failure never fails a workflow operation or the hook. The `/api/events` auth, host, origin, method and bad-input checks stay. Events keep ids, names and timings only: no prompt text, titles or notes reach the database.

## Design

I read `telemetry.rs`, `session_usage.rs`, `intent.rs` (`traced`), `main.rs`, `install.rs`, `mcp/mod.rs`, `monitor/http.rs`, `monitor/assets/{app.js,index.html}`, `Cargo.toml`, the tests, and a real transcript (rows, slash command rows, tool_use rows, subagent files).

### Facts from the code and a real transcript

- Real transcript rows: a slash command is a `user` row whose string content holds `<command-name>/dtech-aidlc-design</command-name>` and `<command-args>show-usage-...</command-args>`. A tool result is a `user` row whose content array has a `tool_result` block. A prompt is any other `user` row. Assistant rows hold `message.id`, `message.usage`, and `tool_use` blocks (`name`, `input`).
- Subagent files sit at `<session-id>/subagents/agent-<agentId>.jsonl`. Their rows carry `isSidechain: true` and the parent `sessionId`. Their first row is the prompt `user` row. Today `normalize` skips `isSidechain` rows, so they are never counted.
- `telemetry/.gitignore` already holds `*`, so a database file in that folder is already ignored by git.
- `.mcp.json` and the MCP tool list (4 tools) stay unchanged (`tests/mcp.rs` asserts the names).

### Storage: `rust-cli/store.rs` (new, small) and `telemetry.rs`

- `Cargo.toml`: add `rusqlite` with `features = ["bundled"]` (latest 0.3x that builds on Rust 1.100). Bundled SQLite means no system library and no `sqlite3` CLI at run time. It builds C code, so a C compiler is needed (CI runners for the 3 OS have one).
- File: `.dtech-aidlc/telemetry/telemetry.db`. One file, default rollback journal (no `-wal` file), `busy_timeout` 2000 ms (the hook timeout is 5 s). The symlink checks in `record` now cover the folder, `.gitignore` and `telemetry.db`.
- `store::open(root)` creates the folder, `.gitignore` (`*`) and the database, sets `PRAGMA user_version = 1`, and runs the one-time import (R9). `store::open_existing(root)` returns `None` when no database exists and no legacy JSONL exists, so a query on a fresh folder creates nothing.
- Tables (see ER diagram):
  - `events(id INTEGER PRIMARY KEY, ts, event, trace_id, span_id, session_id, stage, agent, model, via, origin, outcome, ms INTEGER, json TEXT)`. `json` is the full event object exactly as the JSONL line was, so the API shape and the `session.usage` fields do not change. The columns are copies for indexing. Indexes on `trace_id`, `session_id`.
  - `usage_turns(session_id, source, turn INTEGER, owner, ts, input_tokens INTEGER NULL, output_tokens INTEGER NULL, cache_read_input_tokens INTEGER NULL, cache_creation_input_tokens INTEGER NULL, status, reason, PRIMARY KEY(session_id, source, turn))`. `source` is `main` or `agent-<agentId>`. `owner` is an intent id, `(unattributed)` or `(shared)`. The two bracket names are not valid intent ids (`util::valid_id`), so they cannot collide. Column names match the existing `session.usage` fields. A count above `i64::MAX` is stored as `NULL` with reason `overflow`.
  - `meta(key PRIMARY KEY, value)`. Holds `jsonl_imported`.
- `telemetry::record(root, fields)`: same signature. Same `enabled()` check and symlink guards. It inserts one `events` row. Any error is ignored (as today). It no longer writes a JSONL file.
- `telemetry::query(root, q)`: same parser and same `(400, "bad_query")` errors. The two filters and the limit become SQL: newest `limit` rows (`ORDER BY id DESC LIMIT ?`) returned oldest first, as the `json` values. A database error returns `(503, "store_unavailable")` (503 already has a reason text in `http.rs`).
- New `telemetry::usage(root, q)`: query keys `trace=<id>` only (any other key or bad id is `(400, "bad_query")`). One SQL `GROUP BY owner`:
  `SELECT owner, SUM(input_tokens), SUM(output_tokens), SUM(cache_read_input_tokens), SUM(cache_creation_input_tokens), COUNT(*), SUM(status='available'), COUNT(DISTINCT session_id) FROM usage_turns GROUP BY owner`.
  SQL `SUM` skips `NULL` and returns `NULL` when every value is `NULL`, so "all unknown" stays `null` and is never `0`. Per owner the result has the four totals, `status` (`available` when every row is available, `unavailable` when no field of any row is known, else `partial`), `turns`, `sessions`. `partial` means the totals add only the known rows. Result: `{"usage":[{owner, input_tokens, ..., status, turns, sessions}]}`. With `trace=<id>` it returns that one owner.

### Import of old JSONL (R9)

On the first `store::open` of a project, when `meta.jsonl_imported` is absent: read every `events-*.jsonl` in name order, insert each valid JSON object line in file order (bad lines are skipped, as `query` does today), then set `jsonl_imported` in the same transaction. Files are never changed or deleted. No cap on the import (the old 31-file cap was a read cap). Old `session.usage` events have no `usage_turns` rows, because there is no transcript to re-read (no backfill, as the runbook says today). Their per-session numbers still show in the Session token usage card.

### Collector: `session_usage.rs`, `main.rs`

- `normalize` becomes a thin wrapper over a new `scan(reader, session, checkpoint, ids, main) -> (Value, Vec<Turn>)`. The existing parsing, caps (4 MiB line), status and reason rules are reused unchanged. `normalize(reader, session, checkpoint)` still returns the same `Value`, so the unit tests keep working. `main == false` is for subagent files: it does not skip `isSidechain` rows.
- Turns. A turn starts at each `user` row whose `message.content` has no `tool_result` block. Rows before the first such row belong to turn 0. Each response id (the existing `responses` map) is assigned to the turn of its last row that carries usage. A turn's usage is the sum of its responses. This equals the delta of the running totals: running total after turn k minus after turn k-1. If a running total is `null` (unknown) the delta is `null` too. Unknown never becomes `0`. The sum over all turns equals the snapshot total, so the invariant holds.
- Ids. `ids` = the directory names under `intent::intents_dir(root)` that pass `util::valid_id`. An id counts only when it appears as a whole token in:
  1. a slash command row whose command name starts `/dtech-aidlc-`: tokens of `<command-args>`;
  2. an assistant `tool_use` named `mcp__dtech-aidlc__*`: `input.id`;
  3. an assistant `tool_use` `Bash` whose command (split on whitespace and `;|&`) has a token equal to `dtech-aidlc` or ending `/dtech-aidlc`: tokens that equal a known id (so `cat .dtech-aidlc/intents/<id>/x.md` does not count);
  4. for a `start` call (MCP `start` or `dtech-aidlc start`): the id in its `tool_result` text (the new id is not in the input).
  Free prompt text, Agent tool calls and other tool results never count. Only ids are kept. No transcript text is stored.
- Split. Walk turns in order with `last: Option<id>`. One id: owner = that id, `last` = that id. No id: owner = `last`, or `(unattributed)` if `last` is `None`. Two or more: owner = `(shared)`, `last` is unchanged. The result is recomputed from turn 0 on every run, so reruns are idempotent.
- Subagents. After the main file, list `<dirname of the main file>/<session>/subagents/` (the same trusted-path checks as `source_path`: regular files, no symlinks, names `agent-*.jsonl`). At most 256 files. If more exist, write one row with `source = subagents-overflow`, owner `(unattributed)`, all counts `NULL`, status `unavailable`, reason `collection_limit` (unknown, not zero). Each file is scanned with `main = false`, one row (`turn` 0). The owner comes from the ids in its first `user` row text by the same whole-token rule over known ids.
- `session_usage::collect` returns the snapshot `Value` as today plus the usage rows. `main.rs::collect_session` records the `session.usage` event (unchanged fields) and then calls `store::replace_usage(root, session, rows)`. In one transaction: `DELETE FROM usage_turns WHERE session_id = ?`, then insert all main and subagent rows, plus the `session.usage` event insert. So a newer snapshot replaces the older rows, with no sum. `--json` and the plain output of `collect-session` keep printing the snapshot.
- The `session.usage` snapshot keeps `usage_scope: main_transcript`. Session total in the R2 invariant = main total + subagent totals, checked by SQL (see AC).

### Report and API (R7)

- `main.rs::run`: new arm `["usage", id]` (flag `--json` only). It checks `util::valid_id` and that the intent folder exists, calls `telemetry::usage(root, "trace=<id>")`, and counts events and errors with `telemetry::query`. It prints its own lines (the generic `render` hides `null`, so, like `collect_session`, it prints `unknown` for `null`). Fields: `id`, `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`, `status`, `turns`, `sessions` (list: first 8 chars, turns, tokens), `events`, `errors`. `--json` prints `null` as `null`. HELP text gets one line under Telemetry.
- `monitor/http.rs::route`: add `("/api/usage", _)` to the path match (Row 8) so it passes the same 405/421/403/401 checks, then dispatch by path: `/api/events` to `telemetry::query`, `/api/usage` to `telemetry::usage`. Unknown keys give 400. The existing tests are unchanged.
- The MCP tool list stays at 4 tools (agents call the CLI or read the monitor).

### Monitor: `monitor/assets/{index.html,app.js}`

- `index.html`: the Intents table gets 4 `th` (Input, Output, Cache read, Cache write), `text-right tabular-nums`, like the sessions card.
- `app.js`: `load()` also fetches `/api/usage` (same bearer header). If that fetch fails, events still render and token cells show `unknown`. In `render()` the Intents loop looks up `usage[id]` and fills the four cells with the existing `tok()` helper (`null` shows `unknown`). A `partial` status sets a `title` ("some turns unknown; sum of known turns") and a trailing `*`. After the intents, rows `(unattributed)` and `(shared)` appear when present (progress and other cells empty). The Session token usage card stays (it is per session, from the newest snapshot event) and the Agents table stays. No inline script or style (the CSP test stays green).

### Decisions on the open questions (recommended defaults, confirm at the gate)

3. Old JSONL: import once, keep the files untouched. 4. No JSONL export: SQLite only. 5. `rusqlite` with `bundled`. 6. `.dtech-aidlc/telemetry/telemetry.db`, ignored by the existing `*` rule. 7. Report = CLI `dtech-aidlc usage <id>` + the monitor Intents row + `/api/usage`; no MCP tool.

### Docs and release

Version 2.2.0. CHANGELOG entry: SQLite store, import choice, per-intent usage, subagents now counted (note the reversal of the 2.0.8 limit), the `usage` command, `/api/usage`. Update README ("one dependency", `events-<date>.jsonl` tree line), `docs/runbook.md` (synthetic example line 312 reads `events-*.jsonl`; use `/api/events` or `sqlite3`) and `docs/cheatsheet.md` (lines 135, 87). Rerun `dtech-aidlc install` is not needed (the hook command is unchanged); `cargo install` is needed.

### Tests to add or change (build stage)

`tests/telemetry.rs`, `tests/session_usage.rs`, `rust-cli/monitor/http.rs` tests: seed legacy JSONL still works because the first `query`/`open` imports it; tests that read raw `.jsonl` for privacy (`telemetry.rs` lines 31, 125) read the database bytes instead. New tests for each AC below.

## Diagrams

Use case.

```mermaid
flowchart LR
    Dev([Requester / maintainer])
    Claude([Claude Code session])
    subgraph dtech-aidlc
        UC1((Collect usage at Stop / SessionEnd))
        UC2((Attribute turns and subagents to intents))
        UC3((Store events and usage in SQLite))
        UC4((See usage per intent in monitor))
        UC5((Report one intent: usage CLI / api usage))
    end
    Claude --> UC1
    UC1 --> UC2 --> UC3
    Dev --> UC4
    Dev --> UC5
    UC4 -.reads.-> UC3
    UC5 -.reads.-> UC3
```

Sequence: hook collect, attribute, SQLite insert.

```mermaid
sequenceDiagram
    participant CC as Claude Code
    participant M as main.rs collect_session
    participant S as session_usage.rs
    participant FS as transcript + subagents/*.jsonl
    participant DB as store.rs telemetry.db
    CC->>M: Stop or SessionEnd, envelope on stdin
    M->>S: collect(root, envelope)
    S->>S: source_path checks, known ids from intents dir
    S->>FS: scan main file (turns, responses, id mentions)
    S->>S: split turns: one id, last id, unattributed, shared
    S->>FS: scan each subagents/agent-*.jsonl (owner from prompt id)
    S-->>M: snapshot Value + usage rows
    M->>DB: BEGIN
    M->>DB: INSERT events (session.usage)
    M->>DB: DELETE usage_turns WHERE session_id
    M->>DB: INSERT usage_turns rows (main + subagents)
    M->>DB: COMMIT
    Note over M,DB: any error is ignored, hook prints nothing and exits 0
```

Sequence: monitor and report query.

```mermaid
sequenceDiagram
    participant B as app.js (browser)
    participant H as monitor/http.rs route
    participant T as telemetry.rs
    participant DB as telemetry.db
    participant C as dtech-aidlc usage id
    B->>H: GET /api/events?limit=1000 (Bearer)
    H->>T: query(root, q)
    T->>DB: SELECT json FROM events ... LIMIT
    DB-->>B: events
    B->>H: GET /api/usage (Bearer)
    H->>T: usage(root, q)
    T->>DB: SELECT owner, SUM(...) FROM usage_turns GROUP BY owner
    DB-->>B: per-owner totals (null = unknown)
    B->>B: fill Intents table, unknown for null
    C->>T: usage(root, "trace=id") and query(root, "trace=id")
    T->>DB: same SQL with owner filter
    DB-->>C: totals, sessions, events, errors
```

ER diagram.

```mermaid
erDiagram
    EVENTS {
        integer id PK
        text ts
        text event
        text trace_id "intent id, nullable"
        text span_id
        text session_id "nullable"
        text stage
        text agent
        text model
        text via
        text origin
        text outcome
        integer ms
        text json "full event object"
    }
    USAGE_TURNS {
        text session_id PK
        text source PK "main or agent-id"
        integer turn PK
        text owner "intent id or (unattributed) or (shared)"
        text ts
        integer input_tokens "NULL = unknown"
        integer output_tokens
        integer cache_read_input_tokens
        integer cache_creation_input_tokens
        text status
        text reason
    }
    META {
        text key PK
        text value
    }
    EVENTS ||--o{ USAGE_TURNS : "session_id (logical, no FK)"
```

Intent folders (`state.json`) stay on disk and are not in the database. `USAGE_TURNS.owner` and `EVENTS.trace_id` hold the same intent id by value, with no foreign key.

## Acceptance criteria

Setup for the collector criteria: a synthetic project root and synthetic `CLAUDE_CONFIG_DIR` like `tests/session_usage.rs` (`Synthetic`), with intents `alpha` and `beta` created. Tests named here are new, in `tests/` unless stated. Manual SQL checks use `sqlite3 .dtech-aidlc/telemetry/telemetry.db`.

- **AC1 (R1):** Given a transcript whose turn 1 is `/dtech-aidlc-design alpha`, turn 2 has an assistant `tool_use` `mcp__dtech-aidlc__next` with `input.id = beta`, turn 3 has a Bash `tool_use` `dtech-aidlc report beta design`, and turn 4 has a Bash `cat .dtech-aidlc/intents/alpha/intent.md` and free text "alpha", When the collector runs, Then turn 1 owner is `alpha`, turn 2 and 3 owner `beta`, turn 4 owner `beta` (carried; the path and the free text name no intent). Test: `attribution_reads_commands_and_dtech_tool_calls`.
- **AC2 (R1):** Given a turn with `/dtech-aidlc-plan some idea` and an MCP `start` call whose tool result holds the new id `gamma`, When collected, Then that turn's owner is `gamma`. Test: `start_result_names_the_new_intent`.
- **AC3 (R1):** Given no current-intent file exists and the system clock differs from every row time, When collected, Then owners come only from the transcript (the test deletes any `.dtech-aidlc/current*` and uses old timestamps and gets the same owners as AC1). `grep -rn "current_intent\|time window" rust-cli/` returns nothing.
- **AC4 (R2):** Given turns `alpha`, (no id), `beta`, (no id) with known per-turn usage, When collected, Then turn 2 owner `alpha`, turn 4 owner `beta`, and each turn's counts equal the difference of the running totals (compute running totals in the test). Test: `turn_split_uses_deltas_and_last_intent`.
- **AC5 (R2):** Given a first turn naming no id, When collected, Then its owner is `(unattributed)`. Given a turn naming `alpha` and `beta`, Then its owner is `(shared)` and it is counted once. Given a no-id turn after a `(shared)` turn, Then its owner is the last single-intent turn's intent (shared does not move `last`). Test: `unattributed_and_shared_rows`.
- **AC6 (R2):** Command after a synthetic collect: `sqlite3 telemetry.db "SELECT SUM(input_tokens),SUM(output_tokens),SUM(cache_read_input_tokens),SUM(cache_creation_input_tokens) FROM usage_turns WHERE session_id='A' AND source='main'"` equals the four totals of the newest `session.usage` event for `A` in `events` (`json_extract(json,'$.input_tokens')` and so on). Expected difference: 0 for each field. Test: `owner_rows_sum_to_session_total`.
- **AC7 (R3):** Given `A/subagents/agent-x1.jsonl` whose first prompt names `alpha` (usage 10/2/30/4), `agent-x2.jsonl` naming no id (5/1/0/0), and `agent-x3.jsonl` naming `alpha` and `beta` (7/7/7/7), When collected, Then `usage_turns` has rows with source `agent-x1` owner `alpha`, `agent-x2` owner `(unattributed)`, `agent-x3` owner `(shared)`, with those counts; the main total is unchanged (no double count); a second run gives the same rows. Test: `subagent_files_are_counted_by_prompt_id`.
- **AC8 (R3):** Given a subagent directory with a symlinked file or a non-`agent-*.jsonl` name, When collected, Then that file is not read. Given 257 files, Then one row `subagents-overflow` with `NULL` counts and reason `collection_limit` exists and no count is `0`. Test: `subagent_guards_and_cap`.
- **AC9 (R4):** On a clean temp project, run `dtech-aidlc start "x"` and one `telemetry collect-session --hook` with a synthetic envelope. Then `sqlite3 telemetry.db "SELECT event FROM events ORDER BY id"` lists `intent.started` and `session.usage`, and `ls .dtech-aidlc/telemetry/` shows no `events-*.jsonl`. Test: `writes_go_to_sqlite_not_jsonl`.
- **AC10 (R5):** Given a project with events in the database and any `events-*.jsonl` deleted, When `telemetry::query(root,"limit=5000")` and `GET /api/events` run, Then the same events come back oldest first, in the same JSON shape. `query` keeps the 400 `bad_query` result for `x=1`, `limit=0`, `limit=99999`, `trace=../x`, `trace`. `trace` and `session` filters AND before the limit. Test: `query_reads_sqlite_and_keeps_contract` plus the existing `query_rejects_unknown_keys_and_bad_values`.
- **AC11 (R6):** Given 2 intents with usage and one `(unattributed)` row, When the monitor page loads (`cargo test` asset test checks `app.js` calls `/api/usage` and `index.html` has 9 `th` in `#intents`; manual: `dtech-aidlc monitor`, open the URL), Then each Intents row shows the four totals and the `(unattributed)` row shows after them. The monitor totals for each intent equal `sqlite3 telemetry.db "SELECT owner,SUM(input_tokens),SUM(output_tokens),SUM(cache_read_input_tokens),SUM(cache_creation_input_tokens) FROM usage_turns GROUP BY owner"`. Expected difference: 0.
- **AC12 (R7):** Given intent `alpha` with usage, When `dtech-aidlc usage alpha --json` runs, Then `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens` equal the `GET /api/usage?trace=alpha` values and the AC11 SQL row for `alpha`; `events` and `errors` equal `GET /api/events?trace=alpha` counts. `dtech-aidlc usage ../x` exits 1; `dtech-aidlc usage nope` (no folder) exits 1. `GET /api/usage?x=1` returns 400; without a bearer token 401; with `Host: localhost:<port>` 421; with `POST` 405. Test: `usage_report_matches_api_and_sql` and an added row in the `http.rs` route test.
- **AC13 (R8):** Given an intent whose only usage row has `NULL` counts, When `dtech-aidlc usage <id>` prints (non-JSON) and the API is read, Then the text shows `unknown` for the four counts (never `0`), `--json` shows `null`, and the monitor cell text is `unknown`. Test: `unknown_stays_unknown`. SQL: `SELECT COUNT(*) FROM usage_turns WHERE status!='available' AND (input_tokens=0 OR output_tokens=0 OR cache_read_input_tokens=0 OR cache_creation_input_tokens=0)` returns 0 for a transcript that was unreadable.
- **AC14 (R8):** Given 3 collector runs for one session with growing transcripts (totals 100, 150, 180 input tokens), When the third run ends, Then `SELECT SUM(input_tokens) FROM usage_turns WHERE session_id='A' AND source='main'` is 180 (not 430), and a fourth run on the same transcript leaves all rows unchanged. Test: `snapshots_replace_and_reruns_are_idempotent`.
- **AC15 (R8):** Given an intent with 2 known rows and 1 `NULL` row, Then its `status` is `partial`, its totals add the 2 known rows, and the monitor cell has the `*` marker and title. Test: `partial_status_for_mixed_rows`.
- **AC16 (R9):** Given the current `.dtech-aidlc/telemetry/events-2026-12-02.jsonl` (31 events) copied to a temp project and no database, When the monitor or `query` runs the first time, Then `SELECT COUNT(*) FROM events` is 31, `meta.jsonl_imported` is set, the JSONL file bytes are unchanged (compare checksums), and a second open imports nothing more (count stays 31). Test: `legacy_jsonl_is_imported_once_and_kept`. The CHANGELOG 2.2.0 entry states the choice (`grep -n "imported once" CHANGELOG.md`).
- **AC17 (R10):** Given `DTECH_AIDLC_TELEMETRY=off`, When any stage command and `collect-session` run, Then `.dtech-aidlc/telemetry/` does not exist and no transcript is read (existing tests at `tests/session_usage.rs` lines 391 and 460 stay green).
- **AC18 (R10):** Given a symlinked `.dtech-aidlc`, telemetry folder, `.gitignore` or `telemetry.db`, When an event is recorded, Then nothing is written outside the project (adapted `writer_rejects_symlink_destinations_including_dangling_links`). Given the database path is a directory or the DB is locked longer than the timeout, Then the stage command still succeeds and the hook exits 0.
- **AC19 (R10):** Given an envelope with `last_assistant_message` and transcript text `PRIVATE_CONTENT`, Then `grep -c PRIVATE_CONTENT .dtech-aidlc/telemetry/telemetry.db` prints 0 (ids only).
- **AC20 (R10):** `cargo test` passes on the full suite, including the `http.rs` tests for `/api/events` auth, host, origin, method and bad input and `assets_are_csp_safe`. `cargo clippy -- -D warnings` is clean. `git check-ignore -v .dtech-aidlc/telemetry/telemetry.db` prints the `.dtech-aidlc/telemetry/.gitignore` rule.
- **AC21 (R4, R5):** Given two processes (CLI stage command and hook) writing at once, When 50 events are written from each, Then `SELECT COUNT(*) FROM events` is 100 and no write returns an error to the caller. Test: `concurrent_writers_do_not_lose_events`.

## Risks

- **New dependency (compatibility, build).** The crate goes from one dependency (`serde_json`) to `rusqlite` plus the bundled SQLite C source. Build time and binary size grow, and a C compiler is needed on the build machine (macOS, Linux and Windows CI runners have one; a user on `cargo install` without a compiler fails to build). README says "one dependency": update it. Fallback: none that keeps Windows working (the system library and the `sqlite3` CLI both depend on the machine).
- **Data format change (data).** After upgrade, old binaries still write JSONL while new ones read only the database. The 2.2.0 CHANGELOG says to upgrade `dtech-aidlc` and `dtech-aidlc-mcp` together. Events written by a stale binary after the import are not shown. Not **regulated** or **critical** data: events are ids, names and timings.
- **Attribution is a heuristic (data accuracy).** Turns with no id inherit the last intent, so a turn about another topic is billed to the last intent. A turn that names an id only in free text is not linked. A multi-intent turn goes to `(shared)`. The real transcript row shapes (slash command text, `tool_result`) are not a published contract; a change in Claude Code can drop links silently (rows go to `(unattributed)`, never lost). Subagent prompts that name no id, or several ids, land in `(unattributed)` or `(shared)`.
- **Scope reversal (process).** Counting subagents reverses the 2.0.8 limit and the intent.md Out-of-scope line. The CHANGELOG and runbook must say so. Totals for existing sessions are not backfilled (hooks never read old transcripts); the Session token usage card (main transcript only) and the per-intent totals (main + subagents) differ by design. The card title should say "main transcript". Mark: the tester checks R3 against this spec.
- **Security (security, local only).** No new network surface, but `/api/usage` is a new route behind the same guards (auth, host, origin, GET only, exact query keys) and the monitor token stays in the header. Subagent file listing adds a directory read: reuse the symlink and containment checks of `source_path`, cap at 256 files and 4 MiB per line, regular files only. SQL uses bound parameters only (ids pass `util::valid_id`/`valid_session_id` first). Transcript text never reaches the database; only matched ids do. The database file mode follows the process umask, in an ignored folder, as the JSONL files did.
- **Concurrency (reliability).** Hook, CLI and MCP processes can write at once; the rollback journal plus a 2 s busy timeout can drop an event under heavy lock (as a failed append could before). A drop never fails the operation. The hook has a 5 s limit; scanning 256 large subagent files could exceed it and the hook is killed (`|| true`), leaving stale rows; the next Stop heals it.
- **Unknown vs zero (data honesty).** SQLite `SUM` hides unknown rows when others are known: mitigated by the `partial` status and the `*` marker. Counts above `i64::MAX` store as `NULL` with reason `overflow`.
- **UI width (compatibility).** Four more columns widen the Intents table (a prior intent fixed that table's width). The build stage must check the wrapped layout.
- No item here is marked **regulated** or **critical**.

## Skills applied

none. I checked the repo (no `SKILL.md`, no project skills folder) and the user skills folder (`orca-*`, `orchestration`, `reverse-engineer-anything`, `synced`): none covers brand, security, compliance, UX or architecture for this change. The `ponytail` rule (smallest working change) guided the design: one new module, no new abstraction layer, no MCP tool, no WAL, no export.

## Decisions to confirm at the gate

1. **Old JSONL (Q3):** import once into SQLite on first open, keep the files untouched (never delete).
2. **JSONL export (Q4):** none. SQLite only; use the `sqlite3` CLI for grep and backups.
3. **Dependency (Q5):** `rusqlite` with `bundled` (needs a C compiler to build).
4. **DB location (Q6):** `.dtech-aidlc/telemetry/telemetry.db`, git-ignored by the existing `*` rule in that folder.
5. **Report form (Q7):** CLI `dtech-aidlc usage <id> [--json]` + monitor Intents columns + `GET /api/usage?trace=<id>`. No MCP tool.
6. **Also my choice, confirm:** a subagent whose prompt names no id goes to `(unattributed)` (it does not inherit the last intent); a `(shared)` turn does not change the "last intent"; mixed known and unknown rows show as `partial` with the known sum; release as 2.2.0.

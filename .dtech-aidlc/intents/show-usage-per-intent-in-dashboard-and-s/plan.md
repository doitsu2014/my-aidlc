# Plan: Show usage per intent in dashboard and store telemetry logs and traces in SQLite

## Steps

Intent id: `show-usage-per-intent-in-dashboard-and-s`. Commit each step with a message that starts "show-usage-per-intent-in-dashboard-and-s step N". Version 2.2.0, spec "Decisions to confirm" defaults are accepted (import JSONL once and keep files, SQLite only, `rusqlite` bundled, `.dtech-aidlc/telemetry/telemetry.db`, no MCP tool, subagents counted).

Order and parallel work:
- Step 1 runs first. Nothing else starts before it passes.
- Track A (steps 2, 3) and track B (steps 4, 5, 6) touch different files and can run in parallel (two worktrees). Inside each track the steps run in order.
- Steps 7 to 10 need both tracks and run after them. Step 7 and step 8 share no file, so they can run in parallel. Step 9 needs step 8. Step 10 needs step 7 and step 8 (both change `rust-cli/main.rs` or read the new table). Steps 9 and 10 can run in parallel.
- Step 11 needs step 9. It can run in parallel with step 10.
- Step 12 (docs) can run in parallel with step 11. Step 13 runs last.

1. **De-risk the dependency.** Maps to R4 (build base), AC20.
   - Findings from the read-only check: the local cargo cache holds `libsqlite3-sys` 0.30.1, `cc`, `pkg-config`, `vcpkg`, `bitflags`, `smallvec`. It does NOT hold `rusqlite`, `fallible-streaming-iterator`, `fallible-iterator` 0.3 or `hashlink` 0.9. So no `rusqlite` version builds offline. This step needs network access to crates.io. If there is none, stop and report: step 1 is blocked.
   - Pick `rusqlite = { version = "0.32.1", features = ["bundled"] }`. Reason: its `libsqlite3-sys ^0.30.1` matches the one cached copy, and it is the oldest version that needs the fewest new crates. (0.34.0 needs `libsqlite3-sys ^0.32`, which is not cached.) Confirm it still resolves; if 0.32.1 is yanked or fails, move to the nearest version that builds and record the number here.
   - First try in a throwaway crate in the scratchpad folder: `cargo build --offline` (expected to fail, record the error), then `cargo build` with network. Confirm a C compiler is present (`/usr/bin/cc` is) and that `rustc` 1.100.1 compiles it.
   - Then add the line to `Cargo.toml`, run `cargo build --locked` after the lock is updated, and commit `Cargo.toml` and `Cargo.lock` together (CI uses `--locked`). Write the exact version and the new crates (about 6) in the commit message.
   - Check: `cargo build`, then `cargo test --no-run` pass with the dependency present and unused.

2. **Store: schema, open, one-time import.** Track A. Maps to R5, R9, R10 (AC16, AC18 part). Test first.
   - New `rust-cli/store.rs`: `open(root)` (symlink checks for `.dtech-aidlc`, the telemetry folder, `.gitignore` and `telemetry.db`; create folder and `.gitignore` `*\n`; open DB; `busy_timeout` 2000 ms; default rollback journal; `PRAGMA user_version = 1`; create tables `events`, `usage_turns`, `meta` and the two indexes with `IF NOT EXISTS`; run the import). `open_existing(root)` returns `None` when neither the DB nor any `events-*.jsonl` exists, so a query on a fresh folder creates nothing.
   - Import: when `meta.jsonl_imported` is absent, read `events-*.jsonl` in name order, insert each valid object line in file order (bad lines skipped), set `jsonl_imported` in the same transaction. Never change or delete the files. No file cap.
   - Do the schema create and the import inside one `BEGIN IMMEDIATE` transaction, so two processes that open a fresh project at the same time import once.
   - Add `pub mod store;` to `rust-cli/lib.rs`.
   - Tests first, in `tests/telemetry.rs`: `legacy_jsonl_is_imported_once_and_kept` (count, `meta.jsonl_imported`, file checksum unchanged, second open adds nothing, bad line skipped).

3. **Switch `record` and `query` to SQLite.** Track A, after step 2. Maps to R4, R5, R10 (AC9, AC10, AC17, AC18, AC19, AC21).
   - `rust-cli/telemetry.rs`: `record` keeps its signature, the `enabled()` check, and "any error is ignored". It calls `store::open` and inserts one `events` row (columns plus the full `json`). It no longer writes JSONL. Remove the `MAX_FILES` constant and the file code. Keep `dir()`.
   - `query` keeps the parser and the `(400, "bad_query")` errors. The filters and the limit become SQL (`ORDER BY id DESC LIMIT ?`, return oldest first, `json` values parsed). A DB error gives `(503, "store_unavailable")`. A fresh folder gives `{"events": []}` through `open_existing`.
   - Update the module doc comment (it says JSONL).
   - Adapt existing tests in `tests/telemetry.rs`:
     - the two privacy checks (lines 31 and 125) read `telemetry.db` bytes instead of `*.jsonl`;
     - `writer_rejects_symlink_destinations_including_dangling_links`: replace the `daily` case with a `telemetry.db` symlink;
     - `session_filters_preserve_snapshots_legacy_order_and_limits`: write both legacy files before the first read (the import runs once, so a file added later is not imported);
     - `session_query_keeps_newest_31_files_in_file_order` tests a cap that no longer exists. Replace it with `query_reads_sqlite_and_keeps_contract` (same JSON shape, oldest first, trace and session filters AND before the limit, default 1000, max 5000, `bad_query` for `x=1`, `limit=0`, `limit=99999`, `trace=../x`, `trace`).
   - New tests: `writes_go_to_sqlite_not_jsonl` (no `events-*.jsonl` created), `concurrent_writers_do_not_lose_events` (two groups of threads, 50 events each, each `record` opens its own connection, count 100), a test that a directory at the DB path and a held lock longer than the timeout do not fail the stage command, and AC17 (`DTECH_AIDLC_TELEMETRY=off` creates no folder).
   - The `http.rs` test that seeds `events-2026-01-01.jsonl` stays unchanged (the first query imports it).

4. **Collector: turns, per-turn deltas, `(unattributed)`, `(shared)`.** Track B, in `rust-cli/session_usage.rs` only. Maps to R2 (AC4, AC5, AC6 part). Test first (unit tests in the file).
   - Add `pub struct UsageRow { session, source, turn, owner, ts, counts: [Option<u64>;4], status, reason }`.
   - Make `normalize` a thin wrapper over new `scan(reader, session, checkpoint, ids, main) -> (Value, Vec<UsageRow>)`. Keep the line cap, status and reason rules as they are. `normalize(reader, session, checkpoint)` returns the same `Value`, so the existing unit tests stay green.
   - Turn rule from the spec: a turn starts at each `user` row with no `tool_result` block; rows before the first one are turn 0; each response id goes to the turn of its last row that carries usage; a turn's usage is the sum of its responses. A field of a turn is `None` when the snapshot total for that field is `None` (incomplete, unknown field, or overflow), so unknown is never `0` and the turns sum to the snapshot total.
   - Split with `last: Option<id>`: one id gives that id and sets `last`; no id gives `last` or `(unattributed)`; two or more give `(shared)` and leave `last`. A count above `i64::MAX` is a `None` row with reason `overflow`.
   - Tests first: `turn_split_uses_deltas_and_last_intent` (AC4, running totals computed in the test), `unattributed_and_shared_rows` (AC5), and a sum check (sum of owner rows = snapshot total, difference 0).

5. **Collector: read intent ids from the transcript.** Track B, after step 4, same file. Maps to R1 (AC1, AC2, AC3). Test first.
   - Parse slash command rows (`<command-name>/dtech-aidlc-...` and `<command-args>` tokens), assistant `tool_use` `mcp__dtech-aidlc__*` (`input.id`), Bash `tool_use` where a token equals `dtech-aidlc` or ends `/dtech-aidlc` (then tokens equal to a known id), and the `start` result text for the new id. Whole-token match against `ids` only. Free text, Agent calls and other tool results never count. Store ids only.
   - `ids` come from the directory names under `intent::intents_dir(root)` that pass `util::valid_id`. `collect` reads them.
   - Tests first: `attribution_reads_commands_and_dtech_tool_calls` (AC1), `start_result_names_the_new_intent` (AC2), AC3 (no current-intent file, old timestamps, same owners as AC1; `grep -rn "current_intent\|time window" rust-cli/` returns nothing).

6. **Collector: subagent transcripts.** Track B, after step 5, same file. Maps to R3 (AC7, AC8). Test first.
   - After the main file, list `<dir of main file>/<session>/subagents/` with the `source_path` checks (regular files, no symlinks, names `agent-*.jsonl`). At most 256 files. More than 256 gives one row `source = subagents-overflow`, owner `(unattributed)`, all counts `None`, status `unavailable`, reason `collection_limit`.
   - Scan each file with `main = false` (it does not skip `isSidechain` rows), one row at turn 0, source `agent-<agentId>`. Owner comes from known ids in the first `user` row: one id, none (`(unattributed)`), two or more (`(shared)`).
   - `collect` now returns `(Value, Vec<UsageRow>)`. Update its one caller in step 7. Existing tests that put a file named `child.jsonl` in `subagents/` must stay green (the name guard skips it).
   - Tests first: `subagent_files_are_counted_by_prompt_id` (AC7, second run gives the same rows, main total unchanged), `subagent_guards_and_cap` (AC8, symlink, wrong name, 257 files).

7. **Wire the hook: one transaction per snapshot.** After tracks A and B. Maps to R8, R10 (AC6, AC14, AC19). Test first.
   - `store.rs`: add `record_session(root, event_fields, session_id, rows)`. One transaction: insert the `session.usage` event, `DELETE FROM usage_turns WHERE session_id = ?`, insert all rows. Any error is ignored by the caller. Note: the spec text says `record` and then `replace_usage`; the sequence diagram says one transaction. The plan follows the diagram, so `collect_session` does not call `telemetry::record` for this event.
   - `rust-cli/main.rs::collect_session`: call `record_session` with the same event fields as today; the hook still prints nothing and exits 0. `--json` and plain output keep printing the snapshot.
   - Tests first (in `tests/session_usage.rs`, with `Synthetic`): `owner_rows_sum_to_session_total` (AC6, with `rusqlite` in the test, not the `sqlite3` CLI), `snapshots_replace_and_reruns_are_idempotent` (AC14, totals 100, 150, 180 give 180; a fourth run changes nothing), AC19 (`PRIVATE_CONTENT` is not in the DB bytes).

8. **`telemetry::usage`.** After step 3 (same file as step 3) and step 2. Maps to R7, R8 (AC13, AC15). Test first.
   - `usage(root, q)`: only key `trace=<id>` (other key or bad id gives `(400, "bad_query")`). One `GROUP BY owner` query from the spec. Per owner: four totals (`null` when all unknown), `status` (`available`, `unavailable`, `partial`), `turns`, `sessions`. With `trace`, return only that owner. A fresh folder gives `{"usage": []}`. DB error gives `(503, "store_unavailable")`.
   - Tests first: `unknown_stays_unknown` (only `NULL` rows give `null`, never `0`), `partial_status_for_mixed_rows` (2 known and 1 `NULL` row: `partial`, sum of the 2). Insert rows directly with `rusqlite` in the test.

9. **`/api/usage` route.** After step 8. Maps to R7, R10 (AC12 part, AC20). Test first.
   - `rust-cli/monitor/http.rs::route`: add `("/api/usage", _)` to the Row 8 match so it gets the same 405, 421, 403, 401 checks, then dispatch by path to `telemetry::query` or `telemetry::usage`. Update the Row 8 comment.
   - Extend the existing route test: `/api/usage?x=1` gives 400, no token 401, `Host: localhost` 421, `POST` 405. The existing `/api/events` rows stay unchanged.

10. **`dtech-aidlc usage <id> [--json]`.** After steps 7 and 8. Maps to R7, R8 (AC12, AC13). Test first.
    - `rust-cli/main.rs::run`: new arm `["usage", id]` with only `--json`. Check `util::valid_id` and that the intent folder exists (else exit 1). Call `telemetry::usage` and count events and errors with `telemetry::query`. Print `unknown` for `null` in text (like `collect_session`), `null` in `--json`. Fields: `id`, four totals, `status`, `turns`, `sessions` (first 8 chars, turns, tokens), `events`, `errors`. Add one line to `HELP` under Telemetry.
    - Tests first: `usage_report_matches_api_and_sql` (CLI `--json`, `telemetry::usage` and SQL agree; `usage ../x` and `usage nope` exit 1); the text-mode `unknown` check goes in `unknown_stays_unknown`.

11. **Monitor Intents table.** After step 9. Maps to R6, R8 (AC11, AC13 monitor, AC15 monitor). Test first for the asset check.
    - `rust-cli/monitor/assets/index.html`: add 4 `th` (Input, Output, Cache read, Cache write) with `text-right tabular-nums` to `#intents` (9 `th` in total).
    - `rust-cli/monitor/assets/app.js`: `load()` also fetches `/api/usage` with the same bearer header; a failed fetch leaves events rendering and token cells `unknown`. `render()` fills the four cells with the existing `tok()`; `partial` gets a `title` and a trailing `*`; rows `(unattributed)` and `(shared)` follow the intents when present. Title the Session token usage card "main transcript". No inline script or style, no `style=`, no `innerHTML`.
    - No Tailwind rebuild is needed: `text-right` and `tabular-nums` are already in `app.css` (the sessions card uses them). Confirm with `grep` before step 11 ends.
    - Test: add an asset test in `http.rs` (`app.js` contains `/api/usage`; `#intents` has 9 `th`). `assets_are_csp_safe` must stay green. Manual: `dtech-aidlc monitor`, check the wrapped table layout and that the totals match the SQL in AC11.

12. **Docs and release.** Parallel with step 11. Maps to R9 (AC16 grep), release.
    - `Cargo.toml` and `Cargo.lock` version 2.2.0. `CHANGELOG.md` 2.2.0 entry: SQLite store, "old JSONL files are imported once and left in place", per-intent usage, subagents now counted (reverses the 2.0.8 limit), `usage` command, `/api/usage`, upgrade `dtech-aidlc` and `dtech-aidlc-mcp` together, needs a C compiler to build.
    - `README.md` (line 45 "one dependency"; line 134 tree line `events-<date>.jsonl`; line 155 JSONL text), `docs/runbook.md` (line 274 file/query text; line 312 synthetic example `events-*.jsonl`: use `/api/events` or `sqlite3`; line 322), `docs/cheatsheet.md` (lines 72 and 135).
    - Check: `grep -n "imported once" CHANGELOG.md` finds the line; `grep -rn "events-" README.md docs` shows only legacy mentions.

13. **Final checks.** Last. Maps to AC20, AC3.
    - `cargo test --locked --no-fail-fast`, `cargo clippy --locked --all-targets -- -D warnings`, `git check-ignore -v .dtech-aidlc/telemetry/telemetry.db` (prints the `.dtech-aidlc/telemetry/.gitignore` rule), and the AC3 grep. Fix any failure in the step that caused it and update this plan if the work differs.

### As built (build stage, pass 2)

All 13 steps ran in one session, in order. Nothing was committed (the caller said not to). Differences from the plan above:

- Step 1: `rusqlite` 0.32.1 (bundled, SQLite 3.46.0) resolved and built as planned. Offline build failed with `no matching package named rusqlite found`; with network it passed. `Cargo.lock` gained 30 package entries (the plan said about 6): ahash, bitflags, bumpalo, cc, cfg-if, fallible-iterator, fallible-streaming-iterator, find-msvc-tools, getrandom, hashbrown, hashlink, js-sys, libc, libsqlite3-sys 0.30.1, once_cell, pkg-config, r-efi, rusqlite, rustversion, shlex, smallvec, syn, vcpkg, version_check, wasm-bindgen (and its 3 helper crates), zerocopy, zerocopy-derive.
- Step 2/3: `store.rs` also has `record_event` (used by `telemetry::record`) and `db_path`. `telemetry::stamp` (adds `v` and `ts`) is public because `main.rs` is a separate crate.
- Steps 4 to 6 share `session_usage.rs` and were built together. `scan` takes `ids` and `main`; `normalize` is now `#[cfg(test)]` (only unit tests use it). Subagent rows are made by `scan` with `main = false` and renamed to `agent-<id>`.
- Step 7: `store::record_session` does event insert, delete, row insert in one `BEGIN IMMEDIATE` transaction, as the sequence diagram says. `collect` returns `(Value, Vec<UsageRow>)`.
- Step 10: `usage` is handled in `main()` before `run` (it needs an exit code and `unknown` text). Logic is `telemetry::usage_report`. An intent with no usage rows reports `null` counts, status `unavailable`, turns 0.
- Step 11: the new asset test counts `<th>` and `<th ` (a plain `<th` count also matches `<thead`).
- Step 12: runbook gets a "Usage per intent" section. Lock-file version bumped to 2.2.0 by cargo.
- Not covered by an automatic test: the wrapped table layout and the `*` marker rendering in a real browser (no JS runtime in the test suite; `node --check` only).

## Files touched

- `Cargo.toml`, `Cargo.lock` — add `rusqlite` 0.32.1 (bundled), version 2.2.0.
- `rust-cli/store.rs` (new) — open, schema, one-time JSONL import, `record_event`, `record_session`.
- `rust-cli/lib.rs` — add `pub mod store;`.
- `rust-cli/telemetry.rs` — `record` and `query` use SQLite, new `usage`, doc comment.
- `rust-cli/session_usage.rs` — `UsageRow`, `scan`, turns, id detection, subagent files, new `collect` return type.
- `rust-cli/main.rs` — `collect_session` uses `record_session`; new `usage` arm; `HELP` line.
- `rust-cli/monitor/http.rs` — `/api/usage` route; route and asset tests.
- `rust-cli/monitor/assets/index.html`, `rust-cli/monitor/assets/app.js` — four columns, `/api/usage` fetch, `(unattributed)` and `(shared)` rows, card title.
- `tests/telemetry.rs` — adapted privacy, symlink, legacy and cap tests; new SQLite, import, concurrency and usage tests.
- `tests/session_usage.rs` — attribution, split, subagent, snapshot-replace and privacy tests.
- `CHANGELOG.md`, `README.md`, `docs/runbook.md`, `docs/cheatsheet.md` — release notes, JSONL text, runbook "Usage per intent" section.
- This `plan.md` — update if a step changes.
- Not touched: `rust-cli/mcp/*`, `.mcp.json`, `rust-cli/install.rs`, `rust-cli/intent.rs`, `rust-cli/monitor/assets/app.css`, `core/`.

## Test approach

- Test first (risky logic): step 2 (import), step 3 (contract and concurrency), steps 4 to 6 (attribution and split; invariant: intent rows + `(unattributed)` + `(shared)` = session total, difference 0), step 7 (replace, not sum), step 8 (unknown is never `0`).
- Step 1: build proof (`cargo build`, `cargo test --no-run`).
- Step 2: `legacy_jsonl_is_imported_once_and_kept` (AC16).
- Step 3: `query_reads_sqlite_and_keeps_contract` plus existing `query_rejects_unknown_keys_and_bad_values` (AC10); `writes_go_to_sqlite_not_jsonl` (AC9); adapted symlink test and the directory-at-DB-path and lock cases (AC18); `concurrent_writers_do_not_lose_events` (AC21); the off-switch check (AC17); the privacy tests on DB bytes (AC19 base).
- Step 4: `turn_split_uses_deltas_and_last_intent` (AC4), `unattributed_and_shared_rows` (AC5).
- Step 5: `attribution_reads_commands_and_dtech_tool_calls` (AC1), `start_result_names_the_new_intent` (AC2), AC3 test and grep.
- Step 6: `subagent_files_are_counted_by_prompt_id` (AC7), `subagent_guards_and_cap` (AC8).
- Step 7: `owner_rows_sum_to_session_total` (AC6), `snapshots_replace_and_reruns_are_idempotent` (AC14), AC19 grep on DB bytes.
- Step 8: `unknown_stays_unknown` (AC13), `partial_status_for_mixed_rows` (AC15).
- Step 9: extended `http.rs` route test (AC12 route part).
- Step 10: `usage_report_matches_api_and_sql` (AC12).
- Step 11: asset test (AC11 automatic part) and `assets_are_csp_safe`; manual monitor check for layout and for SQL equality (AC11, AC13, AC15 monitor part).
- Step 12: `grep` checks above.
- Step 13: AC20 full suite and clippy.
- Tests use `rusqlite` directly to read the DB. They do not need the `sqlite3` CLI. Run only the narrowest test file for each step (`cargo test --test telemetry`, `--test session_usage`, `cargo test --lib monitor`), then the full suite in step 13.
- Risks to watch during build: (a) no network means step 1 is blocked; (b) the first-open schema and import race between two processes (covered by the `BEGIN IMMEDIATE` rule and the concurrency test); (c) real transcript row shapes are not a published contract (use the real shapes listed in the spec Facts); (d) the 5 s hook limit with many subagent files (the 256 cap stays).

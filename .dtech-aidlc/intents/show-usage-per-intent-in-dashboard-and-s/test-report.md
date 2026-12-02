# Test report: Show usage per intent in dashboard and store telemetry logs and traces in SQLite

Scratch work: all manual checks ran in temp projects under the session scratchpad with the freshly built `target/debug/dtech-aidlc` and a synthetic `CLAUDE_CONFIG_DIR`. The real `.dtech-aidlc/telemetry/` was never opened by the new binary: it still holds only `events-2026-12-02.jsonl` (md5 `05f3eeae736241c5f52ccdbec8c7cddb`, same before and after) and no `telemetry.db`.

## Commands run

- `cargo test --locked --no-fail-fast` — exit 0
- `cargo clippy --locked --all-targets -- -D warnings` — exit 0
- `cargo build --locked` — exit 0
- `git check-ignore -v .dtech-aidlc/telemetry/telemetry.db` — exit 0 (prints `.dtech-aidlc/telemetry/.gitignore:1:*`)
- `grep -rn "current_intent\|time window" rust-cli/` — exit 1 (no match)
- `grep -n "imported once" CHANGELOG.md` — exit 0 (line 8)
- Scratch project: `dtech-aidlc start` x2, synthetic transcript (main + 3 subagent files, no `.dtech-aidlc/current*`, timestamps from 2001), `telemetry collect-session --hook` — exit 0
- `sqlite3` queries on the scratch `telemetry.db` (AC6, AC9, AC11, AC13, AC19) — exit 0
- `dtech-aidlc usage alpha-work` and `--json`, `usage gamma-2`, `usage delta-2 --json` — exit 0; `usage ../x` — exit 1; `usage nope` — exit 1
- `dtech-aidlc monitor` (scratch project) plus `curl` on `/api/usage`, `/api/events` — HTTP 200 / 400 / 401 / 421 / 405 as listed below
- Headless Google Chrome `--dump-dom`, `--screenshot`, and a DevTools script measuring table width at 1400, 1000 and 700 px — exit 0
- Legacy import: copy of the real `events-2026-12-02.jsonl` into a temp project, monitor `/api/events`, then `start` — exit 0
- Two-process run: 50x `dtech-aidlc start` and 50x `collect-session --hook` at once — 0 failures
- `DTECH_AIDLC_TELEMETRY=off` run of `start` and `collect-session`; project with a directory at `telemetry.db` — exit 0 each
- Monitor and Chrome processes were stopped (`pgrep` shows none of mine).

## Results

- Full suite: 94 passed, 0 failed, 0 ignored. By target: lib 30, artifact 3, config 4, e2e 4, install 4, intent_flow 16, mcp 3, session_usage 13, telemetry 17, main/mcp_main/doc 0.
- Clippy: clean, no warnings.
- Build: ok.
- All new tests named in the spec ran and passed: `attribution_reads_commands_and_dtech_tool_calls`, `start_result_names_the_new_intent`, `turn_split_uses_deltas_and_last_intent`, `unattributed_and_shared_rows`, `owner_rows_sum_to_session_total`, `subagent_files_are_counted_by_prompt_id`, `subagent_guards_and_cap`, `writes_go_to_sqlite_not_jsonl`, `query_reads_sqlite_and_keeps_contract`, `usage_report_matches_api_and_sql`, `unknown_stays_unknown`, `snapshots_replace_and_reruns_are_idempotent`, `partial_status_for_mixed_rows`, `legacy_jsonl_is_imported_once_and_kept`, `concurrent_writers_do_not_lose_events`, `writer_rejects_symlink_destinations_including_dangling_links`, `store_failures_never_fail_a_stage_command`, `private_text_never_reaches_the_database`, `assets_are_csp_safe`, `authenticated_session_queries_preserve_route_protections`.
- No flaky test seen in one run.
- Scratch transcript results (`usage_turns`): main turn 0 `(unattributed)` 5/1/0/0; turns 1, 2 and 4 `alpha-work`; turn 3 `(shared)`; turn 5 `beta-work`; `agent-x1` `alpha-work` 10/2/30/4; `agent-x2` `(unattributed)` 5/1/0/0; `agent-x3` `(shared)` 7/7/7/7.

## Acceptance criteria check

- AC1 — pass — test `attribution_reads_commands_and_dtech_tool_calls` passes. Scratch run (by hand): a slash command turn gave `alpha-work`, a free-text turn naming `beta-work` stayed with the carried `alpha-work`, a turn with two MCP `next` calls for two ids gave `(shared)`, and a later `/dtech-aidlc-design beta-work` turn gave `beta-work`. The single-id MCP call and the Bash `dtech-aidlc report` / `cat .../intent.md` cases were not run by hand; the automated test covers them.
- AC2 — pass — test `start_result_names_the_new_intent` passes. Not repeated on a real or scratch transcript.
- AC3 — pass — no `.dtech-aidlc/current*` file in the scratch project, timestamps set to 2001: owners came from the transcript only. `grep -rn "current_intent\|time window" rust-cli/` exit 1, no match.
- AC4 — pass — test `turn_split_uses_deltas_and_last_intent` passes (running totals computed in the test).
- AC5 — pass — test `unattributed_and_shared_rows` passes. Scratch run: first no-id turn `(unattributed)`, two-id turn `(shared)` counted once, next no-id turn went to `alpha-work` (shared did not move `last`).
- AC6 — pass — SQL on scratch DB: main rows sum 176/37/509/52 and newest `session.usage` event 176/37/509/52, difference 0 for all four. Test `owner_rows_sum_to_session_total` passes.
- AC7 — pass — R3 checked (subagents counted, not a failure): scratch rows match the spec counts and owners above; main total 176 has no double count; rerun gives the same count and owner values. Test `subagent_files_are_counted_by_prompt_id` passes.
- AC8 — pass — test `subagent_guards_and_cap` passes (symlink, wrong name, 257 files, `subagents-overflow` with NULL counts). Not repeated by hand.
- AC9 — pass — clean temp project after `start` x2 and one hook: `SELECT event FROM events ORDER BY id` gave `intent.started, intent.started, session.usage`; the telemetry folder holds only `telemetry.db`. Test `writes_go_to_sqlite_not_jsonl` passes.
- AC10 — pass — with all JSONL deleted after import, `/api/events?limit=5000` returned 50 events, oldest first. Tests `query_reads_sqlite_and_keeps_contract` and `query_rejects_unknown_keys_and_bad_values` pass.
- AC11 — pass — `/api/usage` and the rendered page match direct SQL, difference 0: `alpha-work` 163/35/533/47, `beta-work` 11/2/4/6, `delta-2` 30/3/3/3, `(unattributed)` 10/2/0/0, `(shared)` 14/8/9/10, `gamma-2` NULL. Headless Chrome DOM: `#intents` has 9 `th`, the four token cells per row, and `(unattributed)` and `(shared)` rows after the intents. Layout measured by DevTools: at 1400 px the table (1319 px) fits its container (1319 px); at 1000 and 700 px the table is 1002 px inside a container with `overflow-x: auto` that scrolls, and the page itself does not overflow. Asset test in `http.rs` passes. The screenshot `monitor.png` was saved but I could not view it (image read was blocked), so the visual look was not judged by eye.
- AC12 — pass — `usage alpha-work --json` gave 163/35/533/47, equal to `/api/usage?trace=alpha-work` and the SQL row; `events` 1 and `errors` 0 equal the `/api/events?trace=alpha-work` count (1). `usage ../x` exit 1, `usage nope` exit 1. `/api/usage?x=1` 400, no token 401, `Host: localhost:<port>` 421, POST 405. Test `usage_report_matches_api_and_sql` and the `http.rs` route rows pass.
- AC13 — pass — intent `gamma-2` (only a NULL row): text mode printed `unknown` for the four counts, `--json` printed `null`, `/api/usage` returned `null`, monitor cells showed `unknown`. The AC13 SQL (non-available rows with a 0 count) returned 0. Test `unknown_stays_unknown` passes.
- AC14 — pass, with a note — test `snapshots_replace_and_reruns_are_idempotent` passes (100, 150, 180 gives 180; rerun unchanged). On the scratch DB a rerun left owner, source, turn and all four counts identical (checksum of those columns equal), but the `ts` column of every `usage_turns` row changed to the new run time. The spec says "all rows unchanged"; the counts are unchanged and `ts` is the only difference.
- AC15 — pass — intent `delta-2` (2 known rows, 1 NULL row): API status `partial`, totals 30/3/3/3 (sum of the 2 known rows). Rendered cells show `30 *`, `3 *`, `3 *`, `3 *` with `title="some turns unknown; sum of known turns"`. Test `partial_status_for_mixed_rows` passes.
- AC16 — pass — copy of the real `events-2026-12-02.jsonl` (49 valid lines, 0 bad; the file has grown since the spec said 31) in a temp project with no DB: after the first monitor `/api/events` read, `SELECT COUNT(*) FROM events` was 49 and `meta.jsonl_imported` was set. File md5 unchanged. A later `start` raised the count to 50 (one new event), and the `jsonl_imported` key stayed single, so nothing was imported twice. CHANGELOG line 8 states "imported once". Test `legacy_jsonl_is_imported_once_and_kept` passes.
- AC17 — pass — with `DTECH_AIDLC_TELEMETRY=off`, `start` exit 0 and `collect-session --hook` exit 0; `.dtech-aidlc/telemetry/` was not created. Existing tests stay green.
- AC18 — pass — adapted test `writer_rejects_symlink_destinations_including_dangling_links` covers `.dtech-aidlc`, the telemetry folder, `.gitignore` and `telemetry.db` and passes. A directory at the `telemetry.db` path: `start` exit 0 and hook exit 0. The held-lock case is covered by test `store_failures_never_fail_a_stage_command` (passes); I did not run it by hand.
- AC19 — pass — `grep -c PRIVATE_CONTENT telemetry.db` printed 0 (grep exit 1, no match; `strings | grep -c PRIVATE` also 0). Test `private_text_never_reaches_the_database` passes.
- AC20 — pass — 94 tests pass including the `http.rs` route tests and `assets_are_csp_safe`; clippy with `-D warnings` is clean; `git check-ignore -v` prints the `.dtech-aidlc/telemetry/.gitignore` rule.
- AC21 — pass — 50x `start` and 50x hook at once from two shell loops: 0 failures, `SELECT COUNT(*) FROM events` is 100 (50 `intent.started`, 50 `session.usage`). Test `concurrent_writers_do_not_lose_events` passes.

Totals: 21 pass, 0 fail, 0 not checked.

## Gaps

- The screenshot of the monitor was not viewed (image read was blocked by a tool hook). Layout was checked by DevTools measurements and the rendered DOM, not by eye.
- Layout was checked in Chrome only, not Safari or Edge. At 1000 px or less the Intents table scrolls sideways inside its card.
- AC14: `ts` of every `usage_turns` row is rewritten on each run, so rows are not byte-identical across reruns (counts and owners are). Decide if `ts` should stay stable; this report does not call it a fail.
- AC2, AC8 and the held-lock part of AC18 rest on the automated tests only, not on a hand run.
- AC16 used 49 events, not the 31 named in the spec (the real file grew).
- The `unknown` display, `*` marker and bracket rows were checked with rows I inserted into the scratch DB (`gamma-2`, `delta-2`) plus a synthetic transcript; no real Claude Code transcript was collected.
- Stale-binary risk (old binary writes JSONL after import) is documented in the spec, not tested.
- Windows and Linux builds, and a clean-machine build without a C compiler, were not tested.

# Test report: Implement AC14

## Commands run

- `cargo test --locked --no-fail-fast` — exit 0
- `cargo clippy --locked --all-targets -- -D warnings` — exit 0
- `cp rust-cli/session_usage.rs <scratchpad>/session_usage.rs.fixed` — exit 0 (sha1 351b844d...)
- `git show 826d501:rust-cli/session_usage.rs > rust-cli/session_usage.rs` — exit 0 (temporary swap to the 2.2.0 file)
- `cargo test --locked --test session_usage` on the 2.2.0 file — exit 101 (3 failed, 12 passed)
- `cp <scratchpad>/session_usage.rs.fixed rust-cli/session_usage.rs` — exit 0
- `diff <scratchpad>/session_usage.rs.fixed rust-cli/session_usage.rs` — exit 0, identical; `shasum` is 351b844d21531fa2499b5b3133df0300d725a5c9 before and after
- `cargo test --locked --test session_usage` after restore — exit 0 (15 passed)
- AC2 checksum in a temp project (`<scratchpad>/ac2proj`, own `CLAUDE_CONFIG_DIR` and `HOME`): `dtech-aidlc telemetry collect-session --json` — exit 0; the AC2 `sqlite3 ... | shasum` command; `sleep 3`; collect again — exit 0; checksum again
- `cargo test --locked --test session_usage <name>` for `snapshots_replace_and_reruns_are_idempotent`, `turn_ts_comes_from_the_transcript`, `usage_session_order_survives_a_rerun`, `private_text_never_reaches_the_database` — exit 0 each
- `cargo test --locked --test telemetry usage_report_matches_api_and_sql` — exit 0
- `git diff --name-only | grep -E 'store.rs|telemetry.rs|monitor|schema'` — no output (no match)
- `grep -n '^version' Cargo.toml`, `grep -n -A1 'name = "dtech-aidlc"' Cargo.lock`, `grep -n '^## 2.2' CHANGELOG.md` — exit 0

## Results

- Full suite: 11 test binaries, 96 passed, 0 failed, 0 ignored. `tests/session_usage.rs` has 15 tests, all pass.
- Clippy with `-D warnings`: no warning, exit 0.
- Build: the test and clippy runs compile every target. Both finish with no error.
- Red proof (2.2.0 `session_usage.rs`, new tests kept): 3 failed, 12 passed.
  - `snapshots_replace_and_reruns_are_idempotent` fails at `tests/session_usage.rs:628`: `ts` is `'2026-12-02T06:17:30.799Z'` (the run clock), not the fixture time `2020-01-01T00:00:00.000Z`.
  - `turn_ts_comes_from_the_transcript` fails at line 663: left is four copies of `2026-12-02T06:17:30.722Z`, right is `[07.000Z, 20.000Z, None, None]` (fixture times and `NULL`).
  - `usage_session_order_survives_a_rerun` fails at line 721: left `["B", "A"]`, right `["A", "B"]`.
- Restore: the fixed file is back byte for byte (`diff` clean, same sha1). The suite passes again (15 of 15).
- AC2 checksum, both runs, equal: `7fd8874181a94184c1b61c1cc69924abe78dc094`. The two collects were 3 s apart. The dump has both rows with the fixture times:
  - `'A'|'main'|0|'alpha'|'2020-01-01T00:00:00.000Z'|100|5|2|3|'available'|'complete'`
  - `'A'|'main'|1|'alpha'|'2020-01-01T00:01:00.000Z'|50|7|1|1|'available'|'complete'`
- The binary only ran in the temp project. The real `.dtech-aidlc/telemetry/` folder was not used.

## Acceptance criteria check

- AC1 — pass — `snapshots_replace_and_reruns_are_idempotent` passes (exit 0). It asserts every `ts` equals `2020-01-01T00:00:00.000Z` (line 628 in the test file) and the dump is the same after a rerun. Red run shows it fails on 2.2.0.
- AC2 — pass — both checksums are `7fd8874181a94184c1b61c1cc69924abe78dc094` (see Results). Synthetic transcript, 3 s between runs.
- AC3 — pass — `turn_ts_comes_from_the_transcript` passes. It checks: the earlier row of turn 0 wins over a later row listed first (`07.000Z`); turn 1 keeps `20.000Z` after it grows (`r6`); a subagent row gets the smallest time of its file (`30.000Z`).
- AC4 — pass — same test. It asserts `None` for a turn with no `timestamp`, for a bad value (`x'; DROP`, `x'; PRIVATE_`), for a subagent file with no time, for the missing transcript of session `B`, and for `subagents-overflow`. It asserts every stored `ts` starts with `2020-01-01T00:00:` or is `NULL`, so none is near the run time. Red run shows run-time values on 2.2.0.
- AC5 — pass — `usage_dump` selects 11 columns (read in the test file). With the 2.2.0 `session_usage.rs` swapped in (not `git stash`, as the lead asked), the idempotence test fails at line 628 with a run-clock `ts`. After the restore it passes.
- AC6 — pass — `usage_session_order_survives_a_rerun` passes. With the 2.2.0 file it fails: `["B","A"]` against `["A","B"]`. After the restore it passes.
- AC7 — pass — the test asserts `seen == [100, 150, 180]` before line 628. That assertion passes in the green run. In the red run the test reaches line 628, so the 100/150/180 assertion held on 2.2.0 too.
- AC8 — pass — full suite 96 passed, 0 failed, with `usage_report_matches_api_and_sql` green (also run alone). `git diff --name-only` shows no `store.rs`, `telemetry.rs`, `monitor/` or schema file.
- AC9 — pass — `private_text_never_reaches_the_database` passes. `turn_ts_comes_from_the_transcript` uses `"x'; PRIVATE_"` as a timestamp, asserts that turn has `NULL`, and asserts the database bytes do not contain `PRIVATE_`.
- AC10 — pass — `Cargo.toml:3` is `version = "2.2.1"`. `Cargo.lock:48` is `version = "2.2.1"` for `dtech-aidlc`. `CHANGELOG.md:5` is `## 2.2.1` (above `## 2.2.0` at line 12). The badge file has `2.2.1`.

Count: 10 pass, 0 fail, 0 not checked.

## Gaps

- AC5 and AC6 say `git stash push -- rust-cli`. I used the file swap with `git show 826d501:...` as the lead asked, because stash can lose uncommitted work. The swap replaces only `session_usage.rs`, which is the only product file the fix changes in `rust-cli/`, so the proof is the same.
- AC2 used a synthetic transcript. No real transcript was run through the binary.
- AC4 and AC3 are checked through the test code only. I read the assertions but did not mutate them.
- AC8 "no change to SCHEMA": checked by the file list (`store.rs` unchanged), not by a separate schema diff.
- 2.2.0 rows already in an existing database keep their run-time `ts` until collected again. This is accepted in the spec. No test covers it.
- `.dtech-aidlc/config.json` shows a diff (3 lines). It was there before this stage and I did not touch it.
- Processes `dtech-aidlc-mcp --project .` (pid 16184) and `dtech-aidlc monitor` (pid 16356) were running when I checked. I did not start them, so I left them. I started no background process.
- No flaky test seen (one run each of the full suite).
- Nothing was committed or pushed. No gate command was run.

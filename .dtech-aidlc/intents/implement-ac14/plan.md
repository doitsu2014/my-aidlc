# Plan: Implement AC14

Spec checked against the code. It can be built as written, with two small notes (see "Spec notes" at the end). Decisions D1 to D5 are accepted: `ts` is the transcript turn time (earliest row time per turn), a changed turn keeps its `ts`, `usage` keeps `ORDER BY MIN(ts), session_id`, release 2.2.1, no usable time gives `NULL`.

No step runs in parallel. The diff is small and every step depends on the one before it. Steps 4 and 5 do not touch code, but they are one-line edits, so a second worktree is not worth it.

## Steps

1. **Tests first (R3, R1, R2, R4, R5; AC1, AC3 to AC7, AC9).** Edit `tests/session_usage.rs` only.
   - Add helper `at(row, "2026-01-01T00:00:00.000Z")` that sets `row["timestamp"]`.
   - Add helper `usage_dump(f)`: all 11 columns with `quote()`, `ORDER BY session_id, source, turn`. Keep `usage_rows()` for the other tests.
   - Change `snapshots_replace_and_reruns_are_idempotent`: fixture rows get `at(...)`. Keep the 100/150/180 loop (AC7). Compare `usage_dump` before and after the rerun. Assert every row has `ts` equal to the fixture time (a fixed value, so the result does not depend on clock speed).
   - Add `turn_ts_comes_from_the_transcript`. Cases: a later row listed before an earlier row in one turn gives the earlier time; a turn that grows between two snapshots keeps its `ts`; a row with no `timestamp`, a row with `"x'; PRIVATE_"` or `"x'; DROP"`, an unreadable transcript (missing file) and the `subagents-overflow` row (257 subagent files) all give `ts IS NULL`; a subagent file gives the smallest time in the file; no `ts` is near the run time; the database bytes do not contain `PRIVATE_` (AC9).
   - Add `usage_session_order_survives_a_rerun`: intent `alpha`, sessions `A` (older times) and `B` (newer times). Collect A, B, read `dtech-aidlc usage alpha --json`, collect A again, read again, compare `sessions`. B needs its own transcript `projects/custom-project/B.jsonl`, an envelope with `session_id` `B`, and rows with `sessionId` `B` (the existing helpers hard-code `A`; a foreign row is skipped by the parser). Add a small helper next to `Synthetic` for this, for example `Synthetic::as_session(&self, "B")` returning the envelope and writing the file.
   - **Red proof:** run `cargo test --test session_usage` on the unchanged `rust-cli/`. Expect `snapshots_replace_and_reruns_are_idempotent`, `turn_ts_comes_from_the_transcript` and `usage_session_order_survives_a_rerun` to fail and every other test to pass. Save the failure lines for the report. Do not commit red tests: commit after step 2.

2. **Fix `ts` in `rust-cli/session_usage.rs` (R1, R2; AC1, AC3, AC4, AC9).**
   - `UsageRow.ts` becomes `Option<String>`. `row_of` sets `ts: None`.
   - Add private `fn valid_ts(s: &str) -> bool`: length 20 to 30, only digits and `- : . T Z`.
   - Add a small private fn `note(stamps: &mut Vec<Option<String>>, turn: usize, row: &Value)`: if `row["timestamp"]` is a valid string, grow `stamps` to `turn + 1` and keep the smaller string (string compare is right for fixed-width ISO).
   - In `scan`: add `let mut stamps: Vec<Option<String>> = Vec::new();`. Call `note` in two places only: the turn-start user row (`results.is_empty()` branch, slot `starts - 1`), and each assistant row after the `main && sidechain` and `foreign` guards (slot `turn`).
   - Subagent return (`!main`): `let mut r = row_of(...); r.ts = stamps.iter().flatten().min().cloned();`.
   - Main loop: `let mut r = row_of(...); r.ts = stamps.get(t).cloned().flatten(); rows.push(r);`.
   - `collect`: delete the `let ts = util::now_iso(); for r in &mut rows { ... }` block. The unreadable-file fallback row and the `subagents-overflow` row keep `ts: None` from `row_of`.
   - Do not touch `store.rs` (`params!` takes `Option<String>`) or `telemetry.rs` (D3). If `util` becomes unused in `session_usage.rs`, remove the import only if the compiler warns.
   - Run `cargo test --test session_usage` (all green), then `cargo test` (full suite, AC8). Run `cargo clippy` only if the project already uses it in CI (check `.github/workflows/ci.yml` first; do not add a new gate).
   - Commit: `implement-ac14 step 1-2: usage_turns.ts from the transcript, all-column rerun test`.

3. **Scratch check, same as AC2 (R1).** In a scratch project under the scratchpad folder (not in the repo): build a synthetic config dir and transcript like the test does, run `dtech-aidlc telemetry collect-session` twice with `DTECH_AIDLC_TELEMETRY=on`, run the AC2 `sqlite3 ... | shasum` command after each run, and confirm both checksums are equal. No repo file changes, no commit. If `sqlite3` is missing, say so and rely on `usage_dump`.

4. **Docs (D4).** `CHANGELOG.md`: new `## 2.2.1` entry above `## 2.2.0`: `usage_turns.ts` is now the transcript time of the turn (earliest row time of the turn); a rerun on an unchanged transcript leaves every row the same; no usable time stores `NULL`; sessions in `dtech-aidlc usage` keep their order after a rerun; rows written by 2.2.0 keep their run-time `ts` until their session is collected again; no schema change. `docs/runbook.md:379`: add one sentence that `ts` is the transcript time of the turn and a rerun does not change it. Keep the Vietnamese/English style of the file as it is (English).

5. **Version 2.2.1 (D4; AC10).** `Cargo.toml` line 3 and the `dtech-aidlc` entry in `Cargo.lock` (line 48) go to `2.2.1`. `.github/badges/version.svg` shows `2.2.0` in the label, the title and the text; change all three (the 2.2.0 release commit did the same). Check: `grep -n '^version' Cargo.toml`, `git grep -n '2\.2\.0' -- . ':!.dtech-aidlc' ':!CHANGELOG.md'` (only the "since 2.2.0" sentence in the runbook may remain), then `cargo test` again, because the lock file changed.
   - Commit steps 4 and 5 together: `implement-ac14 step 4-5: release 2.2.1`.

## Files touched

- `tests/session_usage.rs` — `at`, `usage_dump`, second-session helper; changed idempotence test; two new tests (step 1).
- `rust-cli/session_usage.rs` — `UsageRow.ts` as `Option<String>`, `valid_ts`, `note`, stamps in `scan`, remove the `now_iso` loop in `collect` (step 2).
- `CHANGELOG.md` — `## 2.2.1` entry (step 4).
- `docs/runbook.md` — one sentence at line 379 (step 4).
- `Cargo.toml`, `Cargo.lock` — version 2.2.1 (step 5).
- `.github/badges/version.svg` — version text 2.2.1 (step 5; not named in the spec, see note 1).
- `.dtech-aidlc/intents/implement-ac14/plan.md` — this file. No other file is touched.

Not touched on purpose: `rust-cli/store.rs`, `rust-cli/telemetry.rs`, `rust-cli/monitor/`, `SCHEMA`, `.dtech-aidlc/config.json`.

## Test approach

- Step 1 is test-first because the behavior is risky (a silent column that no test read). The three tests must fail on the 2.2.0 code before any change in `rust-cli/`. The idempotence test fails because `ts` is the run clock, not the fixture time. The order test fails because collecting A last moves A to the end.
- Step 2 proof, by spec id:
  - R1 / AC1: `cargo test --test session_usage snapshots_replace_and_reruns_are_idempotent`.
  - R1 / AC3: `cargo test --test session_usage turn_ts_comes_from_the_transcript` (smallest time wins, grown turn keeps `ts`, subagent uses the smallest time of its file).
  - R2 / AC4 and R5 / AC9: same test (`ts IS NULL` for missing, bad, unreadable and overflow rows; no `PRIVATE_` in the database file). `private_text_never_reaches_the_database` stays green.
  - R3 / AC5: the all-column compare in the idempotence test.
  - R4 / AC6: `cargo test --test session_usage usage_session_order_survives_a_rerun`.
  - R5 / AC7: the `[100, 150, 180]` assertion in the idempotence test.
  - R5 / AC8: `cargo test` (full suite, including `usage_report_matches_api_and_sql` in `tests/telemetry.rs`), and `git diff --stat` shows no change in `store.rs`, `telemetry.rs`, `monitor/`.
- Step 3 proves R1 on a real binary run (AC2) outside the test harness.
- Step 5 proves AC10 with `grep` and a last full `cargo test`.
- I will never write "passed" without having run the command and read the result. No gate command (`dtech-aidlc decide`, `report`) is run by the builder.

## Spec notes

1. **Version badge missing from D4.** The spec lists `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md` and the runbook. `.github/badges/version.svg` also shows `2.2.0`, and the 2.2.0 release commit updated it. The plan adds it (3 text edits). This is part of the release the user accepted in D4, so it is not a scope change. Tell the user at the gate if you want it left out.
2. **AC5 and AC6 use `git stash push -- rust-cli`.** That works only while the fix is uncommitted. The plan commits the fix, so the stash stashes nothing and the check cannot show red. Build proves red in step 1 (before the fix). For the Test stage, use `git checkout 826d501 -- rust-cli/session_usage.rs`, run the two tests (they must fail), then `git checkout HEAD -- rust-cli/session_usage.rs` and run them again (they must pass). This changes the check, not the requirement.
3. **Old rows stay as they are (already in the spec).** A 2.2.0 database keeps run-time `ts` values until each session is collected again. No migration. This is the accepted trade-off, not a risk to fix here.
4. **Wording of "counted assistant row".** The spec puts the stamp after the `main && sidechain` and `foreign` guards. The plan follows that text exactly. A malformed assistant row (no id, no message object) may still give a time to its turn. This changes only `ts`, never counts, and is rare.
## As built
- No commits were made (user rule for this pass). The plan's commits after steps 2 and 5 were skipped. All changes are in the working tree.
- Step 1: tests added as planned in `tests/session_usage.rs`. Helpers: `at`, `usage_dump`, `main_ts`, `Synthetic::rows_as`, `Synthetic::collect_as` (the plan called the second-session helper `as_session`). On the unchanged `rust-cli/` the three new tests failed and the other 12 passed. In `turn_ts_comes_from_the_transcript` the grown row (`r6`) is inserted inside turn 1, before turn 2 starts.
- Step 2: `rust-cli/session_usage.rs` as planned (`Option<String>` ts, `valid_ts`, `note`, `stamps` in `scan`, `now_iso` loop removed). `util` is still used in the file, so the import stays. `store.rs`, `telemetry.rs`, `monitor/`, `SCHEMA` are untouched.
- Step 3: scratch project under the scratchpad folder, never the real telemetry folder. Checksums before and after a second run (2 s later) are equal: `454af8e669ab94e752a0c9b1b8c4944459cc3cda`.
- Steps 4 and 5: `CHANGELOG.md` 2.2.1 entry, one sentence in `docs/runbook.md:379`, version 2.2.1 in `Cargo.toml`, `Cargo.lock`, `.github/badges/version.svg` (3 places). Only the "since 2.2.0" sentence in the runbook still names 2.2.0.
- AC5 and AC6 stash check was not run in Build. The fix is uncommitted, so the Test stage can run `git stash push -- rust-cli` as the spec says, or `git checkout 826d501 -- rust-cli/session_usage.rs`.

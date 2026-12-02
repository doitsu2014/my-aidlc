# Spec: Implement AC14

## Requirements

- **R1** (Outcome): The `ts` of a `usage_turns` row comes from the transcript, not from the collector run clock. A rerun on an unchanged transcript gives the same `ts` for every row.
- **R2** (Outcome): When the transcript gives no usable time for a row, `ts` is stored as `NULL`. The code never falls back to the run clock.
- **R3** (Problem, test gap): `snapshots_replace_and_reruns_are_idempotent` compares all `usage_turns` columns, `ts` included. It fails on 2.2.0 and passes after the fix.
- **R4** (Problem, session order): For an intent with two sessions, `dtech-aidlc usage <id> --json` prints `sessions` in the same order before and after a rerun on the first session.
- **R5** (Outcome, no regress): "3 snapshots give the newest numbers, not their sum" still holds (100, 150, 180 gives 180). Counts, owners, attribution, `/api/usage`, the monitor and the `events` table do not change. No schema change.

## Design

### What I checked in the real code

- `rust-cli/session_usage.rs:481-484`: `collect` sets `ts = util::now_iso()` on every row after `scan`. This is the whole cause on the write side. `row_of` (line 98) starts each row with `ts: String::new()`.
- `rust-cli/store.rs:165-173`: `record_session` deletes the session rows and inserts the new rows in one transaction. It writes `r.ts` as given. It is correct and does not need to change.
- `rust-cli/store.rs:18`: column `ts TEXT` is nullable. `NULL` needs no schema change.
- `rust-cli/telemetry.rs:155`: `ORDER BY MIN(ts), session_id`. `MIN` ignores `NULL`. The tie-break by `session_id` already exists.
- `scan` (lines 158-369) already reads each transcript row as JSON, but reads no `timestamp`.
- Real transcripts: I checked the 15 newest main transcripts and 10 subagent files on this machine. Every turn-start user row, every assistant row and every tool-result row has a `timestamp` string in ISO form (`...Z`). 9 rows are out of order in the main files, so use the smallest value of a turn, not the last.
- Test fixtures (`tests/session_usage.rs`, helpers `user_row`, `slash_row`, `response`) carry no `timestamp`. The fixtures must add it.
- `usage_rows()` (`tests/session_usage.rs:554-556`) reads 5 columns only. This is why the test misses `ts`.
- Only `session_usage.rs`, `store.rs` and `telemetry.rs:155` touch `UsageRow.ts` or `usage_turns.ts`.

### Chosen change: use the transcript row `timestamp` (no lookup)

The transcript row time is available per turn. So `ts` is a pure function of the transcript. The rerun gives the same rows with no extra read of the database. The other way (keep the old `ts` on rerun) needs a `SELECT` of the old rows inside the `record_session` transaction and a merge by (session, source, turn). It keeps `ts` as "collector run time", leaves a 2.2.0 row with a run-time value, and does not make a rerun a pure function of its input. I do not pick it.

Changes:

1. `rust-cli/session_usage.rs`
   - `UsageRow.ts` becomes `Option<String>`. `row_of` sets `ts: None`.
   - New private `fn valid_ts(s: &str) -> bool`: length 20 to 30, only digits and `- : . T Z`. Anything else is treated as no time. This keeps odd text from a transcript out of the database.
   - In `scan`: keep `stamps: Vec<Option<String>>`, one slot per turn (use the existing `slot`-style growth). Stamp the smallest valid `timestamp` string per turn from two places only: (a) the turn-start user row (the `results.is_empty()` branch, slot `starts - 1`), and (b) each counted assistant row (after the `main && sidechain` and `foreign` guards, slot `turn`). Smallest by string compare is right for fixed-width ISO times.
   - Main file: row for turn `t` gets `stamps[t]`. Extra turns with no stamp get `None`.
   - Subagent file (`main == false`): the one row gets the smallest stamp over the whole file.
   - `collect`: delete lines 481-484 (the `now_iso` loop). Rows from the unreadable-file fallback (lines 475-478, 525) and the `subagents-overflow` row keep `ts: None`.
2. `rust-cli/store.rs`: no change. `params!` accepts `Option<String>`.
3. `rust-cli/telemetry.rs`: no change. See D3.
4. `tests/session_usage.rs`
   - Add a helper `usage_dump(f)` that returns every column of every row (`SELECT quote(session_id), quote(source), quote(turn), quote(owner), quote(ts), quote(input_tokens), quote(output_tokens), quote(cache_read_input_tokens), quote(cache_creation_input_tokens), quote(status), quote(reason) FROM usage_turns ORDER BY session_id, source, turn`). `quote()` shows `NULL`, so a `NULL` and a text value never compare equal by mistake. Keep `usage_rows()` for the other tests.
   - Add `timestamp` to the fixture rows used by the changed tests with a small helper (for example `at(row, "2026-01-01T00:00:00.000Z")`).
   - Change `snapshots_replace_and_reruns_are_idempotent` to compare `usage_dump` before and after the rerun, and to assert that `ts` equals the fixture time (a fixed value, so the failure on 2.2.0 does not depend on clock speed). Keep the 100/150/180 loop.
   - Add `turn_ts_comes_from_the_transcript`: smallest time wins inside a turn (give a later row first); a turn that grows between snapshots keeps its `ts`; a row with no `timestamp` or with a bad value (`"x'; DROP"`) gets `NULL`; an unreadable transcript gives `NULL`; a subagent row gets the smallest time of its file.
   - Add `usage_session_order_survives_a_rerun`: same project, intent `alpha`, sessions `A` (older transcript times) and `B` (newer), collect `A`, then `B`, then `A` again. Read `dtech-aidlc usage alpha --json`. `sessions` must be the same before and after the rerun. This needs a second transcript file and envelope for `B` in the same root: a small helper next to `Synthetic`.
5. Docs and release (see D4): `CHANGELOG.md` gets a short entry. `docs/runbook.md:379` gets one sentence: `ts` is the transcript time of the turn, and a rerun does not change it.

### Open questions: recommended defaults

- Q1, meaning of `ts`: the time of the turn in the transcript (its start). It is not "first seen by the collector". Reason: it is stable with no state, and the transcript already has it.
- Q2, changed turn: `ts` stays. The turn start time does not depend on the counts, so a grown turn keeps the same `ts`. No code is needed for this.
- Q3, sort of `usage`: keep `ORDER BY MIN(ts), session_id` as it is. With transcript times it now means "oldest turn first", which is stable. A session with only `NULL` times sorts first (SQLite puts `NULL` first); this is rare and stable. No change to `telemetry.rs`.

### Existing databases

No migration. A 2.2.0 row keeps its run-time `ts` until the next collect of its session. That collect deletes and inserts the whole session, so it gets transcript times. Until then, session order for that intent can mix old and new meaning.

## Diagrams

Sequence of the changed collect flow:

```mermaid
sequenceDiagram
    participant Hook as Stop / SessionEnd hook
    participant Collect as session_usage::collect
    participant Scan as session_usage::scan
    participant Store as store::record_session
    participant DB as usage_turns (SQLite)

    Hook->>Collect: envelope (session_id, transcript_path)
    Collect->>Scan: transcript reader (main file)
    Note over Scan: per turn, keep smallest valid row timestamp
    Scan-->>Collect: snapshot + rows (ts = transcript time or None)
    Collect->>Scan: each subagent file
    Scan-->>Collect: one row each (ts = smallest time in file or None)
    Note over Collect: 2.2.0 set every ts to now_iso() here. Removed.
    Collect->>Store: event + rows
    Store->>DB: BEGIN, DELETE session rows, INSERT rows, COMMIT
    Note over DB: same transcript gives same rows, ts included
```

Use case, class, ER, state: none. There is no new actor, goal, type relation, table or state. The table `usage_turns` does not change.

## Acceptance criteria

- **AC1 (R1)**: Given a synthetic transcript with fixture `timestamp` values, when `collect-session` runs twice on it, then `cargo test --test session_usage snapshots_replace_and_reruns_are_idempotent` passes, and it asserts every row of `usage_turns` has `ts` equal to the fixture time.
- **AC2 (R1)**: Given a scratch project with a real or synthetic transcript, when the collector runs, the checksum command below runs, the collector runs again, and the checksum command runs again, then the two checksums are equal:
  `sqlite3 .dtech-aidlc/telemetry/telemetry.db "SELECT quote(session_id),quote(source),quote(turn),quote(owner),quote(ts),quote(input_tokens),quote(output_tokens),quote(cache_read_input_tokens),quote(cache_creation_input_tokens),quote(status),quote(reason) FROM usage_turns ORDER BY 1,2,3" | shasum`
- **AC3 (R1)**: `cargo test --test session_usage turn_ts_comes_from_the_transcript` passes: smallest time per turn wins, a turn that grows keeps its `ts`, a subagent row uses the smallest time of its file.
- **AC4 (R2)**: In the same test, a row with no `timestamp`, a row with a bad value, a row from an unreadable transcript and the `subagents-overflow` row each have `ts IS NULL`. No `ts` equals a time near the run time.
- **AC5 (R3)**: `usage_dump` reads all 11 columns. With the fix files stashed (`git stash push -- rust-cli`), `cargo test --test session_usage snapshots_replace_and_reruns_are_idempotent` fails. After `git stash pop`, it passes.
- **AC6 (R4)**: `cargo test --test session_usage usage_session_order_survives_a_rerun` passes: `sessions` from `dtech-aidlc usage alpha --json` has the same order before and after a rerun on `A`. The same test fails with the fix files stashed.
- **AC7 (R5)**: In `snapshots_replace_and_reruns_are_idempotent`, the sums of `input_tokens` after the three snapshots are `[100, 150, 180]`.
- **AC8 (R5)**: `cargo test` (the full suite) passes, including `usage_report_matches_api_and_sql` and the other tests in `tests/telemetry.rs`. `git diff --stat` shows no change to `rust-cli/store.rs`, `rust-cli/telemetry.rs`, `rust-cli/monitor/` or `SCHEMA`.
- **AC9 (R5)**: `private_text_never_reaches_the_database` still passes. Add a fixture `timestamp` of `"x'; PRIVATE_"` in `turn_ts_comes_from_the_transcript`; the database bytes do not contain `PRIVATE_`, and that row has `ts IS NULL`.
- **AC10 (only if D4 is yes)**: `grep -n '^version' Cargo.toml` prints `version = "2.2.1"`, `Cargo.lock` has the same version for `dtech-aidlc`, and `CHANGELOG.md` has a `## 2.2.1` entry.

## Risks

- **Security**: `ts` text now comes from the transcript. It goes into SQL only through `params!`. `valid_ts` limits length and characters, so free text cannot reach the database. No new file, network or path access. Not regulated, not critical.
- **Data**: `record_session` still deletes and inserts in one transaction. A 2.2.0 database is not migrated (see Design). Session order for one intent can mix old and new `ts` until its sessions are collected again. Low impact.
- **Compatibility**: No schema change, no change to JSON or text shape. `/api/usage` does not read `ts`. A script that reads `usage_turns.ts` directly now sees transcript time or `NULL`, not run time. `NULL` is new for this column in practice. Low risk; the column was already nullable.
- **Format**: Transcript time format is not a Claude Code promise. If it changes, `valid_ts` returns false and `ts` becomes `NULL`. Counts are not affected. Order then falls back to `session_id`.
- **Test**: The new tests use constructed fixtures, as `tests/session_usage.rs` already does. They add `timestamp` by hand. Real transcripts were only sampled for the field, not copied into the repo.
- No item needs human review as **regulated** or **critical**.

## Skills applied

none. No organization brand, security, compliance, UX or architecture skill was found in the available skill list. The stage skill `dtech-aidlc-design` gave the template.

## Decisions to confirm at the gate

- **D1 (Q1)**: `ts` means the turn time in the transcript (turn-start user row, or the smallest assistant row time). Not "first seen by the collector". Recommended: yes.
- **D2 (Q2)**: A turn that changes keeps its `ts`. Recommended: yes (it follows from D1, no code).
- **D3 (Q3)**: `dtech-aidlc usage` keeps `ORDER BY MIN(ts), session_id`. No change to `telemetry.rs`. Recommended: yes.
- **D4 (version)**: Release this as 2.2.1 (bug fix, no feature): `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, one sentence in `docs/runbook.md:379`. Recommended: yes.
- **D5 (no time)**: A row with no usable transcript time stores `NULL`, not the run clock. Recommended: yes.

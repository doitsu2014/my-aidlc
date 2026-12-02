# Intent: Implement AC14

## Problem
Parent spec AC14 (R8) says: "a fourth run on the same transcript leaves all rows unchanged" (`.dtech-aidlc/intents/show-usage-per-intent-in-dashboard-and-s/spec.md:217`). Release 2.2.0 does not do this.

The tester found: "the `ts` column of every `usage_turns` row changed to the new run time" (`test-report.md:47`). The Gaps list says: "Decide if `ts` should stay stable; this report does not call it a fail" (`test-report.md:62`).

Cause in the code:
- `rust-cli/session_usage.rs:481-484` sets `ts` of every row to `util::now_iso()`, the time of the collector run. It does not use any time from the transcript.
- `rust-cli/store.rs:165-173` deletes all rows of the session and inserts them again with that new `ts`.

Why the test misses it: `snapshots_replace_and_reruns_are_idempotent` (`tests/session_usage.rs:578-594`) compares `usage_rows()`, which reads only `session_id, source, turn, owner, input_tokens` (`tests/session_usage.rs:554-556`). It does not read `ts`, `output_tokens`, the two cache counts, `status` or `reason`.

What reads `usage_turns.ts`:
- `dtech-aidlc usage <id>` (text and `--json`) sorts its sessions by `MIN(ts)` (`rust-cli/telemetry.rs:155`). A rerun on session A gives A the newest `ts`, so A moves to the end of the list. The counts stay correct; only the session order changes.
- `/api/usage` (`rust-cli/telemetry.rs:107-111`) does not read `ts`. The monitor gets usage only from `/api/usage`; its other `ts` reads are on events, not `usage_turns` (`rust-cli/monitor/assets/app.js:132,161`).

So the impact is small: the spec is not met, and the session order in `dtech-aidlc usage` is not stable.

## Who
- Asked by: the project owner ("Implement AC14").
- Affected: people who read `dtech-aidlc usage <id>` and anyone who checks the database against the spec.
- Decides: the project owner.

## Outcome
A collector rerun on an unchanged transcript leaves every `usage_turns` row the same in all columns, `ts` included. AC14 passes as written, and the test proves it.

## Signals of success
- On a scratch database, a checksum over all `usage_turns` columns (`session_id, source, turn, owner, ts`, the four counts, `status, reason`) is equal before and after a rerun on the same transcript.
- `snapshots_replace_and_reruns_are_idempotent` compares all `usage_turns` columns, including `ts`. It fails on the 2.2.0 code and passes after the fix.
- For an intent with two sessions A and B (A collected first), `dtech-aidlc usage <id> --json` prints `sessions` in the same order before and after a rerun on A.
- The rule "3 snapshots give the newest numbers, not their sum" still holds: the same test still gives 100, 150, 180.
- The full test suite passes.

## Out of scope
- No change to counts, owners, attribution, `/api/usage`, the monitor or the `events` table.
- No schema change unless the design shows one is needed.

Open questions:
- What should `ts` mean: the time the collector first saw the turn, or the time of the turn in the transcript? The parser reads no transcript time today.
- When a turn changes in a new snapshot (for example its counts grow), should its `ts` change or stay?
- Should `dtech-aidlc usage` sort sessions by `ts` at all, or by something else?

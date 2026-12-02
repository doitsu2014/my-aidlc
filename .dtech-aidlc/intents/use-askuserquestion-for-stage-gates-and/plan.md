# Plan: Use AskUserQuestion for stage gates and build plan review; add a way to go back to an earlier stage

## Steps

Order: steps 1 to 5 change `rust-cli/intent.rs` and `rust-cli/main.rs`, so they run in order. Steps 6, 7, 8 and 9 do not depend on them and can run in parallel (separate worktrees). Step 10 runs last. Commit each step with a message that starts "use-askuserquestion-for-stage-gates-and step N".

1. **Add a `via` argument to the gates (no behavior change).** In `rust-cli/intent.rs`, move the body of `approve`, `reject`, `skip` and `close` into private functions that take `via` (today `"cli"` is hard-coded in the `traced(...)` call and in `log(...)`). The four public functions keep their signatures and pass `"cli"`. About 22 test call sites stay unchanged. Maps to R2, R7 (AC3, AC16, AC11).
2. **Add `back` and the stale marks.** In `rust-cli/intent.rs`:
   - Make one private `send_back(root, via, id, stage, note, action)` from the reset code of `reject`. `reject` calls it with prefix `rejected`, event `gate.rejected`, action `reject`.
   - Add `pub fn back(root, id, stage, note)`. It calls `send_back` with prefix `back`, event `gate.back`, action `back`. It fails with "`<stage>` is the open stage or not reached; use reject" when `idx >= position(st)`. It also fails on an empty note ("back needs a note") and on a closed intent.
   - In the reset loop, write `{"status":"pending","stale":true}` for a later stage when `intent_dir/<artifact>` exists, else `{"status":"pending"}`. The target stage gets its note and no stale key. Keep the `reset` list in the result as it is.
   - Update the module doc comment (list `back` as a gate and `decide` as the Claude entry).
   Maps to R4, R5 (AC9, AC10, AC11, AC14). Write the tests first (see Test approach).
3. **Show and clear stale.** In `rust-cli/intent.rs`:
   - `report`: remove the `stale` key of the stage it reports.
   - `brief`: add `"stale": [rel paths of the artifacts of stages with stale=true]` to the normal brief. When the list is not empty, append to `action`: "Stale, rewrite from the current inputs when the stage runs again: <paths>." Leave the existing typed-command text in `action` as it is.
   - `status`: in the `note` column, show "stale" when the stage has no note or reason.
   Maps to R5 (AC12, AC13).
4. **Add `decide`.** In `rust-cli/intent.rs` add `pub fn decide(root, id, action, stage: Option<&str>, note: Option<&str>)`. Actions: `approve`, `reject`, `back`, `skip`, `close`, `plan-accept`. It calls the private functions from steps 1 and 2 with `via = "ask"`. `skip` and `close` take the note as the reason. A missing `stage` for an action that needs one is an error. An unknown action is an error that lists the valid actions. `plan-accept` checks that the open stage is `build` and `plan.md` is on disk. Then it calls `log(..., "ask", "plan-accept", "build", None)` inside `traced(root, "ask", "plan.accepted", ...)`. It does not change any stage status. Maps to R2, R3, R7 (AC3, AC4, AC8, AC16).
5. **Wire the CLI.** In `rust-cli/main.rs`:
   - Add arm `["back", id, stage]` (`--note` required, same shape as `reject`).
   - Add one arm `["decide", id, action, rest @ ..] if rest.len() <= 1` that calls `intent::decide` (`rest` is the optional stage; `--note` only). This replaces the three arms in the spec text and covers the same four forms: `decide <id> close`, `decide <id> plan-accept`, `decide <id> <action> <stage>`.
   - `HELP`: add `back` under "Gates (people only)" and a "Gates for Claude after a question" block with `decide`.
   Maps to R2, R4 (AC3, AC4, AC9).
6. **Add the `back` deny rule.** In `rust-cli/install.rs` change `DENY` from 4 to 5 rules (add `Bash(dtech-aidlc back:*)`; no `decide` rule; no allow rule) and update its doc comment. Update the 4 rules in the repo's own committed `.claude/settings.json` the same way (see "Spec gaps" in Files touched). Maps to R2, R8 (AC5). Parallel.
7. **MCP comment.** In `rust-cli/mcp/mod.rs` change only the top comment: the gates and `decide` are CLI only. No tool change. Maps to R9 (AC6). Parallel. Can join step 6 in one commit.
8. **Command files.** Edit the 6 stage files in `core/commands/` and `dtech-aidlc-status.md`. Parallel.
   - In all 6 stage files replace the "tell them to run" block of `## Gate` with the shared AskUserQuestion block from the spec (summary; question with Approve, Reject, Go back, Skip or close; act only on the answer; `dtech-aidlc decide ...`; single-quote and escape the note; typed-command fallback when AskUserQuestion is missing). Add a "Go back: ..." line. At plan, say plan is the first stage and Reject revises `intent.md`, and leave out the Go back choice. Keep the sentence "You must not run approve, reject, skip, back or close yourself." and add "Run gates only with `dtech-aidlc decide`, after the user answers."
   - `build`: replace step 2 with the plan question (Accept plan and implement, Change the plan, Go back to design; Accept runs `dtech-aidlc decide <id> plan-accept`). Replace step 4 with an AskUserQuestion "The spec is wrong. Go back to design?" and `decide <id> back design --note '<text>'`.
   - `deploy`: add the confirm question "Accept the release?" (Yes, No) before `decide <id> approve deploy`.
   - `test`: replace the typed reject text with the `back build` path.
   - `build`, `test`, `deploy`, `maintain`: add the stale-artifact sentence.
   - `design`: leave the Work step unchanged.
   - `status`: the next-action sentence says the gate is an AskUserQuestion and names `back`.
   Maps to R1, R3, R6, R9 (AC1, AC2, AC7, AC15, AC18).
9. **Docs.** `README.md`, `docs/runbook.md`, `docs/cheatsheet.md` as in the spec "Docs" list: `decide` row and permission prompt, 4 deny rules become 5, Go back paragraph, "Why Claude cannot approve" (`decide`, `via`, `origin`, D2, D6, managed `ask`/`deny`, allow rule opt-in), cheatsheet commands table, four-step block, `stale` status, `use reject` error. Maps to R8 (AC17). Parallel.
10. **Release bump and full run.** Last step, after 1 to 9. `Cargo.toml` to 2.1.0, `Cargo.lock` (package `dtech-aidlc`) to 2.1.0, `.github/badges/version.svg` text to 2.1.0 (it still says 2.0.6), new `## 2.1.0` entry in `CHANGELOG.md` (include the monitor limit after a go back, the `install` rerun for the `back` deny rule, and that generated `.claude/commands/` need `dtech-aidlc install`). Then run `cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings` (same as CI). Maps to R8, R9 (AC19).

## Files touched

- `rust-cli/intent.rs`: `via` wrappers, `send_back`, `back`, stale marks, `brief`/`report`/`status` changes, `decide`, doc comment (steps 1 to 4).
- `rust-cli/main.rs`: `back` and `decide` arms, `HELP` text (step 5).
- `rust-cli/install.rs`: `DENY` 4 to 5 rules, doc comment (step 6).
- `rust-cli/mcp/mod.rs`: comment only (step 7).
- `rust-cli/stages.rs`: one new unit test in its `tests` module (step 8). `COMMANDS` already embeds the command files with `include_str!`, so no code change.
- `core/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain,status}.md`: gate text, plan question, go back, stale sentence (step 8). The copies in `.claude/commands/` are generated by `dtech-aidlc install` and are gitignored; do not edit them by hand.
- `.claude/settings.json` (repo root, committed): add `Bash(dtech-aidlc back:*)` to `deny` (step 6).
- `tests/intent_flow.rs`: new tests for `back`, stale, `decide`, `via` (steps 2 to 4).
- `tests/telemetry.rs`: one test for `via` and the `gate.back` / `plan.accepted` events, no notes in the file (step 4).
- `tests/install.rs`: deny count 5 to 6 in `rerun_keeps_user_settings_and_writes_nothing_new`; assert no `decide` rule and `allow` unchanged (step 6).
- `tests/e2e.rs`: one CLI test for `decide`, `back` and the error cases (step 5).
- `README.md`, `docs/runbook.md`, `docs/cheatsheet.md`: docs (step 9).
- `CHANGELOG.md`, `Cargo.toml`, `Cargo.lock`, `.github/badges/version.svg`: release 2.1.0 (step 10).
- Not touched: `tests/mcp.rs` (passes unchanged), `rust-cli/monitor/*` (the `via` column already shows any value), `rust-cli/telemetry.rs`, `rust-cli/stages.rs` code.

Spec gaps (none block the build):
- The spec does not list the repo's own `.claude/settings.json`. It is committed and holds the 4 deny rules. Step 6 adds the `back` rule there so this repo is not open to typed `back`. Owner: confirm or drop this one line.
- The spec lists three `decide` arms in `main.rs`. Step 5 uses one arm with an optional stage. Same behavior, less code.
- `.github/badges/version.svg` says 2.0.6 and `CHANGELOG.md` has no 2.0.7 entry, although `Cargo.toml` is 2.0.7. Step 10 sets the badge to 2.1.0 and adds only the 2.1.0 entry.

## Test approach

Write the test first for steps 2, 3 and 4 (risky state changes). Run the narrowest command after each step, for example `cargo test --test intent_flow`.

1. Step 1: no new test. Run `cargo test --test intent_flow --test telemetry --test e2e`. All existing tests must pass unchanged. This is AC11 for the refactor.
2. Step 2: new tests in `tests/intent_flow.rs`.
   - `back_sends_an_earlier_stage_back`: intent at build, `intent::back(design, "spec misses errors")`. Check: open stage is design, build and later are `pending`, design note is `back: spec misses errors`, history has action `back` with that note (AC9).
   - `back_rejects_bad_input`: open stage `build` gives "use reject"; `test` gives "not reached"; empty note fails; closed intent fails. Read `state.json` before and after each failure and compare (AC10).
   - `reject_and_back_mark_the_same_stale_stages`: intent at test with `plan.md` and `test-report.md` on disk. After `reject design` and after `back design`, `state.json` has `stale: true` on build and test, and none on a later stage with no artifact (AC12 state part, AC14).
   - The existing `reject_sends_the_stage_and_every_later_one_back` and `reject_and_skip_validate_their_input` stay unchanged and must pass (AC11).
3. Step 3: new tests in `tests/intent_flow.rs`.
   - `next_lists_stale_artifacts`: after the go back above and design reported and approved, `intent::next` has `stale` with the `plan.md` and `test-report.md` paths, and `action` names both (AC12).
   - `report_clears_stale`: report build again; `stale` is gone from `state.json` for build, and `next` no longer lists `plan.md` (AC13). `status` note shows "stale" for a stale stage.
4. Step 4: new tests.
   - `tests/intent_flow.rs`: `decide approve design` gives `via: "ask"` in history and a typed `approve` gives `via: "cli"` (AC3, AC16). `decide frob design` fails and the error lists the valid actions; `decide reject design` with no note fails (AC4). `decide plan-accept` at build with `plan.md`: history has action `plan-accept`, stage `build`, `via: "ask"`, and the build status is unchanged; at design, or with no `plan.md`, it fails (AC8).
   - `tests/telemetry.rs`: after one `decide` gate and one typed gate, the JSONL has `via: "ask"` and `via: "cli"`, an event `gate.back` and an event `plan.accepted`, and the file does not contain the note text (AC16, spec "Data changes").
5. Step 5: `tests/e2e.rs` new test that runs the binary with `cli(...)`: `decide <id> approve <stage>` and `back <id> design --note x` work, `back` without `--note` fails, `decide <id> frob design` prints the valid actions. Typed `approve` in the existing e2e loop still passes (AC18, AC19).
6. Step 6: `tests/install.rs`. The first test already compares `deny` with `json!(install::DENY)`. In the rerun test change the length 5 to 6; add asserts that the deny list has the `back` rule, has no rule that contains `decide`, and that `allow` is still `["Bash(make:*)"]` (AC5).
7. Step 7: run `cargo test --test mcp`. It must pass without a change: four tools, and `approve` is "Unknown tool" (AC6). Add no `decide` or `back` call to the MCP tests.
8. Step 8: one unit test in `rust-cli/stages.rs`. For each stage in `STAGES`, find its command text in `COMMANDS` and assert it contains "AskUserQuestion", "dtech-aidlc decide" and "Go back". Add asserts for the build file ("decide <id> plan-accept") and the deploy file ("Accept the release"). Run it with `cargo test --lib stages`. Manual check (AC1, AC2, AC18): after `dtech-aidlc install`, run each stage gate in a test session and see the question with Approve and Reject; check the no-AskUserQuestion text. Also run `grep -l AskUserQuestion` and `grep -l "Go back"` over the 6 files; 6 files each (AC1, AC15).
9. Step 9: read check against AC17. For each of the 3 docs, `grep` finds `decide`, "permission prompt", "managed", `origin` and `via`. Manual review, no code test.
10. Step 10: `cargo test --locked --no-fail-fast` and `cargo clippy --locked --all-targets -- -D warnings`. All tests pass, including the new ones (AC19). `cargo build --locked` confirms `Cargo.lock` matches `Cargo.toml`; `dtech-aidlc --version` prints 2.1.0.

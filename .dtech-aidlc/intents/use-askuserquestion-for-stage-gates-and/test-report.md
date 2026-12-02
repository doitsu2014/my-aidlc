# Test report: Use AskUserQuestion for stage gates and build plan review; add a way to go back to an earlier stage

## Commands run

Run in `/Users/ductranhuu/workspaces/doitsu-technology/my-aidlc` (macOS, working tree with the uncommitted 2.1.0 change). Flags match `.github/workflows/ci.yml`.

- `cargo build --locked` — exit 0
- `cargo test --locked --no-fail-fast` — exit 0
- `cargo clippy --locked --all-targets -- -D warnings` — exit 0
- `target/debug/dtech-aidlc --version` — exit 0, prints `dtech-aidlc 2.1.0`
- `grep -l AskUserQuestion`, `grep -l "Go back"`, `grep -l "dtech-aidlc decide"` over the 6 stage command files — each lists 6 of 6 files
- `grep` checks on the command files and the 3 docs (see AC rows) — exit 0
- `git diff --stat tests/mcp.rs rust-cli/monitor rust-cli/telemetry.rs` — empty (unchanged)

No CLI gate command was run against a real intent. All gate tests use temp dirs.

## Results

- Build: pass. `Cargo.lock` matches `Cargo.toml` (`--locked` ok). Version is 2.1.0 in `Cargo.toml`, `Cargo.lock`, `.github/badges/version.svg`.
- Tests: 70 passed, 0 failed, 0 ignored. By target: lib 22, artifact 3, config 4, e2e 4, install 4, intent_flow 16, mcp 3, session_usage 8, telemetry 6, doc tests 0.
- Clippy: no warnings.
- New tests that ran and passed: `back_sends_an_earlier_stage_back`, `back_rejects_bad_input`, `reject_and_back_mark_the_same_stale_stages`, `next_lists_stale_artifacts_and_report_clears_them`, `decide_runs_gates_with_via_ask_and_typed_gates_keep_via_cli`, `decide_rejects_bad_input`, `plan_accept_is_a_history_entry_only` (all in `tests/intent_flow.rs`); `gates_record_via_and_the_new_events_without_notes` (`tests/telemetry.rs`); `decide_and_back_through_the_cli` (`tests/e2e.rs`); `stage_commands_ask_a_question_and_run_decide` (`rust-cli/stages.rs:140`); `rerun_keeps_user_settings_and_writes_nothing_new` (`tests/install.rs`, changed).
- Only the macOS local run was done. CI also runs Windows and Ubuntu; not run here.

## Acceptance criteria check

Summary: 16 pass, 0 fail, 3 not checked.

- AC1 — not checked (static part passes) — `grep -l AskUserQuestion` lists 6 of 6 files. `stage_commands_ask_a_question_and_run_decide` passes (checks "AskUserQuestion", "dtech-aidlc decide", "Go back" for every stage in `STAGES`). The manual part (each gate shows Approve and Reject in a real Claude session, 6 of 6) was not run. Reason: no real Claude session available here.
- AC2 — not checked (static part passes) — `core/commands/dtech-aidlc-deploy.md:22` says: ask a second AskUserQuestion "Accept the release?" with Yes and No, and run `decide <id> approve deploy` only after Yes. The unit test also asserts "Accept the release". The live behaviour was not run (needs a real session).
- AC3 — pass — `decide_runs_gates_with_via_ask_and_typed_gates_keep_via_cli`: `decide approve plan` gives `via: "ask"`, typed approve of design gives `via: "cli"`, plan is `approved`. `decide_and_back_through_the_cli` runs the real binary and checks `history[2].via == "ask"`.
- AC4 — pass — `decide_rejects_bad_input`: `frob` fails and the error contains all 6 valid actions; `reject` with no note fails with "note"; state unchanged. The e2e test checks the same through the binary (`plan-accept` in stderr, "note" for reject).
- AC5 — pass — `rust-cli/install.rs:29` `DENY` has 5 rules (the 4 old and `Bash(dtech-aidlc back:*)`). `tests/install.rs:56-62`: `allow` still `["Bash(make:*)"]`, deny length 6, contains the `back` rule, no rule contains "decide". Test passes.
- AC6 — pass — `tests/mcp.rs` has no diff and its 3 tests pass, including `lists_exactly_four_tools_without_gates` and `gate_tools_are_unknown_and_errors_are_tool_errors`.
- AC7 — pass — `core/commands/dtech-aidlc-build.md:12` names AskUserQuestion with "Accept plan and implement; Change the plan; Go back to design". Line 13 holds `decide <id> plan-accept`. The unit test asserts that string.
- AC8 — pass — `plan_accept_is_a_history_entry_only`: last history entry is action `plan-accept`, stage `build`, `via: "ask"`; `stages` is equal before and after; fails with "plan.md" when no plan.md; fails at an earlier stage. `gates_record_via_and_the_new_events_without_notes` finds event `plan.accepted` with `via: ask`, `stage: build`.
- AC9 — pass — `back_sends_an_earlier_stage_back`: open stage `design`, build/test/deploy/maintain `pending`, design note `back: spec misses errors`, history `back` with that note.
- AC10 — pass — `back_rejects_bad_input`: build gives "use reject", test gives "not reached", blank note gives "needs a note", unknown stage fails, closed intent fails; `state.json` equals the state before each failure.
- AC11 — pass — `reject_sends_the_stage_and_every_later_one_back` and `reject_and_skip_validate_their_input` pass. `git diff -U0 tests/intent_flow.rs` shows no removed lines, so they are unchanged.
- AC12 — pass — `reject_and_back_mark_the_same_stale_stages` checks `stale: true` on build and test. `next_lists_stale_artifacts_and_report_clears_them` checks `b["stale"] == [plan.md, test-report.md]` and that `action` has "Stale, rewrite" and both paths. It also checks the `status` note is "stale".
- AC13 — pass — same test: after `report build`, build has no `stale` key, and `next` lists only `test-report.md`. The first test checks deploy and maintain (no artifact) have no `stale` key. A clean intent has an empty list and no "Stale" text.
- AC14 — pass — `reject_and_back_mark_the_same_stale_stages` loops over `reject` and `back` and expects the same marks.
- AC15 — pass — `grep -l "Go back"` lists 6 of 6 files; the unit test also checks it. Plan file: `dtech-aidlc-plan.md:28` says plan is the first stage and Reject revises `intent.md`.
- AC16 — pass — both places checked. History: `decide_runs_gates_...` (ask and cli). Telemetry: `gates_record_via_and_the_new_events_without_notes` — `gate.approved` events are `cli` then `ask`, `gate.back` is `ask`, and the JSONL does not contain the note text. `rust-cli/monitor` and `rust-cli/telemetry.rs` have no diff.
- AC17 — pass (by my read of the text) — README.md lines 41 and 120-124, `docs/runbook.md` lines 222-230, `docs/cheatsheet.md` lines 37, 55 and 104 each state: `decide` is the Claude-run entry; the permission prompt stays on by default and `install` adds no allow rule; a regulated team uses managed `ask` or `deny`; `origin` and `via` meaning (`ask` = decide, `cli` = typed; `origin` cannot tell a typed `!` command apart). The runbook also covers the allow-rule opt-in. The spec says a human reviewer reads it; one human read is still advised.
- AC18 — not checked (static part passes) — every one of the 6 command files has step 5: "If AskUserQuestion is not available, or the user gives no answer, run nothing. Show the typed commands instead: `! dtech-aidlc approve <id> <stage>` ...". Typed `approve` still works: `tests/e2e.rs` passes (4 of 4). Real behaviour in a harness without AskUserQuestion was not run.
- AC19 — pass — `cargo test --locked --no-fail-fast` exit 0, 70 passed, 0 failed.

Other checks that support the spec (not separate AC):
- All 6 stage files keep "You must not run approve, reject, skip, back or close yourself" and add "Run gates only with `dtech-aidlc decide`" (1 match each).
- The stale-artifact sentence is in build, test, deploy and maintain (1 match each).
- The plan file has no Go back choice (`dtech-aidlc-plan.md:20`).
- `dtech-aidlc-status.md:6` names AskUserQuestion and `back`.
- `.claude/settings.json` gets the `back` deny rule (diff checked).
- `CHANGELOG.md` has `## 2.1.0` above 2.0.9 with the monitor limit and the `install` rerun note.

## Gaps

- AC1, AC2, AC18: the live Claude session part was not run. Reason: no real Claude session in this test run. Static text and unit checks pass. Run `dtech-aidlc install` with the built 2.1.0 binary in a scratch project and walk one gate per stage, and the deploy confirm question.
- Not tested in a session: that Claude single-quotes and escapes the note. The command text says to. No test can check Claude's behaviour.
- Not run: Windows and Ubuntu CI jobs. Only macOS local.
- Small coverage gap: no test checks that a typed `back` (via `cli`) writes a `gate.back` event with `via: cli`. Only the `ask` path is checked in telemetry.
- Behaviour risk from the spec stays open: Claude can run `decide` without a question. The controls are the command text and the default permission prompt. Owner review of this trade is still needed.
- No flaky tests seen (one run).

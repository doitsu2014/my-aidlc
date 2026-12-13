# Plan: i want this aidlc owns looping command to loop an intent for working to the end of test stage, review and apporve by agents eachb of stage

## Steps

1. **Register the command.** Add `core/commands/dtech-aidlc-loop.md` with command metadata and register it in `rust-cli/stages.rs`; extend `tests/install.rs` to check first installation and refresh without disturbing existing commands or project extensions. Verify with `cargo test --test install` and the relevant `rust-cli/stages.rs` unit tests. This registration step precedes the command behavior tests.
2. **Specify the human-gated loop.** Implement the command instructions in `core/commands/dtech-aidlc-loop.md`, with test-first coverage in `rust-cli/stages.rs` and `tests/intent_flow.rs`: obtain a fresh `next` brief, use its model, template, inputs, extension and stale indicators, distinguish ready gates from work, handle both Build passes and the human plan question, report artifacts and reread state. Stop and surface failures, ambiguous or unavailable decisions, and unresolved review policy; do not claim a review or approval from `report`. Use the existing human decision paths only, and never treat an agent response as a human answer. Verify with `cargo test --lib stages` and `cargo test --test intent_flow`.
3. **Exercise interruption and the Test boundary.** Add test-first CLI/state-transition coverage in `tests/e2e.rs` and `tests/intent_flow.rs` for an interrupted, already-decided stage, pending human gates and Build plan acceptance, unsuccessful/invalid work, and a representative human-decided path through Test. Verify the coordinator instructions stop after the Test decision without dispatching Deploy or Maintain, and stop on closed, done, or later-stage state rather than starting later work. Preserve existing histories and stale handling. Run `cargo test --test e2e` and `cargo test --test intent_flow`. These tests simulate stage artifacts and explicit human decisions; they must not claim to execute or prove the model-driven command itself.
4. **Document the baseline.** Update `README.md` and `docs/cheatsheet.md` with the command, current-stage and stopping-reason reporting, human gates and Build plan acceptance, resume behavior, unresolved review policy, Test boundary, and the prohibition on concurrent runs against one intent. Run the documentation/command assertions added to `rust-cli/stages.rs` and `cargo test --test install`; then run `cargo test` for regression coverage.

Steps 2 and 4 can be developed in separate worktrees after step 1; step 3 depends on the command behavior in step 2. Integrate parallel changes before the final regression run. No MCP change is planned; extend `tests/mcp.rs` only if an interface change is independently required by the approved spec.

## Files touched

- `core/commands/dtech-aidlc-loop.md` — installed coordinator command and safety instructions.
- `rust-cli/stages.rs` — command registration and focused command-contract tests.
- `tests/install.rs` — command installation, refresh and compatibility coverage.
- `tests/intent_flow.rs` — authoritative state, gate, resume and error coverage.
- `tests/e2e.rs` — representative CLI transitions and Test boundary coverage.
- `README.md` — user-facing command and human-gated limitations.
- `docs/cheatsheet.md` — concise invocation and stopping guidance.

## Test approach

- Steps 1–3 use the targeted Cargo commands above, with risky gate, failure, resume and boundary cases written before the behavior they cover. Assert that decisions are recorded only via the existing human paths and that reporting alone is not approval. Cover missing, failed, ambiguous and stale review evidence by requiring the command to report unresolved review policy and never claim review success; no new evidence schema or agent-approval mechanism is introduced.
- Step 3 combines executable state-transition tests with command-contract assertions. Those cannot prove live agent dispatch or user interaction; explicitly record that limitation and manually verify the installed command in a harness only when a human can supply the required decisions.
- Step 4 runs the full `cargo test` suite after the narrow checks. AC3 remains blocked until the separate evidence and authority policy is approved. Starting-stage policy and retry limits remain unresolved: do not invent a retry policy or claim broader starting-stage authorization. Concurrent execution is not enabled or represented as safe.

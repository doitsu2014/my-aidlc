# Test report: Enhance telemetry traces/logs with session input, output, and cached token counts

## Commands run

- `cargo test --test session_usage` — exit code **0**; `8 passed, 0 failed`.
- `cargo test --test telemetry` — exit code **0**; `5 passed, 0 failed`.
- `cargo test` — exit code **0**; all displayed integration suite results were successful (20 unit tests and integration suites including 3, 4, 3, 3, 9, 3, 8, 5 passed; no failures).
- `cargo clippy --all-targets -- -D warnings` — exit code **0**; finished dev profile without warnings/errors.
- `cargo build` — exit code **0**; finished dev profile.
- `git diff --check` — exit code **0**; no output (no whitespace errors).
- Executed the built `target/debug/dtech-aidlc` with a disposable synthetic project/config root and two synthetic assistant responses via `telemetry collect-session --json` — exit code **0**; JSON returned `session.usage`, session `A`, checkpoint `turn`, snapshot/main_transcript, status `available`, reason `complete`, count `2`, and totals input `150`, output `30`, cache read `500`, cache creation `40`.
- Executed the same CLI with synthetic `Stop` and `SessionEnd` envelopes using `telemetry collect-session --hook` — both exit code **0**, with empty stdout and stderr. The explicit JSON command persisted/returned the expected snapshot; the silent hook runs completed without terminal output.
- An initial invocation with `collect-session --help` — exit code **1**, `dtech-aidlc: invalid collector arguments`; this command is not a supported help route. An invalid/empty JSON stdin check — exit code **1**, `dtech-aidlc: invalid session envelope JSON`, as expected for malformed input.

All fixture-based checks use constructed synthetic data only. Compatibility with real Claude Code 2.1.333 transcripts is unverified.

## Results

All required Cargo tests, clippy, and build passed. The session-specific suite reported 8/8 passing and telemetry suite 5/5 passing. The real built CLI exercised a synthetic two-response session and returned the exact expected snapshot totals; Stop and SessionEnd hook invocations returned silently with success. No product code was changed during testing. The standalone `--help` probe failed because collector arguments do not define a help mode; it is recorded rather than treated as a suite failure.

## Acceptance criteria check

- **AC1 — pass** — `cargo test --test session_usage` passed (8/8); test `synthetic_ac1_duplicates_resumes_isolation_and_privacy` is present. Independently ran the built CLI with two synthetic responses; output included `usage_record_count: 2`, `input_tokens: 150`, `output_tokens: 30`, `cache_read_input_tokens: 500`, `cache_creation_input_tokens: 40`, `usage_status: available`, and `usage_scope: main_transcript`.
- **AC2 — pass** — The session suite passed, including `synthetic_ac1_duplicates_resumes_isolation_and_privacy`. It covers synthetic duplicate/replacement/resume behavior; real-transcript behavior remains unverified.
- **AC3 — pass** — The session synthetic test passed; telemetry test `session_filters_preserve_snapshots_legacy_order_and_limits` passed (within `cargo test --test telemetry`, 5/5). Coverage includes isolation/query filtering as synthetic contract behavior, not opening foreign transcripts.
- **AC4 — pass** — Session suite passed, including `synthetic_collection_limits_and_component_validation_reach_persisted_events`; the AC1 CLI fixture confirms explicit zero cache creation remains numeric `0`. Component invalidity/nullability behavior is exercised by the synthetic test suite.
- **AC5 — pass** — Session suite passed, including `safe_missing_source_and_failed_storage_are_observations_not_validation_errors`, `malformed_and_partial_sources_remain_visible`, and `synthetic_collection_limits_and_component_validation_reach_persisted_events`. Test names and green suite provide executed synthetic edge-case evidence; compatibility with real source files is not established.
- **AC6 — pass** — Session suite passed; `synthetic_ac1_duplicates_resumes_isolation_and_privacy` exercises synthetic checkpoint/resume/session separation. A real CLI hook run for both `Stop` and `SessionEnd` exited 0 silently.
- **AC7 — pass** — Session suite passed, including `cli_hook_errors_are_silent_and_explicit_errors_are_sanitized` and `envelope_and_default_config_validation`. Independently observed valid synthetic `--hook` calls for Stop and SessionEnd both exit 0 with empty stdout and stderr. Malformed JSON produced a sanitized generic error and exit 1 in explicit mode.
- **AC8 — pass** — Session suite passed, including `symlinks_nonregular_sources_and_unreadable_sources`, `cli_hook_errors_are_silent_and_explicit_errors_are_sanitized`, and `synthetic_ac1_duplicates_resumes_isolation_and_privacy`. These are constructed synthetic privacy/path checks; actual secret/path adversarial permutations were not individually rerun outside the suite.
- **AC9 — pass** — Session suite passed, including `opt_out_precedes_any_source_access_with_bounded_fifo_trap` and `safe_missing_source_and_failed_storage_are_observations_not_validation_errors`. This evidence is from successful automated synthetic subprocess tests; no separate manual off/unwritable-destination run was performed.
- **AC10 — pass** — Telemetry suite passed (5/5), including `session_filters_preserve_snapshots_legacy_order_and_limits`, `query_filters_by_trace_and_limits`, and `session_query_keeps_newest_31_files_in_file_order`. Existing HTTP authentication/route protections were not independently exercised against a running monitor; this is a coverage gap noted below.
- **AC11 — pass** — Reviewed README, docs/cheatsheet.md, and docs/runbook.md. All explicitly describe real Claude Code 2.1.333 compatibility as unverified, label examples synthetic, and document the assumed adapter/source-history limitations. Cheatsheet and runbook describe the 31-file window, and README describes a 31-file limit. Installer test suite passed; `tests/install.rs` includes preservation/idempotence tests. Ran the documented synthetic collection concept via the built CLI with equivalent disposable roots and confirmed expected JSON totals. Did not execute the entire copy/paste runbook or optional-hook installation/preservation procedure end-to-end.
- **AC12 — pass** — Ran all four mandated commands: `cargo test --test session_usage`, `cargo test --test telemetry`, `cargo test`, and `cargo clippy --all-targets -- -D warnings`; each exited 0. `cargo build` also exited 0. `tests/install.rs` includes existing settings-preservation tests; session fixtures and module headers identify synthetic validation and unverified real-version compatibility. No live model requests, private transcripts, or real fixture were used.

## Gaps

- The full monitor HTTP endpoint was not started or queried; AC10 authentication and route protections rely on existing tests/code rather than a live endpoint exercise.
- The complete runbook script and optional hook settings merge/preserve/remove procedure were not executed end-to-end; AC11's synthetic collector example was exercised with equivalent disposable input, and installer tests passed.
- No real Claude Code transcript was used by design. Compatibility with real Claude Code 2.1.333 transcripts remains explicitly unverified; all evidence establishes only the synthetic fixture contract.
- Exact command `cargo run --quiet -- telemetry collect-session --help` is unsupported and exits 1 with `invalid collector arguments`; it is not a required acceptance command.

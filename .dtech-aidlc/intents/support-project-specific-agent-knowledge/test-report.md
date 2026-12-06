# Test report: Support project-specific agent knowledge and template extensions

## Commands run
- `cargo test` — exit code 0; all suites passed (full totals captured with `cargo test -- --quiet` below).
- `cargo build` — exit code 0; `Finished dev profile`.
- `cargo test --test artifact --test intent_flow --test mcp --test install --test e2e` — exit code 0; 20 integration tests passed (artifact 4, e2e 5, install 4, intent_flow 3, mcp 4).
- `cargo test -- --quiet` — exit code 0; 85 tests passed across lib (32), artifact (4), config (4), e2e (5), install (4), intent_flow (3), mcp (4), session_usage (13), telemetry (16); 0 failed; doc tests 0.
- `cargo test -- --list` — exit code 0; lists registered tests (the output contains multiple suites; the initial captured tail showed one suite only, so this was not used as a total-count source).

## Results
Full suite and build passed. Targeted extension tests passed, including project scope/fresh report loading, visible invalid-extension errors, all-six stage-agent matching, template validation, MCP parity, installation instructions, and the e2e mockup-contract fixture. No product code was changed during testing.

## Acceptance criteria check
- **AC1 — pass (partial behavioral evidence):** `tests/intent_flow.rs::extensions_are_project_scoped_and_report_reads_them_fresh` passed; asserts agent path/input only for project with extension and project scope. `tests/e2e.rs::project_designer_extensions_produce_grounded_mockup_contract_in_isolation` passed; fixture asserts designer extension path and second-root isolation. Delegated real designer execution and demonstrating instruction compliance were not performed; see Gaps.
- **AC2 — pass:** `tests/intent_flow.rs::all_six_stages_compose_their_matching_extension` passed. `rust-cli/stages.rs` test `stage_instructions_propagate_project_extension` checks all six commands/prompts for extension propagation and matching handling; included in full-suite pass.
- **AC3 — pass:** `tests/artifact.rs::template_extension_validation_rejects_malformed_or_duplicate_sections` and `report_names_a_missing_section_and_passes_once_fixed` passed. `tests/e2e.rs` fixture checks composed `Screen designs` heading, while report semantics verify missing section failure then success with it populated.
- **AC4 — pass for exercised invalid cases; partial coverage:** `tests/intent_flow.rs::extension_file_errors_are_visible` and `tests/intent_flow.rs::escaping_extension_symlink_is_rejected` passed. `tests/artifact.rs::template_extension_validation_rejects_malformed_or_duplicate_sections` covers malformed/duplicate sections. These provide visible error evidence; platform-dependent unreadable-file behavior is not independently demonstrated here.
- **AC5 — pass (automated regression evidence):** Full `cargo test` passed; existing no-extension behavior covered by `tests/intent_flow.rs::extensions_are_project_scoped_and_report_reads_them_fresh`, `tests/artifact.rs::the_brief_carries_headings_and_a_titled_template`, and the established e2e golden-path tests. No manual comparison of every legacy brief field/output/gate was performed.
- **AC6 — pass for instruction contract, not runtime enforcement:** Full suite includes `rust-cli/stages.rs` prompt checks. The six `core/agents/dtech-aidlc-*.md` prompts and six `core/commands/dtech-aidlc-*.md` commands were inspected: they direct extensions to remain subordinate and require conflict escalation; no delegated agent execution verified actual behavior or gate abstention.
- **AC7 — pass for example contract checks only; human/visual requirement not checked:** `tests/e2e.rs::project_designer_extensions_produce_grounded_mockup_contract_in_isolation` passed; asserts linked mockup, requirement/system-path mapping and explicit missing evidence, project isolation, and illustrative-data marker. It checks a fixture contract, not an actual designer-generated artifact. No browser preview, semantic grounding review, visual correctness review, or human no-overwrite review was performed.
- **AC8 — pass:** `tests/intent_flow.rs::extensions_are_project_scoped_and_report_reads_them_fresh` passed; verifies extension isolation and report-time reload after extension changes. E2E test also checks second project does not receive the extension.
- **AC9 — pass for documented/implemented contract consistency:** Inspected `README.md`, `docs/runbook.md`, all six command prompts and six agent prompts; full suite includes installer and stage-instruction checks. `tests/install.rs::install_writes_every_file_with_the_configured_model` passed, and MCP parity/error behavior passed in `tests/mcp.rs::extensions_have_mcp_cli_parity_and_surface_errors`. This establishes checked text and automated CLI/MCP contracts, not a human usability review.

## Gaps
- AC1 and AC6 do not establish actual compliance by a delegated agent; only dispatch/prompt contracts were checked.
- AC4's unreadable-file failure mode is not proven for all platforms/permission configurations; privileged Windows environments can read files despite permission changes.
- AC5's full backward-compatibility claim was tested by suite regression, not by exhaustive independent snapshots of all six legacy briefs, artifacts, and gate behavior.
- AC7 remains pending human review of an actual generated mockup: local browser opening, visual correctness, semantic evidence grounding, local-only resource behavior, illustrative data, and no overwrite.
- AC9 did not include a human usability walkthrough. These are review limitations, not observed flaky tests; none of the executed tests failed.

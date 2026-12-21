# Test report: Hub UX: rebalance intent detail page (PR info up top), admin menu to install/update tools (gh, claude, Rust, Node SDKs), and clear error display for blocked intents

Tested tree: `main` at 808cde2 plus the uncommitted build diff (14 modified files, new `crates/core/src/toolbox.rs`). Host: Windows 11, Git Bash, rustc 1.100.1. Linux runs: Docker `rust:1.100-bookworm` with a CRLF-to-LF copy of the source (`target/`, `.git`, `.dtech-aidlc/` excluded), scripts in the session scratchpad (`lx.sh`, `lx2.sh`). No product source was changed.

## Commands run

Windows host, repo root:

| # | Command | Exit |
|---|---|---|
| 1 | `cargo fmt --all --check` | 0 |
| 2 | `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 (finished in 0.37 s; fingerprints were current from the build stage, so no source was re-linted. `cfg(unix)` files are not linted on Windows) |
| 3 | `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` | 0 |
| 4 | `cargo test --locked -p dtech-aidlc-web --lib` (unfiltered) | 0 |
| 5 | `cargo test --locked -p dtech-aidlc-core --no-fail-fast` (lib tests only; integration tests live in package `dtech-aidlc`) | 0 |
| 6 | `cargo test --locked --workspace --no-fail-fast` | 101 (link error on the `dtech-aidlc-web` bin test target, see Results) |
| 7 | `cargo test --locked -p dtech-aidlc-core -p dtech-aidlc --no-fail-fast` | 101 (4 targets failed: config, e2e, install, intent_flow) |
| 8 | `cargo test --locked -p dtech-aidlc-web --no-fail-fast` | 101 (same link error as 6) |
| 9 | `cargo leptos build --release` | 0 (2m46s; wasm-bindgen 0.2.130) |
| 10 | Baseline check: `git worktree add --detach <scratch>/base HEAD`, then `cargo test --locked --workspace --no-fail-fast --no-run` there with its own target dir (worktree removed afterwards) | 101 (same LNK2019, so it also fails without this diff) |

Linux (Docker `rust:1.100-bookworm`, LF copy, own target volume):

| # | Command | Exit |
|---|---|---|
| 11 | `cargo clippy --locked -p dtech-aidlc-core -p dtech-aidlc --all-targets -- -D warnings` (covers `runner_loop.rs`, `tests/runner.rs`) | 0 |
| 12 | `cargo test --locked -p dtech-aidlc --test runner` | 0 |
| 13 | `cargo test --locked -p dtech-aidlc --test parity` | 0 |
| 14 | `cargo test --locked -p dtech-aidlc-core -p dtech-aidlc --no-fail-fast` | 101 (hub x2 and session_usage x1 failed; all three are environmental and are re-run in 15 to 17) |
| 15 | `cargo build --locked -p dtech-aidlc-web --bin dtech-aidlc-web` | 0 |
| 16 | `cargo test --locked -p dtech-aidlc --test hub` (with the web bin built) | 0 |
| 17 | `session_usage` test binary run as user `nobody` | 0 |

Local smoke check (host, release `dtech-aidlc-web.exe`, throw-away hub and home in the scratchpad, killed afterwards): `GET /api/settings/tools` with the hub token, then `GET`/`POST` without a token, `POST {"action":"gh"}` with a token, and `POST` with `Origin: http://evil.example`. No install action was run.

## Results

- fmt, native clippy, wasm/hydrate clippy, `cargo leptos build --release`: all exit 0. The built `target/site/pkg/dtech-aidlc-web.css` contains `[data-action=blocked]{--c:var(--color-err)}`, `max-h-[70vh]` and `overflow-auto`.
- `-p dtech-aidlc-web --lib`: 287 passed, 0 failed. `-p dtech-aidlc-core`: 210 passed, 0 failed (254 on Linux, where the `cfg(unix)` tests also compile).
- Windows `cargo test --locked --workspace` exits 101 for two reasons, neither caused by this change:
  1. Link error `LNK2019: unresolved external symbol ...dtech_aidlc_web7monitor3run` on the `dtech-aidlc-web` bin test target (commands 6 and 8). It also happens on a clean checkout of HEAD in a separate worktree and target dir (command 10), so it is not caused by the diff. The unresolved symbol is `monitor::run`, which the diff leaves unchanged apart from adding the toolbox wiring inside it. The cause was not investigated further. The release bin links fine under `cargo leptos build`.
  2. CRLF in embedded templates: `config::set_rewrites_the_installed_agent_file` (config.rs:109), `e2e::install_then_config_via_cli` (e2e.rs:191), `install::install_writes_every_file_with_the_configured_model` (install.rs:36) and `intent_flow::mode1_extension_golden` (intent_flow.rs:454) fail on the Windows checkout. They assert on installed template and agent file text and on a golden JSON string, not on anything in this diff (the diff touches none of those files). On the LF copy in Docker, the same four targets pass: config 4/4, e2e 6/6, install 10/10, intent_flow 9/9. That confirms the CRLF cause.
- Linux, LF copy: runner 33/33 (includes `timeout_twice_records_two_blocks`, `paused_entry_block_keeps_paused_and_writes_no_history`, `timeout_kills_group`), parity 17/17, hub 22/22, telemetry 20/20, core lib 254/254, central_db 17/17, other targets green. The first all-target run showed 3 failures: `hub` x2 (`cli_and_board_decisions_are_equivalent`, `serve_stderr_and_audit_never_hold_token`) panicked at hub.rs:399 (`.spawn().unwrap()`) because `dtech-aidlc-web` was not built yet, and `session_usage::symlinks_nonregular_sources_and_unreadable_sources` fails when run as root because it relies on a mode-0 file being unreadable. After building the web bin, hub passes 22/22. Run as `nobody`, session_usage passes 15/15.
- Smoke check on the host: `GET /api/settings/tools` returned 200 with six tools in order (gh `gh version 2.103.3 (2026-10-26)`, claude `2.1.353 (Claude Code)`, node `v24.18.0`, npm not_installed, rustc `rustc 1.100.1 (...)`, cargo `cargo 1.100.1 (...)`) and `"job":{"state":"idle"}`. gh, claude, node, rustc and cargo equal what `<tool> --version` prints in the same shell. npm is reported `not_installed` while the shell prints `11.16.0`: on Windows npm is `npm.cmd`, which `Command::new("npm")` does not resolve. The target is the Linux container, where npm is a real executable, so this is a host-only artefact. It is noted in Gaps. rustc/cargo showed `managed: true` with `action: "rust-stable"`; the others `managed: false` with the hint "Comes with the image. Change it in deploy/Dockerfile and rebuild." No token returned 401 (GET and POST), a bad action with a token returned 400 `{"error":"invalid_field","field":"action"}`, and a foreign Origin returned 403 `{"error":"origin_rejected"}`.

## Acceptance criteria check

Test names are those in the web lib (Windows, command 4), core lib (command 5) and Linux integration runs (11 to 17). I read the bodies of the Slice A and B8 SSR tests and confirmed that they assert the strings and orders in the criteria.

**Slice A**

- AC-A1 — pass. `app::board::tests::intent_page_pr_strip_is_in_header_before_stepper` asserts `<h2` < `id="intent-prs"` < the stepper < `</header>`, the PR `href`, `#42 open`, the `badge ok`/`pass` badge and `target="_blank"`. Also `intent_page_renders_header_stepper_then_stages`.
- AC-A2 — not checked (manual). Needs a browser screenshot at 1440x900, dark and light. No browser run was made. See Gaps. Layer evidence: the strip is inside the header (AC-A1 test), so it is part of the first screen by DOM order.
- AC-A3 — pass. `intent_page_pr_strip_precedes_artifact_tabs`: `id="intent-prs"` index < `role="tablist"` index.
- AC-A4 — pass. `intent_page_no_repos_has_no_pr_strip_and_pr_error_shows_unavailable`: no `intent-prs` with `repos: []`, "Affected repos: chosen at Design" present; with `pr_error: "gh failed"` the strip has `title="gh failed"` and `>unavailable<`.
- AC-A5 — pass. `stages_tab_rail_puts_repos_first_and_artifact_panel_scrolls` (Affected repos < Runner < Audit; `id="artifact-panel"` carries `max-h-[70vh]` and `overflow-auto`) and `stages_tab_blocked_callout_precedes_artifact_tabs` (`id="blocked"` < `role="tablist"`).

**Slice B**

- AC-B1 — pass. `core runner::tests::block_info_implement_again_stage_timeout_legacy` (legacy fields, `count = 2` with newest `last_at`, not-blocked gives null). Also `task::tests::intent_rows_runner_block_only_when_blocked`.
- AC-B2 — pass. `board::tests::blocked_callout_stage_timeout_names_stage_timeout_count_time_and_next_step`, `runner_panel_blocked_shows_headline_and_raw_reason_in_details`, and `format::tests::block_notice_stage_timeout_legacy_and_counted_facts`.
- AC-B3 — pass. `format::tests::block_notice_every_kind_has_headline_and_next_step`, `block_notice_other_uses_raw_reason`, `block_notice_null_block_is_none`.
- AC-B4 — pass. `core runner::tests::classify_maps_every_produced_reason`.
- AC-B5 — pass (Linux only). `tests/runner.rs::timeout_twice_records_two_blocks` passed in Docker (runner 33/33, command 12), and `timeout_kills_group` is still green. It does not compile on Windows (`cfg(unix)`). Also core `intent::tests::record_block_appends_one_runner_entry`.
- AC-B6 — pass (Linux only for the paused part). `tests/runner.rs::paused_entry_block_keeps_paused_and_writes_no_history` passed in Docker. `intent::tests::record_block_appends_one_runner_entry` and `record_block_missing_intent_returns_err` pass on both OSes.
- AC-B7 — pass. `board::tests::audit_lists_blocked_entries_newest_first_with_reason` (two `data-action="blocked"`, newest first, reason quoted; the `include_str!` check that the CSS rule exists is in the same test). The rule `.tl > [data-action="blocked"]{--c:var(--color-err)}` is in `tailwind.css` and in the release CSS built by `cargo leptos build`.
- AC-B8 — pass. `board::tests::need_card_blocked_long_reason_has_full_text` (400-char reason present, `<details` with the headline in `<summary>`, no `line-clamp-2` on the full-reason element) and `format::tests::needs_you_fills_blocked_notice`.

**Slice C**

- AC-C1 — pass. `core toolbox::tests::versions_maps_each_outcome` (six statuses in order, `Bins` paths, only `--version`, no shell). Also `versions_with_rustup_manages_rust_only`, `versions_without_rustup_marks_rust_read_only`. Host smoke call (see Results) shows the real runner returning the real versions.
- AC-C2 — not checked (manual). The container comparison (`docker compose -f deploy/compose.yaml exec aidlc ...` against the Tools page) was not run, and there is no screenshot. Partial, host-only evidence: the API versions for gh, claude, node, rustc and cargo match the same shell's `--version` output; npm mismatches on Windows only (see Gaps).
- AC-C3 — pass. `core toolbox::tests::run_action_rust_stable_succeeds_and_reports_versions` (exact call log, before and after versions).
- AC-C4 — pass. `core toolbox::tests::run_action_install_fails_stops_and_bounds_tail`, `run_action_timed_out_step_reports_600_s`; web SSR `app::settings::ssr_tests::tools_failed_job_shows_error_in_alert` (error inside `role="alert"`); also `tools_succeeded_job_shows_before_and_after` and `tools_table_running_job_disables_update`.
- AC-C5 — pass. `core toolbox::tests::action_parse_accepts_only_rust_stable`, `action_rust_stable_steps_are_fixed_argv`; `monitor::http::tests::tools_install_rejects_unknown_action_and_extra_keys` (zero runner calls). Live check: `POST {"action":"gh"}` with a token returned 400 `{"error":"invalid_field","field":"action"}`.
- AC-C6 — pass. `monitor::http::tests::tools_install_needs_token_and_origin`. Live check: GET and POST without a token returned 401 `unauthorized`, foreign Origin returned 403 `origin_rejected`.
- AC-C7 — pass. `core toolbox::tests::start_while_running_is_install_running`, `start_with_running_session_is_sessions_running_and_runs_nothing`; also `start_without_rustup_is_not_managed`, `start_install_thread_panic_ends_failed`, and `http::tests::tools_install_without_rustup_is_409_not_managed`.
- AC-C8 — pass. `core toolbox::tests::finished_job_writes_one_tools_audit_row`; also `http::tests::tools_install_runs_the_fixed_steps_and_reports_the_job`.
- AC-C9 — pass. Linux `cargo test -p dtech-aidlc --test parity` 17/17; web `monitor::http::tests::methods_table_matches_old_answers`, `parity_no_missing_write_route`, `tools_routes_are_404_in_mode1`, `get_tools_lists_six_tools_and_job`. (On Windows the parity target runs 0 tests because it is `cfg(unix)`.)
- AC-C10 — pass. `app::settings::tests::tabs_hub_ends_with_tools_and_repo_has_none`, `section_from_hash_selects_tools`, `tabs_follow_the_grouped_order`, `ssr_tests::tools_table_read_only_row_has_hint_and_no_button`; the hint text "Change it in deploy/Dockerfile and rebuild" also appears in the live API response.
- AC-C11 — not checked (manual). Needs the running container and a real `rustup toolchain install stable`. It was deliberately not run against this machine's toolchain. See Gaps.
- AC-C12 — pass. `core toolbox::tests::system_runner_missing_program_is_not_found` (and `tail_buffer_keeps_last_16_kib`).

**All slices**

- AC-G1 — partial / not green as literally written on this host. Exit 0: fmt, native clippy, hydrate clippy, `cargo leptos build --release`, and every Linux equivalent. Not 0: `cargo test --locked --workspace` on Windows (exit 101) because of the pre-existing link failure on the web bin test target (reproduced at HEAD) and the four CRLF template tests. All affected tests pass on a Linux LF copy (hub 22/22 with the web bin built, runner 33/33, parity 17/17, config, e2e, install, intent_flow green). The web lib tests (287) were not run on Linux. CI (ubuntu and macos) has not been seen green for this diff.

**Signals of success in intent.md**

1. PR info in the first screen at 1440x900 — SSR order verified (AC-A1); the screenshot check is not done (AC-A2, manual).
2. At 390 px the PR element precedes the artifact tabs — pass (AC-A3; DOM order is the same at every width).
3. Admin page lists gh, claude, node/npm, rustc/cargo with versions or "not installed", matching `--version` — pass for the list and mapping (AC-C1, AC-C10, live host smoke). The match inside the container is not checked (AC-C2); npm mismatches on the Windows host.
4. Install or Update changes the version, no rebuild; a failure shows the error — failure display pass (AC-C4); the real version change is not checked (AC-C11, manual); the run logic with a fake runner passes (AC-C3).
5. Install and update refused without the token — pass (AC-C6, plus live 401/403 checks).
6. Blocked `stage_timeout 30m exceeded` explanation names stage and timeout, retry count, last block time and a next step — pass (AC-B1, AC-B2).
7. Each block writes a history entry, and Audit lists two entries after two blocks — pass (AC-B5 on Linux, AC-B7).
8. Needs-you card shows the full reason, not cut at two lines — pass (AC-B8).

## Gaps

- AC-A2 (and the screenshot half of signal 1): no screenshot at 1440x900 or 390 px, dark and light. Manual, not done. The built UI assets were generated (`cargo leptos build --release` exit 0), but no browser was driven.
- AC-C2: the container version comparison and the Tools-page screenshot are not done. Only a host-side comparison was made (gh, claude, node, rustc and cargo match; npm shows "not installed" on Windows because `Command::new("npm")` does not resolve `npm.cmd`). Not a defect for the Linux container, but it means the Tools page would mislabel npm as not installed if the hub is run on Windows. Worth a note for the reviewer.
- AC-C11: no real update was run. It needs the container, with no session running, and about 0.6 to 1 GB of disk. It was not run against this machine's toolchain.
- AC-G1: `cargo test --locked --workspace` is red on this Windows host (pre-existing LNK2019 on the `dtech-aidlc-web` bin test target, reproduced at HEAD; the four CRLF-sensitive template tests). The link failure was not diagnosed. The full workspace run on Linux (including the web lib tests) was not done. CI must show ubuntu and macos green before this is called proven. Linux clippy covered only `dtech-aidlc-core` and `dtech-aidlc`, not the web crate, so `cfg(unix)` code in the web crate is not linted anywhere I ran.
- The first native clippy run reported "Finished in 0.37 s" from cache, so it reflects the build stage's last compile, not a fresh lint. The sources did not change after that.
- Environmental test failures (not defects): `session_usage::symlinks_nonregular_sources_and_unreadable_sources` fails as root; `hub` serve tests need the web bin built first (the test's own comment says so). Both pass once the environment is right.
- Not covered by tests: the real `SystemRunner` timeout path (the plan adds no portable test, covered only through `FakeRunner`); the 2 s poll in the Tools panel (client-side only); the `rustup` missing case in the real UI. No flaky tests were seen in the runs above (single run each).
- Verdict for the reviewer: no failed criterion that points at the diff. Three criteria (AC-A2, AC-C2, AC-C11) are manual and unverified, and AC-G1 is satisfied only through the Linux equivalents plus the green non-test commands.

# Test report: v3 P2c: P2b fixes, AI profiles (Settings → AI), GitHub PAT in keychain + device-code UI

Branch `feat/v3-p2c-ai-github`, HEAD `d691b9f` (21 commits on top of P2b tip `c351058`). No product code changed by the tester; no commits made.

## Commands run

All from the repo root, macOS (Darwin), no real `claude`, `gh` or keychain involved.

- `test -e ~/.dtech-aidlc && stat -f '%m' … || echo absent` (before) — prints `absent`
- `cargo test --workspace --locked` — exit 0
- `test -e ~/.dtech-aidlc && stat -f '%m' … || echo absent` (after) — prints `absent` (identical; `ls ~/.dtech-aidlc` also: No such file or directory)
- `cargo clippy --workspace --locked --all-targets -- -D warnings` — exit 0
- `grep -rn 'Command::new("claude")\|Command::new("gh")\|"secret-tool"\|"/usr/bin/security"' tests crates/*/tests` — exit 1 (no hits, as required)
- Plan Proof awk/grep for `"ANTHROPIC_` outside `#[cfg(test)]` over `git ls-files 'crates/*/src/*.rs' 'crates/*/src/**/*.rs'` — 7 hits, all in `crates/core/src/ai.rs`, no other file
- `grep -rn 'std::env::vars()' crates/app/src` — exit 1 (no hits)
- `grep -n 'guarded("tick"' crates/app/src/monitor/mod.rs` — match at line 72
- `grep -n "DTECH_AIDLC_FAKE_KEYCHAIN" tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs crates/app/src/monitor/http.rs` — every base env sets it (runner.rs:104, common/mod.rs:74 and 103, serve.rs:36, http.rs:1366 and 2955)
- `grep -n '^version = "2.17.0"' Cargo.toml` (line 6), `grep -n "2.17.0" CHANGELOG.md` (line 5), `cargo run -q -p dtech-aidlc -- --version` — prints `dtech-aidlc 2.17.0`
- `git log --oneline c351058..HEAD` — 21 commits (steps 1-20 plus one follow-up)
- Trailer loop over `git rev-list c351058..HEAD`, last non-empty body line == `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` — 21 of 21 match, 0 bad
- `git diff c351058..HEAD --stat -- Cargo.lock` — 3 insertions, 3 deletions; the six changed lines are only `version = "2.16.0"` → `"2.17.0"`
- `git diff c351058..HEAD --stat -- tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs tests/registry.rs assets/agents assets/commands assets/templates/spec.md crates/core/src/install.rs` — empty
- `git diff c351058..HEAD -U0 -- tests/hub.rs tests/policy.rs tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs crates/app/src/monitor/http.rs | grep '^-'` — every removed line in an existing test checked against the plan list "Changed P2a/P2b test expectations": all are listed there (mode1_and_plain split, recover_spares_foreign_pid → recover_needs_exact_ident, logout audit key, `v["a"]["accounts"]`, `PAT_FIELD` line, `feature.txt` in worktree, fixture-repo and `write_art` condition, FAKE_KEYCHAIN env). No unlisted edit found.
- Final `ps`/`pgrep` for serve, `dtech-aidlc-app`, `monitor --hub`, fake claude, fake gh, `sleep 30` / `sleep 5` — none. (Unrelated `sleep 400/590/595` wrappers and `dtech-aidlc-mcp` processes started at 08:43-09:47 by other sessions were present before the run and are not ours.)

## Results

- `cargo test --workspace --locked`: exit 0. 21 `test result` lines, all `ok`: **327 passed, 0 failed, 0 ignored**. Per suite: artifact 4, config 4, e2e 6, hub 22, install 9, intent_flow 8, mcp 4, policy 6, registry 6, repos 8, runner 22, session_usage 15, telemetry 21, `dtech-aidlc-app` lib 78, `crates/app/tests/serve.rs` 10, `dtech-aidlc-core` lib 104, plus empty main/mcp/doc-test suites (0).
- No serve.rs `free_port` flake seen; no rerun needed (one run only).
- Clippy with `-D warnings` on all targets: exit 0, no warnings. Build is part of both commands (finished clean).
- Real home: `~/.dtech-aidlc` absent before and after the suite. Not created by tests.
- No leftover processes (see Commands run).
- Evidence basis for the AC table: the suite above ran every named test green. For ACs marked "asserts read", I also opened the test body and confirmed the assertion matches the spec text; for the others the mapping is by test name and doc comment (`AC*`/`P2c AC*`), which is a weaker check than reading each body.

## Acceptance criteria check

- AC0 — **pass**. Real home absent before/after (above). Real-binary grep prints nothing. Secret tests use `sk-test-SECRET-1234` / `github_pat_TEST_SECRET_9876`; `holds(...)`/SECRET checks exist in `tests/runner.rs` (11), `crates/app/tests/serve.rs` (5), `http.rs` (8), `ai.rs`, `github.rs`, `keychain.rs`, `spawn.rs`; all green. I did not independently re-run a recursive grep over a kept temp hub (the tests do it in-process).
- AC1 — **pass** (asserts read). `tests/runner.rs::awaiting_is_stable` (line 629): 6 ticks, state `awaiting_approval`, stage `design`, spawns 0, retries 0, `runner.json` inode/mtime/content unchanged after tick 1, `calls == 0`. `delegated_flow_to_done` green.
- AC2 — **pass**. `recover_needs_exact_ident` (`tests/runner.rs:261`) three cases; `runner::tests::ident_of_self_group_child`. Follow-up commit `d691b9f` kills the foreign group; no leftover `sleep` found after the run.
- AC3 — **pass**. `runner::tests::guarded_catches_panic`, `spawn::tests::utf8_env_skips_bad_pairs`; `guarded("tick"` at `crates/app/src/monitor/mod.rs:72`; `std::env::vars()` absent from `crates/app/src`.
- AC4 — **pass**. `await_needs_no_slot` (`tests/runner.rs:657`) green.
- AC5 — **pass** (by name). `task::tests::add_intent_rolls_back`, `task::tests::show_repairs_missing_intent_link` green.
- AC6 — **pass** (by name). `task_text_output` (`description: none`), `github_settings_routes` (`account.logout`), `serve.rs::github_cli_against_fake` green.
- AC7 — **pass**. `plain_hub_design_brief_has_affected_repos`, `plain_hub_design_report_needs_repos`, `plain_hub_intent_reaches_build` (`tests/runner.rs:674`), Design approve freezes repos (`tests/hub.rs:683` test), `mode1_next_unchanged`; the D1 list matches the plan list (diff review above).
- AC8 — **pass** (asserts read). `ai::tests::missing_ai_is_machine`, `three_kinds_load`, `secret_fields_refused` (`key` and `token` refused as "not a known key").
- AC9 — **pass** (asserts read). `ai::tests::validation_cases` (`ai.rs:410-422`): `http://gw.example`, `http://localhost.evil.com`, `models.gpt`, `bad id`, `active: nope`, `Bad_Name` each refused with the field path; `http://127.0.0.1:4000/x` accepted.
- AC10 — **pass**. `http::tests::ai_key_routes` (keychain 503 `keychain_unavailable` at `http.rs:2957`), `serve.rs::ai_cli_against_fakes` (stdin `set-key`, `remove-key`), `keychain::tests::*`.
- AC11 — **pass**. `profile_env_per_kind` (`tests/runner.rs:731`), `spawn::tests::spawn_vars_per_kind`, `ai::tests::spawn_vars_per_kind`. Name table awk: only `crates/core/src/ai.rs` has `"ANTHROPIC_` outside test modules.
- AC12 — **pass**. `runner.rs:763` (inherit → `default_model`, `model_source`), `http::tests::intent_get_runner_ai`, `hub_js_ai_hooks` (`'AI profile '`). `hub.js:300` builds the line through `h()`; `innerHTML` is absent (test asserts it).
- AC13 — **pass** (by name). `profile_change_mid_stage` (`tests/runner.rs:786`).
- AC14 — **pass** (asserts read). `profile_problems_block_before_spawn` (`tests/runner.rs:816`): blocked, spawns 0, calls 0 for the three cases; `auth401` → `session exited 1 without reporting`, still `spawns == 1`, calls 1 after more ticks.
- AC15 — **pass** (by name). `ai_test_probes`, `ai_test_error_equals_block`, `http::tests::ai_put_never_spawns`.
- AC16 — **partial**. Route/string halves pass: `ai_get_preview_and_warn` (`warn_machine_unverified` true/false), `hub_js_ai_hooks` (`Resolved model`, hub-only key warning, `aiGroup`). The manual look against `mockup.html` was not done in a browser (see Gaps).
- AC17 — **pass** (partial read). `serve.rs::ai_cli_against_fakes` (`status --json` shape, `use` audit, `set-key`, `remove-key`, `test`); I read status/use/audit assertions; the `test` exit-1 branch I did not open, mapped by name.
- AC18 — **pass** (asserts read). `ai_audit_lines` (no `SECRET` in audit text), `ai_route_guards` (`http.rs:2961`): PUT `/api/settings/ai` and POST `/api/settings/ai/test` → 401 without token, 403 bad Origin, 421 bad Host; Mode 1 → 404. Hub-side Host stays 421 as agreed with the coordinator.
- AC19 — **pass**. `github_b_token_routes`, `serve.rs::github_b_cli` (`github set-token` stdin, `remove-token`), `keychain::tests::last4_shape`.
- AC20 — **partial**. `github_b_expiry_warning` (`http.rs:3119`, `expires_in_days` and `warn` asserted), `github::tests::expires_in_days_math`. The layout is manual (Gaps).
- AC21 — **pass** (partial read). `method_b_env_and_helper` (`tests/runner.rs:936`: `GIT_CONFIG_COUNT=2`, `git credential fill` with `GIT_TERMINAL_PROMPT=0`), `method_b_without_token_blocks`, delegated flow under B with `git config --list --show-origin` check (`runner.rs:965-982`). `GH_CONFIG_DIR` assertion read (`tests/runner.rs:949`) and matches the spec path.
- AC22 — **pass** (asserts read). `repos_check_uses_method_b`, `github_b_route_guards`; no-token → 409 `no_token` with `gh.log` and `gh.env.log` unchanged; last env-log line `GH_TOKEN-set:yes GH_CONFIG_DIR:<hub>/.dtech-aidlc/gh-b`.
- AC23 — **pass** (by name). `github::tests::token_changes_table`, `github_b_token_routes`.
- AC24 — **pass** (asserts read). `github_device_login_flow` (`http.rs:3188`): 401/403 (also DELETE without Origin → 403), `waiting` + `AB12-CD34` + `https://github.com/login/device`, second POST → 409 `sign_in_running`, `gh.login.exit=1` → `error`, `timed out` with the test-lowered timeout, DELETE → `idle`, `pgrep -f <fake>` check; `github::tests::login_device_parses_code`, `login_device_no_code_kills`, `timeout_kills`.
- AC25 — **pass, with one caveat**. Test and clippy exit 0. `Cargo.lock` vs P2b tip `c351058` changes only three `version` lines. The spec text says `git diff main -- Cargo.lock adds no package`; that literal command **does** show added packages, because `main` (merge-base `dc9147f`) predates P1/P2a/P2b which are not merged. None of those additions come from this intent. The listed frozen files are unchanged; the other test files differ only by the listed expectation changes.

## Gaps

Could not be verified without real tools (not failures):

- macOS `security -i` against the real keychain (store/read/delete, the `valid_secret` quoting limit). All keychain tests use the fake or `Missing` backend.
- Real `claude -p`: the flags `--output-format json`, `--max-turns`, the `is_error` field, and the error texts the AI Test classifier depends on; whether `-p` accepts `ANTHROPIC_API_KEY` without the interactive approval. The spec lists these as unverified risks; only the fake claude was exercised.
- Real `gh auth login --web` non-TTY output (the code line), `--git-protocol`/`--skip-ssh-key`, and `gh api user -i` header format. Only the fake gh was exercised.
- Manual UI look against `docs/plans/v3-core-app-hub/mockup.html` (AC16, AC20, Settings AI/Agents/GitHub panels, device-code dialog, runner AI line): **not done**; no browser run. Static check only: `hub.js` has `aiGroup`, `agentsGroup`, `'AI profile '`, `Resolved model`, the device-code and PAT panels, uses `h()`/`textContent`, no `innerHTML` (string tests). Visual fidelity and layout are unverified.
- AC21: the test doc comment says "an empty `GH_CONFIG_DIR`", but the assertion (`tests/runner.rs:949`) checks `<hub>/.dtech-aidlc/gh-b`, which matches the spec. Comment wording only.
- Several ACs (5, 6, 10, 13, 15, 19, 23, parts of 17 and 21) were mapped by passing test name/doc comment, not by reading every assertion.
- No flaky test seen in one run; the serve.rs port race did not appear. A single full run is not a flakiness measurement.

Non-blocking reviewer notes, confirmed by reading the code (none fixed, as instructed):

- `GH_TOKEN` is not masked in AI Test probe output when method B is active: `crates/app/src/runner.rs:418` builds `secrets` only from the `api_key` and `bearer` vars, and line 468 masks only those.
- The probe's `try_wait` error path (`runner.rs:459`, `?` inside the loop) returns without `kill_group` or reaping the child.
- `ai-tests.json` is read-modify-written in `runner.rs` ~474-480 with no lock; concurrent AI Tests can lose a profile's entry (atomic rename only).
- `ai::delete_profile` deletes the keychain item (`ai.rs:306`) before saving the config (`ai.rs:310`); a save failure leaves a profile with no key.
- The `LOGIN` static mutex (`http.rs:1207`) is held across `gh auth status`/`login_device` calls in the route handlers (`login_lock()` at 1266, 1293, 1305), which blocks other login requests and GET for that time.
- Test-only fake keychain stores secrets in plain files and the board labels it `keychain: fake (test)`; production use of `DTECH_AIDLC_FAKE_KEYCHAIN` defeats R10 (spec risk, needs human acceptance).
- Spec "critical" risks (secrets in the agent's session env; keychain readable by same-user processes) are design boundaries, not testable here; they need human sign-off at the gate.

Verdict: no failing criterion. Pass on AC0-AC15, AC17-AC19, AC21-AC25; AC16 and AC20 are partial (manual UI look not done).

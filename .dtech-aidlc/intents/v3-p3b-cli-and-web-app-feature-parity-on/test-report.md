# Test report: v3 P3b: CLI and web app feature parity on one core, PR/CI on board, runner gaps, P3a leftovers (docs/plans/v3-core-app-hub)

Host: Windows 11 (`win32`). Unix-only tests (`#![cfg(unix)]` / `#[cfg(unix)]`) compiled out or ran 0 cases. `dtech-aidlc-web` **bin** does not link (`link.exe` LNK1120 / LNK4003 on `libdtech_aidlc_web.rlib`). Web **lib** tests still run. `cargo leptos` is not installed. `wasm32-unknown-unknown` is not installed.

## Commands run

- `cargo test --workspace --no-fail-fast` — exit **101** (web bin link failure; other crates did not complete as one workspace run)
- `cargo clippy --workspace --all-targets -- -D warnings` — exit **0** (`Finished dev` ~1m 16s)
- `cargo fmt --check` — exit **1** (rustfmt diffs across CLI/tests; not an AC27 command)
- `cargo test -p dtech-aidlc-core --no-fail-fast` — exit **101** — `108 passed; 23 failed`
- `cargo test -p dtech-aidlc --no-fail-fast` — exit **101** — hub 21 passed 2 failed; intent_flow 7 passed 1 failed; `--test runner` 0 tests; `--test parity` 0 tests
- `cargo test -p dtech-aidlc-web --lib --no-fail-fast` — exit **101** — `91 passed; 5 failed`
- `cargo test -p dtech-aidlc-core spawn::tests::settings_denies -- --exact` — exit **0** — 1 passed
- `cargo test -p dtech-aidlc --test runner` — exit **0** — 0 passed (file `#![cfg(unix)]`)
- `cargo test -p dtech-aidlc-core keychain::tests::from_env_without_fake_is_missing -- --exact` — exit **0** — 1 passed
- `cargo test -p dtech-aidlc-web --lib write_stall` — exit **0** — 2 passed
- `cargo test -p dtech-aidlc-web --lib busy_writers` — exit **0** — 1 passed
- `cargo test -p dtech-aidlc-web --lib site_complete` — exit **0** — 1 passed
- `cargo test -p dtech-aidlc-web --lib compact` — exit **0** — 1 passed
- `grep CssStyleDeclaration crates/web/Cargo.toml` (ripgrep) — 0 hits
- `cargo leptos build --release` — exit **101** — `error: no such command: leptos`
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — exit **101** — `wasm32-unknown-unknown` target not installed
- `cargo test -p dtech-aidlc-core extension::tests::save_hub_refuses_symlinked_dirs -- --exact` — exit **0** — 0 passed (test is `#[cfg(unix)]`)
- `cargo test -p dtech-aidlc-web --test serve` — exit **101** — web bin link failure
- `cargo test -p dtech-aidlc-core audit::tests::every_setter_audits_once -- --exact` — exit **0** — 1 passed
- `rg -n 'fn audited|hub::audit|struct Flow|static LOGIN|fn runner_view|intents_detail|fn login_waiter' crates/web/src crates/cli/src` — matches (see AC16)
- `cargo test -p dtech-aidlc-core` (full lib) — exit **101**
- `cargo test -p dtech-aidlc-web --lib` — exit **101**
- `cargo test -p dtech-aidlc-core device_login` — exit **0** — 0 tests (`#[cfg(all(test, unix))]`)
- `cargo test -p dtech-aidlc --test parity` — exit **0** — 0 tests (`#![cfg(unix)]`)
- `cargo test -p dtech-aidlc-web --lib parity` — exit **0** — `parity_no_missing_write_route` 1 passed
- `cargo test -p dtech-aidlc-core parity` — exit **0** — `parity_missing_reports_gap` 1 passed
- `cargo test -p dtech-aidlc-core pr_status` — exit **0** — 2 passed (classify + URL reject); attach tests `#[cfg(unix)]` not listed
- `cargo test -p dtech-aidlc-web --lib intent_detail_has_pr_rows -- --exact` — exit **0** — 0 tests (`#[cfg(unix)]`)
- `grep '^version = "2.19.0"'` via `Cargo.toml` `[workspace.package]` — `version = "2.19.0"`
- `rg -n 'Write\(path\)|save_hub. checks only|Keychain code is unix-only|GitHub status pill missing' docs/brd` — no hits
- `rg -n 'os::unix' crates --glob '*.rs'` — 11 files (reviewed for `cfg(unix)`)
- `cargo test -p dtech-aidlc-core` targeted AC17: `task_detail_rows_and_unreadable`, `runner_view_unmanaged_is_null`, `ai_view_masks_and_warns`, `agents_view_inherit_resolves` — each exit **0**, 1 passed
- `cargo test -p dtech-aidlc-core github::` / `valid_login` — 0 tests (github tests `#[cfg(all(test, unix))]`)
- Manual AC3 (real `claude -p`, spec §9) — **not run**
- 16 stuck wasm readers probe (AC6) — **not run** (web bin does not link; no embedded site from leptos)

Logs: `.dtech-aidlc/intents/v3-p3b-cli-and-web-app-feature-parity-on/_testlogs/`

## Results

**Clippy:** pass (`-D warnings`, workspace, all targets).

**Workspace tests:** fail. `cargo test --workspace` could not compile `dtech-aidlc-web` bin:

```
linking with `link.exe` failed: exit code: 1120
libdtech_aidlc_web.rlib : warning LNK4003: invalid library format; library ignored
unresolved external symbol ... dtech_aidlc_web7monitor3run referenced in function ... main
fatal error LNK1120: 1 unresolved externals
```

**Core lib:** 108 passed, **23 failed**. Failures are Windows-specific, not P3b deny-rule logic:

- `config::tests::claude_bin_validates` — `Err("claude_bin")` vs `Ok(())` (unix `claude` path check)
- 16 worktree/extension/intent tests — `git push origin main`: `hostname contains invalid characters` on `\\?\C:\Users\...\Temp\...` file:// remotes
- `spawn::tests::argv_shape` — prompt text assertion
- `spawn::tests::tools_resolution_order` — `left: "claude" right: "/opt/claude"`
- `spawn::tests::agents_json_shape` — frontmatter in prompt

**CLI package:** most integration files green. Failures:

- `tests/hub.rs`: `serve_stderr_and_audit_never_hold_token`, `cli_and_board_decisions_are_equivalent` — `Os { code: 2, NotFound }` (likely `dtech-aidlc-web` bin)
- `tests/intent_flow.rs::mode1_extension_golden` — CRLF in template (`# Spec: Golden one\\r\\n`)
- `tests/parity.rs`, `tests/runner.rs`: `#![cfg(unix)]` → 0 tests

**Web lib:** 91 passed, **5 failed**, all `git clone` into `\\?\C:\Users\...\Temp\dtech-http-...\.dtech-aidlc\repos\a`: `Invalid argument` (`ext_js_mode_gates_save`, `ext_put_repo_refused`, `ext_put_writes_and_audits`, `extensions_list_hub`, `intent_rows_and_build_revision`).

**Fmt:** not clean (large rustfmt diff). Not required by AC27.

**Leptos/wasm:** not runnable on this host.

## Acceptance criteria check

- **AC1 (R1)** — **pass** — `spawn::tests::settings_denies` 1 passed, 0 failed.

- **AC2 (R1)** — **not checked** — `cargo test -p dtech-aidlc --test runner` ran 0 tests (`#![cfg(unix)]`). `fake_claude_rejects_write_denies` / `plan_completes_with_edit_only_denies` did not execute.

- **AC3 (R1, manual)** — **not checked** — spec §9 real `claude -p` on a throwaway hub was not run.

- **AC4 (R2)** — **not checked** — no GitHub Actions run for this PR; `build-test (windows/macos/ubuntu)` links are not available. `wait_probe_kills_on_error` is unix/CI. Plan E2 is Build-stage Docker evidence, not this Test run.

- **AC5 (R2)** — **pass** (Windows unit) / **pass** (cfg review) — `keychain::tests::from_env_without_fake_is_missing` passed; `from_env` returns `Missing(MISSING_PLATFORM)` when `cfg!(not(unix))`. `os::unix` hits sit under `#[cfg(unix)]` or unix-only modules (`runner_loop` is `#[cfg(unix)]` in `lib.rs`; `github.rs:412` process_group under `cfg(unix)`; serve/http symlink tests under `cfg(unix)`).

- **AC6 (R3)** — **pass** (unit) / **not checked** (16-client probe) — `write_stall_times_out_unread` writes 4096 bytes, expects `TimedOut` within 5s (implementation stall is 1s). Probe of 16 unread `/pkg/...wasm` plus 17th 200 within 3s not run (bin link + no `cargo leptos` site).

- **AC7 (R3)** — **pass** — `monitor::server::tests::busy_writers_bounded` 1 passed (BUSY_WRITERS counter in test build).

- **AC8 (R3)** — **pass** — `site_check_tests::site_complete_needs_js_wasm_css`: `["a.js"]` false, `["a.js","a.wasm"]` false, `["a.js","a.wasm","a.css"]` true, `[]` false.

- **AC9 (R3)** — **pass** — `compact_negative_zero_prints_zero`: `compact(-0.0)=="0"`, `compact(0.0)=="0"`, `compact(-1500.0)=="-1.5K"`.

- **AC10 (R3)** — **fail** — `CssStyleDeclaration` absent from `crates/web/Cargo.toml` (grep count 0). `cargo leptos build --release` missing subcommand. Wasm clippy missing target. Neither CI-named command passed here.

- **AC11 (R3)** — **not checked** (no P3a `review.md` re-read in this run). Mapping from spec/plan for the report:

  - write timeout / busy / `build.rs` site_complete / compact / web-sys feature: implemented; AC6–AC9 unit evidence above; AC10 incomplete on this host.
  - hyper 400/431 headers: CHANGELOG 2.19.0 “Accepted: the empty-body 400/431 answers… carry no security headers”.
  - Trusted Types: not re-verified (`app_sources_are_csp_safe` was among the 91 web lib passes).
  - CI checksums: closed in plan E5 (pinned hashes in `ci.yml`); not re-run.
  - AC12/AC13 (P3a leftovers) scope: spec Design R3 says out of scope; not this Test’s AC12/AC13 (those are R4/R5).

- **AC12 (R4)** — **not checked** — `save_hub_refuses_symlinked_dirs` is `#[cfg(unix)]`; 0 tests on Windows.

- **AC13 (R5)** — **not checked** — `crates/web/tests/serve.rs` helpers for `--no-run` are `#[cfg(unix)]`; web bin failed to link.

- **AC14 (R5)** — **not checked** — SIGTERM/SIGINT serve tests unix + bin.

- **AC15 (R6)** — **pass** — `audit::tests::every_setter_audits_once` 1 passed (0.09s).

- **AC16 (R6, R7)** — **fail** — expected no match; got four `intents_detail` field uses:

  - `crates/web/src/app/board.rs:173`
  - `crates/web/src/app/board.rs:405`
  - `crates/web/src/monitor/http.rs:2036`
  - `crates/web/src/monitor/http.rs:2571`

  No `fn audited`, `hub::audit`, `struct Flow`, `static LOGIN`, `fn runner_view`, `fn login_waiter` in those trees. CLI src: no matches. The regex as written cannot pass while JSON key `intents_detail` remains.

- **AC17 (R7)** — **fail** as a command (`cargo test -p dtech-aidlc-core` 23 failed). Item-level: `task::detail` and `runner::view` tests **pass**; `ai::view` / `ai::agents_view` **pass**; `github::view` warn table, `github::valid_login`, `repos::check` with fake gh **not checked** (`#[cfg(all(test, unix))]`, 0 tests).

- **AC18 (R7)** — **fail** — `cargo test -p dtech-aidlc-web --lib` 5 `/api`-adjacent hub extension/intent tests failed on Windows git clone (`Invalid argument`). Not a contract-body change; still not green.

- **AC19 (R8)** — **not checked** — `device_login` tests `#[cfg(all(test, unix))]`, 0 tests.

- **AC20 (R8)** — **not checked** — `tests/parity.rs` unix-only, 0 tests.

- **AC21 (R9)** — **not checked** — same file, 0 tests. `dtech-aidlc help` not exercised.

- **AC22 (R10)** — **pass** (table missing/gap tests) / **not checked** (`help_lists_parity_rows`) — web `parity_no_missing_write_route` passed; core `parity_missing_reports_gap` asserts `missing(..., ROWS) == ["PUT /api/x"]`. Help listing and Design §4 vs `ROWS` review not done here.

- **AC23 (R11)** — **pass** (classify/URL) / **not checked** (`attach` + cache) — `classify_table` and `row_rejects_non_github_url` passed. `with_gh` attach tests unix-only.

- **AC24 (R11)** — **not checked** — `intent_detail_has_pr_rows` is `#[cfg(unix)]`.

- **AC25 (R11)** — **not checked** — CLI parity unix-only.

- **AC26 (R11)** — **not checked** — same.

- **AC27 (R12)** — **fail** — `cargo test --workspace` 101; clippy 0; version `2.19.0` present; BRD open-gap phrases absent (AC-RUN-04/05 and symlink write closed in 08/12; GitHub pill reworded deferred in `docs/brd/10-github.md`); CHANGELOG 2.19.0 lists new CLI commands, `--no-run`, `/api` `pr`/`ci`/`pr_error`, “No routes were added”.

- **AC28 (R12)** — **not checked** — METHODS vs old `allowed()` is a review diff, not executed here. `methods_table_matches_old_answers` was among the 91 web lib passes (supporting, not a full old-tree git compare).

## Gaps

- This Test host cannot bind AC2, AC12–AC14, AC19–AC21, AC24–AC26, or AC23 attach: unix cfg and/or fake `*.sh` fixtures.
- AC3, AC4, AC6 probe, AC10 leptos/wasm, AC11 full P3a review list, AC28 METHODS git compare: not checked.
- Workspace green is blocked by Windows `dtech-aidlc-web` bin link (LNK1120) even for `--lib`-passable tests when cargo also builds the bin.
- 23 core + 3 CLI + 5 web failures are Windows path/`claude_bin`/CRLF/missing-web-bin issues. Spec R2 promised a working Windows `cargo test` for non-unix tests; several remaining tests still assume unix git remotes or `/opt/claude`.
- AC16 as specified cannot pass while `intents_detail` remains the JSON field name.
- rustfmt is dirty (`cargo fmt --check` 1); not an AC but a plan per-step gate.
- Flaky: none observed (failures reproduced as deterministic Windows/git/link errors).
- Logs under `_testlogs/` are local Test artifacts, not product code.

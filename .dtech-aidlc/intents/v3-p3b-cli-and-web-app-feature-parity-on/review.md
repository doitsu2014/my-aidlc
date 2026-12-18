# Review: v3 P3b: CLI and web app feature parity on one core, PR/CI on board, runner gaps, P3a leftovers (docs/plans/v3-core-app-hub)

## PR
https://github.com/doitsu2014/my-aidlc/pull/20

Human review required: **yes** — touches runner spawn deny rules, GitHub device login and token handling, audit of secrets, CI workflow matrix, and hub `/api` contract (PR/CI fields). Auth, runner process control, and infrastructure.

Branch `feat/v3-p3c` (same tip as `feat/v3-p3b-parity`, commit `d345e6f`). Intent artifacts: `spec.md`, `plan.md`, `test-report.md` under `.dtech-aidlc/intents/v3-p3b-cli-and-web-app-feature-parity-on/`.

## Findings

- **blocker** — workspace / AC27 — `cargo test --workspace` exit 101 on the Test host: `dtech-aidlc-web` bin fails to link (`link.exe` LNK1120 / LNK4003 on `libdtech_aidlc_web.rlib`, unresolved `monitor::run`). Recorded in `test-report.md`.
- **blocker** — AC17 / AC27 — `cargo test -p dtech-aidlc-core` 108 passed, **23 failed** (Windows `claude_bin`, file:// git remotes `hostname contains invalid characters`, spawn path `/opt/claude`, prompt assertions). Spec R2 promised non-unix tests work on Windows.
- **blocker** — AC18 — `cargo test -p dtech-aidlc-web --lib` 91 passed, **5 failed** (`git clone` into `\\?\C:\Users\...\Temp\dtech-http-...` Invalid argument).
- **blocker** — AC10 — `CssStyleDeclaration` absent from `crates/web/Cargo.toml` (count 0, good) but `cargo leptos build --release` and wasm clippy did not run on the Test host (`no such command: leptos`; `wasm32-unknown-unknown` missing).
- **blocker** — AC16 — `rg` for `intents_detail` still matches `crates/web/src/app/board.rs:173`, `board.rs:405`, `monitor/http.rs:2036`, `http.rs:2571`. Spec expected no match; JSON field name remains.
- **major** — AC2, AC12–AC14, AC19–AC21, AC24–AC26, AC23 attach — **not checked** (`#![cfg(unix)]` / fake `*.sh` / web bin). Release cannot claim runner, symlink, device login, CLI parity, or PR attach behavior.
- **major** — AC3, AC4, AC6 16-client probe, AC11 full P3a list, AC28 METHODS vs P3a — **not checked** on this Test run.
- **major** — CLI `tests/hub.rs` (`serve_stderr_and_audit_never_hold_token`, `cli_and_board_decisions_are_equivalent`) fail with `NotFound` (likely missing `dtech-aidlc-web` bin); `intent_flow.rs::mode1_extension_golden` CRLF vs LF.
- **minor** — `cargo fmt --check` exit 1 (not AC27).
- **minor** — commit message on the branch is `temporary` (`d345e6f`); not a slice-per-commit history as in the plan.

No product-code fixes applied in this stage.

## CI status
**pending** (and prior **fail** on Windows for the same SHA)

PR: https://github.com/doitsu2014/my-aidlc/pull/20

- Checks in progress after this PR push: https://github.com/doitsu2014/my-aidlc/actions/runs/50072900754 and https://github.com/doitsu2014/my-aidlc/actions/runs/50072802753
- Earlier completed run on `d345e6f` (push of `feat/v3-p3b-parity`): **build-test (windows-latest) FAILURE** https://github.com/doitsu2014/my-aidlc/actions/runs/50060330002/job/154329149298 ; macos/ubuntu build-test and site jobs SUCCESS on that run.
- GitGuardian: pending.

AC4 requires green `build-test` on windows, macos, and ubuntu for this PR; that is not yet true.

## Release decision
**not-ready** — Test report is not green (workspace link failure, 23 core + 5 web + CLI failures, AC16 `intents_detail`, many unix ACs unchecked); CI on this PR is still pending and the last completed Windows job failed.

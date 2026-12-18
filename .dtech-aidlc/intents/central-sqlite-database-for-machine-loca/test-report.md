# Test report: Central SQLite database for machine-local state

Branch `docs/v4-ui-redesign`, uncommitted working tree. All runs used the isolated `DTECH_AIDLC_HOME` that `.cargo/config.toml` sets for tests, or a `mktemp -d` home for manual commands. The real `~/.dtech-aidlc` was not used. It still holds the old `app.json`, `registry.json` and `token`, so nothing migrated it.

## Commands run

- `cargo fmt --check` — 0
- `cargo build --locked --workspace` — 0
- `cargo test --locked --workspace --no-fail-fast` — 0 (first run: 472 passed, 0 failed, 24 suites)
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — 0
- `cargo test -p dtech-aidlc-web --locked` — 0 (101 + 3 + 10 passed)
- `cargo leptos build --release` — 0
- `cargo test --locked --test central_db`, 20 consecutive runs — 19 runs exit 0, 1 run exit 101 (`concurrent_telemetry_writers`, see Gaps)
- `cargo test --locked --test central_db`, 30 more consecutive runs — 30 runs exit 0
- `cargo test --locked --test central_db concurrent_telemetry_writers` in isolation, 30 runs — 30 runs exit 0
- AC16: `H=$(mktemp -d); CARGO_HOME=… RUSTUP_HOME=… HOME="$H" cargo test --locked --workspace; test ! -e "$H/.dtech-aidlc"`
  - `cargo test` exit 101 on 2 attempts, both because of `github::tests::login_device_parses_code` (the known flake). It failed on every later run, so this is not a one-off.
  - `test ! -e "$H/.dtech-aidlc"` exit 0 on every attempt, and `$H` stayed empty.
  - Re-run with `--no-fail-fast -- --skip login_device_parses_code`: `cargo test` exit 0 (471 passed, 0 failed), `test ! -e` exit 0, `$H` empty.
- `cargo test --locked -p dtech-aidlc-core login_device_parses_code`, 5 runs — 5 failures ("gh did not print a device code"). The same test fails 3 of 3 times on an untouched `git archive HEAD` copy in the scratchpad (own target dir). This confirms it is pre-existing and unrelated to this intent.
- AC17 `grep -nE "last-write-wins|static LOCK|AI_TESTS" crates/core/src/home.rs crates/core/src/runner.rs crates/core/src/runner_loop.rs` — 1 (no output)
- AC20 `grep -nE "Out:\*\* a central telemetry database|no central database" docs/brd/03-monitor.md` — 1 (no output)
- AC20 `grep -l "dtech-aidlc.db" <8 files>` — 0, lists 8 files
- AC20 `CHANGELOG.md` check: Unreleased entry with Upgrade and Rollback bullets (see AC20 below)
- Manual with `DTECH_AIDLC_HOME` and `HOME` set to temp dirs and the debug binary:
  - `install` then `registry --json` — 0
  - symlinked `dtech-aidlc.db` — `registry --json` exit 1
  - invalid `registry.json` — `registry` exit 1
- Targeted: `cargo test --locked -p dtech-aidlc-core add_intent_rolls_back` and `add_intent_rollback_forgets_runner_state`; `spawn::tests::settings_denies`; `cargo test --locked --test runner one_spawn_per_run` — all 0

## Results

- **Workspace test suite (`--no-fail-fast`, first run):** 472 passed, 0 failed, 0 ignored across 24 suites. This includes `tests/central_db.rs` (17), `parity` (15), `mcp` (4), `crates/core` unit tests (177) and `crates/web/tests/serve.rs` (10).
- **Build and lint:** fmt, `cargo build`, workspace clippy with `-D warnings`, and wasm32 hydrate clippy are all clean. `cargo leptos build --release` succeeded.
- **Flaky tests:**
  - `github::tests::login_device_parses_code` passed in the first full run, then failed in every later run. It also fails on untouched HEAD (300 ms timeout; host load average 11-14 on 15 CPUs during the session). It is recorded as a pre-existing flake, not an AC failure.
  - `central_db::concurrent_telemetry_writers` failed once in 80 runs. See Gaps.
- **Product-code defects found:** none. No product code or tests were changed.

## Acceptance criteria check

- **AC1 — pass.**
  - Test `home_path_db_mode_and_no_user_home` passed in every run.
  - Manual: `install` then `registry --json` listed the repo, and `T/dtech-aidlc.db` exists with `mode 600`. `H/.dtech-aidlc` is absent.
- **AC2 — pass.**
  - Test `symlinked_db_is_refused` passed.
  - Manual: exit 1, stderr `dtech-aidlc: <T2>/dtech-aidlc.db: is a symlink; refusing to open it`. The target file still reads `target-bytes`.
- **AC3 — pass.** Test `machine_files_migrate` passed. It covers the 2 roots in order, port 7555, the 3 audit rows newest first, and the three `.migrated` files.
- **AC4 — pass.** Test `hub_files_migrate` passed. It covers `task list`, `runner::view`, `ai` `last_test`, the settings and extensions audits, and `tasks.migrated/`.
- **AC5 — pass.** Test `telemetry_migrates` passed. It covers per-repo event counts, `id` order, token sums computed from the fixture databases, and `telemetry.migrated/`.
- **AC6 — pass.** Test `second_open_imports_nothing` passed. Row counts stay unchanged, and a re-created `registry.json` or `t-0099` is not imported.
- **AC7 — pass.**
  - Test `invalid_registry_and_app_block_and_keep` passed. It covers `registry.json` and `app.json` `{"port":0}`: stderr names the full path, the file is kept, the next command after a fix migrates.
  - Manual: `registry.json` containing `not json` gave exit 1, and the file was untouched and not renamed.
  - Manual: stderr was `…/registry.json: not a JSON object`, and `roots` and `meta.machine_imported` were empty (counts 0, 0).
  - The message text is an own-parse error rather than the literal "not json". That is fine, since the AC only requires the full path.
- **AC8 — pass.** Test `invalid_task_is_reported_and_kept` passed. It covers the valid task listed, the full path on stderr and in the machine audit `migration` row, and the invalid file byte-identical under `tasks.migrated/`.
- **AC9 — pass.** Test `concurrent_register_keeps_all` (8 processes, 20 rounds) passed in 20 of 20 runs in the first batch and 30 of 30 in the second.
- **AC10 — pass.** Test `concurrent_runner_updates_sum` (4 processes × 25, 20 rounds, `spawns == 100`) passed in 20 of 20 runs in the first batch and 30 of 30 in the second.
- **AC11 — pass.** Tests `concurrent_ai_tests_keep_all` and `concurrent_task_ids_unique` (40 ids, `t-0001`..`t-0040`) each passed in 20 of 20 runs in the first batch and 30 of 30 in the second.
- **AC12 — pass with a flaky caveat.**
  - Test `concurrent_telemetry_writers` was run in the full-file batches and in isolation.
  - Full-file runs: it passed in 49 of 50.
  - Isolated runs: it passed in 30 of 30.
  - The 800-row count passed whenever the timing assertion was reached.
  - In the one failure, child 3 reported `{"out":null,"ms":5003}`, over the 5 s limit, with host load average 11-14 and the other tests in the same binary running in parallel.
  - The functional part (800 rows, no lost events) held in every run. The latency bound is not 100 % stable on a loaded host. See Gaps.
- **AC13 — pass.** Test `telemetry_off_writes_nothing` passed. It covers `start` and the hook writing nothing, and `monitor --json` exiting 0.
- **AC14 — pass.**
  - Test `out_of_scope_files_unchanged` (`tests/central_db.rs`) passed. It covers file hashes and paths, no `tasks/` or `runner.json`, `token` mode, and the secret byte search of the db, `-wal` and `-shm`.
  - Test `one_spawn_per_run` (`tests/runner.rs`) passed. It checks the `runs/*.log` and `runner.lock` files and that no `runner.json` is written.
- **AC15 — pass.**
  - `spawn::tests::settings_denies` passed.
  - It asserts `Edit(//h/.dtech-aidlc/dtech-aidlc.db*)` is in `permissions.deny` and no entry contains `runner.json` or `-audit.jsonl`.
- **AC16 — pass, with a caveat on the literal command.**
  - The literal `cargo test --workspace` exits 101 because of the pre-existing flake.
  - With only that one test skipped, `cargo test` exits 0 (471 passed, 0 failed) and `test ! -e "$H/.dtech-aidlc"` exits 0, with `$H` still empty.
  - The "no home write" part holds in all four attempts.
- **AC17 — pass.** The grep exited 1 with no output.
- **AC18 — pass.** Test `removed_root_keeps_rows` passed.
- **AC19 — pass.** Tests `task::tests::add_intent_rolls_back` and `add_intent_rollback_forgets_runner_state` passed. The second asserts `runner::load(&root, "one") == Ok(None)`.
- **AC20 — pass.**
  - The monitor-doc grep returned no output (exit 1).
  - `grep -l "dtech-aidlc.db"` lists all 8 files.
  - `CHANGELOG.md` has an Unreleased entry with an Upgrade bullet naming the `.migrated` renames and a Rollback bullet: "stop every dtech-aidlc process, delete `dtech-aidlc.db*`, rename the `.migrated` files and folders back".
- **AC21 — pass.**
  - `cargo fmt --check` exit 0, workspace clippy exit 0, and the first `cargo test --workspace --no-fail-fast` run exit 0 (472 passed).
  - That run includes `parity` (15), `mcp` (4) and `crates/web/tests/serve.rs` (10).
  - Later full runs fail only on the pre-existing `login_device_parses_code` flake (see Gaps).

## Gaps

- **`github::tests::login_device_parses_code` (pre-existing, not an AC failure).**
  - It passed in the first full run, then failed in every later run (about 10 of 10), in isolation as well. It fails identically on untouched HEAD (3 of 3).
  - It makes a literal `cargo test --workspace` exit 101 on this loaded host, which affects the literal AC16 and AC21 commands.
  - Its failure message is "gh did not print a device code", and it has a 300 ms timeout. This intent's `github.rs` diff does not touch the device-login code.
- **`concurrent_telemetry_writers` flake (AC12).**
  - 1 failure in 80 runs, with a child at 5003 ms against the 5000 ms bound, under host load average 11-14.
  - Product behaviour was correct in every run. Each `record_event` opens the database, and 800 opens run under load. The test bound (not the product) is what is load-sensitive.
  - Suggestion for the build owner: relax the test bound or measure per-event latency.
- **AC7 manual check** covered only `registry.json` containing `not json`. The `app.json` `{"port":0}` case is covered only by the automated test.
- **Not checked manually (covered by passing tests only):** AC3 to AC6, AC8 to AC11, AC13 and AC14.
- **No Windows check.** The mode 0600 and symlink assertions are Unix-only.
- **Rollback procedure not executed end to end.** AC20 only checks that the CHANGELOG documents it.

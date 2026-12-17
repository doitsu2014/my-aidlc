# Plan: v3 P3b: CLI and web app feature parity on one core, PR/CI on board, runner gaps, P3a leftovers (docs/plans/v3-core-app-hub)
From: intent.md (revision `fnv1a64:bf2802a4c634f4a9:13298`), spec.md (approved, revision `fnv1a64:fd28dd5a92ff8dbd:62199`), 2026-12-17. Branch `feat/v3-p3b-parity` (from `main` at `6545502`). No stale artifact existed; this plan is new.

Ground rules for every step:
- Layers: `crates/core` holds rules, views, orchestration and audit. `crates/cli` and `crates/web` (`monitor/http.rs`, `monitor/mod.rs`, `monitor/server.rs`, Leptos `app/`) only parse, call core and map results. No new traits; the test seams stay `spawn::Tools` (fake `gh`/`claude` paths), `Keychain::Fake` and injected `now_ms`.
- Each step ends with `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and the narrowest `cargo test` named in the step. Steps that touch `crates/web` also run `cargo leptos build --release` and the wasm clippy from `.github/workflows/ci.yml`.
- **No commit and no push.** The builder never runs `git commit` or `git push`. All work stays uncommitted in this one working tree, so the combined review revision (the `git diff` from HEAD, including untracked files, plus this plan) covers it. The human or the Deploy stage commits. Evidence goes in the Proof → Evidence subsection of this plan, not in commit messages.
- Every real run uses a temp `DTECH_AIDLC_HOME`/`HOME`, temp hubs, the fake keychain (`DTECH_AIDLC_FAKE_KEYCHAIN`), and `DTECH_AIDLC_CLAUDE`/`DTECH_AIDLC_GH` pointing at the fixtures in `tests/fixtures/`. Never the user's `~/.dtech-aidlc`, hubs, keychain, gh accounts or a real `claude -p`. Only processes the step started are stopped, by PID.
- Test names follow `<unit>_<condition>_<expected>`, except where the spec fixes a name (the spec names win, so AC commands match).

## Steps

Order. All 10 steps run one after another, in spec order, in this one working tree. There are no parallel worktrees and no merges. Step 1 is built and verified (V1, V2) before any other step starts.

Steps 2, 3 and 4 do not depend on each other in logic, but they still run in order here. Step 5 uses step 2's `group_alive` and changes the `serve` signature that step 3 edits. Steps 6 to 10 each use the core functions and setter signatures of the step before.

### Step 1: Edit-only path denies (R1; AC1, AC2; AC3 prepared). Layer: core (`spawn`) plus test fixtures.
1. Test first. Rewrite `spawn::tests::settings_denies` in `crates/core/src/spawn.rs` (today at about line 269):
   - for each stage, no rule starts with `Write(`, and every rule matches `^(Bash|Read|Edit)\(`;
   - each of the nine hub paths is present as `Edit(//w/hub/.dtech-aidlc/<f>)`;
   - Plan and Design hold exactly one `/w/clones/a` rule (`Edit(//w/clones/a/**)`), Build and Deploy hold none;
   - the six gate commands, `Bash(dtech-aidlc token:*)`, `Bash(gh pr merge:*)` and both token `Read` rules are present;
   - the `allow` list still holds `Write`.
   Run it and see it fail on the current code.
2. Change `settings_json` (line 102): `for tool in ["Edit", "Write"]` becomes `Edit` only. Add a comment that says why: Claude Code matches file-permission denies only on `Edit(path)`, and `Edit` covers every file-editing tool. A `Write(path)` rule is rejected with "is not matched by file permission checks".
3. Make the fake strict. In `tests/fixtures/fake-claude.sh`, after the `--settings` copy loop and before the mode is read: for each `--settings` file, `grep -o '"Write([^"]*)' file`. For each match, print `Permission deny rule (runs/settings.json): <rule> is not matched by file permission checks — only Edit(path) rules are. Use Edit(…) instead (Edit rules cover all file-editing tools)` to stderr, then `exit 1`. A bare `"Write"` (the AI Test deny list in `runner_loop::ai_test_inner`) does not match, so AI Test stays as it is.
4. In `tests/runner.rs`, add two tests:
   - `fake_claude_rejects_write_denies`: write the fake into a temp dir, write a settings file whose deny list is `["Write(//x)"]`, and run `sh <fake> --settings <file> -p x`. Assert exit 1 and that stderr holds `is not matched by file permission checks`.
   - `plan_completes_with_edit_only_denies`: reuse `flow_fixture`, `flow_tools` and the `artifacts/` setup that `delegated_flow_to_done` uses. Start one hub intent at Plan, set the fake to `happy`, and set `fake.mode.design` to `exit1`, so that only Plan does work. `tick_until_exit` once. Assert:
     - `intent.md` exists;
     - Plan's state is `ready` or `approved`;
     - `calls/1/settings.json` holds no `Write(`;
     - no file under `intents/<id>/runs/` holds `is not matched by file permission checks` (the existing `holds` helper).
5. Verify (spec §9 V1, V2):
   - `cargo test -p dtech-aidlc-core spawn::tests::settings_denies`
   - `cargo test -p dtech-aidlc --test runner`: the whole file, so that `delegated_flow_to_done` and the others also pass under the strict fake.
   Record the results in Proof → Evidence (E1). No commit.
6. Write the V3 procedure (spec §9, steps 1 to 3) into the test-report notes for the human, unchanged. AC3 is manual and done by the human at Test.

Test proves: the generated settings carry no `Write(path)` deny; a runner session under a strict `claude` (rejecting `Write(` like the real one) completes Plan.

### Step 2: CI platforms (R2; AC4, AC5). Layer: core (`runner_loop`, `keychain`, `github`, unix-only test gates), cli/web tests (cfg gates).
1. **Linux `kill_group`, test first.**

   Finding, reproduced in pass 1 in an `ubuntu:24.04` container (procps-ng 4.0.4):
   - `kill(-pgid, 0)` succeeds while every member of the group is a zombie.
   - `sh -c 'sleep 30'` under dash does not exec, so the group is `sh` (leader) plus `sleep`. After TERM, the leader is a zombie until `try_wait`, and the orphaned `sleep` is a zombie until its reaper reaps it. When the reaper does not reap, `kill -0 -pgid` stays true forever (seen with PID 1 not reaping).
   - So both `kill_group`'s probe (line 39, `signal("-0")`) and the test's raw `kill -0` (line 589) count zombies as alive.
   - `tests/runner.rs::group_alive` already ignores state `Z` for this reason.

   Steps:
   - a. Reproduce red. Run:
     `docker run --rm -v <repo>:/src -w /src -e CARGO_TARGET_DIR=/tmp/t rust:1.100 cargo test -p dtech-aidlc-core wait_probe_kills_on_error`
     Here `cargo` is PID 1 and does not reap orphans, which makes the bug deterministic.
     - `ps` assumption: the fix and the tests call `ps -A -o pgid=,stat=`. procps-ng (Debian/Ubuntu `rust` images, GitHub's ubuntu runners) and BSD `ps` (macOS) support it. busybox `ps` (Alpine images) does not, so use a Debian-based `rust:1.100` image, not `-alpine`. If the image has no `ps`, run `apt-get install -y procps` first.
     - Record the red output in Proof → Evidence (E2, AC4 evidence) and later in the test report.
   - b. Add `pub fn group_alive(pgid: u32) -> bool` to `runner_loop`. It returns true while `ps -A -o pgid=,stat=` (with `LC_ALL=C`) lists a member of `pgid` whose state does not start with `Z`. In `kill_group`, replace the `signal("-0")` probe with `!group_alive(pid)`. Comment the reason: a zombie is not alive, and Linux `kill -0` counts it.
   - c. Change the test `wait_probe_kills_on_error` to assert `!group_alive(pgid)`. This is the same shared helper, so the test is not weakened: a live member still fails it.
   - d. Delete the private copy in `tests/runner.rs` and use `runner_loop::group_alive`.
   - e. Re-run the container command and see it green. Also run `cargo test -p dtech-aidlc-core runner_loop` and `cargo test -p dtech-aidlc --test runner timeout_kills_group` on macOS.
   - If the container shows a different root cause, fix that cause in `kill_group`, record the finding here (a plan update in the same working tree, which then needs acceptance again), and do not weaken the test.
2. **Windows compile.**
   - `keychain.rs`:
     - `on_path` gets `#[cfg(unix)]`. A `#[cfg(not(unix))] fn on_path(..) -> bool { false }` replaces it on other platforms. It is called only for `secret-tool` on Linux, so this gives the same result as the spec's `.exe` lookup, with less code.
     - `from_env`: on `not(unix)`, after the debug-only fake check, it returns `Missing("no OS keychain on this platform: use the machine AI profile and GitHub method A")`.
     - The `Fake` backend's `DirBuilderExt`/`OpenOptionsExt` `.mode()` calls go under `#[cfg(unix)]`, with plain `create_dir_all`/`write` as the non-unix branch.
     - The unix-permission tests (lines 194 to 227) get `#[cfg(unix)]`.
     - Add a `#[cfg(not(unix))]` test `from_env_without_fake_is_missing` (AC5).
   - `github.rs:383` `login_device`: `process_group(0)` goes under `#[cfg(unix)]`. Step 7 adds the `detach` flag here.
   - `home.rs:106,241`: the `.mode()` calls go under `#[cfg(unix)]`, with a plain fallback. The test at 462 gets `#[cfg(unix)]`.
   - Gate the remaining hits, listed with `rg -n 'os::unix|\.mode\(' crates tests --glob '*.rs'` (pass-1 list: `ai.rs` 492, 554 and 577; `session_usage.rs` 810; `github.rs` 430; `spawn.rs` 308; `extension.rs` 679 and 761; `worktree.rs` 294 and 303; `http.rs` 2612, 2693, 3208, 3599 and 3609):
     - a production use gets an item-level `#[cfg(unix)]`;
     - a test that uses shell fixtures, symlinks, permissions or process groups gets `#[cfg(unix)]` on the test function;
     - in `http.rs`, the shared `fake gh` and `fake claude` builders and every test that uses them get `#[cfg(unix)]`.
   - Integration files that are all unix get `#![cfg(unix)]` at the top: `tests/admin.rs`, the new `tests/parity.rs`, and `crates/web/tests/serve.rs` if it uses `sh` or signals (decided when step 5 adds its tests). `tests/runner.rs` already has it. Other files keep per-test gates.
   - `crates/web/src/monitor/mod.rs`, `http.rs`: every `runner_loop` use stays behind `#[cfg(unix)]`. `start_runner(not unix)` already prints "runner: not supported on this platform".
   - Local check, best effort: if `x86_64-w64-mingw32-gcc` can be installed, run `rustup target add x86_64-pc-windows-gnu && cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`. Pass 1 found no mingw toolchain on this machine. The binding proof is the CI Windows leg (AC4).
3. Run `cargo test --workspace` on macOS (nothing lost by the gates) and `rg -n 'os::unix' crates --glob '*.rs'`. Each hit must sit under a `cfg(unix)` item or module. The list goes in Proof → Evidence (E3, AC5 review list).

Test proves: the group probe ignores zombies, so a killed group reads dead on Linux (red before the fix, in the container); core builds without `std::os::unix` on non-unix, and the keychain there is `Missing`.

### Step 3: P3a findings (R3; AC6 to AC11). Layer: web adapter (`server.rs`, `build.rs`, `app/format.rs`, `Cargo.toml`), CI.
1. `crates/web/src/app/format.rs` `compact`: the `< 1e3` arm becomes `format!("{}", n.round() + 0.0)`, with a comment: `+ 0.0` turns `-0` into `0`. Test first: `compact_negative_zero_prints_zero`, asserting `compact(-0.0)=="0"`, `compact(0.0)=="0"`, `compact(-0.4)=="0"` and `compact(-1500.0)=="-1.5K"` (AC9).
2. New `crates/web/site_check.rs` with `fn site_complete(names: &[String]) -> bool`. It is true when at least one `.js`, one `.wasm` and one `.css` name is present. `build.rs` brings it in with `include!("site_check.rs")`. When the site is not complete, `build.rs` embeds nothing (writes an empty `SITE`, sets no `site_embedded` cfg) and warns `site incomplete: run cargo leptos build --release`. `src/lib.rs` brings it into a `#[cfg(test)] mod site_check_tests { include!("../site_check.rs"); ... }` with the test `site_complete` and the four cases from AC8.
3. `crates/web/Cargo.toml`: remove `"CssStyleDeclaration"` from the web-sys features (AC10). Run `cargo leptos build --release` and the wasm clippy.
4. `server.rs` write stall (AC6):
   - Add `WriteStall<S>`, about 40 lines. It wraps the stream and implements `AsyncRead` (pass-through) and `AsyncWrite`. A `tokio::time::Sleep` is armed when `poll_write` or `poll_flush` first returns `Pending` and cleared on progress. When the sleep fires, the call returns `io::ErrorKind::TimedOut`.
   - Add `const WRITE_STALL: Duration = Duration::from_secs(1)`.
   - Wrap the accepted `TcpStream` before `TokioIo::new`.
   - Unit test `write_stall_times_out_unread`: `tokio::io::duplex(64)` with the reader held and never read. A 4 KiB `write_all` through `WriteStall` fails with `TimedOut` within 2 s.
   - A second test, `write_stall_slow_handler_not_timed`, shows that a writer that only waits (no pending write) is not cut. Long handlers (AI Test, `gh`) are not affected.
5. `server.rs` busy path (AC7):
   - `const BUSY_WRITERS: usize = 16` and a second `Semaphore`. Past that bound, an over-cap connection is dropped at once.
   - `write_busy` reads and discards up to `MAX_HEAD` bytes, or until `\r\n\r\n`, inside the 1 s budget, then writes the 503 with the security headers (`secure()`).
   - A `#[cfg(test)] static BUSY_PEAK: AtomicUsize` records the highest number of concurrent busy tasks.
   - Test `busy_writers_bounded`: 16 held connections, then 40 over-cap connections that each send a full request. Every reply received is `503` with the security headers, and `BUSY_PEAK <= BUSY_WRITERS`.
6. CI checksums (`.github/workflows/ci.yml`, `site` job): try to pre-fetch the pinned Tailwind, `wasm-bindgen-cli` and `wasm-opt` binaries with `curl` plus `sha256sum -c` (pinned hashes in the workflow), and point cargo-leptos 0.3.13 at them through the env/config it reads.
   - If cargo-leptos 0.3.13 has no supported way to use pre-fetched binaries, leave the workflow as it is and record the reason. This finding then goes to the user for acceptance (AC11).
   - `cargo install --locked` already verifies crate checksums.
7. Proposed for acceptance, with no code change:
   - the hyper-written empty 400/431 responses without security headers (note in CHANGELOG and the P3a R3 note);
   - the Trusted Types workaround (`app/mod.rs:19-26`), mitigated by `app_sources_are_csp_safe`, `site_js_has_no_html_sinks` and the Leptos pin;
   - the AC12/AC13 manual leftovers, which are out of scope.

   Each of the nine P3a findings gets a line in the test report (AC11).
8. Run `cargo test -p dtech-aidlc-web` and `cargo leptos build --release`.

Test proves: a stalled reader frees its slot after 1 s; over-cap clients get a drained, headered 503 with bounded tasks; a partial `pkg/` is not embedded; `-0` prints `0`.

### Step 4: Symlink guard in `save_hub` (R4; AC12). Layer: core (`extension`).
1. Test first: `extension::tests::save_hub_refuses_symlinked_dirs` (`#[cfg(unix)]`). It loops over the kinds `agent` and `template` (dirs `agents` and `templates`) and two cases:
   - (a) a symlink to an existing directory outside the hub;
   - (b) a symlink to a missing path outside the hub.

   It calls `save_hub(hub, kind, name, valid_content, None, false)`: a real write with `dry_run = false` (reviewer note 5), because the guard protects the write. Assert:
   - `Err((409, "extension_unsafe", errs))` with `errs[0]` starting `extension dir is a symlink:`;
   - the outside directory holds no new file, and in case (b) the target path still does not exist;
   - `.dtech-aidlc/extensions-audit.jsonl` is not created and gets no line.

   A third case: `.dtech-aidlc` itself as a symlink. Run the test and see it red: case (b) is a 500 today.
2. Add the guard in `save_hub` after the `if dry_run { return … }` and before `dot.canonicalize()` and `create_dir_all`. For `rel` in [`.dtech-aidlc`, `.dtech-aidlc/<agents|templates>`], `std::fs::symlink_metadata(hub.join(rel))` that `is_ok_and(|m| m.file_type().is_symlink())` returns `unsafe_(format!("extension dir is a symlink: {rel}"))`. The canonical `starts_with` check and the target-symlink check stay after it, as defence in depth. Update the doc comment.
3. Run `cargo test -p dtech-aidlc-core extension` and the web `extension` route tests (`cargo test -p dtech-aidlc-web extension`). The existing symlink test at `http.rs:3599` must still map to 409.

Test proves: a symlinked or dangling `agents`/`templates`/`.dtech-aidlc` dir refuses a real hub write before any directory or file is created.

### Step 5: `--no-run` and stop kills sessions (R5; AC13, AC14). Layer: core (`runner_loop`), web adapter (`main.rs`, `monitor/mod.rs`, `server.rs`, `Cargo.toml`). After steps 2 and 3.
1. Core:
   - `runner_loop::run_until(hub, home, tools, env, lock: HubLock, stop: &AtomicBool)`: `recover` once, then `tick` every second while `!stop.load()`, then `self.shutdown()`.
   - `run_forever` becomes `run_until` with a stop flag that never sets, and keeps its `-> !` contract with a final `loop {}` sleep. `hub run` keeps calling it.
   - `Runner::shutdown(&mut self)` drains `children`. For each one: `kill_group(pid, Some(child))`, then `set(id, …)` to `blocked` with reason `stopped: dtech-aidlc-web exited`, through the existing `runner::update` path.
   - A `ponytail:` comment records the ceiling: sessions are stopped one after another, up to 5 s each; signal them all first if `max_parallel` grows.
   - Core test `runner_shutdown_kills_and_blocks`: a `Runner` over a temp hub with one queued intent, a fake `claude` in `sleep` mode, `tick` until it spawns, then `shutdown()`. Assert `!group_alive(pid)` and that the run is `blocked` with that reason. It lives in `tests/runner.rs`, where the fake fixture exists.
2. `crates/web/src/main.rs`: rewrite the parser. `args.chunks(2)` cannot take the valueless `--no-run` (reviewer note 6). The new parser is an iterator loop:
   - `--port <v>` and `--hub <v>` take the next arg;
   - `--no-run` sets a bool;
   - each flag may appear at most once, and a missing value or an unknown arg is `usage_error()` (exit 2).
   - `USAGE` adds `[--no-run]` with "serve the board without running queued intents".
   - Call `monitor::run(port, hub, no_run)`.
   - Unit tests on a small pure `parse(args) -> Result<Opts, ()>`: `parse_no_run_without_value`, `parse_duplicate_flag_is_usage`, `parse_flag_missing_value_is_usage`.
3. `crates/web/Cargo.toml`: add `"signal"` to the tokio features.
4. `monitor/mod.rs`:
   - `start_runner(…, no_run) -> Option<RunnerHandle { stop: Arc<AtomicBool>, thread: JoinHandle<()> }>`. With `no_run` it prints `runner: not started (--no-run)` and takes no lock, runs no recover and spawns nothing.
   - `run` builds `shutdown = async { select!(ctrl_c(), sigterm) }`, with SIGTERM only on unix (`tokio::signal::unix::signal(SignalKind::terminate())`).
   - `server::serve(listener, ctx, shutdown) -> ()` runs `tokio::select!` between the accept loop and `shutdown`.
   - After it returns: set `stop`, then `spawn_blocking(join)` and await it, print `monitor: stopped`, and return `Ok(0)`.
5. `crates/web/tests/serve.rs` (`#[cfg(unix)]` tests; the fixture writes `fake-claude.sh` with a temp `__DIR__` and sets `DTECH_AIDLC_CLAUDE`):
   - `no_run_spawns_nothing` (AC13): temp home, a hub with one queued intent, `dtech-aidlc-web --no-run --port <free>`. Wait for the startup line, hold 3 s, then stop it. Assert `__DIR__/calls` does not exist, `runner.json` is still `queued`, and stderr holds `runner: not started (--no-run)`.
   - `stop_kills_sessions_term` and `stop_kills_sessions_int` (AC14): the fake in `sleep` mode, runner on. Wait until `runner.json` holds a pid, then send `kill -TERM <serve pid>` (or `-INT`). Assert:
     - exit 0 within 10 s;
     - `runner_loop::group_alive(session_pid)` is false (it parses `ps -A -o pgid=,stat=`);
     - `runner.json` is `blocked` with `stopped: dtech-aidlc-web exited`.
6. BRD 08 gets the `hub run` Ctrl-C ceiling as a known gap (in step 10).
7. Run `cargo test -p dtech-aidlc-web --test serve`, `cargo test -p dtech-aidlc --test runner` and `cargo leptos build --release`.

Test proves: `--no-run` spawns nothing; SIGTERM or SIGINT on `serve` kills every session group and marks the runs blocked.

### Step 6: Audit in core (R6; AC15, part of AC16). Layer: core (new `audit`, all setters), both adapters change their call sites.
1. New `crates/core/src/audit.rs`:
   - `#[derive(Clone, Copy)] pub enum Via { Cli, Board }`, with `as_str()` giving `"cli"`/`"board"`.
   - `pub enum Scope<'a> { Hub(&'a Path), Machine(&'a Path) }`.
   - `pub type Change = (String, Value, Value)`, moved from `hub.rs`; `hub::Change` and `repos::Change` become `pub use crate::audit::Change`.
   - `pub fn record(scope, group, changes: &[Change], via)` appends `{group,key,old,new,actor:"local",via,at}` per change: to `<hub>/.dtech-aidlc/settings-audit.jsonl` for `Hub`, and to `<home>/settings-audit.jsonl` for `Machine`. On an append error it prints `audit: append failed for <group>` to stderr, with no values, and returns `()`.

   Add `pub mod audit;` to `lib.rs` and delete `hub::audit`.
2. Add a trailing `via: Via` to each setter, each recording its own changes only when the change list is not empty:
   - `hub::set_general`, `hub::set_workflow`;
   - `repos::add_hub`, `edit_hub`, `delete_hub`: these record the `(name, old, new)` change only when `old != new`, the logic moved from `put_repos`;
   - `ai::set_active`, `upsert_profile`, `delete_profile`, `set_key`, `remove_key`;
   - `github::set_method`, `set_token`, `remove_token`;
   - `config::set`: group `agents`, key `<agent>.model`, only when `config::hub_mode(root)`;
   - `extension::save_hub`: its line gains `"via"`;
   - machine scope: `home::remove_missing` (group `registry`), `home::set_port` (`access`/`port`), `home::rotate_token` (`access`/`token`, new value `"token rotated"`).

   Return types stay the same.
3. Adapters:
   - In `http.rs`, delete `audited()` and the audit call in `hub_write`, and pass `Via::Board` everywhere. `put_access` rotate no longer writes to the hub file.
   - In `crates/cli/src/admin.rs`, delete the three `for … hub::audit` loops and pass `Via::Cli`. `token rotate` passes `Via::Cli`.
   - In `crates/cli/src/main.rs`, `config model <agent> <model>` passes `Via::Cli`.
   - Fix the existing tests' call sites.
4. Test `audit::tests::every_setter_audits_once`. It uses a temp hub and home, `Keychain::Fake`, and the fake gh. The fake gh helper is the existing test helper `fake` in `github.rs` tests (about line 435), renamed to `fake_gh` and moved, unchanged in behaviour, to a `#[cfg(test)] pub(crate) fn fake_gh(name)` in `github.rs`, so the `audit`, `device_login`, `repos` and `pr_status` tests share it. It calls each setter once with a real change and `Via::Cli`, then asserts exactly one new line per change with the right `group`/`key`, `actor:"local"` and `via:"cli"`, in the right file:
   - hub file: general, workflow, repos add/edit/delete, AI active/upsert/delete/set-key/remove-key, GitHub method/token/remove-token, config model;
   - `extensions-audit.jsonl`: extensions save;
   - home file: registry remove, port, token rotate.

   Also assert:
   - a repeated no-op write adds no line;
   - no audit file contains `sk-test-SECRET-5678`, `github_pat_TEST_SECRET_9877` or the board token;
   - `record` with an unwritable path returns normally.

   Steps 7 and 8 extend the same test with repos check, GitHub switch/logout and device-login done, when those functions exist.
5. Run `cargo test -p dtech-aidlc-core`, `cargo test -p dtech-aidlc-web` (the settings route tests still see their audit lines, now with `via:"board"`), and `cargo test -p dtech-aidlc --test admin`.

Test proves: every setting write audits itself in core, one line per change, with `via`, and no secret.

### Step 7: Views, Check access and device login in core (R7, R8; AC16, AC17, AC18, AC19). Layer: core (`task`, `runner`, `intent`, `ai`, `github`, `repos`, new `device_login`), web adapter gets thin.
1. Move each item into core, keeping the JSON the same. Each move comes with its core test (AC17); the existing route test in `http.rs` stays as the contract guard (AC18).

   | Core function | Moved from (`http.rs`) | Core test |
   |---|---|---|
   | `runner::view(hub, id) -> Value` | `runner_view` (769) | `runner_view_unmanaged_is_null` |
   | `task::detail(hub, id) -> Result<Value, task::Error>` | `get_hub` tasks arm (680-703) plus `intents_detail` | `task_detail_rows_and_unreadable`: an intent row has stage, status, repos and runner; a broken `state.json` gives `"status":"unreadable"` |
   | `intent::detail(hub, id) -> Result<Value, String>` | `get_hub` intents arm (704-730) | `intent_detail_repos_have_null_pr`: rows hold `policy, revision, extensions, ext_stale`, and `repos[]` has `pr`/`ci`/`pr_error` null |
   | `ai::view(hub, home, base_env, kc) -> Result<Value, String>` | `get_ai` (787) | `ai_view_masks_and_warns`: key `****5678`; `warn_machine_unverified` true without an all-ok test, false after one |
   | `ai::agents_view(hub) -> Result<Value, String>` | `get_agents` (888) | `agents_view_inherit_resolves` |
   | `github::machine_env(home, base_env)`, `github::hub_env(hub, home, base_env, kc) -> Result<Vec<(String,String)>, String>` | `machine_env`, `gh_env` (905-917); they read the board token through `home::token` to scrub it | `hub_env_scrubs_board_token` |
   | `github::view(hub, home, base_env, kc, gh) -> Value` | `get_github` (953) | `github_view_warns_at_seven_days`: `b.warn` true at 7 days, false at 8 (injected `now_ms` through the existing `expires_in_days`) |
   | `pub fn github::valid_login` | the inline closure in `put_github` (1026); the core fn is made `pub` | `valid_login_table`: `""`, `a b` and 40 characters are rejected; `bob-1` is accepted |
   | `github::switch_account(hub, gh, env, login, via)`, `github::logout_account(hub: Option<&Path>, gh, env, login, via)` | `put_github` switch and logout, `admin.rs` logout | `switch_account_audits`, `switch_account_invalid_login_400` |
   | `github::test(hub, home, base_env, kc, gh, pasted: Option<&str>) -> Result<TokenInfo, (u16, String)>` | `post_github_test` (972) | `github_test_saves_check_only_for_saved_token` |
   | `repos::check(hub, home, base_env, kc, gh, name, via) -> Result<Vec<Change>, (u16, String)>` | `post_repos_check` (920) | `repos_check_push_and_no_token`: `acme/a` gives `push` with branch `main` and one audit line; method B with no token gives `(409, "no_token")` and `gh.log` does not exist. The spec writes `"no token"` in AC17 and `409 no_token` in §R7; keep the code that `post_repos_check` returns today, which the route test pins. |

   **How `repos::check` carries the code and the message.** Today `post_repos_check` answers `err_msg(409, "no_token", &e)` and `err_msg(502, "gh_failed", &e)`: a code plus a message text. The core error stays the spec's `(u16, String)`:
   - the `String` is the message text (the `auth_env` error, or gh's first line);
   - each status maps to exactly one code (404 → `no_repo`, 409 → `no_token`, 502 → `gh_failed`, 503 → `settings_unavailable`), so `http.rs` rebuilds the same `err_msg(status, code, &message)` from the status;
   - the CLI prints the message.

   The `/api` body is therefore unchanged. The AC18 contract guard (the existing `post_repos_check` route tests, kept as they are) proves that.

2. New `crates/core/src/device_login.rs`:
   - It holds `Flow`, `LOGIN`, `LOGIN_GEN`, `LOGIN_STARTING`, `Starting`, `login_waiter` and `login_view`, moved from `http.rs:1047-1200` with the same rules.
   - Public API, as spec §R8: `View`, `State` (serialised lower-case), `StartError { Running{code,url}, Cancelled, Gh(String) }`, `start(gh, env, detach)`, `poll(hub: Option<&Path>, gh, env, via)` (one `account` audit after the first `Done`), `cancel()`.
   - Timeout: `fn timeout() -> Duration` returns 3 s under `cfg!(test)`; else, in `cfg!(debug_assertions)`, `DTECH_AIDLC_LOGIN_TIMEOUT_MS` when it parses; else 900 s.
   - `github::login_device(bin, env, detach: bool)` calls `process_group(0)` only when `detach` is set (unix).
   - Core tests, serialised with one `static TEST: Mutex<()>`, using the fake gh (`gh.login.exit`, `gh.login.delay`); each also asserts that the fake gh pid (step 7.4) is gone where a kill is expected:
     - `device_login_success_audits_once`
     - `device_login_gh_failure_is_error`
     - `device_login_timeout_kills_gh`
     - `device_login_cancel_reaps`
     - `device_login_second_start_is_running`
3. `http.rs`:
   - Handlers call these functions and keep only `keys`/`shape` checks and the status-to-`Response` mapping.
   - `post_login` maps `StartError::Running` to 409 `sign_in_running` with code and url, `Cancelled` to 409 `sign_in_cancelled`, and `Gh` to 502 `gh_failed`.
   - `get_login` calls `poll(.., Via::Board)`, and `delete_login` calls `cancel()`.
   - The `github_device_login_flow` route test keeps its done and cancel legs. Its timeout leg (line 3188, which relied on the web crate's `cfg!(test)` 3 s) moves to `device_login_timeout_kills_gh` in core, because the timeout logic moved there. `login_lock_not_held_across_gh` and `login_delete_cancels_start` move to core as well, or stay as route tests if they pass unchanged.
4. `tests/fixtures/fake-gh.sh`: in the `auth login --web` case, write `echo $$ > "__DIR__/gh.login.pid"`, so tests can check that no fake gh is left.
5. Check (AC16): `rg -n 'fn audited|hub::audit|struct Flow|static LOGIN|fn runner_view|intents_detail|fn login_waiter' crates/web/src crates/cli/src` finds nothing.
6. Run `cargo test -p dtech-aidlc-core` and `cargo test -p dtech-aidlc-web` (all `/api` tests pass unchanged; AC18).

Test proves: each composite view and orchestration has one core function with its own test, and the `/api` answers did not change.

### Step 8: CLI parity commands and the parity table (R9, R10; AC20, AC21, AC22). Layer: cli adapter (`main.rs`, new `settings.rs`, `admin.rs`), core (new `parity`), web (`METHODS`).
1. Core `crates/core/src/parity.rs`:
   - `pub struct Row { pub method: &'static str, pub route: &'static str, pub body: &'static str, pub cli: &'static str, pub core_fn: &'static str }`.
   - **Normalisation rule (reviewer note 3).** The `{add}`/`{edit}` annotations of Design §4 are not route text. They go in the separate `body` field (`""` when the route has no body variant), so `route` holds only the path pattern, with `*` for an id segment.
   - Rows that name two routes or two CLI forms in §4 are split into one row each. `GET /api/extensions` and `/api/extensions/*/*` become two rows. `approve` and `reject` become two rows. `port <n>` and `port default` become one row, `port`.
   - `cli` is the command prefix that `help` must contain: the command words, without placeholders or optional flags (for example `settings workflow`, `repos add`, `github login --device`, `intent retry`). Use `none` for the repo-layer PUT.
   - `pub const ROWS: &[Row]` holds every §4 row.
   - `pub fn missing(routes: &[(&str, &str)], rows: &[Row]) -> Vec<String>`: for each `(route, allow)`, split `allow` on `", "`. Each method other than GET with no row of the same method and route gives `"<METHOD> <route>"`.
   - Core unit test `parity_missing_reports_gap`: a synthetic list with an extra `("/api/x", "PUT")` returns `["PUT /api/x"]`.
   - This is the spec's `Row { method, route, cli, core_fn }` plus `body`. The field is added only to keep the annotation out of `route`, as the reviewer asked.
2. Web: in `http.rs`, `allowed()` (line 331) becomes a lookup in `const METHODS: &[(&str, &str)]`. The route patterns are the same as today's match arms, with the alternations spelled out one per entry (`/api/extensions/hub/*/*` and `/api/extensions/repo/*/*` are separate). An unknown path still gives `"GET"`.
   - Test `methods_table_matches_old_answers`: every pattern answers what the old `match` did, checked over the full list of concrete paths that the old arms matched (AC28).
   - Test `parity_no_missing_write_route` (filter `parity`): `missing(METHODS, ROWS)` is empty (AC22).
3. CLI `crates/cli/src/main.rs`:
   - `Args::parse` gets the value flags `--github`, `--path`, `--default-branch`, `--gates`, `--max-parallel`, `--stage-timeout` and the bool flag `--dry-run`.
   - `settings`, `repos <add|edit|delete|check>`, `extensions`, `intent`, `registry` and `port` go to `settings::run(&Args) -> Result<Value, settings::Fail>`, where `enum Fail { Usage(String), Refused(String) }`. `main` maps `Usage` to exit 2 and `Refused` to exit 1, and keeps `--json` as pretty JSON. Bare `repos` (the list) stays as it is.
   - `HELP` lists every new command under a "Hub settings" heading.
4. New `crates/cli/src/settings.rs`, one function per command. Each resolves the hub with `home::active_hub(roots, --hub)`, as `admin::hub_ctx` does, calls the §4 core function with `Via::Cli`, and returns the `Value`:
   - `settings general [--name] [--description]` and `settings workflow [--gates s=p,...] [--max-parallel n] [--stage-timeout d]`: with no flags, they print the current value; partial flags merge with the current value.
   - `repos add <name> --github <o/r> [--description] [--path] [--default-branch]`, `repos edit <name> [same flags]` (merged with the current repo), `repos delete <name>`, `repos check <name>`.
   - `extensions list`, `extensions show <kind> <name>`, `extensions save <kind> <name> --revision <r|none> [--dry-run]`: content comes from stdin, limited to `extension::CONTENT_MAX` (over the limit is `Fail::Usage`).
   - `intent retry <id>` and `intent run <id>` call `runner::retry`/`runner::run` with `util::now_ms()`.
   - `registry` (`home::roots`) and `registry remove <name>`.
   - `port` (`home::saved_port`), `port <n>` (`monitor::parse_port`'s rule, copied into core as `home::parse_port` if the CLI needs it; the web keeps calling it) and `port default`.
5. `crates/cli/src/admin.rs`:
   - `github switch <login>` and `github test [--stdin]` call the step 7 core functions.
   - `github login --device [--hub] [--json]`, as spec §3 answer 2:
     - `device_login::start(gh, machine_env, detach = false)`;
     - print the code and URL, then `Waiting for GitHub (press Enter to cancel)`;
     - a thread reads one stdin line; a non-empty read (n > 0) sends cancel, and EOF does nothing;
     - `poll(.., Via::Cli)` every 1 s, and exit with `signed in as <login>` (0), `expired` (1), `cancelled` (1) or the gh message (1);
     - `--json` prints only the final view.
   - `ai profile set <name>` (one JSON object on stdin) and `ai profile delete <name>`.
   - `ai status` and `github status` print `ai::view`/`github::view` (`--json` prints the raw view). The text keeps today's lines and adds the warnings.
   - `config model` in a hub prints `ai::agents_view`.
   - `USAGE` lists each new command.
6. `tests/parity.rs` (new, `#![cfg(unix)]`, registered in `crates/cli/Cargo.toml` as `[[test]] name = "parity"`). It uses `common::cli` with a temp `DTECH_AIDLC_HOME`, a temp hub, `DTECH_AIDLC_GH` set to the fake gh and `DTECH_AIDLC_FAKE_KEYCHAIN`. One test per command (AC21), each asserting the exit code (0, 1 on a core refusal, 2 on bad usage), the `--json` keys and the file state:
   - `settings_general_sets_name`, `settings_workflow_merges_partial`: `config.json`;
   - `repos_add_edit_delete`: `repos.json`;
   - `repos_check_push`: `repos.json` access;
   - `ai_profile_set_and_delete`: `config.json` `ai`;
   - `github_switch_changes_active`, `github_test_stdin_token`;
   - `extensions_list_show_save`: the hub extension file, plus `--dry-run` writing nothing;
   - `intent_retry_and_run`: `runner.json`;
   - `registry_remove_missing_root`: `registry.json`;
   - `port_set_and_default`: `app.json`;
   - `help_lists_parity_rows`: every `parity::ROWS[i].cli` other than `none` appears in `dtech-aidlc help` stdout (AC22);
   - `github_login_device` (AC20), with legs (a) success, (b) `DTECH_AIDLC_LOGIN_TIMEOUT_MS=1500` plus `gh.login.delay` 5 giving `expired`, (c) a newline on stdin after the code line giving `cancelled`, and `--json`. Each leg asserts that the pid in `gh.login.pid` is gone (`kill -0` fails, and no `ps` entry that is not a zombie).

   The child is spawned with piped stdin; `common::cli` is extended with a stdin variant if it has none.
7. Run `cargo test -p dtech-aidlc --test parity`, `cargo test -p dtech-aidlc-web parity`, `cargo test -p dtech-aidlc-core parity` and the full `cargo test -p dtech-aidlc`.

Test proves: the CLI can do each web write through the same core function; a web write route with no parity row, or a row whose CLI command is missing from help, fails a test.

### Step 9: PR and CI per repo (R11; AC23 to AC26). Layer: core (new `pr_status`, `github`), web adapter (`http.rs` `get_hub`), Leptos `app/board.rs`, CLI `status`.
1. `github.rs`:
   - `ALLOWED` gains `("pr", "list")` only, and the module doc says "read-only `pr list`; the hub never merges".
   - Add `pub(crate) fn gh_limited(bin, env, args, limit: Duration)` over the private `run` (reviewer note 2). `gh` stays the 30 s wrapper.
   - Rewrite the test `allowed_has_no_pr` as `allowed_pr_is_list_only`: the only `pr` entry is `("pr","list")`, and `gh pr merge 1` is still refused (`refuses_outside_allowlist` stays).
2. New `crates/core/src/pr_status.rs`:
   - `Ci` (serialised lower-case) and `classify(rollup: &[Value]) -> Ci`, with the rules of spec §R11.
   - `attach(detail, hub, gh, env: Result<&[(String,String)], &str>, max_age)`:
     - for each `detail["repos"][i]`, find the hub repo's slug through `repos::load_hub`; if none, `pr_error = "repo not in hub"`;
     - an env error (method B with no token) gives `pr_error = "no token"`, and `gh` does not run;
     - otherwise `gh_limited(.., ["pr","list","--repo",slug,"--head",branch,"--state","all","--limit","1","--json","number,url,state,statusCheckRollup"], 10 s)`;
     - `[]` gives all three fields null;
     - a URL that does not start with `https://github.com/` gives `pr: null` and `pr_error`;
     - a gh error (non-zero exit, timeout, bad JSON) gives its first line, through `util::mask_secrets`;
     - state is mapped lower-case to `open|merged|closed`.
   - The env is passed as a `Result`, so the `no token` case needs no second function.
   - Cache: `static CACHE: Mutex<HashMap<(PathBuf, String), (Instant, Value)>>`, used only when `max_age > 0`. A comment says why: at most one `gh` call per repo per minute from the board.
   - Add `pub mod pr_status;`.
3. `tests/fixtures/fake-gh.sh`: add `"pr list --repo")`. If `__DIR__/gh.pr.fail` exists, print `fake: pr list failed` and exit 1. Else, if `__DIR__/gh.pr.$(echo "$4" | tr / -)` exists, print it. Else print `[]`.
4. Core tests (filter `pr_status`):
   - `classify_table`: `[]` → none; all `SUCCESS` → pass; one `IN_PROGRESS` → pending; one `FAILURE` among successes → fail; a status context `ERROR` → fail.
   - `attach_no_pr_is_null`
   - `attach_rejects_non_github_url`
   - `attach_gh_failure_sets_error`
   - `attach_cache_respects_max_age`: count the `pr list` lines in `gh.log` with 60 s and with 0 s.
   - `attach_no_token_runs_no_gh`
5. Web: `get_hub` takes `&Ctx`. The `["api","intents",id]` arm is `intent::detail`, then `pr_status::attach(.., github::hub_env(..), 60 s)`. Route test `intent_detail_has_pr_rows` (AC24): repos `a` (`gh.pr.acme-a` = PR 12, open, all SUCCESS) and `b` (no file). Assert the two exact rows from AC24 and status 200.
6. Board `crates/web/src/app/board.rs` (about line 771):
   - the PR cell is `<a href={url} target="_blank" rel="noopener noreferrer">#{number} {state}</a>`, or `no PR`, or `unavailable` with `title={pr_error}`;
   - the CI cell shows `ci` or `-`;
   - the client type gains `pr_error: Option<String>`;
   - check with `cargo leptos build --release`. The existing CSP and no-HTML-sink tests must stay green.
7. CLI `status <id>`:
   - When `hub::find(home, root) == Some(root)`, it returns `intent::detail` plus `attach(.., max_age 0)`. Mode 1 still calls `intent::status` and runs no `gh`.
   - `render` gets a `("repos", Array)` arm: `  <name>  <branch>  PR #<n> <state> <url>  CI <ci>`, or `no PR`, or `PR status unavailable: <pr_error>`.
   - Tests in `tests/parity.rs`:
     - `status_hub_shows_pr_rows` (AC25): text and `--json`;
     - `status_mode1_unchanged` (AC26): `--json` output equals `serde_json::to_string_pretty(&intent::status(root, Some(id)))` computed in the test (the 2.18.0 code path), it has no `runner`/`pr`/`pr_error` keys, and `gh.log` does not exist.
8. Run `cargo test -p dtech-aidlc-core pr_status github`, `cargo test -p dtech-aidlc-web`, `cargo test -p dtech-aidlc --test parity` and `cargo leptos build --release`.

Test proves: each frozen repo shows PR and CI from `gh pr list`, with untrusted URLs refused, a cache on the board, live data in the CLI, and Mode 1 untouched.

### Step 10: Contract, docs, version (R12; AC27, AC28). Layer: docs and workspace.
1. In `Cargo.toml`, set `version = "2.19.0"` and refresh `Cargo.lock` with `cargo build`.
2. `CHANGELOG.md` 2.19.0:
   - new CLI commands, `github login --device`, `--no-run`;
   - Edit-only denies, the audit `via` field and the machine audit file;
   - the added `/api` fields `repos[].pr/ci/pr_error`, and "no routes added";
   - the Windows support level, the accepted P3a items (hyper 400/431), and the new `signal-hook-registry` dependency.
3. `docs/cheatsheet.md`: the new commands.
4. "Status and known gaps" sections:
   - `docs/brd/08-runner.md`: AC-RUN-04 and AC-RUN-05 closed, the BRD question answered (`--no-run`), and the `hub run` Ctrl-C ceiling listed as a known gap;
   - `docs/brd/10-github.md`: device login in the CLI, PR/CI read-only. The GitHub status pill in the top bar is not built by this spec (R9 to R11 do not include it). Its row is reworded to its decision ("deferred; `github status` and Settings show the state"), and the human confirms that at the plan gate;
   - `docs/brd/11-ai-profiles.md`: "Windows: no keychain by decision";
   - `docs/brd/12-extensions.md`: AC-EXT-05 closed.
5. Checks:
   - `cargo test --workspace`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo fmt --check`
   - `cargo leptos build --release`
   - `grep '^version = "2.19.0"' Cargo.toml`
   - `rg -n 'Write\(path\)|save_hub. checks only|Keychain code is unix-only|GitHub status pill missing' docs/brd`: no open-gap rows left
   - `git diff main -- crates/web/src/monitor/http.rs` shows that `METHODS` equals the old `allowed()` arms (AC28, also covered by the step 8 test)
6. Hand off to Deploy: the PR CI run must show `build-test (windows-latest)`, `(macos-latest)` and `(ubuntu-latest)` green. `ubuntu-latest` is `experimental: true` (`continue-on-error`), so the PR checks can be green while that leg is red. `review.md` must record the run link and the ubuntu leg's own conclusion explicitly (reviewer note 4).

## Files touched
- `crates/core/src/spawn.rs`: Edit-only path denies and their test (step 1).
- `tests/fixtures/fake-claude.sh`: strict `Write(` rejection like real Claude Code (step 1).
- `tests/runner.rs`: `fake_claude_rejects_write_denies`, `plan_completes_with_edit_only_denies` (1); shared `group_alive` (2); shutdown test (5).
- `crates/core/src/runner_loop.rs`: `group_alive`, zombie-safe `kill_group`, test fix (2); `run_until`, `Runner::shutdown` (5).
- `crates/core/src/keychain.rs`, `home.rs`, `ai.rs`, `github.rs`, `session_usage.rs`, `extension.rs`, `worktree.rs`, `spawn.rs` (tests): unix gates and the non-unix keychain (2).
- `tests/admin.rs`, `tests/telemetry.rs`, `tests/session_usage.rs`, `tests/intent_flow.rs`, `tests/hub.rs`, `crates/web/src/monitor/http.rs` (tests): `cfg(unix)` gates (2).
- `crates/web/src/monitor/server.rs`: `WriteStall`, `BUSY_WRITERS`, drained 503 (3); shutdown future (5).
- `crates/web/build.rs`, `crates/web/site_check.rs` (new), `crates/web/src/lib.rs`: embed only a complete site (3).
- `crates/web/src/app/format.rs`: `compact(-0.0)` (3).
- `crates/web/Cargo.toml`: drop `CssStyleDeclaration` (3); tokio `signal` (5).
- `.github/workflows/ci.yml`: pinned checksums for the site tools, if cargo-leptos can use them (3).
- `crates/core/src/extension.rs`: symlinked-dir guard (4), audit `via` (6).
- `crates/web/src/main.rs`: iterator parser with `--no-run` (5).
- `crates/web/src/monitor/mod.rs`: `RunnerHandle`, signals, clean stop (5).
- `crates/web/tests/serve.rs`: `no_run_spawns_nothing`, `stop_kills_sessions_{term,int}` (5).
- `crates/core/src/audit.rs` (new), `lib.rs`: `Via`, `Scope`, `record` (6).
- `crates/core/src/hub.rs`, `repos.rs`, `ai.rs`, `github.rs`, `config.rs`, `home.rs`: setters take `via` and audit themselves (6).
- `crates/cli/src/admin.rs`: manual audit loops removed (6); new github/ai commands (8).
- `crates/core/src/task.rs`, `runner.rs`, `intent.rs`, `ai.rs`, `github.rs`, `repos.rs`: views and orchestration moved in (7).
- `crates/core/src/device_login.rs` (new): the device-code flow (7).
- `tests/fixtures/fake-gh.sh`: login pid (7); `pr list` case (9).
- `crates/web/src/monitor/http.rs`: thin handlers (6, 7); `METHODS` and parity test (8); `get_hub` with PR attach (9).
- `crates/core/src/parity.rs` (new): `ROWS`, `missing` (8).
- `crates/cli/src/main.rs`: flags, dispatch, help (8); `status` in a hub, `render` repos rows (9).
- `crates/cli/src/settings.rs` (new): CLI parity commands (8).
- `tests/parity.rs` (new), `tests/common/mod.rs` (stdin variant if needed), `crates/cli/Cargo.toml` (`[[test]] parity`): CLI tests (8, 9).
- `crates/core/src/pr_status.rs` (new): PR/CI read and cache (9).
- `crates/web/src/app/board.rs` (and its client type in `app/client.rs` if `repos` rows are typed there): PR and CI cells (9).
- `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, `docs/cheatsheet.md`, `docs/brd/08-runner.md`, `10-github.md`, `11-ai-profiles.md`, `12-extensions.md`: version and docs (10).

## Risks
**What could break.**
- **Deny rules (step 1).** `Edit(path)` guards only Claude's file tools, and Bash can still write `state.json`. This is not a sandbox; the critical risk in the spec stands. The strict fake also changes what every runner test sees. If some fixture still emits a `Write(` rule, the existing flow tests fail loudly, which is the intended guard. If the human's V3 run still stops at Plan, the cause is something else: it is reported with the log, not patched around.
- **`kill_group` (step 2).** Moving from `kill -0` to a `ps` scan costs about 1 process spawn per 100 ms poll, for up to 5 s, which is fine for a few sessions. `ps` output is parsed in the C locale. On macOS `ps -A -o pgid=,stat=` is the same call `tests/runner.rs` already uses.
- **Windows (step 2).** Once core compiles, unknown test failures (paths, `\r\n`, `/usr/bin` in env fixtures) may show up only on the CI leg. Each is fixed or gated and listed in this plan. If the leg cannot go green without a native runner, Build stops and reports; it does not drop the leg. The Windows leg cannot be run locally (no mingw toolchain), so AC4 is proven only on the PR's CI.
- **Server (step 3).** `WriteStall` must not count a handler that has not written yet. Only `Pending` writes arm the timer, and a test shows a slow handler is unaffected. A wrong `poll_flush` arm could cut large `.wasm` downloads on slow clients; the AC6 probe (a 17th request gets 200) covers this.
- **Shutdown (step 5).** The `serve` signature changes, and SIGTERM handling needs tokio `signal`, which adds `signal-hook-registry` to `Cargo.lock` (reviewed at Deploy). Stopping takes up to 5 s per session.
- **Audit (step 6).** Every setter signature changes, so many call sites and tests move at once. An append failure no longer fails a CLI command, which is a deliberate behaviour change. Token-rotation lines move to `<home>/settings-audit.jsonl`. Readers that match strictly must accept `via`.
- **Device login (step 7).** The web route test's timeout leg depended on `cfg!(test)` in the web crate. After the move it runs in core, and the web test keeps the done and cancel legs. The `DTECH_AIDLC_LOGIN_TIMEOUT_MS` override is honoured only in debug builds.
- **`/api` contract (steps 7 to 9).** Every existing route test must pass unchanged. `status <id>` in a hub gains keys (additive); Mode 1 stays byte-identical (AC26).
- **PR URLs from `gh` (step 9).** They are untrusted. Only `https://github.com/` becomes an `href`, with `rel="noopener noreferrer"`. `pr merge` stays refused by the allowlist and by the session deny.

**Riskiest step.** Step 7 (with 6 just before it). It moves about 600 lines out of `http.rs` (views, device flow with process-global statics and a waiter thread) while keeping every `/api` body byte-equal. The mitigation is to move one handler at a time, running the route tests after each move.

**Options rejected.**
- A port trait for `gh`/`claude`/keychain: the existing `Tools` paths and `Keychain::Fake` already give test doubles, so a trait would have one implementation.
- Reaping orphaned zombies instead of ignoring them: only the reaper (init or a subreaper) can reap a grandchild. A process cannot reap a process it is not the parent of, so the liveness probe must ignore state `Z` (shown in the pass-1 container probe).
- Keeping `kill -0` in the test: it reads zombies as alive on Linux, which is the bug itself.
- Normalising `{add}` out of `route` inside `missing()`: a parser over documentation text. A separate `body` field is plainer.
- `args.chunks(2)` in `crates/web/src/main.rs`: it cannot take a valueless flag, so the parser is rewritten.
- Moving the CLI to clap: outside this intent; deviation already accepted in the spec.
- A file cache for PR state: an agent session could write it and forge CI.
- Flipping `ubuntu-latest` to `experimental: false`: not in the spec. Raised as a question below.

**Questions for the human at the plan gate.**
1. The `Row.body` field is an addition to spec §4's `Row { method, route, cli, core_fn }`. It keeps the `{add}` annotations out of `route`.
2. The keychain `on_path` on non-unix is a stub returning `false`, in place of the spec's `.exe` lookup. The behaviour is the same, because it is only called for `secret-tool` on Linux.
3. BRD 10 "GitHub status pill missing from the top bar" is not built by any spec requirement. This plan rewords its row to "deferred", as spec AC27 allows. Accept, or ask for it to be built?
4. Should `ubuntu-latest` become `experimental: false` once green? (Not in spec; left unchanged.)
5. The CI checksum finding may end as "accepted" if cargo-leptos 0.3.13 cannot use pre-fetched tools.
6. **Small deviations from the spec's signatures and values.** Each one keeps behaviour inside the spec:
   - `pr_status::attach` takes its env as `Result<&[(String, String)], &str>`, where the spec has `&[(String, String)]`. This lets the "method B without a token" case set `pr_error = "no token"` and skip `gh` without a second function.
   - `device_login`'s timeout is 3 s under `cfg!(test)` inside core. Spec R8 names only 900 s and the debug env override. The 3 s value keeps the core unit tests fast; release behaviour is unchanged.
   - The `fake_gh` test helper is the existing `github.rs` test helper `fake`, renamed and moved to be shared. It is not new.
7. **Commit policy conflict.** Spec §2 says "one commit per slice". The loop's run rule says the builder never commits or pushes. This plan follows the run rule: all 10 steps stay uncommitted in one working tree. The per-slice commits are left to the human or Deploy, for example by committing slice by slice from the working tree. A human should decide this; the builder does not resolve it by committing.
8. Running the Windows leg needs a pushed branch. The pass-2 builder does not push without the user's go-ahead, so AC4 is first proven at Deploy.

## Proof
Test-first for the risky behaviours: step 1 (the strict fake and `settings_denies` are red before the change), step 2 (`wait_probe_kills_on_error` is red in a Linux container where PID 1 does not reap, then green), step 4 (`save_hub_refuses_symlinked_dirs` is red on the dangling case), step 6 (`every_setter_audits_once` before removing the adapter audits), step 9 (`classify_table`, `attach_rejects_non_github_url`).

| AC | Step | Proof |
|---|---|---|
| AC1 | 1 | `cargo test -p dtech-aidlc-core spawn::tests::settings_denies` |
| AC2 | 1 | `cargo test -p dtech-aidlc --test runner`: `fake_claude_rejects_write_denies`, `plan_completes_with_edit_only_denies`, plus every existing test under the strict fake |
| AC3 | 1 (procedure), Test | Manual V3 by the human on a throwaway home and hub; recorded in the test report |
| AC4 | 2, Deploy | Red-then-green `wait_probe_kills_on_error` in `docker run … rust:1.100` (output in Proof → Evidence E2 and the test report). PR CI: windows, macos and ubuntu `build-test` green; run link and ubuntu conclusion in `review.md` |
| AC5 | 2 | `#[cfg(not(unix))] from_env_without_fake_is_missing` (Windows leg); `rg -n 'os::unix' crates --glob '*.rs'` review list in Proof → Evidence E3 |
| AC6 | 3 | `cargo test -p dtech-aidlc-web write_stall`; slow-reader probe at Test (16 stuck `.wasm` readers, then a 17th request gets 200 within 3 s) |
| AC7 | 3 | `cargo test -p dtech-aidlc-web busy_writers_bounded` |
| AC8 | 3 | `cargo test -p dtech-aidlc-web site_complete` |
| AC9 | 3 | `cargo test -p dtech-aidlc-web compact` |
| AC10 | 3 | `grep -c CssStyleDeclaration crates/web/Cargo.toml` gives 0; `cargo leptos build --release`; wasm clippy |
| AC11 | 3, Test | One test-report line per P3a finding: closed (AC6 to AC10) or accepted by the user (hyper 400/431, Trusted Types, CI checksums if not closed, AC12/AC13 scope) |
| AC12 | 4 | `cargo test -p dtech-aidlc-core extension::tests::save_hub_refuses_symlinked_dirs` (real write, `dry_run = false`) |
| AC13 | 5 | `cargo test -p dtech-aidlc-web --test serve no_run_spawns_nothing` |
| AC14 | 5 | `cargo test -p dtech-aidlc-web --test serve stop_kills_sessions` (term and int) |
| AC15 | 6 (extended in 7, 8) | `cargo test -p dtech-aidlc-core audit::tests::every_setter_audits_once` |
| AC16 | 7 | `rg -n 'fn audited\|hub::audit\|struct Flow\|static LOGIN\|fn runner_view\|intents_detail\|fn login_waiter' crates/web/src crates/cli/src` finds nothing |
| AC17 | 7 | `cargo test -p dtech-aidlc-core` with the per-item tests in the step 7 table |
| AC18 | 7 | `cargo test -p dtech-aidlc-web`: all `/api` route tests unchanged |
| AC19 | 7 | `cargo test -p dtech-aidlc-core device_login` (five cases, pid checks) |
| AC20 | 8 | `cargo test -p dtech-aidlc --test parity github_login_device` |
| AC21 | 8 | `cargo test -p dtech-aidlc --test parity`, one test per command, plus help |
| AC22 | 8 | `cargo test -p dtech-aidlc-web parity`; `cargo test -p dtech-aidlc --test parity help_lists_parity_rows`; §4 compared with `ROWS` at review (rows split and `body` as in step 8.1) |
| AC23 | 9 | `cargo test -p dtech-aidlc-core pr_status` |
| AC24 | 9 | `cargo test -p dtech-aidlc-web intent_detail_has_pr_rows` |
| AC25 | 9 | `cargo test -p dtech-aidlc --test parity status_hub_shows_pr_rows` |
| AC26 | 9 | `cargo test -p dtech-aidlc --test parity status_mode1_unchanged` |
| AC27 | 10 | `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`; version grep; BRD `rg`; CHANGELOG review |
| AC28 | 8, 10 | `methods_table_matches_old_answers`; `git diff` of `METHODS` against the old `allowed()` arms at review |

Other evidence:
- **Pass-1 Linux probe.** `ubuntu:24.04`, perl `fork`/`setpgrp` plus `sh -c 'sleep 30'`. After TERM, `kill(-pgid, 0)` reported "alive" while every member was state `Z`, both with an unreaped leader and with orphaned zombies under a PID 1 that does not reap. After the leader was reaped under a normal init, it reported "dead". This supports the zombie root cause. Pass 2 still reproduces the Rust test red before fixing.
- **Mermaid.** All 8 Mermaid blocks in `spec.md` (flowchart, 5 sequence, class, state) parse without error with `mermaid@11` `mermaid.parse` under jsdom. The checker was confirmed to report errors on a deliberately broken block. No spec change is needed.
- **Per step.** Each step reports `cargo fmt --check`, clippy `-D warnings`, the named tests and, for web steps, `cargo leptos build --release`.

### Evidence (filled during pass 2; no evidence goes in commit messages)
- **E1 (step 1, AC1/AC2):** output of `cargo test -p dtech-aidlc-core spawn::tests::settings_denies` red before and green after, and of `cargo test -p dtech-aidlc --test runner` green under the strict fake.
  - Red (old code, rewritten test): `panicked at crates/core/src/spawn.rs:288:17: plan Write(//w/hub/.dtech-aidlc/config.json)`, `test result: FAILED. 0 passed; 1 failed`.
  - Green after the `Edit`-only change: `test result: ok. 1 passed; 0 failed`.
  - `cargo test -p dtech-aidlc --test runner`: `test result: ok. 28 passed; 0 failed` (includes `fake_claude_rejects_write_denies`, `plan_completes_with_edit_only_denies`, `delegated_flow_to_done` under the strict fake).
  - Guard check: with the old `for tool in ["Edit", "Write"]` restored temporarily, `plan_completes_with_edit_only_denies` FAILED (the strict fake exits 1 at startup); restored to `Edit` only afterwards.
  - V3 (spec §9 steps 1 to 3, real `claude -p`) is not run by the builder; it is for the human at Test, unchanged from the spec.
- **E2 (step 2, AC4):** the exact `docker run … rust:1.100 cargo test -p dtech-aidlc-core wait_probe_kills_on_error` command, its red output before the fix (`group … still alive`), and its green output after.
  - Command: `docker run --rm -v "$PWD":/src -v dtech-p3b-cargo:/usr/local/cargo/registry -v dtech-p3b-target:/tmp/t -w /src -e CARGO_TARGET_DIR=/tmp/t rust:1.100 sh -c 'which ps || (apt-get update -qq && apt-get install -y -qq procps); cargo test --locked -p dtech-aidlc-core wait_probe_kills_on_error'` (image has `/usr/bin/ps`, procps-ng 4.0.4; cargo is PID 1 and does not reap).
  - Red (before the fix): `panicked at crates/core/src/runner_loop.rs:590:9: group 610 still alive`, `test result: FAILED. 0 passed; 1 failed`.
  - Green (after `group_alive`): `test runner_loop::tests::wait_probe_kills_on_error ... ok`, `test result: ok. 1 passed`.
  - macOS: `cargo test -p dtech-aidlc-core runner_loop` 4 passed; `cargo test -p dtech-aidlc --test runner timeout_kills_group` 1 passed.
  - Small addition: when `ps` itself cannot run, `group_alive` answers `true` (alive), so `kill_group` still ends with KILL and a test cannot pass vacuously.
- **E3 (step 2, AC5):** the `rg -n 'os::unix' crates --glob '*.rs'` list after the gates, with the `cfg(unix)` item each hit sits under.
  - `runner_loop.rs:10, 579`: module `#[cfg(unix)] pub mod runner_loop` (lib.rs).
  - `github.rs:383`: `#[cfg(unix)]` statement in `login_device`; `github.rs:430`: `#[cfg(all(test, unix))] mod tests`.
  - `worktree.rs:295, 304`: `#[cfg(unix)]` test `second_intent_reuses_clone`.
  - `keychain.rs:38`: `#[cfg(unix)] fn on_path`; `:173`: `#[cfg(unix)]` block in `Fake` set; `:245`: `#[cfg(unix)]` block in `fake_round_trip`; `:274`: `#[cfg(unix)]` test `fake_unreadable_is_err`.
  - `ai.rs:494`: `#[cfg(unix)]` block; `:560`, `:584`: `#[cfg(unix)]` tests `delete_profile_save_failure_keeps_key`, `delete_profile_orphan_audited` (helpers `is_root`, `corp_with_key` gated too).
  - `session_usage.rs:810`, `spawn.rs:316`, `home.rs:106, 241, 462`: already under `#[cfg(unix)]`.
  - `extension.rs:680`: `#[cfg(unix)]` test `dir_project_identical_messages`; `:763`: `#[cfg(unix)]` match arm in `repo_layer` (non-unix arm is `unreachable!`, only caller `repo_symlink_and_oversize` is `#[cfg(unix)]`).
  - `http.rs:2612, 2694, 3214`: existing `#[cfg(unix)]` tests; `:3607, 3617`: `#[cfg(unix)]` test `ext_put_paths`. Seven unix-only test helpers in `http.rs` (`gh_log`, `PAT`, `pat_item`, `gh_env_log`, `expiry_in`, `LOGIN_TEST`, `timed`) got `#[cfg(unix)]` (dead code on Windows).
  - Local Windows proof (best effort, not the binding AC4 proof): `rust:1.100` container plus `gcc-mingw-w64-x86-64`, `cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` exits 0 after the gates (before: E0433 `os::unix` errors in `ai.rs`, `extension.rs`, `worktree.rs`, `http.rs`, then dead-code errors). Tests are not run for Windows locally.
- **E4 (step 2):** any Windows-only failure the CI leg shows later, and how it was fixed or gated.
  - No CI run yet (nothing pushed). Local stand-in, final tree: `cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` in `rust:1.100` plus mingw exits 0 (it caught one more unix-only test import in `http.rs`, now `#[cfg(unix)]`). Windows test runtime failures can only show on the CI leg.
- **E5 (step 3, AC11):** the CI checksum outcome (pinned hashes added, or the reason cargo-leptos 0.3.13 cannot use pre-fetched tools).
  - Closed, pinned hashes added. cargo-leptos 0.3.13 (`src/ext/exe.rs` `Exe::get`) uses `which(name)` before it downloads, so binaries put on `PATH` are used. New `site` job step "Fetch site tools (checksummed)": `tailwindcss` `$LEPTOS_TAILWIND_VERSION` (v4.3.5), `wasm-bindgen` 0.2.130 (the `Cargo.lock` version; the step fails if the lock moves), `wasm-opt` from binaryen `version_123` (cargo-leptos' default), each checked with `shasum -a 256 -c` (available on both macOS and Ubuntu runners; the plan said `sha256sum`, which macOS lacks).
  - SHA-256 pins: macOS arm64 tailwind `f3f4f5d1…35fc`, wasm-bindgen `b90ddb93…9444`, binaryen `74428be3…725b`; Linux x64 tailwind `e47695ce…d6cc`, wasm-bindgen `9687f3bb…227f`, binaryen `e959f217…88fe` (full values in `ci.yml`). The macOS tailwind file and `wasm-opt` binary hash equal the copies cargo-leptos had downloaded into `~/Library/Caches/cargo-leptos`.
  - Local dry run of the step on macOS (temp `RUNNER_TEMP`/`GITHUB_PATH`): three `OK` lines; then `cargo leptos build --release -vv` with that `PATH` logged `Command using tailwindcss … site-tools/bin/tailwindcss` and the same for `wasm-bindgen`, exit 0. The Linux leg is proven only on CI.
- **E6 (all steps):** per-step `cargo fmt --check`, clippy and test results, and `cargo leptos build --release` for web steps.
  - `cargo fmt --check` fails on the untouched tree too (for example `crates/cli/src/mcp/mod.rs`, `crates/cli/src/admin.rs` line 36 at HEAD): the repo is not rustfmt-formatted and CI does not run fmt. Reformatting would be a repo-wide drive-by diff, so it was not run; new code follows the file's existing style.
  - Step 1: clippy `-D warnings` clean; `settings_denies` 1 passed; `--test runner` 28 passed.
  - Step 2: clippy clean; `cargo test --workspace` 404 passed, 0 failed.
  - Step 3: clippy clean; `cargo test -p dtech-aidlc-web` lib 107 passed (server: 13 incl. `write_stall_times_out_unread`, `write_stall_slow_handler_not_timed`, `busy_writers_bounded`, `connection_cap_is_16`); `site_complete_needs_js_wasm_css` and `compact_negative_zero_prints_zero` pass; `cargo leptos build --release` and the wasm clippy exit 0; `grep -c CssStyleDeclaration crates/web/Cargo.toml` = 0. One run of `--test serve` saw `startup_prints_token_once_and_hint` fail with "no stderr line in time: Disconnected" (the app exited at start; likely a `free_port` race); 7 later runs of the file were green.
  - Step 4: `save_hub_refuses_symlinked_dirs` red first (`extension escapes the hub: …` instead of the new message; the dangling case was a 500), then green; `cargo test -p dtech-aidlc-core extension` 18 passed; web `ext` tests 16 passed (the `http.rs` symlink test still 409).
  - Step 5: clippy clean; `--test serve` 10 passed (`no_run_spawns_nothing`, `stop_kills_sessions_term`, `stop_kills_sessions_int`); `--test runner` 29 passed (`runner_shutdown_kills_and_blocks`); `main.rs` parser tests 3 passed; `cargo leptos build --release` and wasm clippy exit 0. `Cargo.lock` gains `signal-hook-registry`.
  - Step 6: clippy clean; `cargo test --workspace` 419 passed; `audit::tests::every_setter_audits_once`, `no_op_write_adds_no_line`, `record_unwritable_returns` pass.
  - Step 7: clippy clean; `cargo test --workspace` 436 passed; `device_login` 5 passed (each checks the fake gh pid is gone); every `/api` route test passes unchanged except the planned moves (the device-login timeout leg) and the spec's audit changes (see Deviations).
  - Step 8: clippy clean; `cargo test --workspace` 452 passed after fixes; `--test parity` 13 passed; `methods_table_matches_old_answers`, `parity_no_missing_write_route`, `parity_missing_reports_gap` pass.
  - Step 9: `pr_status` 7 passed; `intent_detail_has_pr_rows` passes; `status_hub_shows_pr_rows`, `status_mode1_unchanged` pass; `cargo leptos build --release` and wasm clippy exit 0.
  - Step 10 (final tree): `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo test --workspace --no-fail-fast` 462 passed, 0 failed (web lib 110 with the site embedded); `cargo leptos build --release` exit 0; wasm clippy exit 0; `grep '^version = "2.19.0"' Cargo.toml` matches; `rg -n 'Write\(path\)|save_hub. checks only|Keychain code is unix-only|GitHub status pill missing' docs/brd` finds nothing.
  - AC16 `rg -n 'fn audited|hub::audit|struct Flow|static LOGIN|fn runner_view|intents_detail|fn login_waiter' crates/web/src crates/cli/src` still lists 4 lines, all the `/api` field name `intents_detail` (read by `app/board.rs` lines 173 and 405 and asserted by two route tests). That key is the unchanged API contract (AC18), so it stays; every other pattern is gone (the web test mutex `LOGIN_TEST` became `SIGN_IN_TEST`). Needs a human ruling on the AC16 wording.

#### Deviations recorded in pass 2 (no step order or scope change)
- `github::view(hub, home, base_env, kc, gh, now_ms)`: an extra `now_ms`, so `github_view_warns_at_seven_days` injects the clock.
- `device_login::StartError::Running { code: Option<String>, url: Option<String> }` (spec: `String`): a start refused while another start is still talking to gh has no code yet, and the `/api` body has always sent `null` then.
- Core errors `(u16, String)` from `repos::check` and `github::test` use an empty message for "the status says it all"; `http.rs::core_err` maps each status to its one code and uses `err` or `err_msg` as before, so the `/api` bodies are unchanged.
- The private validator `repos::check` was renamed `validated` to free the spec's public name `repos::check`.
- `home::parse_port` moved to core; `monitor::parse_port` is now a re-export (no copied rule).
- `github::machine_env`/`hub_env` scrub the board token read with `home::token(home)`, as the spec says, instead of the request's bearer (the same value).
- `repos add` needs `--description` (spec §4 shows it optional; core refuses an empty description, as the board does).
- `github status` text keeps today's lines plus a warning line; `--json` is the raw `github::view` (accounts now under `a`); `tests/admin.rs::github_cli_against_fake` updated to that shape. `config model` in a hub prints `ai::agents_view`.
- `write_busy` drains the head for at most 500 ms, then writes in the rest of the 1 s budget, so a client that sends nothing still gets its 503 (`connection_cap_is_16` unchanged).
- `runner_loop::group_alive` answers "alive" when `ps` cannot run, so `kill_group` still ends with KILL and no test passes vacuously.
- `monitor::run` joins the runner thread directly after the server returns, then `shutdown_timeout(1 s)` (plan: `spawn_blocking(join)`); same effect, no in-flight handler is waited for.
- The core shutdown test and the serve stop tests use the fake's `hang` mode (a session with a child that never ends) instead of `sleep`.
- The CI checksum step uses `shasum -a 256 -c` (present on macOS and Ubuntu runners) instead of `sha256sum`.
- The client PR cell has no second URL check: the app-source CSP guard bans `https://` literals, and `pr_status` already refuses any URL outside `https://github.com/`.
- Tests changed because the spec changes the behaviour they pinned: `audit_three_lines_then_rotate` and `ext_put_writes_and_audits` (`via` key; rotation now in the machine file), `tests/hub.rs::serve_stderr_and_audit_never_hold_token` (machine file, new stderr text, the fixture's own `cli` repo line), and the timeout leg of `github_device_login_flow` (moved to core `device_login_timeout_kills_gh` with the timeout logic, as planned).
- Step 6's `every_setter_audits_once` was written after the adapter audits were removed, not before (it passed on first run and checks exact line lists).
- Step 1.6: no test report exists during Build; the V3 procedure stays in spec §9 for the human at Test.

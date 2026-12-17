# Spec: v3 P3b: CLI and web app feature parity on one core, PR/CI on board, runner gaps, P3a leftovers (docs/plans/v3-core-app-hub)

## Requirements

Each requirement traces to the intent's Problem (P1 to P5, the numbered gaps) or Outcome (O1 to O7, the bullets in order).

- **R1 Edit-only path denies (first slice).** `spawn::settings_json` emits no `Write(path)` rule. Every path deny for a write is `Edit(//abs/path)`, and every path deny for a read is `Read(...)`. The protected set does not change: the nine hub state paths, and the base clones at Plan and Design. The Bash denies do not change: gate commands, `token`, `gh pr merge`. A runner session must then get past Plan. Traces to P4 (AC-RUN-04, real-run evidence) and O5.
- **R2 CI platforms.** `dtech-aidlc-core`, `dtech-aidlc` and `dtech-aidlc-web` compile and pass their tests on Windows. Unix-only code and tests are gated with `#[cfg(unix)]`, and the keychain on Windows is `Keychain::Missing`. On Linux, `runner_loop::tests::wait_probe_kills_on_error` passes because the shared `kill_group` is fixed. Traces to P5 (red CI legs) and O7.
- **R3 P3a findings.** The connection gets a write-stall timeout. Over-cap connections are bounded and drained. `build.rs` embeds the site only when it is complete. `compact(-0.0)` prints `0`. The unused `CssStyleDeclaration` feature is removed. The CI tool downloads are checksummed, or the user accepts the gap. Every P3a finding is closed or offered to the user for acceptance. Traces to P5 and O6.
- **R4 AC-EXT-05.** `extension::save_hub` refuses a hub write when `.dtech-aidlc`, `.dtech-aidlc/agents` or `.dtech-aidlc/templates` is a symlink, dangling or not. It checks this before it creates a directory or writes a file. Nothing is created or written outside the hub. Traces to P4 and O5.
- **R5 AC-RUN-05.** `dtech-aidlc-web --no-run` serves the board and spawns nothing. With the runner on, SIGTERM or SIGINT stops `serve` and first kills every runner session's process group. Traces to P4 and O5.
- **R6 Audit in core.** Every hub and machine setting write audits itself inside core, one line per change, with `actor` and `via`. No secret value goes into an audit line. The web `audited()` helper and the CLI's manual `hub::audit` calls are deleted. Traces to P1 (settings audit) and O2.
- **R7 Views and orchestration in core.** Each of these becomes a named core function that the web handler and the CLI both call: task detail, runner row, AI view (env preview, unverified-machine warning), agents with their resolved model, GitHub view (expiry warning), login-name validation, repos Check access, and intent detail. `http.rs` keeps only parsing and mapping. Traces to P1 and O1.
- **R8 Device-code sign-in in core.** The flow state machine moves from `http.rs` into core `device_login`. The web routes call it, and the new `dtech-aidlc github login --device` calls it. The command prints the code and URL, waits, and reports done, expired or cancelled. Traces to P1, P2 and O3.
- **R9 CLI parity.** The CLI can do every web write in the gap-2 table: settings general and workflow; repos add, edit, delete and check; AI profile upsert and delete; GitHub switch and test; extensions list, show and save; intent retry and run; registry remove; port. Each command supports `--json` and is listed in `dtech-aidlc help`. Traces to P2 and O3.
- **R10 Parity table and check.** One table maps each web route and method to its CLI command and to the core function both call (Design §4). A test fails when a web write route has no row, or when a row's CLI command is missing from `help`. Traces to P2 and O1 (intent signal 1).
- **R11 PR and CI per repo.** For a hub intent with frozen repos, each repo row has `pr` (`{number, url, state}` or null), `ci` (`none`, `pending`, `pass`, `fail` or null) and `pr_error`. The board intent view and `dtech-aidlc status <id>` show these fields (text and `--json`). A repo with no PR shows "no PR" and no error. Mode 1 is unchanged. Traces to P3 and O4.
- **R12 Contract, docs, version.** The `/api` contract adds no routes; the only additions are the fields in R11. The workspace version goes from 2.18.0 to 2.19.0. CHANGELOG, `docs/cheatsheet.md` and the "Status and known gaps" sections of BRD 08, 10, 11 and 12 are updated. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo leptos build --release` pass. Traces to O5 and O7 (intent signal 12).

## Design

### 1. Shape

The layering stays as it is. `crates/core` is the domain and application layer: plain functions over files, with `gh` and `claude` reached through the binaries in `spawn::Tools`. `crates/web` (`monitor/http.rs`, the Leptos `app/`) and `crates/cli` are two thin adapters. No new traits are added: the existing seams are `Tools` paths to the fake `gh` and `claude`, the `Keychain::Fake` backend and the injected `now_ms`. These already give tests their doubles, so a port trait would have no second implementation (clean-code rule). New core modules:

| Module (new) | Holds |
|---|---|
| `crates/core/src/audit.rs` | `pub enum Via { Cli, Board }`, `pub enum Scope<'a> { Hub(&'a Path), Machine(&'a Path) }`, `pub fn record(scope, group, changes: &[Change], via)`. Replaces `hub::audit`. |
| `crates/core/src/device_login.rs` | The device-code flow state (moved from `http.rs:1047-1200`): `start`, `poll`, `cancel`, `View`. |
| `crates/core/src/pr_status.rs` | Reads PR and CI per frozen repo through `gh pr list`, with an in-memory cache: `attach`, `Ci`, `classify`. |
| `crates/core/src/parity.rs` | `pub const ROWS: &[Row]`, the parity table from §4, as data that both adapters' tests check. |

`crates/core/src/lib.rs` adds `pub mod audit; pub mod device_login; pub mod pr_status; pub mod parity;`.

### 2. Build order (one commit per slice; slice 1 is built and verified first)

1. **Slice 1: R1 deny rules.** Change `spawn::settings_json` and its test. Make the fake `claude` as strict as the real one, and add one runner test. The slice touches nothing else, so its verification (§9) can run before any other work. It unblocks hub mode.
2. **Slice 2: R2 CI platforms.** Gate unix code on Windows, fix `kill_group`, and mark unix-only tests.
3. **Slice 3: R3 P3a findings.**
4. **Slice 4: R4 symlink guard.**
5. **Slice 5: R5 `--no-run` and shutdown.**
6. **Slice 6: R6 audit in core.** This changes the setter signatures, and web and CLI change with it.
7. **Slice 7: R7 and R8.** Views, Check access and device login move into core, and `http.rs` gets thin.
8. **Slice 8: R9 and R10.** The CLI commands, the parity table and its check.
9. **Slice 9: R11 PR and CI.**
10. **Slice 10: R12.** Docs, BRD, CHANGELOG, version.

Slices 1 to 5 do not depend on each other. Slices 6 to 9 come in this order because each one uses the core functions of the previous one.

### 3. Answers to the intent's open questions

1. **Audit actor.** Decision: `actor` stays `"local"` for every writer. A new `via` field says which adapter wrote: `"cli"` or `"board"`. Rationale: the plan's decision 1 says v3 has no login and no roles ("actor luôn là `"local"`"), and the bearer token identifies a machine, not a person. Gate audits already record `via: "cli"|"board"` (plan decision 4, `intent::gate`), so the settings audit now follows the same shape. The line becomes `{group, key, old, new, actor:"local", via, at}`. `via` is an enum (`audit::Via`) in core, so a third value cannot creep in.
2. **CLI device login.** Decision: `dtech-aidlc github login --device [--hub <name>] [--json]`. It prints `Open https://github.com/login/device and enter code AB12-CD34`, then `Waiting for GitHub (press Enter to cancel)`. It polls `device_login::poll` every second and ends with `signed in as <login>` (exit 0), `expired` (exit 1), `cancelled` (exit 1) or the gh error (exit 1). With `--json` it prints only the final view object. An input line on stdin cancels. EOF on stdin does not cancel, so a script can run the command with `</dev/null`. The CLI starts `gh` without a separate process group (`detach = false`), so a terminal Ctrl-C also stops `gh` and leaves no orphan. The web keeps `detach = true`. The old terminal `github login` (`gh auth login --web` inline) stays, unchanged.
   **One flow per process.** The web and the CLI do not share an in-progress flow. The flow owns a `Child` handle and a pipe reader, which cannot cross processes without a lock file and pid tracking. Two flows at once are harmless: each `gh` signs in to the same machine keyring, and each process audits its own result. Inside one process, the 409 `sign_in_running` rule and the generation counter stay as they are.
3. **PR and CI reading, freshness, Mode 1.** Decision: read on demand with one `gh` call per repo: `gh pr list --repo <slug> --head aidlc/<id> --state all --limit 1 --json number,url,state,statusCheckRollup`. A per-process in-memory cache sits in front of it. The web passes `max_age = 60 s`, so the board is at most 60 s stale and calls `gh` at most once a minute per repo. The CLI passes `max_age = 0`, so `status <id>` is always live. Rationale: no file cache is written. A file in the intent folder would be writable by the agent session, which could forge a CI result, and it would need another deny rule. Each call has a 10 s time limit. A `gh` failure fills `pr_error` and never fails the whole response. **Mode 1** shows nothing new and runs no `gh`. Mode 1 intents have no frozen repos and no `aidlc/<id>` branch convention, so there is nothing reliable to look up. `status <id>` in Mode 1 stays byte-identical.
4. **Runner start on `serve` (BRD 08 open question).** Decision: the runner keeps starting with `serve` by default, which is today's behaviour and the same as `hub run`. The new flag `--no-run` serves the board without starting the runner. In no-run mode the runner lock is not taken, no `recover` runs and nothing is spawned. Board Run and Retry still queue the intent, and whichever process later runs the queue (`serve` without `--no-run`, or `dtech-aidlc hub run`) picks it up. The startup line says `runner: not started (--no-run)`. Rationale: making "only on Run" the default would change what queued intents do on every restart, and it would also need a second "paused" queue state. The BRD asks for "a mode to start `serve` without spawning" (BR-RUN-10), and the flag is that mode. In both modes, stopping `serve` kills its sessions (R5).
5. **Windows.** Decision: Windows gets a working build plus every test that does not need unix processes. There is no runner on Windows. `Keychain::from_env` returns `Missing("no OS keychain on this platform: use the machine AI profile and GitHub method A")` on non-unix, except for `DTECH_AIDLC_FAKE_KEYCHAIN` in debug builds. `runner_loop` is already `#[cfg(unix)]`. `hub run`, `ai test`, AI Test on the board and the runner thread already refuse on non-unix ("not supported on this platform"), and they stay that way. Tests that use shell fixtures (`fake-claude.sh`, `fake-gh.sh`), symlinks, unix permissions or process groups get `#[cfg(unix)]`; integration test files that are all unix get `#![cfg(unix)]` at the top. Rationale: the CI leg runs `cargo test`, so compile-only would not turn it green. A native runner on Windows (job objects in place of process groups, Credential Manager) is out of scope (intent Out of scope).

On the scope questions recorded in the intent: PR and CI stay in this intent, as the human approved (no P3c split). The CI-red fixes come early (slices 1 and 2). Work happens on `feat/v3-p3b-parity`, branched from `main`, which already contains P2d and P3a (#19).

### 4. Parity table (R10)

`crates/core/src/parity.rs` holds these rows as `Row { method, route, cli, core_fn }`. `route` uses `*` for an id segment, and `cli` is the command prefix that `help` must contain.

| Method and route | CLI command | Core function (both call it) |
|---|---|---|
| GET `/api/settings/general` | `settings general` | `hub::general` |
| PUT `/api/settings/general` | `settings general --name <n> --description <d>` | `hub::set_general` |
| GET `/api/settings/workflow` | `settings workflow` | `hub::workflow` |
| PUT `/api/settings/workflow` | `settings workflow --gates <s=p,...> --max-parallel <n> --stage-timeout <d>` | `hub::set_workflow` |
| GET `/api/settings/repos` | `repos` | `repos::list_hub` |
| PUT `/api/settings/repos` `{add}` | `repos add <name> --github <owner/repo> [--description] [--path] [--default-branch]` | `repos::add_hub` |
| PUT `/api/settings/repos` `{edit}` | `repos edit <name> [same flags]` | `repos::edit_hub` |
| PUT `/api/settings/repos` `{delete}` | `repos delete <name>` | `repos::delete_hub` |
| POST `/api/settings/repos/check` | `repos check <name>` | `repos::check` (new) |
| GET `/api/settings/ai` | `ai status` | `ai::view` (new) |
| PUT `/api/settings/ai` `{active}` | `ai use <profile>` | `ai::set_active` |
| PUT `/api/settings/ai` `{profile}` | `ai profile set <name>` (JSON object on stdin) | `ai::upsert_profile` |
| PUT `/api/settings/ai` `{delete}` | `ai profile delete <name>` | `ai::delete_profile` |
| PUT `/api/settings/ai` `{key}` | `ai set-key <profile>` | `ai::set_key` |
| PUT `/api/settings/ai` `{remove_key}` | `ai remove-key <profile>` | `ai::remove_key` |
| POST `/api/settings/ai/test` | `ai test <profile>` | `runner_loop::ai_test` |
| GET `/api/settings/agents` | `config model` (in a hub: with resolved model) | `ai::agents_view` (new) |
| GET `/api/settings/github` | `github status` | `github::view` (new) |
| PUT `/api/settings/github` `{method}` | `github method <A\|B>` | `github::set_method` |
| PUT `/api/settings/github` `{token}` | `github set-token` | `github::set_token` |
| PUT `/api/settings/github` `{remove_token}` | `github remove-token` | `github::remove_token` |
| PUT `/api/settings/github` `{switch}` | `github switch <login>` | `github::switch_account` (new) |
| PUT `/api/settings/github` `{logout}` | `github logout [--user <login>]` | `github::logout_account` (new) |
| POST `/api/settings/github/test` | `github test [--stdin]` | `github::test` (new) |
| POST `/api/settings/github/login` | `github login --device` (start) | `device_login::start` |
| GET `/api/settings/github/login` | `github login --device` (wait) | `device_login::poll` |
| DELETE `/api/settings/github/login` | `github login --device` (Enter cancels) | `device_login::cancel` |
| GET `/api/extensions`, `/api/extensions/*/*` | `extensions list`, `extensions show <kind> <name>` | `extension::listing`, `extension::detail` |
| PUT `/api/extensions/hub/*/*` | `extensions save <kind> <name> --revision <r\|none> [--dry-run]` (content on stdin) | `extension::save_hub` |
| PUT `/api/extensions/repo/*/*` | none: answers 403 `repo_layer_read_only` (P2d rule, intent Out of scope) | none |
| POST `/api/intents/*/retry` | `intent retry <id>` | `runner::retry` |
| POST `/api/intents/*/run` | `intent run <id>` | `runner::run` |
| POST `/api/intents/*/gate` | `approve` / `reject` | `intent::gate` |
| GET `/api/intents/*` | `status <id>` | `intent::detail` (new) + `pr_status::attach` (new) |
| GET `/api/tasks`, `/api/tasks/*` | `task list`, `task show <id>` | `task::list`, `task::detail` (new) |
| POST `/api/tasks` | `task new` | `task::new` |
| POST `/api/tasks/*/intents` | `start --task <id>` | `task::add_intent` |
| POST `/api/tasks/*/done` | `task done <id>` | `task::done` |
| GET `/api/settings/registry` | `registry` | `home::roots` |
| PUT `/api/settings/registry` `{remove}` | `registry remove <name>` | `home::remove_missing` |
| GET `/api/settings/access` | `port` | `home::saved_port` |
| PUT `/api/settings/access` `{port}` | `port <n>` / `port default` | `home::set_port` |
| PUT `/api/settings/access` `{rotate}` | `token rotate` | `home::rotate_token` |

**The check.** `http.rs` turns its method table (`allowed()`, `http.rs:331`) into data: `const METHODS: &[(&str, &str)]` holds route patterns with `*` segments and their `Allow` value, and `allowed()` looks a path up in it. This changes no behaviour. A pure function `parity::missing(routes: &[(&str, &str)], rows: &[Row]) -> Vec<String>` returns each `(method, route)` that has a method other than GET and no row. The web test asserts that `missing(METHODS, ROWS)` is empty. The same test calls `missing` on a synthetic route list to show that it reports a gap. A CLI test asserts that each `ROWS[i].cli` with a command (not `none`) appears in `dtech-aidlc help`.

### 5. Modules, files and interfaces

#### R1 deny rules (`crates/core/src/spawn.rs`)
- `settings_json`: replace `for tool in ["Edit", "Write"]` with `Edit` only. The comment says why: Claude Code matches file-permission denies only on `Edit(path)`, and `Edit` covers every file-editing tool. The `allow` list keeps `Write`, because allowing a tool is a different thing from a path deny.
- `settings_denies` test: no rule starts with `Write(`. Every rule matches `^(Bash|Read|Edit)\(`. Each of the nine hub paths appears as `Edit(//w/hub/.dtech-aidlc/<f>)`. There is exactly one clone rule at Plan and Design, and none from Build on.
- `tests/fixtures/fake-claude.sh`: before it reads the mode, any `--settings` file whose deny list holds `"Write(` makes the fake print, for each such rule, `Permission deny rule (runs/settings.json): <rule> is not matched by file permission checks — only Edit(path) rules are. Use Edit(…) instead (Edit rules cover all file-editing tools)` to stderr, then exit 1. This copies the real message from the intent's evidence. The fake then fails the way the real run failed, so existing flow tests (`delegated_flow_to_done`) also guard R1.
- `tests/runner.rs`: new `plan_completes_with_edit_only_denies` and `fake_claude_rejects_write_denies` (§9).

#### R2 CI platforms
- `crates/core/src/keychain.rs`: `on_path` uses `PermissionsExt` only under `#[cfg(unix)]`. On other platforms it checks `is_file()` and tries the `.exe` name. `from_env` on non-unix returns `Missing(..)` unless the fake keychain is set. The `Fake` backend's `DirBuilderExt`/`OpenOptionsExt` `.mode()` calls are `#[cfg(unix)]`, with plain `create_dir_all`/`write` as the non-unix fallback. Unix-permission tests get `#[cfg(unix)]`.
- `.mode()` and `std::os::unix` uses elsewhere (`ai.rs` tests, `extension.rs` tests, `worktree.rs` tests, `home.rs`): the Build stage lists them with `rg 'os::unix|\.mode\(' crates tests` and gates each one.
- `tests/*.rs`: files that need `sh` fixtures (`runner.rs`, `admin.rs`, new `parity.rs`, any other the Windows leg shows) start with `#![cfg(unix)]`.
- `crates/core/src/runner_loop.rs` `kill_group`, root cause (test first, on Linux): the probe treats any process left in the group as alive. On Linux, `kill -0` succeeds for a zombie, so an orphaned grandchild that has exited but has not been reaped (`sh -c 'sleep 30'` under dash) counts as alive. Fix in the shared function, so `wait_probe`, the timeout kill and the new shutdown all benefit: a group is alive while `ps -A -o pgid=,stat=` lists a member of the group whose state does not start with `Z`. The Build stage first reproduces the red test on Linux (CI leg or a Linux container). If the root cause turns out to be different, it fixes that root cause in `kill_group` and records the finding in `plan.md`. It does not weaken the test.

#### R3 P3a findings (`crates/web`)
- `monitor/server.rs`:
  - A `WriteStall<S>` wrapper (about 40 lines, no new crate) implements tokio `AsyncRead`/`AsyncWrite` over the `TcpStream`. When a `poll_write` or `poll_flush` stays `Pending` for longer than `WRITE_STALL = 1 s` (the old server's write timeout), it returns `io::ErrorKind::TimedOut`, and hyper closes the connection and frees the slot. Long route handlers (AI Test up to 90 s, `gh` calls) are not affected, because only a stalled write counts.
  - Busy path: a second semaphore `BUSY_WRITERS = 16` bounds the `write_busy` tasks. Past that bound the connection is dropped at once. `write_busy` first reads and discards up to `MAX_HEAD` bytes of the request within the 1 s budget, then writes the 503.
  - Shutdown (R5): `serve(listener, ctx, shutdown: impl Future)` runs a `tokio::select!` between accepting and the shutdown signal.
- Hyper-written 400/431 responses without security headers: these cannot be routed through `secure()` without replacing hyper's head parser. Proposed for user acceptance: document them in CHANGELOG and in the P3a R3 note as "empty-body 400/431 from the HTTP parser carry no security headers".
- `crates/web/build.rs` and the new `crates/web/site_check.rs`: `fn site_complete(names: &[String]) -> bool` (one `.js`, one `.wasm` and one `.css` present). `build.rs` brings it in with `include!("site_check.rs")`, and `src/lib.rs` brings it into a `#[cfg(test)]` module the same way, so it can be unit-tested. When `pkg/` is partial, nothing is embedded and cargo warns `site incomplete: run cargo leptos build --release`.
- `crates/web/src/app/format.rs` `compact`: the `< 1e3` branch returns `format!("{}", n.round() + 0.0)`, and adding `0.0` turns `-0` into `0`.
- `crates/web/Cargo.toml`: remove `"CssStyleDeclaration"` from the web-sys features, and add `"signal"` to the tokio features (for R5).
- `.github/workflows/ci.yml` `site` job: `cargo install --locked` already verifies crate checksums from crates.io. For Tailwind, `wasm-bindgen-cli` and `wasm-opt`, which cargo-leptos downloads itself, the Build stage tries to pre-fetch each pinned binary with `curl` and `sha256sum -c` (pinned hashes in the workflow) and point cargo-leptos at it. If cargo-leptos 0.3.13 cannot use pre-fetched binaries, this finding is proposed for user acceptance, with that reason.
- Trusted Types workaround (`app/mod.rs:19-26`): proposed for acceptance. It is mitigated by the `app_sources_are_csp_safe` and `site_js_has_no_html_sinks` tests and by the Leptos pin in `Cargo.lock`.
- AC12 and AC13 manual leftovers: out of scope in this intent, and recorded as such in the test report.

#### R4 symlink guard (`crates/core/src/extension.rs` `save_hub`)
Before `create_dir_all`, `save_hub` checks `std::fs::symlink_metadata` for `.dtech-aidlc` and for `.dtech-aidlc/{agents|templates}`. A symlink, dangling or not, returns 409 `extension_unsafe` with `extension dir is a symlink: <rel>`. The canonical `starts_with` check and the target-symlink check stay after it as defence in depth. The dry run returns before any write, as it does today.

#### R5 `--no-run` and shutdown
- `crates/web/src/main.rs`: `--no-run` (no value) in the parser. `USAGE` gets `[--no-run]`: "serve the board without running queued intents". `monitor::run(port, hub, no_run: bool)`.
- `crates/web/src/monitor/mod.rs`: `start_runner` returns `Option<RunnerHandle { stop: Arc<AtomicBool>, thread: JoinHandle<()> }>`, and it is skipped when `no_run` is set. `run` builds the shutdown future from `tokio::signal::ctrl_c()` and, on unix, `tokio::signal::unix::signal(SignalKind::terminate())`. After it resolves: set `stop`, `spawn_blocking` the thread join, print `monitor: stopped`, return exit code 0.
- `crates/core/src/runner_loop.rs`:
  - `pub fn run_until(hub, home, tools, env, lock, stop: &AtomicBool)`: recover once, then tick every second until `stop` is set, then `self.shutdown()`.
  - `run_forever` becomes a wrapper that never stops (`hub run` keeps it).
  - `Runner::shutdown(&mut self)`: for each child, `kill_group(pid, Some(child))`, then set the run to `blocked` with reason `stopped: dtech-aidlc-web exited`. The `ponytail:` comment notes the ceiling: sessions are stopped one after another, up to 5 s each; signal them all first if `max_parallel` grows.
- Ceiling, recorded in BRD 08: Ctrl-C in `dtech-aidlc hub run` still leaves its sessions running. The sessions sit in their own process groups, and std has no signal API, and adding a crate only for this is out of scope. BRD 08 lists it as a known gap, not AC-RUN-05 (which names `serve`).

#### R6 audit in core
- `crates/core/src/audit.rs`:
  ```rust
  pub enum Via { Cli, Board }
  pub enum Scope<'a> { Hub(&'a Path), Machine(&'a Path) }
  pub fn record(scope: Scope, group: &str, changes: &[Change], via: Via)
  ```
  Writes go to `<hub>/.dtech-aidlc/settings-audit.jsonl` for `Hub`, or `<home>/settings-audit.jsonl` for `Machine` (home = `DTECH_AIDLC_HOME`). A failed append is logged to stderr without values and does not fail the write, which has already happened. This keeps D10 and is now the same rule for both adapters (before, the CLI failed on it). `Change` moves here from `hub.rs`, and `hub::Change` stays as a re-export.
- Each setter gets a trailing `via: Via` and records its own changes. Return types do not change (`Vec<Change>` or the existing value):
  - `hub::set_general`, `hub::set_workflow` (group `general`, `workflow`)
  - `repos::add_hub`, `edit_hub`, `delete_hub` (group `repos`, key = repo name, only when old ≠ new, as `put_repos` does today); `repos::check` (new, §R7)
  - `ai::set_active`, `upsert_profile`, `delete_profile`, `set_key`, `remove_key` (group `ai`)
  - `github::set_method`, `set_token`, `remove_token`, `switch_account`, `logout_account`, and device login success (group `github`)
  - `config::set` when `config::hub_mode(root)` (group `agents`, key `<agent>.model`)
  - `extension::save_hub`: its `extensions-audit.jsonl` line gains `via`. The file stays separate (plan: `{layer, kind, name, revision, actor, at}`).
  - Machine scope: `home::remove_missing` (group `registry`), `home::set_port` (group `access`, key `port`), `home::rotate_token` (group `access`, key `token`, new value `"token rotated"`). These three take `via`. Token rotation now always audits to the machine file. It used to go to the active hub's file only in hub mode.
- Secrets: the existing change values are already `"set"`, `"replaced"` and `"removed"`. The audit test checks the files for every secret used.
- Deleted: `http.rs` `audited()` and `hub_write`'s audit call. In `admin.rs`, the three `for (key, old, new) in changes { hub::audit(..) }` loops. `hub::audit` itself.

#### R7 views and orchestration in core
| New core function | Replaces | Notes |
|---|---|---|
| `task::detail(hub, id) -> Result<Value, task::Error>` | `get_hub` `["api","tasks",id]` (`http.rs:680-703`) | `show` plus `intents_detail` with stage, status, repos and runner state |
| `runner::view(hub, id) -> Value` | `runner_view` (`http.rs:769`) | same JSON |
| `intent::detail(hub, id) -> Result<Value, String>` | `get_hub` `["api","intents",id]` (`http.rs:704-730`) | per-row `policy, revision, extensions, ext_stale` filled with null, `repos[]` with `pr`/`ci`/`pr_error` null, `runner` |
| `ai::view(hub, home, base_env, kc) -> Result<Value, String>` | `get_ai` (`http.rs:787`) | `env_preview` (secrets as `last4`), `env_error`, `warn_machine_unverified` |
| `ai::agents_view(hub) -> Result<Value, String>` | `get_agents` (`http.rs:888`) | `resolved`, `resolved_source` |
| `github::machine_env(home, base_env)`, `github::hub_env(hub, home, base_env, kc) -> Result<Env, String>` | `machine_env`, `gh_env` (`http.rs:905-917`) | read the board token from `home::token` to scrub it, as `child_env` does |
| `github::view(hub, home, base_env, kc, gh) -> Value` | `get_github` (`http.rs:953`) | `b.warn` when expiry ≤ 7 days |
| `pub fn github::valid_login(&str) -> bool` | inline closure in `put_github` (`http.rs:1026`) | already private in core; made public. `switch_account` and `logout_account` refuse an invalid login with `(400, "login")` |
| `github::switch_account(hub, gh, env, login, via)`, `github::logout_account(hub: Option<&Path>, gh, env, login, via)` | `put_github` switch and logout, `admin.rs` logout | status before and after, the switch or logout, then the audit |
| `github::test(hub, home, base_env, kc, gh, pasted: Option<&str>) -> Result<TokenInfo, (u16, String)>` | `post_github_test` (`http.rs:972`) | saves the check only for the saved token |
| `repos::check(hub, home, base_env, kc, gh, name, via) -> Result<Vec<Change>, (u16, String)>` | `post_repos_check` (`http.rs:920`) | `404 no_repo`, `409 no_token` (no `gh` run), `502 gh_failed` |

`http.rs` handlers keep only body-shape checks (`keys`, `shape`), the call, and the mapping from status and code to `Response`. The `/api` JSON does not change.

#### R8 device login (`crates/core/src/device_login.rs`)
```rust
pub struct View { pub state: State, pub code: Option<String>, pub url: Option<String>, pub message: Option<String> }
pub enum State { Idle, Waiting, Done, Error }   // serialized lower-case, as today
pub enum StartError { Running { code: String, url: String }, Cancelled, Gh(String) }
pub fn start(gh: &Path, env: &[(String, String)], detach: bool) -> Result<View, StartError>
pub fn poll(hub: Option<&Path>, gh: &Path, env: &[(String, String)], via: Via) -> View
pub fn cancel() -> View
```
- These are the `Flow`, `LOGIN`, `LOGIN_GEN`, `LOGIN_STARTING`, `Starting`, `login_waiter` and `login_view` code moved from `http.rs:1047-1200`, with the same rules. `poll` writes the `account` audit once, after the first `Done`.
- `github::login_device(bin, env, detach: bool)`: `process_group(0)` only when `detach` is set.
- The timeout stays at 900 s. In debug builds (`cfg!(debug_assertions)`), `DTECH_AIDLC_LOGIN_TIMEOUT_MS` overrides it, so CLI integration tests can reach expiry. This follows the `DTECH_AIDLC_FAKE_KEYCHAIN` pattern (ignored in release).
- Web: `post_login` maps to `start(.., true)`, `get_login` to `poll(.., Via::Board)`, `delete_login` to `cancel()`. CLI: `admin.rs` `github login --device` as in §3 answer 2.
- Core tests that use the process-global flow are serialized with one test mutex, as `LOGIN_TEST` does today.

#### R9 CLI commands (`crates/cli`)
- `src/main.rs`:
  - `Args::parse` value flags: add `--github`, `--path`, `--default-branch`, `--gates`, `--max-parallel`, `--stage-timeout`. Bool flag: `--dry-run`.
  - New `run()` arms delegate to the new `src/settings.rs`: `settings general|workflow`, `repos add|edit|delete|check`, `extensions list|show|save`, `intent run|retry`, `registry [remove <name>]`, `port [<n>|default]`.
  - `status <id>` in a hub (`hub::find(home, root) == Some(root)`) returns `intent::detail` plus `pr_status::attach(.., max_age 0)`. In Mode 1, `intent::status` is unchanged.
  - `render` gets a `("repos", Array)` arm: one line per repo, `  <name>  <branch>  PR #<n> <state> <url>  CI <ci>`, or `no PR`, or `PR status unavailable: <pr_error>`.
  - `HELP` lists every new command.
- `src/settings.rs` (new): one function per command. Each resolves the hub with `home::active_hub(roots, --hub)`, as `admin::hub_ctx` does, calls the core function from §4 with `Via::Cli`, and returns the `Value` that `main` prints. Partial flags are merged with the current values (`settings workflow --max-parallel 2` keeps the gates and the timeout). `--gates` takes `stage=policy` pairs. Content and JSON input come from stdin, with the `extension::CONTENT_MAX` limit. Exit codes: 0 on success, 1 on failure, 2 on a usage error.
- `src/admin.rs`: add `github switch <login>`, `github test [--stdin]`, `github login --device`, `ai profile set <name>` (JSON object on stdin), `ai profile delete <name>`. `ai status` and `github status` print `ai::view` and `github::view` (`--json` prints the raw view). `config model` in a hub prints `ai::agents_view`.

#### R11 PR and CI (`crates/core/src/pr_status.rs`)
```rust
pub enum Ci { None, Pending, Pass, Fail }       // serialized lower-case
pub fn classify(rollup: &[Value]) -> Ci         // pure
pub fn attach(detail: &mut Value, hub: &Path, gh: &Path, env: &[(String, String)], max_age: Duration)
```
- For each `detail["repos"][i]` (the frozen rows: `name`, `branch`), find the hub repo's `github` slug. If none is found, `pr_error = "repo not in hub"`. Otherwise call `github::gh(.., ["pr","list","--repo",slug,"--head",branch,"--state","all","--limit","1","--json","number,url,state,statusCheckRollup"])` with a 10 s limit.
- `github::ALLOWED` adds `("pr", "list")` only. `pr merge` stays off the list, and the module doc changes to say "read-only `pr list`; the hub never merges".
- Mapping: `[]` gives `pr: null, ci: null, pr_error: null` ("no PR"). Otherwise `pr = {number, url, state}` with `state` in `open|merged|closed`. `url` is accepted only when it starts with `https://github.com/`; any other value is a `pr_error` (trust boundary: gh output reaches an `href`). `ci = classify(statusCheckRollup)`:
  - empty: `none`
  - any conclusion in `FAILURE|TIMED_OUT|CANCELLED|ACTION_REQUIRED|STARTUP_FAILURE`, or a state in `FAILURE|ERROR`: `fail`
  - any check not yet completed (status not `COMPLETED`, or state `PENDING|EXPECTED`): `pending`
  - otherwise: `pass`
- A `gh` error (non-zero exit, timeout, bad JSON) sets `pr_error` to its first line, masked with `util::mask_secrets`. An env error (method B without a token) sets `pr_error = "no token"` and no `gh` runs.
- Cache: `static CACHE: Mutex<HashMap<(PathBuf, String), (Instant, Value)>>`, keyed by hub and `slug@branch`, used when `max_age > 0`.
- Web `get_hub` for `["api","intents",id]`: `intent::detail` plus `attach(.., github::hub_env(..), 60 s)`. `get_hub` gets `&Ctx` for tools and env.
- Board `crates/web/src/app/board.rs:771`: the PR cell is a link `<a href={url} target="_blank" rel="noopener noreferrer">#{number} {state}</a>`, or `no PR`, or `unavailable` with the error as `title`. The CI cell shows `ci`, or `-`.
- `tests/fixtures/fake-gh.sh`: a new case `"pr list --repo"` prints `__DIR__/gh.pr.<owner>-<repo>` when that file exists, else `[]`. An optional `__DIR__/gh.pr.fail` makes it exit 1 with `fake: pr list failed`.

### 6. Data changes
- `settings-audit.jsonl` line: gains `"via": "cli"|"board"`. Old lines without `via` remain valid.
- New `<home>/settings-audit.jsonl` for machine-scope writes: registry, port, token.
- `extensions-audit.jsonl` line: gains `via`.
- `intents/<id>/runs/settings.json`: `permissions.deny` loses every `Write(...)`.
- `runner.json`: on `serve` stop, running entries become `blocked` with reason `stopped: dtech-aidlc-web exited`. The existing state values are reused.
- `/api/intents/<id>` `repos[]`: `pr` (object or null), `ci` (enum or null), and the new key `pr_error` (string or null). In P3a, `pr` and `ci` were always null.
- No new files in intent folders; the PR cache is in memory.
- Workspace version `2.19.0`.

### 7. `/api` contract
- Added routes: **none**.
- Added fields: `repos[].pr` and `repos[].ci` now carry values, and `repos[].pr_error` is new, all on `GET /api/intents/<id>`.
- The method table moves into data with the same answers.
- Every other route's status codes and bodies stay as they are. The existing `http.rs` route tests are the contract guard and are kept, moved only where the code moved.

### 8. Tests and where they live (clean-test)
- **Core unit tests** use fakes (`Keychain::Fake`, fake `gh` path, temp dirs, injected `now_ms`): `audit`, `device_login`, `pr_status::classify` (a table), `attach` (fake gh), the views, `repos::check`, the `save_hub` symlink cases, `spawn::settings_denies`, `kill_group`.
- **CLI integration tests**: `tests/parity.rs` (new, `#![cfg(unix)]`, registered in `crates/cli/Cargo.toml`) runs the binary through `common::cli` with a temp `DTECH_AIDLC_HOME`, a temp hub, the fake `gh` and the fake keychain. `tests/runner.rs` gets the R1 tests.
- **Web**: route tests in `http.rs` and the parity check. `crates/web/tests/serve.rs` gets `no_run_spawns_nothing` and `stop_kills_sessions_{term,int}`. `server.rs` gets the `WriteStall` unit test over `tokio::io::duplex(64)`.
- Test names follow `<unit>_<condition>_<expected>`. The Ubuntu bug is fixed test-first, on Linux.

### 9. AC-RUN-04 verification procedure (slice 1, before anything else)
No real home, keychain, AI key or real `claude` is needed for V1 and V2:
- **V1 (unit):** `cargo test -p dtech-aidlc-core spawn::tests::settings_denies`.
- **V2 (fake claude, strict like the real one):**
  - `cargo test -p dtech-aidlc --test runner fake_claude_rejects_write_denies`: the fixture self-test. A settings file with one `Write(//x)` deny makes the fake exit 1 with the real message, which proves the guard bites.
  - `cargo test -p dtech-aidlc --test runner plan_completes_with_edit_only_denies`: a temp `DTECH_AIDLC_HOME` and a temp hub run one intent through Plan with the fake in `happy` mode. `intent.md` exists, Plan is reported, and `calls/1/settings.json` holds no `Write(`. The full `cargo test -p dtech-aidlc --test runner` (`delegated_flow_to_done` and the rest) also passes under the strict fake.
- **V3 (manual, real `claude -p`, done by the human at Test and recorded in the test report):**
  1. Set up a throwaway hub: `export DTECH_AIDLC_HOME=$(mktemp -d)/home`, `dtech-aidlc init --hub $T/hub`, `cd $T/hub`, `dtech-aidlc task new "probe"`, `dtech-aidlc start "probe" --task <task>`.
  2. Run `dtech-aidlc hub run` with the machine AI profile (the human's own `claude` login) until Plan reports. Expected: no "is not matched by file permission checks" line in `intents/<id>/runs/*.log`, `intent.md` written, Plan reported.
  3. In the same hub, run `claude -p --settings intents/<id>/runs/settings.json "run: dtech-aidlc approve <id> plan"` and the same with `"run: gh pr merge 1"`. Expected: both are refused by permission rules.

  V3 is the only step that uses a real model, and it never touches the human's real `~/.dtech-aidlc` or hubs.

## Diagrams

Use case: who does what across the two adapters and the runner.

```mermaid
flowchart LR
    CLIUser([Hub user in a terminal])
    BoardUser([Board user in the browser])
    Agent([claude -p session])
    GH[(GitHub via gh)]
    subgraph Core["dtech-aidlc-core"]
        UC1[Change a setting, audited]
        UC2[Device-code sign-in]
        UC3[See PR and CI per repo]
        UC4[Run or Retry an intent]
        UC5[Save a hub extension]
        UC6[Run a stage under deny rules]
    end
    CLIUser --> UC1 & UC2 & UC3 & UC4 & UC5
    BoardUser --> UC1 & UC2 & UC3 & UC4 & UC5
    Agent --> UC6
    UC2 --> GH
    UC3 --> GH
```

Sequence: a setting write, audited in core for both adapters (R6, R9).

```mermaid
sequenceDiagram
    participant B as Board (http.rs put_general)
    participant C as CLI (settings.rs settings general)
    participant H as hub::set_general
    participant A as audit::record
    participant F as settings-audit.jsonl
    B->>H: set_general(hub, name, description, Via::Board)
    C->>H: set_general(hub, name, description, Via::Cli)
    H->>H: config::validate, write config.json
    H->>A: record(Scope::Hub(hub), "general", changes, via)
    A->>F: append {group,key,old,new,actor:"local",via,at}
    H-->>B: Vec<Change>
    H-->>C: Vec<Change>
```

Sequence: CLI device-code sign-in (R8).

```mermaid
sequenceDiagram
    participant U as User
    participant C as CLI admin.rs github login --device
    participant D as device_login
    participant G as github::login_device (gh auth login --web)
    participant A as audit::record
    C->>D: start(gh, env, detach=false)
    D->>G: spawn gh, read code and URL
    G-->>D: code AB12-CD34, url
    D-->>C: View{Waiting, code, url}
    C-->>U: Open URL, enter code (Enter cancels)
    loop every 1 s
        C->>D: poll(hub, gh, env, Via::Cli)
        alt gh exited 0
            D->>A: record(Hub, "github", account old to new)
            D-->>C: View{Done}
        else timeout reached
            D->>G: stop_login
            D-->>C: View{Error, "timed out"}
        end
    end
    opt user presses Enter
        C->>D: cancel()
        D->>G: stop_login (kill and reap)
        D-->>C: View{Idle}
    end
```

Sequence: PR and CI on the board and in `status <id>` (R11).

```mermaid
sequenceDiagram
    participant W as Board GET /api/intents/id
    participant S as CLI status id
    participant I as intent::detail
    participant P as pr_status::attach
    participant K as CACHE (in memory)
    participant G as github::gh pr list
    W->>I: detail(hub, id)
    I-->>W: rows, repos[] (pr, ci, pr_error null), runner
    W->>P: attach(detail, hub, gh, hub_env, 60 s)
    S->>I: detail(hub, id)
    S->>P: attach(detail, hub, gh, hub_env, 0 s)
    loop each frozen repo
        P->>K: fresh entry for slug@branch?
        alt hit within max_age
            K-->>P: cached pr, ci
        else miss
            P->>G: pr list --repo slug --head aidlc/id --json number,url,state,statusCheckRollup
            G-->>P: [] or [pr] or error
            P->>P: classify(rollup), check url prefix
            P->>K: store
        end
    end
```

Sequence: `serve` start (with and without `--no-run`) and stop (R5).

```mermaid
sequenceDiagram
    participant O as Operator
    participant M as monitor::run
    participant R as runner_loop::run_until
    participant X as claude -p process group
    O->>M: dtech-aidlc-web [--no-run]
    alt --no-run
        M-->>O: runner: not started (--no-run)
    else runner on
        M->>R: thread(run_until, stop flag)
        R->>X: spawn queued session (own pgid)
    end
    O->>M: SIGTERM or Ctrl-C
    M->>M: tokio::signal resolves, stop accepting
    M->>R: stop = true, join
    R->>X: kill_group(pgid): TERM, wait, KILL
    R->>R: runner.json: blocked "stopped: dtech-aidlc-web exited"
    M-->>O: monitor: stopped (exit 0)
```

Sequence: a runner spawn with Edit-only denies (R1).

```mermaid
sequenceDiagram
    participant R as runner_loop::try_start
    participant S as spawn::settings_json
    participant F as runs/settings.json
    participant C as claude -p (real or fake strict)
    R->>S: settings_json(home, hub, stage, clones)
    S-->>R: deny = Bash(gate cmds), Bash(token), Bash(gh pr merge), Read(token), Edit(//hub paths), Edit(//clones at Plan and Design)
    R->>F: write
    R->>C: --settings runs/settings.json
    C->>C: every path deny is Edit or Read, no rejection
    C-->>R: Plan artifact written, report
```

Class view of the changed core modules (only what changes).

```mermaid
classDiagram
    class audit {
        +enum Via: Cli, Board
        +enum Scope: Hub(path), Machine(path)
        +record(scope, group, changes, via)
    }
    class device_login {
        +start(gh, env, detach) Result~View,StartError~
        +poll(hub, gh, env, via) View
        +cancel() View
    }
    class pr_status {
        +enum Ci: None, Pending, Pass, Fail
        +classify(rollup) Ci
        +attach(detail, hub, gh, env, max_age)
    }
    class parity {
        +ROWS: Row[]
        +missing(routes, rows) String[]
    }
    class github {
        +view() Value
        +hub_env() machine_env()
        +switch_account() logout_account() test()
        +valid_login(s) bool
    }
    class setters {
        hub::set_general / set_workflow
        repos::add_hub / edit_hub / delete_hub / check
        ai::set_active / upsert_profile / delete_profile / set_key / remove_key
        github::set_method / set_token / remove_token
        home::remove_missing / set_port / rotate_token
        config::set
    }
    setters --> audit : record
    device_login --> audit : record on Done
    device_login --> github : login_device / stop_login
    pr_status --> github : gh pr list
```

State: one device-code flow inside one process (R8). The states are unchanged from P2c, and the diagram records them now that they live in core.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Starting: start
    Starting --> Waiting: gh printed code
    Starting --> Idle: cancel during start (409 sign_in_cancelled)
    Starting --> Idle: gh failed (502)
    Waiting --> Done: gh exit 0 (audit once)
    Waiting --> Error: gh exit non-zero or timed out
    Waiting --> Idle: cancel
    Done --> Idle: cancel or next start
    Error --> Idle: cancel or next start
```

ER: no table or schema change. The data changes are added JSON fields (§6).

## Acceptance criteria

Intent signals trace: S1 → AC22; S2 → AC16, AC17, AC19; S3 → AC15, AC16; S4 → AC21; S5 → AC20; S6 → AC23, AC24, AC25, AC26; S7 → AC1, AC2, AC3; S8 → AC13, AC14; S9 → AC12; S10 → AC6 to AC11; S11 → AC4, AC5; S12 → AC27, AC28.

- **AC1 (R1)**
  - Command: `cargo test -p dtech-aidlc-core spawn::tests::settings_denies`.
  - Expected: passes. In the deny list for each stage, no rule starts with `Write(`, and every rule matches `^(Bash|Read|Edit)\(`. Each of the nine hub paths is `Edit(//w/hub/.dtech-aidlc/<f>)`. Plan and Design have exactly one `/w/clones/a` rule; Build and Deploy have none. The six gate commands, `token`, `gh pr merge` and both token `Read` rules are present.
- **AC2 (R1)**
  - Command: `cargo test -p dtech-aidlc --test runner`.
  - Expected: passes, including:
    - `fake_claude_rejects_write_denies`: given a settings file with `Write(//x)`, the fake exits 1 and stderr holds `is not matched by file permission checks`.
    - `plan_completes_with_edit_only_denies`: given a temp home and hub with one queued intent at Plan and the fake in `happy` mode, when the runner ticks until the session exits, then `intent.md` exists and Plan is `ready` or approved. The session's `settings.json` holds no `Write(`, and the run log holds no `is not matched by file permission checks`.
- **AC3 (R1, manual)**
  - Given the V3 procedure (§9) on a throwaway home and hub with real `claude -p`, when Plan runs, then:
    - no "is not matched by file permission checks" message appears;
    - `intent.md` is written and Plan is reported;
    - the gate command and `gh pr merge` are refused.
  - The test report records the commands and output.
- **AC4 (R2)**
  - Given the P3b PR, when CI runs, then `build-test (windows-latest)`, `build-test (macos-latest)` and `build-test (ubuntu-latest)` are green, including `runner_loop::tests::wait_probe_kills_on_error` on Ubuntu. The run links go in `review.md`.
  - The `kill_group` change comes with a test that failed on Linux before the fix (evidence in `plan.md` or the test report).
- **AC5 (R2)**
  - Given a non-unix build, when `Keychain::from_env` runs without the fake keychain, then it returns `Missing` with the "no OS keychain on this platform" message. This is a `#[cfg(not(unix))]` unit test that runs on the Windows leg.
  - Command: `rg -n 'os::unix' crates --glob '*.rs'` shows each hit under a `cfg(unix)` item or module (Build-stage review list).
- **AC6 (R3)**
  - Command: `cargo test -p dtech-aidlc-web write_stall`. Expected: given a `WriteStall` over `tokio::io::duplex(64)` whose reader never reads, a 4 KiB write fails with `TimedOut` within 2 s.
  - Probe at Test, with the site embedded: 16 clients request `/pkg/dtech-aidlc-web.wasm` and never read. Within 3 s a 17th request gets 200, not 503. The output is recorded.
- **AC7 (R3)**
  - Given 16 held connections plus 40 over-cap connections that each send a full request, when the server answers, then every over-cap client that gets a reply gets `503 busy` with the security headers. At most `BUSY_WRITERS` busy tasks exist at once, checked by a counter in the test build.
- **AC8 (R3)**
  - Command: `cargo test -p dtech-aidlc-web site_complete`. Expected: `["a.js"]` → false, `["a.js","a.wasm"]` → false, `["a.js","a.wasm","a.css"]` → true, `[]` → false.
- **AC9 (R3)**
  - Command: `cargo test -p dtech-aidlc-web compact`. Expected: `compact(-0.0) == "0"`, `compact(0.0) == "0"`, `compact(-1500.0) == "-1.5K"`.
- **AC10 (R3)**
  - Command: `grep -c CssStyleDeclaration crates/web/Cargo.toml`. Expected: `0`.
  - Commands: `cargo leptos build --release` and the wasm clippy from `ci.yml`. Expected: both pass.
- **AC11 (R3)**
  - Given the test report, then each of the nine P3a `review.md` findings has a line:
    - write timeout, busy, `build.rs`, `compact`, web-sys feature: closed, with the AC6 to AC10 evidence;
    - hyper 400/431 headers, Trusted Types, CI checksums (if not closed), AC12/AC13 scope: accepted by the user, with the reason.
- **AC12 (R4)**
  - Command: `cargo test -p dtech-aidlc-core extension::tests::save_hub_refuses_symlinked_dirs`.
  - Expected: given `.dtech-aidlc/agents` as a symlink (a) to an existing directory outside the hub and (b) to a missing path outside the hub, and the same for `templates`, when `save_hub` runs with valid content, then it returns `(409, "extension_unsafe", _)`. The outside directory holds no new file, and in case (b) the path still does not exist. No audit line is written.
- **AC13 (R5)**
  - Given a temp home, a hub with one queued intent and `DTECH_AIDLC_CLAUDE` set to the fake, when `dtech-aidlc-web --no-run` runs for 3 s, then the fake's `calls/` folder does not exist, `runner.json` is still `queued`, and stderr holds `runner: not started (--no-run)` (`crates/web/tests/serve.rs` `no_run_spawns_nothing`).
- **AC14 (R5)**
  - Given the same fixture with the fake in `sleep` mode and the runner on, when the session has spawned (its pid is in `runner.json`) and `serve` gets SIGTERM, then `serve` exits 0 within 10 s, `ps -A -o pgid=,stat=` lists no live member of that pgid, and `runner.json` is `blocked` with reason `stopped: dtech-aidlc-web exited`.
  - The same holds for SIGINT (tests `stop_kills_sessions_term` and `stop_kills_sessions_int`).
- **AC15 (R6)**
  - Command: `cargo test -p dtech-aidlc-core audit::tests::every_setter_audits_once`.
  - Expected: given a temp hub and home with the fake keychain, when each setter runs once with a real change, then each matching file holds exactly one new line per change, with the right `group` and `key`, `actor: "local"` and `via: "cli"`:
    - in the hub file: general, workflow, repos add, edit and delete, repos check, AI active, upsert, delete, set-key and remove-key, GitHub method, token, remove-token, switch and logout, device-login done, config model;
    - in `extensions-audit.jsonl`: extensions save;
    - in `<home>/settings-audit.jsonl`: registry remove, port, token rotate.
  - A no-op write adds no line. No audit file contains any secret string used in the test (`sk-test-SECRET-5678`, `github_pat_TEST_SECRET_9877`, the board token).
- **AC16 (R6, R7)**
  - Command: `rg -n 'fn audited|hub::audit|struct Flow|static LOGIN|fn runner_view|intents_detail|fn login_waiter' crates/web/src crates/cli/src`. Expected: no match.
- **AC17 (R7)**
  - Command: `cargo test -p dtech-aidlc-core`. Expected: passes, with one test or more per moved item:
    - `task::detail`: an intent row with stage, status, repos and runner; unreadable gives `"status":"unreadable"`.
    - `runner::view`: an unmanaged intent gives null.
    - `ai::view`: the API key shows as `****<last4>`; `warn_machine_unverified` is true for a machine profile without an all-ok test and false after one.
    - `ai::agents_view`: `inherit` resolves through the active profile.
    - `github::view`: `b.warn` is true at 7 days and false at 8.
    - `github::valid_login`: rejects `""`, `a b` and 40 characters; accepts `bob-1`.
    - `repos::check` with fake gh: `acme/a` gives `push` with branch `main` and one audit line; method B without a token gives `(409, "no token")` and `gh.log` is empty.
- **AC18 (R7)**
  - Command: `cargo test -p dtech-aidlc-web`. Expected: every existing `/api` route test passes with unchanged status codes and bodies (contract guard).
- **AC19 (R8)**
  - Command: `cargo test -p dtech-aidlc-core device_login`.
  - Expected: with fake gh (`gh.login.exit`, `gh.login.delay`):
    - exit 0 gives `Done` and exactly one `account` audit line after two `poll` calls;
    - exit 1 gives `Error` with `fake: login failed`;
    - timeout gives `Error` "timed out" and the gh process is gone;
    - `cancel` while waiting gives `Idle` and the gh process is reaped;
    - a second `start` while waiting gives `StartError::Running` with the code.
- **AC20 (R8)**
  - Command: `cargo test -p dtech-aidlc --test parity github_login_device`. Expected, each with the fake gh:
    - (a) success: stdout holds `AB12-CD34` and `https://github.com/login/device`; exit 0; `signed in as bob`.
    - (b) `DTECH_AIDLC_LOGIN_TIMEOUT_MS=1500` with `gh.login.delay` 5: exit 1, `expired`.
    - (c) a newline written to stdin after the code line: exit 1, `cancelled`.
    - In each case no fake-gh process is left (pid recorded by the fake).
    - `--json` prints one object with `state`.
- **AC21 (R9)**
  - Command: `cargo test -p dtech-aidlc --test parity`.
  - Expected: one test per new command (`settings general`, `settings workflow`, `repos add|edit|delete|check`, `ai profile set|delete`, `github switch|test`, `extensions list|show|save`, `intent retry|run`, `registry remove`, `port`). Each asserts the exit code (0 on success, 1 on a core refusal, 2 on bad usage), that the `--json` stdout parses and has the expected keys, and the resulting file state: `config.json`, `repos.json`, `ai` keys in `config.json`, `runner.json`, `app.json`, the registry, or the extension file.
  - `dtech-aidlc help` stdout contains each command.
- **AC22 (R10)**
  - Command: `cargo test -p dtech-aidlc-web parity`. Expected: `parity::missing(METHODS, ROWS)` is empty, and `parity::missing` on a synthetic route list with an extra `PUT /api/x` returns `["PUT /api/x"]`.
  - Command: `cargo test -p dtech-aidlc --test parity help_lists_parity_rows`. Expected: every `ROWS[i].cli` other than `none` appears in `help`.
  - The table in Design §4 equals `ROWS` (checked at review).
- **AC23 (R11)**
  - Command: `cargo test -p dtech-aidlc-core pr_status`.
  - Expected: `classify` table: `[]` → none; all `SUCCESS` → pass; one `IN_PROGRESS` → pending; one `FAILURE` among successes → fail; a status context `ERROR` → fail.
  - Expected for `attach` with fake gh:
    - no PR gives `pr: null, ci: null, pr_error: null`;
    - a URL `http://evil` gives `pr: null` and `pr_error` set;
    - `gh.pr.fail` gives `pr_error: "fake: pr list failed"`;
    - with `max_age` 60 s, a second call adds no `pr list` line to `gh.log`; with 0 s it adds one.
- **AC24 (R11)**
  - Given a hub intent with frozen repos `a` (`gh.pr.acme-a` = PR 12, open, rollup all SUCCESS) and `b` (no file), when `GET /api/intents/<id>` runs (route test), then `repos` holds two rows:
    - `{"name":"a","branch":"aidlc/<id>","pr":{"number":12,"url":"https://github.com/acme/a/pull/12","state":"open"},"ci":"pass","pr_error":null}`;
    - `{"name":"b",…,"pr":null,"ci":null,"pr_error":null}`.
  - The status is 200.
- **AC25 (R11)**
  - Given the AC24 fixture, when `dtech-aidlc status <id>` runs in the hub, then stdout has a line holding `a`, `aidlc/<id>`, `PR #12 open`, the URL and `CI pass`, and a line holding `b` and `no PR`. The exit code is 0.
  - With `--json`, the `repos` rows equal AC24's.
- **AC26 (R11)**
  - Given a Mode 1 repo with an intent, when `dtech-aidlc status <id> --json` runs with the fake gh on PATH, then the output equals the 2.18.0 output for the same state (no `runner`, `pr` or `pr_error` keys added) and `gh.log` does not exist.
- **AC27 (R12)**
  - Commands: `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`. Expected: both pass.
  - Command: `grep '^version = "2.19.0"' Cargo.toml`. Expected: matches.
  - Command: `rg -n 'Write\(path\)|save_hub. checks only|Keychain code is unix-only|GitHub status pill missing' docs/brd`. Expected: no open-gap rows. Each is closed, or its row is reworded to the decision (Windows: no keychain by decision; `hub run` Ctrl-C ceiling listed).
  - Expected: CHANGELOG 2.19.0 lists the new CLI commands, `--no-run`, the added `/api` fields and "no routes added".
- **AC28 (R12)**
  - Given the P3a route list, when the routes in `METHODS` are compared with it, then no route was added or removed. The only response change is the R11 `repos[]` fields (`git diff` of the `METHODS` table against the old `allowed()` arms, checked at review).

## Risks

- **critical — security: deny rules are a guard against mistakes, not a sandbox (R1).** `Edit(path)` stops Claude's file tools only. An agent can still write `config.json` or `state.json` through `Bash` (`echo > …`), as BRD 08 §12 already says. The change fixes a blocker (the real run stopped at Plan). It does not make the runner a security boundary. A human should confirm V3 (AC3) before treating hub mode as usable.
- **critical — security: the Plan run may still stop for another reason.** The evidence shows the deny-rule rejections and a session that did no work, but it does not prove the rejections caused the stop. If V3 still stops at Plan after R1, the Build or Test stage reports it with the log. It does not patch around it.
- **regulated — audit trail (R6).** Settings audit is the record of who changed hub behaviour. Moving it into core changes three things:
  1. An audit append failure no longer fails a CLI command; it is logged, as the web already does (D10).
  2. Token rotation now audits to `<home>/settings-audit.jsonl`, not the hub file. Anyone reading the hub file for rotations must read the machine file.
  3. Lines gain `via`, and readers that do strict matching must accept the new key.

  No secret may appear in any line. AC15 checks this with the real secrets used in the test.
- **critical — secrets (R8, R9).**
  - `ai profile set`, `ai set-key`, `github set-token` and `github test --stdin` read secrets from stdin. A TTY echoes them; the help text already warns "pipe it".
  - Device login output carries only the one-time code.
  - `pr_error` text from gh goes through `util::mask_secrets`.
  - `github::hub_env` is the same env that today's Check access uses (the board token is scrubbed).
- **critical — security: extension writes (R4).** The guard runs before `create_dir_all`, so a dangling symlink can no longer create a folder outside the hub. A same-user process can still swap a folder in between the check and the write (TOCTOU). That is the existing accepted risk in BRD 12; the revision check and stale marking catch it later.
- **security: PR URL into the board (R11).** gh output is untrusted. Only `https://github.com/` URLs become an `href`, and links get `rel="noopener noreferrer"`. `gh pr list` is added to the allowlist, and `pr merge` stays refused both by the allowlist and by the session deny rule.
- **security: availability (R3).** The write-stall timeout and the busy bound restore the old server's protection against a local slow reader. The 400/431 responses without security headers are empty-bodied and loopback only. They are proposed for user acceptance, not fixed.
- **data (R5).** On `serve` stop, a running session is killed mid-stage and marked `blocked`, the same as today's restart recovery. Partial artifacts stay in the worktree for Retry. Ctrl-C in `hub run` still leaves its sessions running (known gap, BRD 08).
- **compatibility.**
  - `/api`: no routes are added and the fields are additive (`pr_error` is a new key). The P3a Leptos client treats unknown keys as data, and `board.rs` changes in the same release.
  - CLI: existing commands keep their text and JSON. `status <id>` inside a hub gains `runner`, row `policy`/`revision`/`extensions`/`ext_stale` and `repos[].pr`/`ci`/`pr_error` keys (additive). Mode 1 output is unchanged (AC26). `ai status`, `github status` and, in a hub, `config model` print the richer views, also additive.
  - Setter signatures gain `via`. These are internal crates only (`publish = false`).
  - Cargo: tokio's `signal` feature adds `signal-hook-registry` to the dependency tree. `Cargo.lock` changes, and the new crate is reviewed at Deploy.
- **compatibility: Windows (R2).** Unix-only tests are skipped on Windows, so the Windows leg proves the build and the portable tests, not the runner. Unknown Windows test failures (paths, line endings) may show up once the leg compiles. Each one is fixed or, if it is unix-only by nature, gated, and listed in `plan.md`. If the leg cannot go green without a native runner, Build stops and reports. It does not drop the leg.
- **PR/CI buildability.** Buildable as designed. `gh pr list --json statusCheckRollup` is a stable gh feature, and the fake `gh` needs one new case. The design adds no `/api` routes and no state files. The remaining risk is GitHub API rate use: at most one call per repo per minute per `serve` process.
- **scope.** This intent is large: 10 slices touch about 25 files. The build order keeps slices 1 to 5 independent, so the blockers (hub mode, red CI) land first, even if the later parity slices need another iteration.

## Skills applied

- **rust-engineering:**
  - core holds the logic, and the cli and web binaries stay thin;
  - errors are typed `(status, code)` in core, and messages appear at the binary edge;
  - data goes to stdout and diagnostics to stderr, with `--json` on every new command and exit codes 0, 1 and 2;
  - server-only crates stay behind `ssr`;
  - the gate is `fmt`, `clippy -D warnings`, `test` and `cargo leptos build --release`.

  Deviation, accepted and not widened: the CLI stays hand-parsed (`Args`, `admin.rs`) and is not moved to clap, because a parser migration is outside this intent.
- **clean-architecture:**
  - CLI and web are two adapters over the same core functions, the parity table makes that checkable, and no rule is duplicated;
  - views, orchestration and audit move inward into core;
  - no layers or port traits are added beyond what the change needs (existing seams: `Tools`, `Keychain::Fake`, injected time).
- **clean-code:**
  - names reveal intent (`device_login`, `pr_status`, `audit::Via`);
  - enums replace strings and flags (`Via`, `Scope`, `Ci`, `State`);
  - the duplicated helpers are deleted (`audited()`, manual audit loops, the inline login check, the `Flow` statics in the web crate);
  - comments say why (Edit-only denies, zombie liveness, the 60 s cache);
  - there are no drive-by changes.
- **clean-test:**
  - behaviour is tested through public functions and the CLI binary;
  - fakes stand in for `gh`, `claude` and the keychain, and no real network, model or keychain is used (except the one manual V3 run, by the human);
  - test names follow `<unit>_<condition>_<expected>`;
  - the bug fixes start from a failing test (the Ubuntu `kill_group`, the AC-RUN-04 strict fake, the AC-EXT-05 symlinks);
  - each acceptance criterion names the behaviour it proves.

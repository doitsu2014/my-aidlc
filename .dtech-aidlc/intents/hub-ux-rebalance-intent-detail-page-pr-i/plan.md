# Plan: Hub UX rebalance, blocked-intent display, Admin → Tools

Source: [spec.md](spec.md). Skills applied: rust-engineering, clean-code, clean-architecture, clean-test (from `.dtech-aidlc/agents/dtech-aidlc-builder.md`). The repo has **no `CLAUDE.md`** (checked `git ls-files`). The gate commands come from spec R15, `.github/workflows/ci.yml` and rust-engineering.

Build order is **A → B → C**, as in the spec. Each step writes its failing test first, then the change, then runs the narrowest test command. Each step is one commit: `hub-ux-rebalance-intent-detail-page-pr-i <step>: <intent>`. Only source files change. The intent directory is not part of the diff evidence.

## Steps

### Resolved spec inconsistencies (reviewer notes; the acceptance criteria win where they agree)

1. **`CommandRunner::run` form.** It takes the program and its args: `fn run(&self, program: &Path, args: &[&str], limit: Duration) -> CommandOutput` (as in Interfaces and AC-C12). R14's `run(&self, cmd: &FixedCommand, ..)` is not used. `run_action` calls `runner.run(Path::new(step.program), step.args, STEP_LIMIT)`.
2. **`Toolbox::start` argument order** is `(hub, action)`: `pub fn start(self: &Arc<Self>, hub: &Path, action: Action) -> Result<Job, (u16, &'static str)>`.
3. **`run_action` return type** is `Job`. It returns only `Job::Succeeded{..}` or `Job::Failed{..}` (Interfaces and AC-C3). There is no `JobOutcome` type.
4. **AC-A5 split.** Slice A asserts the rail order (`Affected repos` < `Runner` < `Audit`) and the bounded artifact panel (`max-h-[70vh]`, `overflow-auto`). The `id="blocked"` before `role="tablist"` assertion moves to slice B (step B6), where `BlockedCallout` exists.
5. **rustup missing / timeout text.** If `rustup --version` fails or is not found, the `rustc`/`cargo` rows are `Manage::ReadOnly(RUSTUP_MISSING_HINT)` and show no button. `POST /api/settings/tools/install` then returns **409 `{"error":"not_managed"}`**. `Toolbox::start` checks in this order: `install_running`, then `sessions_running`, then `not_managed` (one `rustup --version` probe). So AC-C7's "no command runs" holds for the first two refusals. A `TimedOut` outcome is rendered as `"timed out after N s"`: N = 5 in `versions` (AC-C1), and N = 600 in `run_action` (AC-C4).
6. **Disk use.** The stable toolchain (minimal profile + clippy + rustfmt + wasm32 target) is installed **next to** the image's pinned `1.100` in `/opt/rustup`, which is not removed. Expect roughly 0.6–1 GB more on the container's writable layer until a recreate. This is documented in Risks and in the confirm text / page note.
7. **AC-B5 clock.** Verified: `tests/runner.rs` already injects the clock through `Runner::tick(now_ms)` (`timeout_kills_group` ticks at `started_at + 61_000`). AC-B5 uses that, with no real 1-minute wait. The history `at` comes from `util::now_iso()` (wall clock, not injectable). The test asserts that `at` is present, not its value.

### Spec references checked against the code (corrections)

- `intent::load`, `intent::save` and `intent::log` (intent.rs:31, :62, :117) are private. `record_block` lives in `intent.rs`, so it can use them. The interface stays as specced.
- `Runner::set` (runner_loop.rs:341) returns `()` today. Step B3 changes it to `-> Option<Run>` (the stored run from `runner::update`'s `Ok(Ok(run))`).
- `crate::runner_loop` is `#[cfg(unix)]` (core/src/lib.rs:28), and `tests/runner.rs` is `#![cfg(unix)]`. `mark_blocked` and its tests only compile and run on unix.
- The GitHub poll pattern the spec cites as "`GitHubA` settings.rs:753-767" is the `SignIn` component at **settings.rs:748-767** (`set_timeout(poll, 2 s)` while `state == "waiting"`).
- `local()` is `crate::app::client::local` (client.rs:264). It calls `format::fmt(ts, tz_offset_min())`, and the offset is 0 on the server, so SSR output is deterministic. `block_notice` keeps the spec signature `(block, reason)` and formats `last_at` through `client::local`. No Leptos type enters `format.rs`.
- `Ctx` (http.rs:127) is built in three places: http.rs:1651 and :1740 (test fixtures) and monitor/mod.rs:78. All three gain `toolbox`. `Bins` is **not** stored in `Ctx`. It is built per request from `ctx.tools` (`Tools.gh`/`Tools.claude`, spawn.rs:13) with `Bins::from_tools(&Tools)`, so the paths are the runner's own.
- `audit::Change` is `(String, Value, Value)` (audit.rs:13). The finish record is `[("rust".into(), json!(before), json!(after_or_error))]`.
- `task::intent_rows` (task.rs:377) is private. `runner_block` is added in that function's row `json!`.
- Test targets: `tests/runner.rs` and `tests/parity.rs` are `[[test]]` targets of package `dtech-aidlc` (crates/cli). Run them with `cargo test --locked -p dtech-aidlc --test runner|parity`.
- The `reject` timeline rule is at `crates/web/style/tailwind.css:202`. The `Need::Blocked` `line-clamp-2` div is in `NeedCard` (board.rs ~254).

### Slice A: intent page layout (web crate, view layer only)

- **A1. Extract `IntentPage`.** Layer: web / `app::board` (view). Move the `IntentView` body closure into `#[component] fn IntentPage(s: Value, reload: RwSignal<u32>, telemetry: RwSignal<bool>)`, using `text(&s["id"])` for `Telemetry`. `IntentView` keeps the resource, `PageBar` and `Suspense`. Test first: the SSR test `intent_page_renders_header_stepper_then_stages` (fixture: 3 artifacts, no repos) proves the order `<h2` < Stepper < `role="tablist"`. It fails to compile until the extraction is done. It is a pure refactor, so the existing board SSR tests stay green.
- **A2. `ci_cell` + `PrStrip` in `IntentHeader`.** Layer: web / `app::board` (view). Extract `ci_cell(r: &Value) -> AnyView` from `AffectedRepos` (`Badge` or `—`). Add `#[component] fn PrStrip(repos: Vec<Value>)` → `<section id="intent-prs" aria-label="Pull requests">`, one item per repo in deploy order (repo name, `pr_cell`, `ci_cell`). `IntentHeader` renders it under the meta line only when `repos` is non-empty. Tests first: `intent_page_pr_strip_is_in_header_before_stepper` (AC-A1: link, `#42 open`, `pass` badge; `<h2` < `id="intent-prs"` < Stepper), `intent_page_pr_strip_precedes_artifact_tabs` (AC-A3), and `intent_page_no_repos_has_no_pr_strip_and_pr_error_shows_unavailable` (AC-A4: no strip and the "chosen at Design" note; `unavailable` with `title="gh failed"`).
- **A3. Rebalance `StagesTab` + bounded artifact panel.** Layer: web / `app::board` (view). Rail order becomes `AffectedRepos`, `RunnerPanel`, `WipPanel`, `Audit`. The `ArtifactTabs` panel body gets `max-h-[70vh] overflow-auto`. The grid classes are unchanged. Test first: `stages_tab_rail_puts_repos_first_and_artifact_panel_scrolls` (AC-A5, slice A part): `Affected repos` < `Runner` < `Audit`, and the panel carries `max-h-[70vh]` and `overflow-auto`.

### Slice B: blocked-intent display + history entries (core runner/intent/task, then web)

- **B1. `intent::record_block`.** Layer: core / `intent` (persistence of the intent record). `load` → `log(st, "runner", "blocked", stage, Some(reason))` → `save`. Tests first (core unit, portable): `record_block_appends_one_runner_entry` (the fields `at, action, stage, by, via:"runner", origin, note`) and `record_block_missing_intent_returns_err`.
- **B2. `BlockKind` + `block_info` + `view`/`intent_rows` keys.** Layer: core / `runner` (domain rule: classification) and `task` (read model). `BlockKind::classify` matches prefixes of the strings `decide`, `start`, `shutdown` and `recover` produce. Pull the shared literals (`"stage_timeout "`, `"session exited "`, `"Build needs a different repo set"`, `"stopped: "`, `"app serve restarted while "`) into `const`s that both the producer and the classifier use, so they cannot drift. `block_info(st, run)` as R5. `view` adds `"block"` (one `intent::state` read). `intent_rows` adds `"runner_block"`. Tests first (core unit, portable): `classify_maps_every_produced_reason` (AC-B4 table), `block_info_implement_again_stage_timeout_legacy` (AC-B1, including the `count = 2` / newest `last_at` case and the not-blocked → `null` case), and an `intent_rows` test that `runner_block` is present for a blocked run and `null` otherwise.
- **B3. Runner writes a history entry on every block.** Layer: core / `runner_loop` (application loop, unix). `set` → `Option<Run>`. New `mark_blocked(&self, id, reason, exit: Option<i32>)`: it calls `set` (storing `exit` when `Some`), and when the stored state is `blocked` it calls `intent::record_block(&self.hub, id, &stored.stage, &reason)`, printing any error to stderr. `block()` (used by `start`, `shutdown`, `recover`) and the `Next::Block | Next::KillBlock` arm of `apply` both route through it. `decide`, the timeout and retry are untouched. Tests first (unix): in `tests/runner.rs`, `timeout_twice_records_two_blocks` (AC-B5: `stage_timeout "1m"`, fake `hang`, tick at `started_at + 61_000`, `runner::retry`, tick to respawn, tick at the new `started_at + 61_000`; exactly two `blocked`/`runner` entries with the `stage` and `note == "stage_timeout 1m exceeded"` and an `at`; `retries == 1`; group dead) and `paused_entry_block_keeps_paused_and_writes_no_history` (AC-B6: pause a running session, then drive a `Next::Block` path, for example a spawn failure on a paused entry, through `tick`; the state stays `paused` with no `blocked` entry). `timeout_kills_group` stays unchanged and green.
- **B4. `format::block_notice` + `NeedItem.notice`.** Layer: web / `app::format` (presentation logic, no Leptos). `BlockNotice`, `NextStep { label, href: Option<&'static str> }`, and `block_notice(block, reason)` as R6 (stage name capitalised via the existing stage label helper; "time"/"times" pluralised). `needs_you` fills `notice` from `runner_block` + `runner_reason`. Tests first (web unit): `block_notice_every_kind_has_headline_and_next_step`, `block_notice_other_uses_raw_reason`, `block_notice_null_block_is_none`, `block_notice_stage_timeout_legacy_and_counted_facts` (the AC-B2 strings), and `needs_you_fills_blocked_notice`.
- **B5. `Audit` colour for `blocked`.** Layer: web / style. Add `.tl > [data-action="blocked"]{--c:var(--color-err)}` after the `reject` rule. Test first (SSR): `audit_lists_blocked_entries_newest_first_with_reason` (AC-B7: two `data-action="blocked"` entries, newest first, quoted note), plus a `include_str!("../../style/tailwind.css")` assertion that the rule exists. `Audit` itself should need no code change. If the test shows otherwise, only the minimum change is made.
- **B6. `BlockedCallout` + `RunnerPanel` headline.** Layer: web / `app::board` (view). `BlockedCallout { s }` → `<section class="card callout err" id="blocked" role="status">`, first in the `StagesTab` main column (R3c order: `BlockedCallout`, `AskPanel`, `FollowUpPanel`, decision, `ArtifactTabs`). `RunnerPanel` shows the headline, with the raw reason in `<details><summary>Runner reason</summary>…`, and the `back` copy is unchanged. Tests first (SSR): `blocked_callout_stage_timeout_names_stage_timeout_count_time_and_next_step` (AC-B2), `stages_tab_blocked_callout_precedes_artifact_tabs` (the moved AC-A5 part: `id="blocked"` < `role="tablist"`), and `runner_panel_blocked_shows_headline_and_raw_reason_in_details`.
- **B7. `NeedCard` full reason.** Layer: web / `app::board` (view). Replace the `line-clamp-2` div for `Need::Blocked` with `<details class="text-xs">`: the `<summary>` is the headline (clamped to 2 lines), and the body has the full reason plus the first next step. Test first (SSR): `need_card_blocked_long_reason_has_full_text` (AC-B8).

### Slice C: Admin → Tools (core toolbox, http adapter, settings view)

- **C1. Toolbox domain types + `Action` allowlist.** Layer: core / `toolbox` (domain, portable). `ToolId`, `Action { RustStable }` (`parse`/`as_str`/`steps`), `FixedCommand`, `Version`, `Manage`, `ToolStatus`, `Bins` (+ `from_tools`), and the `to_json`s that match the API shapes. `pub mod toolbox;` in lib.rs. Tests first: `action_parse_accepts_only_rust_stable` (AC-C5 list) and `action_rust_stable_steps_are_fixed_argv` (exact argv, no shell program).
- **C2. `CommandRunner` port + `SystemRunner` adapter.** Layer: core / `toolbox` (port + adapter, portable `std::process`). `run(program, args, limit)`: `Command::new(program).args(args)`, stdin null, piped readers on threads keeping the last 16 KiB each, a `try_wait` poll, and kill + wait on timeout. `NotFound` comes from `ErrorKind::NotFound`. Tests first: `system_runner_missing_program_is_not_found` (AC-C12, portable) and `tail_buffer_keeps_last_16_kib` (a unit test of the bounded tail helper that both the readers and `run_action` use). No portable real-process timeout test is added, because no program is present on every CI OS. The timeout path is covered through `FakeRunner` in C3 and C4.
- **C3. `versions` use case.** Layer: core / `toolbox` (application). Scoped threads, 5 s each. The first non-empty stdout line is trimmed and cut to 200 chars. `NotFound` → `NotInstalled`. A non-zero exit → `Failed(first stderr line)`. `TimedOut` → `Failed("timed out after 5 s")`. `Manage` for `rustc`/`cargo` comes from a `rustup --version` probe. Tests first (with `FakeRunner` in `#[cfg(test)]`: scripted outcome per argv plus a call log): `versions_maps_each_outcome` (AC-C1, including the `Bins` paths and "no shell, only `--version`") and `versions_without_rustup_marks_rust_read_only` (fix 5).
- **C4. `run_action`.** Layer: core / `toolbox` (application). `rustc --version` before, the steps in order with a 600 s limit each, stop at the first failure, then `rustc --version` after. Each step's combined tail is ≤ 16 KiB. Returns `Job::Succeeded{action, finished_at, output_tail, before, after}` or `Job::Failed{action, finished_at, step, exit, error, output_tail}`. Tests first: `run_action_rust_stable_succeeds_and_reports_versions` (AC-C3, the exact call log), `run_action_install_fails_stops_and_bounds_tail` (AC-C4: step 1, exit 1, the error line, no `rustup default`, tail ≤ 16 KiB), and `run_action_timed_out_step_reports_600_s`.
- **C5. `Toolbox` job state + `start`.** Layer: core / `toolbox` (application; the job state machine). `Toolbox::new(Arc<dyn CommandRunner>)`, `job()`, and `start(hub, action)` with the checks `install_running` → `sessions_running` (`runner::all(hub)` has a `running` entry) → `not_managed` (rustup probe). It sets `Running{action, started_at, step}` and spawns a thread that runs `run_action`, stores the result and calls `audit::record(Scope::Hub(hub), "tools", [("rust", before, after_or_error)], Via::Board)`. Tests first: `start_while_running_is_install_running` (a gate-controlled fake that blocks in step 1), `start_with_running_session_is_sessions_running_and_runs_nothing` (AC-C7), `start_without_rustup_is_not_managed`, and `finished_job_writes_one_tools_audit_row` (AC-C8: wait for the job to leave `Running`, then read `audit::tail(Scope::Hub, "settings", 1)`).
  - Repair (build attempt 1): `start` now probes `rustup` outside the job lock (re-checking `install_running` before it sets `Running`), so `job()`/GET tools never wait on the probe; a `catch_unwind` guard ends the job `Failed` ("the install stopped unexpectedly", at the current step) if the install thread panics. Test: `start_install_thread_panic_ends_failed`.
- **C6. Parity rows.** Layer: core / `parity`. Add `GET /api/settings/tools` (`cli: "none"`, `toolbox::versions`) and `POST /api/settings/tools/install` (`cli: "none"`, `toolbox::Toolbox::start`). Test first: `tests/parity.rs` fails until the http `METHODS` rows exist (C7). C6 and C7 are committed together if the parity test pairs them.
- **C7. HTTP adapter.** Layer: web / `monitor::http` (adapter) + `monitor::mod` (wiring). `Ctx.toolbox: Arc<Toolbox>` (the fixtures use a `FakeRunner`-style test runner local to `http.rs` tests; `mod.rs` uses `SystemRunner`). `hub_api` gets the two paths, `METHODS` the two rows, and there are dispatch arms for `get_tools(ctx)` and `post_tools_install(ctx, hub, obj)` (exactly one key `action`, else 400 `invalid_field`/`action`; an unknown action → 400; `start` errors → their status). Tests first: `tools_install_rejects_unknown_action_and_extra_keys` (AC-C5 HTTP, zero runner calls), `tools_install_needs_token_and_origin` (AC-C6: 401/401/403/401, zero calls, job `Idle`), `tools_routes_are_404_in_mode1` (AC-C9), and `get_tools_lists_six_tools_and_job`. Then `cargo test --locked -p dtech-aidlc --test parity` (AC-C9).
  - Repair (build attempt 1): the hub Settings tests in `http.rs` now count 9 tabs (`settings_has_one_tabpanel`) and 4 groups (`settings_v4_section_list`: Machine, Hub, Integrations, Admin in order; Mode 1 has no Admin/Tools).
- **C8. Settings → Admin → Tools view.** Layer: web / `app::settings` (view). `tabs` `ALL` becomes 9 entries with `("tools", "Tools")` last (Repo keeps `..2`). `GROUPS` gains `(8, "Admin")`. A `ToolsPanel` arm: a table (Tool / Version / Action), a managed row with `Update to stable` (`btn-primary`, `client::confirm` with the R13 text plus the disk-use note), a read-only row with the hint (muted), and a 2 s poll while `Running` (the `SignIn` pattern). `Succeeded` shows `before → after`. `Failed` shows step, exit, error and a `<pre>` tail inside `role="alert"`. The view helpers split rendering from fetching (`ToolsTable { data: Value }`), so SSR tests render from JSON. If `palette.rs` tests count tabs, they are updated. Tests first: `tabs_hub_ends_with_tools_and_repo_has_none` + `section_from_hash_selects_tools` (AC-C10), `tools_table_read_only_row_has_hint_and_no_button` (AC-C10), and `tools_failed_job_shows_error_in_alert` (AC-C4 SSR); update `tabs_follow_the_grouped_order`.
- **C9. Gate.** Run the full Proof list. Fix only what the gate reports.

### Parallel work (separate worktrees)

- **Worktree 1:** A1 → A3, then B4 → B7 (all of these touch `board.rs`/`format.rs`, so they stay sequential in one tree).
- **Worktree 2:** B1 → B3 (core `intent`/`runner`/`runner_loop`/`task`, plus `tests/runner.rs`). B4+ needs B2's `block` JSON shape (fixed by the spec), so it can be written against the spec in parallel.
- **Worktree 3:** C1 → C7 (core `toolbox`, `parity`, `http.rs`, `monitor/mod.rs`). C8 touches `settings.rs` only, so it can also run here.
- Merge points: `board.rs` (A/B) and `crates/core/src/lib.rs` (C). The default is to build sequentially on `main` in the spec order. Parallelism is optional.

## Files touched

| File | Steps | Layer |
|---|---|---|
| `crates/web/src/app/board.rs` | A1, A2, A3, B5 (test), B6, B7 | web view |
| `crates/web/src/app/format.rs` | B4 | web presentation (no Leptos) |
| `crates/web/style/tailwind.css` | B5 | web style |
| `crates/web/src/app/settings.rs` | C8 | web view |
| `crates/web/src/app/palette.rs` | C8 (only if a test counts tabs) | web view |
| `crates/web/src/monitor/http.rs` | C7 | web adapter |
| `crates/web/src/monitor/mod.rs` | C7 | wiring |
| `crates/core/src/intent.rs` | B1 | core persistence |
| `crates/core/src/runner.rs` | B2 | core domain/read model |
| `crates/core/src/task.rs` | B2 | core read model |
| `crates/core/src/runner_loop.rs` | B3 | core application loop (unix) |
| `crates/core/src/toolbox.rs` (new) | C1–C5 | core domain + port + adapter |
| `crates/core/src/lib.rs` | C1 | core |
| `crates/core/src/parity.rs` | C6 | core |
| `tests/runner.rs` | B3 | integration (unix) |

Not touched (per spec): `deploy/Dockerfile`, `deploy/compose.yaml`, `entrypoint.sh`, `http::CSP`, the `server.rs` page CSP, `runner::decide`, `runner::retry`, `config::runner_limits`, CLI text output.

## Risks

- **K1/K2 (critical, process execution + supply chain).** Mitigated by the fixed `Action` enum, argv from `&'static` data only, no shell, one job at a time, a 600 s step limit, a bounded escaped output, the existing Bearer/Origin/Host checks, hub-only routes and the audit row. The human reviewer should confirm "stable" over a pinned version.
- **Disk use (fix 6).** `rustup toolchain install stable` adds a second toolchain (roughly 0.6–1 GB with clippy, rustfmt and the wasm target) beside the pinned `1.100` in `/opt/rustup`, on the container's writable layer. It is not cleaned up. A recreate returns to the image and frees it. The confirm text and the page note say so. Repeated updates replace `stable` in place and do not stack.
- **K3 (toolchain switch mid-build).** `start` refuses while any runner entry is `running`. A session that starts during the job can still race. This is accepted and stated in the confirm text.
- **Windows host verification gap.** `runner_loop` and `tests/runner.rs` are `cfg(unix)`. On this Windows host, B3's tests (`timeout_twice_records_two_blocks`, `paused_entry_block_keeps_paused_and_writes_no_history`, `timeout_kills_group`) and unix clippy of `runner_loop.rs` **do not compile or run**. They are proven by CI (`ubuntu-latest`/`macos` matrix in `.github/workflows/ci.yml`) or a WSL/Linux run. The plan reports them as "not run locally" until CI shows them green. Everything else (toolbox, http, web SSR) is portable.
- **`Runner::set` signature change (B3).** This is an internal function. Callers that ignore the return value must not trigger `unused_must_use` (no `#[must_use]` is added). The paused-state rule stays inside `set`.
- **Classifier drift (B2).** Shared constants for the reason prefixes, plus a classify test over each produced string.
- **Lost update on `state.json` (K6/K7).** The write happens after the kill. `save` is atomic. Errors are printed and do not affect runner state.
- **SSR test fixtures.** `IntentPage` needs a Leptos router/session context. The tests use `crate::app::render(Mode::Hub, ..)`, which already provides it for the existing board SSR tests. If `Telemetry`/`Show` needs more context, the test renders with `telemetry = false`.
- **Job thread in tests (C5).** The tests use a fake with a channel gate to hold `Running` deterministically, and they poll `job()` with a bounded wait (≤ 5 s) instead of sleeping fixed times.

## Proof

Narrow commands per step (run after each step; the expected result is that the named tests pass):

- Slice A, B4–B7, C8: `cargo test --locked -p dtech-aidlc-web --lib app::` (the SSR and format tests; `ssr` is a default feature).
- B1, B2, C1–C6: `cargo test --locked -p dtech-aidlc-core --lib intent::` / `runner::` / `task::` / `toolbox::`.
- B3 (unix only): `cargo test --locked -p dtech-aidlc --test runner`. **It cannot run on this Windows host** (`#![cfg(unix)]`); it is proven in CI or WSL.
- C7: `cargo test --locked -p dtech-aidlc-web --lib monitor::http`. C6/C9: `cargo test --locked -p dtech-aidlc --test parity`.
- Repair (build attempt 1): ran the full unfiltered `cargo test --locked -p dtech-aidlc-web --lib` (287 passed, 0 failed), `cargo test --locked -p dtech-aidlc-core toolbox` (15 passed), fmt check, and native and wasm clippy (all exit 0).

Full gate (step C9; each must exit 0):

1. `cargo fmt --all --check`: no diff.
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`: no warnings. On Windows this does not lint `runner_loop.rs` or `tests/runner.rs` (`cfg(unix)`); CI's Linux job covers them.
3. `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`: no warnings (ensures `format.rs`/`settings.rs`/`board.rs` changes compile for WASM, and no `core` import leaks into hydrate).
4. `cargo test --locked --workspace`: all pass. On Windows the unix-only tests are compiled out and reported as not run.
5. `cargo leptos build --release`: succeeds (Tailwind picks up the new classes `max-h-[70vh]`, `overflow-auto` and the `blocked` timeline rule).

Manual evidence for the Test stage (not automated here): AC-A2 screenshots at 1440×900 and 390 px (dark and light), and AC-C2/AC-C11 in the container (`docker compose -f deploy/compose.yaml exec aidlc …`) with the screenshot and the command output.

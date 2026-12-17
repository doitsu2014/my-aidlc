# Test report: v3 P2b: runner spawns claude -p, worktrees, AI-chosen repos, GitHub auth (docs/plans/v3-core-app-hub)

Repo `/Users/ductranhuu/workspaces/doitsu-technology/my-aidlc`, branch `feat/v3-p2b-runner`, HEAD `c351058` (17 build commits). No source edited, nothing committed. Manual runs used a temp `DTECH_AIDLC_HOME` and temp hub under the session scratchpad, fake claude and fake gh copied from `tests/fixtures`, and a local server on port 17431 that I stopped afterwards.

## Commands run

| Command | Exit |
|---|---|
| `test -e ~/.dtech-aidlc && stat -f '%m' … \|\| echo absent` (before tests) | prints `absent` |
| `ps aux \| grep -E "fake-claude\|fake-gh\|sleep 3600"` (before tests) | 0 processes |
| `cargo test --workspace --locked` | 0 |
| `cargo clippy --workspace --locked --all-targets -- -D warnings` | 0 |
| `test -e ~/.dtech-aidlc && stat … \|\| echo absent` (after tests) and `ls ~/.dtech-aidlc` | `absent` / no such directory |
| `grep -rn 'Command::new("claude")\|Command::new("gh")' crates tests` | 1 (no match) |
| `grep -n "Command" crates/core/src/repos.rs crates/core/src/hub.rs crates/core/src/task.rs` | 1 (no match) |
| `grep -rn '"merge"' crates/*/src` | 0, two hits, both test inputs (see AC20) |
| `grep -n '("pr"' crates/core/src/github.rs` | 1 (no match) |
| `grep -rn libc Cargo.toml crates/*/Cargo.toml` | no direct dependency; `libc` appears only in `Cargo.lock` as a transitive entry (via `getrandom`); `git diff 825f1a6 -- Cargo.lock` changes only the three `2.15.0` to `2.16.0` version lines |
| `git diff --exit-code 825f1a6 -- assets/templates/spec.md` | 0 |
| `git diff --stat 825f1a6 -- tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs tests/policy.rs tests/registry.rs assets/agents assets/commands assets/templates/spec.md crates/core/src/install.rs` | empty output |
| `git diff 825f1a6 -U0 -- tests/repos.rs crates/app/tests/serve.rs tests/hub.rs tests/common/mod.rs crates/app/src/monitor/http.rs` (inspect removed lines) | see Results |
| `grep -n '^version = "2.16.0"' Cargo.toml`, `grep -n "2.16.0" CHANGELOG.md`, `target/debug/dtech-aidlc --version` | 0; `dtech-aidlc 2.16.0` |
| `node --check crates/app/src/monitor/assets/hub.js` | 0 |
| `grep -n "DTECH_AIDLC_HOME" tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs tests/hub.rs` | every spawn site sets it |
| `grep -rn "https://github.com" tests crates/*/src crates/*/tests` | no test `github_url` uses it (see Results) |
| Manual: `dtech-aidlc init --hub`, `task new/list/show`, `start --task`, `start`, `next/report/review nope` in a temp hub | see AC1, AC2 |
| Manual: `dtech-aidlc-app serve --port 17431 --hub hub` with `DTECH_AIDLC_CLAUDE`, `DTECH_AIDLC_GH`, `DTECH_AIDLC_GITHUB_URL` pointing at temp fakes, then curl with bearer token | server killed afterwards (`kill <pid>`), 0 leftover processes |
| Manual: `dtech-aidlc-app github status --json`, `github logout --user bob` against the fake gh | 0 |

I did not run `approve`, `reject`, `back`, `skip`, `close`, `decide`, or `report`.

## Results

- `cargo test --workspace --locked`: 21 test binaries, **268 passed, 0 failed, 0 ignored**. The build is part of that command and succeeded.
- `cargo clippy --workspace --locked --all-targets -- -D warnings`: clean, exit 0, no warnings.
- Real home: absent before and after the test run, so no mtime to compare. Nothing created `~/.dtech-aidlc`. The `DTECH_AIDLC_HOME` grep shows every spawn site sets it.
- No leftover processes after tests, and none after my manual server run (`ps` for `dtech-aidlc-app serve`, fake claude, `sleep 3600`: 0).
- Protected P2a files: the `git diff --stat` over the first protected list is empty, including `assets/templates/spec.md`, `assets/agents`, `assets/commands` and `install.rs`.
- Documented-exception files, against 825f1a6:
  - `tests/repos.rs`: one line changed, `not checked` to `not-checked`.
  - `tests/common/mod.rs`: 7 added lines, no removed lines (the `write_artifact` task-intent Affected repos section).
  - `tests/hub.rs` and `crates/app/tests/serve.rs`: additions only (285 and 63 lines), no removed lines.
  - `crates/app/src/monitor/http.rs`: removed lines are the expected ones (`Ctx`/`serve` signature, route-table rows, `not checked` and the `tasks_api` `repos`/`runner` expectation, the `write_art` helper). No other existing assertion was dropped.
  - `crates/cli/Cargo.toml` gains a `[[test]] name = "runner"` entry, which is part of step 10.
- The only `https://github.com` hits are in the `Tools` default and its test (`spawn.rs`), URL-parsing unit tests in `repos.rs` and `http.rs`, and a vendored chart comment. No test `github_url` points at the network.
- The two `"merge"` grep hits are `http.rs:2503` (a bad request body `{"merge":"x"}` that must return 400) and `github.rs:185` (the `["pr","merge","1"]` refusal test). Neither is a gh argument in product code.

## Acceptance criteria check

Evidence is `test name — ok` from the full run above unless stated. "Manual" means I ran it against a temp hub and a live `serve`.

- **AC0 — pass.** `~/.dtech-aidlc` absent before and after. `Command::new("claude"|"gh")` grep finds nothing. `spawn::tools_resolution_order` and the `tests/runner.rs` fixtures use temp fakes, `github_url` is `file://`. Caveat: I proved "unchanged" only for the absent case, not for a pre-existing home.
- **AC1 — pass.**
  - Manual: `task new "X"` printed `id: t-0001`, `title: X`, `status: New`, and no "No intents yet". `task list` printed `t-0001   Active  X  (1 intents)`. `task show` printed `key: value` lines. A grep for lines matching `^[ -]+$` or `No intents yet` over all three outputs found nothing.
  - `tests/hub.rs::task_text_output` and `task_json_unchanged` — ok.
  - Gap: I did not compare `--json` against a 2.15.0 binary; I rely on `task_json_unchanged`.
- **AC2 — pass.**
  - Manual: `POST /api/intents/nope/gate` returned 404 `no_intent`. `/api/events` still had only `do-thing` events and 0 with `nope`. CLI `next`, `report` and `review` on `nope` fail and add no event (0 `nope` events). A gate error on the existing intent did add one event (`409 not_ready`, `do-thing` events went 1 to 2).
  - `tests/telemetry.rs::missing_intent_records_no_event` runs all nine commands (next, report, approve, reject, back, skip, close, decide, review) on a Mode 1 repo. `http.rs::gate_on_missing_intent_records_nothing` — ok.
  - I did not run approve, reject, back, skip, close or decide by hand; the test covers them.
- **AC3 — pass, with a weakened assertion.** `runner::restart_keeps_states` — ok (queued, awaiting_approval and blocked survive a new `Runner`; a dead `running` becomes blocked with the restart reason). The build relaxed one assertion to `ra.state == "queued" || (running && spawns == 1)`, because the queued entry may start on the next tick.
- **AC4 — pass.** `runner::fcfs_and_max_parallel` — ok (asserts "the slot is taken" for B, C queued, then the next starts after A exits, and `max_parallel = 2` runs two). Also `core runner::queued_order_fcfs`.
- **AC4b — pass.** `config::runner_limits_defaults` asserts `(1, 1_800_000)`. `tests/registry.rs:121-122` asserts `init --hub` writes `max_parallel == 1` and `stage_timeout == "30m"`.
- **AC5 — pass.** `runner::timeout_kills_group` — ok: `tick(started_at + 61_000)` gives `blocked`, reason `stage_timeout 1m exceeded`, `!group_alive(pid)`, and a log tail ending `fake: last line`. Manual: `GET /api/intents/do-thing` returned `runner.log_tail = "fake: last line"` for a running hang fake.
- **AC5b — pass.** `runner::recover_spares_foreign_pid` — ok: a foreign `sleep` is not signalled and the entry is `blocked`.
- **AC6 — pass.**
  - `runner::one_spawn_per_run` — ok: 1 call, `blocked`, `session exited 1 without reporting`, no further calls, then Retry gives 2 calls and `retries == 1`.
  - Manual: with the fake in `exit1` mode, Retry gave `retries: 1, spawns: 2`, `session exited 1 without reporting`, exactly 2 `calls/` dirs, and still 2 after waiting. `http.rs::retry_respawns_once` — ok.
- **AC7 — pass for the API, partial for the UI.**
  - Manual with curl on a blocked intent: no token 401, Origin `http://evil` 403, Host `localhost:17431` 421, valid 200 `runner.state == "queued"`, retry on a running or queued intent 409 `not_blocked`. `run` on an unmanaged intent 200 `queued`, again 409 `already_managed`, unknown id 404 `no_intent`, `GET` on the route 405. `http.rs::retry_route_table`, `run_route`, `intent_get_runner_and_log_tail`, `board_routes_hub_vs_mode1` — ok (Mode 1 404).
  - UI: `hub.js` lines 267-293 render state, pid, elapsed, retries, reason and a `<pre>` log tail, with Retry only when `run.state === 'blocked'` and Run only when unmanaged. `http.rs::hub_js_runner_and_github_hooks` — ok. Not seen in a browser (see Gaps).
- **AC8 — pass.** `runner::delegated_flow_to_done` — ok: plan, design, build, test via `agent-review`, then `awaiting_approval` at deploy with no spawn for 3 more ticks, board approve, maintain runs, board approve, `done`. The call stages are exactly `plan, design, build, test, deploy, maintain`; deploy and maintain prompts differ from the loop prompt. `runner::human_design_waits` — ok (review refused, `awaiting_approval` at design, board reject re-runs design, `spawns == 2`). `hub.rs::agent_review_refused_on_human` — ok.
- **AC9 — pass.** `spawn::tools_resolution_order` and `config::claude_bin_validates` (relative path rejected) — ok. `runner::spawn_records_argv_cwd_env` — ok. `hub.rs::root_env_reaches_hub` and `root_env_not_a_hub` — ok.
- **AC10 — pass.** `spawn::child_env_allowlist` and `runner::spawn_records_argv_cwd_env` check the recorded env against the allowlist plus `DTECH_AIDLC_ROOT`, with no token and no `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`. `delegated_flow_to_done` greps the intent folder and worktrees for the token and finds nothing (`holds(d, token)` is `None`). `serve_stderr_and_audit_never_hold_token` — ok.
- **AC11 — pass.** `spawn::settings_denies` and the per-stage loop in `delegated_flow_to_done` check the deny rules (the eight Bash rules, both Read token paths, base-clone Edit/Write for plan and design only). The plan changed the list slightly (see Gaps).
- **AC12 — pass.** `delegated_flow_to_done` asserts cwd equals the intent folder with no worktrees for plan and design, and `worktrees/<id>` for the later stages with each repo on branch `aidlc/<id>`.
- **AC13 — pass.** `hub.rs::design_brief_has_affected_repos` and `mode1_and_plain_next_unchanged` — ok. `git diff --exit-code 825f1a6 -- assets/templates/spec.md` exits 0.
- **AC14 — pass.** `repos::affected_table` covers missing section, header only (`at least one repo`), `ghost`, duplicate, bad Deploy order (`x` and `0`), `read-only`, `not-found`, and `not-checked` accepted. `hub.rs::design_report_checks_section` — ok (report refused and accepted, design `ready`).
- **AC15 — pass for state, partial for the UI.** `hub.rs::freeze_on_agent_review_and_board` — ok (freeze on both paths, `repos_revision` set). `http.rs::intent_get_repos_before_and_after_freeze` — ok (`repos: []` before). `hub.js` line 298 shows "Affected repos: chosen at Design" for an empty list, then a table. Not seen in a browser.
- **AC16 — pass.** `worktree::prepare_uses_path_clone_and_hub_clone`, `second_intent_reuses_clone` (same inode, mtime and one fetch), `prepare_twice_is_noop` — ok.
- **AC17 — pass, with a gap in the chain.** `runner::repos_change_blocks` — ok (blocked with the `dtech-aidlc back` hint). `hub.rs::back_marks_design_stale` — ok. `worktree::reconcile_drops_worktree_keeps_branch` — ok (worktree gone, branch kept). The build did not add the optional end-to-end test, so the chain Build-blocked → back → re-approve with `a` only → next Build prepare is covered only by these three pieces.
- **AC18 — pass.**
  - Manual with fake gh on a live server: a `push` with `default_branch` filled to `main`, b `read-only`, c `not-found`, d 502 `gh_failed` with the message `not logged in to any GitHub hosts…` and access left `not-checked`. Unknown name 404 `no_repo`. Audit lines `a.default_branch`, `b.access`, `b.default_branch`, `c.access` were appended. New repos list `not-checked`. Four `PUT … add` calls left `gh.log` empty, and an add with `access` returned 400.
  - `http.rs::repos_check_table`, `repos_put_with_access_is_400`, `repos_rows_not_checked` and `core github::check_access_table` — ok.
- **AC19 — pass.** Manual: `GET /api/settings/github` listed alice (active) and bob. `PUT {"switch":"bob"}` logged `auth switch --hostname github.com --user bob`. `PUT {"logout":"bob"}` logged `auth logout --hostname github.com --user bob`. Each wrote one `{group:"github", key:"account"}` audit line, with 0 lines matching `gho_` or `token`. `{"merge":"x"}` returned 400. `dtech-aidlc-app github status --json` and `github logout --user bob` worked against the fake. `github::refuses_outside_allowlist` — ok. `serve.rs::github_cli_against_fake`, `http.rs::github_settings_routes` — ok.
- **AC20 — pass.** `delegated_flow_to_done` shows the fake's `gh pr create` reached the fake gh at deploy, with `PATH`, `HOME` and `GH_CONFIG_DIR` in the env. `github::allowed_has_no_pr` — ok. The `("pr"` grep is empty and the `"merge"` hits are test-only. The settings deny `Bash(gh pr merge:*)` (`settings_denies`).
- **AC21 — pass.** Full test and clippy runs exit 0. The P1 and P2a suites are in the 268 passes. The `access` spelling is the only change to existing expectations, plus the documented edits listed in Results.
- **Manual checks (plan Proof).**
  - Live `serve` with fakes: startup printed `runner: 1 queued, max_parallel 1`, the queued `do-thing` intent was spawned, and the board page `/board/intent/do-thing` returned 200 and loads `hub.js`. A group kill of the fake produced `blocked` and Retry requeued it. The runner panel, Affected repos panel, Settings → Repos and Settings → GitHub were **not viewed in a browser** and not compared to `mockup.html` (see Gaps).
- **Bug 1 (task text output) — pass.** See AC1.
- **Bug 2 (gate on unknown intent) — pass.** See AC2.

## Gaps

- **Not verified in a browser.** I had no browser. The runner panel, Retry visible only when blocked, Run for unmanaged intents, Affected repos before and after freeze, and Settings → Repos Access and Check access button and Settings → GitHub were checked only by reading `hub.js`, the passing string and hook tests (`hub_js_board_strings`, `hub_js_runner_and_github_hooks`) and the API payloads. Layout, styling and the match to `mockup.html` are **not checked**.
- **AC0 pre-existing home case.** The real home did not exist, so "same mtime before and after" was only shown for the absent case.
- **AC1 `--json` against 2.15.0.** Not compared with a real 2.15.0 binary; `task_json_unchanged` stands in.
- **AC17 end to end.** No runner-driven test of Build blocked → back → re-approve → reconcile. The three parts are tested separately.
- **No real claude or gh.** Flag compatibility (`--agents`, `--settings`, `--append-system-prompt`, `--strict-mcp-config`) was never checked against a real `claude`; this is the spec's stated risk. The deny rules are a safety net against mistakes, not a security boundary (spec Risks, needs human sign-off).
- **Manual run did not reach Plan to Deploy by hand.** The full chain is proven only by the fake-claude test `delegated_flow_to_done`, not by a live served hub.
- **Minor observations.**
  - `dtech-aidlc-app github logout --user bob` for a non-active account writes audit `old: bob, new: null`. This is reasonable but the audit "old" is the logged-out login, not the active one.
  - `task new` prints `description: ` with an empty value when no description is given. Not a stray line, but untidy.
  - `.dtech-aidlc/intents/hay-implement-users-ductranhuu-workspace/state.json` is modified in the working tree; it was already modified before the Test stage and is not part of this intent.
- **Known non-blocking review nits (not fixed, listed as told):**
  1. Runner `awaiting_approval` can flap on a stale `run.stage`.
  2. `recover()` matches the claude binary by substring of the `ps` command.
  3. No runner-thread panic guard, and `env::vars()` panics on a non-UTF-8 variable.
  4. A `queued` to `awaiting_approval` move waits behind `max_parallel`.
  5. `add_intent` enqueue failure leaves the intent outside its task.
- **Plan deviations carried by the build** (accepted in plan.md, not defects): `--add-dir` omits the hub root, `RUNNER_RULES` has two extra sentences, `runner:` is a separate stderr line, the fake claude records per-call folders rather than `calls.jsonl`, and Affected repos rules apply to hub task intents only (plain hub intents skip them).

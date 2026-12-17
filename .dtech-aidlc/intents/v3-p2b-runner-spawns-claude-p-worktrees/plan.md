# Plan: v3 P2b: runner spawns claude -p, worktrees, AI-chosen repos, GitHub auth (docs/plans/v3-core-app-hub)

From: intent.md and spec.md (approved, spec revision fnv1a64:da218a4ee67a2012:53732), plus the design reviewer's non-blocking notes:
- (1) session settings also deny Edit/Write on the hub's `config.json`, `repos.json`, `settings-audit.jsonl`, `intents/*/state.json`, `intents/*/runner.json` and `intents/*/runs/settings.json`, and the hub root is not passed with `--add-dir` (the CLI reaches the hub through `DTECH_AIDLC_ROOT`), so a session cannot approve itself by editing a file;
- (2) the AC0 grep is narrowed to `Command::new("claude")` / `Command::new("gh")`, plus a check that test `Tools` are absolute paths inside the test temp dir;
- (3) Design skipped → Build is `blocked` with "no affected repos frozen";
- (4)/(5) `RUNNER_RULES` tells the main session to coordinate directly when nested subagents are unavailable;
- (6) a repos PUT body that carries `access` returns 400, with an explicit test.

Builds on P2a (2.15.0, commit `825f1a6` on this branch). Target 2.16.0. Branch `feat/v3-p2b-runner`.

## Steps

Rules for every step:

- Branch `feat/v3-p2b-runner` (never `main`). No push. Never rewrite history (no amend, rebase or force).
- One commit per step. Message: `v3-p2b-runner-spawns-claude-p-worktrees step N: <what>`, ending with the trailer line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Stage files by explicit path (`git add <paths>`), never `git add -A`/`.`. Never stage anything under `.dtech-aidlc/intents/` (the P0 intent's modified `state.json`, the untracked P1, P2a and P2b intent folders, this `plan.md`). A deviation is written into this `plan.md` in place, in the same change as the code; the file stays untracked.
- Each step ends green, which is the commit gate: `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings`. The per-step command is the narrow loop while working.
- Test-first (write the test, see it fail, then implement) in steps 2, 4, 7, 8, 11, 12 and 15. They carry telemetry, the runner decision table, the gate/freeze path, writes into user clones, process control, autonomous sessions and the HTTP write surface.
- Hermetic tests:
  - Temp dirs only. Core unit tests pass an explicit temp `home: &Path`. Every spawned `dtech-aidlc`/`dtech-aidlc-app`/runner child gets `DTECH_AIDLC_HOME=<temp>`. No test reads or writes the real `~/.dtech-aidlc`.
  - No test runs the real `claude` or `gh`. Runner and seam tests use the fakes in `tests/fixtures/` (step 10/11/14), written into the temp dir with `chmod 755`. Every test `Tools` value is built by one helper per test file that asserts `claude` and `gh` are absolute paths under the test temp dir (note 2).
  - No network: clone and fetch only from local bare repos through `DTECH_AIDLC_GITHUB_URL=file://<tmp>/remotes/`. The base env handed to the runner is a test-built `Vec<(String, String)>`; no test calls `std::env::set_var`.
- No new dependencies. Process-group signals use `std::os::unix::process::CommandExt::process_group(0)` and the `kill`/`ps` binaries (no `libc`).
- Mode 1 compatibility is checked at every step by the unchanged `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/config.rs`, `tests/e2e.rs`, `tests/repos.rs` (apart from the `not-checked` line), and the P1/P2a tests. The only allowed edits to existing tests are the ones named in a step.

Interpretation used throughout (spec gap, reported for acceptance): the hub-only Affected-repos behaviour (brief template/headings, `report` check, freeze, `stale` on reset) applies to **hub task intents**, meaning intents whose state has a `repos` key (`start --task`, board "Add intent"). Plain `start` intents in a hub keep P2a behaviour. Without this, every P2a test that reports Design in a hub with `intent::start` (`tests/hub.rs`, `tests/policy.rs`, the `http.rs` `intent_at` fixture) would fail, which contradicts AC21. A plain hub intent run with **Run** reaches Build with no frozen repos and is `blocked` with the note-3 reason. Spec D0 already uses "hub task intents only" for `stale`.

Order: 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 12 → 13 → 14 → 15 → 16 → 17.

Parallel options (separate worktrees, rebase by hand):
- Steps 1, 2 and 3 touch disjoint code (`cli/main.rs` render, `intent.rs` `traced`, `config.rs`) and can be built in parallel, landed in order.
- Step 14 (GitHub seam and `dtech-aidlc-app github`) needs only step 6 (`repos::set_access`) and step 10 (`spawn::child_env`). It can run beside steps 11 to 13.
- Step 10 (pure spawn builders) can run beside steps 8 and 9 once step 7 is in.
- Step 16 (board UI) can run beside step 15 once the step 15 response shapes are fixed in this plan. The `http.rs` test module is shared, so the asset tests are merged by hand.
- Everything else is sequential.

- [x] **Step 1: task commands print task-shaped text (R1, D0 step 0, AC1).** Test-first for the JSON snapshot. `crates/cli/src/main.rs`:
  - New `fn render_task(v: &Value) -> String`:
    - an array: one row per task, `format!("{:<8} {:<7} {}  ({} intents)", id, status, title, n)`, or `No tasks yet. Create one with dtech-aidlc task new "<title>".` when empty;
    - an object: `key: value` lines in key order; `intents` and `repo_hints` joined with `, `, an empty list printed as `none`; `suggest_done` as `true`/`false`.
  - In `main`, the text branch uses `render_task` when `args.pos` starts with `task`; everything else keeps `render`. `render` itself is unchanged. The `--json` branch is unchanged.
  - Tests in `tests/hub.rs`:
    - `task_json_unchanged` (written first, against 2.15.0): `task new "X" --json`, `task list --json` and `task show t-0001 --json` (with one linked intent via `start "I" --task t-0001`) equal literal expected strings captured before the change (ids, titles and keys are deterministic; the linked intent id is substituted).
    - `task_text_output` (AC1): `task new "X"` stdout contains `t-0001` and `X` and not `No intents yet`. `task list` and `task show t-0001` output has no line matching `^[\s-]+$` (checked by hand: every line is non-empty after trimming spaces and `-`). Empty hub `task list` prints the `No tasks yet` line.
  - Test: `cargo test --locked -p dtech-aidlc --test hub task_`.

- [x] **Step 2: `traced` records no event for a missing intent (R2, D0 step 0, AC2).** Test-first. `crates/core/src/intent.rs` `traced()`:
  - After `let r = f();`: if `r.is_err()` and the passed `id` is `Some(i)` and (`!util::valid_id(i)` or `!intent_dir(root, i).join("state.json").is_file()`), return `r` without calling `telemetry::record`. `id == None` (for example `next` with no id) records as today. Successful results and errors on existing intents record as today.
  - Tests:
    - `tests/telemetry.rs` `missing_intent_records_no_event` (AC2 Mode 1 half): a Mode 1 repo with one intent; note the event count `N` with `common::query(&root, "")`. Run through `common::cli` each of `next nope`, `report nope plan`, `approve nope plan`, `reject nope plan --note x`, `back nope plan --note x`, `skip nope plan --reason x`, `close nope --reason x`, `decide nope approve plan`, `review nope plan approve r`. Each fails and the count stays `N`; no event has `trace_id == "nope"`. Then `reject <existing> plan --note x` (fails: nothing to reject) adds exactly one event.
    - `crates/app/src/monitor/http.rs` test `gate_on_missing_intent_records_nothing` (AC2 board half): `fixture_hub`, one real intent so the hub DB exists, count events via `dtech_aidlc_core::telemetry::query(&roots, "")`, then `POST /api/intents/nope/gate` with a valid body gives 404 `no_intent` and the count is unchanged; `GET /api/events` lists no `trace_id` `nope`.
  - Test: `cargo test --locked -p dtech-aidlc --test telemetry missing_intent` and `cargo test --locked -p dtech-aidlc-app gate_on_missing`.

- [x] **Step 3: config `claude_bin`, `hub_mode`, `runner_limits` (D0 step 1 config row, AC4b, AC9 validation).** `crates/core/src/config.rs`:
  - `validate`: optional `claude_bin`, a string that is an absolute path (`Path::is_absolute`) of 1..=4096 chars; field `claude_bin`, message `claude_bin must be an absolute path`.
  - `pub fn hub_mode(root) -> Result<bool, String>`: `load(root)?.contains_key("gates")`.
  - `pub fn runner_limits(root) -> (u64, i64)`: `max_parallel` (default 1) and `stage_timeout` in ms (`<n>m` → n·60 000, `<n>h` → n·3 600 000; default 1 800 000). An unreadable or invalid config gives the defaults, with a `// ponytail:` comment (the runner keeps going on defaults; `load` errors still surface on every stage transition).
  - `pub fn claude_bin(root) -> Option<String>`.
  - Unit tests in `config.rs`: `claude_bin_validates` (`"relative"` and `""` fail with field `claude_bin`, `"/usr/local/bin/claude"` passes); `runner_limits_defaults` (AC4b: `{}` and a hub config without the two keys → `(1, 1_800_000)`; `{"max_parallel":2,"stage_timeout":"1m"}` → `(2, 60_000)`; `"2h"` → 7 200 000); `hub_mode_table` (`{}` false, hub config true).
  - `crates/core/src/hub.rs` test `init_fills_only_missing_keys` gains an assert that `max_parallel == 1` and `stage_timeout == "30m"` are written (AC4b second half).
  - Test: `cargo test -p dtech-aidlc-core --locked config:: hub::`.

- [x] **Step 4: core runner model and decision table (R3, R4, R6, R8, D1, D2, D3, D5; AC3/AC4/AC6 logic).** Test-first. New `crates/core/src/runner.rs`, `pub mod runner;` in `lib.rs`. No process is spawned here.
  - `#[derive(Clone, Debug, PartialEq)] pub struct Run { state: String, stage: String, queued_at: i64, started_at: Option<i64>, pid: Option<u32>, spawns: u32, retries: u32, reason: Option<String>, log: Option<String>, exit: Option<i32>, timeout_ms: Option<i64> }` with `to_json`/`from_json` (serde_json `Value`, no derive macros). `timeout_ms` is stored at spawn (D2).
  - `static LOCK: Mutex<()>`; `pub fn load(hub, id) -> Result<Option<Run>, String>` (missing file is `None`); `pub fn update(hub, id, f: impl FnOnce(Option<Run>) -> Result<Run, E>)` holds the lock across read-modify-write and writes `<intent>/runner.json` with `util::write_atomic`. `// ponytail:` the lock is per process; the CLI (`start --task`) and `serve` can still race on one file, a lock file if that shows up.
  - `pub fn all(hub) -> Vec<(String, Run)>`: every intent folder with a readable `runner.json`.
  - `pub fn queued_order(all: &[(String, Run)]) -> Vec<String>`: `queued` ids by `(queued_at, id)` (this is spec `pick`; the tick counts free slots itself because a queued entry can go to `awaiting_approval` without taking a slot).
  - `pub fn enqueue(hub, id, now_ms)`: creates `{state: queued, stage: <current>, queued_at: now, spawns: 0, retries: 0}`; an existing file is left alone.
  - `pub fn retry(hub, id, now_ms) -> Result<Run, (u16, &'static str)>`: 404 `no_intent` without `state.json`; 409 `not_blocked` unless `blocked`; else `queued`, `retries += 1`, `reason = None`, new `queued_at`.
  - `pub fn run(hub, id, now_ms) -> Result<Run, (u16, &'static str)>`: 404 `no_intent`; 409 `intent_finished` when the intent is `done`/`closed`; 409 `already_managed` when `runner.json` exists; else `enqueue`.
  - `pub fn human_needed(stage, policy: Option<&str>) -> bool` = `policy == Some("human") || stage ∈ {deploy, maintain}`.
  - `pub fn log_tail(intent_dir, run) -> Option<String>`: last 40 lines, at most the last 8 KiB, of `run.log`.
  - `pub enum Next { Stay, Queue, Await(Option<String>), Block(String), Done(Option<String>), Spawn, KillBlock(String), StageMoved }` and `pub fn decide(st: &Value, run: &Run, policy: Option<&str>, exited: Option<i32>, now_ms: i64, repos_change: bool) -> Next`, implementing the D3 table row by row:
    - any state: `closed` → `Done(Some("closed"))`, `done` → `Done(None)` (the app kills a live child first);
    - `queued`: current stage `ready` and `human_needed` → `Await(reason)`, where the reason is the D3 "delegated but agent review covers only Plan–Test" text for a delegated Deploy/Maintain and `None` otherwise; else `Spawn` (the prepare/repo checks are the app's, step 11);
    - `running`, alive (`exited == None`): `now - started_at > timeout_ms` → `KillBlock("stage_timeout <t> exceeded")` (`<t>` printed back as `30m`/`1m`/`2h`); current stage ≠ `run.stage` → `StageMoved`; else `Stay`;
    - `running`, exited: stage moved → `Queue`; else `repos_change` → `Block("Build needs a different repo set (see repos-change.md). Send it back with: dtech-aidlc back <id> design --note \"…\"")`; else ready and `human_needed` → `Await`; ready and delegated → `Block("ready but the delegated review made no decision")`; else `Block("session exited <code> without reporting")`;
    - `awaiting_approval`: stage not `ready` or not `run.stage` → `Queue`; else `Stay`;
    - `blocked`: `Stay` (only `retry` leaves it).
  - `crates/core/src/task.rs` `add_intent`: after `start_in_task` succeeds, `runner::enqueue(root, id, util::now_ms())`; an enqueue error is returned as `(500, msg)`.
  - `crates/core/src/intent.rs`: `pub fn state(root, id) -> Result<Value, String>` (= `load`) and `effective_policy` made `pub`, for the app runner and HTTP.
  - Unit tests in `runner.rs` (temp hubs built with `hub::init` and `intent::start`):
    - `decide_table`: one case per D3 row above, including the delegated Deploy reason and the timeout text `stage_timeout 1m exceeded`.
    - `queued_order_fcfs`: three queued entries with `queued_at` 3, 1, 1 and ids `c`, `b`, `a` → `a, b, c`; a re-queued entry with a newer `queued_at` goes to the tail.
    - `retry_and_run_codes`: retry on missing / queued / blocked → 404 / 409 `not_blocked` / ok with `retries == 1`; run on unmanaged / managed / closed → ok `queued` / 409 `already_managed` / 409 `intent_finished`.
    - `log_tail_limits`: 100 lines → last 40; one 20 KiB line → at most 8 KiB; missing log → `None`.
    - `runner_json_round_trip`: `to_json`/`from_json` keep every field; the D1 example parses.
  - Test in `tests/hub.rs` `task_intents_auto_queue`: `start "A" --task t-0001` creates `runner.json` with `state == "queued"`; plain `start "B"` creates none.
  - Test: `cargo test -p dtech-aidlc-core --locked runner::` and `cargo test --locked -p dtech-aidlc --test hub task_intents_auto_queue`.

- [x] **Step 5: `DTECH_AIDLC_ROOT` (R9, D0 step 1 cli row, AC9 CLI half).** `crates/cli/src/main.rs`:
  - `fn cli_root() -> Result<PathBuf, String>`: unset → `PathBuf::from(".")` (Mode 1 unchanged). Set → `canonicalize` it, then require `hub::find(&home::dir()?, &p) == Some(p)`; otherwise `Err("DTECH_AIDLC_ROOT <p> is not a registered hub")`.
  - `run()` starts with `let root = cli_root()?;`. `collect_session` uses `cli_root()` for its root; an error there stays silent with `--hook` (existing hook contract).
  - Tests in `tests/hub.rs`:
    - `root_env_reaches_hub`: a hub with a task intent; run `dtech-aidlc next <id> --json` with `current_dir = <hub>/.dtech-aidlc/intents/<id>` and `DTECH_AIDLC_ROOT=<hub>` → ok, `id` matches. Without the env the same command fails.
    - `root_env_not_a_hub`: `DTECH_AIDLC_ROOT=<tmp>/x` (an existing non-hub dir) → fails with `is not a registered hub`; a missing path fails the same way.
  - Test: `cargo test --locked -p dtech-aidlc --test hub root_env`.

- [x] **Step 6: repos `access`, `affected`, `set_access`; Affected repos template (R13 asset, R14 parser, R18 storage, D8, D10 spelling, AC14 unit, AC18 storage, note 6).**
  - New `assets/templates/spec-affected-repos.md` with exactly the D8 text. `crates/core/src/stages.rs`: `pub const HUB_SPEC_SECTION: &str = include_str!("../../../assets/templates/spec-affected-repos.md");`. `assets/templates/spec.md` is not touched.
  - `crates/core/src/repos.rs`:
    - `HubRepo` gains `pub access: Option<String>`; `load_hub` reads it (string or absent); `to_json` writes it only when `Some`.
    - `check()` keeps `KEYS` without `access`, so a PUT `repo` carrying `access` is 400 `bad_request` (note 6). `edit_hub` copies the old `access` into the new entry unless `github` changed.
    - `list_hub` returns `access` or `"not-checked"`.
    - `pub struct Affected { pub name: String, pub why: String, pub deploy_order: u32 }` and `pub fn affected(spec_text: &str, repos: &[HubRepo]) -> Result<Vec<Affected>, String>`: find the `## Affected repos` heading (missing → `missing section Affected repos`), read the first table under it, skip header and separator rows, strip backticks; no data row → `at least one repo`; a name not in `repos` → `unknown repo <n>`; a repeat → `duplicate repo <n>`; empty Why → `repo <n>: Why is empty`; Deploy order not an integer ≥ 1 → `repo <n>: bad Deploy order <v>`; stored access `read-only`/`not-found` → `repo <n>: access is <a>; fix access and run Check access, or drop it`. Text outside the table (notes) is ignored.
    - `pub fn set_access(root, name, access: &str, default_branch: Option<&str>) -> Result<Vec<(String, Value, Value)>, (u16, &'static str)>`: 404 `no_repo`; sets `access`, fills `default_branch` only when it is unset; writes atomically only when something changed; returns the changes keyed `<name>.access` / `<name>.default_branch`. No `Command` (P2a AC8 grep still holds).
  - Spelling `not checked` → `not-checked` in the three existing expectations: `crates/core/src/repos.rs` test `load_hub_converts_old_shape`, `crates/app/src/monitor/http.rs` (the repos settings test around line 1465), `tests/repos.rs:124`.
  - Unit tests in `repos.rs`: `affected_table` (AC14 rows: missing section, header only, `ghost`, duplicate, Deploy order `x`, access `read-only`, `not-found`, `not-checked` accepted, a valid two-repo table with notes accepted, backticked names accepted); `access_kept_on_edit_dropped_on_github_change`; `set_access_changes_and_fills_branch`.
  - `http.rs` test `repos_put_with_access_is_400` (note 6, AC18): `{"add": {…, "access":"push"}}` and an edit with `access` → 400 `bad_request`, `repos.json` unchanged; a valid add lists `access: "not-checked"`.
  - Test: `cargo test -p dtech-aidlc-core --locked repos::`, `cargo test --locked -p dtech-aidlc --test repos`, `cargo test --locked -p dtech-aidlc-app repos_`.

- [x] **Step 7: hub task intents: brief, Design report check, freeze, stale (R13, R14, R15, R17 stale, D8, AC13, AC14 report half, AC15 core).** Test-first. `crates/core/src/intent.rs`, for intents whose state has `repos` (task intents) only:
  - `brief()`: adds `task: {id, title, description, repo_hints}` (from `tasks/<id>/task.json`; `null` fields if unreadable) and `repos`: every hub repo `{name, description, github, access, clone}` where `clone` is the base path if that folder exists, else `null` (base = `path` with `~/` expanded, else `<hub>/.dtech-aidlc/repos/<name>/`; a shared `pub fn base(hub, repo)` lives in `repos.rs` for now and moves to `worktree.rs` in step 8), plus `worktree` = `<hub>/.dtech-aidlc/worktrees/<id>/<name>` for frozen repos from Build on. At Design: `template` gets `"\n" + HUB_SPEC_SECTION` appended and `headings` gets `Affected repos` appended last.
  - `report()` for `design`: the required headings include `Affected repos`, then `repos::affected(&text, &repos::load_hub(root)?)`; an error is `spec.md: Affected repos: <reason>` and nothing is written.
  - `fn freeze_repos(root, st: &mut Value, revision: &str) -> Result<(), String>`: re-parse `spec.md` with `affected`, write `st.repos = [{name, why, deploy_order, branch: "aidlc/<id>"}]` sorted by `(deploy_order, name)` and `st.repos_revision = revision`. Called on a Design approve before `save()` in `gate_inner` (error → `refuse(409, "affected_repos_invalid", msg)`) and in `agent_review` (error → `Err(msg)`); nothing is written on error.
  - `reset_from`: when `st` has `repos` and the target stage's artifact exists, the target stage entry also gets `stale: true` (Mode 1 and plain hub intents unchanged).
  - `tests/common/mod.rs` `write_artifact`: when the intent state has a `repos` key and the stage is `design`, append `## Affected repos` with one row per `repos.json` repo (`| <name> | test | 1 |`). This keeps P2a's `task_done_cli_and_suggest` passing (its task intents now need the section). Documented edit to a shared helper; no P2a test file changes.
  - `crates/app/src/monitor/http.rs` test module, two documented test-only edits for the P2a test `monitor::http::tests::tasks_api` (it takes a task intent through Design with its own `write_art` helper, not `tests/common`; affected P2a tests are therefore `task_done_cli_and_suggest` and `tasks_api`):
    - `write_art`: when `stage == "design"` and `intent::state(hub, id)` has a `repos` key, append `\n## Affected repos\n| Repo | Why | Deploy order |\n|---|---|---|\n` plus one row `| <name> | test | 1 |` per `repos::load_hub(hub)` repo, mirroring the `write_artifact` change above (without it, Design report fails with `missing section: ## Affected repos`).
    - `tasks_api`: Design approve now freezes the repos, so the `intents_detail[0]` expectation (around line 1802) changes `"repos": []` to `"repos": [{"name": "payments-api", "why": "test", "deploy_order": 1, "branch": "aidlc/<a>"}]` (`<a>` = that intent's id, `format!("aidlc/{a}")`).
  - Tests in `tests/hub.rs` (task intents in `hub_with_repos`):
    - `design_brief_has_affected_repos` (AC13): `next <id> --json` at design: `headings` ends with `Affected repos`, `template` contains `| Repo | Why | Deploy order |`, `task.id == "t-0001"`, `repos` lists both repos with `clone: null`.
    - `mode1_and_plain_next_unchanged` (AC13): in a Mode 1 repo and for a plain hub intent, `next --json` at design has `headings == stages::get("design").headings()`, `template` equal to the design template with the title filled, and the 2.15.0 key set (literal list), no `task`/`repos`.
    - `design_report_checks_section` (AC14 report half): a spec without the section fails naming `Affected repos`; one with `ghost` fails naming `ghost`; a stored `read-only` repo fails; a valid table reports `ready`.
    - `freeze_on_agent_review_and_board` (AC15): delegated design + `review <id> design approve <rev>` → `state.repos == [{name, why, deploy_order, branch:"aidlc/<id>"}…]`, `repos_revision == rev`; second hub with `gates.design = human`, `intent::gate(…, "board", "design", "approve", Some(rev), None)` gives the same; if a listed repo is removed from `repos.json` after the report, the board approve is refused with `affected_repos_invalid` and the `state.json` bytes are unchanged (the agent-review approve is refused the same way).
    - `back_marks_design_stale` (AC17 stale half): task intent at Build, `intent::back(id, "design", note)` → `stages.design.stale == true`; a plain hub intent's design has no `stale`.
  - Test: `cargo test --locked -p dtech-aidlc --test hub design_ freeze_ back_marks mode1_and_plain`, then `cargo test --locked -p dtech-aidlc --test intent_flow --test policy`.

- [x] **Step 8: clones and worktrees (R16, R17 reconcile, D9, AC16, AC17 reconcile half).** Test-first. New `crates/core/src/worktree.rs`, `pub mod worktree;`:
  - `pub fn base(hub, repo: &HubRepo) -> PathBuf` (moved from step 7's `repos::base`, which is removed).
  - `fn git(dir, args) -> Result<String, String>`: `Command::new("git").arg("-C").arg(dir)…`, stderr first line in the error.
  - `pub fn ensure_clone(hub, repo, github_url) -> Result<PathBuf, String>`: if `base` is missing, `git clone <github_url><owner>/<repo>.git <base>` (run with no `-C`, parent created first); else nothing.
  - `pub fn prepare(hub, id, frozen: &[(HubRepo, deploy_order)], github_url) -> Result<Vec<PathBuf>, String>`, per repo in Deploy order: `ensure_clone`; `git -C <base> fetch origin`; default branch = `repo.default_branch`, else `git symbolic-ref --short refs/remotes/origin/HEAD` minus `origin/`, else `Err("<name>: default branch unknown; run Check access")`; worktree `<hub>/.dtech-aidlc/worktrees/<id>/<name>`: reuse when it exists and `git -C <wt> rev-parse --abbrev-ref HEAD == aidlc/<id>`; else `git -C <base> worktree add -b aidlc/<id> <wt> origin/<db>`, or without `-b` (`worktree add <wt> aidlc/<id>`) when `refs/heads/aidlc/<id>` exists. Then `reconcile(hub, id, &names)`.
  - `pub fn reconcile(hub, id, keep: &[&str])`: every folder under `worktrees/<id>/` not in `keep` is removed with `git -C <base> worktree remove --force <wt>`, where `<base>` is that repo's base clone. If the repo is no longer in `repos.json`, the base is read from the worktree's `.git` file (`gitdir: <base>/.git/worktrees/<name>`). If neither works, the folder is left in place and the error is returned; nothing is deleted with `remove_dir_all`. Branches are never deleted.
  - Fixture helper (in the test module): `remote(tmp, "acme/a")` makes a bare repo at `<tmp>/remotes/acme/a.git` with one commit on `main` and `HEAD → main`; `github_url = format!("file://{}/remotes/", tmp)`.
  - Unit tests in `worktree.rs`:
    - `prepare_uses_path_clone_and_hub_clone` (AC16): repo `a` with `path` = a local clone of the remote, repo `b` without path. `prepare(X)`: `a`'s clone gets the fetch (a new commit pushed to the remote first appears as `origin/main` in `a`'s clone), the worktree `worktrees/X/a` is on `aidlc/X` with HEAD == `origin/main`; `<hub>/.dtech-aidlc/repos/b/` is cloned.
    - `second_intent_reuses_clone` (AC16): record the inode and mtime of `repos/b`; `prepare(Y)` on `b` leaves both unchanged and creates `worktrees/Y/b`.
    - `prepare_twice_is_noop` (AC16): a second `prepare(X)` returns the same paths, and `git worktree list` in each base is unchanged.
    - `reconcile_drops_worktree_keeps_branch` (AC17 reconcile half): after `prepare(X, [a, b])`, `prepare(X, [a])` removes `worktrees/X/b`; `git -C <b clone> worktree list` no longer shows it; `refs/heads/aidlc/X` still exists in `b`'s clone.
    - `unknown_default_branch_errors`: a remote with no `HEAD` symref and no `default_branch` gives the "default branch unknown" error.
  - Test: `cargo test -p dtech-aidlc-core --locked worktree::`.

- [x] **Step 9: Build revision over frozen worktrees (D9 "Build revision", open question 7).** `crates/core/src/intent.rs` and `worktree.rs`:
  - `build_revision(root, id, st)` and `build_implementation_revision(root, id, st)` take the state. When `st.repos` is non-empty, `build_implementation_revision` calls `worktree::evidence(root, id, &frozen) -> Result<Vec<u8>, String>`: repos sorted by name; per repo `name` bytes, `git diff <merge-base HEAD origin/<db>> --binary -- . ':(exclude).dtech-aidlc/**' ':(exclude)target/**'`, then each untracked file (`ls-files --others --exclude-standard -z`) as length-prefixed path and contents. Fails closed on a missing worktree, unmerged entries (`ls-files -u`) or a git error. The plan revision is appended and the result is `build:fnv1a64:…`, as today.
  - Mode 1 and plain intents (no `repos`) keep the current code path byte for byte.
  - Unit tests in `intent.rs` (using step 8's fixture helpers, exposed as `#[cfg(test)] pub(crate)` in `worktree.rs`):
    - `build_revision_tracks_worktrees`: a task intent with frozen `a, b` and prepared worktrees; the revision changes after editing a tracked file in `b`, after adding an untracked file in `a`, and after committing that change on `aidlc/<id>`; it is stable when nothing changes; it is independent of the order of `st.repos`.
    - `build_revision_fails_closed`: a removed worktree folder gives an Err.
  - `tests/intent_flow.rs` passes unchanged (Mode 1 Build revision).
  - Note: the P2a tests `tests/hub.rs` `task_done_cli_and_suggest` and `monitor::http::tests::tasks_api` take task intents with frozen repos (since step 7) through Build with a plain CLI approve. Check both when this step lands: the new Build revision path must not break them (no worktrees are prepared in those tests).
  - Test: `cargo test -p dtech-aidlc-core --locked intent::tests::build_revision`, `cargo test --locked -p dtech-aidlc --test intent_flow`.

- [x] **Step 10: pure spawn builders (R9, R10, R11, D4, D6, notes 1 and 4/5, AC9 resolution, AC10 unit, AC11 unit).** New `crates/app/src/spawn.rs`, `pub mod spawn;` in `crates/app/src/lib.rs`:
  - `#[derive(Clone, Debug)] pub struct Tools { pub claude: PathBuf, pub gh: PathBuf, pub github_url: String }`; `pub fn from_env(hub: &Path, env: &[(String, String)]) -> Tools`: `DTECH_AIDLC_CLAUDE`, else `config::claude_bin(hub)`, else `claude`; `DTECH_AIDLC_GH`, else `gh`; `DTECH_AIDLC_GITHUB_URL`, else `https://github.com/`. Reads only the passed env (spec D6 "base env is a parameter").
  - `pub const ALLOW_ENV` (the D6 list) and `pub fn child_env(base: &[(String, String)], token: &str, extra: &[(&str, String)]) -> Vec<(String, String)>`: only allowlisted names from `base`, minus any value containing `token` (non-empty token), plus `extra` (`DTECH_AIDLC_ROOT`). `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN` can never pass (not in the list; asserted).
  - `pub fn settings_json(home: &Path, hub: &Path, stage: &str, base_clones: &[PathBuf]) -> Value`: the D6 object (`allow`, the `hooks.Stop` entry with `install::HOOK`), with `deny` =
    - the eight `Bash(...)` rules: `dtech-aidlc approve|reject|back|skip|close|decide:*`, `dtech-aidlc-app token:*`, `gh pr merge:*`;
    - `Read(~/.dtech-aidlc/token)` and `Read(/<abs home>/token)` (the `//` absolute form: `format!("Read(/{}/token)", home.display())` with an absolute home);
    - note 1: `Edit(…)` and `Write(…)` on `/<hub>/.dtech-aidlc/config.json`, `/<hub>/.dtech-aidlc/repos.json`, `/<hub>/.dtech-aidlc/settings-audit.jsonl`, `/<hub>/.dtech-aidlc/intents/*/state.json`, `/<hub>/.dtech-aidlc/intents/*/runner.json`, `/<hub>/.dtech-aidlc/intents/*/runs/settings.json` (all stages);
    - Plan and Design only: `Edit(/<clone>/**)` and `Write(/<clone>/**)` per existing base clone.
  - `pub fn prompt(stage: &str, id: &str) -> String`: `dtech-aidlc-loop` for plan..test, `dtech-aidlc-deploy`/`dtech-aidlc-maintain` otherwise, from `stages::COMMANDS`, front matter removed, `$ARGUMENTS` → id.
  - `pub fn agents_json(root) -> Result<Value, String>`: all 7 `stages::AGENTS` as `{name: {description, prompt, model?}}` (description from front matter, prompt = body, `model` from `config::model_for`, left out for `inherit`).
  - `pub const RUNNER_RULES: &str` = the D4 text with `<id>`, `<stage>`, `<hub>`, `<intent>` placeholders, plus two sentences: "dtech-aidlc commands run through the CLI; no MCP server is loaded." and (notes 4/5) "If the loop manager cannot start its own subagents (nested subagents are unavailable), coordinate this stage directly in this main session: dispatch the stage agent and then a separate reviewer agent yourself, with the same rules." `pub fn rules(id, stage, hub, intent_dir) -> String` fills it.
  - `pub fn argv(tools, hub, id, stage, model: &str, dirs: &[PathBuf], settings: &Path, agents: &Value) -> Vec<OsString>`: `-p <prompt> --append-system-prompt <rules> --settings <settings> --agents <json> [--model <m>] --strict-mcp-config` then `--add-dir <d>` per dir. `model` is the loop manager's for plan..test, the releaser's/operator's for deploy/maintain; `--model` is left out for `inherit`. `dirs` (note 1): Plan/Design = existing base clones only (cwd is the intent folder); Build..Maintain = the intent folder only. The hub root is never an `--add-dir`.
  - New fixture `tests/fixtures/fake-claude.sh` (POSIX sh, `__DIR__` placeholder replaced at write time): records each call into `__DIR__/calls/<n>/` (`argv` NUL-separated via `printf '%s\0' "$0" "$@"`, `cwd` via `pwd -P`, `env` via `env`), then acts on `__DIR__/fake.mode` (modes in step 11/12). Per-call folders replace spec's `calls.jsonl` because JSON-escaping a multi-line prompt in sh is fragile; "N calls" = N folders.
  - Unit tests in `spawn.rs`: `tools_resolution_order` (AC9: env wins, then `claude_bin`, then `claude`; `DTECH_AIDLC_GITHUB_URL` default); `child_env_allowlist` (AC10: base env with `ANTHROPIC_API_KEY`, `CLAUDE_CODE_ENTRYPOINT`, `GH_TOKEN`, `GITHUB_TOKEN`, `FOO=bar`, `LEAK=<token>`, `HOME=/x/<token>`, `PATH`, `HOME` → keys ⊆ allowlist ∪ {`DTECH_AIDLC_ROOT`}, no value contains the token); `settings_denies` (AC11: all eight Bash rules, both token reads, the six note-1 paths for Edit and Write, base-clone rules for plan/design and none for build; `hooks` equals install's shape); `argv_shape` (loop text for plan..test, deploy/maintain text and no loop text otherwise; no `--add-dir <hub>`; `--model` omitted for `inherit`; `--strict-mcp-config` present); `rules_text` (filled id/stage/hub; contains the nested-subagent sentence and "never merge").
  - Test: `cargo test -p dtech-aidlc-app --locked spawn::`.

- [x] **Step 11: app `Runner`: tick, spawn, kill, recover (R3, R4, R5, R6, R9, R10, R12, D2, D3, D5, AC3, AC4, AC5, AC5b, AC6 core, AC9 spawn).** Test-first. New `crates/app/src/runner.rs` (`#[cfg(unix)] pub mod runner;` in `lib.rs`):
  - `pub struct Runner { hub, home, tools: Tools, base_env: Vec<(String,String)>, children: HashMap<String, Child>, moved: HashMap<String, i64> }`, `pub fn new(hub, home, tools, base_env)`.
  - `pub fn tick(&mut self, now_ms: i64)`:
    1. `runner::all(hub)`; `(max_parallel, timeout) = config::runner_limits(hub)`.
    2. Each `running` entry: `exited` from `children[id].try_wait()` (a missing handle counts as exited with `None` code → treated as exit −1); `repos_change` = `<intent>/repos-change.md` mtime ≥ `started_at`; `decide(…)`. `KillBlock` → `kill_group(pid)`, reap, `blocked` with the reason. `StageMoved` → remember `moved[id] = now` the first time; when `now - moved[id] >= 10_000` kill the group (the next tick sees the exit and gets `Queue`). `Done` with a live child → kill first. Results are written with `runner::update`, storing `exit`.
    3. `awaiting_approval` entries and any-state `Done` checks run every tick.
    4. While `running < max_parallel`, for each id in `queued_order`: `decide`; `Await`/`Done`/`Stay` update without a slot; `Spawn` → `start(id, now, timeout)`.
  - `fn start(&mut self, id, now, timeout_ms)`:
    - stage index ≥ build: frozen = `st.repos`; empty → `blocked` "no affected repos frozen; Design was skipped or not approved for this hub intent. Send it back with: dtech-aidlc back <id> design --note \"…\"" (note 3). Re-check stored access with `repos::load_hub` (no network): `read-only`/`not-found` → `blocked` with the D8 message. Then `worktree::prepare(hub, id, frozen, &tools.github_url)`; Err → `blocked` with the git error.
    - write `<intent>/runs/settings.json` (`spawn::settings_json`), open `<intent>/runs/<stage>-<n>.log` (n = new `spawns`) for stdout and stderr (`try_clone`), `stdin(null)`.
    - `Command::new(&tools.claude).args(spawn::argv(..)).current_dir(cwd).env_clear().envs(spawn::child_env(&base_env, &home::token(&home)?, &[("DTECH_AIDLC_ROOT", hub)])).process_group(0).spawn()`; cwd = intent folder (plan/design) or `<hub>/.dtech-aidlc/worktrees/<id>` (build..maintain).
    - spawn error → `blocked` "cannot start <claude>: <e>". Success → `running`, `pid`, `started_at = now`, `timeout_ms`, `spawns` (+1 on the same stage, else 1 and `retries = 0`), `log`, `exit = None`, `reason = None`.
  - `fn kill_group(pid)`: `kill -TERM -- -<pid>`; poll `kill -0 -- -<pid>` every 100 ms for up to 5 s; then `kill -KILL -- -<pid>`. (Polling, not a fixed 5 s sleep, so a well-behaved group ends fast.)
  - `pub fn recover(&mut self)`: each `running` entry: if `ps -o command= -p <pid>` contains the configured claude path, `kill_group(pid)`; in every case `blocked` with "app serve restarted while <stage> was running; the session was stopped. Retry to run it again." `queued`/`awaiting_approval` untouched.
  - `tests/fixtures/fake-claude.sh` modes added here: `exit1` (exit 1 at once), `sleep` (start `sleep 3600 &`, print `fake: started`, then wait until `__DIR__/stop` exists, polling with `sleep 0.1`), `hang` (print `fake: last line`, then `sleep 3600 & wait`).
  - New `tests/runner.rs` (`#![cfg(unix)]`, registered as `[[test]] name = "runner"` in `crates/cli/Cargo.toml`, so `CARGO_BIN_EXE_dtech-aidlc` is available). Helpers: `hub_fixture()` (temp hub + test home + repos + task), `fake(dir, mode)` writes the fake and returns `Tools` (asserting note 2: absolute paths under the temp dir, gh = a non-existent temp path in step 11, the fake gh from step 12 on), `base_env(t)` = `PATH=<fakebin>:<dir of CARGO_BIN_EXE_dtech-aidlc>:/usr/bin:/bin`, `HOME=<tmp>/userhome`, `DTECH_AIDLC_HOME=<test home>`, `calls(dir) -> usize`.
    - `fcfs_and_max_parallel` (AC4): three task intents A, B, C queued in that order (distinct `queued_at`), mode `sleep`; one `tick` → only A `running`; create `stop`, wait for exit, `tick` → B `running`, C `queued`; second hub with `max_parallel: 2` → after one tick two `running`.
    - `timeout_kills_group` (AC5): `stage_timeout: "1m"`, mode `hang`; `tick(t0)` spawns, `tick(started_at + 61_000)` → `kill -0 -- -<pgid>` fails, state `blocked`, reason `stage_timeout 1m exceeded`; `runner::log_tail` ends with `fake: last line` (the HTTP half is in step 15).
    - `one_spawn_per_run` (AC6 core): mode `exit1`; tick until not `running` → 1 call, `blocked`, reason `session exited 1 without reporting`; 3 more ticks → still 1 call; `runner::retry` then tick → 2 calls, `retries == 1`.
    - `restart_keeps_states` (AC3): A `queued` (no free slot: `max_parallel` reached by a sleeping D), B `awaiting_approval` and C `blocked` written directly; drop the `Runner`, a new one runs `recover()` then `tick` → A/B/C keep their states; a `running` entry with a dead pid becomes `blocked` with the restart reason.
    - `recover_spares_foreign_pid` (AC5b): `runner.json` `running` with the pid of a `sleep 30` spawned by the test (not the claude path) → `recover()` sends no signal (the sleep is still alive afterwards) and the entry is `blocked`.
    - `spawn_records_argv_cwd_env` (AC9, AC10 spawn half): first spawn of a Plan stage: call 1 has the fake as `argv[0]`, cwd = `<hub>/.dtech-aidlc/intents/<id>`, env keys ⊆ allowlist ∪ {`DTECH_AIDLC_ROOT`} with `DTECH_AIDLC_ROOT=<hub>`, base env extras (`ANTHROPIC_API_KEY`, `CLAUDE_CODE_ENTRYPOINT`, `GH_TOKEN`, `FOO`, `LEAK=<token>`) absent. A second hub with `config.json` `claude_bin: <fake>` and no `DTECH_AIDLC_CLAUDE` in the env spawns the same fake.
  - Test: `cargo test --locked -p dtech-aidlc --test runner`.

- [x] **Step 12: autonomous flow end to end with gates and worktrees (R8, R10, R11, R12, R17, R20, notes 1 and 3, AC8, AC10 grep, AC11 recorded, AC12, AC17 runner half, AC20 env).** Test-first. Mostly tests; fixes go into `crates/app/src/runner.rs` or `spawn.rs` if a test shows a gap.
  - `tests/fixtures/fake-claude.sh` mode `happy`: reads the id from `__DIR__/fake.id` and the stage from `dtech-aidlc next <id> --json` (the `"stage":` line); copies `__DIR__/artifacts/<stage>.md` to `$DTECH_AIDLC_ROOT/.dtech-aidlc/intents/<id>/<artifact>` (`__DIR__/artifacts/<stage>.name`); runs `dtech-aidlc report <id> <stage>`; for build: writes `plan.md` first, reports, `review <id> build plan-accept <revision>`, appends a line to a file in every worktree under cwd, reports again; for plan..test reads `review_revision` from `next --json` and runs `dtech-aidlc review <id> <stage> approve <rev>`; for deploy runs `gh pr create --title x --body y` (fake gh logs it); exits 0. Mode `repos-change` at build writes `<intent>/repos-change.md` and exits 0. Modes switch per stage through `__DIR__/fake.mode.<stage>` when present. The test writes artifact files from `stages::get(s).headings()`, with the Affected repos table for design.
  - New fixture `tests/fixtures/fake-gh.sh` (first version): logs `"$@"` as one line to `__DIR__/gh.log` and exits 0. It is installed as `<fakebin>/gh`, first on the test `PATH`. Step 14 adds its canned answers.
  - Tests in `tests/runner.rs` (two `file://` remotes `acme/a`, `acme/b`, default gates, `DTECH_AIDLC_GITHUB_URL` in the base env and `Tools.github_url`):
    - `delegated_flow_to_done` (AC8, AC12, AC10 grep, AC11, AC20): tick (waiting for each child) until Plan..Test are approved; history shows `via: agent-review` for each. Recorded cwd: plan and design = intent folder and `worktrees/<id>` absent at those calls; build, test, deploy, maintain = `worktrees/<id>` holding one worktree per frozen repo on `aidlc/<id>`. At Deploy the state is `awaiting_approval` and 3 more ticks spawn nothing. `intent::gate(…, "board", "deploy", "approve", rev)` → next tick spawns Maintain; after its approval the state is `done`. Argv for plan..test contains the loop command text; for deploy/maintain the deploy/maintain text and no loop text. Each call's `--settings` file has the AC11 rules and the note-1 paths; plan/design have `Edit(/<clone>/**)` for `a`'s existing path clone; build has none. Deploy env has `PATH` with the fake gh dir first, `HOME`, and the fake gh log shows `pr create`. A recursive byte search for the token over the intent folder and `worktrees/` finds nothing.
    - `human_design_waits` (AC8 second half): `gates.design = human` → review refused, fake exits, state `awaiting_approval` at design; board reject (`intent::gate(…, "board", "design", "reject", rev, Some("x"))`) → next tick queues and spawns design again.
    - `repos_change_blocks` (AC17 runner half): mode `repos-change` at build → `blocked` with the `dtech-aidlc back` hint.
    - `design_skipped_blocks_build` (note 3): a task intent with design skipped (`skip <id> design --reason x`) → at Build the state is `blocked` with "no affected repos frozen" and no call is recorded for build; the same for a plain hub intent started with `runner::run`.
  - Test: `cargo test --locked -p dtech-aidlc --test runner`.

- [x] **Step 13: runner thread in `serve` (D0 step 2 monitor row).** `crates/app/src/monitor/mod.rs` and `http.rs`:
  - After the hub startup line, when a hub is active: `#[cfg(unix)]` build `Tools::from_env(&hub, &env)` with `env: Vec<_> = std::env::vars().collect()`, print a second line `runner: <q> queued, max_parallel <n>` (a separate line, so P2a's first-line asserts hold), and start a thread: `recover()` once, then `tick(util::now_ms())` every second. `#[cfg(not(unix))]` prints `runner: not supported on this platform`.
  - `http::serve` gains `tools` and `base_env` arguments stored in `Ctx` (used in step 15).
  - Test helpers made safe (documented edits): `crates/app/tests/serve.rs` `app()` and `tests/hub.rs` `Server::start` set `DTECH_AIDLC_CLAUDE` and `DTECH_AIDLC_GH` to non-existent paths inside their temp dir, so a serve started by a test can never reach a real binary.
  - Tests: `crates/app/tests/serve.rs` `hub_startup_runner_line`: a hub with one queued `runner.json` and `DTECH_AIDLC_CLAUDE=<tmp>/missing` → the second stderr line is `runner: 1 queued, max_parallel 1`; within 3 s the entry is `blocked` with `cannot start` (proves the thread runs and the missing binary fails closed). The existing `hub_startup_line` and `two_hubs_prints_several_line` pass unchanged.
  - Test: `cargo test --locked -p dtech-aidlc-app --test serve`.

- [x] **Step 14: GitHub seam and `dtech-aidlc-app github` (R18 seam, R19, R20, D10, D11, AC18 mapping, AC19 seam/CLI, AC20 allowlist).** New `crates/core/src/github.rs`, `pub mod github;`:
  - `pub const ALLOWED: [(&str, &str); 6] = [("repo","view"),("auth","status"),("auth","switch"),("auth","logout"),("auth","login"),("api","user")]` (no `pr`).
  - `pub fn gh(bin, env: &[(String,String)], args: &[&str]) -> Result<Output, String>`: refuse unless `args[0..2]` is in `ALLOWED` (`Err("gh <a> <b> is not allowed")`, nothing spawned); spawn with `env_clear().envs(env)`, `stdin(null)`, capture output; a 30 s limit via `try_wait` polling and `kill` (private `run(…, timeout)` so the unit test uses 300 ms). Spawn `NotFound` → `Err("gh not found")`.
  - `pub fn check_access(bin, env, slug) -> Result<(String, Option<String>), String>`: `repo view <slug> --json name,defaultBranchRef,viewerPermission`; `ADMIN|MAINTAIN|WRITE` → `push`, `READ|TRIAGE` → `read-only`; exit with stderr containing `Could not resolve to a Repository` → `not-found`; any other failure → `Err(<first stderr line>)`.
  - `pub fn status(bin, env) -> Value` (`{gh: "ok"|"missing", accounts: [{login, active}], logged_in}` parsed from `auth status --hostname github.com`, stdout and stderr; only `account <login>` and `Active account: true|false` are read, so token lines never reach the result), `switch(bin, env, login)`, `logout(bin, env, login)`, `login_interactive(bin, env)` (inherits stdio; runs `auth login --web --hostname github.com`).
  - `tests/fixtures/fake-gh.sh` (from step 12) extended: still logs `"$@"` as one line to `__DIR__/gh.log`; answers `repo view acme/a` (WRITE, `defaultBranchRef.name: main`), `acme/b` (READ), `acme/c` (stderr `GraphQL: Could not resolve to a Repository …`, exit 1), `acme/d` (stderr `not logged in`, exit 1); `auth status` prints two accounts (`alice` active, `bob` not) with `Token: gho_****` lines; `auth switch|logout|login` and `pr create` log and exit 0.
  - `crates/app/src/main.rs`: `github status [--json] [--hub <n>]`, `github login [--hub <n>]`, `github logout [--user <l>] [--hub <n>]`; USAGE lines. Tools from `spawn::Tools::from_env(hub or ".", &env)`, env from `spawn::child_env(&std::env::vars().collect(), &token_or_empty, &[])`. Hub resolved like `serve` (`home::active_hub`); with a hub, each auth change appends `{group:"github", key:"account", old, new}` via `hub::audit`; with none, nothing is audited. Text `status` prints one line per account with `(active)`.
  - Unit tests in `github.rs` (fake gh written to a temp dir): `refuses_outside_allowlist` (`["pr","merge","1"]` → Err, `gh.log` absent; AC19/AC20); `allowed_has_no_pr`; `check_access_table` (a → `push`, `Some("main")`; b → `read-only`; c → `not-found`; d → Err containing `not logged in`); `status_parses_accounts` (two accounts, active flags, serialized result contains no `gho_`); `timeout_kills` (a fake that sleeps, 300 ms limit → Err).
  - `crates/app/tests/serve.rs` `github_cli_against_fake` (AC19 CLI): `DTECH_AIDLC_GH=<fake>`, a registered hub; `github status --json` lists both accounts; `github logout --user bob` logs `auth logout --hostname github.com --user bob` and appends exactly one `{group:"github", key:"account"}` line with no `gho_`/`token` substring.
  - Test: `cargo test -p dtech-aidlc-core --locked github::`, `cargo test --locked -p dtech-aidlc-app --test serve github_`.

- [x] **Step 15: HTTP routes: retry, run, repos check, GitHub settings, runner and repos in GET (R7, R15, R18, R19, D12, AC5 HTTP, AC6 HTTP, AC7, AC15 HTTP, AC18 HTTP, AC19 HTTP).** Test-first. `crates/app/src/monitor/http.rs`:
  - `allowed()`: `["api","intents",_,"retry"|"run"]` and `["api","settings","repos","check"]` → `POST`; `["api","settings","github"]` → `GET, PUT`. `hub_api()`: the same four patterns (ids through `valid_id`). The route order stays 405 → Host 421 → Origin 403 → 404 → token 401 → 415 → 400/413 → handler.
  - `Response::err_msg(status, code, message)` → `{"error": code, "message": message}` (used only for 502 `gh_failed`).
  - Handlers (body rules as P2a: retry/run take exactly `{}`):
    - `POST /api/intents/<id>/retry` → `runner::retry` → 200 `runner` object / 404 `no_intent` / 409 `not_blocked`;
    - `POST /api/intents/<id>/run` → `runner::run` → 200 / 404 / 409 `already_managed` | `intent_finished`;
    - `POST /api/settings/repos/check` with exactly `{"name"}` → `github::check_access(ctx.tools.gh, child_env(ctx.base_env, token, []), slug)`; then `repos::set_access`; audit each change (`group "repos"`); 200 with the updated repo list; 404 `no_repo`; gh failure → 502 `gh_failed` with gh's first stderr line, nothing written;
    - `GET /api/settings/github` → `github::status`; `PUT` with exactly `{"switch": "<login>"}` or `{"logout": "<login>"}` (login `[A-Za-z0-9-]{1,39}`) → seam call, one audit line `{group:"github", key:"account", old, new}`, then the new status; anything else 400 `bad_request`; gh failure 502 `gh_failed`.
  - `GET /api/intents/<id>` adds `runner: null | {state, stage, pid, elapsed_ms, retries, spawns, reason, log_tail}` (`elapsed_ms` = now − `started_at` while `running`, else null) and keeps `repos` (`[]` until frozen; each frozen row gains `pr: null`, `ci: null`). `GET /api/tasks/<id>` `intents_detail` rows add `runner` (the state string or null).
  - Unit tests in `http.rs` (`fixture_hub` gains repos and a fake gh in `Ctx.tools`):
    - `retry_route_table` (AC7): a blocked intent; no token 401, `Origin: http://evil` 403, `Host: localhost:12345` 421, valid 200 with `runner.state == "queued"`, again 409 `not_blocked`; Mode 1 `fixture` → 404. `run_route` (AC7): unmanaged plain intent → 200 `queued`, again 409 `already_managed`.
    - `retry_respawns_once` (AC6 HTTP, `#[cfg(unix)]`): a `Runner` with the fake claude in `exit1` mode on the same hub; ticks until `blocked` (1 call); `POST …/retry`; ticks → exactly 2 calls, `retries == 1`.
    - `intent_get_runner_and_log_tail` (AC5 HTTP): a `blocked` `runner.json` with a `log` file → `runner.log_tail` ends with the log's last line, `pid`, `retries`, `reason` present.
    - `intent_get_repos_before_and_after_freeze` (AC15 HTTP): `repos == []` before Design approval; after, one row per repo with `branch`, `pr: null`, `ci: null`.
    - `repos_check_table` (AC18): a → `push` with `default_branch` filled; b → `read-only`; c → `not-found`; d → 502 `gh_failed` with its stored status unchanged; each change appends an audit line; a `PUT /api/settings/repos` add and edit leave `gh.log` empty.
    - `github_settings_routes` (AC19): GET lists `alice` (active) and `bob`; `PUT {"switch":"bob"}` logs `auth switch --hostname github.com --user bob`; `PUT {"logout":"bob"}` logs `auth logout --hostname github.com --user bob`; each appends exactly one `github`/`account` line; no audit line contains `gho_` or `token`; `PUT {"merge":"x"}` → 400.
    - `board_routes_hub_vs_mode1` and `gate_status_table` extended with the new routes (method table rows and Mode 1 404s) — documented additions to P2a tests, rows only.
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http`.

- [x] **Step 16: board UI (R7, R15, R18, R19 UI, D0 step 6).** `crates/app/src/monitor/assets/hub.js`, `index.html`:
  - `intentPage`: a runner panel (state, stage, pid, elapsed, retries, reason, log tail in a `<pre>` via `textContent`); **Retry** only when `blocked` (POST `…/retry`), **Run** only when `runner` is null and the intent is not done/closed (POST `…/run`); the gate panel is hidden while `running`. An Affected repos panel: "Affected repos: chosen at Design" while `repos` is empty, else one row per repo (repo, why, deploy order, branch, PR "—", CI "—"). When `runner.reason` contains `dtech-aidlc back`, it is shown as a copyable command text.
  - `reposGroup`: an Access column (`r.access`, fallback `not-checked`) and a **Check access** button per row (POST `/api/settings/repos/check`, then reload; 502 shows gh's message); the "Access is not checked yet…" note updated to name Check access.
  - New `githubGroup(status)` in `settings()`, rendered into `<section id="hub-github" class="card flex flex-col gap-4" hidden></section>` (new, next to `hub-workflow` in `index.html`): gh state, one row per account with `(active)`, **Switch** and **Sign out** buttons (PUT `/api/settings/github`), and the text "Sign in: run dtech-aidlc-app github login in a terminal".
  - DOM through `h()`/`textContent` only, no `innerHTML`, all requests through the shared `req` (no token in hub.js).
  - Tests in `http.rs`: the existing `assets_are_csp_safe` and `token_stays_in_the_header` cover the new code unchanged; new `hub_js_runner_and_github_hooks` asserts `hub.js` contains `/retry`, `/run`, `/api/settings/repos/check`, `/api/settings/github`, `hub-github`, and no `innerHTML`; `index.html` contains `id="hub-github"`.
  - Manual look (Test stage): `/board/intent/<id>` against `mockup.html` (runner panel, Retry only when blocked, Affected repos before and after freeze); Settings → Repos Access column; Settings → GitHub.
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http::tests::hub_js monitor::http::tests::assets`.

- [x] **Step 17: version 2.16.0 and docs (D0 step 7, AC21).**
  - `Cargo.toml` workspace version `2.16.0`. Refresh `Cargo.lock` with `cargo update --workspace`, which changes only the three workspace crate versions; check that `git diff Cargo.lock` shows nothing else.
  - `CHANGELOG.md` 2.16.0: the runner and its states, auto-queue of new task intents (cost note), Run/Retry, Affected repos for hub task intents, worktrees and branch `aidlc/<id>`, Check access, GitHub settings and `dtech-aidlc-app github`, the env vars `DTECH_AIDLC_CLAUDE`, `DTECH_AIDLC_GH`, `DTECH_AIDLC_GITHUB_URL`, `DTECH_AIDLC_ROOT`, the `not-checked` spelling, the two bug fixes, `ANTHROPIC_API_KEY` scrubbed (log in with `claude` first), gh ≥ 2.40 for switch, Unix only.
  - `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`: the same commands and env vars; "a hub kept in git should ignore `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/` and `.dtech-aidlc/repos/`"; the security limits (deny rules stop mistakes, not a determined agent; method A gives the session the machine `gh` account).
  - Test: the full Proof below, plus `cargo run -q -p dtech-aidlc -- --version` printing `dtech-aidlc 2.16.0`.

## Files touched

| File | Steps | Change |
|---|---|---|
| `crates/cli/src/main.rs` | 1, 5 | `render_task`; `cli_root` used by `run()` and `collect_session` |
| `crates/core/src/intent.rs` | 2, 4, 7, 9 | `traced` guard; `pub fn state`, `pub effective_policy`; brief `task`/`repos`/template/headings; Design report check; `freeze_repos` in `gate_inner` and `agent_review`; `reset_from` stale; Build revision over worktrees |
| `crates/core/src/config.rs` | 3 | `claude_bin` validation and getter, `hub_mode`, `runner_limits`; unit tests |
| `crates/core/src/hub.rs` | 3 | test assert only |
| `crates/core/src/runner.rs` (new) | 4 | `Run`, `load/update/all`, `queued_order`, `enqueue`, `retry`, `run`, `human_needed`, `log_tail`, `Next`, `decide`; unit tests |
| `crates/core/src/task.rs` | 4 | `add_intent` → `runner::enqueue` |
| `crates/core/src/lib.rs` | 4, 8, 14 | `pub mod runner; pub mod worktree; pub mod github;` |
| `crates/core/src/stages.rs` | 6 | `HUB_SPEC_SECTION` |
| `assets/templates/spec-affected-repos.md` (new) | 6 | the D8 section |
| `crates/core/src/repos.rs` | 6, 7, 8 | `access`, `list_hub` `not-checked`, `Affected`, `affected`, `set_access`; temporary `base` (moved in 8) |
| `crates/core/src/worktree.rs` (new) | 8, 9 | `base`, `ensure_clone`, `prepare`, `reconcile`, `evidence`; fixtures and tests |
| `crates/core/src/github.rs` (new) | 14 | `ALLOWED`, `gh`, `check_access`, `status`, `switch`, `logout`, `login_interactive`; tests |
| `crates/app/src/lib.rs` | 10, 11 | `pub mod spawn;`, `#[cfg(unix)] pub mod runner;` |
| `crates/app/src/spawn.rs` (new) | 10 | `Tools`, `child_env`, `settings_json`, `prompt`, `agents_json`, `RUNNER_RULES`, `rules`, `argv`; tests |
| `crates/app/src/runner.rs` (new) | 11, 12 | `Runner`: `tick`, `start`, `kill_group`, `recover` |
| `crates/app/src/monitor/mod.rs` | 13 | runner thread, `runner:` line, non-unix line |
| `crates/app/src/monitor/http.rs` | 2, 6, 7, 13, 15, 16 | missing-intent test; `not-checked` and access-400 tests; step 7 test edits (`write_art` task-intent Affected repos, `tasks_api` frozen `repos` expectation); `Ctx.tools/base_env`, `serve` args; new routes and GET fields; `err_msg`; tests |
| `crates/app/src/main.rs` | 14 | `github status|login|logout`, USAGE |
| `crates/app/src/monitor/assets/hub.js` | 16 | runner panel, Affected repos panel, Access column, Check access, `githubGroup` |
| `crates/app/src/monitor/assets/index.html` | 16 | `#hub-github` container |
| `crates/cli/Cargo.toml` | 11 | `[[test]] runner` |
| `tests/fixtures/fake-claude.sh` (new) | 10, 11, 12 | recording fake with modes |
| `tests/fixtures/fake-gh.sh` (new) | 12, 14 | recording fake gh (log only in 12, canned answers in 14) |
| `tests/runner.rs` (new) | 11, 12 | AC3–AC6, AC8–AC12, AC17, AC20, note 3 |
| `tests/hub.rs` | 1, 4, 5, 7, 13 | task text/JSON, auto-queue, `DTECH_AIDLC_ROOT`, Affected repos and freeze tests; `Server::start` env guard |
| `tests/telemetry.rs` | 2 | `missing_intent_records_no_event` |
| `tests/common/mod.rs` | 7 | `write_artifact` adds Affected repos for task-intent Design |
| `tests/repos.rs` | 6 | `not checked` → `not-checked` (one line) |
| `crates/app/tests/serve.rs` | 13, 14 | `app()` env guard; `hub_startup_runner_line`; `github_cli_against_fake` |
| `Cargo.toml`, `Cargo.lock` | 17 | 2.16.0 |
| `README.md`, `CHANGELOG.md`, `docs/cheatsheet.md`, `docs/runbook.md` | 17 | runner, env vars, GitHub, ignore rules, security limits |

Unchanged on purpose: `assets/agents/*`, `assets/commands/*`, `assets/templates/spec.md`, `crates/core/src/install.rs` (`DENY`, `HOOK`), `crates/app/src/mcp/*`, `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/config.rs`, `tests/e2e.rs`, `tests/policy.rs`, `tests/registry.rs`.

## Risks

What this change could break:
- **Autonomous sessions with push rights (spec critical risk).** A spawned session has `allow: Bash` and the machine `gh` login. Guards here: the env allowlist (no `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN`, no token-bearing value); deny rules for the gate verbs, `decide`, `token`, `gh pr merge`, the token file, and (note 1) Edit/Write on the hub files that decide gates (`state.json`, `runner.json`, `config.json`, `repos.json`, the audit log, the session's own `settings.json`); no hub root in `--add-dir`; the seam refuses `pr merge`. Deny rules stop mistakes, not a determined agent (`sh -c`, `gh api -X PUT …/merge`, `echo > state.json` through Bash are not matched). This needs explicit human sign-off, as the spec says.
- **Cost and unexpected spawns.** New task intents queue at creation, so `app serve` on a hub spawns `claude -p` at once. The `runner:` startup line shows the queue. P2a and plain intents never run without Run. Tests can never reach a real binary: every test `Tools` is a temp-dir fake (asserted), and the test helpers that start `serve` set `DTECH_AIDLC_CLAUDE`/`DTECH_AIDLC_GH` to missing temp paths.
- **Writes into the user's own clones.** `prepare` fetches, creates branch `aidlc/<id>` and a worktree entry in a `path` clone. `reconcile` only removes folders under `<hub>/.dtech-aidlc/worktrees/<id>/` with `git worktree remove --force` and never deletes a branch or touches the user's checkout. Proven by step 8's tests on local clones.
- **Process control.** Kills target the recorded process group, after `ps` confirms the claude path on restart. A session that calls `setsid` escapes (known limit). The 5 s TERM grace is a poll, so the tick thread is blocked at most 5 s per kill.
- **P2a behaviour.** `traced` change (step 2) could hide a real error event: the guard only fires on an error for an id with no `state.json`. The Affected-repos rules are limited to task intents (see "Interpretation" above), so P2a's plain-intent hub tests run unchanged; the P2a tests with task intents reaching Design are `task_done_cli_and_suggest` (shared `write_artifact` helper change) and `tasks_api` (its own `write_art` helper, two documented test-only edits in step 7). The `access` spelling changes in three test lines. `serve` gains a second startup line, after the P2a first line.
- **The gate path.** `freeze_repos` runs inside `gate_inner` and `agent_review` on Design approve; a parse failure refuses the approve and writes nothing (test in step 7). Mode 1 and plain hub intents never call it.
- **Build revision.** Multi-repo revisions depend on `origin/<default_branch>` existing in each worktree's base; a missing ref fails closed (the review is refused, not mis-bound).
- **Runner vs CLI races.** The runner never writes `state.json`; `runner.json` is written under a per-process mutex. CLI `start --task` and `serve` can race on a new `runner.json` (create-only, low risk; ponytail note).
- **Claude CLI flags assumed** (`--agents`, `--settings`, `--append-system-prompt`, `--strict-mcp-config`). A missing flag shows as a `blocked` run with the CLI error in the log tail. Without hub root in `--add-dir`, a session may be unable to read hub-level inputs outside its cwd and add-dirs (`lessons.md`, a parent intent) if Claude limits reads to working dirs; the failure shows in the log, and the fix is an add-dir for those exact files, not the hub root.

Riskiest step: **step 11** (app `Runner`): it spawns processes, sets process groups, kills them on timeout and restart, and is the only code that turns queue state into running sessions. It is test-first with fakes for every row of the scheduling and kill behaviour. Step 12 is second: it proves the whole autonomous chain (gates, worktrees, settings, env) end to end. Step 7 is third: it changes the human and delegated Design approve.

Deviations from the spec wording, for acceptance with this plan:
- Affected-repos rules apply to hub task intents only (reason above); `tests/common/mod.rs` `write_artifact` gains the section for them.
- `--add-dir` never includes the hub root, and the settings deny the six note-1 hub paths (spec D6 listed the hub root; the design reviewer asked to drop it).
- `RUNNER_RULES` gains two sentences (CLI not MCP; nested-subagent fallback, notes 4/5).
- `runner:` is a separate stderr line, not appended to the hub line.
- The fake claude records per-call folders, not `calls.jsonl`.
- Signatures refined: `Tools::from_env(hub, env)`, `settings_json(home, hub, stage, clones)`, `decide(…, repos_change)` with `timeout_ms` read from `Run`, `pick` → `queued_order` plus slot counting in `tick`.
- 502 `gh_failed` bodies carry `message` (gh's first stderr line), via a new `Response::err_msg`.
- `serve` test helpers set the two fake-binary env vars (a P2a helper edit, safety only).

Rejected options:
- **A `libc` dependency for `killpg`/`getpgid`.** No new dependencies; `process_group(0)` is std and `kill -- -<pgid>` covers signals.
- **A second spawned process as the delegated reviewer.** Spec D4 keeps the review inside the loop session; a second process would double cost and add a new evidence path.
- **The runner writing `state.json`** (for example a "runner" history entry). D1/D7 keep stage history authoritative and avoid racing the CLI.
- **Applying Affected repos to every hub intent.** Breaks every P2a test that reports Design in a hub with plain `start`, against AC21.
- **Passing the hub root as `--add-dir` and relying on deny rules alone** (spec D6 as written). Rejected per note 1: least access first, deny rules second.
- **Respawning automatically after a failed session.** R6: one spawn per run; Retry is the human decision.
- **Writing `calls.jsonl` from the sh fake.** Multi-line prompts make JSON escaping in sh fragile; per-call folders are exact.
- **A fixed 5 s sleep between TERM and KILL.** Polling ends at once for a well-behaved group and keeps tests fast.
- **Building the gh seam in `crates/app`.** Spec puts it in core so `repos` and the CLI share it; core already runs `git`, and the P2a no-`Command` rule covers only `repos.rs`, `hub.rs`, `task.rs`.

- **Build deviations (recorded after implementation).** `runner::update` returns `Result<Result<Run,E>,String>`; `worktree::frozen` and shared `default_branch` helpers added; `Runner::start` uses an empty token filter when the token file is missing; the `restart_keeps_states` assertion was relaxed as the reviewer nit proposed; the optional AC17 runner end-to-end check was not added (only `repos_change_blocks`); `fixture_hub` unchanged, new `fixture_gh()` helper; retry/run return `{"runner": ...}`; `github::active` shared helper; extra documented P2a test edits: `tasks_api` expectation gains `"runner": "queued"`; test-side Ctx/serve signature changes from step 13.

## Proof

Per step: the narrow command named in the step, then the commit gate.

- Commit gate (every step), from the repo root:
  - `cargo test --workspace --locked`
  - `cargo clippy --workspace --locked --all-targets -- -D warnings`
- Step-specific checks:
  - Step 6: `git diff --exit-code 825f1a6 -- assets/templates/spec.md` (AC13). `grep -n "Command" crates/core/src/repos.rs crates/core/src/hub.rs crates/core/src/task.rs` prints nothing (P2a AC8 still holds).
  - Steps 10 to 15: `grep -rn 'Command::new("claude")\|Command::new("gh")' crates tests` prints nothing (AC0, note 2).
  - Step 14: `grep -rn '"merge"' crates/*/src` shows no gh argument; `grep -n '("pr"' crates/core/src/github.rs` prints nothing (AC20).
  - Step 17: `grep -n '^version = "2.16.0"' Cargo.toml` and `grep -n "2.16.0" CHANGELOG.md` match; `cargo run -q -p dtech-aidlc -- --version` prints `dtech-aidlc 2.16.0`.
- Final gate (AC21), on the step 17 commit:
  - `cargo test --workspace --locked` exits 0; `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0.
  - `git diff 825f1a6 -- tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs tests/policy.rs tests/registry.rs assets/agents assets/commands assets/templates/spec.md crates/core/src/install.rs` is empty.
  - `git diff 825f1a6 -- tests/repos.rs crates/app/tests/serve.rs tests/hub.rs crates/app/src/monitor/http.rs tests/common/mod.rs` shows, in existing tests, only the documented edits: the `not-checked` lines, the env guard in `app()`/`Server::start`, `write_artifact`'s task-intent section, the two step 7 `http.rs` test edits (`write_art`'s task-intent section and the `tasks_api` frozen `repos` expectation), and the added route rows in `board_routes_hub_vs_mode1`/`gate_status_table`.
- Real home untouched (AC0). The Test stage runs this before and after `cargo test --workspace --locked`, with no other dtech-aidlc process using the real home, and puts both outputs in the test report; they must be identical:
  - macOS: `test -e ~/.dtech-aidlc && stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token 2>/dev/null || echo absent`
  - Linux: the same with `stat -c %Y`.
  - `grep -n "DTECH_AIDLC_HOME" tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs tests/hub.rs` shows every spawn site sets it.
- No network: `grep -rn "https://github.com" tests crates/*/src/*test* 2>/dev/null` shows no test URL; every test `github_url` is `file://`.
- Manual (Test stage): `/board/intent/<id>`, Settings → Repos and Settings → GitHub against `mockup.html` (AC7, AC15 manual halves), with a temp `DTECH_AIDLC_HOME`, `DTECH_AIDLC_CLAUDE=<fake>`, `DTECH_AIDLC_GH=<fake>` and `dtech-aidlc-app serve --hub <name>`.

# Spec: v3 P2b: runner spawns claude -p, worktrees, AI-chosen repos, GitHub auth (docs/plans/v3-core-app-hub)

Source: `intent.md` (approved), plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` ("P2", "Approve trên hub" incl. "Trạng thái runner", "Repo do AI chọn", "Repo GitHub" incl. "GitHub auth quản lý trên hub"), `architecture.html` (runner + gate flow, approve security boundary), `mockup.html` (board intent, settings). Parent: P2a spec `.dtech-aidlc/intents/v3-p2a-hub-init-tasks-board-and-gate-app/spec.md` (2.15.0). Its conventions are kept:
- route check order: 405, then Host **421**, then Origin 403, then 404, then token 401;
- one core function per action, called by both the CLI and the board;
- writes through `util::write_atomic`, audit lines appended to `settings-audit.jsonl`.

Target version: **2.16.0**. Mode 1 changes are limited to the two bug fixes (R1, R2) and one opt-in env var, `DTECH_AIDLC_ROOT`, which has no effect when unset (R9).

The P2a user decisions still hold:
- a bad Host returns 421 and a bad Origin returns 403;
- the CLI may approve a `delegated` stage.

Out of scope exactly as in intent.md: GitHub method B (keychain PAT, `GH_TOKEN`, credential helper, `set-token|remove-token`), the device-code UI, P2c (AI profiles, extensions), live PR/CI status, GitHub App/GHES and the plan-wide exclusions.

## Requirements

Each requirement traces to the intent's Problem (P), Outcome (O) and success signal (S1..S21).

| ID | Requirement | Traces to |
|---|---|---|
| R1 | Task commands print task-shaped text: `task new` shows the new id and title and never the "No intents yet" line. `task list` and `task show` print no row made only of `-`. `--json` output is byte-identical to 2.15.0. | P defect 1, S1 |
| R2 | An operation on an intent id that has no `state.json` records **no** telemetry event, whatever the outcome. This holds for every `traced` caller: `next`, `report`, `approve`, `reject`, `back`, `skip`, `close`, `decide`, `review`, and the board gate POST (still 404). `/monitor` shows no phantom intent. | P defect 2, S2 |
| R3 | Each hub intent that the runner manages has a persisted runner state, stored in `<intent>/runner.json` apart from the stage. The value is one of `queued`, `running`, `awaiting_approval`, `blocked` or `done`, and it survives an `app serve` restart. | O, S3 |
| R4 | The runner schedules first come, first served by the time an intent entered `queued`, with at most `max_parallel` intents `running` (default 1 when the key is absent). | O, S4 |
| R5 | A stage session that runs longer than `stage_timeout` (default 30m when absent) is killed with its whole process group. The intent becomes `blocked`, and the reason and log tail are kept for the board. | O, S5 |
| R6 | The runner spawns **one** session per stage run and never respawns it on its own. Repairs happen only inside that session, through the loop manager's existing limit of 2 repairs per stage. A session that ends without moving the stage forward leaves the intent `blocked` until a person retries it. | O, S6 |
| R7 | `/board/intent/<id>` shows the runner state, pid, elapsed time, retries, reason and log tail. A `blocked` intent has Retry, and an intent with no runner state has Run. Both POST routes use P2a's guards (401, 403, 421) and move the intent to `queued`. | O, S7 |
| R8 | Gates under the runner work as follows, with no change to the loop-manager or gate rules (§D4):<br>- A `human` gate on a `ready` stage gives `awaiting_approval` and no process runs. After a board or CLI decision, the next stage (or the rejected stage) is queued.<br>- A `delegated` gate on Plan..Test is decided by the loop session's own separate reviewer subagent, through `dtech-aidlc review`.<br>- Deploy and Maintain run as their own stage sessions and stop at the human gate. | O, S8 |
| R9 | The claude binary is resolved once: `DTECH_AIDLC_CLAUDE`, else `config.json` `claude_bin`, else `claude` on PATH. The CLI honours `DTECH_AIDLC_ROOT` (it must be a registered hub) as its root, so a session whose cwd is an intent folder or a worktree still reaches the hub. | O, S9, S12 |
| R10 | The child env is built from an explicit allowlist (§D6). It holds no `ANTHROPIC_*` or `CLAUDE_CODE_*` variable and no variable whose value contains the board token. No file the runner writes, in the intent folder or in any worktree, contains the token. | O, S10 |
| R11 | Each session gets a generated settings file (`--settings`) that denies `Bash(dtech-aidlc approve|reject|back|skip|close|decide:*)`, `Bash(dtech-aidlc-app token:*)`, `Read(~/.dtech-aidlc/token)` (and the absolute token path of the resolved home) and `Bash(gh pr merge:*)`. In Plan and Design it also denies Edit and Write on every base clone. | O, S11, S20 |
| R12 | Plan and Design run with cwd = `<hub>/.dtech-aidlc/intents/<id>` and no worktree exists. Build, Test, Deploy and Maintain run with cwd = `<hub>/.dtech-aidlc/worktrees/<id>/`, which holds one worktree per frozen repo. | O, S12 |
| R13 | In a hub, the design template and its required headings gain `## Affected repos` (Repo, Why, Deploy order, plus notes on hints that were dropped or added). Mode 1's template, headings and `next` output are unchanged. | P, S13 |
| R14 | `report` of Design in a hub refuses, with a clear message:<br>- a missing or empty section;<br>- a repo not in `repos.json`;<br>- a duplicated repo;<br>- a bad Deploy order;<br>- a repo whose stored access is `read-only` or `not-found`.<br>`not-checked` is accepted. A valid section is accepted. | P, S14 |
| R15 | Design approval, by either the human or the delegated path, freezes `repos[]` and `repos_revision` (the spec revision) in the intent state. The board shows "Affected repos: chosen at Design" before that. After it, the board shows one row per repo: why, deploy order, branch `aidlc/<id>`, and PR and CI placeholders. | O, S15 |
| R16 | At Build start, the runner gives each frozen repo one worktree on branch `aidlc/<id>`, made from `origin/<default_branch>`. The base is the local clone `path` after a `git fetch origin`, or a one-time clone into `<hub>/.dtech-aidlc/repos/<name>/`, which later intents reuse. | O, S16 |
| R17 | A Build that needs another repo set stops and writes `repos-change.md`. The intent becomes `blocked` and the board shows the `back` command. After `back` to Design, `design` is marked stale (hub intents only). Once Design is re-approved, the next Build start removes the worktrees of the dropped repos. | O, S17 |
| R18 | Settings → Repos "Check access" runs `gh repo view` through the GitHub seam. It sets `access` to `push`, `read-only` or `not-found` (default `not-checked`) and fills a missing `default_branch`. It is the only repo action that runs `gh`; saving a repo still runs no process. | P, S18 |
| R19 | Settings → GitHub shows the machine `gh` account and its status, and offers switch and sign out. `dtech-aidlc-app github status|login|logout` work from the terminal. Every `gh` call goes through one seam (`github::gh`) with an allowlist of subcommands. Each auth change appends one audit line that holds no secret. | P, S19 |
| R20 | Deploy may push `aidlc/<id>` and open one PR per repo, using the session's machine `gh` login. No hub code path calls a merge: the seam refuses `pr merge` and the session settings deny it. | O, S20 |
| R21 | `cargo test --workspace` and `cargo clippy --workspace` pass. Tests never run the real `claude` or `gh`, never open a network connection and never touch the real home. P1 and P2a behaviour is unchanged apart from R1, R2 and the `access` value spelling (§D10). | S21, Signals preamble |

## Design

### D0. Files changed, in Build order

The order lets Build fix the bugs first. Each step is one reviewable commit with its own tests.

| Step | File | Change |
|---|---|---|
| 0 | `crates/cli/src/main.rs` | New `fn render_task(v: &Value) -> String`, used by `task new|list|show|done` in `main` in place of `render`.<br>- List: one fixed-width row per task, `id  status  title  (N intents)`, or `No tasks yet. Create one with dtech-aidlc task new "<title>".` when empty.<br>- One task: `key: value` lines. `intents` and `repo_hints` are joined with `, `, and an empty list shows as `none`.<br>The generic `render` is unchanged. Root cause: the generic `render` takes any object with an `intents` array as the `status` list (main.rs:228) and prints its id strings as rows of `-`. |
| 0 | `crates/core/src/intent.rs` `traced()` | After `f()`, if the result is an error and the given id has no `<intents>/<id>/state.json`, return without recording. Successful results and errors on existing intents record as today. All callers share this one guard, so the CLI, MCP and the board gate are all fixed. Old phantom events already in a telemetry DB stay (known limit). |
| 1 | `crates/core/src/runner.rs` (new) | The runner data model and its pure decisions (§D2, §D3):<br>- `Run` struct and `load`/`save` of `runner.json`, with a process-wide `Mutex` around read-modify-write;<br>- `enqueue(root, id)`, `retry(root, id)`, `pick(hub, now)`;<br>- `fn decide(st: &Value, run: &Run, policy: Option<&str>, exited: Option<i32>, now_ms: i64, timeout_ms: i64) -> Next`;<br>- `human_needed(stage, policy)`, `log_tail(path)`.<br>It spawns no process. |
| 1 | `crates/core/src/task.rs` | `add_intent` calls `runner::enqueue` after the intent is created, so board "Add intent" and `start --task` both queue. |
| 1 | `crates/core/src/config.rs` | `validate` accepts an optional `claude_bin`: an absolute path string of at most 4096 chars. New `pub fn hub_mode(root) -> Result<bool,String>`, true when `gates` is present (the same signal P2a's policy uses). New `pub fn runner_limits(root) -> (u64, i64)`: `max_parallel` (default 1) and `stage_timeout` in ms (default 30m). |
| 1 | `crates/core/src/stages.rs`, `assets/templates/spec-affected-repos.md` (new) | `pub const HUB_SPEC_SECTION = include_str!(…)` holds the `## Affected repos` heading, a comment and the table header. It is appended to the design template and its headings only in hub mode, so `assets/templates/spec.md` stays Mode 1's (§D8). |
| 1 | `crates/core/src/intent.rs` | Hub-only additions:<br>- `brief()` gains `task {id,title,description,repo_hints}` and `repos` (every hub repo with description and `clone`, which is the base path or `null`; plus `worktree` from Build on).<br>- `report` design runs `repos::affected` (R14).<br>- New `fn freeze_repos(root, &mut st)`, called on a design approve in both `gate_inner` and `agent_review`.<br>- `reset_from` marks the target stage `stale` when its artifact exists and `st` has `repos` (hub task intents only; Mode 1 unchanged).<br>- `build_implementation_revision` takes the worktree path when the intent has frozen repos (§D9). |
| 1 | `crates/core/src/repos.rs` | `HubRepo` gains `access: Option<String>`, stored and never accepted from a PUT body. An edit keeps it unless `github` changed. `list_hub` returns `access` or `"not-checked"`. New `pub fn affected(spec_text, &[HubRepo]) -> Result<Vec<Affected{name, why, deploy_order}>, String>` and `pub fn set_access(root, name, access, default_branch: Option<&str>) -> Result<(old,new),…>`. |
| 1 | `crates/cli/src/main.rs` | `fn cli_root() -> Result<PathBuf,String>`: if `DTECH_AIDLC_ROOT` is set, it must canonicalize to a path that `hub::find` returns as itself; otherwise the error is `DTECH_AIDLC_ROOT <p> is not a registered hub`. If unset, the root is `.` as today. Used by `run()` and `collect_session`. |
| 2 | `crates/app/src/runner.rs` (new, `#[cfg(unix)]`) | `pub struct Runner { hub, home, tools: Tools, base_env: Vec<(String,String)>, children: HashMap<String, Child> }`; `pub fn tick(&mut self, now_ms)`; `pub fn recover(&mut self)` for restart (§D5); `fn spawn(&mut self, id, stage)`; `fn kill(pgid)` sends `kill -TERM -- -<pgid>`, waits 5 s, then sends `-KILL`. Children start with `CommandExt::process_group(0)`, and their stdout and stderr go to `<intent>/runs/<stage>-<n>.log`. |
| 2 | `crates/app/src/monitor/mod.rs` | When a hub is active and the platform is unix, start a thread that runs `recover()` once, then `tick(util::now_ms())` every second. The startup line adds `runner: <q> queued, max_parallel <n>`. On other platforms it prints `runner: not supported on this platform` and the board still works. |
| 3 | `crates/app/src/spawn.rs` (new) | Pure builders (§D6):<br>- `Tools::from_env(hub)` gives `{claude, gh, github_url}`;<br>- `child_env(base, token, extra) -> Vec<(String,String)>`;<br>- `settings_json(home, stage, base_clones) -> Value`;<br>- `argv(tools, hub, id, stage, model, dirs) -> Vec<OsString>`;<br>- `prompt(stage, id) -> String` (the embedded command body with `$ARGUMENTS` replaced and front matter removed);<br>- `agents_json(root) -> Value` (all 7 embedded agents with their configured model);<br>- `RUNNER_RULES`. |
| 4 | `crates/core/src/worktree.rs` (new) | `base(hub, repo) -> PathBuf`, `ensure_clone(hub, repo, github_url)`, `prepare(hub, id, repos, github_url) -> Result<Vec<PathBuf>,String>` (fetch, then `worktree add`, idempotent, §D9) and `reconcile(hub, id, keep)`. Every git call is `git -C <dir> …`; the only network is fetch and clone to `github_url`. |
| 5 | `crates/core/src/github.rs` (new) | The one `gh` seam: `pub fn gh(bin, env, args) -> Result<Output,String>`. It refuses anything outside `ALLOWED` = `repo view`, `auth status`, `auth switch`, `auth logout`, `auth login`, `api user`, and has a 30 s timeout. Built on it: `check_access(bin, env, slug) -> Result<(access, default_branch), String>`, `status(bin, env) -> Value`, `switch`, `logout`, `login_interactive`. |
| 5 | `crates/app/src/main.rs` | `dtech-aidlc-app github status|login|logout [--user <login>] [--hub <name>]`. Audit goes to the active hub when there is one (§D11). |
| 6 | `crates/app/src/monitor/http.rs` | New routes (§D12). `GET /api/intents/<id>` adds `runner` and the frozen-repo rows; `/api/tasks/<id>` `intents_detail` rows add `runner` (the state string). |
| 6 | `crates/app/src/monitor/assets/hub.js` | `intentPage` gets a runner panel (Retry, Run) and an Affected repos panel. `reposGroup` gets an Access column and a Check access button. New `githubGroup` in `settings()`. DOM through `h()`/`textContent` only, as in P2a. |
| 6 | `crates/app/src/monitor/assets/index.html` | One empty hidden container for the GitHub settings group. |
| 7 | `Cargo.toml`, README, CHANGELOG | 2.16.0. Document the runner, `DTECH_AIDLC_CLAUDE`, `DTECH_AIDLC_GH`, `DTECH_AIDLC_GITHUB_URL`, `DTECH_AIDLC_ROOT`, and that new task intents auto-queue. |

No change to `assets/agents/*`, `assets/commands/*` or `install::DENY`. The loop manager keeps "Never dispatch Deploy or Maintain" and "stop at the Test boundary" word for word.

### D1. `runner.json`

```json
{"state": "running", "stage": "design", "queued_at": 1765880000000, "started_at": 1765880003000,
 "pid": 48122, "spawns": 1, "retries": 0, "reason": null, "log": "runs/design-1.log", "exit": null}
```

- `pid` is also the process-group id (`process_group(0)`).
- `spawns` counts sessions of the current stage.
- `retries` counts board Retry actions on the current stage. It is the "retries" the board shows and is reset when the stage changes.
- `log` is relative to the intent folder.
- Timestamps are epoch ms, so tests can call `tick(now)` with a chosen clock.
- Only the runner, the Retry and Run routes, and `task::add_intent` write it, always under the mutex and through `write_atomic`. The intent's `state.json` is never written by the runner, so the runner cannot race the CLI on stage state.
- An intent with no `runner.json` is not managed. This covers intents from P2a and plain `start`, so starting 2.16.0 never spawns sessions for them.

### D2. Scheduling (`runner::pick`, `tick`)

Each tick does three things:

1. It lists the hub intents that have a `runner.json`.
2. It updates each `running` entry: exit, timeout, or the stage moved on (§D3).
3. While `running < max_parallel`, it takes the `queued` entry with the smallest `(queued_at, id)` and runs `decide` on it. That leads to `awaiting_approval` or `done` without a spawn, or to a spawn and `running`.

`max_parallel` and `stage_timeout` are reread every tick, so a Workflow change applies at once. A stage that is already running keeps the timeout it started with: `timeout_ms` is stored at spawn.

An intent that re-enters `queued`, after an approval or a reject, gets a new `queued_at` and joins the tail of the queue.

### D3. Runner decisions (`runner::decide`)

`human_needed(stage, policy)` = `policy == Some("human") || stage ∈ {deploy, maintain}`. Deploy and Maintain count as human even when configured `delegated`, because `agent_review` covers only Plan..Test. The reason then says "stage <s> is delegated but agent review covers only Plan–Test; decide it with `dtech-aidlc approve|reject`" (the CLI may decide delegated stages, a P2a decision; the board refuses them).

| From | Condition (read from `state.json` and the child) | To |
|---|---|---|
| any | intent `closed` or `done` (kill the child if running) | `done` (`reason: "closed"` or null) |
| queued | current stage `ready` and `human_needed` | `awaiting_approval` |
| queued | Build..Maintain and the worktree `prepare` fails | `blocked` (reason = the git error) |
| queued | otherwise | spawn, then `running` |
| running | child alive, `now - started_at > timeout_ms` | kill the group, then `blocked` ("stage_timeout <t> exceeded") |
| running | child alive and the current stage is no longer `run.stage` | kill the group after a 10 s grace, then evaluate as an exit |
| running | exited and the stage moved (approved, skipped, or reset by a human) | `queued` |
| running | exited and `repos-change.md` was modified after `started_at` | `blocked` (§D9) |
| running | exited, stage `ready`, `human_needed` | `awaiting_approval` |
| running | exited, stage `ready`, delegated | `blocked` ("ready but the delegated review made no decision") |
| running | exited, stage not `ready` | `blocked` ("session exited <code> without reporting") |
| awaiting_approval | stage no longer `ready` or no longer current | `queued` |
| blocked | Retry | `queued` (`retries += 1`, `reason = null`) |

The log tail (the last 40 lines, at most 8 KiB) is read at request time from `log` and is not copied into `runner.json`.

### D4. What a session runs (open questions 1 and 2)

- **Plan, Design, Build, Test.** The prompt is the embedded `dtech-aidlc-loop` command with `$ARGUMENTS` = the id, so the loop manager coordinates as it does today.
  - It delegates the stage agent and then a **separate reviewer subagent inside the same session**. The reviewer records its decision with `dtech-aidlc review <id> <stage> approve|reject <review_revision>`, which is `via: agent-review` with `by: delegated-agent-reviewer` (existing evidence, with `identity_authenticated: false`).
  - The session never uses `decide` or `via: ask` and never impersonates a human. `decide` is denied in the settings as well.
  - The runner adds `--append-system-prompt RUNNER_RULES` (below). It tells the session to stop once its stage is decided or waits for a human, which narrows the loop's own stop points and changes no rule.
  - As a backstop, the runner kills a session whose stage has moved on (§D3), so each session covers exactly one stage. This is needed because cwd changes between Design and Build.
- **Deploy, Maintain.** The prompt is the embedded `dtech-aidlc-deploy` or `dtech-aidlc-maintain` command. The runner calls the releaser or operator directly and **does not go through the loop manager**, so the loop's "Never dispatch Deploy or Maintain" stays true. The stage reports, its default `human` gate gives `awaiting_approval`, and a person decides on the board or with the CLI.
- **Repairs (R6).** Repairs are the loop's own (2 per stage per invocation) inside the one session. The runner spawns once per run (`spawns` = 1) and spawns again only after a human Retry, a human reject, or a stage change.
- **`RUNNER_RULES`** (constant, with id, stage and paths filled in):
  > You run under the dtech-aidlc hub runner for intent `<id>`, stage `<stage>`. No person is present: never ask questions; if you need a human decision, stop and say why. Work only on stage `<stage>`; stop as soon as it is approved, waits for a human, or cannot continue. Never run approve, reject, back, skip, close or decide. Hub: `<hub>`; dtech-aidlc commands reach it through DTECH_AIDLC_ROOT. Do not push before Deploy. Deploy pushes `aidlc/<id>` and opens one PR per repo in Deploy order, linking the PRs to each other; never merge. If Build needs a different repo set, write `<intent>/repos-change.md` (repos to add or drop, and why) and stop without reporting.
- **`--agents`** carries the 7 embedded agent prompts, with `config::model_for` models. The session therefore does not depend on `.claude/` files in the cwd, and nothing is written into worktrees.

### D5. Restart, start and Retry (open questions 3, 4, 5)

- **Restart (`recover`).** For each `running` entry, there is no `Child` handle after a restart.
  - If `ps -o command= -p <pid>` still shows the configured claude binary, the group gets TERM, then KILL.
  - In every case the entry becomes `blocked` with the reason "app serve restarted while `<stage>` was running; the session was stopped. Retry to run it again."
  - `queued` and `awaiting_approval` entries keep their state.
- **What starts the runner.**
  - New intents created through `task::add_intent` (board "Add intent" and `start --task`) are queued at creation. A CLI start with no serve running stays `queued` until serve starts.
  - Other hub intents get a **Run** button (`POST …/run`), which creates `runner.json` in `queued`.
  - CLI gate actions on a managed intent are allowed and picked up on the next tick: approve or reject at `awaiting_approval` queues the next run, and `close` ends the run.
  - CLI writes while a session runs are a known limit: there is no per-intent lock (plan exclusion). The board shows no gate panel while the intent is `running`.
- **Retry.**
  - Allowed only from `blocked`. It increments `retries`, which is the number shown, and queues the intent.
  - It does not reset a counter, because there is none to reset: the loop's repair limit is per invocation, so each retried session again has at most 2 repairs.
  - Retry is the human decision that allows another bounded attempt.

### D6. Spawn: argv, env and settings (R9..R12)

```
<claude> -p <prompt> --append-system-prompt <RUNNER_RULES> --settings <intent>/runs/settings.json
         --agents <json> [--model <m>] --strict-mcp-config --add-dir <d>...
```

- **`--model`**: the loop manager's model for Plan..Test, or the releaser's or operator's model for Deploy and Maintain. It is omitted for `inherit`.
- **`--add-dir`**:
  - Plan and Design: every existing base clone (§D9) and the hub root.
  - Build..Maintain: the intent folder and the hub root.
- **`--strict-mcp-config`** with no config: no MCP servers are loaded.
- **cwd**: as R12. The parent dir `<hub>/.dtech-aidlc/worktrees/<id>/` contains one folder per repo name.
- **Env** (`child_env`): `env_clear()`, then only these names from the base env when present:
  - `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`;
  - `SSH_AUTH_SOCK` (for git over ssh);
  - `GH_CONFIG_DIR` (the machine `gh` login, method A; this is the "GitHub credential variable" when one is in use);
  - `DTECH_AIDLC_HOME`, `DTECH_AIDLC_TELEMETRY`.

  Then it sets `DTECH_AIDLC_ROOT=<hub>`. Any allowed variable whose value contains the token is dropped. `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN` and `GITHUB_TOKEN` are never passed. The base env is a parameter: serve passes `std::env::vars()` and tests pass a built map, so nothing mutates the process env.
- **Settings** (`runs/settings.json`, rewritten at each spawn, no secret):
  ```json
  {"permissions": {
     "allow": ["Bash", "Read", "Edit", "Write", "Glob", "Grep", "Agent", "TodoWrite"],
     "deny": ["Bash(dtech-aidlc approve:*)", "Bash(dtech-aidlc reject:*)", "Bash(dtech-aidlc back:*)",
              "Bash(dtech-aidlc skip:*)", "Bash(dtech-aidlc close:*)", "Bash(dtech-aidlc decide:*)",
              "Bash(dtech-aidlc-app token:*)", "Bash(gh pr merge:*)",
              "Read(~/.dtech-aidlc/token)", "Read(/<abs home>/token)",
              "Edit(/<base clone>/**)", "Write(/<base clone>/**)"]},
   "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "dtech-aidlc telemetry collect-session --hook || true"}]}]}}
  ```
  The `Edit` and `Write` denies on base clones are added for Plan and Design only. `/<abs home>` uses Claude's `//` absolute-path form. The `hooks` shape matches what `install` writes (`install::HOOK`), so session usage reaches the hub telemetry through `DTECH_AIDLC_ROOT`.
- **Tools**:
  - `DTECH_AIDLC_CLAUDE`, else `claude_bin`, else `claude`;
  - `DTECH_AIDLC_GH`, else `gh`;
  - `DTECH_AIDLC_GITHUB_URL`, else `https://github.com/`, which is the clone URL prefix. Tests use `file://<tmp>/remotes/`.

### D7. Delegated review evidence

There is no new evidence type. Board timeline labels stay as in P2a: `agent-review` shows as "delegated" and `ask` as "cli (ask)". The runner adds no history entries. Its own facts live in `runner.json`, and the stage history stays the authoritative audit.

### D8. Affected repos: template, check, freeze (R13..R15, open question 8)

- **Template.** `assets/templates/spec-affected-repos.md`:
  ```markdown
  ## Affected repos
  <!-- Hub only. One row per repo from repos.json. Below the table, name hinted repos you left out and repos you added beyond the hints, with why. -->
  | Repo | Why | Deploy order |
  |---|---|---|
  ```
  In hub mode, `brief()` appends it to `template` and adds `Affected repos` to `headings`, and `report` requires it.
- **`repos::affected`** reads the first table under the heading.
  - It skips the header and separator rows and strips backticks from cells.
  - Repo must be a `repos.json` name and not a duplicate. Why must be non-empty. Deploy order must be an integer of 1 or more (equal orders are allowed).
  - Stored access `read-only` or `not-found` is refused, with the message `repo <n>: access is <a>; fix access and run Check access, or drop it`. **`not-checked` is accepted at Design.**
  - Any error makes `report` fail with `spec.md: Affected repos: <reason>`.
- **Build-start check.** At Build start, the same access rule is checked again against the stored status, with no network. A repo that was checked `read-only` after Design blocks the run.
- **Freeze.** On a design approve (`gate_inner` or `agent_review`) in hub mode, `freeze_repos` parses the spec again and writes `st.repos = [{name, why, deploy_order, branch: "aidlc/<id>"}]` and `st.repos_revision` = the approved revision, in the same `save()`. If the parse fails, the approve is refused and nothing is written.
- **Board.** The Affected repos panel shows "Affected repos: chosen at Design" while `repos` is empty. Afterwards it shows one row per repo, with PR "—" and CI "—" as placeholders.

### D9. Clones, worktrees, revision (R16, R17, open questions 6 and 7)

- **Base clone.** The base is `path` (with `~/` expanded) when set, else `<hub>/.dtech-aidlc/repos/<name>/`.
- **Plan and Design use no network.** They read only existing base clones (`git show`/`grep`/`ls-tree` on `origin/<default_branch>`, unfetched). A repo with no clone appears in the brief with `clone: null`, and the agent uses its description. Nothing is cloned before Build.
- **`prepare` at Build start**, per frozen repo, in Deploy order:
  1. `ensure_clone`: run `git clone <github_url><owner>/<repo>.git <base>` once if `<base>` is missing.
  2. `git -C <base> fetch origin`.
  3. `default_branch` from `repos.json`, else `git symbolic-ref refs/remotes/origin/HEAD`, else block with "default branch unknown; run Check access".
  4. If `<hub>/.dtech-aidlc/worktrees/<id>/<name>` exists and is a worktree on `aidlc/<id>`, reuse it. Otherwise run `git -C <base> worktree add -b aidlc/<id> <wt> origin/<db>`, or without `-b` when the branch already exists.

  Then `reconcile` removes, with `git worktree remove --force`, every folder under `worktrees/<id>/` that is not a frozen repo. The `aidlc/<id>` branch of a dropped repo is **kept** so no commit is lost.
- **Repo change (S17).** The Build agent writes `repos-change.md` and stops, and the runner sets `blocked` with the reason "Build needs a different repo set (see repos-change.md). Send it back with: `dtech-aidlc back <id> design --note "…"`". `back` resets Design, which is now marked stale for hub intents. The design stage reruns and is approved again, which freezes the new set. The next Build `prepare` then reconciles. No new agent power is added: going back stays a human action.
- **Build revision (open question 7).** When `st.repos` is non-empty, `build_implementation_revision` hashes all frozen repos **sorted by name**. For each repo it takes:
  - `name`;
  - `git diff <merge-base HEAD origin/<db>> --binary`, which covers commits and uncommitted changes, with the same excludes as today;
  - the contents of untracked files;
  - and it fails closed on conflicts or a missing worktree.

  The plan revision is then appended and the result is `build:fnv1a64:…`. This one combined value binds Build plan-accept and review and the board's Build decision. Test binds its `test-report.md` revision, unchanged. Mode 1 (no `repos`) keeps today's code path.

### D10. GitHub seam and Check access (R18..R20)

- **`github::gh`** spawns `<gh>` with `child_env` (the same allowlist, so what the board shows is what agents get), a 30 s timeout and no stdin. Its arguments must start with an `ALLOWED` pair, otherwise `Err("gh <sub> is not allowed")` without spawning. `login_interactive` alone inherits the terminal's stdio.
- **`check_access`** runs `gh repo view <slug> --json name,defaultBranchRef,viewerPermission`.
  - `ADMIN`, `MAINTAIN` or `WRITE` gives `push`; `READ` or `TRIAGE` gives `read-only`.
  - An exit with "Could not resolve to a Repository" gives `not-found`.
  - Any other failure (no auth, offline, gh missing) gives 502 `gh_failed` with gh's first stderr line, and the stored status is unchanged.
  - A missing `default_branch` is filled from `defaultBranchRef.name`.
  - Changed values write `repos.json` atomically and append audit lines `{group:"repos", key:"<name>.access"|"<name>.default_branch", old, new}`.
- **`status`** parses `gh auth status --hostname github.com` into `{gh: "ok"|"missing", accounts: [{login, active}], logged_in}`. `switch` runs `gh auth switch --hostname github.com --user <l>`; `logout` runs `gh auth logout --hostname github.com --user <l>`.
- **Spelling change.** The access value changes from `"not checked"` (P2a) to `"not-checked"`. The P2a tests and the board label are updated with it.

### D11. CLI `dtech-aidlc-app github`

| Command | Effect |
|---|---|
| `status [--json]` | Prints the account list and the active login. |
| `login` | Runs `gh auth login --web --hostname github.com` in the terminal. |
| `logout [--user <l>]` | Signs out the given account, or the active one. |

A hub is resolved like `serve`: `--hub <name>`, else the single registered hub. When one is found, each auth change appends `{group:"github", key:"account", old:<login|null>, new:<login|null>, actor:"local"}`. With no hub, nothing is audited. No token is ever read, printed or stored by the hub.

### D12. HTTP additions

All routes are hub-only (404 in Mode 1) and follow P2a's order and codes: 405 → Host 421 → Origin 403 (POST and PUT need our single Origin) → 404 → token 401 → 415 → 400/413 → handler.

| Route | Methods | Body | Result |
|---|---|---|---|
| `/api/intents/<id>/retry` | POST | `{}` | 200 run, 404 `no_intent`, 409 `not_blocked` |
| `/api/intents/<id>/run` | POST | `{}` | 200 run, 404, 409 `already_managed` or `intent_finished` |
| `/api/settings/repos/check` | POST | `{"name": "<repo>"}` | 200 updated repo list, 404 `no_repo`, 502 `gh_failed` |
| `/api/settings/github` | GET, PUT | PUT: exactly `{"switch":"<login>"}` or `{"logout":"<login>"}` | status object, 400 `bad_request`, 502 `gh_failed` |

`allowed()` and `hub_api()` gain these patterns.

`GET /api/intents/<id>` adds `runner: null | {state, stage, pid, elapsed_ms, retries, spawns, reason, log_tail}` (`log_tail` is shown with `textContent` in a `<pre>`) and keeps `repos`.

## Diagrams

```mermaid
flowchart LR
  subgraph app["crates/app"]
    MOD["monitor/mod.rs run()<br/>runner thread"]
    RUN["runner.rs Runner<br/>tick, recover, spawn, kill"]
    SP["spawn.rs<br/>Tools, child_env, settings_json, argv, prompt, agents_json"]
    HTTP["monitor/http.rs<br/>retry, run, repos/check, settings/github"]
    JS["assets/hub.js<br/>runner panel, Affected repos, Access, GitHub"]
    MAIN["main.rs github status|login|logout"]
  end
  subgraph core["crates/core"]
    RJ["runner.rs<br/>runner.json, decide, pick, enqueue, retry"]
    INT["intent.rs<br/>traced guard, brief, report, freeze_repos, build revision"]
    REP["repos.rs<br/>access, affected, set_access"]
    WT["worktree.rs<br/>ensure_clone, prepare, reconcile"]
    GH["github.rs<br/>gh seam, check_access, status"]
    TASK["task.rs add_intent → enqueue"]
    CFG["config.rs<br/>claude_bin, hub_mode, runner_limits"]
  end
  CLI["crates/cli main.rs<br/>render_task, cli_root"]
  FAKE["claude binary (fake in tests)"]
  MOD --> RUN --> RJ & WT & SP
  RUN -->|spawn, process group| FAKE
  FAKE -->|dtech-aidlc report / review| CLI --> INT
  HTTP --> RJ & GH & REP & INT
  JS -->|fetch with Authorization| HTTP
  MAIN --> GH
  GH --> REP
  TASK --> RJ
  INT --> REP & CFG
  RJ --> CFG
```

```mermaid
sequenceDiagram
  participant R as app runner.rs tick
  participant C as core runner.rs / worktree.rs
  participant S as claude -p (loop session)
  participant RV as reviewer subagent (same session)
  participant I as core intent.rs
  participant B as Board / CLI (person)
  R->>C: pick(): oldest queued, running < max_parallel
  C-->>R: decide → spawn (stage build: prepare worktrees first)
  R->>S: argv + child_env + settings.json, cwd per stage
  S->>I: dtech-aidlc report <id> <stage> (DTECH_AIDLC_ROOT=hub)
  I-->>S: ready, review_revision
  alt policy delegated and stage in Plan..Test
    S->>RV: review artifact at review_revision
    RV->>I: dtech-aidlc review <id> <stage> approve|reject <rev>
    I-->>RV: approved (via agent-review) or pending + note
    Note over S: reject → loop repairs (max 2) inside this session
    S-->>R: exit
    R->>C: decide: stage moved → queued (next stage)
  else policy human, or Deploy/Maintain
    Note over I: agent_review refused on human stage
    S-->>R: exit
    R->>C: decide: ready + human_needed → awaiting_approval
    B->>I: POST /api/intents/id/gate or dtech-aidlc approve|reject
    R->>C: next tick: stage changed → queued
  end
  opt elapsed > stage_timeout
    R->>S: kill -TERM/-KILL -- -pgid
    R->>C: blocked (reason, log tail)
  end
```

```mermaid
stateDiagram-v2
  [*] --> queued: add_intent / Run
  queued --> running: slot free, spawn
  queued --> awaiting_approval: stage ready and human_needed
  queued --> blocked: prepare worktrees failed
  running --> queued: stage moved on
  running --> awaiting_approval: exit, ready, human_needed
  running --> blocked: timeout / exit without decision / repos-change.md / serve restart
  awaiting_approval --> queued: board or CLI decision
  blocked --> queued: Retry (retries+1)
  queued --> done: intent done or closed
  running --> done: intent done or closed (child killed)
  awaiting_approval --> done: intent done or closed
  blocked --> done: intent closed
  done --> [*]
```

```mermaid
flowchart TD
  A["Design: spec.md ## Affected repos"] --> B{"report design:<br/>repos::affected"}
  B -->|missing, unknown, duplicate,<br/>read-only, not-found| X["report refused"]
  B -->|ok, not-checked accepted| C["design ready"]
  C --> D["Design approved: gate_inner or agent_review"]
  D --> E["freeze_repos: st.repos[], repos_revision"]
  E --> F["runner: Build start → worktree::prepare"]
  F --> G{"base clone exists?"}
  G -->|path set| H["git fetch origin in path"]
  G -->|no path, no clone| I["git clone github_url/owner/repo → .dtech-aidlc/repos/name"]
  G -->|hub clone exists| H
  I --> H
  H --> J["git worktree add -b aidlc/id worktrees/id/name origin/default_branch"]
  J --> K["reconcile: remove worktrees not in repos[]"]
  K --> L["spawn Build, cwd worktrees/id/"]
  L -->|"needs other repos: repos-change.md"| M["blocked → human: dtech-aidlc back id design"]
  M --> A
```

## Acceptance criteria

Every test uses temp dirs. It sets `DTECH_AIDLC_HOME` and passes the home explicitly, uses a fake claude script (it records argv, cwd and env to `calls.jsonl` and reads its behaviour from a `fake.mode` file next to it, because the env is scrubbed), a fake `gh` script, and local bare repos as `file://` remotes.

- **AC0 (R21).** Given the real `~/.dtech-aidlc/` exists or does not, when `cargo test --workspace` runs, then its existence and mtime are the same before and after. No test runs the real `claude` or `gh`: `Tools` always points at fakes, `github_url` is `file://`, and a grep of the tests for `Command::new("claude")` and `"gh"` finds nothing.
- **AC1 (R1).** Given a hub, when `dtech-aidlc task new "X"` runs, then stdout contains `t-0001` and `X` and not `No intents yet`. When `task list` and `task show t-0001` run (with one linked intent), then no output line matches `^[\s-]+$`. `--json` output of the same commands equals 2.15.0's (snapshot compare).
- **AC2 (R2).** Given a hub with N telemetry events, when `POST /api/intents/nope/gate` (valid token and Origin) runs, then the response is 404 `no_intent` and the event count is still N. `/api/events` lists no `trace_id` `nope`. Given a Mode 1 repo, when each of `next nope`, `report nope plan`, `approve nope plan`, `reject nope plan --note x`, `back nope plan --note x`, `skip nope plan --reason x`, `close nope --reason x`, `decide nope approve plan` and `review nope plan approve r` runs, then each fails and the count is unchanged. An error on an existing intent still records one event.
- **AC3 (R3).** Given intents A (`queued`), B (`awaiting_approval`) and C (`blocked`), when the `Runner` is dropped and a new one runs `recover()` then `tick`, then each `runner.json` keeps its state. A `running` entry whose pid is dead becomes `blocked` with the "app serve restarted" reason (AC5b).
- **AC4 (R4).** Given `max_parallel = 1` and intents A, B, C queued in that order, with a fake claude that sleeps until a stop file exists:
  - after one tick, only A is `running` and B and C are `queued`;
  - when A's fake exits, the next tick starts B and C stays `queued`;
  - with `max_parallel = 2`, after one tick two are `running`.
- **AC4b (R4, R5 defaults).** Given a hub `config.json` with no `max_parallel` and no `stage_timeout`, then `config::runner_limits` returns `(1, 1_800_000)`, and `init --hub` still writes `max_parallel: 1` and `stage_timeout: "30m"`.
- **AC5 (R5).** Given `stage_timeout = "1m"` and a fake claude that sleeps 1 hour (it spawns a child `sleep` too), when `tick(started_at + 61_000)` runs, then `kill -0 -- -<pgid>` fails (no process left in the group), `runner.json` is `blocked` with reason `stage_timeout 1m exceeded`, and `GET /api/intents/<id>` returns `runner.log_tail` with the fake's last output line.
- **AC5b (R3, restart).** Given `runner.json` `running` with a pid whose `ps` command is not the claude binary, when `recover()` runs, then no signal is sent to that pid and the entry is `blocked`.
- **AC6 (R6).** Given a fake claude that always exits 1 without reporting, when ticks run until the intent leaves `running`, then `calls.jsonl` has exactly **1** call and the state is `blocked` with reason `session exited 1 without reporting`. Further ticks add no call. After `POST …/retry`, exactly 2 calls exist and `retries == 1`.
- **AC7 (R7).** Given a blocked intent, `POST /api/intents/<id>/retry` with body `{}` returns:

  | Request | Status |
  |---|---|
  | No token | 401 |
  | Origin `http://evil` | 403 |
  | Host `localhost:<port>` | 421 |
  | Valid | 200 with `runner.state == "queued"` |
  | Again, on the now queued intent | 409 `not_blocked` |

  In Mode 1 the route returns 404. `POST …/run` on an unmanaged intent returns 200 `queued`, and a second call returns 409 `already_managed`. Manual look: `/board/intent/<id>` shows state, pid, elapsed, retries and the log tail, and the Retry button only when blocked.
- **AC8 (R8).** Given default gates and a fake claude whose mode, per stage, writes the artifact, runs `dtech-aidlc report` and, for Plan..Test, `dtech-aidlc review <id> <stage> approve <rev>` (and plan-accept for Build):
  - when ticks run, the intent goes through Plan → Test with no human step, and history shows `via: agent-review` for each;
  - at Deploy the fake reports, and the runner state becomes `awaiting_approval` with no running child for 3 more ticks;
  - after `intent::gate(…, "board", "deploy", "approve", rev)`, the next tick queues and spawns Maintain;
  - after Maintain approval, the runner state is `done`.

  Given `gates.design = "human"`, the review is refused, the fake exits, and the state is `awaiting_approval` at design. A board reject there queues design again. The fake's argv for Plan..Test contains the loop command text, and for Deploy and Maintain it contains the deploy or maintain command text and no loop command text.
- **AC9 (R9).** Given `Tools{claude: <fake>}` (or `config.json` `claude_bin: <fake>` with no env), when a stage spawns, then `calls.jsonl` records the fake's argv, cwd and env. `config.json` with `claude_bin: "relative"` fails validation. Given `DTECH_AIDLC_ROOT=<hub>` and cwd = an intent folder, `dtech-aidlc next <id>` succeeds. Given `DTECH_AIDLC_ROOT=/tmp/x` (not a hub), it fails with `is not a registered hub`.
- **AC10 (R10).** Given a base env with `ANTHROPIC_API_KEY`, `CLAUDE_CODE_ENTRYPOINT`, `GH_TOKEN`, `FOO=bar`, `LEAK=<token>` and `PATH`/`HOME`, when the fake is spawned, then its recorded env keys are a subset of the allowlist plus `DTECH_AIDLC_ROOT`. No recorded value contains the token, and `ANTHROPIC_API_KEY`, `CLAUDE_CODE_ENTRYPOINT`, `GH_TOKEN`, `FOO` and `LEAK` are absent. After a full AC8 run, a recursive grep for the token over the intent folder and `worktrees/` finds nothing.
- **AC11 (R11).** Given a spawn, when the test reads the `--settings` file from the recorded argv, then `permissions.deny` contains all eight `Bash(...)` rules of §D6, `Read(~/.dtech-aidlc/token)` and `Read(/<abs test home>/token)`. For Plan and Design it also contains `Edit(/<clone>/**)` and `Write(/<clone>/**)` for each existing base clone, and for Build it contains no base-clone Edit rule.
- **AC12 (R12).** Given an AC8 run, the recorded cwd for plan and design is `<hub>/.dtech-aidlc/intents/<id>`, and `<hub>/.dtech-aidlc/worktrees/<id>` does not exist then. For build, test, deploy and maintain it is `<hub>/.dtech-aidlc/worktrees/<id>`, which contains one git worktree per frozen repo on branch `aidlc/<id>`.
- **AC13 (R13).** Given a hub, `dtech-aidlc next <id> --json` at design has `headings` ending with `Affected repos` and `template` containing `| Repo | Why | Deploy order |`. Given a Mode 1 repo, `next` output at design is byte-identical to 2.15.0, and `assets/templates/spec.md` is unchanged (`git diff --exit-code assets/templates/spec.md`).
- **AC14 (R14).** Unit tests of `repos::affected` and of `report` design in a hub:

  | Case | Result |
  |---|---|
  | Section missing | Refused, message names `Affected repos` |
  | Header only | Refused, `at least one repo` |
  | `ghost` not in repos.json | Refused, names `ghost` |
  | Repo listed twice | Refused, `duplicate` |
  | Deploy order `x` | Refused |
  | Access `read-only` | Refused |
  | Access `not-found` | Refused |
  | Access `not-checked` | Accepted |
  | Valid two-repo table with notes | Accepted, design `ready` |
- **AC15 (R15).** Given design is `ready` with a valid section, when the agent-review approve runs (and, in a second test, a board approve with `gates.design = human`), then `state.json` has `repos == [{name, why, deploy_order, branch:"aidlc/<id>"}…]` and `repos_revision` == the approved revision. Before approval, `GET /api/intents/<id>` has `repos: []`. Manual look: the board shows "Affected repos: chosen at Design" first, then one row per repo with branch and PR/CI placeholders.
- **AC16 (R16).** Given two bare remotes `file://…/acme/a.git` and `acme/b.git`, repo `a` with `path` = a local clone and repo `b` with no path, when Build starts for intent X:
  - `a`'s clone has a new `origin` fetch and a worktree on `aidlc/X` whose HEAD equals `origin/main`;
  - `<hub>/.dtech-aidlc/repos/b/` is cloned once;
  - when intent Y then starts Build on `b`, no second clone happens (the clone dir inode and mtime are unchanged, and one fetch runs);
  - running `prepare` twice for X is a no-op.
- **AC17 (R17).** Given X at Build with repos `a, b` and worktrees, when the fake writes `repos-change.md` and exits, then the runner state is `blocked` with the `dtech-aidlc back` hint. When `intent::back(X, design)` runs, then `stages.design.stale == true`. After design is re-approved with only `a`, the next Build `prepare` removes `worktrees/X/b` (`git -C <b clone> worktree list` no longer shows it) and branch `aidlc/X` still exists in `b`'s clone.
- **AC18 (R18).** Given a fake `gh` whose `repo view` answers `viewerPermission: WRITE` for `acme/a`, `READ` for `acme/b`, "Could not resolve to a Repository" for `acme/c`, and fails with "not logged in" for `acme/d`, when `POST /api/settings/repos/check` runs for each:
  - `a` → `push` (and the missing `default_branch` is filled from `defaultBranchRef`);
  - `b` → `read-only`;
  - `c` → `not-found`;
  - `d` → 502 `gh_failed` with its status unchanged.

  Each change appends an audit line. A new repo lists `access: "not-checked"`. A `PUT /api/settings/repos` add or edit leaves the fake gh's call log empty, and a body carrying `access` returns 400.
- **AC19 (R19).** Given a fake `gh` with two accounts (one active), `GET /api/settings/github` lists both with `active` flags. `PUT {"switch":"bob"}` makes the fake log `auth switch --hostname github.com --user bob`, and `PUT {"logout":"bob"}` logs `auth logout …`. Each appends exactly one `{group:"github", key:"account"}` audit line, and no audit line contains the substring `gho_` or `token`. `github::gh(["pr","merge","1"])` returns Err and the fake log is empty. `dtech-aidlc-app github status --json` and `logout --user bob` work against the fake (`DTECH_AIDLC_GH`).
- **AC20 (R20).** Given the AC8 Deploy stage, the fake's recorded env has `PATH` (with the fake gh first) and `HOME`/`GH_CONFIG_DIR`, so its `gh pr create` call reaches the fake gh. `grep -rn '"merge"' crates/*/src` finds no gh argument, and `github::ALLOWED` contains no `pr` entry. The settings deny contains `Bash(gh pr merge:*)`.
- **AC21 (R21).** `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass. The P1 and P2a suites (`crates/app/tests/serve.rs`, `tests/hub.rs`, `tests/policy.rs`, `tests/registry.rs`, http unit tests) pass, with only the `not checked` → `not-checked` expectation updated.

## Risks

- **critical: autonomous sessions with GitHub push rights.**
  - With method A, a spawned session holds the full power of the machine `gh` account. The deny rules match command prefixes and stop mistakes, not a determined agent: `sh -c`, `gh api -X PUT …/merge` and plain `git push` to `main` are not matched.
  - The token boundary is the env scrub plus the deny rule on reading the token file. A session running as the same OS user could still read `~/.dtech-aidlc/token` through Bash. This is accepted in the plan ("Agent không được tự approve" lists exactly these layers), but it needs explicit human sign-off.
  - Method B (a scoped PAT) is the cut follow-up that narrows this.
- **critical: broad allow list.** `allow: ["Bash", …]` lets the session run any command in its cwd and add-dirs: builds, tests, git. This is needed for Build and Test without a person present.
- **critical: writes to the user's own clones.** A repo with `path` gets `git fetch`, a new branch `aidlc/<id>` and a worktree entry in the user's clone. `reconcile` runs `git worktree remove --force` only on folders under `<hub>/.dtech-aidlc/worktrees/<id>/` and never deletes branches. The user's own checkout is never touched.
- **critical: unexpected cost and spawns.** New task intents queue automatically, so starting `app serve` spawns `claude -p` and uses tokens and API quota. The startup line prints the queue size. P2a and plain-`start` intents never run without Run.
- **regulated / data.** Run logs (`runs/*.log`) hold model output and can quote code or secrets that the agent read from repos. They stay in the hub's intent folder, like the other artifacts. A hub kept in git should ignore `runs/` (the README says so).
- **security: process control.** Timeout and restart kills target the recorded process group. On restart, the kill happens only when `ps` shows the configured claude binary, which narrows the risk of a reused pid. A group a session moved itself out of (`setsid`) escapes the kill (known limit).
- **compatibility.**
  - `access` spelling changes to `not-checked`.
  - `DTECH_AIDLC_ROOT` is new and fails closed on a non-hub path.
  - Users who authenticate `claude` only through `ANTHROPIC_API_KEY` in the env must log in with `claude` first, because P2b scrubs it (P2c adds AI profiles).
  - `gh` needs a version with multi-account `auth switch` (2.40 or later). An older gh makes switch return 502 with gh's message.
  - The `claude` CLI flags `--agents`, `--settings`, `--append-system-prompt` and `--strict-mcp-config` are assumed. A missing flag shows as a `blocked` run with the CLI's error in the log tail.
  - Unix only. Elsewhere the runner is off and the board still works.
- **compatibility: no per-intent lock.** CLI actions while a session runs can race it (plan exclusion). The runner never writes `state.json`, which keeps the race to existing CLI-versus-agent behaviour.
- **Decisions to confirm** (defaults chosen. The first four are the most likely to need the user's word):
  1. **Loop rule conflict (open question 2).**
     - The runner calls the loop manager only for Plan..Test, one session per stage, with `--append-system-prompt` narrowing its stop point and a kill when the stage moves on.
     - Deploy and Maintain run their own stage commands with no loop manager, so the loop asset and the gate rules are unchanged.
     - A Deploy or Maintain stage configured `delegated` still waits for a person (CLI only, because the board refuses delegated stages).
  2. **Delegated review (open question 1).**
     - The decision comes from the loop's separate reviewer subagent inside the same spawned session, recorded with `dtech-aidlc review` as `via: agent-review` and `by: delegated-agent-reviewer`.
     - There is no second spawned process, `decide`/`via: ask` is never used, and no human is impersonated.
  3. **Restart (open question 3).** A `running` intent becomes `blocked` with a note, and any surviving claude group is killed. It is never re-queued automatically.
  4. **What starts the runner (open question 4).** New task intents queue at creation. Older and plain intents need Run. CLI gate actions are allowed and picked up on the next tick.
  5. **Retry (open question 5).** Retry is the only respawn path. `retries` shown = Retries on the current stage. No counter is reset, because the loop's 2-repair limit is per session. Signal 6's "bounded number of times" is read as exactly 1 spawn per run.
  6. **Network at Plan (open question 6).** None. Plan and Design read only existing base clones, unfetched. Missing clones are listed as `clone: null` and cloned at Build start.
  7. **Build revision (open question 7).** One combined fingerprint over all frozen worktrees, sorted by name, each diffed against `merge-base(HEAD, origin/<default_branch>)`, plus untracked files, plus the plan revision. Test keeps its artifact revision.
  8. **`not-checked` at Design (open question 8).** Accepted. Only a stored `read-only` or `not-found` is refused, at Design report and again at Build start. This deviates from the plan's "intent trên repo đó không được start" only for unchecked repos.
  9. **Repo change at Build (signal 17).** The agent asks through `repos-change.md` and the intent becomes `blocked`. A person runs `dtech-aidlc back <id> design`. There is no board Back button in P2b and no new agent power. Hub intents get `design` marked stale on back or reject.
  10. **GitHub credential in the env.** `GH_TOKEN` and `GITHUB_TOKEN` are not passed (method A only, through `HOME`/`GH_CONFIG_DIR`). Settings → GitHub runs `gh` with the same env, so what it shows matches what agents get.

## Skills applied

- None of the organization's brand, security, compliance, UX or architecture skills apply here: none are installed for this repo.
- `ponytail` (active session mode) shaped the design toward the minimum. No trait or interface was added: the seams are binary paths and URLs in `Tools`, and the env is a function parameter. Runner state is one JSON file, and the existing loop and gates are reused unchanged.
- The Design stage conventions of the `dtech-aidlc-design` stage brief and of the P2a spec were followed.

# Plan: v3 P2a: hub init, tasks, board and gate approval on board (docs/plans/v3-core-app-hub)

From: intent.md and spec.md (approved), plus the design-review nits of 2026-12-16:
- (a) keep the `intent::start` signature and add `start_in_task`;
- (b) state in code and tests that `save()` loading config is a new Mode 1 failure mode;
- (c) the `repos` CLI row resolves the root through `hub::find`;
- (d) the AC9b fixture sets the policy explicitly.

Builds on P1 (2.14.0, branch `feat/v3-p1-registry-monitor`). Target 2.15.0.

## Steps

Rules for every step:

- Branch `feat/v3-p2a-hub-board` (never `main`).
- One commit per step. Message: `v3-p2a-hub-init-tasks-board-and-gate-app step N: <what>`, ending with the trailer line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Stage files by explicit path (`git add <paths>`), never `git add -A`/`.`. Never stage anything under `.dtech-aidlc/intents/`. That covers the P0 intent's modified `state.json`, the untracked P1 and P2a intent folders, and this `plan.md`. A deviation is written into this `plan.md` in place, in the same change as the code. The file stays untracked.
- Each step ends green: `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings`. The per-step command under each step is the narrow loop while working. The workspace run is the commit gate.
- All tests use temp dirs. Core unit tests pass an explicit temp `home: &Path` and never read the env. Every spawned `dtech-aidlc` / `dtech-aidlc-app` gets `DTECH_AIDLC_HOME=<temp>`: use `common::test_home` in `tests/`, and the `app()` helper in `crates/app/tests/serve.rs`. No test reads or writes the real `~/.dtech-aidlc`.
- No new dependencies. Nothing in `crates/core/src/{repos,hub,task}.rs` uses `std::process::Command`, even in tests (AC8 grep). Core has no network types.
- Write the test first and see it fail, then implement, in steps 5, 6, 9 and 11. They carry the policy, gate-authority and HTTP write-surface risk.
- Mode 1 compatibility is checked at every step by the unchanged `tests/intent_flow.rs`, `tests/repos.rs`, `tests/registry.rs` and the P1 tests in `crates/app/src/monitor/http.rs` and `crates/app/tests/serve.rs`. The only allowed edits to existing tests are the ones named in a step (`Root` and `Ctx` literals, `register` and `serve` calls).

Order: 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 12 → 13 → 14.

Parallel options (separate worktrees, rebase by hand):
- Step 4 (`repos.rs` hub shape) touches only `repos.rs`, `tests/repos.rs` and the `repos` CLI arm. It can run beside step 2 once step 1 is in. Its CLI arm needs `hub::find` from step 3, so land the arm after step 3.
- Step 13 (`hub.js`, `index.html`, `app.js` and asset tests) can be built beside steps 10 to 12 once step 9 is merged, because step 9 serves `/hub.js` and the board pages. The `http.rs` test module is shared, so the asset tests are merged by hand.
- Everything else is sequential, because each step changes a signature the next one uses.

- [x] **Step 1: registry `kind`, `Root.hub`, `register(…, hub)`, `active_hub` (R1, D3, D4).** `crates/core/src/home.rs`:
  - `Root` gains `pub hub: bool`.
  - `roots()` reads an optional `kind` per entry: missing or `"repo"` gives `hub: false`, `"hub"` gives `true`. Any other value, or a non-string, is `Err("<registry path>: invalid kind <v>")`.
  - `write_roots()` adds `"kind":"hub"` only for hubs, so repo entries keep their P1 bytes.
  - `register(home, root, hub: bool)`:
    - If the canonical path is already registered, return that entry unchanged and write nothing. So `install` in a hub never downgrades it.
    - If `hub == true` and the path is registered as a repo, return `Err("<path> is registered as a repo; a hub must be its own folder")`.
    - Otherwise append a new entry with `hub` set.
  - New `pub fn active_hub(roots: &[Root], pick: Option<&str>) -> Result<Option<Root>, String>`:
    - With `Some(name)`: that entry if it is a hub. Unknown name → `Err("no registered hub named <n>")`. A repo entry → `Err("<n> is a repo, not a hub")`.
    - With `None`: the one hub if exactly one exists, else `Ok(None)` (zero hubs, or two or more).
  - Update every literal and call in the same step (spec Risks, "Root and register signatures change"):
    - `crates/core/src/telemetry.rs:264` and the `home.rs` test literals: add `hub: false`.
    - `tests/telemetry.rs:347` and `tests/common/mod.rs:96`: `Root { …, hub: false }`.
    - `crates/cli/src/main.rs:94` `install`: `home::register(&home, &root, false)`.
    - `crates/app/src/monitor/http.rs` test `fixture`: `register(&home, …, false)`.
    - The `home.rs` unit tests that call `register(&home, &x)`.
  - Unit tests in `home.rs`:
    - `p1_registry_loads_as_repos_and_round_trips` (AC2): write a P1 `registry.json` with no `kind` and load it, so every `hub == false`. Then `write_roots`, and the bytes are unchanged.
    - `bad_kind_is_an_error` (AC2): `"kind":"other"` gives an Err containing `registry.json`.
    - `hub_on_a_repo_path_fails` (AC2): register a repo, then `register(…, true)` on the same path gives an Err containing "registered as a repo". `register(…, false)` on a registered hub returns the hub entry unchanged.
    - `hub_entry_writes_kind` checks that a hub entry is written with `"kind":"hub"`.
    - `active_hub_table` (AC3): 0 hubs → None; 1 hub → it; 2 hubs and no pick → None; pick `b` → b; an unknown pick → Err; a pick that names a repo → Err.
  - Test: `cargo test -p dtech-aidlc-core --locked home::`, then the workspace gate (proves the literal edits compile and P1 passes).

- [x] **Step 2: `config.rs` validation, `DEFAULT_GATES`, `gate_policy`, `write` (R7, D0 config row).** `crates/core/src/config.rs`:
  - `pub const DEFAULT_GATES: [(&str, &str); 6]` = plan, design, build, test `delegated`; deploy, maintain `human`.
  - `pub fn validate(cfg: &Map<String, Value>) -> Result<(), (String, String)>` returns `(field, message)`. Keys are checked only when present:
    - `name`: string, 1..=80 chars, no control chars.
    - `description`: string, ≤ 500 chars.
    - `gates`: an object with exactly the 6 stage ids. The field is `gates` when a key is missing or extra, and `gates.<stage>` when a value is not `"delegated"` or `"human"`.
    - `max_parallel`: integer 1..=16.
    - `stage_timeout`: matches `^[1-9][0-9]*[mh]$`, 1m..=24h (m 1..=1440, h 1..=24). Parse it by hand, with no regex crate.
  - `load()` calls `validate` after the existing `agents` check, and maps an Err to `config.json: <message>`.
  - `pub fn gate_policy(root, stage) -> Result<Option<&'static str>, String>`: `load(root)?`, then the `gates.<stage>` value mapped to the static `"delegated"`/`"human"`. Returns `None` when `gates` is absent (Mode 1).
  - `pub fn write(root, &Map)`: the atomic write factored out of `set`. `set` now calls it, with the same error text.
  - Unit tests (a `#[cfg(test)] mod tests` in `config.rs`, temp roots):
    - `hub_keys_validate`: one bad value per field gives the expected field (`name` "" and 81 chars, `description` 501, `gates` with a missing key, `gates.build:"auto"`, `max_parallel` 0 and 17, `stage_timeout` "30", "0m", "25h", "1441m"). The valid edges `1m`, `24h` and `max_parallel` 16 pass.
    - `gate_policy_mode1_is_none`: `{}`, no file, and `{"agents":{}}` all give `Ok(None)`. A hub config gives `Some("human")` for deploy.
  - The existing `tests/config.rs` passes unchanged.
  - Test: `cargo test -p dtech-aidlc-core --locked config::` and `cargo test --locked -p dtech-aidlc --test config`.

- [x] **Step 3: `hub.rs`: `init`, `find`, General/Workflow settings, audit; CLI `init --hub` (R1, R8 core, R9 core, D3, D10).** New `crates/core/src/hub.rs` and `pub mod hub;` in `lib.rs`:
  - `pub fn init(home, dir, name: Option<&str>) -> Result<Value, String>`:
    1. `create_dir_all(dir/.dtech-aidlc)`.
    2. Load `config.json` (missing is `{}`) and insert **only missing** keys: `name` (the flag, else the folder basename), `description: ""`, `gates` from `DEFAULT_GATES`, `max_parallel: 1`, `stage_timeout: "30m"`.
    3. Validate, and `config::write` only if something was inserted.
    4. `home::register(home, dir, true)`.
    5. Return `{hub, name, registry: {name, path}, created: bool}`.
    A second run changes no file.
  - `pub fn find(home, root) -> Option<PathBuf>`: canonicalize `root`, then return the first `home::roots(home)` entry with `hub == true` whose path equals `root` or is an ancestor of it (`root.starts_with(&hub.path)`). Returns None when the registry is unreadable. That ceiling goes in a `// ponytail:` comment: callers then report "not a hub". `home::roots` stays the error source for `serve`.
  - `pub fn general(hub) -> Result<Value, String>` returns `{name, description}`. `pub fn set_general(hub, name, description) -> Result<Vec<Change>, (u16, String)>`: validate with `config::validate` and map a failure to `(400, field)`. Then write, and return the changed keys.
  - `pub fn workflow(hub)` returns `{gates, max_parallel, stage_timeout}`. `pub fn set_workflow(hub, &Value)` takes full values, validated the same way. The diff keys are `gates.<stage>`, `max_parallel` and `stage_timeout`.
  - `pub fn audit(hub, group, key, old: Value, new: Value)` appends one line `{group,key,old,new,actor:"local",at}` to `<hub>/.dtech-aidlc/settings-audit.jsonl` (`OpenOptions::append(true).create(true)`, one `write_all` per line). `set_*` write nothing to the audit when nothing changed. The HTTP layer (step 10) calls `audit` per change.
  - `crates/cli/src/main.rs`:
    - `Args::parse` takes the value flags `--hub --name --task --hints --description --revision`.
    - New arm `["init"]` with `a.only(&["--hub","--name"])`. `--hub` is required. It resolves `home::dir()?`, then `home::roots(&home)?` (an invalid registry fails before any write), then `hub::init`.
    - HELP: a line under Setup, `dtech-aidlc init --hub <dir> [--name "<n>"]   create a hub (tasks, board, gate policy) and register it`.
  - Tests:
    - `tests/registry.rs` `init_hub_twice_is_idempotent` (AC1): run `init --hub <tmp>/hub --name "Payments Hub"` twice. Check the config keys and values, exactly one registry entry with `"kind":"hub"`, the second run exits 0, and both files keep the same bytes.
    - `init_hub_on_a_repo_fails` (AC2 CLI half): `install` in a repo, then `init --hub <repo>` fails with "registered as a repo".
    - Unit tests in `hub.rs`:
      - `find_from_subfolder`: a hub, and its `a/b` subfolder resolve to the hub. A repo root gives None.
      - `set_general_validates_and_diffs`: a name of "" or 81 chars gives `(400,"name")`. Changing only the name gives one change.
      - `set_workflow_fields`: `gates.build:"auto"` → `gates.build`, a missing stage → `gates`, `max_parallel:0`, `stage_timeout:"30"`. Changing only deploy gives one change, `gates.deploy`.
      - `audit_line_shape`: each line parses as the six keys with `actor:"local"`.
  - Test: `cargo test -p dtech-aidlc-core --locked hub::` and `cargo test --locked -p dtech-aidlc --test registry`.

- [x] **Step 4: `repos.rs` hub shape and path check; `repos` CLI in a hub (R5, R6 core, D8, nit c).** `crates/core/src/repos.rs`. `Repo`, `load` and `list` stay as they are:
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct HubRepo {name, github, path: Option<String>, default_branch: Option<String>, description}`.
  - `pub fn github_slug(s) -> Option<String>`: accepts `owner/repo`, `https://github.com/o/r[.git][/]`, `http://…`, `git@github.com:o/r[.git]` and `ssh://git@github.com/o/r[.git]`.
    - Owner: `[A-Za-z0-9-]{1,39}`, no leading `-`.
    - Repo: `[A-Za-z0-9._-]{1,100}`, not `.` or `..`.
    - Returns `owner/repo` as written. Callers compare case-insensitively.
  - `pub fn origin_of(path) -> Result<String, String>`: read `<path>/.git/config`, find the `[remote "origin"]` section, and take its `url = …`. Add a `// ponytail: ignores include.path and url.insteadOf; switch to git config --get if users report false mismatches`.
  - `pub fn load_hub(root) -> Result<Vec<HubRepo>, String>`:
    - New-shape entries are validated.
    - An old `{name,url}` entry with a GitHub URL becomes `github = slug`, `description: ""`.
    - A non-GitHub `url` gives `Err("repos.json: <name>: url <u> is not a GitHub repository; hubs need owner/repo")`.
    - `pub fn list_hub(root)` returns rows with `access: "not checked"`.
  - `fn check(list, repo, skip_name) -> Result<HubRepo, (u16, &'static str)>`, with the field rules of D8:
    - `name`: `valid_id` and unique.
    - `github`: valid and unique case-insensitively, stored normalized.
    - `default_branch`: 1..=100 chars from `[A-Za-z0-9._/-]`, no `..`.
    - `description`: non-empty, ≤ 500 chars.
    - `path`:
      - A leading `~/` expands with `HOME`.
      - The path must be absolute and a dir.
      - `.git` must be a dir. A `.git` file gives 400 `path` "point path at the main clone".
      - There must be an origin.
      - The origin's slug must equal `github`, case-insensitively.
  - `pub fn add_hub(root, &Value)`, `edit_hub(root, name, &Value)` and `delete_hub(root, name)` each return `Result<(Value /*old*/, Value /*new*/), (u16, &'static str)>`. Unknown name → `(404, "no_repo")`. A bad body shape → `(400, "bad_request")`. Writes go through `util::write_atomic` in the new shape `{"repos":[…]}`.
  - `crates/cli/src/main.rs` `["repos"]` (nit c):
    ```
    match home::dir().ok().and_then(|h| hub::find(&h, &root)) {
        Some(h) => repos::list_hub(&h),
        None => repos::list(&root),
    }
    ```
    `hub::find` canonicalizes `.`, so this works from any hub subfolder. Mode 1 output is unchanged.
  - Tests:
    - Unit tests in `repos.rs`:
      - `add_hub_field_table` (AC7): `github:"acme"` → github; `"-x/y"` → github; a duplicate github differing in case → github; a duplicate name → name; a non-existent path → path; an empty description → description; `default_branch:"a..b"` → default_branch.
      - `load_hub_converts_old_shape` (AC7).
      - `path_check_reads_git_config` (AC8): a temp `.git/config` with `[remote "origin"]\n\turl = git@github.com:Acme/Pay.git`. `acme/pay` is ok, `acme/other` → path, and `.git` as a file → path.
      - `github_slug_table` covers every accepted form and the rejects.
    - `tests/repos.rs` stays unchanged (AC7: Mode 1 output equals 2.14.0).
    - New `tests/repos.rs` case `repos_in_a_hub_lists_hub_shape`: `init --hub`, write a new-shape `repos.json`, then run `dtech-aidlc repos` from a subfolder. Rows have `github` and `access:"not checked"`.
  - Test: `cargo test -p dtech-aidlc-core --locked repos::` and `cargo test --locked -p dtech-aidlc --test repos`. Then `grep -n "Command" crates/core/src/repos.rs crates/core/src/hub.rs` returns nothing.

- [x] **Step 5: policy snapshot in `save()`, `agent_review` refusal on `human`, loop skill line (R7, D7, nit b, nit d).** Test-first. `crates/core/src/intent.rs`:
  - `save(root, st)`: before writing, if `current(st)` is a stage (not `done`/`closed`) and `stages.<cur>.policy` is absent, set it to `config::gate_policy(root, cur)?` when that is `Some`. On a config error, return it and write nothing.
    Doc comment on `save` (nit b): `New in 2.15.0: save() reads config.json, so an invalid config.json now fails every transition (start, report, approve, reject, back, skip, close, review) with the config error and writes nothing. In 2.14.0 only telemetry read config and ignored errors. Deliberate fail-closed (spec D7): a broken config must not drop a human gate.`
  - `fn effective_policy(root, st, stage) -> Result<Option<String>, String>`: `stages.<s>.policy` if it is a string, else `config::gate_policy(root, s)?`.
  - `agent_review`:
    - For `approve`/`reject` only (not `plan-accept`), after `current(&st) == s.id` and before any other check: if `effective_policy` is `Some("human")`, return `Err("stage <s> needs a human decision (gate policy human); approve or reject it on the board or with dtech-aidlc approve|reject")`.
    - The approved entry copies the stage's existing `policy` when present.
  - `status(root, Some(id))`: each stage row adds `policy` (the snapshot) and `revision` (`stages.build.review_revision` for build, else `stages.<s>.revision`) only when present. The CLI text renderer prints fixed row columns, so the text output is unchanged.
  - `assets/commands/dtech-aidlc-loop.md`: one line in the review paragraph: `If review fails with "needs a human decision (gate policy human)", stop the loop and tell the user that the stage waits for a human approval on the board or with dtech-aidlc approve|reject.`
  - Tests:
    - New `tests/policy.rs`, core-level with temp roots and no spawns:
      - `snapshot_on_stage_open`: a hub config (written with `config::write`) gives Plan `policy:"delegated"` after `start`. After approve, Design gets its snapshot.
      - `snapshot_survives_config_change` (AC9 core): change deploy to delegated while Deploy is ready with snapshot human. Deploy still has `human`, and after the CLI approve the approved entry keeps `policy:"human"`.
      - `no_policy_on_done_or_closed` (AC9 edge).
      - `mode1_never_gets_policy` (AC9 edge): with no `gates`, a full run leaves no `policy` key on any stage.
      - `invalid_config_fails_closed` (AC9 edge, nit b): with config.json made invalid (`{"gates":5}`), a CLI approve fails with the config error and the `state.json` bytes are unchanged.
      - `invalid_config_blocks_mode1_transitions` (nit b, documents the new Mode 1 failure mode): a Mode 1 intent with `config.json` = `[1]`. `report`, `reject` and `close` each fail with "not a JSON object", and `state.json` is unchanged.
    - `tests/hub.rs` (new file) `agent_review_refused_on_human` (AC9b, nit d):
      - The fixture runs `init --hub`, then sets the workflow explicitly with `hub::set_workflow` (`design:"human"`, the other values default) **before** Plan is approved, so Design opens with snapshot `human`.
      - Spawn `review <id> design approve <rev>` and `review <id> design reject <rev> --note x`. Both exit non-zero with "needs a human decision (gate policy human)". `state.json` is byte-identical, and Design stays `ready`.
      - Then `dtech-aidlc approve <id> design` succeeds.
      - Twin fixture with `design:"delegated"` set explicitly: the same `review … approve` succeeds.
    - `tests/intent_flow.rs` passes unchanged (Mode 1).
    - An asset check in `tests/install.rs` or `tests/hub.rs`: `include_str!("../assets/commands/dtech-aidlc-loop.md")` contains "needs a human decision (gate policy human)".
  - Test: `cargo test --locked -p dtech-aidlc --test policy --test hub --test intent_flow --test telemetry`.

- [x] **Step 6: one gate function `intent::gate` (R13, R14, R15, D1, D2).** Test-first. `crates/core/src/intent.rs`:
  - `pub struct GateError { pub status: u16, pub code: &'static str, pub message: String }`. `impl From<GateError> for String` gives the message.
  - `pub fn gate(root, via, id, stage, decision, revision: Option<&str>, reason: Option<&str>) -> Result<Value, GateError>`, wrapped in `traced(root, via, "gate.approved"|"gate.rejected", …)`. Checks in D1 order, each before any write:
    1. Request checks:
       - `decision` must be approve or reject, else 400 `bad_decision`.
       - An unknown stage is 400 `unknown_stage`, with the existing "unknown stage …; stages: …" message.
       - `reason` is trimmed. A reject with an empty reason is 400 `reason_required`, with the existing message "reject needs a note that says what to change".
       - More than 2000 chars is 400 `reason_too_long`.
    2. Intent checks:
       - A `valid_id` failure or no `state.json` is 404 `no_intent`, with the existing `load` message.
       - Other load errors are 500 `gate_failed`.
       - A closed intent is 409 `intent_closed`. Its message keeps 2.14.0 text: approve says `"{id} is at stage closed, not {s}"`, reject says `"{id} is closed"`.
    3. `revision` is `Some`:
       - The stage must be current, else 409 `not_current_stage`, with the existing "is at stage" text.
       - The stage must be `ready`, else 409 `not_ready`, with the existing "must be reported first" text.
       - `expected` = `stages.build.review_revision` for build, else `stages.<s>.revision`. `actual` = `review_revision(…)` recomputed now.
       - Accept only if `revision == expected == actual`, else 409 `stale_revision` "the artifact changed since this revision; reload and review the current revision".
    4. If `via == "board"` and `effective_policy` is `Some("delegated")`: 409 `policy_delegated`.
    5. `revision` is `None`: today's checks unchanged. Approve uses the current-and-ready check from `approve_via`. Reject uses the `send_back` rules: not reached, and "has nothing to reject yet". They return their current messages, 409 `gate_refused`.
    6. Write:
       - Approve: the entry is `{status:"approved", by: who(), origin, at, note?, revision, policy?}`. `origin` is `"app"` when `via == "board"`, else `util::origin()`. `revision` is the supplied one, else the stored `expected`, else `null`. `policy` is copied from the existing entry.
       - Reject: today's `send_back` reset. Refactor its state mutation into `fn reset_from(st, dir, idx, prefix, note) -> Vec<&str>`, used by `send_back` and `gate`.
       - Then `log` plus the gate fields on that entry: `decision`, `actor:"local"`, `revision`, `reason` (the note text or `null`), and `origin:"app"` for board.
       - Then `save`. Approve returns the existing keys plus `revision`. Reject returns the existing `send_back` keys plus `revision`.
  - Wrappers keep their signatures (AC15 code-review check: all call `gate`):
    - `approve(root,id,stage,note)` = `gate(root,"cli",id,stage,"approve",None,note).map_err(String::from)`.
    - `reject(root,id,stage,note)` = `gate(…,"reject",None,Some(note))`.
    - `decide`'s `approve`/`reject` arms call `gate(root,"ask",…,None,…)`.
    - `approve_via` and `reject_via` are deleted. `send_back` stays for `back` and the reject reset.
  - `crates/cli/src/main.rs`:
    - `approve`/`reject` accept `--revision` (`a.only(&["--note","--revision"])`) and call `intent::gate(&root,"cli",…, a.flag("--revision"), …)` directly.
    - In text mode (not `--json`) the arm removes the `revision` key before returning, so `render` prints exactly 2.14.0's lines. `--json` keeps it (AC21: old keys plus `revision`).
    - HELP lines gain `[--revision <r>]`.
  - Tests:
    - Unit tests in `intent.rs` `#[cfg(test)]`:
      - `gate_codes_table` checks every D1 code on a temp root: bad_decision, unknown_stage, reason_required, reason_too_long, no_intent, intent_closed, not_current_stage, not_ready, stale_revision, policy_delegated (via board on a delegated snapshot). After each error the `state.json` bytes are unchanged.
      - `gate_history_fields` (AC16 core): a board approve has decision, actor, via board, origin app, revision and reason.
      - `legacy_revision_is_stored_expected`.
    - `tests/hub.rs`:
      - `cli_revision_check` (AC17 CLI): `approve <id> design --revision r1` after editing `spec.md` exits non-zero, with no change. Without `--revision` it approves.
      - `cli_reject_without_note_unchanged` (AC16): the same stderr as 2.14.0, "reject needs --note".
      - `approve_json_gains_only_revision` (AC21): a Mode 1 `approve --json` key set = {id, stage, status, next, action, revision}. A Mode 1 `reject --json` key set = {id, stage, status, reset, action, revision}. Text output has no `revision:` line.
    - `tests/intent_flow.rs` and `tests/telemetry.rs` pass unchanged (via values `cli`/`ask`, the event names).
  - Test: `cargo test -p dtech-aidlc-core --locked intent::` and `cargo test --locked -p dtech-aidlc --test hub --test intent_flow --test telemetry --test e2e`.

- [x] **Step 7: tasks: `task.rs`, `start_in_task`, CLI `task *` and `start --task` (R2, R3, R4, D5, D6, nit a).**
  - `crates/core/src/intent.rs`, nit a:
    - `start(root, via, title, parent)` keeps its signature and calls `start_in_task(root, via, title, parent, None)`.
    - New `pub fn start_in_task(root, via, title, parent, task: Option<(&str, Vec<String>)>) -> Result<Value, String>` holds today's body. With `Some((t, hints))` it adds `task: t`, `repo_hints: hints` and `repos: []` to the state before `save`, and `task` to the result. With `None` the state shape is byte-for-byte today's.
    - `status(root, Some(id))` adds the top-level `task`, `repo_hints` and `repos` when present.
    - MCP and every existing caller stay on `start`, so `tests/intent_flow.rs` and `tests/artifact.rs` compile unchanged.
  - New `crates/core/src/task.rs`, and `pub mod task;` in `lib.rs`. Tasks live at `<hub>/.dtech-aidlc/tasks/<id>/task.json`, written with `util::write_atomic`:
    - `new(root, title, description, hints) -> Result<Value, (u16, String)>`:
      - The trimmed title must be non-empty, else 400 "a title is required".
      - Every hint must be a `repos::load_hub` name, else 400 `repo_hints` "unknown repo hint <h>; add it to repos.json". This is checked before any folder is created.
      - The id is `t-NNNN` (highest existing + 1, at least 4 digits), made with `create_dir`, retrying +1 on `AlreadyExists`.
      - The new task is `{id,title,description,status:"New",repo_hints,intents:[]}`.
    - `list(root)` returns tasks sorted by id, each with `suggest_done`.
    - `show(root, id)` merges `intents[]` with a scan of intents whose state `task == id` (D5 repair). A missing task is 404 `no_task`.
    - `done(root, id)`: `New`/`Active` become `Done`. `Done` is a no-op that returns the task.
    - `add_intent(root, via, task_id, title, hints: Option<Vec<String>>)`:
      - The task must exist (404 `no_task`) and not be `Done` (409 `task_done`).
      - Hints are validated (400 `repo_hints`). They default to the task's hints.
      - Then `intent::start_in_task`, append the id, set `status = "Active"` if it was `New`, and write.
    - `suggest_done(root, &task) -> bool` follows D6: status is not Done, intents are non-empty, every intent's `current()` is `done` or `closed`, and at least one is `done`. This needs `pub fn current_of(root, id) -> Result<&'static str, String>` in `intent.rs`, a thin `load` + `current`.
  - `crates/cli/src/main.rs`:
    - `fn need_hub(root) -> Result<PathBuf, String>` = `home::dir()` then `hub::find`. None gives `"not a hub: run dtech-aidlc init --hub <dir>, then run this inside it"`.
    - Arms:
      - `["task","new",title@..]` with `--description` and `--hints a,b`, split on `,` and trimmed, empties dropped.
      - `["task","list"]`, `["task","show",id]` and `["task","done",id]`.
      - `["start",title@..]` with `--task` routes to `task::add_intent(&hub,"cli",…)`. Without `--task` it is unchanged. `--hints` without `--task` fails with "--hints needs --task".
      - `(u16,String)` errors map to the message (409 `task_done` → "task <id> is Done").
    - HELP gets a `Tasks (hubs)` block.
  - Tests:
    - `tests/hub.rs`:
      - `task_new_list_show` (AC4): `t-0001` has the exact JSON. The second task is `t-0002`. `--json` list/show. `task new ""` fails "a title is required". `--hints nope` names `nope` and `repos.json`, and creates no `tasks/t-0003`. Outside a hub, `task list` fails "not a hub". It also runs from a hub subfolder.
      - `start_under_task` (AC5): the state has `task`, `repo_hints`, `repos:[]`, and the task is Active with `intents:[id]`. `--hints ledger` overrides. A plain `start` writes none of the three keys. Starting into a Done task fails with "Done".
      - `task_done_cli_and_suggest` (AC6 CLI half): two intents. One is driven to `done` with approve/skip, one stays at Test, so `suggest_done` is false. After `close` of the second it is true and the status is still Active. `task done t-0001` gives Done. A task whose only intent is closed gives false.
    - Unit tests in `task.rs`: `next_id_skips_existing`, `show_repairs_missing_intent_link`.
  - Test: `cargo test -p dtech-aidlc-core --locked task::` and `cargo test --locked -p dtech-aidlc --test hub --test intent_flow --test artifact --test mcp`. Then `grep -n "Command" crates/core/src/task.rs` returns nothing.

- [x] **Step 8: serve picks the hub at startup; `BIND`; `--hub` flag (R16 bind, D3).**
  - `crates/app/src/monitor/mod.rs`:
    - `pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST;`, and `TcpListener::bind((BIND, port))`.
    - `run(port: Option<&str>, hub: Option<&str>)` resolves `home::active_hub(&roots, hub)?` once. An unknown or repo `--hub` is a startup error.
    - The startup line, one line holding the token as today:
      - Hub: `monitor: hub "<config name>" → http://127.0.0.1:<port>/board#token=…  (Ctrl+C to stop; hubs registered later need a restart)`. The name comes from `hub::general`, falling back to the registry name.
      - Mode 1: P1's exact line.
    - Then, if there are ≥ 2 hubs and no `--hub`: `monitor: several hubs registered (a, b); start with --hub <name> to open a board`.
    - Call `http::serve(listener, home, active)`.
  - `crates/app/src/monitor/http.rs`:
    - `Ctx` gains `hub: Option<home::Root>`, and `serve(listener, home, hub)`.
    - Documented test edits: the `fixture` literal `Ctx { home, port: 12345, hub: None }`, and the `put_body_is_read_over_a_socket` call `serve(listener, home, None)`.
    - New unit tests: `ct_eq_table` (AC19): equal, different same-length, different length, both empty, one empty. `bind_is_loopback`: `assert_eq!(super::BIND, Ipv4Addr::LOCALHOST)`.
  - `crates/app/src/main.rs`: `serve [--port <n>] [--hub <name>]` in any order, each at most once. The usage text gains `--hub`.
  - `crates/cli/src/main.rs`: `["monitor"]` takes `--port` and `--hub`. HELP `dtech-aidlc monitor [--port <n>] [--hub <name>]`.
  - Tests in `crates/app/tests/serve.rs`:
    - `startup_prints_token_once_and_hint` stays unchanged (Mode 1 line).
    - New `hub_startup_line` (AC19): register one hub in the temp home by writing `registry.json` with `"kind":"hub"` and a hub `config.json`. The line starts with `monitor: `, contains `http://127.0.0.1:` and `/board#token=`, and the token appears once.
    - New `two_hubs_prints_several_line` (AC3): two hubs and no `--hub` give the Mode 1 line plus "several hubs registered (". `--hub nope` exits non-zero with "no registered hub named nope".
  - Test: `cargo test --locked -p dtech-aidlc-app` and `cargo test --locked -p dtech-aidlc --test registry` (monitor alias).

- [x] **Step 9: HTTP method table, POST bodies, `/api/app`, board pages, Mode 1 404s, registry `kind` (R10, R16, R17, D4, D9).** Test-first. `crates/app/src/monitor/http.rs`:
  - `fn allowed(path) -> &'static str` is the method table:
    - `GET`: `/`, `/monitor`, `/settings`, `/board`, `/board/task/<x>`, `/board/intent/<x>`, `/app.js`, `/hub.js`, `/chart.umd.min.js`, `/app.css`, `/api/events`, `/api/usage`, `/api/app`, `/api/tasks/<x>`, `/api/intents/<x>`, `/api/intents/<x>/artifacts/<s>`.
    - `GET, PUT`: `/api/settings/{access,registry,general,repos,workflow}`.
    - `GET, POST`: `/api/tasks`.
    - `POST`: `/api/tasks/<x>/intents`, `/api/tasks/<x>/done`, `/api/intents/<x>/gate`.
    - Unknown paths: `GET` (P1 rule).
    - Segments are matched with `split('/')`. A method not in the list is 405 with `Allow` set to the list.
  - `put_body_len` becomes `body_len`, for `PUT ` and `POST `. In row 5, `!put && lens…` becomes `method == "GET" && …`, and `put && lens.len() > 1` becomes `(put || post) && lens.len() > 1`. The "exactly one Origin" rule applies to PUT and POST.
  - Row 8, path/mode:
    - Board pages need `ctx.hub.is_some()` and a `valid_id` id, else 404.
    - `/hub.js` is served in both modes; it holds no hub data. Add `const HUB_JS: &str = include_str!("assets/hub.js");` with a stub file `assets/hub.js` = `'use strict';` (filled in step 13).
    - The H API routes are 404 when `ctx.hub` is None (Mode 1 GET and well-formed POST/PUT).
  - After the token check: an H route whose hub folder is not a dir gives 503 `hub_unavailable`. POST/PUT go through `json_body` (415/400/413 as for PUT).
  - `GET /api/app` returns `{"mode":"repo"}`, or `{"mode":"hub","hub":{"root": <registry name>, "name", "description"}}` from `hub::general` (fallback: the registry name and "").
  - `Response::field_err(400, field)` returns `{"error":"invalid_field","field":"<f>"}`.
  - `registry_json`: hub rows add `kind:"hub"` and, when their config is readable, `hub_name` and `description`. Repo rows stay exactly P1's three keys, so `settings_get_shapes` is unchanged.
  - Not-yet-implemented H routes (steps 10 and 11) return 404 in this step. Their tests come with them.
  - Unit tests in `http.rs`:
    - `fixture_hub(names)`: the P1 fixture plus one hub, `hub::init` then `Ctx.hub = Some(root)`.
    - `board_routes_hub_vs_mode1` (AC12): hub ctx: `/board`, `/board/task/t-0001` and `/board/intent/x` are 200 `text/html`, and `/board/task/BAD..` is 404. Mode 1: the three are 404, GET `/api/tasks` is 404, a well-formed POST `/api/intents/x/gate` is 404, GET `/api/intents/x/gate` is 405 `Allow: POST`, and `/api/app` is `{"mode":"repo"}`. `!INDEX.contains("/board")` is kept.
    - `api_app_root_is_registry_name` (AC14): registry name `payments-hub`, config name `Payments Hub`.
    - `post_body_is_read_over_a_socket`: the P1 socket test pattern for a POST, sent in two writes.
    - `get_with_body_still_400`.
    - `registry_rows_kind` (AC10 registry half).
    - `hub_folder_missing_is_503`.
  - All P1 tests pass unchanged apart from the step 8 literal edits.
  - Test: `cargo test --locked -p dtech-aidlc-app http::`.

- [x] **Step 10: hub settings API and audit (R6, R7, R8, R9, D10).** `crates/app/src/monitor/http.rs`:
  - `general`: GET is `hub::general`. PUT takes exactly `{name, description}` and calls `hub::set_general`. A field error is `field_err`. Each change is a `hub::audit("general", key, old, new)`.
  - `repos`: GET is `{repos: repos::list_hub}`. PUT takes exactly one of `{"add": repo}`, `{"edit": {"name","repo"}}` or `{"delete": name}`, otherwise 400 `bad_request`. `(400, field)` becomes `field_err`. `(404,"no_repo")` passes through. Audit `("repos", <repo name>, old|null, new|null)`. The response is the new list.
  - `workflow`: GET is `hub::workflow`. PUT takes exactly `{gates, max_parallel, stage_timeout}`, and each change is audited.
  - `put_access` rotate: on success, if `ctx.hub` is Some, append `("access","token",null,"token rotated")`. Port writes and registry removes append nothing.
  - An audit append failure is still 200 plus `eprintln!("monitor: settings audit append failed for <group>")`, with no values.
  - Unit tests:
    - `workflow_put_field_errors` (AC9 400s): `gates.build:"auto"`, `max_parallel:0`, `stage_timeout:"30"`, a missing stage → `gates`.
    - `general_put_and_api_app` (AC10): `Pay Hub` shows in `/api/app` and in the registry row `hub_name`/`description`. A name of "" or 81 chars → `name`.
    - `hub_settings_404_in_mode1` (AC10).
    - `audit_three_lines_then_rotate` (AC11): exactly 3 lines with the keys `name`, `<repo>` and `gates.deploy`. Rotate adds the token line with `old:null`. Neither the old nor the new token appears in the audit file. A port change and a registry remove add no line.
    - `repos_rows_not_checked` (AC8 GET).
    - `repos_put_shapes`: add/edit/delete, unknown name → 404, two ops in one body → 400.
  - Test: `cargo test --locked -p dtech-aidlc-app http::`.

- [x] **Step 11: tasks, intents and gate API (R10 to R15, R17, D9).** Test-first. `crates/app/src/monitor/http.rs` and `crates/core/src/intent.rs`:
  - `intent::artifact(root, id, stage) -> Result<Value,String>` returns `{stage, path, revision, text}`. `revision` is the row revision rule from step 5. A missing file gives `text: null`.
  - The `/api/tasks*` routes:
    - `GET /api/tasks` is `task::list`. `POST /api/tasks` takes `{title, description?, repo_hints?}` and calls `task::new`.
    - `GET /api/tasks/<id>` is `task::show` plus `intents_detail[{id,title,stage,status,repos}]`.
    - `POST /api/tasks/<id>/intents` takes `{title, repo_hints?}` and calls `task::add_intent(via "board")`.
    - `POST /api/tasks/<id>/done` takes exactly `{}` and calls `task::done`.
    - Core `(status, code)` errors map to `Response::err`, and `repo_hints` to `field_err`.
  - `GET /api/intents/<id>` is `intent::status`, with the 6 rows carrying `policy`/`revision` and `history`, `task`, `repo_hints`, `repos`. Any `no intent` error is 404 `no_intent`.
  - `GET /api/intents/<id>/artifacts/<stage>`: an unknown stage is 404.
  - `POST /api/intents/<id>/gate`:
    - The body has exactly `stage`, `decision` and a non-empty string `revision`, plus an optional `reason` that is a string or null. Anything else is 400 `bad_request`.
    - It calls `intent::gate(&hub.path, "board", id, stage, decision, Some(revision), reason)`. `GateError` maps to `Response::err(status, code)`, and 500 is "Internal Server Error".
    - 200 returns the core result, which already has `revision`.
  - Unit tests in `http.rs`, on temp hubs. Helper: `pass(hub, id, stage)` writes an artifact with `stages::get(s).headings()`, then `report` and `approve`.
    - `gate_status_table` (AC18): every row of the spec table. Each non-200 row compares `state.json` bytes before and after.
    - `board_approve_history` (AC16): the last history entry, plus reject `"  "` → 400 `reason_required` with no change.
    - `stale_revision_board` (AC17): edit `spec.md` after report, post r1, get 409 `stale_revision`, no change.
    - `snapshot_vs_board` (AC9 board half):
      - Deploy ready with snapshot human: workflow sets deploy delegated, then GET still shows `policy:"human"` and a board approve is 200.
      - A fresh intent reaching Deploy after the change: snapshot `delegated`, and a board approve is 409 `policy_delegated`.
      - The approved Deploy entry keeps `policy:"human"`.
    - `intent_rows_and_build_revision` (AC13):
      - There are 6 rows, each with `stage`, `status`, `artifact`, `policy`, `revision`.
      - Build test on a git-backed temp hub, using `std::process::Command::new("git")` in the app test only. The fixture sets `build:"human"` before Build opens. Plan-accept goes through `agent_review`, then implement a file and report.
      - The Build row's `revision` equals `stages.build.review_revision`, and posting it approves.
    - `tasks_api` (AC6 HTTP half): `suggest_done` false then true. `POST /api/tasks/t-0002/done {}` gives 200 Done. A board add-intent on a Done task gives 409 `task_done`.
    - `token_only_in_rotate_response`: extended in place (AC20) with every new GET route and every new POST/PUT, valid and invalid, on a hub ctx. This is a documented edit: the test gains rows, and its existing assertions stay.
  - Test: `cargo test --locked -p dtech-aidlc-app http::`.

- [x] **Step 12: CLI and board equivalence end to end (AC15).** New test `cli_and_board_decisions_are_equivalent` in `tests/hub.rs`. It spawns real binaries with `DTECH_AIDLC_HOME` set to a temp home and `DTECH_AIDLC_ACTOR=tester`, using a local `Command` helper because `common::cli` sets no actor:
  - Set up two hubs, `a` and `b`, with identical history: `init --hub`, then one intent each driven through plan..test with CLI approve. Deploy is reported, so its snapshot is `human`; assert it.
  - Hub a: `approve <id> deploy --revision <r> --note ok`.
  - Hub b: spawn `dtech-aidlc monitor --port <free> --hub b`, read the token from `<home>/token`, and send a raw `TcpStream` POST to `/api/intents/<id>/gate` with Host, Origin, Bearer, Content-Type and Content-Length. Kill the child after the response.
  - Compare the two `state.json` files after removing `at`, `via` and `origin` from the deploy stage entry and the last history entry, and the top-level `created`. The intent ids are equal because the titles are equal.
    - `by` is `"tester"` in both.
    - a has `via:"cli"` with `origin` ∈ {terminal, claude-session}.
    - b has `via:"board"` with `origin:"app"`.
  - Repeat with `reject` and the reason `"redo"`.
  - The AC15 code-review half: `grep -n "fn approve\|fn reject\|fn decide" -A 3 crates/core/src/intent.rs` and the gate handler in `http.rs` all show `gate(`.
  - Test: `cargo test --locked -p dtech-aidlc --test hub cli_and_board`.

- [x] **Step 13: board UI `hub.js`, page containers, `app.js` hook (R8, R10 to R12, R19, D11).**
  - `crates/app/src/monitor/assets/app.js`:
    - Expose `window.dtechApp = Object.freeze({ req, el, fmt, dur, onShow: (fn) => hooks.push(fn) })`. `req` is the existing bearer fetch helper, so the token stays inside `app.js`'s closure and is never stored.
    - `show()` hides both P1 views for `/board…` paths and calls the hooks with `location.pathname`.
    - On load, `GET /api/app`. If the mode is hub and the path is `/`, `history.replaceState` to `/board`.
    - Spec D0 says hub.js reads "the same sessionStorage key". P1's `app.js` keeps the token in a variable with no storage, so sharing `req` is the spec's "exposes its api() fetch helper" without adding storage.
  - `crates/app/src/monitor/assets/index.html`:
    - After `<script src="/app.js">`, add `<script src="/hub.js">`.
    - Add empty, hidden containers: `<main id="view-board" hidden></main>`, plus three empty `<section id="hub-general|hub-repos|hub-workflow" hidden>` inside `view-settings`.
    - The new markup holds no text, no `/board` literal and none of the banned words of `settings_view_is_mode1_subset`.
  - `crates/app/src/monitor/assets/hub.js` (replaces the stub), built with `createElement`/`textContent` only:
    - It starts with `fetch('/api/app')` through `dtechApp.req`. In repo mode it does nothing.
    - In hub mode:
      - Add the nav `Board` link.
      - Set `document.title` and the nav label from `hub.name` with `textContent`.
      - Set the Repo selector option text and `title` from `hub_name`/`description` in the registry rows.
      - Turn monitor rows whose `repo === hub.root` into links to `/board/intent/<id>`, wired by a MutationObserver or `onShow`.
    - Board page: New / Active / Done columns, the "Mark Done?" banner with Confirm, and the New task modal with repo-hint chips from `GET /api/settings/repos`.
    - Task page: an intents table with the Repos column (`name +N` or "waiting for Design"), a usage sum over `/api/usage?root=<hub.root>&trace=<id>`, and "Add intent" pre-filled with the hints.
    - Intent page:
      - 6 stage columns with artifact, policy, status and revision, plus Stages and Telemetry tabs.
      - An audit timeline that shows `agent-review` as "delegated" and `ask` as "cli (ask)".
      - The Approval panel when `stage == current && status == "ready" && policy == "human"`. It posts `{stage, decision, revision, reason}` to `/gate`, and on 409 `stale_revision` shows "The artifact changed since this page loaded. Reload to review the new revision."
    - Settings groups: General, Repos (with the access text "not checked") and Workflow, including the three explanation lines of D10.
  - Asset unit tests in `http.rs`:
    - `hub_js_board_strings` (AC13) checks `New`, `Active`, `Done`, `Mark Done?`, `waiting for Design`, `/api/usage`, `Approval`, `/gate` and `revision`.
    - `hub_js_hub_mode_only` (AC12): the Board link code sits behind `mode === 'hub'`.
    - `hub_js_title_and_selector` (AC10): `document.title`, `textContent`, `hub_name`, `description`.
    - `hub_js_monitor_links` (AC14): `/board/intent/` and `hub.root`.
    - `assets_are_csp_safe` covers `HUB_JS` (AC20). This is a documented edit: `HUB_JS` is added to its asset list.
    - `token_stays_in_the_header` is extended to `HUB_JS` (AC20): `hub.js` contains no whole-word `token` outside comments and no `sessionStorage`/`localStorage`.
    - `index.html` still has no `/board`, and `settings_view_is_mode1_subset` passes unchanged.
  - Manual check (Test stage, AC13): with a temp `DTECH_AIDLC_HOME`, open `/board`, a task and an intent, and compare them against `docs/plans/v3-core-app-hub/mockup.html`.
  - Test: `cargo test --locked -p dtech-aidlc-app http::`.

- [x] **Step 14: version 2.15.0 and docs (R18, AC21).**
  - `Cargo.toml`: `version = "2.15.0"`. Run `cargo build --workspace` once without `--locked`, then check that `git diff Cargo.lock` shows only the three crate version lines. Commit both.
  - `CHANGELOG.md`: a `## 2.15.0` entry covering `init --hub`, the `task` commands, `start --task`, `approve|reject --revision`, `serve|monitor --hub`, the board, hub settings, gate policy and snapshot, and the approve/reject JSON `revision` key. The behaviour notes are:
    - Invalid `config.json` now blocks transitions.
    - A `human` policy refuses `review` in hubs.
    - Hubs registered while serve runs need a restart.
  - `README.md`, `docs/cheatsheet.md` and `docs/runbook.md` get the new commands, the hub mode, and the two-hubs/`--hub` rule.
  - The HELP text is already updated in steps 3, 6, 7 and 8. Check it reads in order.
  - Test: the full Proof below, plus `dtech-aidlc --version` printing `dtech-aidlc 2.15.0`.

## Files touched

| File | Steps | Change |
|---|---|---|
| `crates/core/src/home.rs` | 1 | `Root.hub`, `kind` read/write, `register(…, hub)`, `active_hub`, unit tests |
| `crates/core/src/telemetry.rs` | 1 | `Root` test literal gains `hub: false` |
| `crates/core/src/config.rs` | 2 | `validate`, `DEFAULT_GATES`, `gate_policy`, `write`; unit tests |
| `crates/core/src/hub.rs` (new) | 3 | `init`, `find`, `general/set_general`, `workflow/set_workflow`, `audit` |
| `crates/core/src/repos.rs` | 4 | `HubRepo`, `load_hub`, `list_hub`, `add/edit/delete_hub`, `github_slug`, `origin_of` |
| `crates/core/src/intent.rs` | 5, 6, 7, 11 | `save` snapshot and doc, `effective_policy`, `agent_review` refusal, `gate`/`GateError`, wrappers, `reset_from`, `start_in_task`, `current_of`, `status` fields, `artifact` |
| `crates/core/src/task.rs` (new) | 7 | `new`, `list`, `show`, `done`, `add_intent`, `suggest_done` |
| `crates/core/src/lib.rs` | 3, 7 | `pub mod hub; pub mod task;` |
| `crates/cli/src/main.rs` | 1, 3, 4, 6, 7, 8 | `register(…, false)`, new flags, `init --hub`, `repos` via `hub::find`, `approve/reject --revision` and text strip, `task *`, `start --task`, `monitor --hub`, HELP |
| `crates/app/src/monitor/mod.rs` | 8 | `BIND`, `run(port, hub)`, the hub startup line, the several-hubs line |
| `crates/app/src/main.rs` | 8 | `serve --hub` |
| `crates/app/src/monitor/http.rs` | 8 to 11, 13 | `Ctx.hub`, `serve(…, hub)`, method table, `body_len`, new routes and handlers, `field_err`, registry `kind`, tests |
| `crates/app/src/monitor/assets/hub.js` (new) | 9 (stub), 13 | board UI, hub settings groups, nav, monitor links |
| `crates/app/src/monitor/assets/index.html` | 13 | `/hub.js` script tag and empty containers |
| `crates/app/src/monitor/assets/app.js` | 13 | `window.dtechApp` hook, board routing, `/` → `/board` in hub mode |
| `assets/commands/dtech-aidlc-loop.md` | 5 | the stop-and-wait line for gate policy human |
| `crates/app/tests/serve.rs` | 8 | the `hub_startup_line` and `two_hubs_prints_several_line` tests |
| `tests/common/mod.rs`, `tests/telemetry.rs` | 1 | `Root` literals gain `hub: false` |
| `tests/registry.rs` | 3 | AC1 and AC2 CLI tests |
| `tests/repos.rs` | 4 | `repos_in_a_hub_lists_hub_shape` (existing tests unchanged) |
| `tests/policy.rs` (new) | 5 | snapshot and fail-closed tests |
| `tests/hub.rs` (new) | 5, 6, 7, 12 | AC4, AC5, AC6 CLI, AC9b, AC15, AC16 CLI, AC17 CLI, AC21 JSON |
| `Cargo.toml`, `Cargo.lock` | 14 | 2.15.0 |
| `README.md`, `CHANGELOG.md`, `docs/cheatsheet.md`, `docs/runbook.md` | 14 | new commands and hub mode |

Unchanged on purpose: `crates/app/src/mcp/mod.rs` (MCP has no gate tool and its `start` takes no task), `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/config.rs` and `tests/e2e.rs`.

## Risks

What this change could break:
- **Mode 1 gate behaviour.** `approve`, `reject` and `decide` are rerouted through `gate`, so an error text or JSON key can drift. Guards:
  - The legacy path keeps every 2.14.0 message verbatim (step 6).
  - The text output strips `revision`.
  - `tests/intent_flow.rs`, `tests/telemetry.rs` and `tests/e2e.rs` run unchanged.
  - `approve_json_gains_only_revision` pins the key set.
  - Known, spec-accepted new limit: a reject note over 2000 chars now fails in the CLI too (D1 step 1).
- **A new failure mode for invalid `config.json`** (nit b). `save()` now reads config, so in Mode 1 a broken `config.json` blocks `start`, `report`, `approve`, `reject`, `back`, `skip`, `close` and `review`. In 2.14.0 telemetry silently ignored it. The spec's "adds no new failure mode" is inaccurate. The behaviour is what D7 asks for (fail closed), but it is new. It is documented in the `save()` doc comment, the `invalid_config_blocks_mode1_transitions` test and the CHANGELOG.
- **The policy snapshot written in `save()`** touches every transition. A wrong `current()` at save time could snapshot the wrong stage. Covered by `tests/policy.rs`. The snapshot is skipped for done and closed.
- **`agent_review` refused on `human`.** A loop on a hub now stops at Deploy/Maintain and at any stage set to `human`. That is intended, and the loop skill gets the stop line. Mode 1 has no `gates`, so it is unaffected (`tests/intent_flow.rs` unchanged).
- **The registry format.** Repo entries must stay byte-identical (`p1_registry_loads_as_repos_and_round_trips`). Registry GET rows for repos keep P1's exact three keys, so `settings_get_shapes` stays unchanged. Only hub rows add `kind`, `hub_name` and `description`. This is my reading of D4's "rows gain `kind`", chosen so the P1 test needs no edit.
- **The HTTP write surface grows from 2 PUT routes to 5 PUT and 5 POST routes.** A mistake in the method table or the body rules could skip a check. Guards: the check order stays one linear `route()`. The `gate_status_table` and `token_only_in_rotate_response` tests run on every route. POST needs the single Origin like PUT. Every P1 route test is unchanged.
- **Token exposure through `hub.js`.** hub.js never sees the token: it calls `app.js`'s `req`. `token_stays_in_the_header` and the CSP test are extended to `hub.js`. Spec D0's "same sessionStorage key" does not match P1, which keeps no storage. I kept P1's no-storage rule and reported this as a spec wording mismatch, not a scope change.
- **Concurrency (existing known limit, no locks).** A CLI and a board deciding at once can race. Revision binding narrows the window. Not addressed further, as the spec says.

Riskiest step: **step 6** (`intent::gate`). It changes the one code path every human gate takes, in Mode 1 and in hubs, and it must keep the 2.14.0 messages while adding codes, revision binding and the board policy check. It is test-first, with a code table and byte-equality checks. Step 9 is second: the HTTP method table and POST bodies.

Rejected options:
- **Changing `intent::start`'s signature** (spec D0 wording). Rejected per nit a. Every existing caller, `tests/intent_flow.rs` and MCP would change. `start_in_task` keeps them untouched.
- **Snapshotting the policy in each verb** instead of in `save()`. That means more code and missed transitions. D7's single choke point is smaller.
- **`git config --get` or a git crate for the origin check.** That needs a process or a dependency, and AC8 forbids `Command` in core. `.git/config` is read by hand, with a `ponytail:` ceiling.
- **A separate `audit[]` list in `state.json`.** Rejected by D2, which extends `history`.
- **Resolving the hub per request in `serve`.** D3 resolves it once at startup. Per request would let a registry edit switch modes under an open board.
- **Storing the token in `sessionStorage` so `hub.js` can read it.** That would weaken P1's no-storage rule. Sharing `req` is enough.
- **Doing AC15 in-process only.** `by` reads `DTECH_AIDLC_ACTOR` from the process env, and setting it in a parallel test binary races. Spawning the real CLI and `monitor --hub` sets it per child.

## Proof

Per step: the narrow command named in the step, then the commit gate.

- Commit gate (every step), from the repo root:
  - `cargo test --workspace --locked`
  - `cargo clippy --workspace --locked --all-targets -- -D warnings`
- Step-specific checks:
  - Steps 4 and 7: `grep -n "Command" crates/core/src/repos.rs crates/core/src/hub.rs crates/core/src/task.rs` prints nothing. `grep -rn "TcpStream\|UdpSocket\|reqwest\|ureq" crates/core/src` prints nothing (AC8).
  - Step 8: `grep -n "bind(" crates/app/src/monitor/mod.rs` shows only `(BIND, port)`. `grep -rn "0\.0\.0\.0\|\[::\]" crates/app/src` prints nothing.
  - Step 12: `grep -n "gate(" crates/core/src/intent.rs crates/app/src/monitor/http.rs` shows that `approve`, `reject`, `decide` and the gate handler call `gate` (AC15 code-review half).
  - Step 14: `grep -n '^version = "2.15.0"' Cargo.toml` and `grep -n "2.15.0" CHANGELOG.md` match. `cargo run -q -p dtech-aidlc -- --version` prints `dtech-aidlc 2.15.0`.
- Final gate (AC21), on the step 14 commit:
  - `cargo test --workspace --locked` exits 0.
  - `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0.
  - `git diff feat/v3-p1-registry-monitor -- tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs` is empty. `git diff feat/v3-p1-registry-monitor -- crates/app/tests/serve.rs crates/app/src/monitor/http.rs` shows, in the existing tests, only these documented edits:
    - the `Ctx`/`register`/`serve` literal edits;
    - the added rows in `token_only_in_rotate_response`;
    - the `HUB_JS` additions in `assets_are_csp_safe` and `token_stays_in_the_header`.
- Real home untouched (AC22). The Test stage runs this before and after `cargo test --workspace --locked`, with no other dtech-aidlc process using the real home, and puts both outputs in the test report. They must be identical:
  - macOS: `test -e ~/.dtech-aidlc && stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token 2>/dev/null || echo absent`
  - Linux: the same with `stat -c %Y`.
  - Also `grep -n "DTECH_AIDLC_HOME" tests/common/mod.rs crates/app/tests/serve.rs tests/registry.rs tests/hub.rs`, which shows every spawn site sets it.
- Manual (Test stage): open the board, a task and an intent pages against `mockup.html` (AC13), using a temp `DTECH_AIDLC_HOME` and `dtech-aidlc-app serve --hub <name>`.

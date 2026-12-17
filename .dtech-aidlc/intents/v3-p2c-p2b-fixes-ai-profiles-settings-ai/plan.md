# Plan: v3 P2c: P2b fixes, AI profiles (Settings → AI), GitHub PAT in keychain + device-code UI (docs/plans/v3-core-app-hub)

From: intent.md and spec.md (approved), plus the design reviewer's non-blocking build notes:
- (a) `spawn.rs` says "nothing here spawns a process", but `session_env` reads the keychain (which runs `security`/`secret-tool`). Kept in `spawn.rs` with its module doc updated (reason under Risks → Rejected options);
- (b) `reset_from` needs a `root` parameter, because `hub_rules` reads `config.json`;
- (c) the AC2 foreign process must not let `sh` exec-drop the path: `sh -c 'sleep 30; : <claude path>'`, never `sh -c 'sleep 30 # <path>'`;
- (d) the AC24 `account` audit needs a fake gh whose active account changes after a successful login;
- (e) `hub_brief` writes `task: null` (not `{id: null, …}`) for a plain hub intent;
- (f) the fake keychain is honoured only under `cfg!(debug_assertions)`;
- (g) a plain hub intent in a hub with no repos cannot pass Design (accepted).

Builds on P2b (2.16.0, tip `c351058`). Target **2.17.0**. Branch `feat/v3-p2c-ai-github` (created from `feat/v3-p2b-runner`).

## Steps

Rules for every step:

- Branch `feat/v3-p2c-ai-github` (never `main`). No push. Never rewrite history (no amend, rebase or force).
- One commit per step. Message: `v3-p2c-p2b-fixes-ai-profiles-settings-ai step N: <what>`, ending with exactly the trailer line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Stage files by explicit path (`git add <paths>`), never `git add -A` or `.`. Never stage anything under `.dtech-aidlc/intents/` (other intents' state and folders, this `plan.md`). A deviation is written into this `plan.md` in place, in the same change as the code; the file stays untracked.
- Each step ends green. This is the commit gate: `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings`. The per-step command is the narrow loop while working.
- Test-first (write the test, see it fail, then implement) in steps 1, 2, 3, 4, 7, 10, 11, 14, 16, 17 and 19. They carry the runner loop, process signals, rollback, secrets storage, the spawn env, the HTTP write surface and background `gh` processes.
- Hermetic tests (R0):
  - Temp dirs only. Every spawned `dtech-aidlc`/`dtech-aidlc-app` child gets `DTECH_AIDLC_HOME=<temp>`. No test reads or writes the real `~/.dtech-aidlc`.
  - From step 7 on, every test base env and every spawned `dtech-aidlc-app` sets `DTECH_AIDLC_FAKE_KEYCHAIN=<tmp>/keychain` (or the literal `missing`). No test calls `security` or `secret-tool`.
  - No test runs the real `claude` or `gh`; only the fakes in `tests/fixtures/` written into the temp dir with `chmod 755`. No network: clones use `file://` URLs.
  - Secret values in tests are exactly `sk-test-SECRET-1234` (AI) and `github_pat_TEST_SECRET_9876` (GitHub). Fake claude `calls/<n>/env` live outside the hub and are excluded from secret greps; nothing else is.
- No new dependency. Process control keeps `process_group(0)` and the `kill`/`ps` binaries.
- Existing tests may change only where a step names the change. Every such change is in the "Changed P2a/P2b test expectations" list under Risks.

Order: 1 → 2 → … → 20.

Parallel options (separate worktrees, land in order, rebase by hand):
- Steps 4 (`task.rs`), 5 (`cli/main.rs`, `github.rs`, `http.rs` put_github, app `main.rs`) and 6 (`intent.rs` and fixtures) touch disjoint code and can be built beside steps 1 to 3 (all in `crates/app/src/runner.rs`, which must stay sequential).
- Step 7 (`keychain.rs`) is self-contained and can be built beside steps 1 to 6.
- Step 16's core half (`github::auth_env`, `test_token`, `worktree` env param) needs only steps 7 and 8 and can run beside steps 13 to 15.
- Steps 15 and 18 (board UI) can run beside their route steps once the response shapes in this plan are fixed. `http.rs` tests are shared, so merges are by hand.

### Part 1: P2b fixes (R1 to R7)

- [x] **Step 1: the runner applies no-spawn moves without a slot and stops the flap (fix 1 + fix 4; R1, R4; D0 step 1; AC1, AC4).** Test-first.
  - `crates/core/src/runner.rs`:
    - New `#[derive(Clone, Debug, PartialEq)] pub struct Ident { pub start: String, pub argv0: String }`.
    - `Run` gains `pub ident: Option<Ident>` and `pub ai: serde_json::Map<String, Value>` (per-stage `{profile, model, model_source, at}`, filled in step 11). `to_json` writes `ident` (object or null) and `ai` (object). `from_json` treats both as optional (missing = `None` / empty), so P2b files still load.
    - Extend `runner_json_round_trip`: a P2b-shaped JSON without the two keys loads; a value with both round-trips.
  - `crates/app/src/runner.rs` `tick`:
    - First loop: for every non-`running`, non-`done` entry, `decide` and apply `Done`, `Await` (when the entry is `queued`) and `Queue` (when the entry is `awaiting_approval`) right there. No slot is needed. The second loop only acts on `Spawn` for `queued` entries, counting slots as today, and still applies any other `Next` it gets.
    - `apply(Next::Await)`: also sets `r.stage = intent::current(st)` (read once in `apply` through `intent::state`; an unreadable state leaves `stage` as is). When that changes the stage, it also sets `spawns = 0` and `retries = 0`. `Queue` keeps the old `run.stage` (it tells a repeat from an advance in `try_start`).
  - Tests in `tests/runner.rs`:
    - `awaiting_is_stable` (AC1): `hub_fixture` with Design gate `human`; intent at Design `ready` (artifact written and reported); `runner.json` `queued`, `stage = "plan"`. Tick 6 times. After each tick: `state == "awaiting_approval"`; record `(ino, mtime, content)` of `runner.json` (`std::os::unix::fs::MetadataExt::ino`, because `write_atomic` renames on every write). The tuple after tick 1 is the same after ticks 2 to 6. `stage == "design"`, `spawns == 0`, `retries == 0`.
    - `await_needs_no_slot` (AC4): `max_parallel = 1`, intent A `running` under fake `sleep`, intent B `queued` at a human-gated `ready` stage. One tick → B `awaiting_approval`. Then touch `stop` and drain A.
    - `delegated_flow_to_done` unchanged (still `spawns == 1`, `retries == 0` at maintain).
  - Test: `cargo test --locked -p dtech-aidlc --test runner awaiting_is_stable await_needs_no_slot delegated_flow_to_done` and `cargo test --locked -p dtech-aidlc-core runner::`.

- [x] **Step 2: `recover()` signals only on an exact recorded identity (fix 2; R2; D0 step 2; AC2).** Test-first.
  - `crates/app/src/runner.rs`:
    - New `fn ps_field(pid: u32, field: &str) -> Option<String>`: `Command::new("ps").args(["-o", &format!("{field}="), "-p", &pid.to_string()]).env("LC_ALL", "C")`, stdout trimmed, `None` when empty or on error.
    - New `pub(crate) fn ident(pid: u32) -> Option<Ident>`: requires `ps_field(pid, "pgid") == pid`; `start = ps_field(pid, "lstart")` (trimmed, contains spaces); `argv0` = first whitespace token of `ps_field(pid, "command")`.
    - `try_start`: right after `spawn()` returns, `let id_rec = ident(pid)`; the existing `runner::update` also writes `r.ident = id_rec`.
    - `recover`: for each `running` entry with `pid` and `ident: Some(rec)`, call `ident(pid)`; `kill_group(pid, None)` only when it is `Some(cur)` and `cur == rec` (pgid = pid is already part of `ident`). No `ident`, a dead pid, or any mismatch: no signal. Every `running` entry becomes `blocked` with the P2b restart reason, as today. The substring match on the claude path is removed.
  - Tests in `tests/runner.rs` (replacing P2b `recover_spares_foreign_pid`, listed under Risks):
    - `recover_needs_exact_ident` (AC2), three cases:
      1. A foreign process `sh -c 'sleep 30; : <fake claude path>'` started with `process_group(0)` (the `; :` keeps `sh` alive so its command line keeps the path; reviewer note c). The entry is `running` with that pid and `ident = {start: "Mon Jan  1 00:00:00 2001", argv0: <real argv0>}`. After `recover()`: `group_alive(pid)` is true and the entry is `blocked`. Then kill the process.
      2. A real spawn by the fake claude in `sleep` mode through `tick` (so `ident` is recorded). Drop the `Runner` (no handle) and build a new one; `recover()` → the group is gone within 6 s and the entry is `blocked`.
      3. A P2b entry with no `ident` and the pid of a live `sleep` in its own group → not signalled, entry `blocked`.
    - Unit test in `crates/app/src/runner.rs` `ident_of_self_group_child`: a `sleep 5` child with `process_group(0)` → `ident` is `Some`, `argv0` ends with `sleep`; the same call twice is equal.
  - Test: `cargo test --locked -p dtech-aidlc --test runner recover_` and `cargo test --locked -p dtech-aidlc-app runner::tests`.

- [x] **Step 3: panic guard and non-UTF-8 env (fix 3; R3; D0 step 3; AC3).** Test-first.
  - `crates/app/src/runner.rs`: `pub fn guarded<T>(what: &str, f: impl FnOnce() -> T) -> Option<T>` using `std::panic::catch_unwind(AssertUnwindSafe(f))`. On a panic it prints `runner: <what> panicked: <msg>` (msg from `&str` or `String` payload, else `?`) and returns `None`.
  - `crates/app/src/monitor/mod.rs` `start_runner`: `guarded("recover", || r.recover());` then in the loop `guarded("tick", || r.tick(util::now_ms()));`.
  - `crates/app/src/spawn.rs`: `pub fn utf8_env(iter: impl Iterator<Item = (OsString, OsString)>) -> Vec<(String, String)>` keeps pairs where both convert with `into_string()`. Replaces `std::env::vars()` at `monitor/mod.rs:36` (`utf8_env(std::env::vars_os())`) and `crates/app/src/main.rs:103`.
  - Tests:
    - `crates/app/src/runner.rs` `guarded_catches_panic` (AC3): `guarded("tick", || -> () { panic!("x") })` is `None`; a following `guarded("tick", || count += 1)` returns `Some` and the counter is 1.
    - `crates/app/src/spawn.rs` `utf8_env_skips_bad_pairs` (AC3): `OsString::from_vec(vec![0xff])` (`std::os::unix::ffi::OsStringExt`) as a value and as a key are dropped; `("A","1")` is kept; no panic.
    - Code check in Proof: `grep -n 'guarded("tick"' crates/app/src/monitor/mod.rs` matches; `grep -rn 'std::env::vars()' crates/app/src` prints nothing.
  - Test: `cargo test --locked -p dtech-aidlc-app runner::tests::guarded spawn::tests::utf8_env`.

- [x] **Step 4: `task::add_intent` is all-or-nothing (fix 5; R5; D0 step 4; AC5).** Test-first.
  - `crates/core/src/task.rs`: the body moves to `fn add_intent_with(root, via, task_id, title, hints, enqueue: fn(&Path, &str, i64) -> Result<Run, String>) -> Result<Value, Error>`. `add_intent` calls it with `runner::enqueue`. Order: checks, `start_in_task`, `enqueue`, push the id, write the task. If `enqueue` or the task write fails: `std::fs::remove_dir_all(intent::intent_dir(root, id))` (removes `runner.json` too) and return the error. `// ponytail:` comment: the rolled-back intent's `intent.started` telemetry event stays.
  - Unit test `add_intent_rolls_back` (AC5) in `task.rs`: a temp hub with a task; `add_intent_with(…, |_, _, _| Err("boom".into()))` → `Err`; the intents folder has no new entry; the task's `intents` is unchanged. Then `add_intent` (real `enqueue`) → the id is in the task and `runner::load` gives `state == "queued"`.
  - Test: `cargo test --locked -p dtech-aidlc-core task::`.

- [x] **Step 5: `description: none` and the logout audit (fix 6; R6; D0 step 5; AC6).**
  - `crates/cli/src/main.rs` `render_task`: an empty string value prints `none` (as an empty list already does).
  - `crates/core/src/github.rs`: `pub fn logout_changes(before: &Value, after: &Value, login: &str) -> Vec<hub::Change>` → `[("account.logout", login, null)]`, plus `("account", active(before), active(after))` only when the two differ.
  - `crates/app/src/main.rs` `github_cmd` logout, and `crates/app/src/monitor/http.rs` `put_github` logout: read `status` after the call and audit every change from `logout_changes`. The CLI writes one `hub::audit` per change.
  - Tests:
    - `tests/hub.rs` `task_text_output`: add `task new "Y"` (no description) stdout contains the line `description: none`.
    - `github.rs` unit `logout_changes_table`: bob logged out while alice stays active → one change `account.logout`; active alice logged out and status now shows bob → two changes.
    - `http.rs` `github_settings_routes`: the bob-logout line becomes `{key:"account.logout", old:"bob", new:null}` and is the only line from that PUT (expectation change, listed under Risks).
    - `crates/app/tests/serve.rs` `github_cli_against_fake`: `github logout --user bob` appends exactly `{key:"account.logout", old:"bob", new:null}` and no `account` line (AC6).
  - Test: `cargo test --locked -p dtech-aidlc --test hub task_text_output`, `cargo test --locked -p dtech-aidlc-core github::`, `cargo test --locked -p dtech-aidlc-app github_settings_routes`, `cargo test --locked -p dtech-aidlc-app --test serve github_cli`.

- [x] **Step 6: Affected-repos rules for every hub intent (fix 7; R7; D0 step 6; D1; AC7).**
  - `crates/core/src/intent.rs`:
    - `is_task_intent(st)` is replaced by `fn hub_rules(root: &Path, st: &Value) -> bool { st.get("repos").is_some() || config::hub_mode(root).unwrap_or(false) }` at all call sites: `brief` (~464), `report` (~643), `gate_inner` freeze (~792), `agent_review` freeze (~1017), `reset_from` stale (~884).
    - `reset_from` gains a first parameter `root: &Path` (reviewer note b); its two callers (~806, ~869) pass `root`.
    - `hub_brief`: `out["task"] = Value::Null` when `st["task"]` is not a string; otherwise as today (reviewer note e).
    - Doc comment updated: Mode 1 keeps 2.15.0 behaviour; every hub intent gets the rules. No new state key at `start`. `repos::affected` unchanged.
  - Test helpers and fixtures (D1; each listed under Risks):
    - `tests/common/mod.rs`: `write_artifact` appends the Affected repos table when `config::hub_mode(root)` is true or the state has `repos`. New `pub fn add_fixture_repo(root)` writes repo `{"name":"app","github":"acme/app"}` through `repos::add_hub(root, &json!({"name":"app","github":"acme/app"}))`.
    - `add_fixture_repo` called in `tests/hub.rs` `hub_with_design`, `tests/policy.rs` `hub_root`, and any `tests/runner.rs`/`crates/app/tests/serve.rs` hub fixture that reports Design with plain `intent::start` (found by running the suite after the core change).
    - `crates/app/src/monitor/http.rs` tests: `fixture_hub` adds the fixture repo when `names` is empty; `intent_at` relies on it; `write_art` gets the same condition as `write_artifact`.
    - `tests/hub.rs` `mode1_and_plain_next_unchanged` is split into `mode1_next_unchanged` (asserts as before) and `plain_hub_design_brief_has_affected_repos` (headings end with `Affected repos`, the template has the section, `task` is null).
    - `tests/hub.rs` `back_marks_design_stale`: the plain hub intent now asserts `stale == true`.
  - New tests:
    - `tests/hub.rs` `plain_hub_design_report_needs_repos`: plain hub intent, Design artifact without the section → `report` fails with `Affected repos`; with the section → ok; approve → state `repos[]` frozen with `app`.
    - `tests/runner.rs` `plain_hub_intent_reaches_build` (AC7): `flow_fixture`, plain `intent::start`, `runner::run`, fake `happy`; drive until Build is reported → a `calls/<n>/had-worktrees` exists and no `runner.json` reason contains `no affected repos frozen`.
    - `tests/runner.rs` `design_skipped_blocks_build` unchanged.
  - Test: `cargo test --locked -p dtech-aidlc --test hub`, `cargo test --locked -p dtech-aidlc --test policy`, `cargo test --locked -p dtech-aidlc --test runner plain_hub`, `cargo test --locked -p dtech-aidlc-core intent::`, `cargo test --locked -p dtech-aidlc-app monitor::http`.

### Part 2: keychain seam and AI profiles core

- [x] **Step 7: keychain seam and test env guard (R0, R10; D2; AC10 core).** Test-first. New `crates/core/src/keychain.rs`, `pub mod keychain;` in `lib.rs`.
  - `pub enum Keychain { Mac, Linux, Fake(PathBuf), Missing(String) }` with `from_env(env)`, `get`, `set`, `delete` exactly per spec D2; `pub fn valid_secret(s) -> bool` (8..=512 chars, ASCII graphic, no `"` or `\`); `pub fn last4(s) -> String` (`"****"` + last 4 chars).
  - `from_env`: `DTECH_AIDLC_FAKE_KEYCHAIN` is read only when `cfg!(debug_assertions)` (reviewer note f): value `missing` → `Missing(MSG)`; any other value → `Fake(dir)`. Else macOS → `Mac`; Linux with an executable `secret-tool` in the passed `PATH` → `Linux`; else `Missing(MSG)`. `MSG` is the spec D2 text. `pub fn label(&self) -> &str` (`macos`, `secret-tool`, `fake (test)`, `missing`) for the status views.
  - `Mac`: `/usr/bin/security -i` with the `add-generic-password -U -a "<acct>" -s "<svc>" -w "<secret>"\n` line on stdin (never argv); get via `find-generic-password -a -s -w` (exit 44 → `None`); delete (not found is ok). `Linux`: `secret-tool store|lookup|clear` with the secret on stdin, no trailing newline. Every call: `stdin` piped or null, stdout piped, stderr piped, 10 s limit (poll `try_wait`, kill on timeout), env cleared except `PATH`, `HOME`, `USER`, `DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR` from the passed env.
  - `Fake`: file `<dir>/<util::hex(svc + "\n" + acct)>`, mode 0600 (`OpenOptions` + `PermissionsExt`), dir created 0700.
  - Unit tests (`keychain.rs`), never touching `Mac`/`Linux` backends: `from_env_fake_and_missing` (fake var dir → `Fake`, `missing` → `Missing` with the message); `fake_round_trip` (set, get, replace, delete, get → `None`, file mode 0600); `valid_secret_table` (`sk-test-SECRET-1234` ok; 7 chars, a space, `"`, `\`, non-ASCII refused); `last4_shape`; `fake_unreadable_is_err` (dir chmod 000 → `get` is `Err`; skipped when running as root, `// ponytail:` note).
  - Test env guard (D1 last bullet, safety-only edits listed under Risks): add `DTECH_AIDLC_FAKE_KEYCHAIN=<tmp>/keychain` to `http.rs` test `Ctx.base_env`, `tests/runner.rs` `base_env` and `flow_env`, the binary-spawning helpers in `tests/common/mod.rs`, and `crates/app/tests/serve.rs` `app()`.
  - Test: `cargo test --locked -p dtech-aidlc-core keychain::`; Proof grep for `"security"`/`"secret-tool"` in tests.

- [x] **Step 8: config `ai`, `github`, `hub_id` and the `ai` model (R8, R9, R11 table, R12 rules; D3; AC8, AC9).** New `crates/core/src/ai.rs`, `pub mod ai;` in `lib.rs`.
  - `crates/core/src/config.rs`:
    - `validate` gains `ai` (delegates to `ai::validate(v) -> Result<(), (String, String)>`, field names like `ai.profiles.corp.base_url`), `github` (`{"method": "A"|"B", "b"?: {"login": login, "expires_at": string|null, "checked_at": string}}`, no other keys) and `hub_id` (16 lowercase hex).
    - `pub fn hub_id(root, create: bool) -> Result<Option<String>, String>`: reads `hub_id`; when absent and `create`, makes 8 bytes from `util::os_random`, writes it with `config::write`, returns it.
  - `crates/core/src/ai.rs`:
    - `pub const ENV: [(&str, &str); 7]` = the spec D3 table: `api_key` → `ANTHROPIC_API_KEY`, `bearer` → `ANTHROPIC_AUTH_TOKEN`, `base_url` → `ANTHROPIC_BASE_URL`, `opus`/`sonnet`/`haiku`/`fable` → `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL`. Doc comment: checked against Claude Code docs `model-config` and `llm-gateway-connect` on 2026-12-17. This is the only Rust file with an `"ANTHROPIC_` literal outside test modules.
    - `pub struct Profile { name, kind, base_url: Option<String>, auth: Option<String>, models: Vec<(String, String)>, default_model: Option<String> }`, `pub struct Ai { active: Profile, profiles: Vec<Profile> }`.
    - `validate` per spec D3 (each rule one check, unknown keys refused, `active` must be a key of `profiles` with message `names no profile: AI profile <p> does not exist`). `base_url`: `https://` + anything, or `http://localhost` / `http://127.0.0.1` followed by end, `:` or `/`; ≤ 2048 chars; no whitespace.
    - `pub fn load(root) -> Result<Ai, String>`: missing `ai` → `{"active":"machine","profiles":{"machine":{"kind":"machine"}}}`.
    - `pub fn service(hub_id, profile) -> String` = `dtech-aidlc-hub/<hub_id>/ai/<profile>`, account const `dtech-aidlc`.
    - `pub fn spawn_vars(root, kc, profile_name) -> Result<Vec<(String,String)>, String>`: `machine` → only model vars; `apikey`/`endpoint` read the key (no `hub_id` or no item → the spec "no key set" text; keychain `Err(e)` → `AI profile <p>: keychain error: <e>`; unknown name → `AI profile <p> does not exist`). Plus `ANTHROPIC_DEFAULT_<ALIAS>_MODEL` per mapped alias.
    - `pub fn resolve_model(p: &Profile, agent_model: &str) -> (Option<String>, String, &'static str)` per the spec D3 table.
  - Unit tests (`ai.rs`): `missing_ai_is_machine` (AC8); `three_kinds_load` (AC8); `secret_fields_refused` (`key`, `token` on a profile → unknown key, AC8); `validation_cases` (AC9, one assertion each with the field named: `http://gw.example`, `http://localhost.evil.com`, `models.gpt`, model id `bad id`, `active: "nope"`, name `Bad_Name`; accepted: `http://127.0.0.1:4000/x`, `https://gw`); `resolve_model_table` (four rows); `spawn_vars_per_kind` with a `Fake` keychain (machine: only model vars; apikey; endpoint bearer; endpoint apikey; fable mapped); `spawn_vars_errors` (no key, keychain error via chmod 000 dir, unknown profile, each message names the profile).
  - `config.rs` unit tests: `github_and_hub_id_validate`; `hub_id_created_once` (two calls with `create` return the same 16-hex value; `create = false` on a fresh hub → `None`).
  - Test: `cargo test --locked -p dtech-aidlc-core ai:: config::`.

- [x] **Step 9: AI mutations with audit changes (R10, R18; D3 functions, D9 AI rows; AC18 core).** `crates/core/src/ai.rs`:
  - `set_active(root, p)`, `upsert_profile(root, name, obj)`, `delete_profile(root, kc, p)`, `set_key(root, kc, p, secret)`, `remove_key(root, kc, p)`, each `-> Result<Vec<hub::Change>, (u16, String)>` with the D9 keys: `active`; `<p>.key` (`null`/`"set"` → `"set"`/`"replaced"`; `"set"` → `"removed"`); `<p>.models.<alias>`; `<p>.<field>`; `<p>` (added/deleted). Config writes go through `config::write` after `validate`.
  - Codes: unknown profile 404 `no_profile`; delete of the active profile 409 `profile_active`; `kc` is `Missing` → 503 `keychain_unavailable`; `!valid_secret` → 400 field `value`; `set_key` on a `machine` profile → 400 field `profile`. `set_key` calls `config::hub_id(root, true)` first. `delete_profile` also deletes its keychain item. **No network.**
  - Unit test `mutations_and_changes`: each call returns exactly the D9 change; no change contains `SECRET`; the fake keychain file exists after `set_key` and is gone after `remove_key`; `delete_profile` of the active profile → 409; `Missing` → 503.
  - Test: `cargo test --locked -p dtech-aidlc-core ai::`.

### Part 3: spawn and runner integration

- [x] **Step 10: one session env builder (R11; D0 step 9, D4 env order; AC11 builder half).** Test-first. `crates/app/src/spawn.rs`:
  - Module doc updated (reviewer note a): "Builders for a runner session. Nothing here spawns `claude` or `gh`; `session_env` reads secrets through the core keychain seam."
  - `child_env`: when a name in `extra` is also in the filtered base, the base copy is dropped (later wins, one copy).
  - `pub struct SessionEnv { pub vars: Vec<(String, String)>, pub profile: ai::Profile }`.
  - `pub fn session_env(hub, home, base, kc, profile: Option<&str>) -> Result<SessionEnv, String>`: `ai::load` (for `None` the active profile); vars = `child_env(base, token, extra)` where `extra` = `DTECH_AIDLC_ROOT` + `ai::spawn_vars`. (Step 16 appends `github::auth_env`.) `token` = `home::token(home).unwrap_or_default()`.
  - `argv`: `model: Option<&str>`; `--model` only for `Some`. The runner passes `Some(model)` unless `inherit` until step 11 (no behaviour change here).
  - `pub fn probe_argv(model: Option<&str>, settings: &Path) -> Vec<OsString>` per spec D5.
  - Unit tests: `child_env_extra_overrides_base` (`GH_CONFIG_DIR` in base and extra → only the extra value); `session_env_per_kind` (AC11 builder: parent base seeded with `ANTHROPIC_API_KEY=parent`, `CLAUDE_CODE_X=1`, `GH_TOKEN=parent`, `GITHUB_TOKEN=parent`; four configs → exact `ANTHROPIC_*` set per spec AC11, no `parent`, no `CLAUDE_CODE_*`, no `GH_TOKEN`/`GITHUB_TOKEN`); `probe_argv_shape`; `argv_shape` adjusted for `Option<&str>` (call-site edit only).
  - Test: `cargo test --locked -p dtech-aidlc-app spawn::`.

- [x] **Step 11: the runner spawns with the active profile and records it (R11 to R14; D4; AC11 to AC14).** Test-first. `crates/app/src/runner.rs` `try_start`:
  - Order: `intent::state`; `let kc = Keychain::from_env(&self.base_env)`; `let se = spawn::session_env(&hub, &self.home, &self.base_env, &kc, None)?` (an error blocks; nothing else ran yet); then the Build frozen-repos and access checks and `worktree::prepare` as today; then `let (arg, recorded, source) = ai::resolve_model(&se.profile, &model)`; `spawn::argv(…, arg.as_deref(), …)`; spawn with `.env_clear().envs(se.vars)`; `ident(pid)`; one `runner::update` that also sets `r.ai[stage] = {"profile", "model": recorded, "model_source": source, "at": util::iso(now_ms)}`.
  - Removes the old `home::token` + `child_env` lines from `try_start` (now inside `session_env`).
  - `tests/fixtures/fake-claude.sh` gains mode `auth401`: prints `API Error: 401 authentication_error` and exits 1.
  - Tests in `tests/runner.rs` (each with the fake keychain in the base env):
    - `profile_env_per_kind` (AC11): base env seeded with the four `parent` values; for `machine`, `apikey`, `endpoint`+`bearer`, `endpoint`+`apikey` (keys set through `ai::set_key` with `sk-test-SECRET-1234`; models for all four aliases) one spawn each; the recorded `calls/<n>/env` holds exactly the spec AC11 set.
    - `inherit_uses_default_model` (AC12): agent `dtech-aidlc-loop-manager` = `inherit`, profile `corp` `default_model: "sonnet"`, `models.sonnet = "gw-sonnet"` → argv has `--model sonnet`; `runner.json` `ai.design == {profile:"corp", model:"gw-sonnet", model_source:"default_model", at:…}`.
    - `profile_change_mid_stage` (AC13): Design under `corp` (fake `sleep`); set active `machine`; touch `stop`; drive on with `happy` for the next stage → `ai.design.profile == "corp"`; the next call env has no `ANTHROPIC_*`; `ai.<next>.profile == "machine"`.
    - `profile_problems_block_before_spawn` (AC14): no key; keychain dir chmod 000 (skipped as root); active profile removed from `profiles` by hand (invalid config) → each `blocked`, `spawns == 0`, no new `calls/` folder, reason contains `corp`. Fake `auth401` → `blocked` with `session exited 1 without reporting`; 5 more ticks → `spawns == 1`.
  - Test: `cargo test --locked -p dtech-aidlc --test runner profile_ inherit_uses`.

- [x] **Step 12: AI Test through the runner's env (R15; D5; AC15 core).** `crates/app/src/runner.rs`:
  - `pub struct Probe { pub model: String, pub status: &'static str, pub ms: u64, pub detail: String }`.
  - `pub fn ai_test(hub, home, base, kc, tools: &Tools, profile: &str) -> Result<Vec<Probe>, String>`: `session_env(…, Some(profile))?` (same `Err` text as the runner's block); targets = distinct `models` values plus the resolved `default_model`, or one `default` probe; writes `<hub>/.dtech-aidlc/ai-test/settings.json` with the spec deny list; runs each probe sequentially from that dir with `process_group(0)`, 90 s limit (`kill_group` on timeout); classifies per the D5 table on the JSON `result` string or stderr, after replacing every profile secret value with `****`; writes `<hub>/.dtech-aidlc/ai-tests.json` `{<profile>: {at, results}}` with `util::write_atomic`.
  - `pub fn classify(exit: i32, stdout: &str, stderr: &str) -> (&'static str, String)` (pure, unit-tested).
  - `tests/fixtures/fake-claude.sh` mode `probe`: on `--output-format json`, reads `__DIR__/probe.<model or default>` (`ok` → `{"is_error":false,"result":"OK","duration_ms":404}`, exit 0; `401` → stderr `API Error: 401 authentication_error`, exit 1; `404` → stderr `API Error: 404 not_found_error model`, exit 1).
  - Tests:
    - `runner.rs` unit `classify_table`: ok; 404 text; `model … does not exist`; 401; `Invalid API key`; `Not logged in`; `duration_ms: 404` in an ok JSON stays `ok`; other → `error` with the first line ≤ 200 chars.
    - `tests/runner.rs` `ai_test_probes` (AC15): profile `corp` models `gw-opus`, `gw-sonnet`, `gw-haiku`; `probe.gw-opus=ok`, `probe.gw-sonnet=401`, `probe.gw-haiku=404` → `ok`, `no_permission`, `model_not_found`, each with `ms`; each probe call's env equals `session_env(…, Some("corp")).vars` minus `DTECH_AIDLC_ROOT` (names and values); `ai-tests.json` holds no `SECRET`.
    - `ai_test_error_equals_block` (AC15): keychain dir chmod 000 → `ai_test` `Err` text equals the runner's block reason for the same hub.
  - Test: `cargo test --locked -p dtech-aidlc-app runner::tests::classify` and `cargo test --locked -p dtech-aidlc --test runner ai_test`.

### Part 4: CLI, routes and board for AI

- [x] **Step 13: `dtech-aidlc-app ai …` (R17, R18; D9; AC10 CLI half, AC17).** `crates/app/src/main.rs`:
  - Extract `fn hub_ctx(hub_pick) -> Result<(PathBuf home, Option<PathBuf> hub, Vec<(String,String)> env, Tools), String>` from `github_cmd` (env via `spawn::utf8_env`); `github_cmd` uses it.
  - `ai status [--json] [--hub <n>]`: profiles (name, kind, base_url, masked key `****abcd` or null), `active`, `keychain` label, last Test from `ai-tests.json`. `ai use <p>`, `ai set-key <p>` (one line from stdin, trailing `\r\n` trimmed; never argv), `ai remove-key <p>`, `ai test <p> [--json]` (exit 1 when any probe is not `ok`). A hub is required (`no hub: ai commands need a hub`). Each change is audited with `hub::audit("ai", …)` per change. USAGE lines added.
  - Test `crates/app/tests/serve.rs` `ai_cli_against_fakes` (AC17, AC10, AC18): temp home with one hub, fake claude in `probe` mode, fake keychain. `ai status --json` lists `machine` active; config with `corp` written by the test; `ai set-key corp` with stdin `sk-test-SECRET-1234\n` → the fake keychain holds it under `dtech-aidlc-hub/<hub_id>/ai/corp`; `status --json` shows `****1234`; `ai use corp` → one audit line `ai·active·machine→corp`; `ai test corp --json` exits 0 with all `ok`, then with one `probe.*=401` exits 1; `ai remove-key corp` removes it; no stdout, stderr or audit line contains `SECRET`.
  - Test: `cargo test --locked -p dtech-aidlc-app --test serve ai_cli`.

- [x] **Step 14: AI HTTP routes and `runner.ai` (R10, R12, R15, R16, R18; D10 AI rows; AC10, AC12, AC15, AC16, AC18).** Test-first. `crates/app/src/monitor/http.rs`:
  - `allowed()`: `["api","settings","ai"]` → `GET, PUT`; `["api","settings","ai","test"]` → `POST`; `["api","settings","agents"]` → `GET`. `hub_api()` gains the three. Route order unchanged (405 → 421 → 403 → 404 → 401 → 415 → 400/413 → handler). Bodies of the AI PUT and test POST capped at 4 KiB.
  - `GET /api/settings/ai`: `{active, keychain, profiles:[{name, kind, base_url, auth, models, default_model, key: "****abcd"|null, last_test}], env_preview: [[name, value]], warn_machine_unverified}`. `env_preview` = `session_env(None)` vars filtered to `ai::ENV` names, secret values as `last4`; on error `env_preview: null`, `env_error: <msg>`. `warn_machine_unverified` = active kind `machine` and its last Test missing or not all `ok`.
  - `PUT /api/settings/ai`: exactly one of `{"active"}`, `{"profile":{name,…}}`, `{"delete"}`, `{"key":{"profile","value"}}`, `{"remove_key"}` → the step 9 function, `audited(h, "ai", changes)`, then the GET body. Error codes per D10.
  - `POST /api/settings/ai/test` `{"profile"}` → `runner::ai_test` (unix; non-unix 501) → `{results}` or 409 `{message}`.
  - `GET /api/settings/agents` → `config::list` rows plus `resolved` (from `ai::resolve_model` with the active profile; `source`).
  - `runner_view` adds `ai` (the `Run.ai` map).
  - Unit tests in `http.rs` (a `fixture_hub` with the fake keychain):
    - `ai_key_routes` (AC10): PUT key → fake keychain file for `dtech-aidlc-hub/<hub_id>/ai/corp`; GET shows `****1234` and the body has no `SECRET`; `remove_key` deletes it; a ctx with `DTECH_AIDLC_FAKE_KEYCHAIN=missing` → 503 `keychain_unavailable`.
    - `ai_route_guards` (AC18): PUT `/api/settings/ai` and POST `/api/settings/ai/test` each → 401 with no token, 403 with `Origin: http://evil`, 421 with `Host: localhost:12345`; Mode 1 → 404.
    - `ai_audit_lines` (AC18): active, key set, key replaced, key removed, models alias, profile added, profile deleted → exactly one line each with the D9 key/old/new; no line contains `SECRET`.
    - `ai_get_preview_and_warn` (AC16): endpoint+bearer with key → `env_preview` has `["ANTHROPIC_AUTH_TOKEN","****1234"]`; a hub with only `machine` and no test → `warn_machine_unverified == true`; `GET /api/settings/agents` rows all have `resolved`.
    - `ai_put_never_spawns` (AC15): PUT profile, active and key leave the fake claude's `calls/` absent.
    - `intent_get_runner_ai` (AC12): a `runner.json` with `ai.design` → `GET /api/intents/<id>` `runner.ai.design.model == "gw-sonnet"`.
    - `board_routes_hub_vs_mode1` and `gate_status_table`: rows for the new routes (additions, listed under Risks).
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http::tests::ai monitor::http::tests::intent_get_runner_ai monitor::http::tests::board_routes`.

- [x] **Step 15: board Settings → AI, Settings → Agents, runner AI line (R12, R16; D8; AC12, AC16).** `crates/app/src/monitor/assets/hub.js`, `index.html`:
  - New hidden containers `<section id="hub-ai" …>` and `<section id="hub-agents" …>` next to `hub-github`.
  - `aiGroup(status)`: profile table (name, kind, endpoint, key or "not set", last Test per model with latency and time, **Set active**); Add/Edit dialog per kind with the alias table (opus, sonnet, haiku, fable) and `default_model`; password key field (write-only) with the warning text `Use a key made only for this hub; agents can read their own environment.`; **Test** and **Delete**; the masked env preview; the warning `Claude Code login on this machine is not verified; run Test` when `warn_machine_unverified`; `keychain: fake (test)` shown when that label is active.
  - `agentsGroup(rows)`: read-only table Agent, Stage, Model, `Resolved model`.
  - Intent runner panel: `AI profile <p> · model <recorded> (<source>)` from `runner.ai[runner.stage]`; earlier stages listed under it.
  - DOM through `h()`/`textContent` only; all requests through the shared `req`.
  - Test `http.rs` `hub_js_ai_hooks` (AC12, AC16): `hub.js` contains `aiGroup`, `agentsGroup`, `/api/settings/ai`, `/api/settings/ai/test`, `/api/settings/agents`, `Resolved model`, `AI profile`, the hub-only key warning text, and no `innerHTML`; `index.html` has `id="hub-ai"` and `id="hub-agents"`. `assets_are_csp_safe` and `token_stays_in_the_header` pass unchanged.
  - Manual look (Test stage) against `mockup.html`.
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http::tests::hub_js monitor::http::tests::assets`.

### Part 5: GitHub method B

- [x] **Step 16: method B env, token test and worktree env (R19, R21, R22; D6; AC21, AC22 core).** Test-first.
  - `crates/core/src/github.rs`:
    - `pub const PAT_ACCOUNT: &str = "github-pat"`; `pub fn pat_service(hub_id) -> String` = `dtech-aidlc-hub/<hub_id>`.
    - `pub fn method(root) -> String` (`config.json -> github.method`, default `A`).
    - `pub fn auth_env(hub, kc) -> Result<Vec<(String,String)>, String>`: A → `[]`; B → `GH_TOKEN`, `GH_CONFIG_DIR=<hub>/.dtech-aidlc/gh-b` (created empty), `GIT_CONFIG_COUNT=2`, `GIT_CONFIG_KEY_0/VALUE_0` (empty helper reset), `GIT_CONFIG_KEY_1/VALUE_1` (the spec D6 shell-function helper). No token → the spec D6 text.
    - `pub fn test_token(bin, env) -> Result<TokenInfo{login, expires_at: Option<String>}, String>`: `gh api user -i` (allowed pair `api user`); parses `github-authentication-token-expiration` case-insensitively (`YYYY-MM-DD HH:MM:SS UTC` → `YYYY-MM-DDTHH:MM:SSZ`); `login` from the JSON body after the blank line; `HTTP 401` → `token rejected (401)`.
    - `set_token(root, kc, s)`, `remove_token(root, kc)`, `set_method(root, m)`, `save_check(root, info)` → `Vec<hub::Change>` per D9 (`token` → `set`/`replaced`/`removed`; `method` `A` → `B` with ` account <login>` appended when `github.b.login` is known).
  - `crates/core/src/worktree.rs`: `ensure_clone` and `prepare` gain `env: &[(String, String)]`, applied to every `git` command they run (`Command::envs`). Existing unit tests pass `&[]`.
  - `crates/app/src/spawn.rs` `session_env`: `extra` also gets `github::auth_env(hub, kc)?`. `SessionEnv` gains `pub git: Vec<(String,String)>` (the `auth_env` part, for `prepare` and `gh` calls).
  - `crates/app/src/runner.rs` `try_start`: `worktree::prepare(…, &se.git)`.
  - `tests/fixtures/fake-gh.sh`: `api user -i` per spec D11 (token from `__DIR__/gh.token`, expiry from `__DIR__/gh.expiry`); every call also appends `GH_TOKEN-set:<yes|no> GH_CONFIG_DIR:<v>` to `__DIR__/gh.env.log`; `gh.log` format unchanged.
  - Tests:
    - `github.rs` unit `auth_env_a_and_b` (A empty; B without token → the D6 error; B with token → the six names, helper value exact), `test_token_headers` (expiry present → ISO; absent → `None`; wrong token → `token rejected (401)`), `token_changes_table`.
    - `tests/runner.rs` `method_b_env_and_helper` (AC21): config `github.method = "B"`, token `github_pat_TEST_SECRET_9876` in the fake keychain; one spawn → recorded env has `GH_TOKEN`, `GH_CONFIG_DIR=<hub>/.dtech-aidlc/gh-b`, `GIT_CONFIG_COUNT=2`; in a worktree, `git credential fill` with that env plus `GIT_TERMINAL_PROMPT=0` and input `protocol=https\nhost=github.com\n` prints `password=github_pat_TEST_SECRET_9876`.
    - `tests/runner.rs` `delegated_flow_under_b_leaks_nothing` (AC21, AC0): `delegated_flow_to_done`'s setup under B; at the end `holds(hub, b"TEST_SECRET")` is `None` (fake `calls/` live outside the hub) and `git config --list --show-origin` in each worktree and base clone has no `TEST_SECRET`.
    - `tests/runner.rs` `method_b_without_token_blocks`: B, no token → `blocked` before any git call, reason is the D6 text, `spawns == 0`.
  - Test: `cargo test --locked -p dtech-aidlc-core github:: worktree::`, `cargo test --locked -p dtech-aidlc --test runner method_b delegated_flow`.

- [x] **Step 17: method B CLI and routes (R19, R20, R22, R23; D6, D9, D10 GitHub rows; AC19, AC20, AC22, AC23).** Test-first.
  - `crates/app/src/monitor/http.rs`:
    - `gh_env(ctx, token)` → `Result<Vec<…>, Response>`: `child_env(base, token, &github::auth_env(hub, kc)?)`; under B without a token → 409 `no_token`. Used by `post_repos_check` (no gh call on 409) and the switch/logout handlers. `GET /api/settings/github` `a` part uses the machine env (method A view).
    - `GET /api/settings/github` → `{method, keychain, a: <github::status>, b: {set, last4, login, expires_at, expires_in_days, warn}}`; `expires_in_days` = floor((expires_at − now) / 1 day); `warn` = `expires_in_days <= 7`; unknown expiry → nulls and `warn: false`.
    - `PUT /api/settings/github` adds exactly `{"method":"A"|"B"}`, `{"token": s}` (≤ 4 KiB body), `{"remove_token": true}` → step 16 functions, `audited(h, "github", …)`.
    - `POST /api/settings/github/test` `{}` (saved token: `save_check` writes `github.b`) or `{"token": s}` (unsaved: not stored, result not stored) → `{login, expires_at}` or 502 `gh_failed`.
    - `allowed()`/`hub_api()` gain `["api","settings","github","test"]` → `POST`.
  - `crates/app/src/main.rs`: `github set-token` (stdin), `github remove-token`, `github method <A|B>`, audited; USAGE lines.
  - Tests:
    - `http.rs` `github_b_token_routes` (AC19, AC23): `{"method":"B"}`, `{"token":…}` → the fake keychain holds it under `dtech-aidlc-hub/<hub_id>` / `github-pat`; GET `b.last4 == "****9876"`; replace; `{"remove_token":true}` deletes; four audit lines (`method` A→B, `token` set, replaced, removed); none contains `TEST_SECRET`.
    - `http.rs` `github_b_expiry_warning` (AC20): `gh.expiry` = now+5 days → after `POST …/github/test {}`, GET `b.expires_in_days == 5`, `warn == true`; +30 days → `warn == false`; no expiry file → `expires_at == null`, `warn == false`.
    - `http.rs` `repos_check_uses_method_b` (AC22): last `gh.env.log` line is `GH_TOKEN-set:yes GH_CONFIG_DIR:<hub>/.dtech-aidlc/gh-b`; under B with no token → 409 `no_token`, and neither `gh.log` nor `gh.env.log` gained a line.
    - `http.rs` route guards for PUT github and POST github/test (401/403/421) and `board_routes_hub_vs_mode1` rows.
    - `crates/app/tests/serve.rs` `github_b_cli` (AC19): `github method B`, `github set-token` (stdin), `github remove-token` against the fake keychain; output and audit have no `TEST_SECRET`.
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http::tests::github_ monitor::http::tests::repos_check`, `cargo test --locked -p dtech-aidlc-app --test serve github_`.

- [x] **Step 18: board Settings → GitHub method B panel (R20; D8; AC20 layout).** `hub.js`:
  - `githubGroup`: an A/B method switch (PUT `{"method"}`); for B: password token field, **Test** (unsaved token), **Save**, **Replace**, **Remove**, login, expiry (`Expiry: unknown (GitHub sent no expiry)` when null), the warning when `warn`, and the checklist text `Contents RW, Pull requests RW, Metadata R, Checks R, Actions R`; `keychain: fake (test)` when active. A keeps the P2b accounts view.
  - Test `http.rs` `hub_js_github_b_hooks`: `hub.js` contains `/api/settings/github/test`, `remove_token`, `Pull requests RW`, `GitHub sent no expiry`; no `innerHTML`.
  - Manual look (Test stage).
  - Test: `cargo test --locked -p dtech-aidlc-app monitor::http::tests::hub_js`.

### Part 6: device-code sign-in

- [x] **Step 19: device-code Sign in for method A (R24; D7; AC24).** Test-first.
  - `crates/core/src/github.rs`: `pub struct DeviceLogin { pub child: Child, pub code: String, pub url: String, pub lines: Receiver<String> }`; `pub fn login_device(bin, env) -> Result<DeviceLogin, String>`: `allowed(["auth","login"])`, spawns `gh auth login --web --hostname github.com --git-protocol https --skip-ssh-key` with `process_group(0)`, stdin null, stdout and stderr piped into one reader thread each that send lines on a channel; waits up to 15 s for `one-time code:` and a code matching `^[A-Z0-9]{4}-[A-Z0-9]{4}$`; url = first `https://github.com/login/device` substring, else that constant; no code → kill, `wait()`, `Err("gh did not print a device code")`.
  - `crates/app/src/monitor/http.rs`:
    - `static LOGIN: Mutex<Option<Flow>>` with `Flow { child: Option<Child>, code, url, started: Instant, done: Option<Result<(), String>>, last_err: String, before: Value, audited: bool }`.
    - `#[cfg(not(test))] const LOGIN_TIMEOUT: Duration = 900 s`; `#[cfg(test)]` 3 s.
    - `POST /api/settings/github/login` `{}`: 409 `sign_in_running` (with the code) while a flow has no `done`; else `login_device` with the method-A env, store the flow, start one waiter thread that every second under the lock calls `try_wait` (records exit 0 → `Ok`, non-zero → `Err(last stderr line)`), and at `LOGIN_TIMEOUT` kills the group, `wait()`s and records `Err("timed out")`. Returns `{state:"waiting", code, url}`.
    - `GET` → `{state: idle|waiting|done|error, code, url, message}`; on the first GET after `done: Ok`, refresh `github::status` and audit `account` (`active(before)` → `active(after)`) once.
    - `DELETE` → kill, `wait()`, clear → `{state:"idle"}`.
    - `allowed()`/`hub_api()` gain `["api","settings","github","login"]` → `GET, POST, DELETE`.
  - `tests/fixtures/fake-gh.sh` (reviewer note d): `auth login --web …` prints the spec D11 code and URL lines to stderr, sleeps `gh.login.delay` (default 1), and on exit 0 writes `bob` to `__DIR__/gh.active`; `auth status` marks the account named in `__DIR__/gh.active` (default `alice`) as active. Existing tests never write `gh.active`, so their output is unchanged.
  - `hub.js` `githubGroup` A: **Sign in** button → POST; shows the code in large monospace, the link (`target=_blank rel=noopener`), **Cancel** (DELETE), polls GET every 2 s until `done`/`error`, then reloads the status.
  - Tests:
    - `github.rs` unit `login_device_parses_code` (fake gh → code `AB12-CD34`, url constant) and `login_device_no_code_kills` (a fake that prints nothing and sleeps → `Err` within ~15 s; the child is reaped). The 15 s wait is a `const` lowered under `#[cfg(test)]` to 2 s.
    - `http.rs` `github_device_login_flow` (AC24), one test so the shared `LOGIN` static is never used by two tests at once: POST → `waiting`, `AB12-CD34`, `https://github.com/login/device`; second POST → 409 `sign_in_running`; GET after the delay → `done` and exactly one `account` audit line `alice → bob`; reset fake, `gh.login.exit=1` → `error`; `gh.login.delay=10` → `error` with `timed out` after the 3 s test timeout; a fresh flow then DELETE → `idle`; after each case `pgrep -f <tmp>/fake-gh` finds nothing; no token → 401, `Origin: http://evil` → 403.
    - `hub_js_github_b_hooks` extended: `/api/settings/github/login`, `rel=noopener` or `noopener`.
  - Test: `cargo test --locked -p dtech-aidlc-core github::tests::login_device` and `cargo test --locked -p dtech-aidlc-app monitor::http::tests::github_device_login_flow`.

### Part 7: release

- [x] **Step 20: version 2.17.0 and docs (D0 step 16; AC25).**
  - `Cargo.toml` workspace version `2.17.0`; `cargo update --workspace` changes only the three workspace crate versions in `Cargo.lock` (check `git diff Cargo.lock`).
  - `CHANGELOG.md` 2.17.0: the seven P2b fixes (and that every hub intent now needs Affected repos at Design; a hub with no repos cannot pass Design); AI profiles (`machine`, `apikey`, `endpoint`), alias mapping and the env-name table, AI Test (one small request per model), the per-stage `ai` record; `dtech-aidlc-app ai …`; GitHub method B (fine-grained PAT, permissions, expiry warning, `GH_TOKEN` and the process-only helper, git ≥ 2.31); device-code Sign in; keychain backends (macOS `security`, Linux `secret-tool` from libsecret-tools, none → machine profile and method A only); `DTECH_AIDLC_FAKE_KEYCHAIN` test-only and ignored in release builds; `hub_id` in `config.json` (copying a hub shares its keychain items); the security limits (agents can read their own env; same-user processes can read keychain items).
  - `README.md`, `docs/cheatsheet.md`, `docs/runbook.md`: the same commands and limits; `set-key`/`set-token` read stdin (pipe the value; a TTY echoes it).
  - Test: the full Proof below, plus `cargo run -q -p dtech-aidlc -- --version` printing `dtech-aidlc 2.17.0`.

## Files touched

| File | Steps | Change |
|---|---|---|
| `crates/core/src/runner.rs` | 1 | `Ident`, `Run.ident`, `Run.ai`; round-trip test |
| `crates/app/src/runner.rs` | 1, 2, 3, 11, 12, 16 | `tick`/`apply` (no-slot moves, Await stage); `ps_field`, `ident`, `recover`; `guarded`; `try_start` with `session_env`, `resolve_model`, `ai` record, `prepare(env)`; `ai_test`, `Probe`, `classify`; tests |
| `crates/app/src/monitor/mod.rs` | 3 | `guarded` loop, `utf8_env` |
| `crates/app/src/spawn.rs` | 3, 10, 16 | `utf8_env`; module doc; `child_env` override; `SessionEnv`, `session_env`; `argv(Option<&str>)`; `probe_argv`; tests |
| `crates/core/src/task.rs` | 4 | `add_intent_with`, rollback; test |
| `crates/cli/src/main.rs` | 5 | `render_task` `none` for empty strings |
| `crates/core/src/github.rs` | 5, 16, 19 | `logout_changes`; `method`, `auth_env`, `test_token`, token/method changes; `login_device`; tests |
| `crates/app/src/main.rs` | 3, 5, 13, 17 | `utf8_env`; logout audit; `hub_ctx`; `ai …`; `github set-token|remove-token|method`; USAGE |
| `crates/core/src/intent.rs` | 6 | `hub_rules(root, st)`, `reset_from(root, …)`, `hub_brief` `task: null` |
| `crates/core/src/keychain.rs` (new) | 7 | seam and tests |
| `crates/core/src/ai.rs` (new) | 8, 9 | `ENV`, `validate`, `load`, `spawn_vars`, `resolve_model`, mutations; tests |
| `crates/core/src/config.rs` | 8 | validate `ai`/`github`/`hub_id`; `hub_id`; tests |
| `crates/core/src/lib.rs` | 7, 8 | `pub mod keychain; pub mod ai;` |
| `crates/core/src/worktree.rs` | 16 | `ensure_clone`/`prepare` `env` param |
| `crates/app/src/monitor/http.rs` | 5, 6, 7, 14, 15, 17, 18, 19 | logout audit; fixture repo and `write_art`; fake keychain in test ctx; AI, agents, GitHub B, test, login routes; `runner.ai`; `gh_env` per method; tests |
| `crates/app/src/monitor/assets/hub.js` | 15, 18, 19 | `aiGroup`, `agentsGroup`, runner AI line, method B panel, Sign in |
| `crates/app/src/monitor/assets/index.html` | 15 | `#hub-ai`, `#hub-agents` |
| `tests/fixtures/fake-claude.sh` | 11, 12 | `auth401`, `probe` |
| `tests/fixtures/fake-gh.sh` | 16, 19 | `api user -i`, `gh.env.log`, `auth login --web`, `gh.active` |
| `tests/runner.rs` | 1, 2, 6, 7, 11, 12, 16 | AC1, AC2, AC4, AC7, AC11–AC15, AC21; fake keychain env; `recover_spares_foreign_pid` replaced |
| `tests/hub.rs` | 5, 6 | `description: none`; split test, stale, Design report; fixture repo |
| `tests/policy.rs` | 6 | `hub_root` adds the fixture repo |
| `tests/common/mod.rs` | 6, 7 | `write_artifact` condition, `add_fixture_repo`; fake keychain env |
| `crates/app/tests/serve.rs` | 5, 6, 7, 13, 17 | logout audit key; fixture repo if needed; fake keychain in `app()`; `ai_cli_against_fakes`; `github_b_cli` |
| `Cargo.toml`, `Cargo.lock` | 20 | 2.17.0 |
| `README.md`, `CHANGELOG.md`, `docs/cheatsheet.md`, `docs/runbook.md` | 20 | AI profiles, method B, Sign in, keychain, limits |

Unchanged on purpose: `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/config.rs`, `tests/e2e.rs`, `tests/registry.rs`, `assets/agents/*`, `assets/commands/*`, `assets/templates/spec.md`, `crates/core/src/install.rs`, `crates/app/src/mcp/*`.

## Risks

What this change could break:
- **Secrets in the session env (spec critical risk, needs human sign-off).** Agents run with Bash and can read `ANTHROPIC_*` and `GH_TOKEN` from their own env; same-user processes can read a child's env. Mitigations here: hub-only key warning, fine-grained PAT checklist, deny rules unchanged, `ALLOW_ENV` unchanged (no inherited `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN`, `GIT_CONFIG_*`), and secret greps over the hub, logs, telemetry and audit in steps 11, 12, 13, 14, 16, 17.
- **Keychain ceiling (critical).** macOS items trust `/usr/bin/security`, so same-user processes can read them; Linux Secret Service is readable in the unlocked session. The secret is never in argv (stdin only). `valid_secret` refuses `"`, `\` and whitespace so the `security -i` line cannot be broken; such keys get a clear 400.
- **Fake keychain in production (regulated).** `DTECH_AIDLC_FAKE_KEYCHAIN` stores plain files. It is honoured only in debug builds (reviewer note f) and shown as `keychain: fake (test)`. Consequence: `cargo test --release` would use the real keychain in spawned binaries. Proof never runs release tests; documented.
- **Test hermeticity.** On macOS a test that forgets the fake var would reach the real keychain. Step 7 adds the var to every test base env before any keychain call exists, and the Proof greps that tests never name `security`/`secret-tool`.
- **Runner loop (step 1).** Moving `Await`/`Queue`/`Done` into the first loop changes the order of state writes in a tick. `Await` updates `run.stage`, which changes how the next `try_start` counts `spawns` only after a gate wait (a new stage starts at 1, as before for an advance). `delegated_flow_to_done` and the P2b decide table guard the rest.
- **Process control (step 2).** `ps -o lstart=` format is locale-dependent; `LC_ALL=C` fixes it. A P2b `running` entry (no `ident`) is now only blocked, never killed: its session keeps running until it ends on its own. Safer than a wrong kill; noted in CHANGELOG.
- **Panic guard (step 3).** `catch_unwind` with `AssertUnwindSafe` may leave `Runner` maps (`children`, `moved`) mid-update after a panic. The next tick re-reads `runner.json`; worst case a child without an entry is treated as exited (`-1`), which P2b already handles.
- **Affected repos for every hub intent (step 6).** Existing plain hub intents need the section at their next Design report; a hub with no repos cannot pass Design (accepted, reviewer note g). Many hub test fixtures change (list below).
- **Worktree env (step 16).** `prepare`/`ensure_clone` gain a parameter; all callers updated in the same step. `GIT_CONFIG_COUNT` needs git ≥ 2.31; older git ignores it and pushes fail with the git error.
- **Device-code flow (step 19).** A `static` flow in `http.rs`: tests that touch it are one test function. A serve crash mid-flow leaves `gh` running until the code expires (ponytail note, spec D7).
- **Unverified external behaviour.** Claude CLI `--output-format json`/`--max-turns`/`is_error` and error texts; `gh auth login --web` non-TTY output and flags; `gh api user -i` header output. Failures show as a Test `error`, a 502, or a blocked stage with the log tail.

Riskiest step: **step 11** (the runner spawns with secrets in env, resolves the model, and must block before any git call or spawn on every profile problem). It is test-first with the fake claude recording the exact env. Second: **step 16** (method B touches every git command in worktrees and must leave no token in any file). Third: **step 2** (process signals on restart).

Changed P2a/P2b test expectations (D1; every edit to an existing test):
- `tests/common/mod.rs` `write_artifact`: appends Affected repos when `hub_mode(root)` or the state has `repos` (was: only `repos`). Reason: R7.
- `tests/common/mod.rs` new `add_fixture_repo`; called in `tests/hub.rs` `hub_with_design`, `tests/policy.rs` `hub_root`, `http.rs` tests `fixture_hub` (empty `names`) and `intent_at`, and any `tests/runner.rs`/`serve.rs` hub fixture reaching a Design report. Reason: R7 needs a known repo.
- `http.rs` test `write_art`: same condition as `write_artifact`. Reason: R7.
- `tests/hub.rs` `mode1_and_plain_next_unchanged` → `mode1_next_unchanged` + `plain_hub_design_brief_has_affected_repos`. Reason: R7 changes the plain hub brief.
- `tests/hub.rs` `back_marks_design_stale`: plain hub intent asserts `stale == true`. Reason: R7.
- `tests/hub.rs` `task_text_output`: adds the `description: none` assertion. Reason: R6.
- `http.rs` `github_settings_routes`: bob-logout audit key `account` → `account.logout`. Reason: R6.
- `crates/app/tests/serve.rs` `github_cli_against_fake`: logout audit key `account.logout`, no `account` line. Reason: R6.
- `tests/runner.rs` `recover_spares_foreign_pid` → `recover_needs_exact_ident`. Reason: R2 removes the substring match it tested.
- `crates/app/src/spawn.rs` `argv_shape`: `Some("opus")`/`None` arguments. Reason: `argv` takes `Option<&str>` (D4).
- `crates/core/src/worktree.rs` unit tests: extra `&[]` argument. Reason: `prepare(env)` (D0 step 11).
- `http.rs` `board_routes_hub_vs_mode1`, `gate_status_table`: added rows for the new routes.
- Safety-only: `DTECH_AIDLC_FAKE_KEYCHAIN` in `http.rs` `Ctx.base_env`, `tests/runner.rs` `base_env`/`flow_env`, `tests/common/mod.rs` spawn helpers, `serve.rs` `app()`. Reason: R0.
- `tests/runner.rs` `design_skipped_blocks_build`: unchanged (a skipped Design has no frozen repos).
- (Build, step 7) Safety-only: `DTECH_AIDLC_FAKE_KEYCHAIN` also in `tests/hub.rs` `Server::start` (it spawns `dtech-aidlc monitor --hub`, which runs the runner). `http.rs` `fixture_gh` now extends the fixture `base_env` instead of replacing it, so the fake var stays. Reason: R0.
- (Build, step 16) `crates/core/src/intent.rs` unit test calling `worktree::prepare` and `http.rs` `intent_rows_and_build_revision` pass the extra `&[]` env. Reason: `prepare(env)`.
- (Build, step 17) `http.rs` `github_settings_routes`: the accounts are read from `v["a"]["accounts"]` (was `v["accounts"]`). Reason: `GET /api/settings/github` now returns `{method, keychain, a, b}` (D10); `hub.js` `githubGroup` reads `st.a` in the same step.
- (Build, step 18) `http.rs` `token_stays_in_the_header`: hub.js may also hold the exact line `const PAT_FIELD = 'token';` (the GitHub PAT's JSON field in `PUT`/`POST /api/settings/github…`, D10). Reason: R20 needs hub.js to send `{"token": …}`; every other hub.js line still must not name `token`, and UI texts say "PAT".
- (Build, step 6) `tests/common/mod.rs` `add_fixture_repo` writes `{"name":"app","github":"acme/app","description":"App"}`. Reason: `repos::add_hub` refuses a repo without `description`.
- (Build, step 6) `tests/hub.rs` `two_hubs` calls `add_fixture_repo` on both hubs (used by `cli_and_board_decisions_are_equivalent`, which passes Design on plain hub intents). Reason: R7.
- (Build, step 6) `http.rs` tests: `fixture_hub` and `intent_at` are unchanged; instead `write_art` adds the fixture repo when it writes a Design table in a hub with no repos (`intent_rows_and_build_revision` calls `pass` directly, not `intent_at`). Reason: R7.
- (Build, step 6) `http.rs` `intent_rows_and_build_revision`: after Design it creates a `file://` remote `acme/app`, runs `worktree::prepare` for the frozen repo, and writes `feature.txt` in that worktree instead of the hub root. Reason: R7 makes the plain hub intent's Build evidence come from frozen worktrees.
- (Build, step 6) `crates/core/src/intent.rs` unit tests: `set_gates` also writes a `repos.json` with `app`, and `write_artifact` appends the Affected repos table at Design in hub mode (`gate_codes_table`, `gate_history_fields`). Reason: R7.

Deviations from the spec wording, for acceptance with this plan:
- `session_env` stays in `spawn.rs`; the module doc is changed instead of moving it (reviewer note a). Reason: `http.rs` needs it on every platform and `runner.rs` is `#[cfg(unix)]`.
- `reset_from` gains `root` (reviewer note b).
- AC1 also compares the inode of `runner.json`, since `write_atomic` renames and mtime can be coarse.
- Build order follows the coordinator's grouping (fixes, keychain + AI core, spawn/runner, AI CLI/routes/UI, then GitHub B, device code, release) instead of spec D0's order: `github.rs`/`worktree.rs` method B work moves from D0 step 11 to step 16, after the AI board. `session_env` gets `github::auth_env` in step 16. No behaviour differs at the end.
- `ai.active` validation message is `ai.active names no profile: AI profile <p> does not exist`, so the AC14 block reason names the profile.
- `SessionEnv` gains a `git` field (the `auth_env` vars) for `prepare` and `gh` calls.
- `LOGIN_TIMEOUT` and the 15 s device-code wait are lowered under `#[cfg(test)]` (spec: "a test constant").
- Fake gh writes `gh.active` on a successful login so the AC24 audit has a real `old → new` (reviewer note d).

Rejected options:
- **Moving `session_env` into `runner.rs`.** `runner.rs` is unix-only and the HTTP routes need the builder everywhere; a doc fix is the smaller diff.
- **A trait for the keychain.** Three backends and a fake fit one enum (spec D2).
- **A keychain crate (`keyring`, `security-framework`).** No new dependency; `security -i` and `secret-tool` over stdin keep the secret out of argv.
- **Comparing argv0 with the configured claude path on recover** (S2 literal). Script launchers show the interpreter first, so it can never match; spec D0 step 2 chose recorded identity.
- **The runner writing `state.json` for the `ai` record.** P2b D1: only `runner.json`.
- **A direct HTTP call for AI Test.** It would not use the runner's env and would need a TLS client; the probe runs the same `claude` binary with the same env.
- **A git credential helper file or `.git/config` entry for method B.** It would put the token or a path to it on disk; the `GIT_CONFIG_*` env helper lives only in the process.
- **One `static` login flow per test.** The static is process-wide; one sequential test is simpler than adding injection for a single flow.

## Proof

Per step: the narrow command named in the step, then the commit gate.

- Commit gate (every step), from the repo root:
  - `cargo test --workspace --locked`
  - `cargo clippy --workspace --locked --all-targets -- -D warnings`
- Step-specific checks:
  - Step 3: `grep -n 'guarded("tick"' crates/app/src/monitor/mod.rs` matches; `grep -rn 'std::env::vars()' crates/app/src` prints nothing.
  - Steps 7 onward: `grep -rn 'Command::new("claude")\|Command::new("gh")\|"secret-tool"\|"/usr/bin/security"' tests crates/*/tests` prints nothing (AC0).
  - Step 8 onward (AC11 name table): a script that, for each `crates/*/src/**/*.rs`, drops everything from the line `#[cfg(test)]` that opens `mod tests` to the end, then greps `"ANTHROPIC_`: the only file with hits is `crates/core/src/ai.rs`. For example: `for f in $(git ls-files 'crates/*/src/*.rs' 'crates/*/src/**/*.rs'); do awk '/^#\[cfg\(test\)\]/{exit} {print FILENAME": "$0}' "$f" | grep '"ANTHROPIC_'; done` prints only `crates/core/src/ai.rs` lines.
  - Steps 11 to 17: every secret test ends with `holds(<hub>, b"SECRET")` (or the http.rs equivalent over the temp hub) returning `None`.
  - Step 20: `grep -n '^version = "2.17.0"' Cargo.toml` and `grep -n "2.17.0" CHANGELOG.md` match; `cargo run -q -p dtech-aidlc -- --version` prints `dtech-aidlc 2.17.0`.
- Final gate (AC25), on the step 20 commit:
  - `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings` exit 0.
  - `git diff c351058 -- Cargo.lock` shows only the three workspace version lines (no package added).
  - `git diff c351058 -- tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs tests/registry.rs assets/agents assets/commands assets/templates/spec.md crates/core/src/install.rs` is empty.
  - `git diff c351058 -- tests/hub.rs tests/policy.rs tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs crates/app/src/monitor/http.rs` shows, in existing tests, only the edits in "Changed P2a/P2b test expectations".
- Real home untouched (AC0). The Test stage runs this before and after `cargo test --workspace --locked`, with no other dtech-aidlc process using the real home; the outputs must be identical:
  - macOS: `test -e ~/.dtech-aidlc && stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token 2>/dev/null || echo absent`
  - Linux: the same with `stat -c %Y`.
  - `grep -n "DTECH_AIDLC_FAKE_KEYCHAIN" tests/runner.rs tests/common/mod.rs crates/app/tests/serve.rs crates/app/src/monitor/http.rs` shows every base env sets it.
- Manual (Test stage): Settings → AI (profiles, dialog, alias table, env preview, warnings), Settings → Agents (Resolved model), Settings → GitHub (method switch, B panel, Sign in code and Cancel), and the intent runner AI line, against `mockup.html`, with a temp `DTECH_AIDLC_HOME`, `DTECH_AIDLC_CLAUDE=<fake>`, `DTECH_AIDLC_GH=<fake>`, `DTECH_AIDLC_FAKE_KEYCHAIN=<tmp>` and `dtech-aidlc-app serve --hub <name>` (debug build).

## Build deviations

- Step 6: fixture changes found by running the suite are added to "Changed P2a/P2b test expectations" (entries marked "(Build, step 6)"). `add_fixture_repo` includes a `description`. The http.rs fixture repo is added by `write_art`, not by `fixture_hub`/`intent_at`.
- Step 7: `Keychain::Mac` and `Keychain::Linux` carry the env their tool runs with (`Mac(Env)`, `Linux(Env)`, only `PATH`, `HOME`, `USER`, `DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR`), since spec D2 says each call gets only those names from the passed env and the methods take no env. `Fake` and `Missing` are as in the spec.
- Step 12 (reviewer note 2): `ai_test` takes an extra `tools: &Tools` (the claude binary). The probe env is `session_env(…, Some(profile)).vars` without `DTECH_AIDLC_ROOT` (a probe needs no hub root); `ai_test_probes` compares against exactly that. The 90 s timeout gives status `error`, detail `timed out after 90 s`.
- Step 13: `ai::status(root, kc)` in core builds the masked status for both the CLI (`ai status`) and the board (`GET /api/settings/ai`), one function for both. A profile whose key cannot be read gets `key: null` and `key_error`.
- Step 14: `GET /api/settings/agents` returns `{profile, agents: [{stage, agent, model, source, resolved, resolved_source}]}`. `POST /api/settings/ai/test` failures are 409 `{"error":"ai_test_blocked","message":<runner block text>}`. Every body is already capped at 4 KiB by `MAX_BODY`.
- Step 16: `github::save_check` returns `Result<(), Error>` (D9 has no audit row for a Test). `github::token(root, kc)` reads the stored PAT (shared by `auth_env` and the routes). In `worktree::prepare`, `env` goes to clone, fetch, `rev-parse` and `worktree add`; the `symbolic-ref` default-branch read is local and keeps the plain `git`.
- Step 17 (reviewer notes 1, 2): `gh_env` builds `child_env(base, token, github::auth_env(hub, kc))` directly, not `session_env`, so an AI key problem never blocks Check access; any `auth_env` error under B is 409 `no_token` with the message. A separate `machine_env` (method A, the old `gh_env`) is used by `GET` `a`, switch and sign out (and step 19's Sign in). `POST /api/settings/github/test` builds the B env of the tested token with `github::b_env(hub, pat)`, whatever the active method. `github::expires_in_days` does the date math (no new dependency).
- Step 19 (reviewer note 3): `LOGIN_TIMEOUT` is `const LOGIN_TIMEOUT: Duration = if cfg!(test) { 3 s } else { 900 s }` and the device-code wait is `const DEVICE_WAIT = if cfg!(test) { 2 s } else { 15 s }`, so no top-level `#[cfg(test)]` item ends the AC11 awk early. The flow carries a generation number so a waiter never touches a newer flow. `github::stop_login` (kill the group, reap) is shared by `login_device`, the waiter and `DELETE`. DELETE needs our single Origin like PUT and POST. `Flow` has no `login` field (D7 names one): the code, URL and `before` status are what GET needs.
- After step 20: one extra commit fixes `recover_needs_exact_ident` cleanup to kill the foreign process group, not only `sh` (its `sleep 30` child was left running for up to 30 s after the suite).


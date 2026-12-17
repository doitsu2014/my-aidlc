# Spec: v3 P2c: P2b fixes, AI profiles (Settings -> AI), GitHub PAT in keychain + device-code UI

Source: `intent.md` (approved), plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` ("AI endpoint, key và model cho `claude -p`", "GitHub auth quản lý trên hub", "Repo do AI chọn", "Settings"), `architecture.html`, `mockup.html` (Settings -> AI dialog, Settings -> Agents "Resolved model"). Parent: P2b spec, plan "Build deviations" and test-report "Known non-blocking review nits" (`.dtech-aidlc/intents/v3-p2b-runner-spawns-claude-p-worktrees/`).

Target version **2.17.0**, branch `feat/v3-p2b-runner` (or a branch from it). P2a/P2b conventions are kept: route check order 405 -> Host **421** -> Origin 403 -> 404 -> token 401 -> 415 -> 400/413 -> handler; one core function per action shared by CLI and board; writes through `util::write_atomic`; audit through `hub::audit`. The runner still never writes `state.json` (P2b D1). The CLI may still decide `delegated` stages (P2a decision). P2d (two-layer extensions, `/board/extensions`, Expand wizard) is out of scope, as are Bedrock/Vertex kinds, GitHub App/GHES and live PR/CI status.

## Requirements

S1..S25 are the intent's success signals; S0 is its preamble (test hygiene).

| ID | Requirement (detail in the named D section) | Traces to |
|---|---|---|
| R0 | Tests use only temp dirs, `DTECH_AIDLC_HOME`, fake claude, fake gh and the fake keychain; no real keychain, network, home, `claude` or `gh`; no test secret left in hub files, logs, telemetry or audit. | S0 |
| R1 | `awaiting_approval` is stable across ticks with a stale `run.stage`; `runner.json` written once (D0 step 1). | fix 1, S1 |
| R2 | `recover()` signals only on an exact recorded spawn identity match (D0 step 2). | fix 2, S2 |
| R3 | A panicking tick is caught; non-UTF-8 env vars are skipped (D0 step 3). | fix 3, S3 |
| R4 | No-spawn moves (`awaiting_approval`, `done`) never wait for a `max_parallel` slot. | fix 4, S4 |
| R5 | `task::add_intent` is all-or-nothing. | fix 5, S5 |
| R6 | `description: none`; logout audit names the logged-out account under `account.logout`. | fix 6, S6 |
| R7 | Affected-repos rules apply to every intent in a hub (D0 step 6, D1). | fix 7, S7 |
| R8 | `config.json -> ai` profiles (`machine`/`apikey`/`endpoint`), no secret; absent = `machine` (D3). | O, S8 |
| R9 | AI config validation (D3). | S9 |
| R10 | AI keys only in the OS keychain seam, masked to last 4 (D2, D3). | O, S10 |
| R11 | Spawn env = allowlist + profile vars + method-B vars, names in one table; nothing inherited from `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN` (D3, D4). | O, S11 |
| R12 | Per-stage record of profile + concrete model; `inherit` -> `default_model`; shown on the board (D3, D4, D8). | S12 |
| R13 | A running stage keeps its profile and env (D4). | S13 |
| R14 | Profile/key/keychain problems block before spawn; auth failures are not respawned (D4). | S14 |
| R15 | AI Test through the runner's env builder; the only AI network path (D5). | S15 |
| R16 | Settings -> AI and Settings -> Agents "Resolved model" (D8). | S16 |
| R17 | `dtech-aidlc-app ai status|use|set-key|remove-key|test` with `--json` (D9). | S17 |
| R18 | One audit line per AI change, no secret; bearer + Origin on writes (D9, D10). | S18 |
| R19 | `github.method` A/B; PAT only in the keychain seam, masked (D6). | S19 |
| R20 | GitHub B panel: Test/Save/Replace/Remove, checklist, expiry and 7-day warning (D6, D8). | S20 |
| R21 | B: `GH_TOKEN` + process-only git credential helper; token in no file (D6). | S21 |
| R22 | Check access and all hub `gh` calls use the active method; B never falls back to the machine login (D6). | S22 |
| R23 | GitHub auth changes audited without token (D9). | S23 |
| R24 | Board device-code Sign in for method A, one flow, timeout, cancel, cleanup (D7). | S24 |
| R25 | Tests and clippy pass; no new crate; P1/P2a/P2b unchanged apart from R1..R7. | S25 |

## Design

### D0. Files, in Build order (fixes first; one reviewable commit per step)

| Step | File | Change |
|---|---|---|
| 1 | `crates/app/src/runner.rs` `tick`, `apply` | R1/R4. In the first loop, every non-`running` entry that `decide` maps to `Done`, `Await` (from `queued`) or `Queue` (from `awaiting_approval`) is applied there, with no slot needed. The second loop only spawns. `apply(Await)` (only Await) sets `r.stage = intent::current(st)`; when that changes the stage it also resets `spawns = 0` and `retries = 0`. The next tick then sees `awaiting_approval` with `moved = false` and stays (`runner::update` skips the unchanged write), which ends the flap. `Queue` keeps the old `run.stage`, because `try_start` uses `run.stage == stage` to tell a repeat from an advance (`spawns`, `retries`, `<stage>-<n>.log`); `delegated_flow_to_done`'s `spawns == 1, retries == 0` assertions stay as they are. |
| 1 | `crates/core/src/runner.rs` `Run` | Adds `ident: Option<Ident{start: String, argv0: String}>` and `ai: Map<stage, {profile, model, model_source, at}>` (D4). Both are optional in `from_json`, so P2b files still load. |
| 2 | `crates/app/src/runner.rs` `try_start`, `recover`, new `fn ident(pid) -> Option<Ident>` | R2. `ident` runs `ps` with `LC_ALL=C`, once, right after `spawn()` returns (exec has happened by then), as three separate calls so no output needs splitting: `ps -o pgid= -p <pid>`, `ps -o lstart= -p <pid>` (stored trimmed; it contains spaces) and `ps -o command= -p <pid>` (first whitespace token stored as argv0). It requires pgid = pid. `recover` reads the same three fields the same way. It runs `kill_group` only when pgid = pid, `lstart` is byte-equal and argv0 is byte-equal to the recorded values. On a mismatch, a missing pid or no `ident` (P2b entries), it does not signal. In every case the entry becomes `blocked` with the P2b restart reason. The substring match is removed. **Deliberate deviation from S2's literal wording** ("argv0 equals the configured claude path"): for a script binary (npm `claude`, the sh fake) `ps` shows the interpreter (`node`, `/bin/sh`) first, so the configured path can never match; the recorded argv0 is compared with the current one instead, together with start time and pgid. |
| 3 | `crates/app/src/runner.rs` new `pub fn guarded(what, f) -> Option<T>`; `monitor/mod.rs` `start_runner`; new `spawn::utf8_env(iter: impl Iterator<Item=(OsString,OsString)>) -> Vec<(String,String)>` | R3. The loop body becomes `guarded("tick", \|\| r.tick(now))`. It uses `catch_unwind(AssertUnwindSafe)` and prints `runner: tick panicked: <msg>`. `recover` is guarded too. `utf8_env` replaces `std::env::vars()` at `monitor/mod.rs:36` and `main.rs:103`, and drops pairs that are not UTF-8. |
| 4 | `crates/core/src/task.rs` `add_intent` | R5. The order becomes `start_in_task`, then `enqueue`, then write the task. If `enqueue` or the task write fails, `remove_dir_all(intent_dir)` (this removes `runner.json` too) and return the error. The body moves to `fn add_intent_with(…, enqueue: fn(&Path,&str,i64)->Result<Run,String>)`, so a unit test can inject a failure. The `intent.started` telemetry event of a rolled-back intent stays (known limit, ponytail note). |
| 5 | `crates/cli/src/main.rs` `render_task`; `crates/core/src/github.rs` new `logout_changes(before: &Value, after: &Value, login) -> Vec<Change>`; `crates/app/src/main.rs` `github_cmd`; `monitor/http.rs` `put_github` | R6. An empty string prints `none`. A logout gives `("account.logout", login, null)`, plus `("account", old_active, new_active)` only when the active login changed (read from `status` after the call). The CLI and board share this function. |
| 6 | `crates/core/src/intent.rs` | R7. `is_task_intent(st)` becomes `hub_rules(root, st) = st.get("repos").is_some() \|\| config::hub_mode(root).unwrap_or(false)` at all four call sites (`brief`, `report`, `gate_inner`/`agent_review` freeze, `reset_from` stale). `hub_brief` sets `task: null` when the state has no `task`. No state key is added at `start`, so `start_under_task` (plain state has no `repos`) still holds. `repos::affected` is unchanged: in a hub with no repos, an empty table fails with `spec.md: Affected repos: at least one repo`, and any row fails with `spec.md: Affected repos: unknown repo <name>`. |
| 7 | `crates/core/src/keychain.rs` (new) | D2. |
| 8 | `crates/core/src/config.rs`, `crates/core/src/ai.rs` (new) | D3. `config::validate` gains `ai`, `github` and `hub_id`. `config::hub_id(root, create: bool)` returns 16 hex characters from `util::os_random`, written to `config.json` the first time a secret is stored. |
| 9 | `crates/app/src/spawn.rs` | `child_env`: when an `extra` name is also in the base, the base copy is dropped. New `pub fn session_env(hub, home, base, kc, profile: Option<&str>) -> Result<SessionEnv{vars, profile}, String>` (`None` = the active profile; AI Test passes its profile) combines allowlist + `DTECH_AIDLC_ROOT` + `ai::spawn_vars` + `github::auth_env`. It is the **only** env builder, used by the runner, AI Test, Check access and the GitHub routes. |
| 10 | `crates/app/src/runner.rs` `try_start` | D4: calls `session_env` **before** `worktree::prepare` (today ~line 229), so a missing key or method-B token blocks with the R14 message, not a git error; records `ai[stage]`; passes the resolved `--model`. |
| 11 | `crates/core/src/github.rs`, `crates/core/src/worktree.rs` | D6 (method B env, `test_token`, `auth_env`) and D7 (`login_device`). `ALLOWED` is unchanged: `api user` and `auth login` are already allowed. `worktree::prepare` and `ensure_clone` gain `env: &[(String,String)]` (the `auth_env` vars, set on each `git` command), so private clones and fetches work under B. |
| 12 | `crates/app/src/main.rs` | `dtech-aidlc-app ai …`, and `github set-token|remove-token|method <A\|B>` (D9). |
| 13 | `crates/app/src/monitor/http.rs` | Routes (D10). |
| 14 | `crates/app/src/monitor/assets/hub.js`, `index.html` | `aiGroup`, `agentsGroup`, the `githubGroup` B panel and Sign in, and the runner panel AI line (D8). New hidden containers `hub-ai` and `hub-agents`. DOM through `h()`/`textContent` only. |
| 15 | `tests/fixtures/fake-claude.sh`, `fake-gh.sh` | Fake modes (D11). |
| 16 | `Cargo.toml`, README, CHANGELOG | Version 2.17.0. Document AI profiles, method B, `DTECH_AIDLC_FAKE_KEYCHAIN` (test-only), Linux `secret-tool`, and that every hub intent gets Affected repos. |

### D1. P2a/P2b test expectations changed by R6 and R7 (S6, S7, open question 5)

Build records every changed expectation, with its reason, in `plan.md` deviations. Known set:

- `tests/common/mod.rs` `write_artifact`: append the Affected repos table when `config::hub_mode(root)` is true or the state has `repos`. Before, only `repos` counted.
- One fixture repo, `{"name":"app","github":"acme/app"}`, is written by a new `tests/common/mod.rs` `add_fixture_repo(root)` in hub fixtures that report Design with a plain `intent::start`:
  - `tests/hub.rs` `hub_with_design`;
  - `tests/policy.rs` `hub_root`;
  - `crates/app/src/monitor/http.rs` tests `fixture_hub` (when `names` is empty) and `intent_at`. Its `write_art` gets the same condition as `write_artifact`;
  - any `crates/app/tests/serve.rs` or `tests/runner.rs` hub fixture that reaches Design report.
- `tests/hub.rs` `mode1_and_plain_next_unchanged` is split into two tests:
  - `mode1_next_unchanged`, which asserts as before;
  - `plain_hub_design_brief_has_affected_repos`, which asserts the heading, the template and `task: null`.
- `tests/hub.rs` `back_marks_design_stale`: the plain hub intent now asserts `stale == true`.
- `tests/runner.rs` `design_skipped_blocks_build` is unchanged. A skipped Design still has no frozen repos.
- New: `tests/runner.rs` `plain_hub_intent_reaches_build`.
- R6: `crates/app/src/monitor/http.rs` `github_settings_routes` (~line 2499) asserts every audit line has key `account`; after the bob logout the second line becomes `account.logout`. `crates/app/tests/serve.rs` `github_cli_against_fake` (~lines 256-280) asserts the logout is audited once; its key assertion (if any) changes the same way.
- R0: every test base env gains `DTECH_AIDLC_FAKE_KEYCHAIN=<tmp>/keychain` (`http.rs` test `Ctx.base_env`, `tests/runner.rs` `flow_env`, the binary-spawning helpers in `tests/common/mod.rs` and `crates/app/tests/serve.rs`). Safety-only edit, like P2b's env guard.

### D2. Keychain seam (`crates/core/src/keychain.rs`, open question 2)

```rust
pub enum Keychain { Mac, Linux, Fake(PathBuf), Missing(String) }
impl Keychain {
    pub fn from_env(env: &[(String, String)]) -> Keychain; // DTECH_AIDLC_FAKE_KEYCHAIN=<dir> -> Fake; macOS -> Mac; Linux with secret-tool on PATH -> Linux; else Missing
    pub fn get(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    pub fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String>;
    pub fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}
pub fn valid_secret(s: &str) -> bool; // 8..=512 chars, ASCII graphic, no '"' or '\\'
pub fn last4(s: &str) -> String;      // "****" + last 4
```

There are three backends plus a fake, so an enum and no trait. There is no new dependency. Every call runs with a 10 s limit and no inherited stdio.

| Backend | set | get | delete |
|---|---|---|---|
| Mac | `/usr/bin/security -i`; the secret goes **on stdin** as `add-generic-password -U -a "<acct>" -s "<svc>" -w "<secret>"\n`, never in argv | `security find-generic-password -a <acct> -s <svc> -w` (stdout); exit 44 = `None` | `security delete-generic-password -a <acct> -s <svc>`; not found is ok |
| Linux | `secret-tool store --label "dtech-aidlc <svc>" service <svc> account <acct>`; the secret on stdin with **no** trailing newline | `secret-tool lookup service <svc> account <acct>`; exit 1 with empty output = `None` | `secret-tool clear service <svc> account <acct>` |
| Fake | file `<dir>/<hex(svc + "\n" + acct)>`, mode 0600 | read file | remove file |
| Missing | `Err` | `Err` | `Err` |

- **Missing message:** `no OS keychain: install secret-tool (libsecret-tools) with a running Secret Service, or use the machine AI profile and GitHub method A`. HTTP 503 `keychain_unavailable`. A stage that needs a secret is blocked (R14). `machine` and method A work without a keychain.
- **Accounts:** AI keys use service `dtech-aidlc-hub/<hub-id>/ai/<profile>`, account `dtech-aidlc`. The GitHub PAT uses service `dtech-aidlc-hub/<hub-id>`, account `github-pat`.
- **Ceiling** (ponytail note, Risks):
  - The macOS item's ACL trusts `/usr/bin/security`, so any process of the same user can read it with `security find-generic-password -w`.
  - On Linux, any process in the unlocked session can read it.
  - The secret is in argv nowhere. It is briefly in a pipe and in the spawned session's env (D4).
- **Test isolation:** on macOS `from_env` returns `Mac` unless the fake var is set, so **every** test base env sets `DTECH_AIDLC_FAKE_KEYCHAIN` (D1 list). A unit test asserts that `from_env` with it set is `Fake`. `grep -rn '"security"\|"secret-tool"' tests crates/*/tests` prints nothing.
- **Forcing Missing in tests:** `DTECH_AIDLC_FAKE_KEYCHAIN=missing` (literal) gives `Missing("no OS keychain: …")`, so AC10/AC14 can test that path through spawned binaries too.
- **Release guard:** the fake var is honoured only when `cfg!(debug_assertions)` is true (test and dev builds). Release builds ignore it and use the OS keychain.

### D3. AI profiles (`crates/core/src/ai.rs`, R8..R10)

```json
{"ai": {"active": "corp",
  "profiles": {"machine": {"kind": "machine"},
    "corp": {"kind": "endpoint", "base_url": "https://gw.example/anthropic", "auth": "bearer",
             "models": {"opus": "claude-opus-5-5", "sonnet": "anthropic.claude-sonnet-5-5"}, "default_model": "sonnet"}}}}
```

**Validation** (`config::validate`, field-named 400s). Each rule:

- `active` is a key of `profiles`.
- A profile name matches `[a-z0-9][a-z0-9-]{0,39}`.
- `kind` is one of `machine`, `apikey` or `endpoint`.
- `endpoint` requires `base_url` and `auth` (`bearer` or `apikey`). `base_url` and `auth` are refused on other kinds.
- `base_url` starts with `https://`, or with `http://localhost` or `http://127.0.0.1`, each followed by end, `:` or `/`. At most 2048 characters and no whitespace.
- `models` keys are only `opus`, `sonnet`, `haiku` or `fable`.
- A model id matches `[A-Za-z0-9._:/@-]{1,128}`, which allows gateway names and ARNs.
- `default_model` is one of those aliases or a model id.
- Unknown profile keys are refused, so no field can hold a secret.
- A missing `ai` resolves to `{"active":"machine","profiles":{"machine":{"kind":"machine"}}}`.

**One env-name table** (`ai::ENV`), checked against Claude Code docs `code.claude.com/docs/en/model-config` and `llm-gateway-connect` on 2026-12-17. `ANTHROPIC_DEFAULT_FABLE_MODEL` is documented there, so `fable` is included.

| Key | Variable |
|---|---|
| api key (`apikey` kind; `endpoint` + `auth: apikey`) | `ANTHROPIC_API_KEY` |
| bearer (`endpoint` + `auth: bearer`) | `ANTHROPIC_AUTH_TOKEN` |
| base url | `ANTHROPIC_BASE_URL` |
| opus / sonnet / haiku / fable | `ANTHROPIC_DEFAULT_OPUS_MODEL` / `_SONNET_` / `_HAIKU_` / `_FABLE_MODEL` |

**Functions:**

- `ai::load(root) -> Result<Ai, String>`.
- `ai::spawn_vars(root, kc, profile_name) -> Result<Vec<(String,String)>, String>`. The keychain is read only for `apikey` and `endpoint`. Error texts:
  - `AI profile <p>: no key set; set it in Settings -> AI or dtech-aidlc-app ai set-key <p>`;
  - `AI profile <p>: keychain error: <e>`;
  - `AI profile <p> does not exist`.
- `ai::resolve_model(profile, agent_model) -> (arg: Option<String>, recorded: String, source)`:

| Agent model | `--model` arg | Recorded model | `model_source` |
|---|---|---|---|
| `inherit`, with `default_model` | `default_model` | the mapped id if `default_model` is a mapped alias, else `default_model` | `default_model` |
| `inherit`, no `default_model` | none | `inherit` | `inherit` |
| alias | the alias | the mapped id, or the alias | `mapped` or `alias` (alias = Claude Code's own default; the real id is unknown) |
| full id | the id | the id | `id` |

- `ai::set_key`, `remove_key`, `set_active`, `upsert_profile`, `delete_profile` return `Vec<hub::Change>` for audit (D9).
- `delete_profile` refuses the active profile (409 `profile_active`) and deletes its keychain item.
- **No network on save.**

### D4. Spawn with a profile (R11..R14)

`try_start` order:

1. `let kc = Keychain::from_env(&self.base_env)`.
2. `let p = ai::load(hub)?.active`. An error blocks the stage.
3. `session_env(..., None)`, **before** `worktree::prepare` for Build..Maintain. An error blocks the stage before any git call or spawn.
4. `resolve_model(&p, config::model_for(agent))` gives the `--model` arg (`spawn::argv` takes `Option<&str>`).
5. Spawn.
6. `ident(pid)`.
7. One `runner::update` that writes `state=running`, `ident` and `ai[stage] = {profile, model, model_source, at}`.

`runner.json` holds the record (decision: the runner never writes `state.json`, P2b D1; the intent's own state folder is the "intent state"). `GET /api/intents/<id>` returns it under `runner.ai`.

- The env is built once per spawn and never re-read. A profile change affects only the next spawn (R13).
- A session that fails on auth exits without reporting, so P2b `decide` gives `blocked` (`session exited <code> without reporting`) with the log tail. The runner never respawns it (P2b R6). Retry is a human action.
- Final env order:
  1. `ALLOW_ENV` from base (token-filtered);
  2. `DTECH_AIDLC_ROOT`;
  3. `ai::spawn_vars`;
  4. `github::auth_env`.

  Later names override earlier ones. `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN` and `GIT_CONFIG_*` are not in `ALLOW_ENV`, so inherited values never pass.

### D5. AI Test (R15, open question 3)

AI Test lives in `crates/app/src/runner.rs` (the module that already spawns processes) as `pub fn ai_test(hub, home, base, kc, profile) -> Result<Vec<Probe>, String>`. `spawn.rs` stays pure ("nothing here spawns a process"); it only builds the probe argv (`spawn::probe_argv`).

- **Targets:** the distinct values of `models`, plus the resolved `default_model`. With none, one probe with no `--model` (labelled `default`).
- **Env:** `session_env(…, Some(profile))`. It is the same function as the runner's, so an env or keychain error returns the **same `Err` string** the runner would record.
- **Probe** (one per target, sequential, 90 s limit, process group killed on timeout):
  - command: `<claude> -p "Reply with the single word OK." [--model <m>] --output-format json --max-turns 1 --strict-mcp-config --settings <hub>/.dtech-aidlc/ai-test/settings.json`;
  - settings file content: `{"permissions":{"deny":["Bash","Edit","Write","Read","WebFetch","WebSearch","Agent"]}}`;
  - cwd: the empty `<hub>/.dtech-aidlc/ai-test/`.
- **Classification:** text = stdout + stderr, with every occurrence of a profile secret replaced by `****`. First match wins:

| Result | Condition |
|---|---|
| `ok` | exit 0 and the JSON `is_error` is false |
| `model_not_found` | the JSON `result` string or stderr (never the whole JSON, so `duration_ms: 404` cannot match) has `not_found_error`, `API Error: 404`, or `model` together with `not found`, `does not exist` or `invalid model` |
| `no_permission` | the same `result`/stderr text has `API Error: 401`, `API Error: 403`, `authentication_error`, `permission_error`, `Invalid API key`, `Not logged in` or `/login` |
| `error` | anything else; the first non-empty line, max 200 chars |

- **Output:** each probe is `{model, status, ms, detail}`. The results go to `<hub>/.dtech-aidlc/ai-tests.json` as `{<profile>: {at, results}}`, with no secret, for "last Test result".
- **Cost:** about one tiny request per target.

### D6. GitHub method B (R19..R23, open question 7)

`config.json -> github`:

```json
{"method": "A|B", "b": {"login": "x", "expires_at": "2027-01-05T00:00:00Z|null", "checked_at": "..."}}
```

No token. `b` is written only by a Test of the saved token.

- **`github::auth_env(hub, kc) -> Result<Vec<(String,String)>, String>`.**
  - Method A returns `[]`.
  - Method B returns:
    - `GH_TOKEN=<pat>`;
    - `GH_CONFIG_DIR=<hub>/.dtech-aidlc/gh-b`: an empty dir, so `gh` never sees the machine login (no fallback, R22);
    - `GIT_CONFIG_COUNT=2`;
    - `GIT_CONFIG_KEY_0=credential.https://github.com.helper` with `GIT_CONFIG_VALUE_0=` (empty value: resets inherited helpers);
    - `GIT_CONFIG_KEY_1=credential.https://github.com.helper` with `GIT_CONFIG_VALUE_1=!f() { if [ "$1" = get ]; then printf 'username=x-access-token\npassword=%s\n' "$GH_TOKEN"; fi; }; f` (a non-zero exit on `store`/`erase` would make git print warnings, so the `if` form always exits 0).

    The helper is a shell builtin that reads the token from the process env. It is in no file and in no argv.
  - No PAT under B gives `GitHub method B: no token set; set it in Settings -> GitHub or dtech-aidlc-app github set-token`. That blocks the stage and gives 409 `no_token` on Check access.
- **`github::test_token(bin, env) -> Result<TokenInfo{login, expires_at: Option<String>}, String>`** runs `gh api user -i` (allowed pair `api user`) with the B env. `-i` prints response headers.
  - The header `github-authentication-token-expiration` (case-insensitive, for example `2027-01-05 00:00:00 UTC`) becomes `expires_at` in ISO-8601. No header gives `null`, shown as "Expiry: unknown (GitHub sent no expiry)" with no warning.
  - `login` comes from the JSON body.
  - `HTTP 401` gives `Err("token rejected (401)")`.
  - The Test route takes an unsaved pasted token (`{"token": …}`, not stored, result not stored) or the saved one (result stored in `github.b`).
- **Warning:** `GET` computes `expires_in_days` from `expires_at` and now, and sets `warn: true` when it is 7 days or less.
- **Permission checklist:** shown as text only: Contents RW, Pull requests RW, Metadata R, Checks R, Actions R. It is not verified by API.

### D7. Device-code sign-in (R24, open question 6)

- **Start.** `github::login_device(bin, env) -> Result<DeviceLogin{child, code, url}, String>`.
  - It spawns `gh auth login --web --hostname github.com --git-protocol https --skip-ssh-key` through `allowed()`, with stdin null and stdout/stderr piped. A reader thread forwards lines over a channel.
  - It waits up to 15 s for a line containing `one-time code:`. The code is the next token if it matches `^[A-Z0-9]{4}-[A-Z0-9]{4}$`. The url is the first `https://github.com/login/device` substring in the output, else that constant.
  - No code in 15 s kills the child and gives `Err("gh did not print a device code")`.
- **State.** In `http.rs` there is one `static LOGIN: Mutex<Option<Flow{login, started_ms, done: Option<Result<(),String>>}>>`.
  - `POST /api/settings/github/login` returns 409 `sign_in_running` (with the current code) while a flow is live.
  - `GET` polls `try_wait`:
    - exit 0 gives `done: ok`, refreshes `github::status` and appends audit `account` (old -> new active);
    - non-zero gives `error` with the last stderr line;
    - after 900 s (the device-code lifetime), the child is killed and the result is `error: timed out`.
  - `DELETE` cancels: it kills the child, waits and clears the flow.
- **Waiter thread.** `POST` also starts one small thread that polls the child's `try_wait` every second under the `LOGIN` lock, records the exit, and kills and reaps it at 900 s. So timeout and reaping do not depend on a board GET; GET only reads the recorded state (and refreshes status and audits once on `done`).
- **Tab closed.** A closed board tab does not stop the flow. Reopening Settings -> GitHub shows it through GET. On exit, timeout or cancel, `wait()` is always called, so no gh process remains. Ceiling (ponytail note): a serve crash mid-flow leaves gh running until it exits on its own (device codes expire at 15 min).

### D8. Board (R12, R16, R20, R24)

- **Settings -> AI** (`aiGroup`, hub only):
  - a profile table: name, kind, endpoint, key `****abcd` or "not set", last Test (status per model, latency, time), Set active;
  - an Add/Edit dialog per kind (fields per D3), with the alias table (opus, sonnet, haiku, fable) and `default_model`;
  - a key field (password input, write-only), with the warning "Use a key made only for this hub; agents can read their own environment.";
  - Test and Delete;
  - a masked env preview of the active profile (`GET` field `env_preview`: names with values, secrets as `****abcd`);
  - when the active profile is `machine` and its last Test is missing or not `ok` everywhere: the warning "Claude Code login on this machine is not verified; run Test".
- **Settings -> Agents** (`agentsGroup`, read-only): columns Agent, Stage, Model, Resolved model, from `GET /api/settings/agents` = `config::list` + `ai::resolve_model` (active profile). Editing stays in `dtech-aidlc config`.
- **Settings -> GitHub:**
  - an A/B method switch;
  - for A: accounts, switch, sign out, **Sign in**, which shows the code in large monospace, the link (`target=_blank rel=noopener`) and a Cancel button, polling every 2 s;
  - for B: token field, Test, Save, Replace, Remove, login, expiry and the 7-day warning, plus the checklist.
- **Intent runner panel:** the line `AI profile <p> · model <recorded> (<source>)` from `runner.ai[runner.stage]`, and earlier stages in the timeline rows.

### D9. CLI and audit (R17, R18, R23)

`dtech-aidlc-app` resolves the hub as `serve` does (`--hub <name>` or the single hub). The commands:

- `ai status [--json]` gives the profiles, active, masked key and last Test.
- `ai use <p>`.
- `ai set-key <p>` reads **one line from stdin** (never argv; with a TTY the key echoes, and the docs say to pipe it).
- `ai remove-key <p>`.
- `ai test <p> [--json]`; exit code 1 when any probe is not `ok`.
- `github set-token` (stdin), `github remove-token`, `github method <A|B>`.

The audit lines use `hub::audit(group, key, old, new)`, and none has a secret value:

| Change | group | key | old -> new |
|---|---|---|---|
| active profile | `ai` | `active` | `a` -> `b` |
| key set or replaced | `ai` | `<p>.key` | `null` or `"set"` -> `"set"` or `"replaced"` |
| key removed | `ai` | `<p>.key` | `"set"` -> `"removed"` |
| alias mapping | `ai` | `<p>.models.<alias>` | old -> new |
| other profile field | `ai` | `<p>.<field>` | old -> new |
| profile added or deleted | `ai` | `<p>` | `null` or kind -> kind or `null` |
| auth method | `github` | `method` | `A` -> `B` (with `account <login>` appended to `new` when known) |
| token | `github` | `token` | -> `set`, `replaced` or `removed` |
| logout | `github` | `account.logout` | per R6 |

### D10. HTTP routes (hub only; 404 in Mode 1; P2a order and codes)

| Route | Methods | Body | Result |
|---|---|---|---|
| `/api/settings/ai` | GET, PUT | PUT: exactly one of `{"active":p}`, `{"profile":{name,…}}`, `{"delete":p}`, `{"key":{"profile":p,"value":s}}`, `{"remove_key":p}` | AI status (masked) + `env_preview`; 400 field errors, 404 `no_profile`, 409 `profile_active`, 503 `keychain_unavailable` |
| `/api/settings/ai/test` | POST | `{"profile":p}` | `{results:[…]}` or 409 `{message}` (the same text as the runner's block) |
| `/api/settings/agents` | GET | — | rows with `resolved` |
| `/api/settings/github` | GET, PUT | PUT adds `{"method":"A"\|"B"}`, `{"token":s}`, `{"remove_token":true}` | status `{method, a, b:{set,last4,login,expires_at,expires_in_days,warn}}` |
| `/api/settings/github/test` | POST | `{}` or `{"token":s}` | `{login, expires_at}` or 502 `gh_failed` |
| `/api/settings/github/login` | GET, POST, DELETE | `{}` | `{state:"idle"\|"waiting"\|"done"\|"error", code, url, message}`; 409 `sign_in_running` |

Rules for these routes:

- `allowed()` and `hub_api()` gain these routes.
- POST, PUT and DELETE need the single board Origin.
- Bodies with secrets are capped at 4 KiB and never logged.
- Responses never echo a secret.
- `post_repos_check` uses `gh_env` = `session_env`'s GitHub part, so it honours B.

### D11. Fakes

- `fake-claude.sh` gains these modes:
  - `probe`: on `--output-format json`, it reads `__DIR__/probe.<model or default>` (`ok`, `401` or `404`) and prints the matching JSON or `API Error: 401 authentication_error` / `404 not_found_error model`, then exits 0 or 1;
  - `auth401`: prints `API Error: 401` and exits 1.
- `fake-gh.sh` gains:
  - `api user -i`: if `GH_TOKEN` equals `__DIR__/gh.token`, it prints headers with `github-authentication-token-expiration: <__DIR__/gh.expiry>` (omitted when that file is missing), a blank line and `{"login":"botuser"}`; otherwise it prints `HTTP 401` and exits 1;
  - `auth login --web …`: prints `! First copy your one-time code: AB12-CD34` and `Open this URL to continue in your web browser: https://github.com/login/device` to stderr, sleeps `__DIR__/gh.login.delay` seconds (default 1), then exits with `__DIR__/gh.login.exit` (default 0);
  - every call appends `GH_TOKEN-set:<yes|no> GH_CONFIG_DIR:<v>` to a separate `__DIR__/gh.env.log` (never the value). `gh.log` keeps its exact one-line-per-call format, which existing tests compare (`http.rs` ~2492-2496).

## Diagrams

```mermaid
flowchart LR
  subgraph app["crates/app"]
    MOD["monitor/mod.rs start_runner<br/>guarded(tick), utf8_env"]
    RUN["runner.rs Runner<br/>tick/apply, try_start, ident, recover, ai_test"]
    SP["spawn.rs<br/>session_env, child_env, argv, probe_argv"]
    HTTP["monitor/http.rs<br/>settings/ai, ai/test, agents,<br/>github (+test, +login)"]
    JS["assets/hub.js<br/>aiGroup, agentsGroup, githubGroup, runner AI line"]
    MAIN["main.rs<br/>ai …, github set-token|remove-token|method"]
  end
  subgraph core["crates/core"]
    AI["ai.rs<br/>load, spawn_vars, resolve_model, ENV"]
    KC["keychain.rs<br/>Mac | Linux | Fake | Missing"]
    GH["github.rs<br/>auth_env, test_token, login_device, logout_changes"]
    CFG["config.rs<br/>validate ai/github/hub_id, hub_id"]
    RJ["runner.rs Run<br/>ident, ai map"]
    INT["intent.rs hub_rules"]
    TASK["task.rs add_intent_with"]
    WT["worktree.rs prepare(env)"]
  end
  CLAUDE["claude (fake in tests)"]
  GHB["gh (fake in tests)"]
  MOD --> RUN --> SP & RJ & WT
  SP --> AI & GH
  AI --> KC & CFG
  GH --> KC & GHB
  RUN -->|env + --model| CLAUDE
  RUN -->|probe| CLAUDE
  HTTP --> SP & RUN & AI & GH & CFG
  MAIN --> AI & GH & RUN
  JS -->|bearer + Origin| HTTP
  TASK --> RJ
```

```mermaid
sequenceDiagram
  participant R as app runner.rs try_start
  participant S as spawn.rs session_env
  participant A as core ai.rs
  participant K as core keychain.rs
  participant G as core github.rs auth_env
  participant C as claude -p
  R->>S: hub, base env
  S->>A: spawn_vars(active profile)
  A->>K: get(dtech-aidlc-hub/<id>/ai/<p>)
  alt missing key / keychain error
    K-->>R: Err → runner.json blocked (no spawn)
  else ok
    S->>G: auth_env (B: GH_TOKEN, GH_CONFIG_DIR, GIT_CONFIG_*)
    S-->>R: vars
    R->>A: resolve_model(profile, agent model)
    R->>C: spawn (env_clear + vars, --model)
    R->>R: ident(pid); runner.json running + ai[stage]
  end
```


## Acceptance criteria

Every test listed runs under `cargo test --workspace --locked`. AC*n* maps to S*n*.

- **AC0 (S0).** Run `test -e ~/.dtech-aidlc && stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token || echo absent` (Linux: `stat -c %Y`) before and after the suite: the two outputs are identical. `grep -rn 'Command::new("claude")\|Command::new("gh")\|"secret-tool"\|"/usr/bin/security"' tests crates/*/tests` prints nothing. Secret tests use the values `sk-test-SECRET-1234` and `github_pat_TEST_SECRET_9876`. After them, a test-side recursive grep of the temp hub (including worktrees, `runs/*.log`, `telemetry.db`, `settings-audit.jsonl`, `ai-tests.json`, `gh-b/`) finds neither value. The fake claude's own `calls/<n>/env` records live in the test temp dir **outside** the hub and are expected to hold the injected values (AC11 reads them); they are excluded from this grep, and every other path under the hub is included.
- **AC1 (S1).** Given a runner entry `queued` with `run.stage = "plan"` while the intent is at Design `ready` with a human gate, when `tick` runs 6 times, then the state is `awaiting_approval` after each tick and `runner.json` was written exactly once (mtime and content checked after each tick; ticks 2-6 do not rewrite it), and `run.stage == "design"`, `spawns == 0`, `retries == 0`. `delegated_flow_to_done` still asserts `spawns == 1` and `retries == 0` at maintain (no regression from the `Await`-only stage update).
- **AC2 (S2).** Given a `running` entry whose pid is a live foreign process (`sh -c 'sleep 30 # <claude path>'`, own group) with an `ident` that differs in `start`, when `recover()` runs, then the process is still alive and the entry is `blocked`. Given a real spawn by the fake claude (`sleep` mode) with a matching `ident`, `recover()` kills the group. Given a P2b entry with no `ident`, nothing is signalled.
- **AC3 (S3).** `guarded("tick", || panic!("x"))` returns `None`, and a following `guarded` call runs, counted. `start_runner`'s loop uses `guarded` (code check: grep `guarded("tick"`). `utf8_env` given a pair whose value is `OsString::from_vec(vec![0xff])` drops that pair, keeps the others and does not panic.
- **AC4 (S4).** Given `max_parallel = 1`, intent A `running` (fake `sleep`) and intent B `queued` with its current stage `ready` and a human gate, when one `tick` runs, then B is `awaiting_approval`.
- **AC5 (S5).** `add_intent_with` with an enqueue fn that returns `Err` returns an error. Afterwards the intent folder does not exist and the task's `intents` is unchanged. With the real `enqueue`, the intent is in the task and `runner.json` is `queued`.
- **AC6 (S6).** `dtech-aidlc task new "X"` text output contains the line `description: none`. A `github logout --user bob` with alice active (fake gh) appends exactly `{key:"account.logout", old:"bob", new:null}` and no `account` line.
- **AC7 (S7).**
  - `plain_hub_design_brief_has_affected_repos`: the brief headings end with `Affected repos` and `task` is null.
  - Plain hub Design `report` with no section fails (`Affected repos`).
  - Approve freezes `repos[]`.
  - `plain_hub_intent_reaches_build`: a plain hub intent, Run, fake `happy` → at Build, `calls/<n>/had-worktrees` exists and there is no `no affected repos frozen` reason.
  - The D1 list matches `plan.md` deviations.
- **AC8 (S8).** Unit: config with no `ai` → `ai::load` gives active `machine`. A valid three-kind config loads. `ai` with a `key` or `token` field is refused (unknown key).
- **AC9 (S9).** Unit, one case each, each refused with the field named: `base_url` `http://gw.example`; `http://localhost.evil.com`; `models.gpt`; model id `bad id`; `active: "nope"`; profile name `Bad_Name`. `http://127.0.0.1:4000/x` and `https://gw` are accepted.
- **AC10 (S10).**
  - `PUT /api/settings/ai {"key":{"profile":"corp","value":"sk-test-SECRET-1234"}}` stores it in the fake keychain under `dtech-aidlc-hub/<hub_id>/ai/corp`.
  - `GET` shows `****1234` and not the value.
  - `{"remove_key":"corp"}` deletes it.
  - `dtech-aidlc-app ai set-key corp` reading from stdin does the same.
  - With `DTECH_AIDLC_FAKE_KEYCHAIN=missing` (D2), PUT gives 503 `keychain_unavailable`.
- **AC11 (S11).** The fake claude's recorded `env` (parent env seeded with `ANTHROPIC_API_KEY=parent`, `CLAUDE_CODE_X=1`, `GH_TOKEN=parent`, `GITHUB_TOKEN=parent`):
  - `machine` → no `ANTHROPIC_*`;
  - `apikey` → only `ANTHROPIC_API_KEY=<stored>`;
  - `endpoint`+`bearer` → `ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN`;
  - `endpoint`+`apikey` → `ANTHROPIC_BASE_URL` + `ANTHROPIC_API_KEY`;
  - every case → `ANTHROPIC_DEFAULT_<ALIAS>_MODEL` for each mapped alias (including `FABLE`), no `parent` value, no `CLAUDE_CODE_*`, no `GH_TOKEN` or `GITHUB_TOKEN` under method A.
  - Name table: outside `#[cfg(test)]` modules, `crates/core/src/ai.rs` is the only Rust file with an `"ANTHROPIC_` string literal. Check: a test-side script strips each file's `#[cfg(test)] mod tests { … }` block (everything from that line on, the repo's convention) and greps `"ANTHROPIC_` over `crates/*/src`; the only hits are in `ai.rs`. Existing test-module hits (for example `spawn.rs` ~200-212) are allowed.
- **AC12 (S12).** Agent `inherit`, profile `default_model: "sonnet"` mapped to `gw-sonnet` → argv has `--model sonnet`, and `runner.json` `ai.design = {profile:"corp", model:"gw-sonnet", model_source:"default_model"}`. `GET /api/intents/<id>` returns it under `runner.ai`. `hub.js` renders `AI profile` with `textContent` (string test).
- **AC13 (S13).** Spawn Design under `corp` (fake `sleep`), set active to `machine`, stop the fake: the recorded `ai.design.profile` stays `corp`. The next stage's call env has no `ANTHROPIC_*` and `ai.build.profile == "machine"`.
- **AC14 (S14).** Each case blocks with `spawns == 0`, no new `calls/` folder and a reason naming `corp`:
  - active `corp` with no key;
  - a keychain error (fake dir unreadable);
  - active removed from profiles by hand.

  Fake `auth401` → `blocked` `session exited 1 without reporting`, and after 5 more ticks still `spawns == 1`.
- **AC15 (S15).**
  - Fake `probe` with `probe.gw-opus=ok`, `probe.gw-sonnet=401`, `probe.gw-haiku=404` → results `ok`, `no_permission`, `model_not_found`, each with `ms`.
  - The probe call's recorded env equals the runner's env for that profile, comparing names and values minus `DTECH_AIDLC_ROOT`.
  - Keychain-error path: `ai test corp` error text == the runner's block reason for the same setup.
  - `PUT` profile/active/key leave `calls/` empty.
- **AC16 (S16).** Route tests:
  - `GET /api/settings/ai` has `env_preview` with `ANTHROPIC_AUTH_TOKEN=****1234`;
  - `GET /api/settings/agents` rows have `resolved`;
  - a `machine` profile with no Test → `warn_machine_unverified: true`.
  - `hub.js` string test for `Resolved model`, the hub-only key warning and `aiGroup`.
  - Manual look against `mockup.html` (Test stage).
- **AC17 (S17).** `dtech-aidlc-app ai status --json`, `use corp`, `set-key corp` (stdin), `remove-key corp`, `test corp --json` work against a temp hub with fakes: exit 0 and the expected JSON fields. `test` exits 1 when a probe fails.
- **AC18 (S18).** Each change in the D9 AI rows appends exactly one line with the listed key and values. No audit line contains `SECRET`. `PUT /api/settings/ai` with no token → 401, bad Origin → 403, bad Host → 421; the same three for `POST /api/settings/ai/test`.
- **AC19 (S19).** `PUT /api/settings/github {"method":"B"}`, then `{"token":"github_pat_TEST_SECRET_9876"}` → the fake keychain holds it under `dtech-aidlc-hub/<hub_id>`, account `github-pat`. `GET` `b.last4 == "****9876"`. `{"remove_token":true}` deletes it. `dtech-aidlc-app github set-token` (stdin) and `remove-token` do the same.
- **AC20 (S20).** Fake gh with expiry now+5 days → after a saved-token Test, `GET` `b.expires_in_days == 5` and `warn == true`. With +30 days, `warn == false`. With no header, `expires_at == null` and `warn == false`. Layout: manual look.
- **AC21 (S21).**
  - With B, the fake claude's recorded env has `GH_TOKEN`, `GH_CONFIG_DIR=<hub>/.dtech-aidlc/gh-b` and `GIT_CONFIG_COUNT=2`.
  - In a worktree under that env plus `GIT_TERMINAL_PROMPT=0`, `git credential fill` (input `protocol=https\nhost=github.com\n`) prints `password=<token>`.
  - After `delegated_flow_to_done` under B, the AC0 grep plus `git config --list --show-origin` in each worktree and base clone show no token.
- **AC22 (S22).** Check access under B: the last `gh.env.log` line is `GH_TOKEN-set:yes GH_CONFIG_DIR:<hub>/.dtech-aidlc/gh-b`. Under B with no token → 409 `no_token`, and neither `gh.log` nor `gh.env.log` has a new line.
- **AC23 (S23).** Method A→B, token set, replace and remove each append one `github` audit line per D9, and none contains `TEST_SECRET`.
- **AC24 (S24).**
  - `POST /api/settings/github/login` with the fake gh → `waiting`, code `AB12-CD34`, url `https://github.com/login/device`.
  - A second POST → 409 `sign_in_running`.
  - GET after the delay → `done` plus an `account` audit line.
  - With `gh.login.exit=1` → `error`.
  - With the timeout lowered by a test constant and the fake sleeping longer → `error: timed out`.
  - DELETE → `idle`.
  - After each of these, `pgrep -f fake-gh` for that temp dir finds nothing.
  - Missing token → 401, bad Origin → 403.
- **AC25 (S25).** `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings` exit 0. `git diff main -- Cargo.lock` adds no package. `tests/intent_flow.rs tests/artifact.rs tests/config.rs tests/e2e.rs tests/registry.rs assets/agents assets/commands assets/templates/spec.md` are unchanged from the P2b tip, apart from the D1 list.

## Risks

- **critical: secrets in the session env.** Agents run with Bash and can read `ANTHROPIC_*` and `GH_TOKEN` from their own env. They could print or commit them, and same-user processes can read a child's env (`ps eww`, `/proc/<pid>/environ`).
  - Mitigations: a hub-only key and a fine-grained PAT limited to hub repos (UI warning), deny rules unchanged, and log and audit greps in tests.
  - This is a boundary of the design, not a fix. It needs human sign-off.
- **critical: keychain ceiling.** macOS items are readable by any same-user process through `/usr/bin/security`. Linux Secret Service is readable within the unlocked session. The secret never appears in argv: macOS uses `security -i` over stdin, Linux uses `secret-tool store` over stdin.
  - `valid_secret` forbids `"`, `\` and whitespace so the `security -i` line cannot be broken. Keys with those characters are refused with a clear message. This is a known limit.
- **regulated: test-only fake keychain.** `DTECH_AIDLC_FAKE_KEYCHAIN` stores secrets in plain files. It is documented as test-only, and the board shows `keychain: fake (test)` in the AI and GitHub status when it is active. An operator who sets it in production defeats R10. This needs human acceptance.
- **Unverified external behaviour.** These are untested against the real tools, so a failure shows as a Test `error` or a blocked stage with the log tail:
  - Claude CLI flags `--output-format json`, `--max-turns`, the JSON `is_error` field, and the error texts used by the Test classifier;
  - with `ANTHROPIC_API_KEY` and a saved claude.ai login, interactive mode asks to approve the key. `-p` is assumed to use it directly, and Test reveals the actual behaviour;
  - `gh auth login --web` non-TTY output (the code line) and `--git-protocol` / `--skip-ssh-key`;
  - `gh api user -i` header output.
- **Compatibility.**
  - R7 changes behaviour for existing plain hub intents. Their next Design report needs Affected repos, and a hub with no repos cannot pass Design.
  - `worktree::prepare` gains an `env` parameter (internal API).
  - `runner.json` gains optional `ident` and `ai` (P2b files still load). Old `running` entries without `ident` are not killed on restart; they are only blocked, which is safer than P2b.
  - `GIT_CONFIG_COUNT` needs git 2.31 or later. An older git ignores it, and pushes under B then fail with the git error.
- **Data.** A rolled-back `add_intent` leaves one `intent.started` telemetry event (known limit). `hub_id` lives in `config.json`: copying a hub folder copies the id and so shares its keychain items (documented).
- **Cost.** Each AI Test sends one tiny request per target model.

## Skills applied

none (no organization skills or project agent extension are present for this repository; `.dtech-aidlc/lessons.md` does not exist).

# Plan: v3 P2d: P2c fixes, empty-hub guidance, two-layer extensions + /board/extensions (docs/plans/v3-core-app-hub)

From: spec revision fnv1a64:5cdea0db70124698:61056 (approved spec.md) and intent.md (approved). Plus the design reviewer's non-blocking notes. Each one changes spec text, so this plan records them and does **not** edit `spec.md`:
- (a) **Mermaid `;` in sequence messages.** In a Mermaid sequence diagram, `;` ends a statement, so these 4 messages render cut short. The fix (a spec edit to make at the next spec revision, not here) is to use `,` or ` then ` in place of `;`:
  - spec line 328: `E->>G: git ls-tree <base> -- <path>; cat-file -s; cat-file blob <base>:<path>`;
  - line 330: `E->>E: extension_headings per layer; cross-layer/repo duplicate check (lowercase)`;
  - line 352: `I->>I: set repos[i].base only where missing; save state.json`;
  - line 373: `X->>X: lock EXT_LOCK; expected revision == current? else 409`.

  No code depends on this.
- (b) **The D3 signature list leaves out `extension::template_fragment`**, which D4 uses. This plan fixes the signature (step 8): `pub fn template_fragment(stage: &Stage, layer: &Layer) -> Result<(Option<String>, Vec<String>), String>`. It returns the template fragment text and its added headings. It does the same Dir read and `artifact::extension_headings` as 2.17.0's `report` and never reads the agent file. Add it to D3 at the next spec revision.

Builds on P2c (2.17.0, tip `d691b9f`). Target **2.18.0**. Branch `feat/v3-p2d-extensions` (created from `feat/v3-p2c-ai-github`).

## Steps

Rules for every step:

- **Branch.** Work on `feat/v3-p2d-extensions`, never on `main`. No push. Never rewrite history: no amend, rebase or force.
- **Commits.** One commit per step. The message is `v3-p2d-p2c-fixes-empty-hub-guidance-two step N: <what>`. It ends with exactly this trailer line: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Staging.**
  - Stage files by explicit path (`git add <paths>`), never with `git add -A` or `git add .`.
  - Never stage anything under `.dtech-aidlc/intents/`. That covers other intents' state and folders, and this `plan.md`.
  - A deviation is written into this `plan.md` in place, in the same change as the code. The plan file stays untracked.
- **Each step ends green (the commit gate).** Run `cargo test --workspace --locked` and `cargo clippy --workspace --locked --all-targets -- -D warnings`. The per-step command is the narrow loop while working.
- **Test-first** (write the test, watch it fail, then implement) in steps 1, 2, 3, 4, 5, 9, 11, 12, 13 and 15. These carry the secret masking, process signals, locks, data-loss order, the mutex, git argv safety, base-commit pinning, gate stale checks, the runner spawn guard and the HTTP write surface.
- **Hermetic tests (R0):**
  - Temp dirs only.
  - Every spawned `dtech-aidlc` / `dtech-aidlc-app` child gets `DTECH_AIDLC_HOME=<temp>` and `DTECH_AIDLC_FAKE_KEYCHAIN=<tmp>/keychain`.
  - No test runs the real `claude`, `gh`, `security` or `secret-tool`. Only the fakes in `tests/fixtures/` run, written into the temp dir with `chmod 755`.
  - Git remotes are local `file://` bare repos.
  - No test reads or writes the real `~/.dtech-aidlc`.
- **No new crate dependency.** `Cargo.lock` changes only in step 21 (the three workspace version lines).
- **Existing test expectations** change only where a step names the change. Each such change is in "Changed earlier test expectations" under Risks (D11). Any other changed expectation is a defect, not a deviation.

Order: 1 → 2 → … → 21. Steps that edit the same file must land in this order:

| File | Steps |
|---|---|
| `crates/app/src/runner.rs` | 1, 2, 3, 11, 13 |
| `crates/core/src/util.rs` | 1, 8 |
| `crates/core/src/intent.rs` | 6, 8 (`util::fingerprint` call), 10, 11, 12, 13 |
| `crates/core/src/extension.rs` (new) | 8, 9, 10, 14, 15 |
| `crates/core/src/worktree.rs` | 11 (step 9 only reuses the existing `pub(crate) worktree::tests::{tmp, remote, sh}` helpers and edits nothing there) |
| `crates/app/src/monitor/http.rs` | 1 (test), 5, 12 (test), 14, 15, and the asset tests in 16 to 19 |
| `crates/app/src/monitor/assets/hub.js` | 16, 17, 19 |
| `crates/app/src/monitor/assets/ext.js` (new) | 17, 18 |
| `tests/runner.rs` | 1, 3, 11, 13 |
| `tests/hub.rs` | 6 |
| `tests/intent_flow.rs` | 7 (the golden test), then read-only until step 10 makes it pass unchanged |

Parallel options (separate worktrees, landed in order, rebased by hand):
- Step 4 (`ai.rs`) and step 6 (`repos.rs`, `cli/main.rs`, the `intent.rs` error suffix) touch disjoint code. They can be built beside steps 1 to 3, which are all in `runner.rs` and must stay sequential.
- Step 5 (`http.rs` LOGIN, `fake-gh.sh`) can be built beside steps 1 to 4.
- Step 7 (the golden) must be committed **before** any step-8 code exists in the tree. Do not parallelize it with steps 8 to 10.
- Steps 8 and 9 (`extension.rs`, not yet wired) can be built beside step 6. Step 10 needs both.
- Step 16 (the banner in `hub.js`) can run beside steps 7 to 15. Step 20 (assets text) can run beside anything after step 10.

### Part 1: P2c fixes (R1 to R5)

- [x] **Step 1: one masking policy for AI Test (D1.a; R1; D0 step 1; AC1, AC1b).** Test-first. **critical (security).**
  - `crates/core/src/util.rs`: add `pub fn mask_secrets(text: &str, secrets: &[String]) -> String` as in spec D1.a.
    - Drop empty secrets. Sort by length, longest first, so a secret that contains another is masked whole.
    - A secret of 12 or more chars becomes `…` + its last 4 chars. A shorter one becomes `****`.
  - `crates/app/src/runner.rs` `ai_test`:
    - Build `secrets` from `se.vars` **and** `se.git`: every value whose name is `ai::var("api_key")`, `ai::var("bearer")` or `GH_TOKEN`, deduplicated.
    - Replace the `mask` closure with `util::mask_secrets` on stdout and stderr before `classify`.
    - Wrap the body so every `Err` string `ai_test` returns goes through `mask_secrets` too. Do this with an inner `fn ai_test_inner(...)` and a `.map_err(|e| util::mask_secrets(&e, &secrets))` at the one exit; the secrets are built first, from `session_env`.
    - An error from `session_env` itself carries no secret value (it is the block text) and is returned as is.
  - `tests/fixtures/fake-claude.sh`: new mode `probe-env`. It must put the secrets where they survive `classify`: `classify` builds `detail` as `first_line(result + "\n" + stderr)` cut to 200 chars (`runner.rs` ~395 and `first_line` ~409), so a secret printed late in a whole-env dump never reaches `detail`, `ai-tests.json`, the HTTP body or the CLI output, and the test could not fail on unfixed code. So the secret values come **first**, in this order: `GH_TOKEN`, then `ANTHROPIC_API_KEY` (`ai::var("api_key")`), then `ANTHROPIC_AUTH_TOKEN` (`ai::var("bearer")`), each printed only when set, as `NAME=value` separated by spaces; then the rest of `env`.
    - stdout: `{"is_error":true,"result":"<secrets first, then the rest of env, joined by spaces>"}` (one line, so `first_line` returns the secrets-first prefix; the secret part is under 200 chars).
    - stderr: the same secrets-first lines, then `env`.
    - Exit 1.
  - Tests:
    - `util.rs` unit `mask_secrets_policy` (AC1b): `mask_secrets("a-b", &["".into()]) == "a-b"`; `"x short1 y"` with secret `short1` → `"x **** y"`; secrets `abcdefghijkl0001` and `abcdefghijkl0001XYZW` in one text → the longer one is masked whole as `…XYZW` and leaves no `abcdefgh` prefix.
    - `tests/runner.rs` `ai_test_masks_every_secret` (AC1). Setup:
      - GitHub method B with PAT `ghp_TESTSECRET0000000000001`, through the existing `method_b` helper (it stores the token in the fake keychain).
      - Profile `apikey` (kind `apikey`, key `sk-TESTSECRET000000000002`).
      - Profile `corpb` (kind `endpoint`, `auth: bearer`, key `bt-TESTSECRET0000000003`).
      - Fake claude in mode `probe-env`.

      Run `ai_test` for **both** profiles (`apikey`, then `corpb`). After each run, and again after both, assert for **all three** secret values (PAT, apikey key, bearer key), not only the ones that run used:
      - None appears in any `Probe.detail` of either run.
      - None appears in `<hub>/.dtech-aidlc/ai-tests.json`, nor in any file under `ai-test/` or any intent `runs/`. Use the existing `holds()` helper over the hub, excluding fake claude `calls/<n>/env`, which lives outside the hub.
      - Each value appears at most as `…` + its last 4 chars.
      - Sanity check that the probe really leaked into the inputs: each run's `detail` contains `GH_TOKEN=…` and the masked tail of that profile's key (so a fake that printed nothing cannot pass).

      A profile-env `Err` case: make `ai_test` fail after the env is built (remove the claude binary), then assert the returned `Err` contains no secret.
    - `crates/app/tests/serve.rs` `ai_test_cli_masks` (AC1): `dtech-aidlc-app ai test apikey --json` and `ai test corpb --json` against the same setup. Across both runs, neither stdout nor stderr contains any of the three raw secrets.
    - `crates/app/src/monitor/http.rs` `ai_test_route_masks` (AC1): `POST /api/settings/ai/test` with `{"profile":"apikey"}`, then with `{"profile":"corpb"}`. Neither body contains any of the three raw secrets.
  - **Run `ai_test_masks_every_secret` once on the unfixed code** (after adding `probe-env` and the test, before touching `ai_test`) and record the failure under Proof → "AC1 against unfixed code". Expected: the assertion for the PAT fails, because the P2c `mask` closure never masks `GH_TOKEN` from `se.git`, so `ghp_TESTSECRET0000000000001` shows in `detail` and `ai-tests.json`. Commit nothing in that state.
  - Test: `cargo test --locked -p dtech-aidlc-core util::`, `cargo test --locked -p dtech-aidlc --test runner ai_test`, `cargo test --locked -p dtech-aidlc-app --test serve ai_test`, `cargo test --locked -p dtech-aidlc-app ai_test_route`.

- [x] **Step 2: the probe kills and reaps on a wait error (D1.b; R2; D0 step 2; AC2).** Test-first.
  - `crates/app/src/runner.rs`: new `fn wait_probe(child: &mut Child, limit: Duration, mut poll: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>) -> Result<Option<i32>, String>`.
    - It polls every 50 ms. On the timeout it calls `kill_group` and returns `Ok(None)`.
    - On a `poll` error it calls `kill_group(child.id(), Some(child))` (which reaps), then returns `Err(format!("probe: {e}"))`.
  - `ai_test` calls `wait_probe(&mut child, Duration::from_secs(90), Child::try_wait)`. On `Err` it first joins both reader threads (they end once the group is dead and the pipes close), then returns the error. No reader thread is leaked.
  - Test (unit, `runner.rs`) `wait_probe_kills_on_error` (AC2): spawn `sh -c 'sleep 30'` with `process_group(0)` and a poll closure that returns `Err(io::Error::other("boom"))`. The result is `Err("probe: boom")`. Then `kill -0 -<pgid>` fails, checked with `Command::new("kill").args(["-0", &format!("-{pgid}")])`.
  - Test: `cargo test --locked -p dtech-aidlc-app runner::tests::wait_probe`.

- [x] **Step 3: `ai-tests.json` lock (D1.c; R3; D0 step 3; AC3).** Test-first.
  - `crates/app/src/runner.rs`: `static AI_TESTS: Mutex<()> = Mutex::new(());`. It guards only the read, merge and `write_atomic` of `ai-tests.json`, never the probes. Recover a poisoned lock with `unwrap_or_else(|e| e.into_inner())`. Add the spec's `// ponytail:` comment (per-process lock; CLI and serve can still race).
  - Test `tests/runner.rs` `ai_tests_json_keeps_concurrent_entries` (AC3): two profiles `p1` and `p2` with fake `probe` answers. Run 20 rounds. In each round, delete `ai-tests.json`, then start two threads behind a `std::sync::Barrier` that each run `ai_test` (`p1`, `p2`). Afterwards both keys are present.
  - Test: `cargo test --locked -p dtech-aidlc --test runner ai_tests_json`.

- [x] **Step 4: `delete_profile` saves first (D1.d; R4; D0 step 4; AC4).** Test-first.
  - `crates/core/src/ai.rs` `delete_profile`, in this order:
    1. Remove the profile.
    2. `save(root, cfg, ai)?`.
    3. Then, for a non-`machine` profile with a hub id, `kc.delete(...)`. When that delete fails, return `Ok` with the extra change `("<p>.keychain", json!("present"), json!("delete_failed"))`.
  - Tests in the `ai.rs` unit module, both using the fake keychain:
    - `delete_profile_save_failure_keeps_key` (AC4): a profile with a key, then `chmod 0o500` on `<root>/.dtech-aidlc`. `delete_profile` is `Err`, `config.json` still lists the profile, and `kc.get` still returns the key. Restore the mode at the end. Skip when running as root, with a `// ponytail:` note as in P2c `fake_unreadable_is_err`.
    - With a writable dir: `Ok`, the profile is gone, and `kc.get` is `None`.
    - `delete_profile_orphan_audited`: the fake keychain dir is made unwritable after `set_key`, then `delete_profile` → `Ok`, and the changes contain `<p>.keychain` `delete_failed`.
  - Test: `cargo test --locked -p dtech-aidlc-core ai::`.

- [x] **Step 5: `LOGIN` is never held across a `gh` call (D1.e; R5; D0 step 5; AC5, AC5b).** Test-first. **AC5 is run against the unfixed code first.**
  - `tests/fixtures/fake-gh.sh`, `auth login --web` branch: as the first line, add `sleep "$(cat "__DIR__/gh.login.predelay" 2>/dev/null || echo 0)"`, before the two code lines (D10).
  - **Test serialization.** `LOGIN`, `LOGIN_GEN` and (new) `LOGIN_STARTING` are process-wide statics (`http.rs` ~1207), and cargo runs unit tests in parallel threads, so the new tests would race the existing `github_device_login_flow` (`http.rs` ~3192). Choice: add `static LOGIN_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());` in `http.rs`'s `tests` module. `github_device_login_flow`, `login_lock_not_held_across_gh` and `login_delete_cancels_start` each take `let _g = LOGIN_TEST.lock().unwrap_or_else(|e| e.into_inner());` as their first line (poison-tolerant, so one failing test does not fail the others). This is the only edit to `github_device_login_flow`; its assertions stay unchanged. Each test ends with a `DELETE /api/settings/github/login` so no flow leaks into the next. Rejected: folding AC5/AC5b into `github_device_login_flow`, because one long test hides which case failed and the AC5 unfixed-code run needs `login_lock_not_held_across_gh` runnable by name.
  - First, write the tests:
    - `http.rs` `login_lock_not_held_across_gh` (AC5): `fixture_gh()` and `gh.login.predelay = 3`. Thread A sends `POST /api/settings/github/login`. Sleep 300 ms. Then send each of these and time it, asserting `!a.is_finished()` after each call:
      - `GET /api/settings/github/login` → under 1 s, `state: "idle"`;
      - `GET /api/settings/github` → under 1 s;
      - a second POST → under 1 s, 409 `sign_in_running`.

      Join A → 200 with code `AB12-CD34`. Then `DELETE` to clean up.
    - `login_delete_cancels_start` (AC5b): `predelay = 2`, `gh.login.delay = 1`, `gh.login.exit = 0`. POST on thread A, then `DELETE` at 300 ms → 200 in under 1 s. A → 409 `sign_in_cancelled`. GET is `idle`. After 3 s, `gh.active` does not exist.
  - **Run `login_lock_not_held_across_gh` once on the unfixed code** and record the failure (the GET takes about 3 s, or the second POST blocks) under Proof → "AC5 against unfixed code". Commit nothing in that state.
  - Then fix `crates/app/src/monitor/http.rs`:
    - **State.** `static LOGIN_STARTING: AtomicBool`. `LOGIN_GEN` becomes the start/cancel generation.
    - **`post_login`:**
      1. Under the lock: refuse with 409 `sign_in_running` (body `{"error","code","url"}`, with `code`/`url` null while starting) when a flow is waiting or `LOGIN_STARTING` is set.
      2. Otherwise set `LOGIN_STARTING`, take `gen = LOGIN_GEN.fetch_add(1) + 1`, and drop the lock.
      3. Run `github::status` and `github::login_device` unlocked.
      4. Re-lock. If `LOGIN_GEN.load() == gen`, store the flow and spawn `login_waiter(gen)`. Otherwise call `github::stop_login(&mut d.child)` and return 409 `sign_in_cancelled`.

      A small `struct Starting;` with `Drop` clears `LOGIN_STARTING` on every return path.
    - **`delete_login`:** under the lock, `LOGIN_GEN.fetch_add(1)`, then kill and clear a stored flow as today. A `login_device` error while cancelled still returns 409 `sign_in_cancelled`.
    - **`get_login`:** under the lock, set `audited = true` and clone `before`. Drop the lock, then run `github::status` and `audited(...)`.
    - **`login_waiter`:** it compares `f.gen == gen`. A flow stores `gen` (`u64`) from the new generation.
  - Existing `github_device_login_flow` must pass with unchanged assertions (its only edit is the `LOGIN_TEST` guard line).
  - Test: `cargo test --locked -p dtech-aidlc-app login_ github_device_login_flow`.

### Part 2: empty-hub guidance (R6 to R8)

- [x] **Step 6: empty-hub warning (CLI stderr) and the Design hint (D2; R6, R8; D0 step 6; AC6, AC8).**
  - `crates/core/src/repos.rs`: add `pub const EMPTY_HUB`, `pub const REPOS_HINT` (exact texts from D2) and `pub fn empty_hub_warning(root: &Path) -> Option<&'static str>`. It returns `Some(EMPTY_HUB)` only when `config::hub_mode(root) == Ok(true)` and `load_hub(root)` is `Ok(v)` with `v.is_empty()`. A read error gives `None`, because the warning is advice and never a failure.
  - `crates/cli/src/main.rs` `run`: on success of `["start", ..]` (both arms) and `["task", "new", ..]`, call `repos::empty_hub_warning(<hub or root>)`. On `Some(w)`, `eprintln!("dtech-aidlc: warning: {w}")`. stdout and the exit code are unchanged.
  - `crates/core/src/intent.rs`:
    - `report`: when `hub_design` and a `problems` line contains `## Affected repos`, append `"\n" + REPOS_HINT` to the incomplete error.
    - Both `format!("spec.md: {AFFECTED}: {e}")` sites (`report` ~659 and `freeze_repos` ~523) become `format!("spec.md: {AFFECTED}: {e}. {}", repos::REPOS_HINT)`.
    - `repos::affected` messages are unchanged.
  - Tests:
    - `tests/hub.rs` `empty_hub_warns_on_stderr` (AC6), in a hub with `repos.json` = `{"repos":[]}`:
      - `task new T`, `start X` and `start Y --task <t>`, each with and without `--json`, all through `cli()` (stdin is not a TTY): exit ok, and stderr contains `Add a repo in Settings → Repos`. The `--json` stdout parses, and its keys equal those of the same command in a hub with one repo.
      - With 1 repo (`add_fixture_repo`), stderr has no `warning`.
      - In a Mode 1 folder, `start Z` stderr has no `warning`.
    - `intent.rs` unit `affected_errors_name_settings` (AC8): a hub at Design whose spec has no `## Affected repos`, an empty section, or a `ghost` row → the `report` error contains `Settings → Repos`. `gate(..., "approve", ...)` with a `ghost` spec written after report → 409 `affected_repos_invalid` whose message contains it.
    - `tests/hub.rs:643` uses `contains("spec.md: Affected repos: unknown repo ghost")` and stays unchanged.
  - Test: `cargo test --locked -p dtech-aidlc --test hub empty_hub`, `cargo test --locked -p dtech-aidlc-core intent::tests::affected_errors repos::`.

### Part 3: the extension resolver (R9 to R13)

- [x] **Step 7: Mode 1 golden brief, captured on 2.17.0 code (R9; D0 step 7; AC9).** New test only, written while `intent.rs` is still at 2.17.0.
  - `tests/intent_flow.rs`, new `#[test] fn mode1_extension_golden()`, through `cli()` (the binary). The setup is a Mode 1 temp repo, intent `Golden one` passed to Design, with `.dtech-aidlc/agents/dtech-aidlc-designer.md` = `"Prefer tables.\n"` and `.dtech-aidlc/templates/design.md` = `"## Rollout\nHow it ships.\n"`. Four cases:
    1. `next golden-one --json` stdout, with the temp root replaced by `<ROOT>`, equals an inline raw-string golden.
    2. The agent file is replaced by bytes `[0xff, 0xfe]` and the template by `"preamble\n## Rollout\nx\n"`. `next` fails and its stderr equals the inline golden (the 2.17.0 agent UTF-8 error only). After writing the spec, `report golden-one design` fails with exactly the inline golden template error.
    3. Only the agent file is bad (a valid template), then write spec.md with a `## Rollout` section. `report` succeeds, and `state.json` `stages.design` has no `extensions` key.
    4. Both files valid, `report` → `state.json` has no `extensions` key anywhere.
  - **Capture:** write the test with empty goldens, run it on the current tree, paste the printed actual text as the goldens, run again green, and commit. This must happen before step 8 creates `extension.rs`.
  - Test: `cargo test --locked -p dtech-aidlc --test intent_flow mode1_extension_golden`.

- [x] **Step 8: `core::extension`, Dir layer and validation, not yet wired (D3; R13; D0 step 8, first half).**
  - `crates/core/src/util.rs`: move `fingerprint` from `intent.rs` as `pub fn fingerprint(bytes: &[u8]) -> String`, with the same body. `intent.rs` calls `util::fingerprint`. Every existing revision is byte-identical.
  - New `crates/core/src/extension.rs` with `pub mod extension;` in `lib.rs`:
    - **Constants:** `AGENT_NAMES` (from `stages::AGENTS`), `TEMPLATE_NAMES` (the `STAGES` ids), `REPO_MAX`, `CONTENT_MAX`.
    - **Types:** `Source::{Dir, Git}`, `Layer`, `Entry`, `Resolved`, exactly as D3.
    - **`resolve(stage, layers)`:** this step implements Dir sources only. A `Git` layer returns `Err` with `todo` text; step 9 replaces it.
    - **`template_fragment(stage, layer)`:** signature from note (b) at the top.
    - **`fn read_dir_file(root, rel) -> Result<Option<Vec<u8>>, String>`:** today's `intent::extension()` body, with identical messages, returning the bytes. UTF-8 is checked by the caller with the same message, so the fingerprint uses the raw bytes.
    - **Validation per D3:**
      1. `artifact::extension_headings` per layer template.
      2. A cross-layer lowercase heading map → `duplicate template heading: ## <h> in <A> and <B>`.
      3. Empty hub/repo agent and template files → `<label>: extension file is empty`. Mode 1 still accepts an empty agent file.
    - **Labels:** `project` gets no prefix, `hub .dtech-aidlc/templates/<s>.md`, and the repo label comes in step 9.
    - **Error collection:** the `project` layer stops at the first error (agent before template). `hub`/`repo` layers collect every error.
    - **Revisions:** fill `entries`, `revision` per entry, and `hub` / `repo` / `revision` per D3. `repo` is null until step 9.
  - Unit tests in `extension.rs`:
    - `dir_project_identical_messages`: a symlink escaping the root, non-UTF-8 and a missing file give the same strings as 2.17.0's `extension()` (the literals are copied from `intent.rs` before deletion).
    - `project_first_error_only`.
    - `hub_heading_matches_standard` (AC13c: hub `templates/design.md` with `## risks` names the hub label and `## risks`).
    - `hub_preamble` (AC13d: the error contains `content before its first ## heading`, the existing `extension_headings` text).
    - `hub_empty_files` (AC13e, hub half).
    - `fingerprint_moved_identical`: the existing intent revision tests still pass.
  - Test: `cargo test --locked -p dtech-aidlc-core extension:: intent::`.

- [x] **Step 9: Git source, base safety, preview (D3; R12, R13; D0 step 8, second half; AC12b resolve half, AC13a, AC13b, AC13e).** Test-first.
  - `crates/core/src/extension.rs`:
    - **The `Git` source:**
      - First, `base` must match `^[0-9a-f]{40}$`, checked by hand (40 chars, all `0-9a-f`). Otherwise `repo <name>: invalid base commit in state.json`, and no git command runs.
      - `base: None` → push `repo` to `unprepared`, read nothing.
      - Else run `git -C <clone> ls-tree <base> -- <path>`. Empty output means absent. Mode `120000` → `<label>: is a symlink`. Otherwise `cat-file -s <base>:<path>`, which must be at most `REPO_MAX` (else `<label>: larger than 64 KiB`). Then `cat-file blob <base>:<path>` and a UTF-8 check.
      - Any git failure → `repo <name>: cannot read base commit <short7>: <first stderr line>`.
      - Use one private `fn git(dir, args) -> Result<Vec<u8>, String>` (bytes, first stderr line as the error).
      - The repo label is `repo <name>:<path>@<short7>`.
    - **Revisions:** the `repo` lines, including `"<repo> unprepared\n"`.
    - `pub fn standard_text(kind, name) -> Option<&'static str>`.
    - `pub fn preview(stage, layers, draft) -> Result<String, Vec<String>>`: the standard text, then `<!-- hub layer · <rev> -->` + text, then `<!-- repo layer · <repo> @ <short> · <rev> -->` + text. `draft` replaces the hub text of that kind.
  - Unit tests in `extension.rs`, with `crate::worktree::tests::{tmp, remote, sh}`, committing `.dtech-aidlc/templates/build.md` in the work repo, pushing, and cloning a base:
    - `hub_repo_duplicate_case_insensitive` (AC13a: hub `## Extra`, repo `a` `## extra` → the `Err` names both labels and `## Extra`).
    - `repo_repo_duplicate` (AC13b).
    - `repo_empty_file` (AC13e, repo half).
    - `repo_symlink_and_oversize`.
    - `invalid_base_runs_no_git` (AC12b, resolve half): base `--output=<tmp>/x`, `HEAD` and a 39-hex string each give `Err` containing `invalid base commit in state.json`, and `<tmp>/x` does not exist afterwards.
    - `unprepared_listed`.
    - `preview_order`.
  - Test: `cargo test --locked -p dtech-aidlc-core extension::`.

- [x] **Step 10: `brief` and `report` through `resolve`; `extension()` removed (D4; R9, R10, R11; D0 step 8, wiring; AC9, AC10, AC11).**
  - `crates/core/src/intent.rs`:
    - **`fn layers(root, st, stage) -> Vec<Layer>`, per D4.** Mode 1 (`!hub_rules`) gets `[project Dir(root)]`. A hub gets `[hub Dir(root)]` plus, from Build on, one `repo` `Git{clone: worktree::base(root, r), base: st.repos[i].base}` per frozen row, in `st.repos` order. A frozen repo missing from `repos.json` is skipped here; `worktree::frozen` already fails Build start on it.
    - **`brief`.** Replace both `extension(...)` calls with `extension::resolve(s, &layers(...))`. Fill `inputs`, `agent_extension`, `headings` and `template` from `Resolved`, exactly as before.
      - Only when `hub_rules`, add `out["extensions"]` per D4. Every `agent` entry carries `text`.
      - An `Err` in Mode 1 is the single error string as is (the errors joined by `"\n"`). In a hub it is `format!("{EXT_INVALID}\n- {}", errs.join("\n- "))` with `pub const EXT_INVALID: &str = "extensions invalid:"`.
    - **`report`.**
      - Mode 1 calls `extension::template_fragment(s, &Layer{"project", Dir(root)})` for `extra`. That is byte-identical to the old code, and the agent file is not read.
      - A hub runs `resolve` with the same `layers`, using `added_headings` for `required`. Its error has the same `EXT_INVALID` form.
    - Delete `fn extension`.
  - Tests: AC10 and AC11 go in the `intent.rs` unit module next to `frozen_build`, reusing `worktree::tests` helpers (spec D10 choice: **core unit tests**). The hub is marked with `config.json` `{"gates":{}}` (what `config::hub_mode` checks).
    - `hub_plan_design_layers` (AC10): a hub `agents/dtech-aidlc-designer.md` and `templates/design.md`, repo `a` whose `origin/main` has `templates/design.md`, and a task intent hinting `a`. The briefs at Plan and Design have `extensions.layers` all `layer: hub`, a template with the hub section and not the repo one, and `extensions.repo == null`.
    - `hub_build_layer_order` (AC11): `frozen_build` with repos `a` (order 1) and `b` (order 2), bases set to `rev-parse origin/main` in each base clone, each with a `templates/build.md` section, and `a` with `agents/dtech-aidlc-builder.md`. At Build:
      - the template order is standard, hub, `a`, `b`, and the headings end hub, `a`, `b`;
      - `layers` carry `repo`/`base`/`path`;
      - the `a` agent entry and a hub agent entry carry `text`.
  - Step 7's `mode1_extension_golden` passes unchanged. All existing tests in `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/mcp.rs`, `tests/e2e.rs` and `tests/hub.rs::mode1_next_unchanged` pass unchanged.
  - Code check: `grep -n "fn extension(" crates/core/src/intent.rs` prints nothing (AC9).
  - Test: `cargo test --locked -p dtech-aidlc --test intent_flow --test artifact --test mcp --test e2e --test hub`, `cargo test --locked -p dtech-aidlc-core intent::`.

- [x] **Step 11: base commit record and pin (D5; R12; D0 step 9; AC12, AC12b record half).** Test-first. **critical.**
  - `crates/core/src/worktree.rs`:
    - `default_branch` becomes `pub(crate)`.
    - New `pub fn base_commit(hub: &Path, id: &str, repo: &HubRepo) -> Result<String, String>`: `git -C <worktree> merge-base HEAD origin/<db>`. The output must be 40-hex, else `Err`.
  - `crates/core/src/intent.rs`: new `pub fn record_bases(root: &Path, id: &str) -> Result<(), String>` per D5.
    - It loads the state, then for each `repos[i]`:
      - an existing `base` must be 40-hex, else `Err("repo <name>: invalid base commit in state.json")`;
      - a missing one is filled from `worktree::base_commit`.
    - It saves only on change, through `save`, and never overwrites an existing base.
  - `crates/app/src/runner.rs` `try_start`: right after `worktree::prepare(...)?`, call `intent::record_bases(&hub, id)?`. An error blocks with that reason.
  - Tests (`intent.rs` unit, using `frozen_build`):
    - `base_pinned_across_origin_commits` (AC12). The remote `main` has `templates/build.md` = `## Base\nx`. Then `record_bases`, and the test:
      - edits the file in the worktree and commits it on `aidlc/x`;
      - deletes it in the working copy;
      - commits `## Later\ny` on the remote `main` with `push_commit`-style helpers;
      - reruns `prepare` + `record_bases`.

      `repos[0].base` is unchanged, and `brief` at Build shows `## Base` and not `## Later`.
    - `record_bases_refuses_invalid` (AC12b, record half): base `--output=<tmp>/x`, `HEAD` and a 39-hex string → `Err` containing `invalid base commit in state.json`, the state is unchanged, and `<tmp>/x` does not exist.
    - `tests/runner.rs` `delegated_flow_to_done` additionally asserts that `state.json` `repos[*].base` is 40-hex after Build.
  - Test: `cargo test --locked -p dtech-aidlc-core intent::tests::base_ intent::tests::record_bases worktree::`, `cargo test --locked -p dtech-aidlc --test runner delegated_flow_to_done`.

- [x] **Step 12: revisions, stale, status tolerance, badge brief (D6; R14, R15; D0 step 10; AC14, AC15).** Test-first.
  - `crates/core/src/intent.rs`:
    - **Record.** `report`, when `hub_rules`, sets `st.stages.<s>.extensions = resolved.revisions` (no `text`) before `save`.
    - **Carry.** `gate_inner` approve and `agent_review` approve copy `extensions` into the new entry, next to `policy`. `reset_from` and the agent-review reject already replace the whole entry.
    - **`fn ext_stale(root, st, s) -> bool`** per D6. The cheap checks come first. Add the spec's `// ponytail:` comment.
    - **`status` rows** get `"ext_stale": true` and the note `"stale: extensions changed"` when the row has no note.
      - In a hub, a `brief` error starting with `EXT_INVALID` gives `extension_error` and `action = "Blocked: <msg> Fix the extension; no side wins automatically."`.
      - In Mode 1, `?` as before.
    - **`brief`.** A current ext-stale stage adds its artifact to `stale` and the existing Stale text to `action`.
    - **`gate_inner` with `Some(revision)`:** when `ext_stale`, 409 `stale_revision` (the same message).
    - **`agent_review` approve:** `Err("review evidence is stale: extensions changed since report")`.
    - **New `pub fn stage_extensions(root, id, stage) -> Result<Value, String>`** → `{stage, recorded, current: {revisions, preview}, changed, errors}`.
  - Tests (`intent.rs` unit, plus `http.rs` for the board gate):
    - `ext_stale_after_hub_edit` (AC14): hub Build `ready` after `report`, then `templates/build.md` changes. `status` Build row `ext_stale == true`; `brief.stale` holds the build artifact; `gate(..., Some(rev))` → 409 `stale_revision`; `agent_review approve` → `Err`. Then `repos[0].base` is set to another 40-hex commit → the same holds. With no change, there is no stale.
    - `ext_revisions_in_state_only` (AC15): after a hub `report`, `stages.build.extensions.revision` starts with `ext:fnv1a64:`. `runner.json`, written with `runner::enqueue`, has no `extensions` key. After approve the key is kept.
    - `status_tolerates_ext_error`: a hub with a bad hub template → `status` is `Ok` with `extension_error`. Mode 1 with a bad template → `status` is `Err` (unchanged).
    - `http.rs` `stale_revision_on_ext_change` (AC14, board half).
  - Test: `cargo test --locked -p dtech-aidlc-core intent::tests::ext_ intent::tests::status_tolerates`, `cargo test --locked -p dtech-aidlc-app stale_revision`.

- [x] **Step 13: runner denies and the pre-spawn brief check (D9; R13, R22; D0 step 11; AC13f runner half, AC13g, AC22).** Test-first. **critical.**
  - `crates/app/src/spawn.rs` `settings_json`: the `state` list adds `"agents/**"`, `"templates/**"` and `"extensions-audit.jsonl"`.
  - `crates/core/src/intent.rs`: `pub fn check_brief(root, id) -> Result<(), String>` (`brief(root, &load(root, id)?)` with no telemetry, mapped to `()`).
  - `crates/app/src/runner.rs` `try_start`: after the Build block (so after `record_bases` for Build and later) and before the clones and the settings write, call `intent::check_brief(&hub, id)?` for every stage.
  - Tests:
    - `spawn.rs` `settings_denies` (D11 expectation change): add asserts for `Edit(/<hub>/.dtech-aidlc/agents/**)`, `Write(/<hub>/.dtech-aidlc/templates/**)` and `Write(/<hub>/.dtech-aidlc/extensions-audit.jsonl)` for every stage (AC22).
    - `tests/runner.rs` `ext_conflict_blocks_build_spawn` (AC13f, runner half): `flow_fixture` with the hub and remote `a` both carrying `## Extra` in `templates/build.md`. The intent is driven to Build. One tick → no new `calls/<n>`, and `runner.json` `blocked` with a reason containing `## Extra`.
    - `ext_conflict_blocks_plan_spawn` (AC13g): a hub `templates/plan.md` with a case-varied standard Plan heading, intent queued at Plan. One tick → `calls(fx) == 0`, `blocked` with a reason naming `hub .dtech-aidlc/templates/plan.md` and the heading, and no `worktrees/<id>` folder.
  - Test: `cargo test --locked -p dtech-aidlc-app spawn::tests::settings_denies`, `cargo test --locked -p dtech-aidlc --test runner ext_conflict`.

### Part 4: HTTP routes (R16 to R19, R21)

- [x] **Step 14: GET routes, Mode 1 `/extensions`, intent stage extensions (D7, D8 serving; R16, R17, R21; D0 step 12, GET half; AC13f http half, AC16, AC17 GET half, AC21).**
  - `crates/core/src/extension.rs`: `pub fn listing(sources: &[(String /*name*/, &'static str /*source label*/, Source)], hub: Option<&Path>) -> Value` and `pub fn detail(kind, name, hub, sources) -> Value`. These are the shared data builders for the two GETs.
    - Hub repo rows read `origin/<db>` of the base clone (local ref, no fetch): `git rev-parse origin/<db>` gives the base, then `Source::Git`. They show `error: "no clone yet"` when the clone is missing.
    - Mode 1 rows are `home::roots` with `hub == false`, `Source::Dir`, `source: "working-copy"`.
    - The `conflict` flag means the item's resolve over hub + all repos has a duplicate-heading error.
    - `audit` holds the last 50 lines of `extensions-audit.jsonl`, newest first.
  - `crates/app/src/monitor/http.rs`:
    - `fn ext_api(path) -> bool`: `["api","extensions"]` | `["api","extensions",k,n]` with `k` in `agent|template` and `n` in the matching allow-list.
    - Row 8: `(p, _) if ext_api(p) => {}` for both modes. `("/extensions", None) if ctx.hub.is_none() => INDEX`. `board_page` accepts `["board","extensions"]`.
    - `hub_api` adds `["api","extensions","hub"|"repo",k,n]` (allow-listed) and `["api","intents",id,"extensions",stage]` (`valid_id(id)` and `stages::get(stage).is_some()`).
    - The GET dispatch sends `ext_api` paths to `get_extensions(ctx, path)` and the intent route to `intent::stage_extensions`.
    - `get_hub` `["api","intents",id]`: the stage rows get `extensions` and `ext_stale` set to null when absent (like `policy`/`revision`), and `extension_error` is passed through.
  - Tests (`http.rs`):
    - `extensions_list_hub` (AC16): a hub with 2 repos with clones from `file://` remotes → 7 `agent` + 6 `template` items with the flags, plus the `/template/design` detail with `source: "origin/main"`, `base` and `preview`.
    - `extensions_mode1_read_only` (AC17): no hub plus a registered Mode 1 root with an extension. `GET /extensions` → 200 HTML. `GET /api/extensions` → `mode: "repo"` with that root. `PUT /api/extensions/hub/agent/dtech-aidlc-planner` → 404, and the tree listing is unchanged.
    - `intent_stage_extensions_route` (AC21): Plan reported and approved in a hub with a hub agent extension. The stage rows carry `extensions.hub` (non-null) and `extensions.repo` (null). `/api/intents/<id>/extensions/plan` → `preview` contains the hub text and `changed: false`.
    - `intent_get_extension_error` (AC13f, http half): a hub with a conflicting hub template → `GET /api/intents/<id>` is 200 with `extension_error`.
  - Test: `cargo test --locked -p dtech-aidlc-app extensions_ intent_stage_extensions intent_get_extension_error`.

- [x] **Step 15: `PUT /api/extensions/hub/<kind>/<name>` (D7; R18, R19; D0 step 12, PUT half; AC17 PUT half, AC18, AC19a to AC19f).** Test-first. **critical (security).**
  - `crates/core/src/extension.rs`: `pub fn save_hub(hub, kind, name, content, expected: Option<&str>, dry_run: bool) -> Result<Value, (u16, &'static str, Vec<String>)>` under `static EXT_LOCK: Mutex<()>`, steps 1 to 5 of D7:
    1. The revision compare → 409 `stale_revision`.
    2. Trimmed-empty content → delete (revision null).
    3. Validate hub vs standard, plus hub vs each hub repo's `origin/<db>` layer (repos without a clone skipped) → 400 `extension_invalid`.
    4. A dry run returns `{errors, preview, revision}`.
    5. Write: the parent is created and canonicalized, and must be under canonical `<hub>/.dtech-aidlc`. A target that is a symlink (`symlink_metadata`) → 409 `extension_unsafe`. Then `util::write_atomic`, and append the audit line `{layer:"hub", kind, name, revision, actor:"local", at}`. An append failure is logged without content.

    Add the spec's `// ponytail:` comment.
  - `crates/app/src/monitor/http.rs`:
    - **`allowed()`.** Exactly 5 segments `["api","extensions","hub"|"repo",_,_]` → `"PUT"`. Nothing else changes, so the 6-segment `../config` gets 405.
    - **Body cap by path.** `fn max_body(path) -> usize` gives `EXT_MAX_BODY = 64 * 1024` for paths starting `/api/extensions/`, else `MAX_BODY`. `body_len(head)` parses the request-line target to pick the cap. `json_body` takes the path and uses it. `read_head`'s header limit is unchanged.
    - **The PUT dispatch, before the generic `post_hub` arm.**
      - `["api","extensions","repo",_,_]` → 403 `repo_layer_read_only`.
      - `["api","extensions","hub",k,n]` → `put_extension(h, k, n, &obj)`. It requires the keys `content` (string) and `revision` (string or null), with optional `dry_run` (bool), else 400 `bad_request`. `content` over `CONTENT_MAX` → `Response::field_err(400, "content")`.
      - The `save_hub` error maps to `{error: code, errors}`.
  - Tests (`http.rs`), all with a tree-listing and audit-bytes compare where "nothing written" is claimed:
    - `ext_put_auth_origin_host` (AC19a): no bearer → 401, a wrong Origin → 403, Host `localhost:<port>` → 421.
    - `ext_put_invalid` (AC19b).
    - `ext_put_writes_and_audits` (AC19c, and AC18 with a dry run first: 200, non-empty `errors` for a duplicate heading, no file, no audit line; then the real PUT → `revision`, and `GET /api/extensions` `audit[0].revision` equals it).
    - `ext_put_repo_refused` (AC19d: 403, and `git status --porcelain` is empty in the base clone and the worktree).
    - `ext_put_paths` (AC19e):
      - `/hub/skill/x`, `/hub/agent/evil` and `/hub/agent/..%2F..%2Fconfig` → 404;
      - `/hub/template/../config` → 405;
      - a symlinked `templates` dir pointing outside → 409 `extension_unsafe`.
    - `ext_put_caps_and_revision` (AC19f): a body over 64 KiB → 413 (sent over a socket like `put_body_is_read_over_a_socket`); `content` over 32 KiB → 400 field `content`; a stale `revision` → 409; empty `content` deletes and audits `revision: null`.
    - The existing 4 KiB tests (`settings_put_writes_files` and the 413 cases) pass unchanged.
  - Test: `cargo test --locked -p dtech-aidlc-app ext_put extensions_ put_body`.

### Part 5: board UI (R7, R16 to R18, R20, R21)

- [x] **Step 16: empty-hub banner (D2 board; R7; D0 step 13, banner; AC7).**
  - `crates/app/src/monitor/assets/hub.js`:
    - `const EMPTY_HUB = 'This hub has no repos. Add a repo in Settings → Repos before Design.'`.
    - `function repoBanner(repos)`: `null` when `repos.length > 0`, else `h('div', {role: 'status', class: 'callout …'}, EMPTY_HUB, ' ', h('a', {href: '/settings#hub-repos'}, 'Open Settings → Repos'))`.
    - It is rendered in `boardPage`, `taskPage`, `newTask(repos)` and `addIntent(t, repos)` from the repos rows they already have.
    - Make sure the Settings repos group has `id="hub-repos"`; `group('hub-repos', …)` may already give it.
  - Test (`http.rs`) `hub_js_empty_hub_banner` (AC7): `HUB_JS` contains `Add a repo in Settings → Repos`, `/settings#hub-repos`, `function repoBanner` and `repos.length > 0`. `assets_are_csp_safe` still passes. Manual check in the Test stage.
  - Test: `cargo test --locked -p dtech-aidlc-app hub_js_ assets_are_csp_safe`.

- [x] **Step 17: `ext.js` Extensions view and editor (D8; R16, R17, R18; D0 step 13, view; AC17 asset half, AC18 manual).**
  - New `crates/app/src/monitor/assets/ext.js`, served at `/ext.js` (an `EXT_JS` `include_str!` plus the row 8 arm) and loaded by `index.html` with `<script src="/ext.js" defer>` after `hub.js`. `index.html` gets `<main id="view-extensions" hidden>`.
    - **Shared helpers.** `hub.js` exposes `window.DtechHub = Object.freeze({h, getJson, problem, page, modal})` so `ext.js` reuses the same DOM builder and bearer handling. There is no second copy.
    - **Routing.** On `/extensions` (Mode 1, from the `app.js` view switch) and `/board/extensions` (hub, from `hub.js` `route(p)`), the view calls `window.DtechExt.render(mode)`. An Extensions nav link is added by `ext.js` in the existing `<nav>`.
    - **Layout (mockup `renderExtensions`).** The Hub/Repo tab, a repo select, the Agents (7) and Templates (6) list with H/R marks and a `conflict` tag, the 4 columns (standard / hub / repo with the label `edit via commit/PR in the repo — read from base commit` / resolved preview), the Validation list, and the Audit list. Only `createElement` and `textContent`.
    - **Editor (hub only).** A textarea. The live dry-run goes through one `putExt(kind, name, content, revision, dryRun)` helper, debounced 300 ms. Save is disabled while `errors.length`. After Save, the editor shows `Saved · rev <short>` and the audit reloads.
    - **Mode 1.** No textarea, no Save, no `putExt` call path; a "read-only in Mode 1" note. The Save button is built only inside `if (mode === 'hub')`.
    - **CSP.** No `https://` or `http://` literals, which `assets_are_csp_safe` bans.
  - Tests (`http.rs`):
    - `ext_js_served_and_csp_safe`: `/ext.js` is 200 and is added to the `assets_are_csp_safe` asset list.
    - `ext_js_mode_gates_save` (AC17): `EXT_JS` contains `mode === 'hub'`, and the only `'PUT'` literal is in `function putExt`.
    - `pages_and_top_nav` gains `/board/extensions` (hub) and `/extensions` (Mode 1) as 200 pages. This is an added assertion, not a changed one.
  - Test: `cargo test --locked -p dtech-aidlc-app ext_js assets_are_csp_safe pages_and_top_nav`.

- [x] **Step 18: the Expand wizard (D8; R20; D0 step 13, wizard; AC20).**
  - `ext.js` `function wizard()` (hub only), mirroring `/dtech-aidlc-expand`:
    - The type: 4 radio choices (agent instruction / template section / both / none). None shows "Use the standard workflow" and Close.
    - The layer: hub / repo.
    - The target agent and/or stage selects, built from `AGENT_NAMES` / `TEMPLATE_NAMES` as served by `GET /api/extensions`.
    - The existing content per target, from the detail GET, and an example taken from the expand command's examples, held as plain strings.
    - **Hub layer:** the Save button's `onclick` calls `putExt(…, false)` per target. That is the wizard's only `putExt(` call. Nothing is sent before the click.
    - **Repo layer:** a "Copy suggestion" button (`navigator.clipboard.writeText`) and the repo-relative path. No Save is built.
  - Test (`http.rs`) `ext_js_wizard_shape` (AC20):
    - the 4 type labels, `Copy suggestion` and `navigator.clipboard.writeText` are present;
    - within the `function wizard(` text, `putExt(` occurs once, after `onclick`;
    - the whole file has exactly one `'PUT'` (in `putExt`).

    See Risks → spec ambiguity on AC20. Manual check in the Test stage.
  - Test: `cargo test --locked -p dtech-aidlc-app ext_js`.

- [x] **Step 19: stage badges, `extension_error`, `ext_stale` on the intent page (D8; R21; D0 step 13, badges; AC21 manual).**
  - `hub.js` `intentPage`:
    - Each stage row with `extensions.hub` / `extensions.repo` shows `ext: hub · <short>` / `ext: repo · <short>` buttons. A click opens a `<dialog>` filled from `GET /api/intents/<id>/extensions/<stage>`: the preview in a `<pre>`, plus "changed since this stage ran" when `changed`.
    - `extension_error` is shown as an error callout.
    - A row with `ext_stale` shows the stale note.
  - Test (`http.rs`) `hub_js_ext_badges`: `HUB_JS` contains `ext: hub · `, `ext: repo · `, `/extensions/`, `extension_error` and `ext_stale`.
  - Test: `cargo test --locked -p dtech-aidlc-app hub_js_`.

### Part 6: agent text, version, docs

- [x] **Step 20: agent and command guidance (D9; R11, R20; D0 step 14).**
  - `assets/agents/*.md` (all 7): append the D9 sentence to the shared "If the caller provides an `agent_extension` path…" line, word for word.
  - The loop-manager delegation line and `assets/commands/dtech-aidlc-loop.md`: add "and `extensions`" next to `agent_extension`.
  - `assets/commands/dtech-aidlc-expand.md`: add the D9 hub paragraph (the hub layer and `/board/extensions`, the repo layer read from the base commit, the order standard → hub → repo, conflicts as errors with no automatic winner, guidance only).
  - Tests: `tests/install.rs` (it checks `contains("agent_extension")`, still true) and `stages::tests` pass unchanged. Add `install.rs` `agents_mention_inline_extensions`: each installed agent contains `extensions.layers`.
  - Test: `cargo test --locked -p dtech-aidlc --test install`, `cargo test --locked -p dtech-aidlc-core stages::`.

- [x] **Step 21: version 2.18.0 and docs (D12; R24; D0 step 15; AC23, AC24).**
  - `Cargo.toml` workspace `version = "2.18.0"`, then `cargo update --workspace`. `git diff d691b9f -- Cargo.lock` shows only the three workspace crate version lines.
  - `CHANGELOG.md` 2.18.0: every bullet in D12, including the existing-hub Build-start block (Risks, critical behaviour) and the known ceilings.
  - `docs/runbook.md`:
    - the empty hub;
    - extension conflicts and how to fix them;
    - stale after an extension edit;
    - the **"stricter"** note: a board hub-layer Save also refuses a clash with every hub repo's `origin/<db>` layer.
  - `docs/cheatsheet.md`: the endpoints and `/board/extensions`, `/extensions`.
  - `docs/project-guidance.md` and `README.md`: the hub layers.
  - Test: the full commit gate, plus `cargo run -q -p dtech-aidlc -- --version` → `dtech-aidlc 2.18.0`, and the AC24 greps (Proof).

## Files touched

| File | Steps |
|---|---|
| `crates/core/src/util.rs` | 1 (`mask_secrets`), 8 (`fingerprint` moved in) |
| `crates/app/src/runner.rs` | 1, 2, 3, 11 (`record_bases` call), 13 (`check_brief` call) |
| `tests/fixtures/fake-claude.sh` | 1 (`probe-env`) |
| `tests/fixtures/fake-gh.sh` | 5 (`gh.login.predelay`) |
| `crates/core/src/ai.rs` | 4 |
| `crates/app/src/monitor/http.rs` | 1 (test), 5, 12 (test), 14, 15, 16 to 19 (asset tests, `/ext.js` serving in 17) |
| `crates/core/src/repos.rs` | 6 |
| `crates/cli/src/main.rs` | 6 |
| `crates/core/src/intent.rs` | 6, 8 (`util::fingerprint`), 10, 11, 12, 13 |
| `tests/hub.rs` | 6 |
| `tests/intent_flow.rs` | 7 |
| `crates/core/src/extension.rs` (new), `crates/core/src/lib.rs` | 8, 9, 10, 14, 15 |
| `crates/core/src/worktree.rs` | 11 (and step 9 tests reuse `worktree::tests` helpers) |
| `crates/app/src/spawn.rs` | 13 |
| `tests/runner.rs` | 1, 3, 11, 13 |
| `crates/app/tests/serve.rs` | 1 |
| `crates/app/src/monitor/assets/hub.js` | 16, 17 (`window.DtechHub`, route), 19 |
| `crates/app/src/monitor/assets/ext.js` (new) | 17, 18 |
| `crates/app/src/monitor/assets/index.html` | 17 |
| `crates/app/src/monitor/assets/app.js` | 17 (the `/extensions` view switch only) |
| `assets/agents/*.md` (7), `assets/commands/dtech-aidlc-loop.md`, `assets/commands/dtech-aidlc-expand.md`, `tests/install.rs` | 20 |
| `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, `README.md`, `docs/runbook.md`, `docs/cheatsheet.md`, `docs/project-guidance.md` | 21 |

Unchanged on purpose: `crates/app/src/mcp/*` (MCP `start` gets no warning, open-question answer 6), `crates/core/src/artifact.rs` (`extension_headings` is reused as is), `tests/artifact.rs`, `tests/mcp.rs`, `tests/e2e.rs`, `tests/policy.rs`, `tests/config.rs`, `tests/registry.rs`, `assets/templates/*`.

## Risks

**What could this change break**
- **Mode 1 briefs and errors (R9).** The resolver replaces `extension()` on every `next` and `report`.
  - Guarded by the step-7 golden, captured on 2.17.0 before any resolver code exists, and by the unchanged `mode1_next_unchanged`, `intent_flow`, `artifact`, `mcp` and `e2e` suites.
  - Mode 1 keeps first-error-only, accepts an empty agent file, writes no state key and adds no brief key.
  - `report` reads only the template in Mode 1 (`template_fragment`).
- **Existing hubs.** Repo layers now join from Build on. A hub whose frozen repos already carry Mode 1 extensions that clash with the hub layer, or with each other, now blocks at Build start (runner `blocked` with the message) where 2.17.0 ran. This is intended ("no side wins"). It is called out in the CHANGELOG and the runbook (step 21).
- **The hub `status` contract.** It now succeeds with `extension_error` where it used to fail. The board shows it.
- **Body cap.** It is per path now. Every route except `/api/extensions/` keeps the 4 KiB cap (P1 rule), and existing 413 tests stay green.
- **The `LOGIN` rework (step 5)** touches a live background-process flow. `github_device_login_flow` must pass unchanged, and the drop guard makes sure `LOGIN_STARTING` never sticks. The three login tests share the process-wide statics, so they are serialized by `LOGIN_TEST` (step 5); a missing guard would show up as flaky 409s, not a product bug.
- **`delete_profile`** now returns `Ok` on a keychain delete failure (orphan audited). This is a human-review decision (spec Risks decision 4).

**Riskiest step: step 10** (the wiring that removes `extension()` from `brief` and `report`). It changes the hot path of every intent in both modes. The mitigation is the golden from step 7, which compares exact bytes. Second: **step 15** (the first board write of free-form content to disk). Third: **step 11** (base pinning, where a wrong base would silently compose the wrong repo text).

**Security notes (critical)**
- **Masking (step 1)** covers AI Test only. A runner session's own log is whatever the agent prints (a known P2c limit).
- **Hub-layer tamper via Bash** is detected, not prevented. The deny rules cover Edit and Write. A Bash write changes the revision, so a `ready` stage goes stale, and no audit line is written.
- **Git argv.** A `Source::Git` base is validated as 40-hex before any git call (state.json is agent-editable). No ref name and no `--option` reaches argv. Paths are allow-listed constants.
- **The PUT surface**: allow-list, no percent-decoding, a canonical-parent check, symlink refusal, atomic rename, the caps, bearer + Origin + Host 421, the lock and the optimistic revision. Human review required.

**Spec notes found while planning (not spec edits, flagged for review)**
- **AC20 vs D8.** AC20 says the wizard's "only `PUT` call sits inside the Save click handler", while D8's editor also sends a dry-run PUT. Resolution in this plan: one `putExt` helper holds the single `'PUT'` literal, and inside `function wizard(` the only `putExt(` call sits in the Save `onclick`. The editor's debounced dry-run uses the same helper outside the wizard. If the reviewer reads AC20 as "the whole file", the editor's dry-run would conflict with D8. In that case the spec needs a fix, not the code. The Test stage cites this reading as the AC20 evidence: `ext.js` has a single `'PUT'` literal, inside `putExt`; inside `function wizard(` the only `putExt(` call is in the Save `onclick`; the dry-run `putExt` call exists only in the editor.
- **AC1 asks for an apikey key and an endpoint bearer in one test.** A profile carries one secret var, so the one test runs `ai_test` for both profiles (`apikey`, then `corpb`), each under method B with the PAT, and asserts across both runs that none of the three values appears anywhere.
- Reviewer notes (a) Mermaid `;` and (b) the `template_fragment` signature are recorded at the top. `spec.md` is not edited.

**Rejected options**
- **Store extension revisions in `runner.json`.** Rejected per spec open-question answer 1: CLI- or loop-driven stages would lose them, and the gates read `state.json`.
- **Golden captured after the refactor, or from a re-derived expectation.** Rejected: it would prove nothing about 2.17.0 byte identity. Step 7 lands before any step-8 code.
- **A second DOM helper copy in `ext.js`.** Rejected in favour of `window.DtechHub` from `hub.js` (the scripts are deferred and run in order). This keeps one bearer and `createElement` path.
- **AC10/AC11 in `tests/hub.rs` with a new local `file://` helper.** Rejected in favour of core unit tests next to `frozen_build`, which reuse `worktree::tests::{tmp, remote, sh}` with no duplicate git helper (spec D10 lets the builder choose).
- **A catch-all PUT rule for `/api/extensions/**`.** Rejected per D7. The exact 5-segment method table gives 405 for every other shape before any other check.
- **Masking with `str::replace` per secret in insertion order** (the P2c code). Rejected: nested secrets could leave a partial secret, and an empty secret would corrupt the output.
- **Holding `LOGIN` and making `GET /api/settings/github/login` non-blocking with `try_lock`.** Rejected: a GET would then report a false `idle` while a flow is starting, and a second POST could still race. The start-flag + generation design in D1.e covers both.

**Changed earlier test expectations (D11)** (filled with the real list during Build; anything not in D11's categories is a defect):
- `crates/app/src/spawn.rs` `settings_denies`: three more deny paths (step 13, R22).
- Hub brief key-set assertions, if any hub test lists exact brief keys: a new `extensions` key (step 10). `mode1_next_unchanged` is unchanged.
- Tests that assert the exact `spec.md: Affected repos: …` text: the `REPOS_HINT` suffix (step 6). The known `tests/hub.rs:643` uses `contains` and needs no change.
- A hub `status` test that expected `Err` on an invalid extension: now `extension_error` (step 12).
- `tests/install.rs` exact-text checks, if any: the agent and command text additions (step 20).

## Proof

Per step: the narrow command named in the step, then the commit gate:

```sh
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
```

Whole-change proof (run after step 21, results recorded here):

- **Hermetic home (AC0, R0).** Before the run: `ls -ld ~/.dtech-aidlc 2>&1; stat -f '%m' ~/.dtech-aidlc 2>/dev/null || echo absent`. After `cargo test --workspace --locked`: the same command prints the same output. If it was absent before, `~/.dtech-aidlc` is still not created.
- **Hermetic grep (AC0).** `grep -rn "security \|secret-tool\|api.github.com" tests crates --include=*.rs` shows matches only in `crates/core/src/keychain.rs` (the Mac/Linux backends) and the fakes. `grep -rn 'Command::new("claude")\|Command::new("gh")' tests crates --include=*.rs` prints nothing. A match that sits only in a comment or doc string (not code that runs) is judged by the Test stage, which records each such line and why it is harmless.
- **AC1 against unfixed code (step 1, test-first).** The command and the failing assertion line from running `cargo test --locked -p dtech-aidlc --test runner ai_test_masks_every_secret` with `probe-env` in place but before the `ai_test` fix go here. Expected: the PAT `ghp_TESTSECRET0000000000001` (from `GH_TOKEN`) is found unmasked in `detail` / `ai-tests.json`.
  - Recorded (pass 2, `util::mask_secrets` added, `ai_test` still on the P2c `mask` closure): `cargo test --locked -q -p dtech-aidlc --test runner ai_test_masks_every_secret` → `test result: FAILED. 0 passed; 1 failed`, panic at `tests/runner.rs:1030:17`: `ghp_TESTSECRET0000000000001 in detail: GH_TOKEN=ghp_TESTSECRET0000000000001 ANTHROPIC_API_KEY=**** GIT_CONFIG_VALUE_0= GIT_CONFIG_VALUE_1=!f() { if [ "$1" = get ]; then printf 'username=x-access-token\npassword=%s\n' "$GH_TOKEN"; fi; }; f`. After the fix the same command passes.
- **AC5 against unfixed code (step 5, required by the spec).** The command and the failing assertion line from running `cargo test --locked -p dtech-aidlc-app login_lock_not_held_across_gh` before the `post_login` fix go here. Expected: the `GET /api/settings/github/login` elapsed time is about 3 s (> 1 s), or the call hangs until thread A finishes.
  - Recorded (pass 2, the `LOGIN_TEST` guard, both tests and the `gh.login.predelay` fake line in place, `post_login` still 2.17.0): `cargo test --locked -q -p dtech-aidlc-app login_lock_not_held_across_gh` → `test result: FAILED. 0 passed; 1 failed`, panic at `crates/app/src/monitor/http.rs:3318:13`: `GET login took 3.136152417s: {"state":"waiting","code":"AB12-CD34","url":"https://github.com/login/device","message":null}`. After the fix it passes.
- **AC9:** `grep -n "fn extension(" crates/core/src/intent.rs` prints nothing. `mode1_extension_golden` passes unchanged from step 7 to step 21.
- **AC23:** `git diff d691b9f -- Cargo.lock` shows only the three workspace version lines. There is no new `[[package]]`.
- **AC24:**
  - `grep -n '^version = "2.18.0"' Cargo.toml` matches;
  - `grep -n "2.18.0" CHANGELOG.md` matches;
  - `cargo run -q -p dtech-aidlc -- --version` prints `dtech-aidlc 2.18.0`;
  - `grep -n "Settings → Repos\|/board/extensions\|/api/extensions" docs/runbook.md docs/cheatsheet.md` matches;
  - `grep -n "stricter" docs/runbook.md` matches.
- **Commit trailers.** `git log d691b9f..HEAD --format=%B | grep -c '^Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>$'` equals the number of commits (`git rev-list --count d691b9f..HEAD`).
- **Proof notes (pass 2, after step 21, tree at 5d9ae6a minus the commit itself; the files were identical):**
  - AC0 home: before `ls -ld ~/.dtech-aidlc` → `No such file or directory`, `absent`; after the full test run and clippy → the same (`absent`, not created).
  - R23/AC23: `cargo test --workspace --locked --no-fail-fast` → exit 0, 21 result lines, 381 passed, 0 failed, 0 ignored (`mode1_extension_golden ... ok`). `cargo clippy --workspace --locked --all-targets -- -D warnings` → exit 0. `git diff d691b9f -- Cargo.lock` → only the three `version = "2.17.0"` → `"2.18.0"` lines; no new `[[package]]`, no new crate dependency.
  - AC0 grep: `grep -rn "security \|secret-tool\|api.github.com" tests crates --include=*.rs` → 13 matches, all in `crates/core/src/keychain.rs`. `grep -rn 'Command::new("claude")\|Command::new("gh")' tests crates --include=*.rs` → nothing.
  - AC9: `grep -n "fn extension(" crates/core/src/intent.rs` → nothing; `mode1_extension_golden` passes.
  - AC24: `grep -n '^version = "2.18.0"' Cargo.toml` → line 6; `grep -n "2.18.0" CHANGELOG.md` → 1 match (`## 2.18.0`); `cargo run -q -p dtech-aidlc -- --version` → `dtech-aidlc 2.18.0`; the runbook/cheatsheet grep → 3 and 5 matching lines; `grep -n "stricter" docs/runbook.md` → line 304.
  - Trailers: `git rev-list --count d691b9f..HEAD` = 21, `git log d691b9f..HEAD --format=%B | grep -c '^Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>$'` = 21, and every commit has exactly one `Co-Authored-By:` line.
- **Manual checks (Test stage):**
  - the banner on `/board`, the task page and both modals, gone after adding a repo;
  - the `/board/extensions` 4 columns and the repo label;
  - Save disabled while errors exist;
  - the wizard flows;
  - the `ext: hub · <rev>` badge opens the resolved brief.

## Build deviations

- **Step 5 test command.** `cargo test` takes one test-name filter, so the step's `cargo test --locked -p dtech-aidlc-app login_ github_device_login_flow` is rejected (`unexpected argument`). The command run is `cargo test --locked -p dtech-aidlc-app --lib -- login_ github_device_login_flow` (same tests). No code change.
- **Step 1 `probe-env` JSON (reviewer note).** The fake escapes `\` and `"`, turns newlines into spaces and drops control chars, so its stdout is valid JSON even though `GIT_CONFIG_VALUE_1` holds quotes; the secrets still come first. In the AC1 test the PAT is stored with `github::set_token` after `method_b(fx, false)` (the helper's own PAT is a different value).
- **Step 6 AC8 freeze case.** A spec edited after `report` makes `gate(..., "board", ..., Some(rev), ...)` stop at `409 stale_revision` (the review revision is recomputed) before the freeze runs. So `affected_errors_name_settings` calls `gate(&root, "cli", &id, "design", "approve", None, None)` (no revision, the legacy CLI form), which reaches `freeze_repos` and returns `409 affected_repos_invalid` with the hint. Same assertion, different call form. No existing test expectation changed in this step.
- **Step 8 test.** The "cannot read" literal is checked with a directory at the agent path (a dangling symlink is "absent" in 2.17.0 too, since `exists()` follows links). Extra unit tests `names_match_stages` and `hub_revisions`. No code change.
- **Step 9 additions.** `extension::valid_base` is `pub` (step 11's `record_bases` reuses it). `preview` renders the agent kind, then the template kind, each standard text followed by its layer texts. Extra unit test `repo_layer_composes_and_git_failure_fails_closed` (composition, the `repo` revision lines and the fail-closed `cannot read base commit` message).
- **Step 10 hub marker.** `config.json` `{"gates":{}}` is rejected by config validation ("gates must be an object with exactly the stages …"), so the AC10/AC11 tests mark the hub with the default `gates` (`hub_config` helper). A frozen row whose `base` is present but not a string (or not 40-hex) is treated as an invalid base, never as unprepared (`row_base`).
- **Step 11 AC12 setup.** `frozen_build` creates the worktree before the test can push `## Base`, so the test pushes it, then fast-forwards the worktree branch to `origin/main` (as if the worktree were created then) before `record_bases`. Same assertions as planned.
- **Step 12 order and setup.** The code was written before the tests in this step; test-first was checked afterwards by making `ext_stale` return `false`, which fails `ext_stale_after_hub_edit`. Per D3 the `repo` revision covers only the repo's extension entries, so a base change with no repo extension file does not change it; the AC14 base half therefore gives repo `a` an agent file at two commits and moves `base` to the older one. `brief` reuses its own `resolve` result for the ext-stale check (no second resolve). The AC15 `runner.json` check uses `runner::enqueue` from `dtech-aidlc-core`. Extra assertion in `ext_revisions_in_state_only`: `stage_extensions` returns `changed: false` and a preview with the hub section.
- **Step 13 Build block stage.** A start refused in `try_start` keeps the previous run's `stage` in `runner.json` (existing runner behaviour), so `ext_conflict_blocks_build_spawn` asserts `state == "blocked"`, the intent's current stage `build`, the reason (`extensions invalid:` … `## Extra`), calls `["plan", "design"]` and no `calls/3`, instead of `runner.json` `stage == "build"`. The repo `a` extension is pushed from the fixture's path clone `clones/a`. Changed earlier expectation (D11, listed): `spawn::tests::settings_denies` now also checks `agents/**`, `templates/**` and `extensions-audit.jsonl` for Edit and Write in every stage.
- **Step 14 shapes.** The source tuple is `extension::BoardSource = (String /*name*/, String /*source label*/, Result<Source, String>)`: the hub label `origin/<db>` is built at run time (not `&'static str`) and a row without a clone carries `Err("no clone yet")`. `extension::hub_sources(hub)` builds the hub rows; `Source` derives `Clone`. `detail` returns `Option<Value>` (`None` = not allow-listed). Each listing `hub`/`repos` cell also carries `error` (null unless the file cannot be read). An agent item is validated with the stage that uses that agent (the loop manager borrows the first stage; only errors naming its file are kept). The stage rows' `extensions` are copied from `state.json` in `get_hub` (CLI `status` output unchanged). The `extensions_mode1_read_only` PUT-404 assertion moves to step 15: before step 15's `allowed()` change that PUT is 405, so it cannot pass in step 14.
- **Step 15 details.** Validation errors that block a save are those naming the hub file (`hub <path>`): a repo-only problem or an unreadable repo base does not block a hub write. A dry run returns validation errors with 200 (AC18), a real PUT with errors is 400 `extension_invalid`. The current-revision read uses the raw Dir read (no UTF-8 check), so a non-UTF-8 hub file can still be overwritten; a read that escapes the hub is 409 `extension_unsafe`. A write I/O failure is 500 `extension_write_failed`. A refusal body is `{error, errors}` (also for `stale_revision`, with `errors: []`). The dry-run and saved `preview` is the detail preview map (`{"-"|<repo>: text}`) with the draft as the hub text. `ext_put_paths` also holds the AC17 Mode 1 PUT → 404 assertion moved from step 14, and a symlinked target file case. `ext_put_caps_and_revision` also saves a 20 KiB content over the socket (the 64 KiB cap is used by `body_len`).
- **Step 16 classes.** `app.css` is the built stylesheet and has no `callout` rule, so the banner uses `callout card flex flex-wrap gap-2 items-center` (existing classes carry the look; `callout` is a hook only). The `hub-repos` section id already exists in `index.html`. The test also checks the `repoBanner(repos)` and `repoBanner(rs.repos || [])` call sites.
- **Step 17 wiring.** `window.DtechHub` exposes `{h, getJson, problem, send, modal}`: `page` is left out because it draws into `#view-board`, and `send` is added so `putExt` reuses the shared request helper (the `'PUT'` literal still appears only in `putExt`). Routing: `app.js` `show()` treats `/extensions` and `/board/extensions` as the Extensions view (Monitor hidden, nav `aria-current` on that path); `hub.js` `route()` excludes `/board/extensions` from the board view and calls `DtechExt.render('hub')`; `ext.js` renders `/extensions` itself (on load and through an `onShow` hook) and hides its view on other paths. The nav link is added by `ext.js` after `GET /api/app` (`/board/extensions` in a hub, `/extensions` in Mode 1). Only classes already in the built `app.css` are used (rebuilding needs an npm download), so the layout uses `card`, `side-item`, `grid`/`xl:grid-cols-4`, `badge-ok`/`badge-err`. `pages_and_top_nav` also asserts `/extensions` is 404 in a hub. Manual check of the view against the mockup is left to the Test stage.
- **Step 18 wizard.** Opened by an `Expand wizard` button that exists only in hub mode. Targets are built from the `GET /api/extensions` `items` (the served `AGENT_NAMES` / `TEMPLATE_NAMES`). Each target's textarea starts from the existing layer text, else the expand command's example; the example is also shown. No live dry run in the wizard (the server validates on Save; a refusal shows its errors). With `both`, the targets are saved in order and a refusal stops at that target. Changed earlier expectation (own step 17 test): `ext_js_mode_gates_save` now counts 4 `putExt(` (definition, dry run, editor Save, wizard Save) instead of 3. Classes not in the built `app.css` (`max-w-*`, `max-h-40`, `select-all`, `gap-3`) are avoided.
- **Step 19 badges.** The badges sit at the bottom of each stage card (`extBadges(id, r)`); a stage with `ext_stale` also gets a red note there (the core row note `stale: extensions changed` still shows). The dialog lists `errors` when the stage's layers no longer resolve, and shows `(no preview)` then. `extension_error` is a `role=alert` callout above the Runner card. Test run: `cargo test --locked -p dtech-aidlc-app --lib -- hub_js_ assets_are_csp_safe ext_js`.
- **Step 20 wording.** "and `extensions`" is written as "composed template, `agent_extension` and `extensions`" in the loop-manager delegation line and `dtech-aidlc-loop.md`. The expand hub paragraph sits before the precedence paragraph. `agents_mention_inline_extensions` also checks those two lines and the expand paragraph (`/board/extensions`, `standard → hub → repo`, `no automatic winner`). No existing test expectation changed.
- **Step 21 docs.** `cargo update --workspace --offline` (no registry access needed; same result: only the three workspace version lines change). The runbook section is `### Hub repos and extensions` before `## Writing good artifacts`; the cheatsheet gets `## Extensions (hub and Mode 1)`; project-guidance gets `## In a hub: two layers`; README one paragraph under Project-specific guidance. R23 (tests, clippy, no new crate dependency) is covered next to AC23 in the Proof notes below.

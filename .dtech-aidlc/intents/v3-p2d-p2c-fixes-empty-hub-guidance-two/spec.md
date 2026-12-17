# Spec: v3 P2d: P2c fixes, empty-hub guidance, two-layer extensions + /board/extensions

Source: `intent.md` (approved), plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (sections "Expand (extension) trong hub" and "Repo do AI chọn"), `mockup.html` (view `extensions`, `renderExtensions`, `validate`, `resolved`, `extBadges`, wizard). Parent: P2c `v3-p2c-p2b-fixes-ai-profiles-settings-ai` (2.17.0, tip `d691b9f`).

Target version **2.18.0**. Work on the coordinator's branch (from `feat/v3-p2c-ai-github`), no push, no other intent folder touched. P2a/P2b/P2c conventions stay: route check order 405 -> Host **421** -> Origin 403 -> 404 -> token 401 -> 415 -> 400/413 -> handler; one core function per action, shared by CLI and board; writes through `util::write_atomic`; DOM built with `createElement`/`textContent` only; no new crate dependency.

P2c reviewer line numbers, checked against the current code: `crates/app/src/runner.rs:418` (the `secrets` filter), `:459` (`try_wait` with `?`), `:476-482` (the `ai-tests.json` read-modify-write), `crates/core/src/ai.rs:306/310` (keychain delete before `save`), `crates/app/src/monitor/http.rs:1207` (`LOGIN`). `post_login` (`:1262-1286`) holds the lock across `github::status` and `github::login_device`. `get_login` (`:1289-1301`) holds it across `github::status`.

## Requirements

S0 to S23 are the intent's success signals. S0 is the "All tests use..." paragraph, and S1 to S23 are numbered as in the intent. P1 to P3 are the intent's Problem gaps 1 to 3, and O is the Outcome.

| ID | Requirement (detail in the named D section) | Traces to |
|---|---|---|
| R0 | Tests use only temp dirs, `DTECH_AIDLC_HOME`, the fake keychain, fake claude, fake gh and local `file://` git remotes. No test reaches the real keychain, the network, the real home, the real `claude` or the real `gh`. `~/.dtech-aidlc/` has the same existence and mtime before and after `cargo test --workspace`. | O, S0 |
| R1 | **critical**: AI Test masks every secret in the child env: the AI key, the AI bearer token and `GH_TOKEN`. The masking covers probe stdout/stderr, `Err` text, the CLI output, the HTTP body, `ai-tests.json` and logs, and follows one masking policy (D1.a). | P1a, O, S1 |
| R2 | If a probe's `try_wait` fails, the probe kills and reaps its process group before it returns the error (D1.b). | P1b, O, S2 |
| R3 | The `ai-tests.json` read-modify-write runs under a lock, so concurrent AI Tests lose no entry (D1.c). | P1c, O, S3 |
| R4 | `ai::delete_profile` saves the config first and deletes the keychain item second. A failed save leaves the profile and its key usable (D1.d). | P1d, O, S4 |
| R5 | No GitHub sign-in request holds the `LOGIN` mutex across a `gh` call (D1.e). | P1e, O, S5 |
| R6 | In a hub with zero repos, `task new`, `start` and `start --task` still succeed. Each prints a warning containing "Add a repo in Settings → Repos" on **stderr**, with or without `--json` and with or without a TTY. stdout is unchanged. There is no warning in a hub with repos, and none in Mode 1 (D2). | P2, O, S6 |
| R7 | In a hub with zero repos, the board shows a banner with "Add a repo in Settings → Repos" that links to Settings → Repos. It appears on `/board`, on `/board/task/<id>`, and in the New task and Add intent modals, and it goes away once a repo exists (D2). | P2, O, S7 |
| R8 | Every Design-time Affected-repos error includes "Settings → Repos": a missing or empty section, an unknown repo, no rows, an access error, and the same errors at freeze (D2). | P2, O, S8 |
| R9 | `core::extension::resolve(stage, layers) -> {inputs, added_headings, revisions, ...}` replaces `intent::extension()` in `brief` and `report`. In Mode 1, the brief, the error text and the state are byte-identical to 2.17.0 (D3, D4). | P3, O, S9 |
| R10 | In a hub, the Plan and Design briefs compose the standard and hub layers only. Repo hints do not add a layer. The brief lists the hub-layer paths in `extensions.layers` (D4). | P3, O, S10 |
| R11 | From Build on, the brief composes standard, then hub, then the repo layer of each frozen repo in frozen order (Deploy order, then name), most specific last. Each repo entry carries its repo name, base commit, path and revision. Every agent instruction in a hub brief (hub and repo layer) is given inline (`text`), because Build sessions run in `worktrees/<id>` where hub-relative paths do not resolve. The standard agents apply them, and they never read that file from the worktree (D4, D9). | P3, O, S11 |
| R12 | **critical**: The repo layer is read with git from the recorded base commit, never from a working copy. The base is `origin/<default_branch>` at Build start, recorded once in the intent state at `repos[i].base`. A later origin commit or fetch does not change it (D5). | P3, O, S12 |
| R13 | `resolve` returns a validation error that names the file(s) and the heading in these cases: a duplicate `## ` heading (case-insensitive) within a layer, between layers or between repos; a heading that matches a standard heading; a template preamble; an empty file. When that happens, `next` fails, the runner does not spawn, and the board intent view shows the message (D3, D6). | P3, O, S13 |
| R14 | Each reported stage of a hub intent records the extension revisions it used, per layer and per repo. If those revisions change while the stage is `ready`, `status`, `next` and the board report it stale. The board gate and agent-review approve then refuse it with `stale_revision`, the same as for a changed artifact (D6). | P3, O, S14 |
| R15 | Revisions live in the intent `state.json` (`stages.<s>.extensions`), never in `runner.json`, and the spec justifies this (D6). | S15 |
| R16 | The `/board/extensions` data API lists 7 agents and 6 templates. Each item has H/R presence, a conflict flag, and the four columns: standard, hub, repo (read from `origin/<default_branch>` of the base clone, read-only), and the resolved preview (D7, D8). | P3, O, S16 |
| R17 | Mode 1 gets a read-only Extensions view (`/extensions`) over the registered Mode 1 repos. It has no Save and makes no write call. Every extension PUT returns 404 there (D7, D8). | Who, O, S17 |
| R18 | The editor validates live with the same core validation (dry run). Save is disabled while there are errors. After a save, the editor shows the new revision and the audit list shows the new entry (D7, D8). | O, S18 |
| R19 | **critical**: `PUT /api/extensions/hub/<kind>/<name>` needs a bearer token and the board Origin (401/403, and 421 on a bad Host). It has a name allow-list, a body cap and a content cap, symlink-safe atomic writes under a lock, an optimistic revision check, and one audit line per save. A PUT to the repo layer is refused (D7). | O, S19 |
| R20 | The Expand wizard offers the type (agent instruction / template section / both / none), the layer, and the target agent or stage. It shows the existing content and an example, and it writes only on a Save click. For the repo layer it offers Copy suggestion and the repo path instead of Save (D8). | O, S20 |
| R21 | `/board/intent/<id>` shows a per-stage `ext: hub · <rev>` / `ext: repo · <rev>` badge from the recorded revisions. Clicking a badge opens that stage's resolved brief (D6, D8). | O, S21 |
| R22 | **critical**: Runner sessions get Edit/Write denies on the hub layer (`.dtech-aidlc/agents/**`, `.dtech-aidlc/templates/**`) and on `extensions-audit.jsonl` (D9). | P3 (tamper), O |
| R23 | `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass. Every changed earlier test expectation is listed with its reason in the plan's deviations (D11). There is no new crate dependency. | S22 |
| R24 | The workspace version goes from 2.17.0 to 2.18.0, and the docs cover the empty-hub warning, the extension layers, `/board/extensions`, `/extensions` and the new endpoints (D12). | S23 |

### Answers to the intent's open questions

1. **Where revisions are stored:** in the intent `state.json`, at `stages.<stage>.extensions` (D6). The intent state is core's file. It already holds every per-stage revision that the gates check (`artifact_revision`, `revision`, `review_revision`, the `policy` snapshot), and it holds the frozen `repos[]`. `status`, `next`, `report`, the gates and the board all read it, with or without the runner. `runner.json` is the runner's process bookkeeping (state, pid, ident, retries, the per-session `ai` env record). It exists only for runner-managed intents, so it would lose the record for CLI- or loop-driven stages. P2c put `ai` in `runner.json` because it describes the spawned session. Extension revisions describe the artifact's inputs and feed gate decisions, so they belong next to the other revisions.
2. **Revision identity:** each layer file gets `util::fingerprint(bytes)`, the existing FNV-1a 64 fingerprint (`fnv1a64:<hex>:<len>`, moved from `intent.rs`). Each stage gets one combined `ext:` fingerprint over its ordered layer list, plus a `hub` and a `repo` sub-revision for the badges. **Mode 1 records nothing:** no new state key, no new brief key, no stale marking. This is how the Outcome's "Mode 1 behaves exactly as before" and S9's byte-identical brief hold without exceptions. `resolve` still computes revisions in Mode 1, and Mode 1 callers ignore them.
3. **Base commit:** `origin/<default_branch>` at Build start, that is, the commit the worktree is created from. `intent::record_bases` records it once in `repos[i].base`, right after `worktree::prepare` in the runner's `try_start`. A later stage's `prepare` fetches again, but `record_bases` only fills a missing `base`, so the base never moves. The board and every later stage read the same value. For an intent that reached Build under 2.17.0 (worktree reused, no `base`), the runner records `git merge-base aidlc/<id> origin/<db>`, which is the original fork point. `freeze_repos` (a Design re-approval) writes rows without `base`, so the next Build start records again.
4. **Which stage goes stale:** only the current stage when its status is `ready` (waiting for approval). A running stage is not interrupted. Its revisions are recorded at `report`, so a change made during the run shows up only if it happens after report. This is a known ceiling, see Risks.
5. **Audit:** a separate file, `<hub>/.dtech-aidlc/extensions-audit.jsonl`, one JSON line `{layer, kind, name, revision, actor, at}` per save. `settings-audit.jsonl` lines have the shape `{group, key, old, new}`. Putting old and new content in it would copy whole markdown files into the settings audit, and the Settings audit view would render those rows badly.
6. **Empty-hub warning with no TTY or `--json`:** always on **stderr**, as `dtech-aidlc: warning: ...`. stdout keeps exactly today's text or JSON, so `--json` output stays valid and its keys do not change. The MCP `start` result is unchanged and carries no warning (MCP is out of the intent's CLI/board scope).

## Design

### D0. Files, in Build order (fixes first, security first; one reviewable commit per step)

| Step | Files | What |
|---|---|---|
| 1 | `crates/app/src/runner.rs`, `crates/core/src/util.rs`, `tests/fixtures/fake-claude.sh` | D1.a secret masking (R1) |
| 2 | `crates/app/src/runner.rs` | D1.b probe wait seam and kill on error (R2) |
| 3 | `crates/app/src/runner.rs` | D1.c `ai-tests.json` lock (R3) |
| 4 | `crates/core/src/ai.rs` | D1.d save then keychain delete (R4) |
| 5 | `crates/app/src/monitor/http.rs`, `tests/fixtures/fake-gh.sh` | D1.e `LOGIN` no longer held across gh, start cancel; fake gh `gh.login.predelay` (R5) |
| 6 | `crates/core/src/repos.rs`, `crates/core/src/intent.rs`, `crates/cli/src/main.rs` | D2 empty-hub warning and Design hint (R6, R8) |
| 7 | `tests/intent_flow.rs` (new test only) | Mode 1 golden brief captured **before** step 8 touches `intent.rs` (R9) |
| 8 | `crates/core/src/extension.rs` (new), `crates/core/src/lib.rs`, `crates/core/src/intent.rs`, `crates/core/src/util.rs`, `crates/core/src/worktree.rs` | D3, D4 resolver; `extension()` removed (R9 to R11, R13) |
| 9 | `crates/core/src/intent.rs`, `crates/core/src/worktree.rs`, `crates/app/src/runner.rs` | D5 base commit record and read (R12) |
| 10 | `crates/core/src/intent.rs` | D6 revisions, stale, status tolerance (R14, R15) |
| 11 | `crates/app/src/spawn.rs`, `crates/app/src/runner.rs` | D9 denies; runner pre-spawn brief check (R13, R22) |
| 12 | `crates/core/src/extension.rs`, `crates/app/src/monitor/http.rs` | D7 GET/PUT routes, body cap, audit (R16 to R19, R21) |
| 13 | `crates/app/src/monitor/assets/ext.js` (new), `index.html`, `hub.js`, `http.rs` | D8 screens, wizard, banner, badges (R7, R16 to R18, R20, R21) |
| 14 | `assets/agents/*.md` (7), `assets/commands/dtech-aidlc-loop.md`, `assets/commands/dtech-aidlc-expand.md` | D9 repo-layer text guidance; hub layer in expand (R11, R20) |
| 15 | `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, `README.md`, `docs/runbook.md`, `docs/cheatsheet.md`, `docs/project-guidance.md` | D12 version 2.18.0 and docs (R24) |

### D1. P2c fixes

**a. Secret masking (R1).** Add one helper in `crates/core/src/util.rs`:

```rust
/// Replaces each non-empty secret in `text`: `…` + last 4 chars when the secret has at least
/// 12 chars, else `****`. Longest secret first, so a secret that contains another is masked whole.
pub fn mask_secrets(text: &str, secrets: &[String]) -> String
```

Masking policy: an empty secret is never used as a pattern (`str::replace("")` would insert the mask everywhere). A secret shorter than 12 characters is masked to `****`, so the "last 4" form never reveals most of a short secret. Nothing is logged unmasked. In `runner::ai_test`, `secrets` is built from `se.vars` and `se.git`. It takes every value whose name is `ai::var("api_key")`, `ai::var("bearer")` or `GH_TOKEN`, deduplicated. The probe's stdout and stderr are masked before `classify`, so `detail`, the HTTP body, `ai-tests.json` and the CLI output only ever see masked text. Every `Err` string that `ai_test` returns is masked too (defence in depth for `Response::err_msg`). `home::masked` stays as it is for keychain displays.

`tests/fixtures/fake-claude.sh` gets mode `probe-env`: it prints `env` to stdout inside a JSON `result` field and to stderr, then exits 1, so the classifier copies a line of it into `detail`.

**b. Probe wait (R2).** The wait loop becomes `fn wait_probe(child: &mut Child, limit: Duration, poll: impl FnMut(&mut Child) -> io::Result<Option<ExitStatus>>) -> Result<Option<i32>, String>`. On `Err` from `poll`, it calls `kill_group(child.id(), Some(child))` and then returns `Err("probe: <e>")`. Production passes `Child::try_wait`. A test passes a closure that returns `Err` and then checks that `kill -0 -<pgid>` fails. The reader threads are joined before `ai_test` returns the error, so no thread is leaked.

**c. `ai-tests.json` lock (R3).** `static AI_TESTS: Mutex<()>` in `crates/app/src/runner.rs` guards the read, merge and `write_atomic`. The probes themselves run outside the lock. `// ponytail: per-process lock; the CLI \`ai test\` and serve can still race on one file (same ceiling as runner.json's LOCK).`

**d. `delete_profile` order (R4).** The new order: remove the profile from `ai`, then `save(root, cfg, ai)?`, then delete the keychain item. If the keychain delete fails after a successful save, the profile is already gone. The item is left orphaned (a later `set_key` for the same name overwrites it). The function returns `Ok`, with an extra change `("<p>.keychain", "present", "delete_failed")` so the settings audit records the orphan. This is a decision to confirm (Risks).

**e. `LOGIN` (R5).** Add `static LOGIN_STARTING: AtomicBool`. The existing `LOGIN_GEN` becomes the start/cancel generation.
- `post_login` locks the mutex. It refuses with 409 `sign_in_running` (body `{"error","code","url"}`, `code`/`url` null while starting) when a flow is waiting or `LOGIN_STARTING` is set. Otherwise it sets `LOGIN_STARTING`, takes `gen = LOGIN_GEN.fetch_add(1) + 1`, and drops the lock. It then runs `github::status` and `github::login_device` unlocked. It locks again and checks `LOGIN_GEN.load() == gen`: when equal it stores the flow and spawns `login_waiter(gen)`; when not (a DELETE came in meanwhile) it calls `github::stop_login(&mut d.child)` and returns 409 `sign_in_cancelled`, storing nothing. A drop guard clears `LOGIN_STARTING` on every return path.
- `delete_login` (under the lock) also does `LOGIN_GEN.fetch_add(1)`, so a start in flight is cancelled; it still kills and clears a stored flow as today.
- `get_login` marks `audited = true` and clones `before` under the lock, drops the lock, then runs `github::status` and the audit.
- `GET /api/settings/github` never takes `LOGIN`; this stays as it is.

### D2. Empty-hub guidance (R6 to R8)

`crates/core/src/repos.rs`:

```rust
pub const EMPTY_HUB: &str = "this hub has no repos. Add a repo in Settings → Repos (dtech-aidlc-app serve, then Settings) before Design: Design needs at least one affected repo.";
pub const REPOS_HINT: &str = "Fix the hub's repo list in Settings → Repos.";
/// `Some(EMPTY_HUB)` for a hub whose repos.json has no repo; `None` in Mode 1 or with repos.
pub fn empty_hub_warning(root: &Path) -> Option<&'static str>
```

- **CLI** (`crates/cli/src/main.rs`): after a successful `start`, `start --task` or `task new`, call `repos::empty_hub_warning(root)`. If it returns `Some(w)`, print `eprintln!("dtech-aidlc: warning: {w}")`. Without `--task`, the root is `cli_root()`, and the call checks `config::hub_mode`. stdout and the exit code (0) are unchanged.
- **Design hint** (`crates/core/src/intent.rs`): in `report`, when `hub_design` is true and a problem line names `## Affected repos`, append `REPOS_HINT` to the error. Every `spec.md: Affected repos: {e}` error, in `report` and in `freeze_repos` (so also the gate's 409 `affected_repos_invalid` message), becomes `spec.md: Affected repos: {e}. {REPOS_HINT}`. `repos::affected` messages stay unchanged, so the `affected_table` unit test is unchanged.
- **Board** (`hub.js`): `const EMPTY_HUB = 'This hub has no repos. Add a repo in Settings → Repos before Design.'` A `repoBanner(repos)` helper returns `null` when `repos.length > 0`. Otherwise it returns a `role="status"` callout with that text and a link to `/settings#hub-repos`. `boardPage`, `taskPage` and the New task / Add intent modals already have the `/api/settings/repos` rows, or fetch them, and they render the banner. No new API.

### D3. `crates/core/src/extension.rs` (new): the shared resolver

```rust
pub const AGENT_NAMES: [&str; 7]   // = stages::AGENTS names
pub const TEMPLATE_NAMES: [&str; 6] // = STAGES ids
pub const REPO_MAX: usize = 64 * 1024;     // a repo-layer blob larger than this is an error
pub const CONTENT_MAX: usize = 32 * 1024;  // a hub-layer PUT body `content` cap (UTF-8 bytes)

pub enum Source {
    /// Mode 1 project root or hub root: `<root>/.dtech-aidlc/{agents,templates}/…` from disk,
    /// with the current symlink/escape/UTF-8 checks and messages.
    Dir(PathBuf),
    /// A repo layer: blobs at `base` in the git dir `clone`. `base: None` = not prepared yet.
    Git { repo: String, clone: PathBuf, base: Option<String> },
}
pub struct Layer { pub label: &'static str /* "project" | "hub" | "repo" */, pub source: Source }

pub struct Entry { pub layer: &'static str, pub repo: Option<String>, pub base: Option<String>,
                   pub kind: &'static str /* agent|template */, pub path: String,
                   pub revision: String, pub text: String }
pub struct Resolved {
    pub inputs: Vec<String>,          // Dir-layer agent paths (relative to that root), as the brief lists them
    pub agent_extension: Option<String>, // the last Dir-layer agent path (Mode 1 / hub field)
    pub fragment: Option<String>,     // template fragments joined with "\n", layer order
    pub added_headings: Vec<String>,
    pub entries: Vec<Entry>,          // every present file, layer order
    pub unprepared: Vec<String>,      // repos with base None
    pub revisions: Value,             // {revision, hub, repo, layers:[...without text], unprepared}
}
pub fn resolve(stage: &Stage, layers: &[Layer]) -> Result<Resolved, Vec<String>>
```

How it works:
- It reads `agents/<stage.agent>.md` and `templates/<stage.id>.md` from each layer.
- **Dir:** the code of today's `intent::extension()`, moved here with identical messages ("extension escapes project root: …", "cannot read …: …", "extension is not valid UTF-8: …", "cannot resolve project root: …").
- **Git:** `git -C <clone> ls-tree <base> -- <path>`. Empty output means absent. Mode `120000` gives the error "is a symlink". For a regular blob, `git cat-file -s` is checked against `REPO_MAX` before `git cat-file blob <base>:<path>`. Then UTF-8 is checked. Any git failure fails closed, with `repo <name>: cannot read base commit <short>: <first stderr line>`.

Validation (R13):
1. Each layer's template goes through `artifact::extension_headings(text, &stage.headings())`, unchanged. That catches an in-layer duplicate, a duplicate of a standard heading (case-insensitive), a preamble, a `# ` title, an empty section and a template with no section.
2. Across layers and repos, a map from the lowercased heading to the file label finds the first clash: `duplicate template heading: ## <h> in <label A> and <label B>`.
3. Hub and repo agent files whose trimmed text is empty fail with `<label>: extension file is empty`. Mode 1 keeps accepting an empty agent file (2.17.0 behaviour, R9).

Labels: `project` layer, no prefix (so Mode 1 messages are byte-identical); `hub .dtech-aidlc/templates/build.md`; `repo a:.dtech-aidlc/templates/build.md@1a2b3c4`. A per-layer error is `<label>: <message>`, except in the `project` layer.

Error collection: in `hub`/`repo` layers every error is collected. In the `project` (Mode 1) layer `resolve` stops at the **first** error, agent file before template file, exactly as 2.17.0's two `extension(...)?` calls in `brief` did. So a Mode 1 repo with both files bad gets the agent error only, byte-identical.

Base safety: a `Git` source's `base` must match `^[0-9a-f]{40}$` before any git call. Otherwise `resolve` fails with `repo <name>: invalid base commit in state.json` and runs no git command (state.json is agent-editable through Bash, so `--output=…` or a ref name must never reach git argv).

Revisions: each entry's `revision = util::fingerprint(bytes)`.
- `hub` is the fingerprint over the hub entries' `"<kind> <path> <revision>\n"` lines, or null when there are none.
- `repo` is the same over the repo entries' `"<repo> <base> <kind> <path> <revision>\n"` lines plus `"<repo> unprepared\n"` lines, or null when there is nothing.
- `revision` is `"ext:" + fingerprint(hub-or-"-" + "\n" + repo-or-"-")`.

Also `pub fn standard_text(kind, name) -> Option<&str>` (the embedded agent body or the stage template) and `pub fn preview(stage, layers, draft: Option<(&str /*kind*/, &str /*hub text*/)>) -> Result<String, Vec<String>>`. The preview renders the mockup's "Resolved brief": the standard text, then `<!-- hub layer · <rev> -->` + text, then `<!-- repo layer · <repo> @ <short base> · <rev> -->` + text. It is used by the board, never by `next`.

### D4. `intent::brief` and `report` through `resolve` (R9 to R11)

`fn layers(root, st, stage) -> Vec<Layer>`:
- In Mode 1 (`!hub_rules`): `[Layer{"project", Dir(root)}]`.
- In a hub: `[Layer{"hub", Dir(root)}]`. When `stages::index(stage) >= index("build")`, add one `Layer{"repo", Git{repo, clone: worktree::base(root, r), base: st.repos[i].base}}` per frozen row, in `st.repos` order (the order `freeze_repos` sorted by Deploy order, then name).

`brief` keeps every 2.17.0 field. It fills `inputs` (extended with `resolved.inputs`), `agent_extension`, `headings` (standard + `added_headings`) and `template` (standard + `"\n" + fragment`) from `Resolved`, exactly as `extension()` did for one Dir layer. Only when `hub_rules` is true, it also adds:

```json
"extensions": {"revision": "ext:…", "hub": "fnv1a64:…|null", "repo": "fnv1a64:…|null",
  "layers": [
    {"layer": "hub",  "kind": "agent",    "path": ".dtech-aidlc/agents/dtech-aidlc-builder.md", "revision": "fnv1a64:…"},
    {"layer": "repo", "repo": "a", "base": "<40-hex>", "kind": "template", "path": ".dtech-aidlc/templates/build.md", "revision": "fnv1a64:…"},
    {"layer": "repo", "repo": "a", "base": "<40-hex>", "kind": "agent", "path": ".dtech-aidlc/agents/dtech-aidlc-builder.md", "revision": "fnv1a64:…", "text": "…"}],
  "unprepared": []}
```

Every `agent` entry in a hub brief (hub and repo layer) carries `text`; a template's text is already in `template`. Reason: from Build on the session cwd is `worktrees/<id>` (`runner.rs` `try_start`), where the hub-relative `agent_extension` path does not resolve, a 2.17.0 limitation. The hub `agent_extension` field keeps its 2.17.0 hub-relative value for compatibility, and the agent assets (D9) tell agents to apply the inline `text` in a hub brief instead of reading the path. Mode 1 is unchanged (cwd is the project root, path works). A `resolve` error is returned as `Err("extensions invalid:\n- " + errors.join("\n- "))`, with the constant prefix `EXT_INVALID`. In Mode 1 the errors are joined with `"\n"`; a single error gives exactly the 2.17.0 string.

`report` in a hub uses the same `layers` and `resolve` for `required` headings (fresh read, as today), then records revisions (D6). `report` in Mode 1 keeps 2.17.0's template-only check: it calls `extension::template_fragment(stage, &Layer{"project", Dir(root)})` (the same Dir read and `artifact::extension_headings`, agent file never read), so a bad Mode 1 agent file does not newly fail `report`, and the error text is byte-identical. `HUB_SPEC_SECTION` and the `Affected repos` heading at Design stay as they are, appended after the extension fragments.

### D5. Base commit: record and read (R12)

- `worktree::default_branch` becomes `pub(crate)`. New `pub fn base_commit(hub, id, repo) -> Result<String, String>` runs `git -C <worktree> merge-base HEAD origin/<db>`, a 40-hex sha. Right after the worktree is created this is `origin/<db>` itself. For a reused worktree it is the original fork point.
- New `pub fn intent::record_bases(root, id) -> Result<(), String>`. It loads the state and, for each `repos[i]` without `base`, sets `base = worktree::base_commit(...)`. It saves only if something changed. It never overwrites an existing `base`. Both the git output it records and any existing `base` it keeps must match `^[0-9a-f]{40}$`; an existing invalid `base` is an error (`repo <name>: invalid base commit in state.json`) that blocks the run, never passed to git and never silently replaced.
- `crates/app/src/runner.rs::try_start` calls it right after `worktree::prepare(...)?` and before the pre-spawn brief check (D9). An error blocks the run with that reason. No session is running yet, so no agent write races this save. A human gate in the same millisecond is the known `save()` no-lock ceiling.
- Reads: `resolve` reads only `Git{base}` blobs from the base clone's object store (worktrees share it). It never reads `<worktree>/.dtech-aidlc/...` and never reads a ref name, so commits on `aidlc/<id>`, working-copy edits and later origin commits do not change what it reads.
- Without a recorded base (Build driven by hand, no runner), the repo is listed in `extensions.unprepared` and not composed. A stage reported like that goes stale once the base is recorded (D6).

### D6. Revisions, stale, status tolerance (R13 to R15, R21)

- **Record.** In `report`, when `hub_rules` is true, store `st.stages.<s>.extensions = resolved.revisions` (the D3 object without any `text`). This happens before `save`. Mode 1 writes no key.
- **Carry.** `gate_inner` approve and `agent_review` approve copy `extensions` into the new approved entry, as they already do for `policy`. That keeps the badges for approved stages. `reset_from` drops it, the same as other stage fields.
- **Stale.** `fn ext_stale(root, st, s) -> bool` is true only when all of these hold: `hub_rules`, the current stage is `s`, `status == ready`, a recorded `extensions` exists, and either `resolve` now fails or its `revision` differs from the recorded one. The cheap checks run first, so `resolve` runs only for a `ready` hub stage with a record. `// ponytail: ext_stale runs resolve (up to 3 git subprocesses per frozen repo) on every status/next/board poll of a ready hub stage; fine for a few repos, cache by (base, hub file mtimes) if polls get slow.`
  - `status`: the row gets `"ext_stale": true`. When the row has no note, the note is `"stale: extensions changed"`.
  - `brief`: when the current stage is ext-stale, its artifact is added to `stale`, and the existing "Stale, rewrite…" text is appended to `action`.
  - `gate_inner` with `Some(revision)` (board): 409 `stale_revision`.
  - `agent_review` approve: `Err("review evidence is stale: extensions changed since report")`.
  - The CLI `approve` / `decide` without a revision keep the 2.14.0 rule. They do not check artifact changes either.
- **Status tolerance.** `status` calls `brief` for `action`. In a hub, an `Err` that starts with `EXT_INVALID` no longer fails `status`. The output gets `"extension_error": "<message>"` and `action = "Blocked: <message> Fix the extension; no side wins automatically."`. Mode 1 keeps failing as in 2.17.0.
- **Badge brief.** New `pub fn intent::stage_extensions(root, id, stage) -> Result<Value, String>` returns `{stage, recorded, current: {revisions, preview}, changed, errors}`. It uses the stage's layers with the recorded bases and the current hub files.

Storage: `state.json` only (see the open-question answers). Test S15 asserts the key there and the absence of any `extensions` key in `runner.json`.

### D7. HTTP routes (`crates/app/src/monitor/http.rs`)

| Method, path | Modes | Result |
|---|---|---|
| `GET /api/extensions` | hub, Mode 1 | `{mode, hub: {path}\|null, repos: [{name, source, base}], items: [{kind, name, path, hub: {present, revision}\|null, repos: {<name>: {present, revision}}, conflict}], audit: [last 50 lines, newest first]}` |
| `GET /api/extensions/<kind>/<name>` | hub, Mode 1 | `{kind, name, path, standard, hub: {text, revision}\|null, repos: [{name, source, base, text, revision, error}], errors, preview: {<repo or "-">: text}}` |
| `PUT /api/extensions/hub/<kind>/<name>` | hub | body `{"content": string, "revision": string\|null, "dry_run"?: bool}` |
| `PUT /api/extensions/repo/<kind>/<name>` | hub | 403 `repo_layer_read_only`, nothing written |
| `GET /api/intents/<id>/extensions/<stage>` | hub | `intent::stage_extensions` |

- **Mode 1 sources.** The Mode 1 rows are the registry roots with `hub == false` (`home::roots`), read from their working copy (`source: "working-copy"`, `Source::Dir`). In Mode 1 there is no hub, no PUT and no audit.
- **Hub sources.** Hub repo rows are read from `origin/<db>` of the base clone, a local ref with no fetch (`source: "origin/<db>"`, `base` = that sha). They show `error: "no clone yet"` when the clone does not exist.
- **Method table.** `allowed()`: exactly 5 segments `["api","extensions","hub"|"repo",_,_]` gives `"PUT"`; everything else stays `"GET"`. So a PUT to any other shape (for example the 6-segment `/api/extensions/hub/template/../config`) is 405 `method_not_allowed`, first in the check order, and nothing is written. No catch-all PUT rule is added.
- **Routing.** A new `ext_api(path)` predicate accepts `["api","extensions"]` and `["api","extensions",k,n]` when `k`, `n` are in the allow-lists (GET, both modes). `hub_api` also accepts `["api","extensions","hub"|"repo",k,n]` with allow-listed `k`, `n`, and `["api","intents",id,"extensions",stage]` with `valid_id(id)` and a known stage. Everything else is 404, before the token check.
- **Path safety.** The raw target is never percent-decoded (row 8), so `..`, `%2F` and unknown names never reach the filesystem. The PUT handler joins `<hub>/.dtech-aidlc/<agents|templates>/<allow-listed>.md`. It canonicalizes the parent (created if missing) and requires it to stay under the canonical `<hub>/.dtech-aidlc`. It refuses a target that is a symlink (`symlink_metadata`), with 409 `extension_unsafe`.
- **Body cap.** `body_len(head)` and `json_body` take the cap from the request path: `EXT_MAX_BODY = 64 KiB` for `/api/extensions/`, 4 KiB (`MAX_BODY`) for everything else. A larger body is 413 `body_too_large`. `content` larger than `CONTENT_MAX` (32 KiB) gets a 400 field error on `content`. Wrong keys or types give 400 `bad_request`.
- **Write.** `extension::save_hub(hub, kind, name, content, expected, dry_run) -> Result<Value, (u16, &'static str, Vec<String>)>` runs under `static EXT_LOCK: Mutex<()>`:
  1. Compare `expected` with the current hub file revision (null = absent). A mismatch is 409 `stale_revision`.
  2. Trimmed-empty `content` means **delete** the hub file (revision null).
  3. Otherwise validate with D3: the hub layer against the standard headings, plus a hub-vs-repo clash check against every hub repo's `origin/<db>` layer (repos without a clone are skipped). An error is 400 `{"error": "extension_invalid", "errors": [...]}`, and nothing is written.
  4. `dry_run`: return `{errors, preview, revision}` with 200 and write nothing.
  5. Otherwise `util::write_atomic` the file, append the audit line `{"layer":"hub","kind","name","revision","actor":"local","at"}` to `extensions-audit.jsonl` (an append failure is logged without content, the same as `audited()`), and return `{layer, kind, name, path, revision, preview}`.
  `// ponytail: per-process lock; a hand edit or a second process can still race, caught by the revision check and by stage stale marking.`
- **Masking.** Extension content is project-authored markdown and is not masked. No secret, key or token is read or returned by these routes, and responses carry no env value.

### D8. Board assets

- **`assets/ext.js` (new).** Loaded by `index.html` (`<script src="/ext.js" defer>`), served at `/ext.js` and covered by the CSP asset test. It adds an Extensions nav link and `<main id="view-extensions">`. It runs on `/extensions` in Mode 1 and on `/board/extensions` in a hub. `board_page` accepts `["board","extensions"]`, and the `/extensions` path serves `INDEX` only when `ctx.hub` is `None`.
  - Layout as in the mockup: the Hub/Repo tab, a repo select, the Agents (7) and Templates (6) list with H/R marks and a `conflict` tag, the 4 columns, the Validation list, Save, and the Audit list. Every element is built with `createElement` and text goes in through `textContent`.
  - Live validation sends the dry-run PUT, debounced 300 ms. Save is enabled only when `errors` is empty. After Save, the editor shows `Saved · rev <short>` and reloads the audit.
  - In Mode 1 there is no textarea, no Save, no wizard and no PUT call. The view shows the "read-only in Mode 1" note.
- **Expand wizard** (hub only). It mirrors `/dtech-aidlc-expand`: the type (agent instruction / template section / both / none; none shows "Use the standard workflow" and Close), the layer (hub / repo), the target agent and/or stage, the existing content per target, and an example (the expand command's examples).
  - Hub layer: Save calls the same PUT per target. Nothing is sent before the click.
  - Repo layer: a "Copy suggestion" button (`navigator.clipboard.writeText`) and the repo-relative path, with no PUT.
- **`hub.js`.**
  - The D2 banner.
  - On `/board/intent/<id>`, each stage row with `extensions.hub` / `extensions.repo` shows `ext: hub · <short>` / `ext: repo · <short>` buttons. A click opens a `<dialog>` with `GET /api/intents/<id>/extensions/<stage>` (the preview, and a "changed since this stage ran" line when `changed`).
  - `extension_error` from `/api/intents/<id>` is shown as an error callout. The row's `ext_stale` shows the stale note.
- **`get_hub` intents.** `["api","intents",id]` sets the row keys `extensions` and `ext_stale` to null when they are absent, the same as `policy` and `revision`.

### D9. Tamper protection and the runner (R11, R13, R22)

- **`spawn::settings_json`.** The `state` list adds `agents/**`, `templates/**` and `extensions-audit.jsonl`. These become Edit/Write denies on the hub `.dtech-aidlc/`, in every stage. The worktree's repo files stay writable: Build may legitimately change a repo's extensions through its PR, and later stages still read them from the base commit.
- **`runner::try_start`.** `try_start` runs before every spawn, in every stage. After `record_bases` (Build and later only), it calls the new `pub fn intent::check_brief(root, id) -> Result<(), String>` (`brief` without telemetry) for the current stage, whatever it is. So a hub-layer conflict blocks Plan and Design too, not only Build. An `Err` blocks the run with that message before any spawn, and the board shows it as the blocked reason.
- **Agent assets.** In the 7 agent assets, the shared "If the caller provides an `agent_extension` path…" line gets this addition: "In a hub brief, `extensions.layers` lists every layer used. Apply each entry with `kind: agent` from its inline `text` (hub layer first, then repos in order), instead of reading `agent_extension` or any file. Repo text comes from the repo's base commit; never read that repo file from the worktree instead." The loop-manager delegation line and `assets/commands/dtech-aidlc-loop.md` add "and `extensions`" next to `agent_extension`.
- **Expand command.** `assets/commands/dtech-aidlc-expand.md` adds a hub paragraph: the hub layer (`<hub>/.dtech-aidlc/...`, editable on `/board/extensions`), the repo layer (commit/PR in the repo; Build and later read it from the base commit), the order standard → hub → repo, and conflicts as validation errors with no automatic winner. The command stays guidance only.

### D10. Fakes and test seams

- fake-claude mode `probe-env` (D1.a).
- `wait_probe` closure seam (D1.b).
- fake gh `gh.login.predelay` (new, in `tests/fixtures/fake-gh.sh`): in the `auth login --web` branch, `sleep "$(cat __DIR__/gh.login.predelay 2>/dev/null || echo 0)"` **before** the code and URL lines. `github::login_device` blocks until it parses those lines, so `post_login` is still inside `login_device` during the predelay. The existing `gh.login.delay` sleeps after the lines (after `login_device` returned), so it cannot test D1.e and is not used for AC5. The predelay must stay under `DEVICE_WAIT` (15 s in the app crate's tests; core's `cfg!(test)` 2 s does not apply there). Step 5 adds this file change.
- `.dtech-aidlc` made read-only (`chmod 0o500`) to fail `ai::save` (D1.d).
- `worktree::tests::{tmp, remote, github_url, sh}` for `file://` remotes in core unit tests (D5, AC12). They are `pub(crate)` and not visible to `tests/hub.rs`, so AC10/AC11 in `tests/hub.rs` use a small local `file://` helper in that file (`git init --bare` + a seed commit through `std::process::Command`), or move to core unit tests next to `frozen_build`; the builder picks one and says so in the plan.

### D11. Expected deviations from earlier tests (to be listed in the plan)

- `spawn::settings_denies`: three more deny paths (R22).
- Hub brief key-set tests (for example `tests/hub.rs` hub briefs): new `extensions` key. `mode1_next_unchanged` stays unchanged.
- Tests that assert the exact `spec.md: Affected repos: …` text: the `REPOS_HINT` suffix (R8).
- Any hub `status` test that expected `Err` on an invalid extension: now `extension_error` (D6).
- `install.rs` asset checks: the agent and command text additions (D9), if they compare exact text.

Any other changed expectation is a defect, not a deviation.

### D12. Version and docs

- **Version.** `Cargo.toml` workspace version `2.18.0`. `cargo update --workspace` changes only the three workspace crate versions in `Cargo.lock`.
- **`CHANGELOG.md` 2.18.0:**
  - the 5 P2c fixes, including the masking policy;
  - the empty-hub warning (stderr) and the Design hint;
  - the extension layers, the order, the base-commit rule, validation, revisions and stale;
  - `/board/extensions` and the Mode 1 `/extensions`;
  - the endpoints and their caps;
  - `extensions-audit.jsonl`;
  - the new runner denies;
  - the known ceilings (Risks).
- **Other docs.** `docs/runbook.md` (empty hub, extension conflicts and how to fix them, stale after an extension edit, and that a board hub-layer Save is stricter than `next`: it also refuses a clash with every hub repo's `origin/<db>` layer, not only the frozen repos of some intent, so a Save can be refused while every current intent still resolves), `docs/cheatsheet.md` (the endpoints, `/board/extensions`), `docs/project-guidance.md` and `README.md` (the hub layers).

## Diagrams

Use cases:

```mermaid
flowchart LR
  lead([Hub tech lead])
  newbie([New hub user])
  m1([Mode 1 user])
  runner([Hub runner])
  agent([claude -p agent])
  lead --> UC1[Edit hub layer on /board/extensions]
  lead --> UC2[Run Expand wizard]
  lead --> UC3[Read repo layer, copy suggestion]
  lead --> UC4[See ext badges and resolved brief per stage]
  newbie --> UC5[Create task or intent in an empty hub, get the warning]
  m1 --> UC6[Read-only /extensions]
  runner --> UC7[Record base commit at Build start]
  runner --> UC8[Refuse to spawn on extension validation error]
  agent --> UC9[dtech-aidlc next: composed brief]
  agent -. denied .-> UC1
```

`next` with hub and repo layers (Build or later):

```mermaid
sequenceDiagram
  participant A as agent / CLI
  participant I as core::intent::brief
  participant E as core::extension::resolve
  participant H as hub .dtech-aidlc (disk)
  participant G as base clone (git objects)
  A->>I: next(id)
  I->>I: layers(): hub Dir + repo Git{base = st.repos[i].base} per frozen repo
  I->>E: resolve(stage, layers)
  E->>H: read agents/<agent>.md, templates/<stage>.md (escape, UTF-8 checks)
  loop each frozen repo (Deploy order, name)
    E->>G: git ls-tree <base> -- <path>; cat-file -s; cat-file blob <base>:<path>
  end
  E->>E: extension_headings per layer; cross-layer/repo duplicate check (lowercase)
  alt validation errors
    E-->>I: Err([file + heading ...])
    I-->>A: Err("extensions invalid: ...")
  else ok
    E-->>I: Resolved{inputs, fragment, added_headings, entries, revisions}
    I-->>A: brief + template + headings + extensions{layers, revision}
  end
```

Base commit record (Build start) and the read that follows:

```mermaid
sequenceDiagram
  participant R as app runner::try_start
  participant W as core::worktree
  participant I as core::intent
  participant G as git (file:// remote in tests)
  R->>W: prepare(hub, id, frozen) (fetch, worktree add -b aidlc/<id> origin/<db>)
  W->>G: fetch origin; worktree add
  R->>I: record_bases(hub, id)
  I->>W: base_commit(repo) = merge-base HEAD origin/<db>
  I->>I: set repos[i].base only where missing; save state.json
  R->>I: check_brief(hub, id)
  alt Err
    R->>R: block(reason), no spawn
  else Ok
    R->>R: spawn claude -p
  end
  Note over G,I: later origin commits + fetch at Test start: base unchanged, repo layer unchanged
```

`PUT /api/extensions/hub/<kind>/<name>`:

```mermaid
sequenceDiagram
  participant B as ext.js
  participant H as http::route
  participant X as core::extension::save_hub
  participant F as hub .dtech-aidlc
  B->>H: PUT /api/extensions/hub/template/design {content, revision, dry_run?}
  H->>H: 405 table -> Host 421 -> Origin 403 -> allow-list 404 -> bearer 401 -> 415 -> 413/400
  H->>X: save_hub(...)
  X->>X: lock EXT_LOCK; expected revision == current? else 409
  X->>X: validate hub vs standard + hub vs repo origin/<db> layers
  alt errors
    X-->>H: 400 extension_invalid {errors}
  else dry_run
    X-->>H: 200 {errors: [], preview, revision}
  else save
    X->>F: parent canonical under .dtech-aidlc, target not symlink, write_atomic
    X->>F: append extensions-audit.jsonl {layer, kind, name, revision, actor, at}
    X-->>H: 200 {revision, preview}
  end
  H-->>B: response
```

## Acceptance criteria

Every test uses temp dirs and `DTECH_AIDLC_HOME` (R0). Git tests use `file://` remotes: `worktree::tests::remote` in core unit tests, a local helper in `tests/hub.rs` (D10). HTTP tests use the existing in-process `route` helpers. There is no network, no real keychain, no real `claude` and no real `gh`.

| AC | Req | Given / When / Then | Test (suggested location) |
|---|---|---|---|
| AC0 | R0 | Given `~/.dtech-aidlc` stat before the run, when `cargo test --workspace` runs, then existence and mtime are equal after it, and `grep -rn "security \|secret-tool\|api.github.com" tests crates --include=*.rs` shows no real-tool call outside the fakes and keychain backends. | Test stage evidence |
| AC1 | R1 | Given GitHub method B with PAT `ghp_TESTSECRET0000000000001`, profile `apikey` with key `sk-TESTSECRET000000000002` and endpoint bearer `bt-TESTSECRET0000000003`, and fake claude mode `probe-env`, when `ai_test`, `POST /api/settings/ai/test` and `dtech-aidlc-app ai test <p> --json` run, then none of the 3 values appears in the response body, the CLI stdout/stderr, `ai-tests.json`, `runs/` or `ai-test/` files, and each appears only as `…` + last 4 at most. | `runner.rs` test + `crates/app/tests/serve.rs` |
| AC1b | R1 | `util::mask_secrets("a-b", &["".into()]) == "a-b"`; a secret shorter than 12 chars becomes `****`; with nested secrets the longest is masked whole. | `util.rs` unit |
| AC2 | R2 | Given a probe child that runs `sleep` in its group, when `wait_probe` gets a poll closure that returns `Err`, then it returns `Err("probe: …")` and `kill -0 -<pgid>` fails afterwards. | `runner.rs` unit |
| AC3 | R3 | Given 2 profiles with fake probes, when 2 threads run `ai_test` at the same time (barrier), then `ai-tests.json` has both profile keys. Repeat 20 times. | `runner.rs` test |
| AC4 | R4 | Given a profile with a fake-keychain key and a read-only `.dtech-aidlc`, when `delete_profile` runs, then it returns `Err`, `config.json` still lists the profile, and the fake keychain still has the item. Given a writable dir, then the profile and the item are both gone. | `ai.rs` test |
| AC5 | R5 | Given fake gh with `gh.login.predelay = 3` (sleep **before** the code lines, so `login_device` has not returned), when `POST /api/settings/github/login` starts on thread A and the test waits 300 ms, then, while thread A has still not returned (checked with `JoinHandle::is_finished() == false` after each call): `GET /api/settings/github/login` returns in under 1 s with `state: "idle"`, `GET /api/settings/github` returns in under 1 s, and a second POST returns in under 1 s with 409 `sign_in_running`. Thread A then returns 200 with code `AB12-CD34`. This AC must fail on the unfixed 2.17.0 `post_login` (the GET blocks on `LOGIN` for ~3 s); the builder runs it once against the unfixed code and records the failure in the plan. | `http.rs` test |
| AC5b | R5 | Given `gh.login.predelay = 2`, `gh.login.delay = 1`, `gh.login.exit = 0`, when POST starts on thread A and `DELETE /api/settings/github/login` is sent at 300 ms, then the DELETE returns 200 in under 1 s, thread A returns 409 `sign_in_cancelled`, `GET /api/settings/github/login` is `idle`, and 3 s later `gh.active` does not exist (the fake gh child was killed before it could finish). | `http.rs` test |
| AC6 | R6 | Given a hub with `repos.json` `{"repos":[]}`, when `dtech-aidlc task new T`, `dtech-aidlc start X`, `dtech-aidlc start Y --task <t>` and each with `--json` run (stdin not a TTY), then the exit is 0, stderr contains `Add a repo in Settings → Repos`, and `--json` stdout parses as JSON with the same keys as before. Given 1 repo, or a Mode 1 folder, then stderr has no warning. | `tests/hub.rs` CLI |
| AC7 | R7 | `hub.js` contains `Add a repo in Settings → Repos` and `/settings#hub-repos`. `repoBanner([])` builds the banner, `repoBanner([{name:'a'}])` returns null (asset test, string-level). Manual: banner on `/board`, task page and both modals; gone after adding a repo. | `http.rs` asset test + manual |
| AC8 | R8 | Given a hub intent at Design whose spec lacks `## Affected repos`, has it empty, or names `ghost`, when `report design` runs, then the error contains `Settings → Repos`. Given freeze at approve with an unknown repo, then the 409 message contains it. | `intent.rs` unit |
| AC9 | R9 | Given a Mode 1 repo with `agents/dtech-aidlc-designer.md` and `templates/design.md`, when `dtech-aidlc next <id> --json` runs, then stdout equals the golden captured from 2.17.0 in step 7. `grep -n "fn extension(" crates/core/src/intent.rs` finds nothing. All existing tests in `tests/intent_flow.rs`, `tests/artifact.rs`, `tests/mcp.rs`, `tests/e2e.rs` and `tests/hub.rs::mode1_next_unchanged` pass unchanged. Mode 1 `state.json` after `report` has no `extensions` key. Both-files-bad golden (also captured in step 7): with a non-UTF-8 agent file **and** a template with a preamble, `next` fails with exactly the 2.17.0 agent error only, and `report` fails with exactly the 2.17.0 template error (agent file ignored). With only the agent file bad, `report` still succeeds. | `tests/intent_flow.rs` |
| AC10 | R10 | Given a hub with hub-layer `agents/dtech-aidlc-designer.md` and `templates/design.md`, a repo `a` whose `origin/main` has `templates/design.md`, and a task intent hinting `a`, when `next` runs at Plan and Design, then `extensions.layers` lists only `layer: hub` entries with their paths, `template` contains the hub section and not the repo section, and `extensions.repo` is null. | `tests/hub.rs` (local `file://` helper, D10) or core unit test |
| AC11 | R11 | Given repos `a` (Deploy order 1) and `b` (2) frozen with bases recorded, each with a `templates/build.md` section and `a` with an agent file at the base, when `next` runs at Build, then the template order is standard, hub, `a`, `b`, the headings end with the hub then `a` then `b` headings, and `extensions.layers` lists each repo's path, `repo` and `base`, with the `a` agent entry carrying `text`. A hub agent entry carries `text` too. | `tests/hub.rs` (local `file://` helper, D10) or core unit test |
| AC12 | R12 | Given a `file://` remote with `templates/build.md` = `## Base\nx` on `main`, worktree prepared and `record_bases` run, when the test edits the file in the worktree, commits on `aidlc/<id>`, deletes it in the working copy, then commits `## Later\ny` on the remote `main` and runs `prepare` + `record_bases` again, then `repos[0].base` is unchanged and `next` still shows `## Base` and not `## Later`. | `crates/core/src/intent.rs` test (uses `frozen_build`) |
| AC12b | R12 | Given `repos[0].base` edited in `state.json` to `--output=/tmp/x`, `HEAD`, or a 39-hex string, when `next` runs at Build and when `record_bases` runs, then each returns `Err` containing `invalid base commit in state.json`, the base is not replaced, and no file `/tmp/x`-style target (a temp path in the test) is created. | `extension.rs` + `intent.rs` unit |
| AC13a | R13 | Given the same `## Extra` (case-varied `## extra`) in the hub and repo `a`, when `next` runs at Build, then `Err` names both labels and `## Extra`. | `extension.rs` unit |
| AC13b | R13 | The same heading in repos `a` and `b` gives an `Err` that names both repo labels. | `extension.rs` unit |
| AC13c | R13 | A hub template heading `## risks` at Design gives an `Err` that names the hub file and the heading. | `extension.rs` unit |
| AC13d | R13 | A hub template with text before the first `## ` gives an `Err` that names the file and "content before its first ## heading". | `extension.rs` unit |
| AC13e | R13 | An empty hub or repo file (agent or template) gives an `Err` that names the file. | `extension.rs` unit |
| AC13f | R13 | Given the AC13a conflict and a queued intent at Build with fake claude, when the runner ticks, then no call dir is created under fake claude's `calls/`, `runner.json` is `blocked` with the message, and `GET /api/intents/<id>` has `extension_error` (status 200). | `tests/runner.rs` + `http.rs` |
| AC13g | R13 | Given a hub intent queued at **Plan** with a hub `templates/plan.md` that repeats a standard Plan heading (case-varied), when the runner ticks, then no call dir is created under fake claude's `calls/` and `runner.json` is `blocked` with a message naming the hub file and the heading (no worktree is prepared). | `tests/runner.rs` |
| AC14 | R14 | Given a hub intent with Build `ready` after `report`, when the hub `templates/build.md` changes, then `status <id> --json` shows `ext_stale: true` on the Build row, `next` lists the build artifact in `stale`, a board gate with the reported revision returns 409 `stale_revision`, and agent-review approve fails. Given `repos[0].base` set to another commit, the same holds. Given no change, there is no stale. | `intent.rs` + `http.rs` |
| AC15 | R15 | After `report` in a hub, `state.json` `stages.build.extensions.revision` starts with `ext:fnv1a64:`, and `runner.json` (when present) has no `extensions` key. After approve the key is kept in the approved entry. | `intent.rs` test |
| AC16 | R16 | Given a hub with 2 repos, when `GET /api/extensions` runs, then `items` has 7 `agent` and 6 `template` entries with `hub.present` and `repos.<name>.present` flags and `conflict`. `GET /api/extensions/template/design` returns `standard`, `hub`, `repos[]` with `source: "origin/main"` and `base`, and `preview`. Manual: the 4 columns and the label "edit via commit/PR in the repo — read from base commit". | `http.rs` |
| AC17 | R17 | Given serve without a hub and a registered Mode 1 repo with an extension, then `GET /extensions` is 200 HTML, `GET /api/extensions` returns `mode: "repo"` with that root, `PUT /api/extensions/hub/agent/dtech-aidlc-planner` is 404 with nothing written, and `ext.js` renders no Save in repo mode (asset string test: the Save button is built only when `mode === 'hub'`). | `http.rs` |
| AC18 | R18 | A dry-run PUT with a duplicate heading returns 200 with non-empty `errors` and no file and no audit line. A real PUT then returns 200 with `revision`, and `GET /api/extensions` `audit[0]` has that revision. Manual: Save disabled while errors exist. | `http.rs` |
| AC19a | R19 | Without bearer, PUT is 401. With a wrong Origin, 403. With Host `localhost:<port>`, 421. | `http.rs` |
| AC19b | R19 | An invalid template gives 400 `extension_invalid` with `errors`. The file bytes and the audit file are unchanged. | `http.rs` |
| AC19c | R19 | A valid PUT writes `<hub>/.dtech-aidlc/templates/design.md` and appends exactly one line with keys `{layer, kind, name, revision, actor, at}`. | `http.rs` |
| AC19d | R19 | `PUT /api/extensions/repo/template/design` gives 403 `repo_layer_read_only`. `git status --porcelain` in the base clone and the worktree is empty. | `http.rs` |
| AC19e | R19 | `PUT /api/extensions/hub/skill/x`, `/hub/agent/evil`, `/hub/agent/..%2F..%2Fconfig` (5 segments, not allow-listed) each give 404. `PUT /api/extensions/hub/template/../config` (6 segments) gives 405 (D7 method table). In every case no file under `<hub>/.dtech-aidlc` is created or changed and no audit line is written. A symlinked `templates` dir pointing outside gives 409 `extension_unsafe`. | `http.rs` |
| AC19f | R19 | A body over 64 KiB gives 413. `content` over 32 KiB gives 400 field `content`. A stale `revision` gives 409 `stale_revision`. Empty `content` deletes the file and audits `revision: null`. | `http.rs` |
| AC20 | R20 | The `ext.js` wizard code builds the 4 type choices, the layer choice and the target select. Its only `PUT` call sits inside the Save click handler (asset test: a single `'PUT'` occurrence, inside `onclick`). The repo layer path renders "Copy suggestion" and no Save. Manual look. | `http.rs` asset test + manual |
| AC21 | R21 | After `report` + approve of Plan in a hub with a hub agent extension, `GET /api/intents/<id>` stage rows carry `extensions.hub` (non-null) and `extensions.repo` (null). `GET /api/intents/<id>/extensions/plan` returns `preview` containing the hub text and `changed: false`. Manual: badge `ext: hub · <rev>` opens it. | `http.rs` + manual |
| AC22 | R22 | `spawn::settings_json` deny contains `Edit(/<hub>/.dtech-aidlc/agents/**)`, `Write(/<hub>/.dtech-aidlc/templates/**)` and `Write(/<hub>/.dtech-aidlc/extensions-audit.jsonl)` for every stage. | `spawn.rs` unit |
| AC23 | R23 | `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` exit 0. `git diff d691b9f -- Cargo.lock` shows only the three workspace version lines. The plan lists every changed earlier expectation (D11). | Test stage |
| AC24 | R24 | `grep -n '^version = "2.18.0"' Cargo.toml` and `grep -n "2.18.0" CHANGELOG.md` match. `cargo run -q -p dtech-aidlc -- --version` prints `dtech-aidlc 2.18.0`. `grep -n "Settings → Repos\|/board/extensions\|/api/extensions" docs/runbook.md docs/cheatsheet.md` matches, and `grep -n "stricter" docs/runbook.md` finds the hub-Save-vs-`next` note (D12). | Test stage |

## Risks

- **critical (security), masking scope.** R1 masks AI Test output only. A runner session's own log (`runs/<stage>-<n>.log`) is whatever the agent prints, and agents can read their env (a known P2c limit). Masking covers values of at least 1 character; secrets shorter than 12 characters are fully hidden.
- **critical (security), hub-layer tamper via Bash.** The deny rules block Edit/Write, but the session still has `Bash`, so a determined agent can still `echo > <hub>/.dtech-aidlc/agents/x.md`. This is detected, not prevented: the hub file revision changes, so a `ready` stage goes stale (R14), and the change has no `extensions-audit.jsonl` line. Prevention would need OS sandboxing, which is out of scope.
- **critical (security), new write endpoint.** The PUT is the first board write of free-form content. It is mitigated by the allow-list (no free path), no percent-decoding, a canonical-parent check, a symlink refusal, atomic rename, 64 KiB/32 KiB caps, bearer + Origin + Host, and the per-process lock with the optimistic revision. Human review required.
- **critical (behaviour), existing hubs.** Repo layers now join from Build on. A hub whose affected repos already have Mode 1 extensions that clash with the hub layer, or with each other, will block at Build start (runner blocked with the message) where 2.17.0 ran. This is intended ("no side wins"), but it is a visible change: call it out in the CHANGELOG and the runbook.
- **Data, the `state.json` no-lock ceiling.** `record_bases` writes `state.json` from the runner thread. A human gate at the same instant can lose one update (the existing `save()` ceiling). The next `try_start` re-records a missing base.
- **Data, stale ceiling.** Revisions are recorded at `report`. A change made while the stage runs, before report, is not detected (open question 4). Upgrade path: record the revision from the brief at spawn in `runner.json` and compare at report.
- **Data, orphaned key.** If the keychain delete fails after the config save (D1.d), the key item stays in the keychain without a profile. It is audited as `delete_failed`.
- **Data, per-process locks.** `ai-tests.json` (D1.c) and `EXT_LOCK` are per process. The CLI and serve can still race. This is accepted, as for `runner.json`.
- **Compatibility, hub brief and status.** The hub brief gains `extensions`. A hub `status` with an invalid extension now succeeds with `extension_error` instead of failing. Mode 1 is byte-identical (AC9). An empty agent file is now an error in hub and repo layers only.
- **Compatibility, body cap.** The body cap is per path now. The P1 "4 KiB" rule still holds for every route except `/api/extensions/`.
- **Compatibility, Build driven by hand.** A hub Build driven without the runner has no recorded base, so the repo layer is `unprepared` and not composed. The stage goes stale once a base is recorded.
- **Decisions to confirm (human review).** (1) Mode 1 records no revisions and never goes extension-stale. (2) Only a `ready` stage goes stale. (3) The separate `extensions-audit.jsonl`. (4) The D1.d orphan handling (Ok + audit, rather than an error). (5) Hub PUT validation also blocks hub-vs-repo clashes. (6) An empty `content` deletes. (7) The Mode 1 view lives at `/extensions`, not `/board/extensions`. (8) The CLI warning goes to stderr only, and MCP `start` gives no warning. (9) The base is stored in `state.json` `repos[i].base` and written by the runner. (10) Hub briefs carry every agent instruction inline; `agent_extension` keeps its hub-relative value (2.17.0 limitation, unusable from `worktrees/<id>`). (11) A DELETE during a sign-in start cancels it with 409 `sign_in_cancelled`.

## Skills applied

none. No organization skill (brand, security, compliance, UX, architecture) is loaded in this session, and no agent_extension was given. The repo has no `CLAUDE.md` and no `.dtech-aidlc/lessons.md`, so the conventions from P2a to P2c and the mockup were applied as constraints instead.

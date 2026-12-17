# Spec: v3 P2a, hub init, tasks, board and gate approval on the board

Source: `intent.md` (approved), plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (sections P2, "Approve trên hub", "Repo GitHub", "Settings", "Monitor trong app"), `mockup.html`. Builds on P1 (2.14.0). Target version: **2.15.0** (new commands, routes and optional fields; nothing removed). Mode 1 changes are additive only:
- New human gate history entries gain `decision`, `actor`, `revision` and `reason`.
- Approved stage entries gain `revision` (and `policy` only where `gates` exist, so never in Mode 1).
- The JSON output of `dtech-aidlc approve` and `reject` gains one key, `revision`. Every existing key and the text rendering stay the same.
- `registry.json`, `repos.json` and `config.json` in Mode 1 are byte-identical.

Nothing in P2a opens a network connection or spawns `gh`, `git` or `claude`. Every new file write is atomic (`util::write_atomic`) or an append (`settings-audit.jsonl`).

## Requirements

Each requirement traces to the intent's Problem (P) or Outcome (O) and to its numbered success signal (S1..S18).

| ID | Requirement | Traces to |
|---|---|---|
| R1 | `dtech-aidlc init --hub <dir> [--name "<n>"]` creates `<dir>/.dtech-aidlc/config.json` with `name`, `description: ""`, the default `gates`, `max_parallel: 1` and `stage_timeout: "30m"`, and registers `<dir>` once in `registry.json` with `"kind": "hub"`. Running it again adds no second entry and keeps existing values. A registry entry without `kind` loads as a repo. | P (no `init --hub`), S1 |
| R2 | Tasks: `<hub>/.dtech-aidlc/tasks/<id>/task.json` = `{id, title, description, status, repo_hints, intents}`. CLI `dtech-aidlc task new|list|show|done`. Status `New` on create, `Active` when the first intent starts, `Done` only on an explicit user action. | P (no task entity), S2, S4 |
| R3 | An intent started under a task (`start --task <id>`, or the board's "Add intent") stores `task`, `repo_hints[]` (the task's hints unless overridden) and `repos: []` in its state, and its id is appended to the task's `intents[]`. | S3 |
| R4 | A task whose intents are all finished (definition in Design §D6) is reported with `suggest_done: true`; the board shows "Mark Done?". Only `task done` or the board's confirm sets `Done`. | S4, plan decision 2 |
| R5 | The hub `repos.json` uses `{name, github, path?, default_branch?, description}`. Old `{name, url}` entries with a GitHub URL read as `github`; a non-GitHub `url` is a clear error in the hub. Writes validate every field and reject with 400 naming the field. Mode 1 `repos.json` handling and `dtech-aidlc repos` output are unchanged. | P (repos.rs `{name,url}` only), S5 |
| R6 | Settings → Repos lists, adds, edits and deletes repos; each repo shows "not checked". Saving runs the local `path`/`origin` check by reading files only (no process, no network). | S6, plan "Ghi setting" |
| R7 | Settings → Workflow reads and writes `gates` (6 stages, `delegated`/`human`), `max_parallel` and `stage_timeout`; invalid values give 400. P2a only stores `max_parallel` and `stage_timeout`. The policy is enforced:
- On a `human` stage, `intent::agent_review` is refused, so the loop stops and the stage waits for a human (board or CLI).
- On a `delegated` stage, a board decision is refused.
- A policy change never alters a stage that has already started (snapshot, §D7). | P (no gate policy), S7 |
| R8 | Settings → General edits hub `name` and `description`. The name shows in the nav, the tab title and the monitor Repo selector (with the description as its tooltip). In Mode 1 `/settings` shows only Access and Registry. | S8, plan "Menu ngang" |
| R9 | Every hub-scoped settings write (General, Repos, Workflow) appends `{group, key, old, new, actor:"local", at}` per changed key to `<hub>/.dtech-aidlc/settings-audit.jsonl`. A token rotation from `/settings` while a hub is active appends `{group:"access", key:"token", old:null, new:"token rotated"}`; the token value is never written. Port and Registry writes are machine-level and are not in the hub audit. | S9, O ("every write is audited") |
| R10 | In hub mode `/board`, `/board/task/<id>`, `/board/intent/<id>` serve the app page and the nav has a Board link. In Mode 1 those pages, `/api/app`'s hub fields, `/api/tasks*`, `/api/intents/*` and the hub settings groups return 404, and there is no Board link. | S10 |
| R11 | `/board` shows New / Active / Done columns and a New task modal with a repo-hint multi-select from `repos.json`. `/board/task/<id>` lists intents with a Repos column ("waiting for Design" while `repos[]` is empty) and a usage summary computed from existing `/api/usage`, with no new stored data. "Add intent" pre-fills the task's hints. | S11 |
| R12 | `/board/intent/<id>` shows 6 stage columns (artifact link, policy, gate status, revision), Stages and Telemetry tabs, and an audit timeline. A current `ready` stage whose policy is `human` shows the Approval panel (Approve / Reject with reason). | S12 |
| R13 | `POST /api/intents/<id>/gate` `{stage, decision, revision, reason?}` and `dtech-aidlc approve|reject` call the same function, `intent::gate`. Same decision on identical intents gives identical state except `via`, `at` and `origin`. | P (CLI-only gates), S13 |
| R14 | Each human gate decision adds to the intent's `history` entry the fields `decision`, `actor:"local"`, `revision`, `reason` (mapping in §D2). Reject without a non-empty reason is 400 / CLI error with no state change. | S14 |
| R15 | A decision that carries a revision is accepted only if it equals both the reported revision and the artifact's current revision; otherwise 409 and no change. The board always sends one; the CLI may (`--revision`). | S15 |
| R16 | Gate and settings writes: bind `127.0.0.1` only; token compared with `ct_eq` (constant time, unit-tested); rejection order and codes as in the route table (§D9). | S16, O ("security at least as strong as P1") |
| R17 | The token never appears in a URL, served HTML/JS, title, response body (other than the rotate response), audit line or log line other than the startup `#token=` line. | S17 |
| R18 | `cargo test --workspace` and `cargo clippy --workspace` pass; P1 behaviour (`/monitor`, Repo filter, Access, Registry) and Mode 1 CLI gates are unchanged; the real `~/.dtech-aidlc/` is untouched by tests. | S18, Signals preamble |
| R19 | The monitor intents table links a row to `/board/intent/<id>` when the row's repo is the active hub (hub mode only); Mode 1 rows behave as in P1. | plan "Liên kết Board ↔ Monitor", reviewer nit |

## Design

### D0. Files changed

| File | Change |
|---|---|
| `crates/core/src/home.rs` | `Root` gains `pub hub: bool`. `roots()` reads optional `kind` (`"repo"`/`"hub"`; missing = repo; other = error naming `registry.json`). `write_roots()` writes `"kind":"hub"` only for hubs, so repo entries stay byte-identical to P1. `register(home, root, hub: bool)`: a path already registered is returned unchanged (so `install` in a hub never downgrades it); `hub == true` on a path registered as a repo is an error `"<path> is registered as a repo; a hub must be its own folder"`. New `pub fn active_hub(roots: &[Root], pick: Option<&str>) -> Result<Option<Root>, String>` (§D3). |
| `crates/core/src/config.rs` | `load()` also validates, when present: `name` (string, 1..=80 chars, no control chars), `description` (string, ≤ 500), `gates` (object with exactly the 6 stage ids, each `"delegated"` or `"human"`), `max_parallel` (integer 1..=16), `stage_timeout` (`^[1-9][0-9]*[mh]$`, 1m..=24h). New `pub const DEFAULT_GATES`, `pub fn gate_policy(root, stage) -> Result<Option<&'static str>, String>` (None when `gates` is absent, i.e. Mode 1), and `pub fn write(root, &Map)` (the atomic write already inside `set`, factored out and reused by `set`). |
| `crates/core/src/hub.rs` (new) | `init(dir, name) -> Result<Value,String>`; `pub fn find(home, root) -> Option<PathBuf>`: the registered hub whose canonical path is `root` or one of its ancestors, so hub commands also work from subfolders of the hub; `general()/set_general()`, `workflow()/set_workflow()`; `audit(hub, group, key, old, new)` appends one JSONL line. Setting writes return `Err((400, field))` for the HTTP layer. |
| `crates/core/src/task.rs` (new) | `new(root, title, description, hints)`, `list(root)`, `show(root, id)`, `done(root, id)`, `add_intent(root, via, task_id, title, hints: Option<Vec<String>>)`, `suggest_done(root, &task) -> bool`. |
| `crates/core/src/repos.rs` | Keep `Repo`, `load`, `list` (Mode 1) as is. Add `HubRepo {name, github, path: Option<String>, default_branch: Option<String>, description}`, `load_hub(root)`, `list_hub(root)`, `add/edit/delete_hub(root, …) -> Result<(old, new), (u16, &'static str /*field*/)>`, `github_slug(s) -> Option<String>` and `origin_of(path) -> Result<String, String>` (§D8). |
| `crates/core/src/intent.rs` | New `pub fn gate(root, via, id, stage, decision, revision: Option<&str>, reason: Option<&str>) -> Result<Value, GateError>` (§D1). `approve`, `reject`, `decide(approve|reject)` become wrappers over it (`GateError` converts to its message `String`, so their signatures stay). `start(root, via, title, parent, task: Option<(&str, Vec<String>)>)` writes `task`, `repo_hints`, `repos: []` only when `task` is given. `save()` snapshots the current stage's policy (§D7). `agent_review` refuses approve/reject on a stage whose effective policy is `human` (§D7), and keeps `policy` in its approved entry. `log()` takes the extra gate fields. `status(root, Some(id))` adds `task`, `repo_hints`, `repos` and per-stage `policy` and `revision` when present. New `pub fn artifact(root, id, stage) -> Result<Value,String>` returning `{stage, path, revision, text}` for the board viewer. |
| `crates/core/src/lib.rs` | `pub mod hub; pub mod task;` |
| `crates/cli/src/main.rs` | New flags `--hub --name --task --hints --description --revision` in `Args::parse`. New commands `init --hub <dir> [--name]`, `task new "<title>" [--description] [--hints a,b]`, `task list`, `task show <id>`, `task done <id>`; `start … --task <id> [--hints a,b]`; `approve … [--revision r]`, `reject … --note … [--revision r]`; `repos` lists `list_hub` when the cwd is a hub. HELP gets the new lines. Task commands and `start --task` outside a hub fail with `not a hub: run dtech-aidlc init --hub <dir>, then run this inside it`. |
| `crates/app/src/monitor/mod.rs` | `pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST;` used by `TcpListener::bind`. `run(port, hub)` resolves `home::active_hub` once at startup and passes it to `http::serve`; prints `monitor: hub "<name>" → http://127.0.0.1:<port>/board#token=…` (same single token line, board URL instead of monitor) or the Mode 1 line, plus the two-hubs warning (§D3). |
| `crates/app/src/main.rs` | `serve [--port <n>] [--hub <registry name>]`; `dtech-aidlc monitor` takes `--hub` too. |
| `crates/app/src/monitor/http.rs` | `Ctx` gains `hub: Option<home::Root>`. Method table, POST body reading, new routes and handlers (§D9). `Response::field_err(400, field)` → `{"error":"invalid_field","field":"<f>"}`. |
| `crates/app/src/monitor/assets/hub.js` (new, served at `/hub.js`) | Board pages, hub settings groups, nav Board link, hub name in title/nav/Repo selector, monitor row links. DOM built with `createElement`/`textContent` only (CSP has `trusted-types 'none'`). The token is read from the same `sessionStorage` key as `app.js` and sent only in `Authorization`. |
| `crates/app/src/monitor/assets/index.html`, `app.js` | `index.html` loads `/hub.js` after `/app.js` and gets empty containers for board views and the three hub settings groups (hidden by default). `app.js` exposes its `api()` fetch helper and router hook to `hub.js`; `/` routes to `/board` when `/api/app` says hub. The literal `/board` stays out of `index.html` (the P1 test `!INDEX.contains("/board")` stays as is). |
| `assets/commands/dtech-aidlc-loop.md` | One line: when `review` fails with "needs a human decision (gate policy human)", stop the loop and tell the user that the stage waits for a human approval on the board or with `dtech-aidlc approve|reject`. |
| `Cargo.toml` | `version = "2.15.0"`. README/CHANGELOG lines for the new commands. |

MCP is unchanged: no gate tool, `start` takes no task (an intent started by MCP in a hub simply has no `task`).

### D1. One gate function (open question 1)

```rust
pub struct GateError { pub status: u16, pub code: &'static str, pub message: String }
pub fn gate(root: &Path, via: &str, id: &str, stage: &str, decision: &str,
            revision: Option<&str>, reason: Option<&str>) -> Result<Value, GateError>
```

Checks, in order. Each failure returns before any write:

1. `decision` ∈ `approve|reject`, else 400 `bad_decision`. `stage` known, else 400 `unknown_stage`. `reason` trimmed; reject with an empty reason → 400 `reason_required`. A reason over 2000 chars → 400 `reason_too_long`.
2. Load the intent; missing → 404 `no_intent`. Closed → 409 `intent_closed`.
3. **Revision-bound path** (`revision` is `Some`: always from the board, optional `--revision` in the CLI): the stage must be the current stage (409 `not_current_stage`) and `ready` (409 `not_ready`). `expected` = `stages.build.review_revision` for build, else `stages.<s>.revision` (the values `report` stored); `actual` = `review_revision(root, id, s, st)` recomputed from disk now. Accept only if `revision == expected == actual`, else 409 `stale_revision`. This is the same rule `agent_review` uses today.
4. **Policy**: when `via == "board"` and the stage's effective policy (§D7) is `delegated` → 409 `policy_delegated`. CLI and `ask` stay allowed on delegated stages: in P2a there is no runner, so the CLI is the only way to move a hub's Plan..Test forward without the loop, and Mode 1 behaviour must not change.
5. **Legacy path** (`revision` is `None`: the CLI without `--revision`, and `decide`): exactly today's checks (`approve_via`: current and `ready`; `send_back`: reject may target an earlier non-pending stage). Mode 1 CLI behaviour is unchanged.
6. Write: approve → stage entry `{status:"approved", by, origin, at, note?, revision, policy?}` (`policy` copied from the snapshot when present); reject → today's `send_back` reset. Then one history entry (§D2), `save`, the existing `traced` telemetry event (`gate.approved`/`gate.rejected`) with `via`.

Wiring: `approve(…)` = `gate(root,"cli",…, "approve", revision, note)`; `reject` likewise; `decide` passes `via "ask"` and `revision None`; the HTTP handler passes `via "board"` and the body's revision. `GateError` maps to HTTP status in `http.rs`, and to its `message` in the CLI and MCP.

The CLI gets the optional check: `dtech-aidlc approve <id> <stage> --revision <r>`. The revision to pass is printed by `report` and `next` (both already return `revision`; `next` also returns `review_revision`, which is the one to use for build).

### D2. Audit shape (open question 2)

Extend the existing `history` entries; no second list. A gate entry is:

```json
{"at": "...", "action": "approve", "stage": "deploy", "by": "<os user>", "via": "board",
 "origin": "app", "note": "<reason or absent>",
 "decision": "approve", "actor": "local", "revision": "fnv1a64:…", "reason": "<text or null>"}
```

- `at, action, stage, by, via, origin, note`: unchanged existing fields, so every current reader keeps working. `reason` holds the same text as `note`; it exists because the plan's audit shape names it.
- New: `decision` (= `action` for gates), `actor` (always `"local"` for human decisions), `revision` (the supplied revision; on the legacy path, the stored `expected` revision, or `null` if none was stored).
- `via` keeps its current values, mapped to the plan's names: `cli` → cli; `ask` → cli family (a CLI call Claude makes after the user answered); `board` → board (new); `agent-review` → the plan's `delegated`. The existing `agent-review` value is **not renamed**: the loop skill (`assets/commands/dtech-aidlc-loop.md`) and existing state files rely on it. The board timeline shows `agent-review` as "delegated" and `ask` as "cli (ask)". **Reviewer check**: this deviates from S14's literal `via:"delegated"`, on purpose, for compatibility.
- `origin` for `via == "board"` is `"app"`. It is not `util::origin()` of the server process, which would say `claude-session` when `serve` was started from Claude Code.
- `agent_review` entries are left as they are (they already carry `revision` and `by: delegated-agent-reviewer`).
- Equivalence (S13): a CLI decision and a board decision on identical intents differ only in `via`, `origin` and `at` (history entry), and `origin` and `at` (stage entry). `by` is `util::who()` in both, equal when the test sets `DTECH_AIDLC_ACTOR`.

### D3. Hub mode detection and two hubs (open question 3)

- `serve` resolves the active hub **once at startup** via `home::active_hub(roots, flag)`: `--hub <name>` selects that registry entry (an unknown name or a non-hub entry is a startup error); otherwise exactly one hub in the registry is active; with none, Mode 1.
- With two or more hubs and no `--hub`, serve runs in Mode 1 and prints `monitor: several hubs registered (a, b); start with --hub <name> to open a board`. All hubs still show in the monitor Repo selector, labelled with their hub names.
- A hub registered while serve is running takes effect on restart (documented in the startup line and README). If the active hub's folder goes missing, the hub routes return 503 `hub_unavailable`; `/monitor` keeps working.
- CLI hub commands (`task *`, `start --task`, `repos` in a hub) call `hub::find(home, &root)` with the CLI's resolved root (`.`, canonicalized), not a raw cwd string. They then run against the hub path it returns, so they work from any subfolder of the hub. Both use the registry, so the CLI and serve share one source of truth. Other commands keep today's root rule.

### D4. Registry `kind` (open question 4)

A missing `kind` is read as a repo. `"repo"` is a repo, `"hub"` a hub, any other value is a load error naming `registry.json` (P1 rule: invalid content is an error, never rewritten). Writes omit `kind` for repos. `GET /api/settings/registry` rows gain `kind`, and for hubs `hub_name` and `description` read from that hub's `config.json` (left out if unreadable).

### D5. Task id and intent linkage (open question 5)

- Task ids are `t-0001`, `t-0002`, … (lowercase so they pass `util::valid_id` and work as folder names; the mockup's `T-0007` is the same id in display case; the UI shows ids as stored). Next id = highest existing number + 1, at least 4 digits, created with `create_dir` that fails if the folder exists, retried with +1 (same race handling as `intent::start`).
- Intent ids stay slugs; the mockup's `INT-0142` is only illustrative and is not adopted.
- Linkage: `dtech-aidlc start "<title>" --task <id> [--hints a,b]` and `POST /api/tasks/<id>/intents {title, repo_hints?}` both call `task::add_intent`. It checks that the task exists (404 / error) and is not `Done` (409 `task_done`), and that every hint is a `repos.json` name (400 `repo_hints`). It then calls `intent::start(…, Some((task, hints)))`, appends the id to `task.intents`, and sets `status = "Active"` if it was `New`. Hints default to the task's `repo_hints`.
- Known limit (same as intents): no file lock. If the task write fails after the intent was created, the intent keeps its `task` field and `task show` lists it anyway, because `show` merges `intents[]` with a scan for intents whose `task` equals the id.

### D6. "All intents done" (open question 6)

`suggest_done` = status is not `Done`, and `intents` is non-empty, and every intent's `current()` is `done` or `closed`, and at least one is `done`. `done` means every stage is approved or skipped, so Maintain was approved or skipped (plan: "passed Maintain"). A closed (abandoned) intent does not block the suggestion, but a task where every intent is closed is never suggested. `task done` works at any time from `New` or `Active`; `Done` is final in P2a (no reopen). Repeating `task done` on a Done task is a no-op that returns the task.

### D7. Policy snapshot (open question 7)

- **When a stage starts.** A stage is "started" when it **becomes the current stage** in a saved state.
- **Where the snapshot is written.** In `intent::save()`, when `current(st)` is a stage (not `done` or `closed`, which are skipped) and `stages.<cur>.policy` is absent, set `stages.<cur>.policy = config::gate_policy(root, cur)?` if that is `Some`.
- **Which transitions are covered.** Every transition goes through `save()`:
  - `start` opens Plan.
  - Approve, skip or agent-review approve opens the next stage.
  - Reject or back resets a stage. Its entry is rebuilt without `policy`, so it snapshots again when it re-opens.
- **Reads never write.** `next` and `status` do not call `save()`.
- **Unreadable `config.json` fails closed.** `save()` returns the config error and writes nothing, so the transition fails with a clear message. This matches today's rule that invalid config is an error, never ignored. `traced` already calls `config::model_for`, which fails the same way, so this adds no new failure mode.
- **Finished stages keep their policy.** The approve entry built in `gate` and the approve entry built in `agent_review` copy the stage's existing `policy` into the rebuilt entry, so the board shows the policy that applied.
- **Effective policy of a stage.** `stages.<s>.policy` if present; else the current config value (an intent created before the hub had `gates`); else none. None is Mode 1: no policy, and behaviour is unchanged.
- **Enforcement on `human` stages.** `intent::agent_review` with decision `approve` or `reject` on a stage whose effective policy is `Some("human")` fails with `stage <s> needs a human decision (gate policy human); approve or reject it on the board or with dtech-aidlc approve|reject`, and writes nothing. `plan-accept` is not a gate decision and stays allowed. The loop skill (`assets/commands/dtech-aidlc-loop.md`) stops on this error and reports that the stage waits for a human. The skill text gets one line saying so. Mode 1 (policy None) is unchanged.
- **Enforcement on `delegated` stages.** Board decisions are refused (D1 step 4). The CLI stays allowed.
- **Example.** Lowering `deploy` to `delegated` while Deploy is `ready` (snapshot `human`) does not change Deploy. It still needs a human, the board still shows the Approval panel, and `agent_review` on it is still refused.

### D8. `repos.json` path check without network (open question 8)

- The check is **on by default with no setting to turn it off**, and it uses no process and no network. When `path` is given: expand a leading `~/` with `HOME`; it must be absolute and a directory (400 `path`); `<path>/.git` must be a directory (a `.git` file, as in a worktree or submodule, gives 400 `path` "point path at the main clone"); `origin_of(path)` reads `<path>/.git/config` and takes the `url` under `[remote "origin"]` (missing → 400 `path` "no origin remote"); `github_slug(url)` must equal `github`, compared case-insensitively (else 400 `path` "origin is <x>, not <github>").
- `// ponytail:` the config parse ignores `include.path` and `url.insteadOf`; switch to `git config --get` if users report false mismatches.
- `github_slug` accepts `owner/repo`, `https://github.com/o/r[.git][/]`, `http://…`, `git@github.com:o/r[.git]`, `ssh://git@github.com/o/r[.git]`. Owner: `[A-Za-z0-9-]{1,39}`, no leading `-`. Repo: `[A-Za-z0-9._-]{1,100}`, not `.` or `..`.
- Field rules on write: `name` passes `util::valid_id` and is unique; `github` is valid and unique (case-insensitive) and is stored normalized as `owner/repo`; `default_branch` is optional, 1..=100 chars from `[A-Za-z0-9._/-]`, no `..`; `description` is a required non-empty string of at most 500 chars on add/edit. Old entries converted from `url` get `description: ""`, which shows as "add a description".
- Old shape: in `load_hub`, `{name, url}` with a GitHub URL → `github = github_slug(url)`; a non-GitHub URL → error `repos.json: <name>: url <u> is not a GitHub repository; hubs need owner/repo`. A write always stores the new shape.
- `access` is always `"not checked"` in P2a (Check access is P2b).

### D9. HTTP: routes, method table, check order

New routes. **H** = hub mode only (404 in Mode 1). All `/api/*` need the bearer token.

| Route | Methods | H | Handler / result |
|---|---|---|---|
| `/board`, `/board/task/<id>`, `/board/intent/<id>` | GET | H | `INDEX` (id must pass `valid_id`, else 404) |
| `/hub.js` | GET | - | asset (contains no hub data) |
| `/api/app` | GET | - | `{"mode":"repo"}` or `{"mode":"hub","hub":{"root","name","description"}}`. `root` is the hub's **registry name** (`home::Root.name`): the value `root=` filters by and the `repo` field of monitor rows. `name` is the display name from `config.json`. |
| `/api/tasks` | GET, POST | H | list (`suggest_done` per task) / `task::new` |
| `/api/tasks/<id>` | GET | H | `task::show` plus `intents_detail[{id,title,stage,status,repos}]` |
| `/api/tasks/<id>/intents` | POST | H | `task::add_intent(via "board")` |
| `/api/tasks/<id>/done` | POST | H | `task::done` (body `{}`) |
| `/api/intents/<id>` | GET | H | `intent::status` with policy and revision per stage, `history`, `task`, `repo_hints`, `repos` |
| `/api/intents/<id>/artifacts/<stage>` | GET | H | `intent::artifact` (text shown in a `<pre>` via `textContent`) |
| `/api/intents/<id>/gate` | POST | H | `intent::gate(via "board")` |
| `/api/settings/general`, `/repos`, `/workflow` | GET, PUT | H | hub settings (§D10) |
| `/api/settings/access`, `/registry` | GET, PUT | - | P1, plus the token-rotated audit line in hub mode and the registry `kind` fields |

Method table: each path pattern lists its allowed methods; anything else is 405 with `Allow` set to that list (the gate route answers `Allow: POST`). Unknown paths keep P1's rule (GET → 404, other → 405 `Allow: GET`). Body handling changes in three places:
- `put_body_len` becomes `body_len` and reads bodies for both PUT and POST.
- In `route()` row 5, the rule "a non-PUT carries no body" becomes "a GET carries no body". `!put && lens.iter().any(|v| *v != "0")` becomes `method == "GET" && …`, and `put && lens.len() > 1` becomes `(put || post) && lens.len() > 1`. GET with a non-zero Content-Length stays 400, as in P1.
- `json_body` is used for both methods.

POST, like PUT, must carry exactly one `Origin` equal to `http://127.0.0.1:<port>`.

Revision shown and posted by the board: for `build` it is `stages.build.review_revision` (plan plus implementation). For every other stage it is `stages.<s>.revision`. `GET /api/intents/<id>` returns this value as each stage row's `revision`, which is the `expected` value of D1 step 3.

Check order (P1 order kept, then the new steps): head rules 400/431/408 → method 405 → Host/Content-Length/Transfer-Encoding 400 → Host 421 → Origin/Sec-Fetch-Site 403 (and POST/PUT without our single Origin 403) → path/mode 404 → token 401 (503 if the token file is unreadable) → Content-Type 415 → Content-Length 400/413 (`MAX_BODY` stays 4096) → JSON object with exactly the allowed keys and types 400 → handler (404 `no_intent`/`no_task`, 409, 400 field errors) → 200.

**Reviewer check**: a bad Host stays **421 `host_rejected`** (the P1 contract and its tests), where S16's wording says 403 for "bad Origin or Host". Bad Origin is 403.

Gate body: exactly `stage` (string), `decision` (string), `revision` (non-empty string) and optional `reason` (string or null). Unknown or missing keys, or wrong types, give 400 `bad_request`. 200 returns the core result plus `revision`.

Mode 1 route surface: P1's routes and answers are unchanged; the new H routes answer 404 to GET and to a well-formed POST/PUT, and 405 to a method not in their table.

### D10. Hub settings API

- `general`: GET `{name, description}`; PUT exactly `{name, description}` (rules in D0 config row; field errors → 400 `invalid_field`).
- `repos`: GET `{repos:[{name, github, path, default_branch, description, access:"not checked"}]}`; PUT exactly one of `{"add": repo}`, `{"edit": {"name": "<current>", "repo": repo}}`, `{"delete": "<name>"}`. One repo per request keeps bodies under `MAX_BODY`. Returns the new list. An unknown name in edit/delete → 404 `no_repo`. Deleting a repo still named in a task's or intent's hints is allowed; those hints then show as "removed" on the board.
- `workflow`: GET `{gates, max_parallel, stage_timeout}`; PUT exactly those three keys with full values; 400 `invalid_field` names `gates.<stage>`, `max_parallel` or `stage_timeout`. The Workflow UI explains:
  - `human` = the loop stops at this stage and a person approves on the board or CLI (agent review is refused).
  - `delegated` = the loop's agent review decides (board approval is refused).
  - Changes apply only to stages that have not started.
- Audit (R9): after a successful write, one line per changed key. `group` ∈ `general|repos|workflow|access`; `key` is `name`, `description`, `<repo name>`, `gates.<stage>`, `max_parallel`, `stage_timeout`, or `token`; `old`/`new` are the JSON values (repo objects, `null` for add/delete). A write that changes nothing appends nothing. If the audit append fails after the config write, the response is still 200, the failure goes to stderr without values, and this is a known limit.

### D11. Board UI (`hub.js`)

Follows `mockup.html` figures (board, task, intent). Columns New/Active/Done from `GET /api/tasks`; a Done-suggest banner "All intents finished Maintain — Mark Done?" with Confirm → `POST /api/tasks/<id>/done`. Task page: intents table (Repos: `repos[]` joined as `name +N`, or "waiting for Design"); usage summary = the sum of `GET /api/usage?root=<hub>&trace=<intent>` over the task's intents (client side, no new data). Intent page: 6 columns from `GET /api/intents/<id>`; Stages tab; Telemetry tab from `/api/events?root=<hub>&trace=<id>` and `/api/usage?root=<hub>&trace=<id>`; audit timeline from `history`; the Approval panel when `stage == current && status == "ready" && policy == "human"`. It posts the revision the page showed; on 409 `stale_revision` it shows "The artifact changed since this page loaded. Reload to review the new revision." Monitor intents rows whose `repo` equals the active hub root become links to `/board/intent/<id>` (R19).

## Diagrams

```mermaid
flowchart LR
  subgraph cli["crates/cli main.rs"]
    C1["init --hub / task * / start --task"]
    C2["approve / reject [--revision]"]
  end
  subgraph app["crates/app monitor"]
    M["mod.rs run(port, hub)<br/>BIND 127.0.0.1"]
    H["http.rs route()<br/>method table, Host, Origin, ct_eq token"]
    J["assets hub.js + app.js"]
  end
  subgraph core["crates/core"]
    HOME["home.rs<br/>Root.hub, register, active_hub"]
    HUB["hub.rs<br/>init, find, general, workflow, audit"]
    TASK["task.rs<br/>new, list, show, done, add_intent"]
    INT["intent.rs<br/>gate(), start(task), save() snapshot"]
    REPOS["repos.rs<br/>load_hub, add/edit/delete_hub, origin_of"]
    CFG["config.rs<br/>gates, max_parallel, stage_timeout, gate_policy"]
  end
  C1 --> HUB & TASK
  C2 --> INT
  M --> HOME
  M --> H
  J -->|fetch with Authorization| H
  H --> TASK & INT & HUB & REPOS & HOME
  TASK --> INT & REPOS
  HUB --> CFG & HOME
  INT --> CFG
```

```mermaid
sequenceDiagram
  participant B as Browser hub.js
  participant H as http.rs route()
  participant I as intent::gate
  participant FS as hub .dtech-aidlc/intents/id
  B->>H: POST /api/intents/id/gate {stage, decision, revision, reason}
  H->>H: 405 / 421 / 403 / 404 / 401 / 415 / 413 / 400 checks
  H->>I: gate(hub, "board", id, stage, decision, Some(revision), reason)
  I->>FS: load state.json
  I->>I: current+ready? policy != delegated? revision == expected == actual?
  alt any check fails
    I-->>H: GateError 409/404/400 (no write)
  else ok
    I->>FS: stage entry + history {decision, actor:local, via:board, revision, reason}
    I-->>H: {id, stage, status, next, revision}
  end
  H-->>B: JSON
  Note over I: dtech-aidlc approve/reject call the same gate() with via "cli"
```

```mermaid
stateDiagram-v2
  [*] --> New: task new / POST /api/tasks
  New --> Active: first intent started (task::add_intent)
  New --> Done: task done (user)
  Active --> Active: more intents
  Active --> Done: task done / board Confirm (suggest_done shown when all intents done or closed, at least one done)
  Done --> [*]
```

## Acceptance criteria

All tests run with a temp `DTECH_AIDLC_HOME` and temp hub/repo dirs. "No state change" means `state.json`, `task.json`, `config.json`, `repos.json` and `settings-audit.jsonl` are byte-identical before and after.

**Hub and registry**

- AC1 (R1): Given an empty temp home, when `dtech-aidlc init --hub <tmp>/hub --name "Payments Hub"` runs twice, then `<hub>/.dtech-aidlc/config.json` has `name:"Payments Hub"`, `description:""`, `gates` = plan..test `delegated` and deploy/maintain `human`, `max_parallel:1`, `stage_timeout:"30m"`; `registry.json` has exactly one entry for the hub, with `"kind":"hub"`; the second run exits 0 and changes neither file. (`tests/registry.rs`)
- AC2 (R1): Given a P1 `registry.json` whose entries have no `kind`, when `home::roots` loads it, then every root has `hub == false`, and writing it back leaves the bytes unchanged. Given `"kind":"other"`, `roots` errors naming `registry.json`. Given a path registered as a repo, `init --hub` on it fails with "registered as a repo". (unit, `home.rs`)
- AC3 (R1/D3): `active_hub` table: 0 hubs → None; 1 hub → that hub; 2 hubs and no pick → None (and serve prints the "several hubs" line); `--hub b` → b; `--hub` with an unknown name or a repo → error. (unit)

**Tasks**

- AC4 (R2): In a hub, `task new "Refunds" --hints payments-api` creates `tasks/t-0001/task.json` = `{"id":"t-0001","title":"Refunds","description":"","status":"New","repo_hints":["payments-api"],"intents":[]}`; a second task is `t-0002`; `task list --json` and `task show t-0001 --json` return it. `task new ""` fails "a title is required". `--hints nope` fails naming `nope` and `repos.json`, and creates no folder. Outside a hub, `task list` fails "not a hub". (`tests/hub.rs`, new)
- AC5 (R3): When `start "Refund API" --task t-0001` runs, then the intent `state.json` has `task:"t-0001"`, `repo_hints:["payments-api"]`, `repos:[]`, and `task.json` has `status:"Active"` and `intents:[<id>]`. `--hints ledger` overrides the hints. A `start` without `--task` writes no `task`/`repo_hints`/`repos` keys (Mode 1 state shape unchanged). Starting into a Done task fails with `task_done` / 409.
- AC6 (R4): Given a task with two intents, when one is `done` (all stages approved/skipped) and one is at Test, then `GET /api/tasks` has `suggest_done:false`; after the second is `closed`, `suggest_done:true`; status is still `Active`. Then `task done t-0001` → `Done` (CLI path), and on a twin task `POST /api/tasks/t-0002/done {}` → 200 `Done` (board path). A task whose only intent is closed → `suggest_done:false`.

**Repos and settings**

- AC7 (R5): Unit table for `repos::add_hub` returning `(400, field)`: `github:"acme"` → `github`; `github:"-x/y"` → `github`; a duplicate `github` differing only in case → `github`; a duplicate `name` → `name`; a non-existent `path` → `path`; empty `description` → `description`; `default_branch:"a..b"` → `default_branch`. `load_hub` of `{"name":"a","url":"https://github.com/acme/a.git"}` → `github:"acme/a"`; of `{"name":"b","url":"https://gitlab.com/x/b"}` → error containing "not a GitHub repository". `dtech-aidlc repos` in a Mode 1 repo prints the same output as 2.14.0 for the existing `tests/repos.rs` fixtures.
- AC8 (R6/D8): Given a temp dir with `.git/config` holding `[remote "origin"] url = git@github.com:Acme/Pay.git`, `add_hub {github:"acme/pay", path:<dir>}` succeeds; with `github:"acme/other"` → 400 `path`; with `.git` as a file → 400 `path`. `grep -n "Command" crates/core/src/repos.rs crates/core/src/hub.rs crates/core/src/task.rs` returns nothing, and `grep -rn "TcpStream\|UdpSocket\|reqwest\|ureq" crates/core/src` returns nothing (no process or network on save). `GET /api/settings/repos` rows all have `access:"not checked"`.
- AC9 (R7/D7): `PUT /api/settings/workflow` with `gates.build:"auto"` → 400 `{"error":"invalid_field","field":"gates.build"}`; `max_parallel:0` → field `max_parallel`; `stage_timeout:"30"` → field `stage_timeout`; a missing stage key → `gates`. Policy snapshot: given an intent whose Deploy is `ready` with snapshot `policy:"human"`, when workflow sets `deploy:"delegated"`, then `GET /api/intents/<id>` still shows Deploy `policy:"human"`, and a board approve with the current revision → 200. Given a fresh intent at Deploy *after* the change, its snapshot is `delegated` and a board approve → 409 `policy_delegated`. After the Deploy approve, the approved stage entry still has `policy:"human"`. Snapshot edge cases:
- A `save()` on a `done` or `closed` intent writes no `policy`.
- With `config.json` made invalid, a CLI approve fails with the config error and `state.json` is unchanged.
- In Mode 1 (no `gates`), no stage ever gets a `policy` key.
- AC9b (R7, human policy vs agent review): Given a hub intent at Design `ready` with snapshot `policy:"human"` (workflow set `design:"human"` before Design opened), `dtech-aidlc review <id> design approve <rev>` (and `reject <rev> --note x`) exits non-zero with "needs a human decision (gate policy human)". `state.json` is unchanged and Design stays `ready`. A board approve or `dtech-aidlc approve <id> design` then succeeds. With a `delegated` snapshot, the same `review` approves. In Mode 1 (no `gates`), `review` behaves as in 2.14.0: the existing `tests/intent_flow.rs` agent-review tests pass unchanged. `assets/commands/dtech-aidlc-loop.md` contains the stop-and-wait instruction for this error.
- AC10 (R8): `PUT /api/settings/general {"name":"Pay Hub","description":"d"}` → 200, and `GET /api/app` returns `hub.name:"Pay Hub"`; `hub.js` sets `document.title` and the nav label from it (asset test: `hub.js` contains `document.title` and uses `textContent` for the name); `GET /api/settings/registry` row for the hub has `kind:"hub"`, `hub_name:"Pay Hub"`, `description:"d"`, and `hub.js` uses `hub_name`/`description` for the Repo selector option text and `title`. Name `""` or over 80 chars → 400 field `name`. In Mode 1, `GET /api/settings/general|repos|workflow` → 404, and the settings view test `settings_view_is_mode1_subset` still passes.
- AC11 (R9/R17): After a General write that changes only `name` (same `description`), one Repos add and a Workflow write that changes only `gates.deploy`, `settings-audit.jsonl` has exactly 3 lines (keys `name`, `<repo name>`, `gates.deploy`), each parsing as `{group,key,old,new,actor:"local",at}`. After a rotate through `PUT /api/settings/access` in hub mode, the last line is `{"group":"access","key":"token","old":null,"new":"token rotated",…}`. Searching the audit file, every gate/settings response body (except the rotate response) and captured stderr for the old and new token values finds nothing. A port change or registry remove appends no audit line.

**Board routes**

- AC12 (R10): Route table, hub ctx: GET `/board`, `/board/task/t-0001`, `/board/intent/x` → 200 `text/html`; `/board/task/BAD..` → 404. Mode 1 ctx: the same three → 404; GET `/api/tasks` → 404; well-formed POST `/api/intents/x/gate` → 404; GET `/api/app` → `{"mode":"repo"}`; `INDEX` does not contain `/board` (existing assertion kept). `hub.js` adds the Board link only when `mode == "hub"` (asset test).
- AC13 (R11/R12): Asset tests: `hub.js` contains the strings `New`, `Active`, `Done`, `Mark Done?`, `waiting for Design`, `/api/usage`, `Approval`, `/gate`, `revision`, and no `innerHTML`/`outerHTML`/`insertAdjacentHTML`/`document.write`. `GET /api/intents/<id>` returns 6 stage rows, each with `stage`, `status`, `artifact`, `policy`, `revision`, plus `history`. For a reported build stage, `revision` equals `stages.build.review_revision`; for other stages it equals `stages.<s>.revision`. Posting that value approves (route test on a git-backed temp hub for build). Manual: open `/board`, a task and an intent in a browser and compare against `mockup.html` (columns, modal with repo-hint chips, Approval panel on a ready human stage); record in the test report.
- AC14 (R19): `GET /api/app` `hub.root` equals the hub's registry name (route test: registry name `payments-hub`, config name `Payments Hub` → `root:"payments-hub"`, `name:"Payments Hub"`). In hub mode, `hub.js` turns monitor intents rows whose `repo` (the registry name) equals `hub.root` into links to `/board/intent/<id>` (asset test on the code path); in Mode 1, `app.js` row behaviour is unchanged (existing tests pass).

**Gate**

- AC15 (R13/D2): Given two identical temp hubs with one intent each at Deploy `ready` (policy `human`) and `DTECH_AIDLC_ACTOR=tester`, when hub A runs `dtech-aidlc approve <id> deploy --revision <r> --note ok` and hub B posts `{"stage":"deploy","decision":"approve","revision":"<r>","reason":"ok"}`, then the two `state.json` files are equal after removing `at`, `via` and `origin` from the stage entry and from the last history entry; `by` is `"tester"` in both; A's entry has `via:"cli"`, `origin` ∈ `terminal|claude-session`; B's has `via:"board"`, `origin:"app"`. The same holds for `reject` with a reason. A code-review check confirms `approve`, `reject`, `decide` and the HTTP handler all call `intent::gate`.
- AC16 (R14): The last history entry after a board approve contains `decision:"approve"`, `actor:"local"`, `via:"board"`, `revision:"<r>"`, `reason:"ok"`, `at`. `POST … {"decision":"reject","reason":"  "}` → 400 `reason_required`, no state change; the CLI `reject` without `--note` still fails as in 2.14.0.
- AC17 (R15): Given the board loaded revision `r1`, when `design.md` is edited (now `r2`, not reported) and `r1` is posted, then 409 `stale_revision` and no state change; CLI `approve <id> design --revision r1` fails the same way with no change; CLI `approve <id> design` without `--revision` keeps 2.14.0 behaviour (approves).
- AC18 (R12/R16): Gate route status table (hub ctx, valid token/Origin/Content-Type unless the row says otherwise). Every non-200 row leaves no state change:

| Request | Expected |
|---|---|
| no `Authorization` | 401 |
| wrong token | 401 |
| `Origin: http://evil.example` | 403 |
| POST with no `Origin` | 403 |
| `Host: localhost:<port>` | 421 |
| GET or PUT on the gate route | 405, `Allow: POST` |
| `Content-Type: text/plain` | 415 |
| `Content-Length: 5000` | 413 |
| body `nope!` / `[]` | 400 |
| unknown key `{"stage":"deploy","decision":"approve","revision":"r","x":1}` | 400 |
| `stage:"ship"` | 400 |
| `decision:"maybe"` | 400 |
| missing or empty `revision` | 400 |
| intent id not found | 404 |
| stage not current (e.g. `design` while at deploy) | 409 `not_current_stage` |
| current stage `pending` (not reported) | 409 `not_ready` |
| stage policy `delegated` | 409 `policy_delegated` |
| stale revision | 409 `stale_revision` |
| valid approve | 200 |

**Security and build**

- AC19 (R16): A unit test of `ct_eq` covers equal, different same-length, different length and empty inputs. `monitor::BIND == Ipv4Addr::LOCALHOST`, and the `crates/app/tests/serve.rs` spawn test asserts the startup line starts with `monitor: ` and contains `http://127.0.0.1:`.
- AC20 (R17): `token_stays_in_the_header` passes and is extended to `hub.js`; `assets_are_csp_safe` covers `hub.js`; `token_only_in_rotate_response` is extended with every new GET route and every new POST/PUT (valid and invalid) and finds the token in none.
- AC21 (R18): `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` exit 0; every P1 test in `crates/app/src/monitor/http.rs` and `crates/app/tests/serve.rs` passes unchanged, except for the documented edits (`register` and `Root` literals gain `hub`); `tests/intent_flow.rs` Mode 1 gate tests pass unchanged; `dtech-aidlc --version` prints `2.15.0`. CLI `approve`/`reject` `--json` output for Mode 1 equals 2.14.0's plus the single `revision` key.
- AC22 (R18, real home untouched): the Test stage records, before and after `cargo test --workspace`, the output of `test -e ~/.dtech-aidlc && stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token 2>/dev/null || echo absent` (on Linux, `stat -c %Y`). The two outputs are identical, and both appear in the test report.

## Risks

- **Critical: the gate authority moves to the browser.** Anyone holding the local token can approve Deploy/Maintain. Mitigations: 127.0.0.1 bind, single token in `0600`, exact Origin, bearer token in the header only, revision binding, board refused on delegated stages, and the audit records `via:"board"`, `origin:"app"`. The token boundary toward spawned agents (no token in the env, deny rules) is P2b; in P2a nothing is spawned. Needs human review of D1 and D9.
- **Critical: CLI stays allowed on delegated stages** (D1 step 4). A human with a terminal can approve a stage the hub delegates to the loop. This is deliberate, for P2a without a runner and for Mode 1 parity. Reviewer to confirm.
- **Critical: policy snapshot integrity** (D7). The snapshot is written by `save()`. An intent saved by a pre-2.15 binary has no snapshot, and the current config fills in. Reject/back re-snapshot, so a human who rejects a stage gets the current policy for its next run. Accepted: rejecting already needs a human. An unreadable `config.json` fails closed and blocks transitions until it is fixed; this is deliberate, so a broken config cannot silently drop a `human` gate.
- **Critical: the `human` policy now blocks `agent_review`** in hubs. A loop running on a hub stops at every `human` stage and waits for a board or CLI decision. This is the intended behaviour. Mode 1 is unaffected because it has no `gates`. A 2.14.0 binary would not enforce it, so a mixed-version setup is not supported for hubs.
- **Information: 404 before 401** tells an unauthenticated local client whether the server is in hub mode, because hub routes answer 404 in Mode 1 and 401 in hub mode. This is the same ordering pattern as P1. The listener is loopback-only and nothing sensitive leaks, so it is accepted.
- **Compatibility: `via` values not renamed** (`agent-review` ≠ `delegated`, `ask` kept) and **Host stays 421**. Both deviate from the intent's literal wording (S14, S16) and need a reviewer to accept.
- **Compatibility: `Root` and `register` signatures change.** Every `Root { … }` literal and `register` call (CLI install, tests) must be updated in the same step. Registry repo entries stay byte-identical; a 2.14.0 binary reading a 2.15.0 registry ignores `kind`, so it sees the hub as a normal root, which is harmless.
- **Data: no file locks** (existing known limit). CLI and board deciding the same gate at the same moment can race; revision binding narrows but does not close it. Task `intents[]` can miss an id if the task write fails; `show` repairs the view by scanning.
- **Data: settings audit append after the config write** is not atomic with it. A failed append is logged to stderr without values.
- **Build stage in a hub**: `review_revision` for build needs a git work tree; a non-git hub cannot report Build until P2b adds worktrees. Out of scope; noted for P2b.
- **Path check limits**: reading `.git/config` ignores `include`/`insteadOf`, so false mismatches are possible (`ponytail:` note in code).
- **Body limit**: `MAX_BODY` 4096 caps reasons and descriptions (by design: one repo per request).
- No regulated data is involved.

## Skills applied

- `ponytail:ponytail` (loaded for this session by the hook): reuse `ct_eq`, `json_body`, `keys`, `write_atomic`, `traced`, `send_back`, `review_revision`; one new core function for gates; snapshot in the single `save()` choke point; read `.git/config` rather than adding a process or a crate; no new dependencies; one new asset (`hub.js`); `ponytail:` notes on deliberate ceilings.
- No organization brand, security, compliance or UX skill is installed in this repo. Security constraints come from the P1 contracts (`http.rs` check order, `token_stays_in_the_header`, CSP) and the plan's "Approve trên hub" §5 and "Settings" sections.

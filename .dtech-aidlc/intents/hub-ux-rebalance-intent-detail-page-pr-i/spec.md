# Spec: Hub UX: rebalance intent detail page (PR info up top), admin menu to install/update tools (gh, claude, Rust, Node SDKs), and clear error display for blocked intents

Source: [intent.md](intent.md). Scope: the hub web UI (`crates/web`), the hub API adapter (`crates/web/src/monitor/http.rs`), and small additions to `crates/core` (`runner`, `runner_loop`, `intent`, `task`, and one new module `toolbox`). There is no change to `deploy/Dockerfile`, `deploy/compose.yaml`, the CSP, the retry policy or the runner's timeout behaviour.

The work splits into three independent slices. Each slice can ship as its own PR and leaves the gate green.

| Slice | Deliverable | Signals | Depends on |
|---|---|---|---|
| **A** | Intent page layout: PR/CI strip in the header, rebalanced columns | 1, 2 | none |
| **B** | Blocked-intent explanation, block history entries, full reason on the board card | 6, 7, 8 | none (B's callout sits in A's main column, but works with today's layout too) |
| **C** | Settings → Admin → Tools: versions, and a one-click Rust toolchain update | 3, 4, 5 | none |

Suggested build order: **A → B → C**. A is the smallest and touches only `board.rs`. B touches the runner, which has the widest blast radius, so it should be reviewed on its own. C adds a new API surface that runs processes, so it is the riskiest and goes last.

### Decisions on the open questions

No human was available to answer Q1–Q6. Each one is decided below with the most conservative default that still meets the signals. **A human may overturn any of these at spec review.** Each is marked so it can be found.

| # | Question | Decision (default, reviewable) | Rationale |
|---|---|---|---|
| Q1 | Tools in the first slice | **Listed with versions:** `gh`, `claude`, `node`, `npm`, `rustc`, `cargo`. **Not listed:** Chromium, the wasm target, cargo-leptos, Tailwind, wasm-bindgen, binaryen. The Rust action installs the wasm target as part of the toolchain. | These six are the ones the intent names (signal 3). The others are build-stage copies pinned to the image. Listing them adds no action, so they can wait for a later slice. |
| Q2 | Rights for install/update | **No root, no sudo, no image change.** Only the **Rust toolchain** (through `rustup`) is managed in the first slice. `/opt/rustup` and `/opt/cargo` already belong to `aidlc` (`deploy/Dockerfile:83`). `gh`, `node` and `npm` (root-owned apt) and `claude` are **read-only**. They show their version and the hint "Comes with the image. Change it in deploy/Dockerfile and rebuild." | Rust is the one tool the `aidlc` user can update in place without new rights. Its effect is immediate (`rustc`/`cargo` in `/opt/cargo/bin` are rustup proxies), so signal 4 is met. **Claude is read-only on purpose.** The image turns auto-update off (`/etc/claude-code/managed-settings.json`, `DISABLE_AUTOUPDATER=1`). A user-level `claude install` would land in `~/.local/bin`, which is not on `PATH`. The runner resolves `Tools.claude` once at startup (`monitor/mod.rs:36`), so using it would also need a `claude_bin` config change and a restart. That changes the agent binary for every session, which is **critical**, and it can be its own follow-up intent. |
| Q3 | Persistence | **Rust updates live in `/opt/rustup`.** They survive a container **restart**. They do **not** survive a **recreate** (`compose up --build`, a new image), which goes back to the image toolchain (`RUST_TOOLCHAIN`). The page says so. The record of each update persists in the hub's settings audit (machine DB on `/data`). | This **differs from the caller's guidance** to use `/home/aidlc`. Moving `RUSTUP_HOME` under `/home/aidlc` needs an image `ENV` change and a first-start seeding step, and it would change the toolchain path for every runner session. A recreate that returns to the pinned image toolchain is also a safe, simple rollback. Overturn option: set `RUSTUP_HOME=/home/aidlc/.rustup` and `CARGO_HOME=/home/aidlc/.cargo` in the image and seed them in `entrypoint.sh`. That would be a separate, image-level change. |
| Q4 | Who is admin | **The holder of the hub's access token.** The new routes go through `http::route` like every `/api` route: exactly one `Authorization: Bearer <token>` checked with `ct_eq` against the token file, and for POST exactly one `Origin` equal to `http://127.0.0.1:<port>` (`check`). The token is never in a cookie, so cross-site requests cannot carry it. The routes are hub-only (`hub_api`). There are no roles. | This is how every Settings write is guarded today (`put_access`, `put_github`, `post_ai_login`). Adding a second mechanism would be inconsistent. |
| Q5 | Repeated blocks | **Shown, never acted on.** Each block adds a history entry (reason, stage, time). The page counts them. `runner::retry`, `decide` and `stage_timeout` are unchanged. | The intent asks for clear display. Changing the retry policy would change runner behaviour the intent puts out of scope. |
| Q6 | The `implement-again` loop | **Display only.** The block explanation names the stage and timeout, and adds a fact when the Build plan was accepted more than once ("each session started again from plan review"). Nothing in `decide`, `build_pass2_due` or the timeout is changed. | Out of scope in the intent. The fix belongs to a separate runner intent. |

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| **Slice A: intent page layout** | | |
| R1 | **PR strip in the header.** `IntentHeader` renders, under the title and meta line, a `PrStrip` element (`<section id="intent-prs" aria-label="Pull requests">`) when `repos` is non-empty. It has one item per repo, in deploy order, with: the repo name, the PR cell (`pr_cell`, unchanged: link `#<n> <state>` with `target="_blank" rel="noopener noreferrer"`, `no PR`, or `unavailable` with the reason as `title`) and the CI cell (`Badge` of `ci`, or `—`). When `repos` is empty, nothing is rendered: the rail's "Affected repos: chosen at Design" stays the only note. | Problem 1. Outcome 1. Signals 1, 2 |
| R2 | **Page order.** The page is rendered by an extracted `IntentPage { s, reload, telemetry }` component, so it can be server-rendered in tests. Its DOM order is: `IntentHeader` (with `PrStrip`), `Stepper`, the `extension_error` callout, then the Stages or Telemetry view. The PR strip therefore comes before the artifact tabs at every width. | Signal 2 |
| R3 | **Balanced columns.** In `StagesTab`: (a) the rail order becomes `AffectedRepos`, `RunnerPanel`, `WipPanel`, `Audit`, so the PR/CI detail table is first; (b) the artifact panel body in `ArtifactTabs` gets a bounded height with its own scroll (`max-h-[70vh] overflow-auto`), so a long artifact no longer stretches the main column far past the rail; (c) the main column order is `BlockedCallout` (R7), `AskPanel`, `FollowUpPanel`, decision card, `ArtifactTabs`. The grid classes, `GatePanel`, `WipPanel` and `LivePanel` behaviour are unchanged. | Problem 1. Outcome 1 |
| **Slice B: blocked-intent display** | | |
| R4 | **Block history entry.** Every time the runner stores `state = "blocked"` for an intent, it appends one history entry to the intent's `state.json`: `{"at": <iso>, "action": "blocked", "stage": <run stage>, "by": util::who(), "via": "runner", "origin": util::origin(), "note": <reason>}`. This covers `Next::Block`, `Next::KillBlock`, a spawn failure (`start`), shutdown ("stopped: dtech-aidlc-web exited") and restart recovery. No entry is written when the stored state stays `paused` (`Runner::set` keeps a paused state). A failure to write the entry is printed to stderr and never stops the loop or changes the runner state. | Problem 3. Outcome 3. Signal 7. Q5 |
| R5 | **Structured block info.** `runner::block_info(st: &Value, run: &Run) -> Value` returns `null` unless `run.state == "blocked"`. Otherwise it returns `{"kind", "stage", "timeout", "count", "last_at", "retries", "spawns", "plan_accepts", "log"}`. `kind` comes from `BlockKind::classify(reason)`: `stage_timeout`, `session_exit`, `repos_change`, `stopped`, `restarted` or `other`. `timeout` is the limit text (`"30m"`) for `stage_timeout`, else null. `count` is the number of `blocked` history entries for `run.stage`. `last_at` is the newest such entry's `at`. With none (blocks from before this change), it falls back to `started_at + timeout_ms` as ISO for `stage_timeout`, else null. `plan_accepts` is the number of `plan-accept` entries for `build` when `run.stage == "build"`, else 0. `log` is `run.log`. `runner::view` adds `"block": block_info(..)`. `task::intent_rows` adds `"runner_block"` next to `runner_reason`. Both changes only add keys. | Outcome 3. Signal 6 |
| R6 | **Plain-language notice.** A pure `format::block_notice(block: &Value, reason: &str) -> Option<BlockNotice>` (no Leptos) returns `{headline, facts, next_steps}`. For `stage_timeout` the headline is `"The <Stage> session ran past the <timeout> stage timeout and was stopped."`. Facts: `"Blocked <n> time(s) at <stage>, last <local time>"`, or, when `count == 0`, `"Retried <retries> time(s); <spawns> session(s) started at this stage"`. When `plan_accepts >= 2`, add `"The Build plan was accepted <n> times: each session started again from plan review."`. Next steps always include at least one item, for example: `Raise stage_timeout in Settings → Workflow (now <timeout>)` (link `/settings#workflow`), `Read the last session log below (<log>)`, `Retry runs the stage again`. Other kinds get a headline and next steps of their own (session exit: "read its last message, then reply or retry"; repos change: copy the `back` command; stopped or restarted: "Retry to run it again"). For `other`, the headline is the raw reason. Without block info, `None` is returned. | Outcome 3. Signal 6 |
| R7 | **Where the notice shows.** (a) A `BlockedCallout { s }` (`<section class="card callout err" id="blocked" role="status">`) at the top of the main column shows the headline, facts and next steps when `runner.block` is set. (b) `RunnerPanel` replaces `Reason: <reason>` with the headline and keeps the raw reason in a `<details>` labelled "Runner reason". The `back`-command copy is unchanged. (c) `Audit` lists `blocked` entries with the reason as their quoted note. `tailwind.css` adds `.tl > [data-action="blocked"]{--c:var(--color-err)}`. | Outcome 3. Signals 6, 7 |
| R8 | **Board card.** `NeedItem` gains `notice: Option<BlockNotice>`, filled by `format::needs_you` from `runner_block` and `runner_reason`. `NeedCard` (`Need::Blocked`) replaces the `line-clamp-2` div with `<details class="text-xs">`. Its `<summary>` is the headline (clamped to 2 lines). Its body has the **full** reason text (not clamped) and the first next step. The full reason is in the HTML whether the card is open or closed. | Problem 3. Signal 8 |
| **Slice C: Admin → Tools** | | |
| R9 | **Tool inventory (use case).** A new `crates/core/src/toolbox.rs` defines `ToolId { Gh, Claude, Node, Npm, Rustc, Cargo }` and `versions(runner: &dyn CommandRunner, bins: &Bins) -> Vec<ToolStatus>`. It runs `<bin> --version` for each tool, with no shell, `stdin` null, and a 5 s timeout each, run in parallel on scoped threads. `Bins` holds `Tools.gh` and `Tools.claude` (the paths the runner uses) and `node`, `npm`, `rustc`, `cargo` looked up on `PATH`. `ToolStatus` is `{id, label, version: Installed(String) \| NotInstalled \| Failed(String), manage: Manage}`. The version is the first non-empty stdout line, trimmed, at most 200 chars. Spawn `NotFound` → `NotInstalled`. A non-zero exit or a timeout → `Failed(first stderr line)`. | Problem 2. Outcome 2. Signal 3. Q1 |
| R10 | **Fixed allowlist of actions.** `Action` is an enum with one variant in this slice: `RustStable`, wire name `"rust-stable"`, parsed only by `Action::parse(&str) -> Option<Action>`. `Action::steps()` returns fixed argv lists and nothing from the request is used in them: `rustup toolchain install stable --profile minimal --component clippy --component rustfmt --target wasm32-unknown-unknown`, then `rustup default stable`. `Manage` is `Managed(Action)` for `Rustc` and `Cargo` (when `rustup --version` succeeds), else `ReadOnly(&'static str)` with the image hint (Q2). | Outcome 2. Signal 4. Q2. Out of scope "arbitrary package" |
| R11 | **Install job.** `Toolbox { runner: Arc<dyn CommandRunner + Send + Sync>, job: Mutex<Job> }`. `Toolbox::start(action, hub)` refuses with `(409, "install_running")` while a job runs, and with `(409, "sessions_running")` while any `runner::all(hub)` entry is `running`. Otherwise it sets the job to `Running` and runs `run_action` on a background thread. `run_action(runner, action) -> JobOutcome` runs the steps in order. Each step has a **10-minute** timeout (killed on expiry), and the combined stdout+stderr kept is bounded to the last **16 KiB** per step. It stops at the first failure. `Job` is `Idle \| Running{action, started_at, step} \| Succeeded{action, finished_at, output_tail, before, after} \| Failed{action, finished_at, step, exit, error, output_tail}`. `before`/`after` are the `rustc --version` lines read around the action. On finish, it calls `audit::record(Scope::Hub(hub), "tools", [("rust", before, after_or_error)], Via::Board)`. | Outcome 2. Signal 4 |
| R12 | **API.** Two hub-only routes in `http.rs`. `GET /api/settings/tools` → `{"tools": [ToolStatus…], "job": Job}`. `POST /api/settings/tools/install` with body `{"action": "rust-stable"}` (exactly that key) → 200 with the job view, or 400 `invalid_field` (`field: "action"`) for anything not in the allowlist, or 409 `install_running` / `sessions_running`. Both go through `check` (Host, Origin) and row 9 (Bearer token), unchanged. `hub_api` matches `["api","settings","tools"]` and `["api","settings","tools","install"]`. `METHODS` gains `("/api/settings/tools", "GET")` and `("/api/settings/tools/install", "POST")`. `core::parity::ROWS` gains the two rows with `cli: "none"`, core functions `toolbox::versions` and `toolbox::Toolbox::start`. `Ctx` gains `toolbox: Arc<Toolbox>`, wired in `monitor/mod.rs` with `SystemRunner`. | Signals 4, 5. Q4 |
| R13 | **Admin page.** `settings::tabs(Mode::Hub)` gains `("tools", "Tools")` after `("ai", "AI profiles")`. `GROUPS` gains `(8, "Admin")`. Deep link `#tools`. `ToolsPanel` loads `GET /api/settings/tools` and renders a table: Tool, Version (or "not installed", or the error in `err`), and Action. A managed row has `Update to stable` (`btn-primary`), which asks `client::confirm` first ("Installs the latest stable Rust for every runner session. A container recreate returns to the image toolchain."). A read-only row shows its hint in muted text. While the job is `Running`, the button is disabled and the panel polls every 2 s (the `GitHubA` poll pattern, `settings.rs:753-767`). `Succeeded` shows `before → after`. `Failed` shows the step, exit code, `error` and the output tail in a `<pre>` text node (escaped by Leptos, no `innerHTML`) with `role="alert"`. Mode 1 (repo) has no Tools tab. | Outcome 2. Signals 3, 4 |
| R14 | **Process adapter.** `SystemRunner` implements `CommandRunner::run(&self, cmd: &FixedCommand, limit: Duration) -> CommandOutput`, modelled on `github::run`. It uses `Command::new(program).args(args)` (never `sh -c`), `stdin` null, pipe readers on threads, a `try_wait` poll, and kill plus wait on timeout. Each stream keeps its last 16 KiB. `CommandOutput` is `Exited{code, stdout, stderr} \| NotFound \| TimedOut \| SpawnFailed(String)`. The environment is the server's own (`PATH`, `HOME`, `RUSTUP_HOME`, `CARGO_HOME`). | Outcome 2. Security |
| **All slices** | | |
| R15 | **Gate.** `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` and `cargo leptos build --release` all pass. The parity test (`tests/parity.rs`) passes with the new rows. | Repo gate |

## Design

### Files

| File | Slice | Change |
|---|---|---|
| `crates/web/src/app/board.rs` | A, B | Extract `IntentPage { s: Value, reload: RwSignal<u32>, telemetry: RwSignal<bool> }` from the `IntentView` body closure (R2). New `PrStrip { repos: Vec<Value> }`, called from `IntentHeader` (R1). Extract `ci_cell(r: &Value) -> AnyView` from `AffectedRepos` and reuse it in both. `StagesTab`: rail and main column order (R3). `ArtifactTabs`: bounded panel body (R3b). New `BlockedCallout { s: Value }` (R7a). `RunnerPanel`: headline and a `<details>` with the raw reason (R7b). `NeedCard` `Need::Blocked`: `<details>` with the full reason (R8). New SSR tests in the existing `mod tests`. |
| `crates/web/src/app/format.rs` | B | `pub struct BlockNotice { pub headline: String, pub facts: Vec<String>, pub next_steps: Vec<NextStep> }`, `pub struct NextStep { pub label: String, pub href: Option<&'static str> }`, `pub fn block_notice(block: &Value, reason: &str) -> Option<BlockNotice>` (R6). `NeedItem.notice` and `needs_you` fill it (R8). Unit tests. |
| `crates/web/src/app/settings.rs` | C | `tabs`/`GROUPS` (R13). New `ToolsPanel` component and the panel switch arm. A test that `section_from_hash("#tools", Mode::Hub)` selects it. |
| `crates/web/src/app/palette.rs` | C | Only if a test counts the Settings tabs: it is updated to the new count. |
| `crates/web/style/tailwind.css` | B | `.tl > [data-action="blocked"]{--c:var(--color-err)}` (after the `reject` rule). |
| `crates/web/src/monitor/http.rs` | C | `hub_api`, `METHODS`, GET/POST dispatch arms, `get_tools(ctx)`, `post_tools_install(ctx, h, obj)`. `Ctx.toolbox`. Tests use `fixture_hub` and `request` with a fake runner. |
| `crates/web/src/monitor/mod.rs` | C | Builds `Toolbox::new(Arc::new(SystemRunner))` and `Bins` from `tools` and puts them in `Ctx`. |
| `crates/core/src/toolbox.rs` (new) | C | Domain types, the `CommandRunner` port, the use cases `versions`, `run_action` and `Toolbox::start`/`job`, and the `SystemRunner` adapter (R9–R11, R14). Unit tests with `FakeRunner`. Portable (no `cfg(unix)`). |
| `crates/core/src/lib.rs` | C | `pub mod toolbox;` |
| `crates/core/src/parity.rs` | C | Two rows (R12). |
| `crates/core/src/runner.rs` | B | `pub enum BlockKind` + `classify`, `pub fn block_info`. `view` adds `"block"` (reads `intent::state`). Unit tests, including one per reason string `decide` produces, so the producer and the classifier cannot drift apart. |
| `crates/core/src/runner_loop.rs` | B | `fn set(..) -> Option<Run>` (returns the stored run). New `fn mark_blocked(&self, id: &str, reason: String, exit: Option<i32>)`: sets the state through `set`, and when the stored state is `blocked`, calls `intent::record_block`. `block()` and the `Next::Block \| Next::KillBlock` arm of `apply` both call it. No change to `decide`, the timeout or retry. |
| `crates/core/src/intent.rs` | B | `pub fn record_block(root: &Path, id: &str, stage: &str, reason: &str) -> Result<(), String>`: `load` → `log(st, "runner", "blocked", stage, Some(reason))` → `save`. Unit test. |
| `crates/core/src/task.rs` | B | `intent_rows` adds `"runner_block"` (R5). |
| `tests/runner.rs` | B | Extends `timeout_kills_group`, or adds `timeout_twice_records_two_blocks` (unix, fake claude). |
| Not changed | — | `deploy/Dockerfile`, `deploy/compose.yaml`, `entrypoint.sh`, `http::CSP`, `server.rs` page CSP, `runner::decide`, `runner::retry`, `config::runner_limits`, CLI text output. |

### Interfaces

```rust
// crates/core/src/toolbox.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolId { Gh, Claude, Node, Npm, Rustc, Cargo }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { RustStable }
impl Action {
    pub fn parse(wire: &str) -> Option<Action>;          // only "rust-stable"
    pub fn as_str(self) -> &'static str;
    pub fn steps(self) -> &'static [FixedCommand];        // fixed argv, no request data
}
pub struct FixedCommand { pub program: &'static str, pub args: &'static [&'static str] }
pub enum Version { Installed(String), NotInstalled, Failed(String) }
pub enum Manage { Managed(Action), ReadOnly(&'static str) }
pub struct ToolStatus { pub id: ToolId, pub label: &'static str, pub path: String, pub version: Version, pub manage: Manage }
pub struct Bins { pub gh: PathBuf, pub claude: PathBuf }   // node/npm/rustc/cargo/rustup from PATH
pub enum CommandOutput { Exited { code: i32, stdout: String, stderr: String }, NotFound, TimedOut, SpawnFailed(String) }
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &Path, args: &[&str], limit: Duration) -> CommandOutput;
}
pub struct SystemRunner;                                  // impl CommandRunner
pub fn versions(runner: &dyn CommandRunner, bins: &Bins) -> Vec<ToolStatus>;
pub enum Job { Idle, Running { .. }, Succeeded { .. }, Failed { .. } }
pub fn run_action(runner: &dyn CommandRunner, action: Action) -> Job;   // Succeeded | Failed
pub struct Toolbox { /* runner, Mutex<Job> */ }
impl Toolbox {
    pub fn new(runner: Arc<dyn CommandRunner>) -> Toolbox;
    pub fn start(self: &Arc<Self>, hub: &Path, action: Action) -> Result<Job, (u16, &'static str)>;
    pub fn job(&self) -> Job;
}
impl ToolStatus { pub fn to_json(&self) -> Value }  impl Job { pub fn to_json(&self) -> Value }

// crates/core/src/runner.rs
pub enum BlockKind { StageTimeout(String), SessionExit, ReposChange, Stopped, Restarted, Other }
impl BlockKind { pub fn classify(reason: &str) -> BlockKind; pub fn as_str(&self) -> &'static str }
pub fn block_info(st: &Value, run: &Run) -> Value;

// crates/core/src/intent.rs
pub fn record_block(root: &Path, id: &str, stage: &str, reason: &str) -> Result<(), String>;

// crates/web/src/app/format.rs
pub struct BlockNotice { pub headline: String, pub facts: Vec<String>, pub next_steps: Vec<NextStep> }
pub fn block_notice(block: &Value, reason: &str) -> Option<BlockNotice>;
```

### API shapes

```text
GET  /api/settings/tools
200 {"tools":[{"id":"rustc","label":"Rust (rustc)","path":"rustc","version":"rustc 1.100.0 (…)",
               "status":"installed","managed":true,"action":"rust-stable","hint":null},
              {"id":"gh","label":"GitHub CLI","path":"gh","version":"gh version 2.x (…)",
               "status":"installed","managed":false,"action":null,
               "hint":"Comes with the image. Change it in deploy/Dockerfile and rebuild."}, …],
     "job":{"state":"idle"}}

POST /api/settings/tools/install   {"action":"rust-stable"}
200 {"state":"running","action":"rust-stable","started_at":"…","step":1,"steps":2}
400 {"error":"invalid_field","field":"action"}
409 {"error":"install_running"} | {"error":"sessions_running"}
401 {"error":"unauthorized"}   403 {"error":"origin_rejected"}   (existing checks)

GET /api/intents/{id}  → runner.block (added key)
{"kind":"stage_timeout","stage":"build","timeout":"30m","count":2,"last_at":"2026-12-20T14:07:00Z",
 "retries":1,"spawns":7,"plan_accepts":6,"log":"runs/build-7.log"}
```

### Notes

- Layering (clean-architecture, scaled down). The rules live in `core`: block classification, the tool allowlist, the job state machine. The ports are `CommandRunner` and the existing `runner`/`intent` stores. `http.rs` is the adapter: it parses the body, calls `toolbox`, and maps errors to statuses. `format.rs` holds presentation logic without Leptos. `board.rs`/`settings.rs` are views. `web` depends on `core`, never the reverse.
- `CommandRunner` is a trait because it has a test double (`FakeRunner`: scripted outputs per argv, plus a call log). There is no other new trait.
- The background job thread follows the `claude_login` start/poll shape, but the state lives in `Toolbox` (wired into `Ctx`), not a global `static`, so tests get their own instance.
- `runner::view` already reads the run. It now also reads `state.json` once for `block_info`. `intent::status` already loads it. ponytail: two reads per detail request; pass `st` in if profiling shows it matters.
- History entries use the existing `log()` helper and the `via: "runner"` value that `back_via` already writes, so `Audit` and `via_label` render them without changes.
- Signal 1 has no browser test harness in this repo (no Playwright in CI). It is proven by the SSR order test (AC-A1) plus a 1440×900 screenshot attached to the PR (AC-A2), the way earlier UI intents were checked.

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Reviewer([Reviewer on the board])
    Unblocker([Person unblocking an intent])
    Admin([Hub operator / token holder])
    Reviewer --> G1["See PR and CI without scrolling (IntentPage, PrStrip)"]
    Unblocker --> G2["Understand why an intent is blocked (BlockedCallout, NeedCard)"]
    Unblocker --> G3["See past blocks in Audit (history action blocked)"]
    Admin --> G4["See tool versions (ToolsPanel, toolbox::versions)"]
    Admin --> G5["Update the Rust toolchain (POST /api/settings/tools/install)"]
```

Slice A: intent page render order:

```mermaid
sequenceDiagram
    participant B as Browser (IntentView)
    participant H as http::route
    participant C as core intent::status + pr_status::attach + runner::view
    B->>H: GET /api/intents/{id} (Bearer)
    H->>C: status(root, id)
    C-->>H: intent JSON (repos[].pr, repos[].ci, runner.block, history)
    H-->>B: 200 JSON
    B->>B: IntentPage: IntentHeader + PrStrip, Stepper, StagesTab
    Note over B: StagesTab main: BlockedCallout, AskPanel, FollowUpPanel, GatePanel, ArtifactTabs
    Note over B: StagesTab rail: AffectedRepos, RunnerPanel, WipPanel, Audit
```

Slice B: block recording (the runner flow is unchanged except for the history append):

```mermaid
sequenceDiagram
    participant L as runner_loop::Runner
    participant D as runner::decide
    participant S as runner store (db)
    participant I as intent::record_block
    L->>D: decide(st, run, policy, exited, now)
    D-->>L: Next::KillBlock("stage_timeout 30m exceeded")
    L->>L: kill_group(pid)
    L->>L: mark_blocked(id, reason, exit)
    L->>S: set(id, state=blocked, reason) returns stored Run
    alt stored state is blocked (not paused)
        L->>I: record_block(hub, id, stage, reason)
        I->>I: load, log(via runner, action blocked), save
    end
    Note over L,I: A write error is printed, never fatal. Retry policy unchanged.
```

Slice C: tool update:

```mermaid
sequenceDiagram
    participant P as ToolsPanel
    participant H as http::route
    participant T as toolbox::Toolbox
    participant R as CommandRunner (SystemRunner)
    participant A as audit::record
    P->>H: POST /api/settings/tools/install {"action":"rust-stable"} (Bearer, Origin)
    H->>H: check (Host, Origin), row 9 token
    H->>T: Action::parse, start(hub, RustStable)
    alt job running or a session running
        T-->>H: Err(409, install_running or sessions_running)
    else
        T->>T: job = Running, spawn thread
        T-->>H: Ok(Running)
        T->>R: rustc --version (before)
        T->>R: rustup toolchain install stable ... (10 min limit)
        T->>R: rustup default stable
        T->>R: rustc --version (after)
        T->>T: job = Succeeded or Failed(step, exit, output tail)
        T->>A: record(Hub, "tools", rust before to after, Board)
    end
    H-->>P: 200 job view
    loop every 2 s while Running
        P->>H: GET /api/settings/tools
        H->>T: versions(runner, bins), job()
        H-->>P: tools + job
    end
```

Install job states:

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Running: start(action)
    Succeeded --> Running: start(action)
    Failed --> Running: start(action)
    Running --> Succeeded: all steps exit 0
    Running --> Failed: a step exits non-zero, times out, or cannot spawn
```

Toolbox module:

```mermaid
classDiagram
    class CommandRunner {
        <<trait>>
        +run(program, args, limit) CommandOutput
    }
    class SystemRunner
    class FakeRunner
    class Toolbox {
        -runner: Arc~CommandRunner~
        -job: Mutex~Job~
        +start(hub, action) Result~Job~
        +job() Job
    }
    class Action {
        <<enum>>
        RustStable
        +parse(wire) Option~Action~
        +steps() FixedCommand[]
    }
    class ToolStatus {
        id: ToolId
        version: Version
        manage: Manage
    }
    CommandRunner <|.. SystemRunner
    CommandRunner <|.. FakeRunner
    Toolbox --> CommandRunner
    Toolbox --> Action
    Toolbox ..> ToolStatus : versions()
```

## Acceptance criteria

Test names follow `<unit>_<condition>_<expected>`. "SSR test" means a `#[cfg(all(test, feature = "ssr"))]` test using `crate::app::render(Mode::Hub, ..)`.

**Slice A**

- **AC-A1 (R1, R2; signal 1).** Given an intent JSON with `repos: [{"name":"app","deploy_order":1,"pr":{"number":42,"state":"open","url":"https://github.com/o/app/pull/42"},"ci":"pass"}]` and three artifacts, when `IntentPage` is rendered (SSR test `intent_page_pr_strip_is_in_header_before_stepper`), then the HTML has `id="intent-prs"` containing `href="https://github.com/o/app/pull/42"`, `#42 open` and the `pass` badge, and the index of `id="intent-prs"` is after the title `<h2` and before the Stepper's first element (the PR strip sits inside the header, which is the top of the first screen).
- **AC-A2 (R1, R3; signal 1).** Given the hub running in a 1440×900 browser window, when an intent with an open PR is opened, then the PR number, state, link and CI badge are visible without scrolling. Evidence: a screenshot attached to the PR (dark and light).
- **AC-A3 (R2; signal 2).** Given the same fixture, when `IntentPage` is rendered (SSR test `intent_page_pr_strip_precedes_artifact_tabs`), then `html.find("id=\"intent-prs\"") < html.find("role=\"tablist\"")`. The DOM order is the same at every width, so this also holds at 390 px.
- **AC-A4 (R1).** Given `repos: []`, when `IntentPage` is rendered, then there is no `id="intent-prs"`, and "Affected repos: chosen at Design" is present. Given a repo with `pr_error: "gh failed"` and no `pr`, the strip shows `unavailable` with `title="gh failed"`.
- **AC-A5 (R3).** Given a blocked intent with an artifact, when `StagesTab` is rendered (SSR test), then in the HTML `Affected repos` comes before `Runner`, and `Runner` comes before `Audit`. `id="blocked"` comes before `role="tablist"`. The artifact panel body carries `max-h-[70vh]` and `overflow-auto`.

**Slice B**

- **AC-B1 (R5; signal 6).** Given the `implement-again` runner JSON `{"state":"blocked","stage":"build","queued_at":1,"started_at":1766236020000,"timeout_ms":1800000,"spawns":7,"retries":1,"reason":"stage_timeout 30m exceeded","log":"runs/build-7.log"}` (via `Run::from_json`) and a state with six `plan-accept` history entries for `build` and no `blocked` entries, when `runner::block_info` is called (`block_info_implement_again_stage_timeout_legacy`), then it returns `kind = "stage_timeout"`, `stage = "build"`, `timeout = "30m"`, `count = 0`, `last_at = util::iso(started_at + timeout_ms)`, `retries = 1`, `spawns = 7`, `plan_accepts = 6`, `log = "runs/build-7.log"`. With two `blocked` build entries added, `count = 2` and `last_at` is the newer entry's `at`. For a run that is not blocked, it returns `null`.
- **AC-B2 (R6, R7a; signal 6).** Given an intent JSON whose `runner` is that run plus the `block` from AC-B1, when `BlockedCallout` is rendered (SSR test `blocked_callout_stage_timeout_names_stage_timeout_count_time_and_next_step`), then the HTML contains "The Build session ran past the 30m stage timeout and was stopped.", "Retried 1 time; 7 sessions started at this stage", "accepted 6 times", a link `href="/settings#workflow"` whose text contains "stage_timeout", and "runs/build-7.log". With `count = 2`, it contains "Blocked 2 times at build" and the `local()` text of `last_at`.
- **AC-B3 (R6).** `format::block_notice` unit tests: every `BlockKind` yields a non-empty headline and at least one next step. `other` uses the raw reason as its headline. A `null` block returns `None`.
- **AC-B4 (R5).** `runner::BlockKind::classify` unit test: each reason string that `decide`, `Runner::start`, `shutdown` and `recover` produce (taken from the same constants or `format!` patterns) maps to its intended kind (`stage_timeout 2h exceeded` → `StageTimeout("2h")`, "session exited 1 without reporting…" → `SessionExit`, "Build needs a different repo set…" → `ReposChange`, "stopped: dtech-aidlc-web exited" → `Stopped`, "app serve restarted while…" → `Restarted`, "cannot prepare worktree" → `Other`).
- **AC-B5 (R4; signal 7).** Given a hub with `stage_timeout: "1m"` and a fake claude that hangs (`tests/runner.rs`, unix), when the session times out, is retried with `runner::retry`, and times out again (`timeout_twice_records_two_blocks`, with an injected `now_ms`), then `intent::state(hub, id)["history"]` has exactly two entries with `action == "blocked"`, `via == "runner"`, `stage == <run stage>` and `note == "stage_timeout 1m exceeded"`, each with an `at`. The runner state, `retries == 1` and the kill behaviour asserted by `timeout_kills_group` are unchanged.
- **AC-B6 (R4).** Given a paused runner entry, when the runner applies `Next::Block` to it, then the stored state stays `paused` and no `blocked` history entry is added. `intent::record_block` unit test: one entry is appended with the fields in R4, and a missing intent returns `Err` without panicking.
- **AC-B7 (R7c; signal 7).** Given history `[plan-accept build, blocked build "stage_timeout 30m exceeded", blocked build "stage_timeout 30m exceeded"]`, when `Audit` is rendered (SSR test), then it shows two `data-action="blocked"` entries, newest first, each with the quoted reason. `tailwind.css` contains `.tl > [data-action="blocked"]`.
- **AC-B8 (R8; signal 8).** Given a `/api/tasks` JSON with one blocked intent whose `runner_reason` is a 400-character string and whose `runner_block` is a `session_exit` block, when `NeedCard` is rendered (SSR test `need_card_blocked_long_reason_has_full_text`), then the HTML contains the full 400-character reason, a `<details` element whose `<summary>` contains the headline, and no `line-clamp-2` on the element that holds the full reason. `format::needs_you` fills `notice` (unit test).

**Slice C**

- **AC-C1 (R9; signal 3).** Given a `FakeRunner` scripted with `gh --version` → `gh version 2.83.0 (2025-01-01)\nhttps://…`, `claude --version` → `2.1.0 (Claude Code)`, `node` → NotFound, `npm` → exit 1 with stderr `npm ERR! boom`, `rustc --version` → `rustc 1.100.0 (abc 2026-01-01)`, `cargo --version` → TimedOut, when `toolbox::versions` runs (`versions_maps_each_outcome`), then it returns six statuses in `ToolId` order: `Installed("gh version 2.83.0 (2025-01-01)")`, `Installed("2.1.0 (Claude Code)")`, `NotInstalled`, `Failed("npm ERR! boom")`, `Installed("rustc 1.100.0 (abc 2026-01-01)")`, `Failed("timed out after 5 s")`. The fake records that `gh` and `claude` were run from `Bins.gh` and `Bins.claude`, and that no command has a shell program (`sh`, `bash`) or arguments other than `--version`.
- **AC-C2 (R9, R13; signal 3).** Command check in the container: `docker compose -f deploy/compose.yaml exec aidlc sh -c 'gh --version | head -1; claude --version; node --version; npm --version; rustc --version; cargo --version'`. Its lines equal the Version column of Settings → Admin → Tools. Evidence: a screenshot and the command output in the test report.
- **AC-C3 (R10, R11; signal 4).** Given a `FakeRunner` where `rustc --version` returns `rustc 1.100.0` before and `rustc 1.101.0` after, and both rustup steps exit 0, when `run_action(&fake, Action::RustStable)` runs (`run_action_rust_stable_succeeds_and_reports_versions`), then it returns `Succeeded { before: "rustc 1.100.0", after: "rustc 1.101.0", .. }`. The fake's call log is exactly `[rustc --version, rustup toolchain install stable --profile minimal --component clippy --component rustfmt --target wasm32-unknown-unknown, rustup default stable, rustc --version]`.
- **AC-C4 (R11, R13; signal 4 failure).** Given the install step exits 1 with stderr `error: could not download file` (and 40 KiB of stdout), when `run_action` runs, then it returns `Failed { step: 1, exit: Some(1), error: "error: could not download file", .. }`, `rustup default` is never called, and `output_tail.len() <= 16 * 1024`. A `TimedOut` step returns `Failed` with `error` "timed out after 600 s". SSR test: `ToolsPanel`'s failed view (rendered from a job JSON) contains the error text inside a `role="alert"` element.
- **AC-C5 (R10, R12).** `Action::parse` accepts only `"rust-stable"` (unit test over `""`, `"rust"`, `"rust-stable; rm -rf /"`, `"RUST-STABLE"`, `"gh"` → `None`). HTTP test: `POST /api/settings/tools/install` with a valid token and Origin and body `{"action":"gh"}` → 400 `{"error":"invalid_field","field":"action"}`. A body with an extra key (`{"action":"rust-stable","args":"x"}`) → 400. The fake runner records zero calls.
- **AC-C6 (R12; signal 5).** HTTP tests in `http.rs` (`tools_install_needs_token_and_origin`): `POST /api/settings/tools/install` with no `Authorization` → 401 `unauthorized`; with a wrong token → 401; with the token but `Origin: http://evil.example` → 403 `origin_rejected`; `GET /api/settings/tools` with no token → 401. In every refused case the fake runner records zero calls and the job stays `Idle`.
- **AC-C7 (R11).** Given a job `Running`, when `start` is called again → `Err((409, "install_running"))`. Given a runner entry in state `running` in the hub, when `start` is called → `Err((409, "sessions_running"))`, and no command runs.
- **AC-C8 (R11).** Given a finished `RustStable` job, when the settings audit for the hub is read, then it has one row `{"group":"tools","key":"rust","old":"rustc 1.100.0","new":"rustc 1.101.0","via":"board"}`.
- **AC-C9 (R12, R15).** `cargo test --locked --test parity` passes, and `http::METHODS` and `parity::ROWS` both contain `/api/settings/tools` (GET) and `/api/settings/tools/install` (POST). In Mode 1 (no hub), `GET /api/settings/tools` → 404.
- **AC-C10 (R13).** SSR or unit test: `settings::tabs(Mode::Hub)` ends with `("tools", "Tools")`, `section_from_hash("#tools", Mode::Hub)` returns its index, and `tabs(Mode::Repo)` does not contain it. A rendered read-only row contains "Change it in deploy/Dockerfile and rebuild" and no button.
- **AC-C11 (R10; signal 4, manual).** In the running container with no session running: note `rustc --version`, press **Update to stable** in Settings → Admin → Tools, and wait for **Succeeded**. Then the page's Rust version and `docker compose exec aidlc rustc --version` both show the new stable version, with no image rebuild. Evidence in the test report.
- **AC-C12 (R14).** `SystemRunner` unit test (portable): `SystemRunner.run(Path::new("definitely-not-a-tool-xyz"), &["--version"], Duration::from_secs(1))` returns `CommandOutput::NotFound`.

**All slices**

- **AC-G1 (R15).** `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, the hydrate clippy command in R15 and `cargo leptos build --release` each exit 0.

## Risks

| # | Risk | Kind | Mitigation |
|---|---|---|---|
| K1 | **The install endpoint runs processes as `aidlc` from a web request.** If the token leaks, the holder can update the Rust toolchain. | Security, **critical** | Fixed enum allowlist. No request data reaches argv. No shell. One job at a time. 10-minute step timeout. Output bounded and rendered as an escaped text node. Existing Bearer (constant-time compare) and Origin/Host checks. Hub-only. Audited. The token already grants equal or greater power (Settings → AI/GitHub secrets, runner sessions that run `claude -p`), so the risk does not increase. Needs **human review** at the spec gate. |
| K2 | **Supply chain.** `rustup toolchain install stable` downloads from `static.rust-lang.org`. "stable" moves, so builds are less reproducible than the image pin `RUST_TOOLCHAIN=1.100`. | Security / compatibility, **critical** | rustup checks the hashes of what it downloads. The action is explicit and confirmed in the UI. A recreate goes back to the pinned image toolchain. Repos with `rust-toolchain.toml` keep their own pin. The audit row records before and after. A human should accept "stable" over a pinned version at review (overturn option: a fixed version list). |
| K3 | **Toolchain switch while a session builds.** Changing `rustup default` mid-`cargo build` can fail that build. | Compatibility | `start` refuses while any runner entry is `running`. A session that starts during the install can still race. This is accepted and noted in the confirm text. ponytail: pause the queue during the job if it happens in practice. |
| K4 | **Rust updates are lost on recreate (Q3).** This deviates from the "persist under /home/aidlc" guidance. | Compatibility / ops | The page says so. Overturn path in Q3 (image `ENV` + entrypoint seeding, as a separate intent). |
| K5 | **New `blocked` history entries.** `state.json` gains entries that the CLI `status --json`, MCP `status` and exports now include. | Compatibility | Additive only. Readers that filter history (`plan_accepted_since` checks `plan-accept`, `ci_back_due` checks `back`+`runner`) ignore the new action. Existing tests for those stay green. No schema validation of `action` exists. |
| K6 | **Lost update on `state.json`.** `record_block` writes `state.json` from the runner thread. There is no file lock (a known limit, `intent.rs:51`), so a CLI write at the same instant can lose an update. | Data | The block is written right after the session was killed, when no session writes the intent. `save` is atomic (`write_atomic`). A failed append is printed and does not change the runner state. A lost history entry loses only display data. |
| K7 | **`save()` fails closed on an invalid `config.json`** (`intent.rs:62`), so a block entry is then not written. | Data | It is printed to stderr. The runner state still shows `blocked` with its reason. The same config error already surfaces on every transition. |
| K8 | **Large or sensitive tool output.** | Security | 16 KiB tail per step. rustup output carries no secrets. Output is shown only to token holders and is not written to the audit (only version lines are). |
| K9 | **Layout change regresses other views.** | Compatibility | SSR order tests (AC-A1, A3, A5) and screenshots at 1440×900 and 390 px in the PR. `GatePanel`, `ArtifactTabs` tablist and `LivePanel` behaviour unchanged. |
| K10 | **Platform.** `runner_loop` is unix-only. `toolbox` must build and test on Windows CI. | Compatibility | `toolbox` uses only `std::process` and threads (portable). The fake-runner tests need no real tools. The block-recording integration test lives in the existing `#![cfg(unix)] tests/runner.rs`. |

**Regulated:** none. No personal data, payment or regulated records are touched. `util::who()` in history entries is the existing behaviour for every entry.

## Skills applied

- **clean-architecture**: block classification, the tool allowlist and the job state machine live in `core` (`runner`, `toolbox`). `http.rs` and the server functions are adapters only. `CommandRunner` is a port, `SystemRunner` the adapter, wired in `monitor/mod.rs`. Layers are scaled to the change: one new core module, with no extra crate.
- **clean-code**: enums over strings (`ToolId`, `Action`, `Version`, `Manage`, `Job`, `BlockKind`). One trait, and only because it has a test double. Names describe intent (`block_notice`, `record_block`, `mark_blocked`). There are no drive-by changes to unrelated components.
- **clean-test**: behaviour-named tests (`<unit>_<condition>_<expected>`), Arrange/Act/Assert. `FakeRunner` makes the process-runner port deterministic (no network, no real rustup in automated tests). The clock is injected through `now_ms` in runner tests. SSR tests drive the views, and one real-runner integration test covers block recording.
- **rust-engineering**: `core`/`web` split kept (web → core only). Server-only code stays behind `ssr`. No `unwrap`/`expect` outside tests. The process adapter follows `github::run` (piped readers on threads, `try_wait` poll, kill on timeout). Gate: fmt, clippy `-D warnings` (native and hydrate/wasm), test, `cargo leptos build --release`.

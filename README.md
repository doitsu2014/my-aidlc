<div align="center">

<img src=".github/logo-fancy.svg" alt="dtech-aidlc logo: a Rust crab walking the six stages of the loop" width="112">

<img src=".github/banner.svg" alt="dtech-aidlc: six SDLC stages with human gates or loop-manager delegated review through Test" width="100%">

<br>

[![Version](.github/badges/version.svg)](CHANGELOG.md)
[![Rust](.github/badges/rust.svg)](https://www.rust-lang.org/)
[![Claude Code](.github/badges/claude-code.svg)](#-install)
[![Local-first](.github/badges/local-first.svg)](#-state)

**[Quick start](#-quick-start)** · **[Runbook](docs/runbook.md)** · **[Cheatsheet](docs/cheatsheet.md)** · **[Changelog](CHANGELOG.md)**

</div>

---

**dtech-aidlc** organizes changes into a six-stage loop. Claude does the work and you approve the gates in the standard workflow. The optional loop manager delegates review through Test.
Stages produce artifacts that carry context forward.

> [!TIP]
> New here? Read the [runbook](docs/runbook.md) once, then keep the [cheatsheet](docs/cheatsheet.md) open.

## 🔁 The loop

| | Stage | Command | Subagent | Artifact |
|:-:|---|---|---|---|
| 1 | **Plan** | `/dtech-aidlc-plan <idea>` | `dtech-aidlc-planner` · opus | `intent.md` |
| 2 | **Design** | `/dtech-aidlc-design` | `dtech-aidlc-designer` · opus | `spec.md` |
| 3 | **Build** | `/dtech-aidlc-build` | `dtech-aidlc-builder` · sonnet | `plan.md` + commits |
| 4 | **Test** | `/dtech-aidlc-test` | `dtech-aidlc-tester` · sonnet | `test-report.md` |
| 5 | **Deploy** | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` · sonnet | `review.md` + PR |
| 6 | **Maintain** | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` · sonnet | `maintain.md` → next intent |

`/dtech-aidlc-status` shows open intents and the one next action.

`/dtech-aidlc-loop <id>` coordinates the current intent through Test (an unknown id is treated as a new idea and started as a new intent first) via `dtech-aidlc-loop-manager` and reports its current stage and stopping reason. It is not a recurring job and has no interval. In this command only, delegated reviewers decide Plan, Design, Build and Test gates, including a separate Build plan acceptance decision; separate reviewer identity and independence are not authenticated or security guarantees. A decision is tied to the exact artifact revision. Recoverable current-stage failures are diagnosed and retried by the loop manager (at most 2 repairs per stage); missing, stale or ambiguous evidence still stops the loop. Existing human workflows outside the loop are unchanged. Resume after a decision to read current state instead of repeating completed stages. It never starts Deploy or Maintain. Do not run concurrent operations on the same intent; there is no per-intent lock.

## 🏗️ Architecture

```mermaid
flowchart TB
    User["User"] --> Commands["Claude Code commands &amp; stage agents"]
    User -->|"Optional: /dtech-aidlc-loop"| Manager["Loop manager"]
    Manager -->|"Delegate work and review: Plan–Test"| Commands
    Manager -->|"Repair current stage: up to 2 attempts"| Commands

    Commands -->|"start / status / next / report"| MCP["MCP server (stdio)"]
    Commands -->|"CLI fallback and gate decisions"| CLI["dtech-aidlc CLI"]
    MCP --> Core["Shared Rust workflow"]
    CLI --> Core
    Core <--> State["Local intent state &amp; stage artifacts"]
    Core --> Telemetry["Local SQLite telemetry"]
    Telemetry --> Monitor["Localhost monitor (all registered repos)"]

    Plan["Plan: intent.md"] --> Design["Design: spec.md"]
    Design --> Build["Build: plan.md + commits"]
    Build --> Test["Test: test-report.md"]
    Test --> Deploy["Deploy: review.md + PR"]
    Deploy --> Maintain["Maintain: maintain.md"]
    Maintain -. "lessons / next intent" .-> Plan
    State --- Plan
```

In the standard workflow, a human directs gate decisions through the CLI. The optional loop manager uses delegated reviewers for Plan through Test, including a separate Build plan acceptance decision; it stops at the Test gate and never starts Deploy or Maintain. Review decisions are tied to artifact revisions, but reviewer independence is not a security guarantee. MCP exposes no gate-decision tools. Missing, stale or ambiguous evidence stops the loop, and concurrent operations on the same intent are unsupported.

## ✨ Why

- 🧭 **One shape per stage.** One command, one subagent, one artifact, one gate. Nothing to configure before you start.
- ✅ **Explicit gates.** In the standard workflow, each stage ends with a question (AskUserQuestion): Approve, Reject, Go back, Skip or close. Claude runs `dtech-aidlc decide` after you answer, with its permission prompt on by default. The optional loop delegates decisions through Test as described above; typed gate verbs remain CLI-only.
- 🎛️ **Model per agent.** Opus where mistakes cost most, Sonnet or Haiku elsewhere. Written to the subagent file, so Claude Code applies it natively.
- 📜 **Audit trail for free.** Artifacts plus `state.json` history record who asked, what the agent made and who approved it.
- 📈 **Telemetry built in.** Trace = intent, span = stage, from both CLI and MCP, with a local dashboard.
- 🦀 **Small and local.** One Rust crate, two dependencies (`serde_json` and `rusqlite` with bundled SQLite; building needs a C compiler), no network calls.

## 📊 Watch the loop live

`dtech-aidlc-web` opens one local dashboard for every repo you ran `dtech-aidlc install` in: every intent, where it waits, how much agent time and how many tokens it used, and what failed. It listens on `127.0.0.1:7420` (`--port <n>` or `/settings` to change it) and prints a link with the fixed access token; `dtech-aidlc token show` prints the token again, `dtech-aidlc token rotate` replaces it. The registry, token and port live in `~/.dtech-aidlc/` (`DTECH_AIDLC_HOME=<absolute path>` moves it). `dtech-aidlc monitor` prints the same data as text in a terminal (intents with stage, events, errors and tokens, then the newest events; `monitor <id>` for one intent's timeline; `--json` for the raw rows), with no server.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/screenshots/monitor-dark.png">
  <img src=".github/screenshots/monitor-light.png" alt="dtech-aidlc monitor: intents with stage progress in a sidebar, tiles for sessions, agent time, tokens and errors, an activity chart by agent, and token usage per session" width="100%">
</picture>

- 🗂️ **Every registered repo in one place**: a Repo filter in the top bar, a Repo column under "All repos", and intents with their stage progress.
- ⚙️ **Settings at `/settings`**: the masked token with Copy and Rotate, the saved port (restart required), and the registry with Remove for repos whose folder is gone.
- ⏱️ **Sessions, agent time, tokens and errors** for 7, 30 or 90 days, with the change from the period before.
- 📈 **Activity by agent or by stage**, so you see which stage takes the time.
- 🌗 **Dark and light**, with one button. Local only: `127.0.0.1`, token-guarded, no CDN.

### Hub mode: tasks, board and gate approval

A hub is a folder that groups work across repos. `dtech-aidlc init --hub ~/hubs/payments --name "Payments Hub"` creates it and registers it. Inside the hub, `dtech-aidlc task new "Refunds" --hints payments-api` creates task `t-0001`, and `dtech-aidlc start "Refund API" --task t-0001` starts an intent under it.

With exactly one hub registered, `dtech-aidlc-web` opens the board at `http://127.0.0.1:7420/board#token=…`. With two or more hubs, it stays in repo mode and asks for `--hub <registry name>`. The hub is chosen at startup, so restart serve after registering a new hub.

- 📋 **Board**: tasks in New / Active / Done, a New task form with repo hints, and "Mark Done?" when every intent of a task has finished.
- 🔎 **Intent page**: the six stages with artifact, gate policy, status and revision, a Telemetry tab, and the audit timeline of every decision.
- ✅ **Approval on the board**: a ready stage whose policy is `human` shows Approve and Reject (a reason is required to reject). The board sends the revision it showed and goes through the same gate function as `dtech-aidlc approve|reject`; if the artifact changed, nothing is decided.
- ⚙️ **Hub settings**: General (name, description), Repos (`{name, github, path?, default_branch?, description}`, checked locally on save) and Workflow (`human` or `delegated` per stage). Every change is appended to `<hub>/.dtech-aidlc/settings-audit.jsonl`.

A `human` stage stops the loop: agent review is refused there, and a person decides on the board or with the CLI. A policy change applies only to stages that have not started.

### Hub mode: the runner (Unix)

`dtech-aidlc-web` on a hub also runs intents: it spawns `claude -p` sessions, at most `max_parallel` at a time, each limited by `stage_timeout`. The second startup line, `runner: <n> queued, max_parallel <m>`, shows the queue. Without the web app, `dtech-aidlc hub run [--hub <name>]` runs the same queue in a terminal. Only one process runs a hub's queue: the first to take `<hub>/.dtech-aidlc/runner.lock`. A second one stops (`hub run`) or serves the board without running (`dtech-aidlc-web` prints `runner: not started here: …`).

- 💸 **Cost**: a new task intent (`start --task` or the board's Add intent) is queued at once, so a running serve starts a session for it straight away. Plain intents run only after **Run** on the intent page.
- 🔁 **States**: `queued`, `running`, `awaiting_approval` (a `human` stage, Deploy or Maintain waits for you), `blocked` (timeout, or a session that exited without moving the stage; the reason and log tail are on the intent page) and `done`. **Retry** queues a blocked run again; nothing respawns on its own.
- 🗂️ **Affected repos**: for every hub intent, Design writes an `## Affected repos` table; approving Design freezes it. From Build on, each repo gets a worktree at `<hub>/.dtech-aidlc/worktrees/<id>/<repo>` on branch `aidlc/<id>`, from the repo's `path` clone or a hub clone in `<hub>/.dtech-aidlc/repos/`.
- 🔑 **GitHub**: Settings, Repos has **Check access** (`push`, `read-only`, `not-found`, via `gh repo view`). Settings, GitHub lists the machine `gh` accounts with Switch and Sign out; sign in with `dtech-aidlc github login` in a terminal. The hub never merges a PR.
- 🔒 **Limits**: a session gets an allowlisted env; inherited `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN` and `GITHUB_TOKEN` never pass, only what the active AI profile and GitHub method add. With the default `machine` profile, log in with `claude` once first. Its settings deny the gate commands, the token and edits to the hub files that decide gates. Deny rules stop mistakes, not a determined agent, and a session uses the machine `gh` account, which can push.
- 🤖 **AI profiles** (Settings, AI or `dtech-aidlc ai`): `machine` (Claude Code's login on this machine, the default), `apikey` or `endpoint` (an LLM gateway). Keys go to the OS keychain (macOS `security`, Linux `secret-tool`), never to `config.json`. Map `opus`/`sonnet`/`haiku`/`fable` to model ids; **Test** sends one tiny request per model through the runner's own env. Each stage records the profile and model it ran with.
- 🔐 **GitHub method B**: a fine-grained PAT in the keychain (Contents RW, Pull requests RW, Metadata R, Checks R, Actions R, only the hub repos). Sessions and Check access then use `GH_TOKEN` and an env-only git credential helper (git 2.31+), never the machine login. Method A keeps the machine `gh` accounts, with a device-code **Sign in** on the board.
- ⚠️ **Secret limits**: agents can read their own env (`ANTHROPIC_*`, `GH_TOKEN`) and same-user processes can read keychain items. `set-key` and `set-token` read one line from stdin: pipe the value (a terminal echoes it). Without a keychain only `machine` and method A work. `DTECH_AIDLC_FAKE_KEYCHAIN` is for tests only and ignored in release builds.
- 🙈 A hub kept in git should ignore `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/`, `.dtech-aidlc/repos/`, `.dtech-aidlc/gh-b/`, `.dtech-aidlc/ai-test/` and `.dtech-aidlc/ai-tests.json`.

Binaries: `DTECH_AIDLC_CLAUDE` (else the hub `config.json` `claude_bin`, else `claude`), `DTECH_AIDLC_GH` (else `gh`; switch needs gh 2.40+), `DTECH_AIDLC_GITHUB_URL` (clone prefix, default `https://github.com/`). The runner sets `DTECH_AIDLC_ROOT` for each session.

## 📦 Install

```sh
git clone https://github.com/doitsu2014/my-aidlc && cd my-aidlc
cargo install --path crates/cli --locked   # installs dtech-aidlc and dtech-aidlc-mcp (alias)

# dtech-aidlc-web (dashboard and board): a Leptos app; build the site first, then install
rustup target add wasm32-unknown-unknown
cargo install cargo-leptos --locked --version 0.3.13
LEPTOS_TAILWIND_VERSION=v4.3.5 cargo leptos build --release
cargo install --path crates/web --locked   # embeds target/site; serves the UI from any directory

cd ~/your-project
dtech-aidlc install                    # Claude Code (default harness); safe to rerun
```

The web toolchain is pinned: Rust 1.100 with the `wasm32-unknown-unknown` target, cargo-leptos 0.3.13, and the standalone Tailwind CLI v4.3.5 (cargo-leptos downloads it, and the matching `wasm-bindgen-cli` and `wasm-opt`; no Node or npm). Run both web commands from the repo root (`.cargo/config.toml` sets `LEPTOS_OUTPUT_NAME`). `cargo install --path crates/web` without the site build still installs a working server and `/api`, but the pages are not interactive: the build prints `site not built: …` and the server prints `monitor: UI assets not embedded; …` at startup. The site build is tested on macOS (Linux best effort); on Windows it is best effort. Soft budgets, not gates: binary ≤ 25 MB, wasm ≤ 3 MB, a cold CI `site` job ≤ 15 min.

`install` writes the 6 subagents and 8 slash commands to `.claude/`, adds the 5 typed-gate deny rules to `.claude/settings.json` and registers the MCP server in `.mcp.json`. If `.dtech-aidlc/config.json` is missing, it is created as `{}`; an existing file is left unchanged. Related git repositories belong in `.dtech-aidlc/repos.json` (user-edited; `dtech-aidlc repos` lists them). Install never creates or rewrites `repos.json`. Your other settings and servers stay. Restart Claude Code and approve the `dtech-aidlc` server. Project-specific agent knowledge and template additions are optional files under `.dtech-aidlc/`; see [Project-specific guidance](#project-specific-guidance). Rerun `dtech-aidlc install` after upgrading the binary to refresh installed prompts and commands.

For example, edit `.dtech-aidlc/repos.json` to declare repository dependencies:

```json
{
  "repos": [
    { "name": "payments-api", "url": "https://github.com/org/payments-api.git" }
  ]
}
```

The required `repos` array contains entries with a unique, non-empty `name` and a non-empty `url`. Run `dtech-aidlc repos` to list them. URLs are listed only; repositories are not cloned or fetched.

## Project-specific guidance

Use `/dtech-aidlc-expand` for read-only guidance on choosing and checking optional agent and template extensions; you create or edit any files yourself. Optional project-authored guidance is read from the project root on each stage invocation. For a full how-to covering when to use agent and template extensions, authoring and validation rules, workflow steps, review safeguards, and the mockup example, see the [Project guidance extensions guide](docs/project-guidance.md).


In a hub, extensions have two layers: the hub layer (`<hub>/.dtech-aidlc/`, edited on `/board/extensions`) and the repo layer (each affected repo, read from its base commit from Build on), applied as standard → hub → repo; a conflicting heading is an error with no automatic winner. Mode 1 projects can view theirs read-only on `/extensions`.

For the supported agent/stage names, authoring rules, validation and error behavior, workflow, safety guidance, and an opt-in designer mockup example, see the [Project guidance extensions guide](docs/project-guidance.md).

## 🚀 Quick start

```text
/dtech-aidlc-plan Add pagination to the customer API
```

Claude starts an intent, the planner writes `intent.md`, and the command checks its sections. Read it, then answer the gate question that Claude asks. If your harness has no AskUserQuestion, type the gate yourself:

```sh
! dtech-aidlc approve add-pagination-to-the-customer-api plan
! dtech-aidlc reject  add-pagination-to-the-customer-api plan --note "Name the API consumers"
```

Run `/dtech-aidlc-design`, and repeat to the end of the loop. When `maintain.md` names a next intent:

```text
/dtech-aidlc-plan --parent add-pagination-to-the-customer-api Cache the first page
```

> [!NOTE]
> Choose Go back at a gate, or run `dtech-aidlc back <id> <stage> --note "…"`, to revise an earlier stage. That stage and every later stage return to `pending`. Later artifacts stay on disk and are marked `stale`; the agent rewrites them from your note. `reject` does the same for the open stage or an earlier one. Skip a stage you do not need with `dtech-aidlc skip <id> <stage> --reason "…"`.

## ⌨️ CLI

```text
dtech-aidlc install [--harness claude]
dtech-aidlc init --hub <dir> [--name "<n>"]         create and register a hub
dtech-aidlc config model [<agent> <model>]          opus | sonnet | haiku | fable | inherit | claude-<id> | default
dtech-aidlc repos                                   list .dtech-aidlc/repos.json (the hub shape inside a hub)

dtech-aidlc task new "<title>" [--description "…"] [--hints a,b]   hubs only
dtech-aidlc task list | show <id> | done <id>
dtech-aidlc start "<idea>" --task <id> [--hints a,b]

dtech-aidlc start "<idea>" [--parent <id>]
dtech-aidlc status [<id>]
dtech-aidlc next [<id>]
dtech-aidlc report [<id>] <stage>

dtech-aidlc approve <id> <stage> [--note "…"] [--revision <r>]   people only
dtech-aidlc reject  <id> <stage> --note "…" [--revision <r>]     people only
dtech-aidlc back    <id> <stage> --note "…"         people only: go back to an earlier stage
dtech-aidlc skip    <id> <stage> --reason "…"       people only
dtech-aidlc close   <id> --reason "…"               people only

dtech-aidlc decide <id> <approve|reject|back|skip|close|plan-accept> [<stage>] [--note "…"]   Claude, after you answer a question

dtech-aidlc hub run [--hub <name>]                  run the hub's queue in this terminal, no web app (Unix)
dtech-aidlc monitor [<id>] [--repo <name>] [--limit <n>]   the Monitor data as text: intents, events, one intent's timeline
dtech-aidlc-web [--port <n>] [--hub <name>]         dashboard for all registered repos (default port 7420); board in hub mode
dtech-aidlc token show|rotate                       print or replace the fixed access token
dtech-aidlc github status [--json] | login | logout [--user <l>]   [--hub <name>]: the machine gh accounts
dtech-aidlc github method <A|B> | set-token | remove-token        [--hub <name>]: method B PAT (stdin)
dtech-aidlc ai status [--json] | use <p> | set-key <p> | remove-key <p> | test <p> [--json]   AI profiles
dtech-aidlc telemetry collect-session [--hook]      JSON envelope on stdin
```

Add `--json` to any command. MCP tools: `start`, `status`, `next`, `report`. Full table and error fixes: [cheatsheet](docs/cheatsheet.md).

## 🎛️ Model per agent

```sh
dtech-aidlc config model                               # list
dtech-aidlc config model dtech-aidlc-tester haiku      # set
dtech-aidlc config model dtech-aidlc-tester default    # reset
```

The choice goes to `.dtech-aidlc/config.json` and to the `model:` line of the installed subagent. See [choosing models](docs/runbook.md#choosing-models).

## 🛡️ Who approves

| Layer | What it does |
|---|---|
| **No gate tools over MCP** | Claude's MCP tools stop at `report`. |
| **Your answer** | Claude asks an AskUserQuestion at each gate and runs `dtech-aidlc decide` only after you answer. |
| **Permission prompt** | `decide` is not denied and `install` adds no allow rule, so Claude Code asks you before it runs. A regulated team can put `Bash(dtech-aidlc decide:*)` in managed `ask` or `deny`. A team that adds it to `allow` leaves your answer as the only human step. |
| **Deny rules** | `.claude/settings.json` blocks `dtech-aidlc approve\|reject\|back\|skip\|close` in Claude's Bash tool. |
| **Recorded origin and via** | Each gate stores `by`, `origin` (`claude-session` or `terminal`) and `via` in `state.json` and telemetry. `via: ask` is a gate run by `decide`; `via: cli` is a typed verb. `origin` cannot tell a typed `!` command from Claude, so use `via`. |

Claude Code documents Bash rules as a guard against mistakes, not a security boundary. The recorded `via` makes any exception visible. Rerun `dtech-aidlc install` to get the `back` deny rule.

## 🗂️ State

```text
.dtech-aidlc/
├── config.json            model per agent
├── lessons.md             lessons from maintain, read by plan and design
├── telemetry/             telemetry.db (SQLite, git-ignored; old events-<date>.jsonl files are imported once)
└── intents/<id>/
    ├── state.json         stage status + history
    ├── intent.md   spec.md   plan.md
    └── test-report.md   review.md   maintain.md
```

Commit `intents/`, `lessons.md` and `config.json`: the chain of artifacts is the audit trail.

## 📈 Telemetry

One JSON line per operation: `event`, `trace_id` (intent), `span_id` (intent/stage), `agent`, `model`, `via`, `origin`, `outcome`, `ms`. Titles, notes and artifact text are never written. Turn it off with `DTECH_AIDLC_TELEMETRY=off`.

```sh
dtech-aidlc-web      # dashboard for all registered repos on 127.0.0.1:7420, token-guarded
dtech-aidlc token show # the token for the link (DTECH_AIDLC_HOME moves ~/.dtech-aidlc)
```

### Session token snapshots (on after `dtech-aidlc install`)

Checked against 20 real Claude Code transcripts: totals match an independent count. Fixtures and examples are constructed synthetic data, not captured real transcripts. `available` means exact within the assumed adapter contract only, not billing completeness.

`dtech-aidlc telemetry collect-session --json` reads a session envelope on stdin and observes only the supplied main transcript. The [copyable synthetic example](docs/runbook.md#synthetic-manual-collection) creates disposable project/config roots and yields fresh input **150**, output **30**, cache reads **500**, cache creation **40**, two responses. It also shows the persisted SQLite event and authenticated `/api/events?session=Synthetic_A` inspection. `dtech-aidlc install` adds the [Stop and SessionEnd hooks](docs/runbook.md#stop-and-sessionend-hooks) to project settings and keeps existing hooks and status lines.

- Input is fresh/uncached; output includes source-reported thinking already, with no extra addition. Cache reads are hits, cache creation is writes; processed input is input + reads + creation (**690** in the example), only when all three are known.
- Numeric `0` is reported zero; `null` is unknown. `usage_status` is `available`, `partial`, or `unavailable`; `usage_reason` explains missing/invalid fields, coverage failures, limits, overflow, or source unavailability.
- Deduplicate by owning session and response ID, replacing repeated usage blocks rather than summing them. Resume with the same ID rescans retained history; new/forked IDs are independent. Sidechains/subagents, foreign owners, teammates, and unrecorded/background requests are excluded.
- Stop is a completed-turn checkpoint; SessionEnd is graceful-end observation, not crash recovery. Snapshots are **replacements, not deltas**: select newest `ts`, breaking ties by returned order. Never sum snapshots or hide a newer unavailable observation behind older counts.
- Source history loss/truncation can lower later counts; no automatic backfill. Queries cover newest **31 files**, default **1,000** events, maximum **5,000**, filtering before limits. Absence is unknown, never zero.
- Collection remains local, metadata-only, git-ignored, and best effort. Explicit output describes an observation, not guaranteed persistence. Errors are sanitized; `DTECH_AIDLC_TELEMETRY=off` prevents transcript access. Hook failures are silent; PATH, timeouts, crashes, and disabled hooks can leave stale/absent observations. The monitor shows a Session token usage card with the newest snapshot per session; session events are not shown as intent/stage traces.

## 📚 Docs

| Doc | For |
|---|---|
| [Runbook](docs/runbook.md) | How to run each stage and gate, setup beyond dtech-aidlc, what to measure, how to start small |
| [Cheatsheet](docs/cheatsheet.md) | Every command, section, status and common error on one page |
| [Changelog](CHANGELOG.md) | What changed in each release |

## 🧑‍💻 Develop

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Monitor styles: after a change to `crates/web/src/monitor/assets/tailwind.css` or `index.html`, rebuild `app.css` (Tailwind CLI 4.3.5, Node only on your machine) and commit all three: `T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i crates/web/src/monitor/assets/tailwind.css -o crates/web/src/monitor/assets/app.css --minify; rm -rf "$T"`

The Rust code is a Cargo workspace: `crates/core` (the library: workflow, hub, runner loop), and two apps on it that never depend on each other: `crates/cli` (`dtech-aidlc`, `dtech-aidlc-mcp`) and `crates/web` (`dtech-aidlc-web`, the dashboard and board). Either can run a hub's queue; a lock in `<hub>/.dtech-aidlc/runner.lock` lets only one at a time. Agent prompts, commands and artifact templates live in [`assets/`](assets) and are embedded at build time. The required sections of each artifact are the `## ` headings of its template.

## 📄 License

[MIT](LICENSE) © 2026 Duc Tran Huu

---

<div align="center">
<sub>Built with <a href="https://claude.com/claude-code">Claude Code</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="#top">Back to top ↑</a></sub>
</div>

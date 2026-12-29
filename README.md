<div align="center">

<img src=".github/banner.svg" alt="dtech-aidlc overview. Top: the six-stage loop Plan, Design, Build, Test, Deploy, Maintain, one artifact per stage and a human gate between stages, with Maintain feeding the next intent. Bottom: three apps on one shared Rust core: the dtech-aidlc CLI, the dtech-aidlc-mcp server for Claude Code, and the dtech-aidlc-web app with Board, Intent review, Monitor, Extensions and Settings. The core keeps intents in .dtech-aidlc/ files and machine state in one SQLite database; in hub mode a runner spawns claude -p sessions." width="100%">

<br>

[![Version](https://img.shields.io/github/v/release/doitsu2014/my-aidlc?style=flat-square&label=version&color=2563eb)](CHANGELOG.md)
[![CI](https://img.shields.io/github/actions/workflow/status/doitsu2014/my-aidlc/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/doitsu2014/my-aidlc/actions/workflows/ci.yml)
[![Tested on macOS and Linux](.github/badges/platform.svg)](.github/workflows/ci.yml)
[![Rust](.github/badges/rust.svg)](https://www.rust-lang.org/)
[![Claude Code](.github/badges/claude-code.svg)](#-install)
[![Local-first](.github/badges/local-first.svg)](docs/architecture/02-state.md)
[![License: MIT](.github/badges/license.svg)](LICENSE)

**[Quick start](#-quick-start)** · **[Apps](#-apps-at-a-glance)** · **[Install](docs/installation.md)** · **[CLI runbook](docs/cli-runbook.md)** · **[Architecture](docs/architecture/README.md)** · **[Changelog](CHANGELOG.md)**

</div>

---

**dtech-aidlc** runs every change through a six-stage loop: Plan, Design, Build, Test, Deploy, Maintain. Claude does the work of each stage and writes one artifact; you read it and approve the gate before the next stage starts. It is a small Rust tool that runs on your machine, with a CLI, an MCP server for Claude Code and a web app for the board and monitor.

## 💡 What it is

- 🧭 **One shape per stage.** One command, one subagent, one artifact, one gate. Nothing to configure before you start.
- ✅ **You hold the gates.** Each stage ends with a question: Approve, Reject, Go back, Skip or close. Claude cannot decide a gate on its own; see [why](docs/cli-runbook.md#why-claude-cannot-approve).
- 📜 **An audit trail for free.** The artifacts plus the history in `state.json` record who asked, what the agent made and who approved it.
- 🗂️ **Repo mode or hub mode.** Drive one project from Claude Code, or group tasks across repos in a hub where a runner starts Claude sessions for you.
- 🔒 **Local-first.** Everything listens on `127.0.0.1` only, behind a token. State is Markdown, JSON and one SQLite file. No CDN, no telemetry leaves the machine. The app asks GitHub once a day for the newest release and sends no hub data.

> [!TIP]
> New here? [Install](docs/installation.md) it, then read the [CLI runbook](docs/cli-runbook.md) once.

## 🧩 Apps at a glance

| App | Binary | Used by | What it does |
|---|---|---|---|
| **CLI** | `dtech-aidlc` | you in a terminal, and runner sessions | Install, start intents, report artifacts, decide gates, run a hub |
| **MCP server** | `dtech-aidlc-mcp` | Claude Code (stdio) | Five tools: `start`, `status`, `next`, `report`, `ask`. No gate tools |
| **Web app** | `dtech-aidlc-web` | your browser on `127.0.0.1:7420` | Board, Intent review, Monitor, Extensions and Settings; in hub mode it also runs the queue |

All three are thin layers over one Rust core, so the CLI and the web app always do the same thing.

### 📸 Screenshot catalogue

<table>
  <tr>
    <td width="50%" valign="top">
      <a href=".github/screenshots/board.png"><img src=".github/screenshots/board.png" alt="Board: a Needs you strip with gates waiting and blocked intents above New, Active and Done columns of task cards, each with a six-segment stage rail"></a>
      <br><b>Board</b>: tasks in New, Active and Done, with a <i>Needs you</i> inbox for gates waiting on you.
    </td>
    <td width="50%" valign="top">
      <a href=".github/screenshots/intent.png"><img src=".github/screenshots/intent.png" alt="Intent page: a six-stage stepper, the current artifact in tabs, and a decision card with Approve and Reject bound to the artifact revision"></a>
      <br><b>Intent review</b>: the stage stepper, artifacts as tabs and the decision card for the open gate.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href=".github/screenshots/monitor.png"><img src=".github/screenshots/monitor.png" alt="Monitor: sparkline tiles for sessions, agent time, tokens and errors, a stage-coloured activity chart, and intents, events and sessions cards"></a>
      <br><b>Monitor</b>: sessions, agent time, tokens and errors across every registered repo.
    </td>
    <td width="50%" valign="top">
      <a href=".github/screenshots/extensions.png"><img src=".github/screenshots/extensions.png" alt="Extensions: a tree of agent and template extensions with hub and repo markers, an editor with layer tabs and the resolved preview"></a>
      <br><b>Extensions</b>: project guidance per agent and template, by layer, with a Vim-capable editor.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <a href=".github/screenshots/settings.png"><img src=".github/screenshots/settings.png" alt="Settings: grouped sections for Machine, Hub and Integrations, showing the Workflow page with six gate tiles set to human or delegated"></a>
      <br><b>Settings</b>: access token, repos, gate policy per stage, GitHub and AI profiles.
    </td>
    <td width="50%" valign="top" align="center">
      <a href=".github/screenshots/mobile-intent.png"><img src=".github/screenshots/mobile-intent.png" alt="The intent page on a phone: the stage stepper and decision card stacked in one column" width="260"></a>
      <br><b>On a phone</b>: the intent page and decision card in one column.
    </td>
  </tr>
</table>

## 🔁 The loop

| | Stage | Command | Subagent | Artifact |
|:-:|---|---|---|---|
| 1 | **Plan** | `/dtech-aidlc-plan <idea>` | `dtech-aidlc-planner` · opus | `intent.md` |
| 2 | **Design** | `/dtech-aidlc-design` | `dtech-aidlc-designer` · opus | `spec.md` |
| 3 | **Build** | `/dtech-aidlc-build` | `dtech-aidlc-builder` · sonnet | `plan.md` + commits |
| 4 | **Test** | `/dtech-aidlc-test` | `dtech-aidlc-tester` · sonnet | `test-report.md` |
| 5 | **Deploy** | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` · sonnet | `review.md` + PR |
| 6 | **Maintain** | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` · sonnet | `maintain.md` → next intent |

`/dtech-aidlc-status` shows open intents and the one next action. Models per agent are set with `dtech-aidlc config model` ([models per agent](docs/cli-runbook.md#72-models-per-agent)).

**Optional: let it run to Test.** `/dtech-aidlc-loop <id>` hands one intent to the `dtech-aidlc-loop-manager`, which reports its current stage and stopping reason. In this command only, delegated reviewers decide the Plan, Design, Build and Test gates and the separate Build plan acceptance, each tied to the exact artifact revision; reviewer identity and independence are not a security guarantee. It repairs a failing stage at most twice, stops on missing, stale or ambiguous evidence, and never starts Deploy or Maintain. It is not a recurring job. Do not run concurrent operations on the same intent. Each write of the state is locked, but the work of a stage is not.

In a hub, each stage has a gate policy, `human` or `delegated`; Deploy and Maintain default to `human`. See [hub mode](docs/cli-runbook.md#74-hub-mode-from-the-terminal).

## 🏗️ Architecture

```mermaid
flowchart LR
    You(["You"])
    CC["Claude Code<br/>slash commands + 6 stage subagents"]
    CLI["dtech-aidlc<br/>CLI"]
    MCP["dtech-aidlc-mcp<br/>stdio MCP server"]
    Web["dtech-aidlc-web<br/>Board · Intent · Monitor · Extensions · Settings"]
    Core["dtech-aidlc-core<br/>shared Rust workflow"]
    Files[(".dtech-aidlc/<br/>intents · artifacts · config")]
    DB[("dtech-aidlc.db<br/>registry · tasks · runner · telemetry")]
    Runner["Hub runner"]
    Agent["claude -p sessions<br/>worktrees · PRs"]

    You --> CC
    You --> CLI
    You -->|"browser, 127.0.0.1"| Web
    CC -->|"start / status / next / report"| MCP
    CC -->|"decide, after your answer"| CLI
    CLI --> Core
    MCP --> Core
    Web --> Core
    Core <--> Files
    Core <--> DB
    Web -. "hub mode" .-> Runner
    CLI -. "hub run" .-> Runner
    Runner -->|"one session per stage"| Agent
    Agent -->|"report"| CLI
```

- **One core, thin apps.** The CLI, MCP server and web app call the same core functions; a parity test fails if the web app and CLI drift apart.
- **Files plus one database.** Intent state and artifacts are Markdown and JSON in `.dtech-aidlc/`, which you commit. Machine state (registry, tasks, runner, telemetry) is one SQLite file in `~/.dtech-aidlc/`.

| | Repo mode | Hub mode |
|---|---|---|
| **What** | One project | A folder that groups tasks across repos |
| **Set up** | `dtech-aidlc install` in the repo | `dtech-aidlc init --hub <dir>` |
| **Who runs stages** | You, with the slash commands in Claude Code | The runner spawns `claude -p` per stage |
| **Web app** | Monitor, Extensions (read-only), Settings | Board, Intent review, Monitor, Extensions, Settings |

Deep dive: [architecture docs](docs/architecture/README.md) (crates, state on disk, intent lifecycle, runner, apps, security).

## 📦 Install

No Rust needed on Linux x86_64 and macOS:

```sh
VERSION=2.43.0
TARGET=x86_64-unknown-linux-musl   # macOS: aarch64-apple-darwin (Apple silicon) or x86_64-apple-darwin (Intel)
archive=dtech-aidlc-$VERSION-$TARGET.tar.gz
curl -fLO "https://github.com/doitsu2014/my-aidlc/releases/download/v$VERSION/$archive"
curl -fLO "https://github.com/doitsu2014/my-aidlc/releases/download/v$VERSION/SHA256SUMS"
grep "  $archive\$" SHA256SUMS | sha256sum -c -   # must say OK; macOS: shasum -a 256 -c -
```

If it said `OK`:

```sh
mkdir -p "$HOME/.local/bin"            # must be on your PATH
tar -xzf "$archive" -C "$HOME/.local/bin" dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp

cd ~/your-project
dtech-aidlc install                    # Claude Code (default harness); safe to rerun
```

`install` adds the subagents, slash commands, gate deny rules and the MCP server to your project; your other settings stay. Restart Claude Code and approve the `dtech-aidlc` server. Rerun it after upgrading.

🔄 **Update:** Settings → Updates shows a newer release. Press the button, and the hub replaces its programs and restarts. Coming from 2.42.1 or older? Do the [first upgrade](docs/installation.md#first-upgrade-to-2430) by hand once.

🐳 **Docker:** `docker compose -f deploy/compose.yaml up -d` runs the web app with a hub in a container; see [deploy/README.md](deploy/README.md).

Building from source, what `install` writes, `repos.json` and hub setup: [installation guide](docs/installation.md).

## 🚀 Quick start

**Repo mode**, in Claude Code:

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

**Hub mode**, in a terminal:

```sh
dtech-aidlc init --hub ~/hubs/payments --name "Payments Hub"
cd ~/hubs/payments
dtech-aidlc repos add payments-api --github org/payments-api --description "Payments API"
dtech-aidlc task new "Refunds" --type feature --hints payments-api
dtech-aidlc start "Refund API" --task t-0001
dtech-aidlc-web        # prints http://127.0.0.1:7420/board#token=…
```

The runner picks up the intent and stops at each `human` gate for you to approve on the board. Every command: [CLI runbook](docs/cli-runbook.md#8-command-reference).

## 📚 Docs

| Doc | For |
|---|---|
| [Installation](docs/installation.md) | Install the binaries, add dtech-aidlc to a project, set up a hub, upgrade |
| [CLI runbook](docs/cli-runbook.md) | The loop, each stage and gate, features (loop, models, extensions, hub, telemetry), every command |
| [BRDs](docs/brd/README.md) | Requirements per component: CLI, app and hubs, MCP server |
| [Architecture](docs/architecture/README.md) | Crates, state, lifecycle, runner, apps, security |
| [Deploy](deploy/README.md) | Running the web app in Docker |
| [Design system](docs/design/README.md) | The v4 UI tokens and screens |
| [Changelog](CHANGELOG.md) | What changed in each release |

## 🧑‍💻 Develop

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The workspace has three crates: `crates/core` (all workflow logic), `crates/cli` and `crates/web`. Agent prompts, commands and artifact templates live in [`assets/`](assets) and are embedded at build time. See [01 · Codebase](docs/architecture/01-codebase.md).

## 📄 License

[MIT](LICENSE) © 2026 Duc Tran Huu

---

<div align="center">
<sub>Built with <a href="https://claude.com/claude-code">Claude Code</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="#top">Back to top ↑</a></sub>
</div>

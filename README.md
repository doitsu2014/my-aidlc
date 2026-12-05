<div align="center">

<img src=".github/logo-fancy.svg" alt="dtech-aidlc logo: a Rust crab walking the six stages of the loop" width="112">

<img src=".github/banner.svg" alt="dtech-aidlc: the AI-native SDLC loop — Plan, Design, Build, Test, Deploy, Maintain around the harness, with a human gate between every stage" width="100%">

<br>

[![Version](.github/badges/version.svg)](CHANGELOG.md)
[![Rust](.github/badges/rust.svg)](https://www.rust-lang.org/)
[![Claude Code](.github/badges/claude-code.svg)](#-install)
[![Local-first](.github/badges/local-first.svg)](#-state)

**[Quick start](#-quick-start)** · **[Runbook](docs/runbook.md)** · **[Cheatsheet](docs/cheatsheet.md)** · **[Changelog](CHANGELOG.md)**

</div>

---

**dtech-aidlc** runs every change through a six-stage loop. Claude does the work. You approve each gate.
Each stage ends with one committed artifact, and the next stage starts by reading it.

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

## ✨ Why

- 🧭 **One shape per stage.** One command, one subagent, one artifact, one gate. Nothing to configure before you start.
- ✅ **Humans decide.** Each stage ends with a question (AskUserQuestion): Approve, Reject, Go back, Skip or close. Claude runs the gate with `dtech-aidlc decide` only after you answer, and the Claude Code permission prompt for `decide` stays on by default. The typed verbs exist only on the CLI: Claude cannot reach them over MCP, and deny rules block them in its shell.
- 🎛️ **Model per agent.** Opus where mistakes cost most, Sonnet or Haiku elsewhere. Written to the subagent file, so Claude Code applies it natively.
- 📜 **Audit trail for free.** Artifacts plus `state.json` history record who asked, what the agent made and who approved it.
- 📈 **Telemetry built in.** Trace = intent, span = stage, from both CLI and MCP, with a local dashboard.
- 🦀 **Small and local.** One Rust crate, two dependencies (`serde_json` and `rusqlite` with bundled SQLite; building needs a C compiler), no network calls.

## 📊 Watch the loop live

`dtech-aidlc monitor` opens a local dashboard: every intent, where it waits, how much agent time and how many tokens it used, and what failed.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/screenshots/monitor-dark.png">
  <img src=".github/screenshots/monitor-light.png" alt="dtech-aidlc monitor: intents with stage progress in a sidebar, tiles for sessions, agent time, tokens and errors, an activity chart by agent, and token usage per session" width="100%">
</picture>

- 🗂️ **Every intent in one sidebar**, with its stage progress.
- ⏱️ **Sessions, agent time, tokens and errors** for 7, 30 or 90 days, with the change from the period before.
- 📈 **Activity by agent or by stage**, so you see which stage takes the time.
- 🌗 **Dark and light**, with one button. Local only: `127.0.0.1`, token-guarded, no CDN.

## 📦 Install

```sh
git clone https://github.com/doitsu2014/my-aidlc && cd my-aidlc
cargo install --path . --locked        # installs dtech-aidlc and dtech-aidlc-mcp

cd ~/your-project
dtech-aidlc install                    # Claude Code (default harness); safe to rerun
```

`install` writes the 6 subagents and 7 slash commands to `.claude/`, adds the 5 typed-gate deny rules to `.claude/settings.json` and registers the MCP server in `.mcp.json`. Your other settings and servers stay. Restart Claude Code and approve the `dtech-aidlc` server. Project-specific agent knowledge and template additions are optional files under `.dtech-aidlc/`; see [Project-specific guidance](#project-specific-guidance). Rerun `dtech-aidlc install` after upgrading the binary to refresh installed prompts and commands.

## Project-specific guidance

Optional project-authored guidance is read from the project root on each stage invocation:

- `.dtech-aidlc/agents/<agent>.md` supplements the exact standard agent name (`dtech-aidlc-planner`, `dtech-aidlc-designer`, `dtech-aidlc-builder`, `dtech-aidlc-tester`, `dtech-aidlc-releaser`, or `dtech-aidlc-operator`).
- `.dtech-aidlc/templates/<stage>.md` adds required artifact sections for the exact stage (`plan`, `design`, `build`, `test`, `deploy`, or `maintain`). A fragment uses one or more `## ` headings with substantive bodies. Headings must be unique (case-insensitively) and cannot duplicate standard sections. These headings become required sections; guidance in a fragment is not copied automatically into the artifact.

For example, to request an opt-in design mockup, create `.dtech-aidlc/agents/dtech-aidlc-designer.md`:

```markdown
When useful to explain the design, create a supporting HTML mockup at
`mockups/design-preview.html` under the current intent directory. Do not overwrite
an existing file. Keep it self-contained and locally previewable: no network,
CDN, external fonts, remote scripts, services, credentials, or real personal data.
Use clearly illustrative sample data. In the spec's `## Screen designs` section,
link each depicted screen and interaction to requirement IDs and relevant system
paths; explicitly mark missing system evidence instead of inventing it. The mockup
is supplementary; the spec and human review remain authoritative.
```

Create `.dtech-aidlc/templates/design.md`:

```markdown
## Screen designs
For each screen or interaction in an optional mockup, link the requirement IDs and
system file paths that ground it. State explicitly when evidence is missing. Identify
mockups as illustrative and supplementary.
```

Run the usual design stage. The resulting spec should link to the mockup using a relative path, map each depicted screen/interaction to requirements and system evidence (or say evidence is missing), and never replace an existing project file. Open the HTML locally and review grounding, illustrative data, local-only behavior, appearance, and consistency with the spec before approval. Heading validation cannot establish visual or semantic correctness.

Standard agent and stage instructions take precedence over project guidance; conflicts must be surfaced for human review. Extensions are trusted project-authored Markdown, not a security boundary. Missing files mean no extension. Present unreadable, invalid UTF-8, malformed, or project-root-escaping extension files produce an error rather than silently falling back. Paths are resolved only from known stage/agent names under the current project root; no home/global fallback is used. Extension contents are not persisted in state or telemetry.

The current files are re-read for each `next` and `report`. Changing a template after a brief can change required headings and make report fail; obtain a fresh brief and ensure the artifact matches. Extensions are project files, not installed prompts. To receive updated built-in commands and agents after upgrading dtech-aidlc, rerun `dtech-aidlc install`.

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
dtech-aidlc config model [<agent> <model>]          opus | sonnet | haiku | fable | inherit | claude-<id> | default

dtech-aidlc start "<idea>" [--parent <id>]
dtech-aidlc status [<id>]
dtech-aidlc next [<id>]
dtech-aidlc report [<id>] <stage>

dtech-aidlc approve <id> <stage> [--note "…"]       people only
dtech-aidlc reject  <id> <stage> --note "…"         people only
dtech-aidlc back    <id> <stage> --note "…"         people only: go back to an earlier stage
dtech-aidlc skip    <id> <stage> --reason "…"       people only
dtech-aidlc close   <id> --reason "…"               people only

dtech-aidlc decide <id> <approve|reject|back|skip|close|plan-accept> [<stage>] [--note "…"]   Claude, after you answer a question

dtech-aidlc monitor [--port <n>]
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
dtech-aidlc monitor        # read-only dashboard on 127.0.0.1, token-guarded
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

Monitor styles: after a change to `rust-cli/monitor/assets/tailwind.css` or `index.html`, rebuild `app.css` (Tailwind CLI 4.3.5, Node only on your machine) and commit all three: `T=$(mktemp -d) && npm i -s --no-save --prefix "$T" tailwindcss@4.3.5 @tailwindcss/cli@4.3.5 && NODE_PATH="$T/node_modules" "$T/node_modules/.bin/tailwindcss" -i rust-cli/monitor/assets/tailwind.css -o rust-cli/monitor/assets/app.css --minify; rm -rf "$T"`

Agent prompts, commands and artifact templates live in [`core/`](core) and are embedded at build time. The required sections of each artifact are the `## ` headings of its template.

## 📄 License

[MIT](LICENSE) © 2026 Duc Tran Huu

---

<div align="center">
<sub>Built with <a href="https://claude.com/claude-code">Claude Code</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="#top">Back to top ↑</a></sub>
</div>

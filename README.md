<div align="center">

# dtech-aidlc

### The AI-native SDLC loop, governed by humans.

[![Version](.github/badges/version.svg)](CHANGELOG.md)
[![Rust](.github/badges/rust.svg)](https://www.rust-lang.org/)
[![Claude Code](.github/badges/claude-code.svg)](#install)
[![Local-first](.github/badges/local-first.svg)](#state)

</div>

dtech-aidlc runs a change through the six-stage loop from Anthropic's
[AI-Native SDLC Playbook](docs/ai-native-sdlc-playbook.md). Claude does the work at each stage. A person approves each gate.

```
plan → design → build → test → deploy → maintain ─┐
  ↑                                                │
  └──────────── next intent (parent = this one) ───┘
```

Each stage has one slash command, one subagent and one artifact:

| Stage | Command | Subagent (default model) | Artifact |
|---|---|---|---|
| Plan | `/dtech-aidlc-plan <idea>` | `dtech-aidlc-planner` (sonnet) | `intent.md` |
| Design | `/dtech-aidlc-design` | `dtech-aidlc-designer` (opus) | `spec.md` |
| Build | `/dtech-aidlc-build` | `dtech-aidlc-builder` (opus) | `plan.md` + commits |
| Test | `/dtech-aidlc-test` | `dtech-aidlc-tester` (sonnet) | `test-report.md` |
| Deploy | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` (sonnet) | `review.md` + PR |
| Maintain | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` (sonnet) | `maintain.md` |

`/dtech-aidlc-status` shows open intents and the next action.

## Install

```sh
cargo install --path . --locked     # installs dtech-aidlc and dtech-aidlc-mcp
cd your-project
dtech-aidlc install                 # Claude Code is the default (and only) harness today
```

`install` writes, and is safe to rerun:

- `.claude/agents/dtech-aidlc-*.md`: the 6 subagents, with the model from your config
- `.claude/commands/dtech-aidlc-*.md`: the 7 slash commands
- `.claude/settings.json`: deny rules for `dtech-aidlc approve|reject|skip` (other settings are kept)
- `.mcp.json`: the `dtech-aidlc` MCP server (other servers are kept)

Restart Claude Code and approve the MCP server when asked.

## How a loop runs

1. `/dtech-aidlc-plan Add pagination to the customer API` starts an intent. The planner writes `intent.md`, and the command checks it with `report`.
2. You read the artifact, then approve or reject it in your shell (or with `!` in Claude Code):
   ```sh
   dtech-aidlc approve add-pagination-to-the-customer-api plan
   dtech-aidlc reject  add-pagination-to-the-customer-api plan --note "who are the users?"
   ```
3. Run the next stage's command. Repeat until maintain. If `maintain.md` names a next intent, start it with `/dtech-aidlc-plan --parent <id> <idea>`.

Reject an earlier stage (for example `design` while at build) to send it back. Every later stage returns to pending too. Skip a stage you do not need with `dtech-aidlc skip <id> <stage> --reason "..."`.

## CLI

```
dtech-aidlc install [--harness claude]
dtech-aidlc config model [<agent> <model>]    opus | sonnet | haiku | fable | inherit | claude-<id> | default
dtech-aidlc start "<idea>" [--parent <id>]
dtech-aidlc status [<id>]
dtech-aidlc next [<id>]
dtech-aidlc report [<id>] <stage>
dtech-aidlc approve <id> <stage> [--note "..."]     # people only
dtech-aidlc reject  <id> <stage> --note "..."       # people only
dtech-aidlc skip    <id> <stage> --reason "..."     # people only
dtech-aidlc monitor [--port <n>]
```

Add `--json` to any command for machine-readable output.

**MCP tools** (`dtech-aidlc-mcp`): `start`, `status`, `next`, `report`. The gates are not exposed over MCP.

## Who approves

Only people run the gates. Two layers enforce this:

- The installed deny rules stop Claude's Bash tool from running `dtech-aidlc approve|reject|skip`. Claude Code documents Bash rules as a guard against mistakes, not a security boundary: `sh -c '…'` is not matched.
- Every gate records `by` (`$DTECH_AIDLC_ACTOR` or the OS user) and `origin` (`claude-session` when run inside Claude Code, otherwise `terminal`) in `state.json` and telemetry, so a gate run from a session is visible.

## Model per agent

```sh
dtech-aidlc config model dtech-aidlc-tester haiku     # writes .dtech-aidlc/config.json and the subagent file
dtech-aidlc config model dtech-aidlc-tester default   # back to the prompt's default
dtech-aidlc config model                              # list
```

Claude Code reads the model from the subagent's frontmatter, so no prompt has to repeat it.

## State

```
.dtech-aidlc/
  config.json          model per agent
  lessons.md           lessons from maintain, read by plan and design
  telemetry/           events-<date>.jsonl (git-ignored)
  intents/<id>/
    state.json
    intent.md spec.md plan.md test-report.md review.md maintain.md
```

Commit `intents/` and `lessons.md`: the chain of artifacts is the audit trail.

## Telemetry

The core writes one JSON line per operation, from the CLI and from MCP. Trace = intent (`trace_id`), span = stage (`span_id`). Fields: event, stage, agent, model, via (`cli`/`mcp`), origin, outcome, ms. Titles, notes and artifact text are never recorded. Turn it off with `DTECH_AIDLC_TELEMETRY=off`.

`dtech-aidlc monitor` serves a read-only dashboard on `127.0.0.1`, guarded by a random token.

## Develop

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Agent prompts, commands and artifact templates live in `core/` and are embedded at build time. Required artifact sections are the `## ` headings of each template.

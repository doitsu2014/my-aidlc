# BRD CLI-02 — Install and project configuration

| Field | Value |
|---|---|
| Area | INST |
| Component | CLI `dtech-aidlc` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | v2 (install), 2.13.0 (`.mcp.json` → `dtech-aidlc-mcp`), 2.14.0 (registry), 2.25.0 (`config reload`), 2.35.0 (deny rule for `intent remove`), 2.37.0 (deny rule for `task delete`) |
| Related | [CLI-01 Workflow](01-workflow.md), [CLI-03 Registry](03-machine-registry.md), [MCP-01](../mcp/01-mcp-server.md), [Installation](../../installation.md) |

## 1. Summary

`dtech-aidlc install` projects the stage agents, slash commands, gate guard, telemetry hooks and MCP server into a repo's Claude Code setup, and registers the repo on the machine. `config model` sets the model per agent. Installing the binaries themselves is in the [installation guide](../../installation.md).

## 2. Problem

Each repo needs the same agents, commands, permission rules and MCP entry, and they must stay in step with the binary. Hand-copying them drifts, and a reinstall must not destroy a user's own settings.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One-command setup | Commands from clone to first `start` | 1 (`install`) |
| Safe re-run | User entries lost on reinstall | 0 |
| Stable entry point | Installed repos broken by an upgrade | 0 |

## 4. Scope

**In:** `install [--harness claude]`, the files it writes, registry entry, `config model`, `config reload`, Mode 1 `repos.json` listing, `lessons.md`.
**Out:** building and installing binaries ([installation guide](../../installation.md)); hub creation (`init --hub`, see [App-03](../app-hubs/03-hub-tasks.md)); harnesses other than Claude Code.

## 5. Users

Developer (Mode 1), maintainer.

## 6. Process

```mermaid
flowchart LR
    I["dtech-aidlc install"] --> A[".claude/agents/*.md<br/>7 agents, model line from config"]
    I --> C[".claude/commands/*.md<br/>9 slash commands"]
    I --> S[".claude/settings.json<br/>+ deny gate commands, intent remove and task delete<br/>+ Stop/SessionEnd telemetry hook"]
    I --> M[".mcp.json<br/>dtech-aidlc-mcp --project ."]
    I --> K[".dtech-aidlc/config.json<br/>created as {} if missing"]
    I --> R[("~/.dtech-aidlc/dtech-aidlc.db<br/>roots")]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-INST-01 | `install [--harness claude]` writes 7 agents to `.claude/agents/`, 9 slash commands to `.claude/commands/`, and merges `.claude/settings.json` and `.mcp.json`; `claude` is the only harness | M |
| BR-INST-02 | Settings merge adds the deny rules `Bash(dtech-aidlc approve\|reject\|back\|skip\|close:*)`, `Bash(dtech-aidlc intent remove:*)` and `Bash(dtech-aidlc task delete:*)` without duplicates and keeps every other entry | M |
| BR-INST-03 | Settings merge adds `dtech-aidlc telemetry collect-session --hook \|\| true` to the `Stop` and `SessionEnd` hooks (timeout 5 s) once; a malformed `hooks` value is an error, never overwritten | M |
| BR-INST-04 | `.mcp.json` gets `mcpServers.dtech-aidlc = {"command": "dtech-aidlc-mcp", "args": ["--project", "."]}`; other servers are kept | M |
| BR-INST-05 | `install` creates `.dtech-aidlc/config.json` as `{}` when missing and registers the repo in the machine registry; running it again changes nothing | M |
| BR-INST-06 | `config model` lists each agent's model; `config model <agent> <model>` takes `opus`, `sonnet`, `haiku`, `fable`, `inherit`, a `claude-<id>`, or `default` (clears), and rewrites the agent's installed `model:` line | M |
| BR-INST-07 | `config reload <agent>` writes the agent's configured model to its installed agent files again | S |
| BR-INST-08 | `config model` changes are audited like the board's Settings → Agents; in a hub it prints each agent's resolved model | S |
| BR-INST-09 | `repos` lists `.dtech-aidlc/repos.json` (Mode 1: repository dependencies the agents may read) | C |
| BR-INST-10 | `.dtech-aidlc/lessons.md`, when present, is an input of the Plan brief | S |

## 8. Non-functional requirements

- Writes are atomic (`write_atomic`), so an interrupted install leaves the old file.
- `install` needs a resolvable home folder (for the registry).

## 9. Data

| File | Content |
|---|---|
| `.claude/agents/<agent>.md` | Agent prompt from `assets/agents/`, `model:` from config |
| `.claude/commands/<cmd>.md` | Slash commands from `assets/commands/` |
| `.claude/settings.json` | `permissions.deny`, `hooks.Stop`, `hooks.SessionEnd` |
| `.mcp.json` | `mcpServers.dtech-aidlc` |
| `.dtech-aidlc/config.json` | `{"agents": {"<agent>": "<model>"}}` in Mode 1 |
| `.dtech-aidlc/repos.json`, `lessons.md`, `agents/`, `templates/` | Optional |

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-INST-01 | Running `install` twice gives the same files and one registry row |
| AC-INST-02 | A user's own deny rules, hooks and MCP servers survive `install` |
| AC-INST-03 | After `config model dtech-aidlc-builder opus`, the installed builder agent says `model: opus` |
| AC-INST-04 | `.mcp.json` launches `dtech-aidlc-mcp --project .` |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| `install` fails when no home folder can be resolved (e.g. CI without `HOME`) | Documented |
| A stale `dtech-aidlc` (≤ 2.0.6) on PATH would exit 2 on `--hook`; the `\|\| true` keeps Claude Code turns from blocking | Mitigated |

## 12. Risks, dependencies, open questions

- **Dependency:** Claude Code settings and MCP config formats.
- **Open:** support a second harness (the `Harness` table has one row today).

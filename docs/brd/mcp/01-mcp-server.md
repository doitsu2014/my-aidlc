# BRD MCP-01 — MCP server

| Field | Value |
|---|---|
| Area | MCP |
| Component | MCP server `dtech-aidlc-mcp` |
| Document version | 1.0 · 2026-12-21 · Final |
| Delivered in | v2 (inside the CLI), 2.13.0 (own binary), 2.19.0 (`dtech-aidlc-app mcp` removed), 2.27.0 (`ask`) |
| Related | [00 Overview](../00-overview.md), [CLI-01 Workflow](../cli/01-workflow.md), [CLI-02 Install](../cli/02-install-config.md), [App-06 Runner](../app-hubs/06-runner.md) |

## 1. Summary

`dtech-aidlc-mcp` gives an interactive Claude Code session the loop as MCP tools: `start`, `status`, `next`, `report` and `ask`. It is a small stdio JSON-RPC server that calls the same core functions as the CLI. Gate decisions are deliberately not exposed: an agent can move its own work to `ready`, never approve it.

## 2. Problem

An agent driving the loop through shell commands needs Bash permission and parses text output. A typed tool interface is safer and clearer, but it must not become a back door to the gates.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| The loop without a shell | Loop steps an agent cannot do through MCP (other than gates) | 0 |
| No gate back door | Gate or `decide` tools offered | 0 |
| Stable entry point | Installed repos broken by an upgrade | 0 |

## 4. Scope

**In:** the stdio protocol, the five tools, launch via `.mcp.json`, error shapes, telemetry.
**Out:** gates (`approve`, `reject`, `back`, `skip`, `close`, `decide`), review (`review`), tasks, settings, runner control; network transports; runner sessions (they load no MCP).

## 5. Users

AI agent in an interactive Claude Code session (Mode 1 repo or a hub folder); developer (indirectly).

## 6. Process

```mermaid
sequenceDiagram
    participant CC as Claude Code
    participant M as dtech-aidlc-mcp --project .
    participant C as core
    CC->>M: initialize (protocolVersion)
    M-->>CC: capabilities.tools, serverInfo
    CC->>M: tools/list
    M-->>CC: start, status, next, report, ask
    CC->>M: tools/call next {id}
    M->>C: intent::next(root, "mcp", id)
    C-->>M: brief
    M-->>CC: content text + structuredContent, isError false
    CC->>M: tools/call report {id, stage}
    M->>C: intent::report
    M-->>CC: ready, or the missing sections (isError true)
    Note over CC,M: approve / reject: CLI only, by a person
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-MCP-01 | `dtech-aidlc-mcp [--project <dir>]` serves one project root (default `.`); a missing folder or bad arguments exit 1 with a message on stderr | M |
| BR-MCP-02 | `install` registers it in `.mcp.json` as `{"command": "dtech-aidlc-mcp", "args": ["--project", "."]}` under the name `dtech-aidlc` (tools appear as `mcp__dtech-aidlc__<tool>`) | M |
| BR-MCP-03 | Tool `start {title, parent?}` creates an intent at Plan and returns its id | M |
| BR-MCP-04 | Tool `status {id?}` lists intents, or one intent's stages, artifacts and history | M |
| BR-MCP-05 | Tool `next {id?}` returns the stage brief: agent, model, input files, output path, required headings, template, next action | M |
| BR-MCP-06 | Tool `report {id?, stage}` checks the artifact's required sections and marks the stage ready, or lists the missing or empty sections; `stage` is an enum of the six stages | M |
| BR-MCP-07 | Tool `ask {id, context?, questions[1..8]}` (each question: `text`, optional `id`, `options` ≤ 8, `multi`, `other`) stores questions for a person; the session then stops without reporting; in a hub the runner waits in `needs_input` and the Board shows a survey | S |
| BR-MCP-08 | `id` is optional for `status`, `next`, `report` when exactly one intent is open | M |
| BR-MCP-09 | No tool for `approve`, `reject`, `back`, `skip`, `close`, `decide` or `review`; these stay CLI-only and are denied to Claude Code by `install` | M |
| BR-MCP-10 | Every call goes through the same core functions as the CLI with actor `mcp`, so state, history and telemetry match the CLI | M |
| BR-MCP-11 | Tool results carry the core result as JSON text and as `structuredContent`; a refusal is `isError: true` with `{"error": "<message>"}`; an unknown tool is JSON-RPC error -32602 | M |
| BR-MCP-12 | Protocol: JSON-RPC 2.0, one message per line on stdio; versions 2025-11-25 and 2025-06-18 via `initialize`, 2026-07-28 via per-request `_meta` (and `server/discover`); `ping` supported; requests before `initialize` without `_meta` are refused with a message naming the supported versions | M |
| BR-MCP-13 | Robust framing: lines over 1 MiB are drained and answered with an invalid-request error; bad UTF-8 or JSON is a -32700 parse error; the session continues; it ends on EOF (exit 0) or a stdout write error (exit 1) | M |
| BR-MCP-14 | Token usage of the session's MCP calls is attributed to the intent ids they name (`mcp__dtech-aidlc__*` with `id`, and `start`) | S |

## 8. Non-functional requirements

- Hand-written protocol layer (ADR-001), no MCP SDK dependency; the `(method, params) → Result` boundary keeps an SDK swap contained.
- No network, no listening socket; runs as the user, one process per Claude Code session.
- Runs on macOS, Linux and Windows (NFR-COM-01).
- Error replies carry fixed messages; no frame content reaches logs.

## 9. Data

No own data. Reads and writes the project's `.dtech-aidlc/intents/<id>/` through core (`state.json`, `questions.json`); telemetry rows in `~/.dtech-aidlc/dtech-aidlc.db`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-MCP-01 | `tools/list` returns exactly `start`, `status`, `next`, `report`, `ask` |
| AC-MCP-02 | `tools/call approve` returns "Unknown tool: approve" |
| AC-MCP-03 | `report` with a missing section returns `isError: true` naming it and leaves the stage `pending` |
| AC-MCP-04 | An intent started via MCP and one started via the CLI have the same state shape; history `by`/`via` differ only in the actor |
| AC-MCP-05 | A 2 MiB line is refused and the next request is still answered |
| AC-MCP-06 | After `install`, Claude Code lists the server as `dtech-aidlc` and can call `next` |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| `docs/architecture/05-apps.md` and its README still say "4 tools"; the code has 5 since 2.27.0 | Docs only |
| Hub runner sessions load no MCP, so `ask` over MCP serves only interactive sessions; runner sessions use `dtech-aidlc ask` | By design |
| One server serves one root; a Claude Code session spanning several repos needs one entry per repo | Minor |

## 12. Risks, dependencies, open questions

- **Dependency:** MCP protocol versions in Claude Code; a new version needs a code change in `crates/core/src/mcp_protocol.rs`.
- **Risk:** a future tool added carelessly could expose a gate. Mitigation: BR-MCP-09 and AC-MCP-01 pin the list.
- **Open:** should MCP offer task tools (`task list`, `start --task`) for hub folders, or stay loop-only?
- **Open:** should `ask` be refused in Mode 1, where no runner reads `needs_input`? (Today it stores the questions; the developer answers in the session.)

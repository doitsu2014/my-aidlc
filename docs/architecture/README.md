# dtech-aidlc architecture

As built in **2.44.0**. The documents describe how the system is put together: crates, state on disk, the intent lifecycle, the runner, the apps and the security boundary. Requirements live in the [BRDs](../brd/README.md); planned changes live in [plans](../plans/); the UI design lives in [design](../design/README.md).

| Doc | What it covers |
|---|---|
| [01 · Codebase](01-codebase.md) | Workspace, crates, dependency rule, core module map, embedded assets, build, test, CI |
| [02 · State](02-state.md) | Every file on disk for the machine home, a Mode 1 repo and a hub; the machine database; formats, atomic writes and locks |
| [03 · Intent lifecycle](03-intent-lifecycle.md) | Stages, gate policies, revisions, report/approve/reject/back/skip/close, delegated review, tasks, audit |
| [04 · Runner](04-runner.md) | Hub runner loop and states, spawning `claude -p`, environment and secrets, worktrees, PRs, GitHub auth, AI profiles |
| [05 · Apps](05-apps.md) | CLI, MCP server, web server (HTTP, auth, API), Leptos front end, CLI ↔ web parity |
| [06 · Security](06-security.md) | Trust boundary, controls by layer, known gaps |

## System context

```mermaid
flowchart LR
    Dev["Developer · Mode 1"]
    Owner["Hub owner / reviewer · Mode 2"]
    subgraph Machine["User's machine (127.0.0.1 only)"]
        CC["Claude Code (interactive)"]
        MCP["dtech-aidlc-mcp<br/>stdio JSON-RPC"]
        CLI["dtech-aidlc CLI"]
        Web["dtech-aidlc-web<br/>axum + Leptos"]
        Runner["Hub runner<br/>(thread in web, or hub run)"]
        Agent["claude -p<br/>unattended session"]
        Term["Terminal of the Assistant<br/>shell + claude"]
        Core["dtech-aidlc-core"]
        Files[("JSON / Markdown state<br/>dtech-aidlc.db (SQLite)")]
        KC[("OS keychain")]
    end
    GH["GitHub<br/>repos · PRs · CI"]
    LLM["Anthropic API / gateway"]

    Dev --> CC --> MCP --> Core
    Dev --> CLI --> Core
    Owner -->|"browser + bearer token"| Web --> Core
    Owner --> CLI
    Web --> Runner
    CLI -->|"hub run"| Runner
    Runner -->|"spawn, fresh env"| Agent
    Runner --> KC
    Web -->|"PTY, private socket"| Term
    Term --> LLM
    Agent -->|"dtech-aidlc report / review"| CLI
    Core <--> Files
    Agent --> GH
    Agent --> LLM
    Web -->|"gh pr list (read-only)"| GH
```

## Containers

| Container | Binary · crate | Talks to | Notes |
|---|---|---|---|
| Core | library `dtech-aidlc-core` | files, SQLite, keychain, `git`, `gh`, `claude` | All workflow logic. Every app calls it in-process |
| CLI | `dtech-aidlc` · `crates/cli` | core | People and `claude -p` sessions use it. Gate commands are for people |
| MCP server | `dtech-aidlc-mcp` · `crates/cli` | core | Hand-written stdio JSON-RPC with 5 tools: `start`, `status`, `next`, `report`, `ask` |
| Web app | `dtech-aidlc-web` · `crates/web` | core, browser | axum/hyper HTTP/1.1 on `127.0.0.1`; Leptos SSR + WASM hydrate; hosts the runner thread and the Assistant's terminal |
| Runner | `runner_loop` in core | core, `claude -p`, `git`, keychain | Unix only; one per hub, guarded by a file lock |

## Architectural principles (as practised)

1. **One core, thin apps.** The CLI, MCP and web call the same core functions. `core::parity` lists each web route against its CLI command and core function, and a test fails on any gap.
2. **Files plus one machine database.** Intent state, config and extensions are JSON and Markdown under `.dtech-aidlc/`, written atomically (`util::write_atomic`). Machine-local state (registry, port, audits, tasks, runner state, AI test results, telemetry) is one SQLite file, `<home>/dtech-aidlc.db`, written in `BEGIN IMMEDIATE` transactions.
3. **Humans hold the gates.** Agents of a stage never hold the board token, never decide a `human` gate and never merge. Code checks, Claude Code permission rules and the runner's environment all enforce this; see [06](06-security.md).
4. **Revisions bind decisions.** Each report hashes its artifact. Approve and reject must name that revision, so a stale page or agent cannot decide on content it hasn't seen.
5. **Local-first and hermetic.** Nothing listens beyond `127.0.0.1`. Tests use fake `claude` and `gh` scripts, never the network or the user's home directory. The contract tests are the exception: they run the real `claude` against a scripted model on the same machine.

## Known gaps (cross-cutting)

| Gap | Where | Doc |
|---|---|---|
| A moved hub's database rows stay under its old path; no relink yet | `db.rs` | [02](02-state.md#machine-database) |
| The "max 2 repairs per stage" limit lives only in prompt text, not code | `assets/agents/dtech-aidlc-loop-manager.md` | [03](03-intent-lifecycle.md#delegated-review) |
| Agents may run `git push` and `gh pr create` (by design for Deploy); only `gh pr merge` is denied | `spawn.rs` | [06](06-security.md#known-gaps) |
| `dtech-aidlc hub run` stopped with Ctrl-C leaves sessions running | BRD 08 | [04](04-runner.md) |
| No runner, no keychain and no Terminal view on Windows, so no Assistant chat there | `#[cfg(unix)]` | [01](01-codebase.md) |
| Releases are not signed; the checksums come from the same release | `release-assets.yml` | [06](06-security.md#install-files) |

## Changes in flight

[v4 UI redesign](../plans/v4-ui-redesign/v4-ui-redesign.md) changes only the web front end, plus one core change: `task::list` gains `intents_detail`. Its impact on this architecture is noted in [05 · Apps](05-apps.md#v4-ui-impact).

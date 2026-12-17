# BRD 01 — Core workspace

| Field | Value |
|---|---|
| Area | CORE |
| Delivered in | P0 · 2.13.0 · `feat/v3-p0-workspace-split` |
| Related | [00 Overview](00-overview.md) |

## 1. Summary

Split the single Rust CLI into a Cargo workspace: a shared library (`crates/core`), the orchestration app (`crates/app`) and the CLI (`crates/cli`). Move the markdown prompts from `core/` to `assets/`. No behaviour change.

## 2. Problem

All logic, the MCP server and the monitor sit in one crate. Building an app on top means duplicating code or coupling everything further.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One shared library | Workflow logic outside `crates/core` | None |
| No regression | Existing tests passing unchanged in logic | 100% |
| Smooth upgrade | Installed repos still work after upgrade | Yes |

## 4. Scope

**In:** workspace layout, `assets/` rename, `dtech-aidlc-app` binary with `mcp` and `serve`, deprecated `dtech-aidlc-mcp` alias, CI with `--workspace`.
**Out:** any new feature.

## 5. Users

Maintainers (structure), developers (unchanged CLI), installed repos (unchanged MCP entry point).

## 6. Process

```mermaid
flowchart TB
    subgraph assets["assets/"]
        AG["agents/*.md"]
        CM["commands/*.md"]
        TP["templates/*.md"]
    end
    subgraph core["crates/core (lib)"]
        L["intent · stages · artifact · config · store<br/>telemetry · repos · session_usage · install · util"]
    end
    subgraph app["crates/app (bin dtech-aidlc-app)"]
        MCPS["mcp — stdio, one per Claude Code session"]
        SRV["serve — localhost HTTP daemon"]
    end
    subgraph cli["crates/cli"]
        B1["bin dtech-aidlc"]
        B2["bin dtech-aidlc-mcp (deprecated alias)"]
    end
    assets -->|"include_str!"| core
    MCPS --> core
    SRV --> core
    B1 --> core
    B2 --> MCPS
```

`app` is one binary but two processes: MCP must be stdio per session; `serve` is a long-running daemon.

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-CORE-01 | All workflow logic lives in `crates/core` and is used by CLI, MCP and app | M |
| BR-CORE-02 | Prompts live in `assets/` and are embedded in the binaries | M |
| BR-CORE-03 | `dtech-aidlc-app mcp` serves MCP over stdio; `dtech-aidlc-app serve` runs the web app | M |
| BR-CORE-04 | `dtech-aidlc-mcp` keeps working for at least one release | M |
| BR-CORE-05 | Mode 1 behaviour equals 2.12.0: installed files, `.mcp.json`, MCP tool list, monitor responses | M |
| BR-CORE-06 | CI builds, tests and lints the whole workspace | M |

## 8. Non-functional requirements

- No new third-party crates.
- `Cargo.lock` changes only first-party crate entries.

## 9. Data

No data format changes.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-CORE-01 | `cargo test --workspace --locked` passes with test logic unchanged (imports only) |
| AC-CORE-02 | `cargo clippy --workspace --all-targets -- -D warnings` is clean |
| AC-CORE-03 | Install tree and stdout match 2.12.0; `.mcp.json` unchanged |
| AC-CORE-04 | MCP tools list is `start`, `status`, `next`, `report` via both entry points |
| AC-CORE-05 | CI is green on Windows, macOS and Linux |

## 11. Status and known gaps

Done: 108 tests pass, clippy clean, old-vs-new comparison identical.

| Gap | Impact |
|---|---|
| CI on Windows not yet observed on a PR | AC-CORE-05 open |
| Old-vs-new `reject` / `approve` comparison not run by hand | Covered indirectly by tests |

## 12. Risks, dependencies, open questions

- **Open:** when to remove the `dtech-aidlc-mcp` alias (after `install` writes `dtech-aidlc-app mcp`).
- **Risk:** Windows path or line-ending differences in `include_str!` — mitigated by CI.

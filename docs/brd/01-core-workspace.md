# BRD 01 — Core workspace

| Field | Value |
|---|---|
| Area | CORE |
| Delivered in | P0 · 2.13.0 (split); P3b · 2.19.0 (final layout: `core`, `cli`, `web`) |
| Related | [00 Overview](00-overview.md) |

## 1. Summary

The single Rust CLI becomes a Cargo workspace: a shared library (`crates/core`) and two apps on it, the CLI (`crates/cli`) and the web app (`crates/web`). The markdown prompts move from `core/` to `assets/`. Mode 1 behaviour does not change.

## 2. Problem

All logic, the MCP server and the monitor sat in one crate. Building an app on top meant duplicating code or coupling everything further.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One shared library | Workflow logic outside `crates/core` | None |
| No regression | Existing tests passing unchanged in logic | 100% |
| Smooth upgrade | Installed repos still work after upgrade | Yes |

## 4. Scope

**In:** workspace layout, `assets/` rename, the `dtech-aidlc-mcp` and `dtech-aidlc-web` binaries, CI with `--workspace`.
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
        L["intent · stages · artifact · config · store · telemetry<br/>hub · task · runner · spawn · worktree · github · ai · extension · install"]
    end
    subgraph cli["crates/cli"]
        B1["bin dtech-aidlc"]
        B2["bin dtech-aidlc-mcp — stdio, one per Claude Code session"]
    end
    subgraph web["crates/web (Leptos)"]
        W["bin dtech-aidlc-web — localhost HTTP, runner"]
    end
    assets -->|"include_str!"| core
    B1 --> core
    B2 --> core
    W --> core
```

The CLI and the web app each depend only on core, never on each other.

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-CORE-01 | All workflow logic lives in `crates/core` and is used by the CLI, MCP and web app | M |
| BR-CORE-02 | Prompts live in `assets/` and are embedded in the binaries | M |
| BR-CORE-03 | `dtech-aidlc-mcp` serves MCP over stdio; `dtech-aidlc-web` runs the web app | M |
| BR-CORE-04 | `install` keeps writing `dtech-aidlc-mcp` to `.mcp.json`, so installed repos keep working | M |
| BR-CORE-05 | Mode 1 behaviour equals 2.12.0: installed files, `.mcp.json`, MCP tool list | M |
| BR-CORE-06 | CI builds, tests and lints the whole workspace | M |

## 8. Non-functional requirements

- The P0 split added no third-party crates; later parts add only what they list in the CHANGELOG.

## 9. Data

No data format changes.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-CORE-01 | `cargo test --workspace --locked` passes |
| AC-CORE-02 | `cargo clippy --workspace --all-targets -- -D warnings` is clean |
| AC-CORE-03 | Install tree and stdout match 2.12.0; `.mcp.json` unchanged |
| AC-CORE-04 | MCP tools list is `start`, `status`, `next`, `report` |
| AC-CORE-05 | CI is green on Windows, macOS and Linux |

## 11. Status and known gaps

Done. No open gaps.

## 12. Risks, dependencies, open questions

- **Answered (2.19.0):** `dtech-aidlc-mcp` is the MCP entry point; `dtech-aidlc-app` is gone.
- **Risk:** Windows path or line-ending differences in `include_str!` — mitigated by CI.

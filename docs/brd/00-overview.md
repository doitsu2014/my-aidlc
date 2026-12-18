# BRD 00 — v3 Overview

| Field | Value |
|---|---|
| Product | dtech-aidlc |
| Release | v3 (2.13.0 → 2.19.0) |
| Document version | 1.1 · 2026-12-18 · Final |
| Owner | Hub owner / maintainer |

## 1. Summary

dtech-aidlc runs every software change as an **intent** through six stages — Plan → Design → Build → Test → Deploy → Maintain. An AI agent (Claude Code) does the work and a **gate** at the end of each stage approves or rejects it.

v3 turns the v2 CLI into a platform:

- **Core** — all workflow logic in one shared library.
- **Two apps on that core** — the CLI `dtech-aidlc` (with the MCP server `dtech-aidlc-mcp`) and the local web app `dtech-aidlc-web` (Board, Monitor, Extensions, Settings). Each depends only on core, and every setting and action is available in both.
- **Two install modes**:
  - **Mode 1 — Repo**: install into the repo you work in (as in v2); one monitor for the whole machine.
  - **Mode 2 — Hub**: a standalone place that manages **Task → Intent** across many GitHub repos, runs `claude -p` end to end, and lets a person approve gates on the Board.

## 2. Problems with v2

| # | Problem | Effect |
|---|---|---|
| P1 | Logic, MCP and monitor live in one CLI crate | Hard to grow into an app |
| P2 | Telemetry and monitor are per repo | No single view across repos |
| P3 | An intent is tied to one repo | Multi-repo changes cannot be modelled |
| P4 | A person opens a Claude Code session and types each stage command | High coordination cost |
| P5 | Gates can only be decided on the CLI | No central place to review |
| P6 | Nothing above the intent | User ideas and tickets have no home |
| P7 | AI endpoint, keys and GitHub auth depend on each session's environment | Unattended runs are unsafe |

## 3. Business goals

| ID | Goal | Metric | Target |
|---|---|---|---|
| G1 | Less human coordination | Commands a person types per intent, Plan → Deploy | ≤ number of `human` gates (default 2) |
| G2 | One view of all AI work on a machine | Installed repos visible in the shared Monitor | 100% |
| G3 | Multi-repo changes | Intents touching ≥ 2 repos, one PR per repo | Supported |
| G4 | Humans stay in control | Agent approves a `human` gate or merges a PR | 0 |
| G5 | No secret leaks | Secrets in files, logs, telemetry or audit | 0 |
| G6 | No breakage for v2 users | Mode 1 behaviour vs 2.12.0 | Equivalent |

## 4. Personas

| Persona | Mode | Cares about |
|---|---|---|
| Developer | 1 | Unchanged workflow, better monitor |
| Hub owner / tech lead | 2 | Little coordination, quality, safety |
| Reviewer | 2 | Enough evidence to decide a gate |
| AI agent (`claude -p` or interactive Claude Code) | 1, 2 | Clear brief, enough rights, clear limits |
| Security / platform | 1, 2 | Secrets, permissions, audit |
| Maintainer | — | Clean architecture, hermetic tests |

## 5. System context

```mermaid
flowchart LR
    Dev["Developer (Mode 1)"]
    Owner["Hub owner / reviewer (Mode 2)"]
    subgraph Machine["User's machine"]
        CC["Claude Code (interactive)"]
        App["dtech-aidlc-web<br/>Board · Monitor · Extensions · Settings"]
        MCP["dtech-aidlc-mcp (stdio)"]
        CLI["dtech-aidlc CLI"]
        Runner["Runner (in dtech-aidlc-web or hub run)"]
        Agent["claude -p (unattended agent)"]
        Core["crates/core"]
        Store[("State files, artifacts, dtech-aidlc.db")]
        KC[("OS keychain")]
    end
    GH["GitHub (repos, PRs, CI)"]
    LLM["Anthropic API / LLM gateway"]
    Dev --> CC --> MCP --> Core
    Dev --> CLI --> Core
    Owner --> CLI
    CLI --> Runner
    Owner -->|"browser, localhost"| App --> Core
    App --> Runner -->|"spawn"| Agent
    Agent --> MCP
    Core <--> Store
    Runner --> KC
    Agent --> GH
    Agent --> LLM
```

## 6. Mode 1 vs Mode 2

| | Mode 1 — Repo | Mode 2 — Hub |
|---|---|---|
| Install | `dtech-aidlc install` in a repo | `dtech-aidlc init --hub <dir>` |
| Unit of work | Intent | Task → Intent |
| Who runs stages | Developer in Claude Code | Runner spawns `claude -p` |
| Repos | The repo itself | AI-chosen from the hub's GitHub repo list |
| Gates | CLI | Board or CLI, by policy |
| App screens | Monitor, Settings (subset) | Board, Monitor, Extensions, Settings |

## 7. Roadmap and status

```mermaid
flowchart LR
    P0["P0 Workspace<br/>2.13.0"] --> P1["P1 Registry, Monitor, token<br/>2.14.0"]
    P1 --> P2a["P2a Hub, tasks, Board, gates<br/>2.15.0"]
    P2a --> P2b["P2b Runner, repos, GitHub A<br/>2.16.0"]
    P2b --> P2c["P2c AI profiles, GitHub B<br/>2.17.0"]
    P2c --> P2d["P2d Extensions<br/>2.18.0"]
    P2d --> P3a["P3a Web app on Leptos<br/>2.19.0"]
    P3a --> P3b["P3b CLI and web parity<br/>2.19.0"]
```

Every part is on `main`: P0–P3a in PR #19, P3b in PR #20. Each feature BRD's "Status and known gaps" lists only what is still open. The open items that cut across features are:

| Open item | BRDs |
|---|---|
| Real-machine checks: real `claude -p`, `gh` device login and account switch, OS keychain, a real LLM gateway. Automated tests use fakes for all of these (NFR-TST-01) | 08, 10, 11 |
| `dtech-aidlc hub run` stopped with Ctrl-C leaves its sessions running (`dtech-aidlc-web` stops them) | 08 |
| Windows: no runner and no OS keychain (NFR-COM-01) | 08, 11 |

## 8. Shared rules (apply to every feature)

| ID | Rule |
|---|---|
| NFR-SEC-01 | `dtech-aidlc-web` binds `127.0.0.1` only; every API needs the bearer token (constant-time compare), Host and Origin checks, and body size limits |
| NFR-SEC-02 | Tokens and secrets never appear in URLs (except the first-open fragment), titles, logs, telemetry or audit |
| NFR-SEC-03 | Agents never hold the board token, never decide a `human` gate, never merge a PR |
| NFR-SEC-04 | File writes use exact paths; symlinks cannot escape the allowed folder |
| NFR-REL-01 | State writes are atomic; a failure never leaves half-written tasks or intents |
| NFR-USE-01 | UI follows the v3 mockup (git `1a2e734`, `docs/plans/v3-core-app-hub/mockup.html`): dark theme, single top bar, Settings tabs, keyboard usable |
| NFR-USE-02 | Error messages say how to fix the problem |
| NFR-TST-01 | Tests are hermetic: no real `claude`, `gh`, keychain, network or home directory |
| NFR-COM-01 | Mode 1 CLI: macOS, Linux, Windows. Hub, runner, keychain: macOS, Linux |

### Trust boundary

```mermaid
flowchart LR
    subgraph Human["Human side — holds the board token"]
        TK["~/.dtech-aidlc/token"]
        BR["Board (browser)"]
        CL["CLI"]
        GT["core: decide gate"]
    end
    subgraph Secrets["Secrets"]
        KA["Keychain: AI key"]
        KG["Keychain or gh: GitHub credential"]
    end
    subgraph Sandbox["Agent side — no board token"]
        RN["Runner builds a fresh env"]
        AG["claude -p in worktree"]
    end
    TK --> BR
    TK --> CL
    BR -->|"POST gate, bearer + Origin"| GT
    CL --> GT
    KA --> RN
    KG --> RN
    RN -->|"AI env + GH_TOKEN"| AG
    TK -.->|"never"| AG
    AG -.->|"denied: approve, reject, merge,<br/>read token, write hub state"| GT
```

## 9. Out of scope for v3

- Multi-machine sync or a hub shared over the internet.
- Multiple users, login or roles.
- Amazon Bedrock, Google Vertex, GitHub App, GitHub Enterprise Server.
- Cost budgets inside the hub (set them in the Console or gateway).
- Per-intent locks; concurrent operations on one intent.
- The hub merging PRs.

## 10. Glossary

| Term | Meaning |
|---|---|
| Intent | One change moving through six stages, with its own artifact folder |
| Stage | Plan, Design, Build, Test, Deploy, Maintain |
| Gate | Approve / reject point at the end of a stage |
| Gate policy | `delegated` (agent reviewer decides) or `human` (a person decides) |
| Artifact | Stage output: `intent.md`, `spec.md`, `plan.md`, `test-report.md`, `review.md`, `maintain.md` |
| Revision | Content fingerprint of an artifact; decisions bind to it |
| Task | User-created request in a hub, holding one or more intents |
| Hub | Standalone folder managing tasks, intents, repos and settings |
| Registry | Machine-wide list of roots (repos and hubs) |
| Runner | Queues hub intents and spawns `claude -p`; runs in `dtech-aidlc-web` or `dtech-aidlc hub run`, one per hub |
| Affected repos | Repos an intent touches, chosen at Design |
| Worktree | Per-intent git working copy on branch `aidlc/<intent-id>` |
| Extension | Markdown added to an agent prompt or stage template |
| AI profile | Endpoint, auth and model mapping for `claude -p` |
| Board token | The web app's access token, held only by the person |

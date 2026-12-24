# BRD 00 — Overview

| Field | Value |
|---|---|
| Product | dtech-aidlc |
| Release | as built in 2.38.0 (v3 platform from 2.13.0) |
| Document version | 2.0 · 2026-12-21 · Final |
| Owner | Hub owner / maintainer |

## 1. Summary

dtech-aidlc runs every software change as an **intent** through six stages — Plan → Design → Build → Test → Deploy → Maintain. An AI agent (Claude Code) does the work and a **gate** at the end of each stage approves or rejects it.

The product is one shared core and three components on it:

| Component | Binary | What it is for | BRDs |
|---|---|---|---|
| CLI | `dtech-aidlc` | Install into a repo, run the loop, decide gates, every setting from the terminal | [cli/](cli/README.md) |
| App and hubs | `dtech-aidlc-web` | Local web app: Monitor for the machine; in a hub also Board, runner, Extensions, Settings | [app-hubs/](app-hubs/README.md) |
| MCP server | `dtech-aidlc-mcp` | Loop tools (`start`, `status`, `next`, `report`, `ask`) for an interactive Claude Code session | [mcp/](mcp/README.md) |

Two install modes:

- **Mode 1 — Repo**: `dtech-aidlc install` in the repo you work in; a developer drives stages from Claude Code and decides gates on the CLI.
- **Mode 2 — Hub**: a standalone folder that manages **Task → Intent** across many GitHub repos, runs `claude -p` end to end, and lets a person decide gates on the Board.

## 2. Problems solved

| # | Problem | Effect | Answered by |
|---|---|---|---|
| P1 | Logic, MCP and monitor lived in one CLI crate | Hard to grow into an app | Shared core (§8) |
| P2 | Telemetry and monitor were per repo | No single view across repos | [cli/03](cli/03-machine-registry.md), [app-hubs/02](app-hubs/02-monitor.md) |
| P3 | An intent was tied to one repo | Multi-repo changes could not be modelled | [app-hubs/07](app-hubs/07-affected-repos.md) |
| P4 | A person typed each stage command | High coordination cost | [app-hubs/06](app-hubs/06-runner.md) |
| P5 | Gates could only be decided on the CLI | No central place to review | [app-hubs/05](app-hubs/05-gate-approval.md) |
| P6 | Nothing above the intent | User ideas and tickets had no home | [app-hubs/03](app-hubs/03-hub-tasks.md) |
| P7 | AI endpoint, keys and GitHub auth depended on each session's environment | Unattended runs were unsafe | [app-hubs/08](app-hubs/08-github.md), [app-hubs/09](app-hubs/09-ai-profiles.md) |

## 3. Business goals

| ID | Goal | Metric | Target |
|---|---|---|---|
| G1 | Less human coordination | Commands a person types per intent, Plan → Deploy | ≤ number of `human` gates (default 2) |
| G2 | One view of all AI work on a machine | Installed repos visible in the shared Monitor | 100% |
| G3 | Multi-repo changes | Intents touching ≥ 2 repos, one PR per repo | Supported |
| G4 | Humans stay in control | Agent approves a `human` gate or merges a PR | 0 |
| G5 | No secret leaks | Secrets in files, logs, telemetry or audit | 0 |
| G6 | No breakage for Mode 1 users | Mode 1 behaviour vs 2.12.0 (files, MCP entry point) | Equivalent |

## 4. Personas

| Persona | Mode | Cares about | Main component |
|---|---|---|---|
| Developer | 1 | A simple loop in Claude Code, one monitor | CLI, MCP |
| Hub owner / tech lead | 2 | Little coordination, quality, safety | App and hubs, CLI |
| Reviewer | 2 | Enough evidence to decide a gate | App (Board) |
| AI agent (`claude -p` or interactive Claude Code) | 1, 2 | Clear brief, enough rights, clear limits | MCP (interactive), CLI (runner sessions) |
| Security / platform | 1, 2 | Secrets, permissions, audit | All |
| Maintainer | — | Clean architecture, hermetic tests | Core |

## 5. System context

```mermaid
flowchart LR
    Dev["Developer (Mode 1)"]
    Owner["Hub owner / reviewer (Mode 2)"]
    subgraph Machine["User's machine (127.0.0.1 only)"]
        CC["Claude Code (interactive)"]
        MCP["dtech-aidlc-mcp (stdio)"]
        CLI["dtech-aidlc CLI"]
        App["dtech-aidlc-web<br/>Board · Monitor · Extensions · Settings"]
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
    CLI -->|"hub run"| Runner
    Owner -->|"browser, bearer token"| App --> Core
    App --> Runner -->|"spawn, fresh env"| Agent
    Agent -->|"report / review / ask"| CLI
    Core <--> Store
    Runner --> KC
    Agent --> GH
    Agent --> LLM
```

Runner sessions load no MCP server; they report through the CLI.

## 6. Mode 1 vs Mode 2

| | Mode 1 — Repo | Mode 2 — Hub |
|---|---|---|
| Install | `dtech-aidlc install` in a repo | `dtech-aidlc init --hub <dir>` |
| Unit of work | Intent | Task → Intent |
| Who runs stages | Developer in Claude Code (slash commands, MCP, `/dtech-aidlc-loop`) | Runner spawns `claude -p` |
| Repos | The repo itself | AI-chosen from the hub's GitHub repo list |
| Gates | CLI | Board or CLI, by policy |
| Extensions | One project layer | Hub layer + repo layer of each affected repo |
| App screens | Monitor, Extensions (read-only), Settings (Access, Registry) | Board, Monitor, Extensions, Settings |

## 7. Roadmap and status

```mermaid
flowchart LR
    P0["P0 Workspace<br/>2.13.0"] --> P1["P1 Registry, Monitor, token<br/>2.14.0"]
    P1 --> P2a["P2a Hub, tasks, Board, gates<br/>2.15.0"]
    P2a --> P2b["P2b Runner, repos, GitHub A<br/>2.16.0"]
    P2b --> P2c["P2c AI profiles, GitHub B<br/>2.17.0"]
    P2c --> P2d["P2d Extensions<br/>2.18.0"]
    P2d --> P3["P3 Leptos app, CLI parity<br/>2.19.0"]
    P3 --> V4["v4 UI, machine database<br/>2.20.0 – 2.24.0"]
    V4 --> X["Questions, WIP, pause, CI at deploy, Admin Tools<br/>2.25.0 – 2.37.0"]
```

Everything above is on `main`. Each BRD's "Status and known gaps" lists only what is still open. Open items that cut across components:

| Open item | BRDs |
|---|---|
| Real-machine checks: real `claude -p`, `gh` device login and account switch, OS keychain, a real LLM gateway. Automated tests use fakes for all of these (NFR-TST-01) | app-hubs 06, 08, 09 |
| `dtech-aidlc hub run` stopped with Ctrl-C leaves its sessions running (`dtech-aidlc-web` stops them) | app-hubs 06 |
| Windows: no runner and no OS keychain (NFR-COM-01) | app-hubs 06, 09 |
| No per-intent lock: concurrent writers to one intent can lose an update | all |
| A moved root's database rows stay under its old path; no relink | cli 03 |

## 8. Shared core

All three components are thin apps on one library. This was the P0 workspace split (2.13.0), finished in 2.19.0.

```mermaid
flowchart TB
    subgraph assets["assets/"]
        AG["agents/*.md"]
        CM["commands/*.md"]
        TP["templates/*.md"]
    end
    subgraph core["crates/core (lib dtech-aidlc-core)"]
        L["intent · stages · config · store · telemetry · hub · task · runner · spawn<br/>worktree · github · ai · extension · install · ask · parity"]
    end
    subgraph cli["crates/cli"]
        B1["bin dtech-aidlc"]
        B2["bin dtech-aidlc-mcp"]
    end
    subgraph web["crates/web (Leptos)"]
        W["bin dtech-aidlc-web"]
    end
    assets -->|"include_str!"| core
    B1 --> core
    B2 --> core
    W --> core
```

| ID | Requirement | Priority |
|---|---|---|
| BR-CORE-01 | All workflow logic lives in `crates/core` and is used by the CLI, MCP server and web app; the apps depend only on core, never on each other | M |
| BR-CORE-02 | Prompts (agents, slash commands, templates) live in `assets/` and are embedded in the binaries | M |
| BR-CORE-03 | `dtech-aidlc-mcp` serves MCP over stdio; `dtech-aidlc-web` runs the web app; `dtech-aidlc-app` is gone | M |
| BR-CORE-04 | `install` keeps writing `dtech-aidlc-mcp` to `.mcp.json`, so installed repos keep working | M |
| BR-CORE-05 | Mode 1 install output equals 2.12.0 apart from features added since (see each BRD) | M |
| BR-CORE-06 | CI builds, tests and lints the whole workspace on Windows, macOS and Linux | M |
| BR-CORE-07 | Every core operation emits the same telemetry event whichever app called it | M |

| ID | Criterion |
|---|---|
| AC-CORE-01 | `cargo test --workspace --locked` passes |
| AC-CORE-02 | `cargo clippy --workspace --all-targets -- -D warnings` is clean |
| AC-CORE-03 | CI is green on Windows, macOS and Linux |

## 9. Shared rules (apply to every component)

| ID | Rule |
|---|---|
| NFR-SEC-01 | `dtech-aidlc-web` binds `127.0.0.1` only; every API needs the bearer token (constant-time compare), Host and Origin checks, and body size limits |
| NFR-SEC-02 | Tokens and secrets never appear in URLs (except the first-open fragment), titles, logs, telemetry or audit |
| NFR-SEC-03 | Agents never hold the board token, never decide a `human` gate, never merge a PR |
| NFR-SEC-04 | File writes use exact paths; symlinks cannot escape the allowed folder |
| NFR-REL-01 | State writes are atomic; a failure never leaves half-written tasks or intents |
| NFR-USE-01 | UI follows the v4 design (`docs/design/`): sidebar shell, light and dark themes, keyboard usable, usable down to 375 px |
| NFR-USE-02 | Error messages say how to fix the problem |
| NFR-TST-01 | Tests are hermetic: no real `claude`, `gh`, keychain, network or home directory |
| NFR-COM-01 | Mode 1 CLI and MCP: macOS, Linux, Windows. Hub runner and keychain: macOS, Linux |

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
        MC["MCP tools: start, status, next, report, ask"]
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
    MC -.->|"no gate tool"| GT
    AG -.->|"denied: approve, reject, back, skip, close, decide,<br/>intent remove, task delete, token, gh pr merge, hub state writes"| GT
```

## 10. Out of scope

- Multi-machine sync or a hub shared over the internet.
- Multiple users, login or roles.
- Amazon Bedrock, Google Vertex, GitHub App, GitHub Enterprise Server.
- Cost budgets inside the hub (set them in the Console or gateway).
- Per-intent locks; concurrent operations on one intent.
- The hub merging PRs.

## 11. Glossary

| Term | Meaning |
|---|---|
| Intent | One change moving through six stages, with its own artifact folder |
| Stage | Plan, Design, Build, Test, Deploy, Maintain |
| Gate | Approve / reject point at the end of a stage |
| Gate policy | `delegated` (agent reviewer decides) or `human` (a person decides) |
| Artifact | Stage output: `intent.md`, `spec.md`, `plan.md`, `test-report.md`, `review.md`, `maintain.md` |
| Revision | Content fingerprint of an artifact; decisions bind to it |
| Brief | What `next` returns: agent, model, inputs, output path, required headings, template, next action |
| Task | User-created request in a hub, holding one or more intents |
| Hub | Standalone folder managing tasks, intents, repos and settings |
| Registry | Machine-wide list of roots (repos and hubs) |
| Runner | Queues hub intents and spawns `claude -p`; runs in `dtech-aidlc-web` or `dtech-aidlc hub run`, one per hub |
| Affected repos | Repos an intent touches, chosen at Design |
| Worktree | Per-intent git working copy on branch `aidlc/<intent-id>` |
| Extension | Markdown added to an agent prompt or stage template |
| AI profile | Endpoint, auth and model mapping for `claude -p` |
| Board token | The web app's access token, held only by the person |
| Questions | What a session asks a person (`ask`); answers land in the intent's `answers.md` |

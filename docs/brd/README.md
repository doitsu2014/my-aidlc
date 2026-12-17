# dtech-aidlc v3 — Business Requirements

One BRD per feature. Start with the overview, then read the feature you need.

| # | BRD | Feature | Delivered in |
|---|---|---|---|
| 00 | [Overview](00-overview.md) | Vision, modes, goals, personas, roadmap, shared rules, glossary | — |
| 01 | [Core workspace](01-core-workspace.md) | Split into `core`, `app`, `cli` crates and `assets/` | P0 · 2.13.0 |
| 02 | [Machine registry](02-machine-registry.md) | One registry of repos and hubs per machine | P1 · 2.14.0 |
| 03 | [Monitor](03-monitor.md) | Telemetry dashboard across every registered root | P1 · 2.14.0 |
| 04 | [App shell, access and settings](04-app-access-settings.md) | Top menu, access token, port, Settings tabs, settings audit | P1–P2c |
| 05 | [Hub and tasks](05-hub-tasks.md) | Standalone hub, user tasks, repo hints | P2a · 2.15.0 |
| 06 | [Board](06-board.md) | Task kanban, task page, intent page | P2a–P2d |
| 07 | [Gate policy and approval](07-gate-approval.md) | `delegated` / `human` gates, approve on Board or CLI, audit | P2a · 2.15.0 |
| 08 | [Runner](08-runner.md) | Queue and spawn `claude -p` per stage | P2b · 2.16.0 |
| 09 | [Affected repos](09-affected-repos.md) | AI picks repos at Design, worktree per repo | P2b · 2.16.0 |
| 10 | [GitHub repos and auth](10-github.md) | GitHub repo list, Check access, gh login, PAT | P2b–P2c |
| 11 | [AI profiles](11-ai-profiles.md) | Endpoint, key and model mapping for `claude -p` | P2c · 2.17.0 |
| 12 | [Extensions](12-extensions.md) | Two-layer extensions and the Extensions screen | P2d · 2.18.0 |

Sources: [v3 plan](../plans/v3-core-app-hub/v3-core-app-hub.md), [architecture](../plans/v3-core-app-hub/architecture.html), [mockup](../plans/v3-core-app-hub/mockup.html), [manual checklist](../plans/v3-core-app-hub/manual-checklist.md).

## BRD template

Every feature BRD uses the same sections:

1. Summary
2. Problem
3. Goals and success metrics
4. Scope
5. Users
6. Process (diagram)
7. Functional requirements (`BR-<AREA>-nn`, priority **M** must / **S** should / **C** could)
8. Non-functional requirements
9. Data
10. Acceptance criteria
11. Status and known gaps
12. Risks, dependencies and open questions

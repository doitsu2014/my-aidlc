# dtech-aidlc — Business Requirements

As built in 2.44.0 (2027-01-02). Start with the [overview](00-overview.md) (vision, modes, personas, shared core and rules, glossary), then open the component you need. Each component folder has its own index. How to install is in the [installation guide](../installation.md); how to use the CLI is in the [CLI runbook](../cli-runbook.md); how it is built is in [architecture](../architecture/README.md).

| Folder | Component | BRDs |
|---|---|---|
| [cli/](cli/README.md) | CLI `dtech-aidlc` | [01 Intent workflow and gates](cli/01-workflow.md) · [02 Install and project configuration](cli/02-install-config.md) · [03 Machine registry and database](cli/03-machine-registry.md) · [04 Telemetry, usage and the text monitor](cli/04-telemetry.md) · [05 Project extensions](cli/05-project-extensions.md) · [06 Hub commands and CLI ↔ web parity](cli/06-hub-commands-parity.md) |
| [app-hubs/](app-hubs/README.md) | Web app `dtech-aidlc-web` and hubs | [01 App shell, access and settings](app-hubs/01-app-shell-settings.md) · [02 Monitor](app-hubs/02-monitor.md) · [03 Hub and tasks](app-hubs/03-hub-tasks.md) · [04 Board](app-hubs/04-board.md) · [05 Gate policy and approval](app-hubs/05-gate-approval.md) · [06 Runner](app-hubs/06-runner.md) · [07 Affected repos](app-hubs/07-affected-repos.md) · [08 GitHub repos and auth](app-hubs/08-github.md) · [09 AI profiles](app-hubs/09-ai-profiles.md) · [10 Hub extensions](app-hubs/10-extensions.md) · [11 CI at the deploy gate](app-hubs/11-deploy-ci.md) · [12 Assistant](app-hubs/12-assistant.md) |
| [mcp/](mcp/README.md) | MCP server `dtech-aidlc-mcp` | [01 MCP server](mcp/01-mcp-server.md) |

## Where the old BRDs went

| Old (≤ 2.19.0) | Now |
|---|---|
| 00 Overview | [00 Overview](00-overview.md) |
| 01 Core workspace | [00 Overview § Shared core](00-overview.md#8-shared-core) (BR-CORE) |
| 02 Machine registry | [cli/03](cli/03-machine-registry.md) (BR-REG) |
| 03 Monitor | [app-hubs/02](app-hubs/02-monitor.md) (BR-MON); text monitor → [cli/04](cli/04-telemetry.md) |
| 04 App shell, access and settings | [app-hubs/01](app-hubs/01-app-shell-settings.md) (BR-ACC); CLI parity → [cli/06](cli/06-hub-commands-parity.md) |
| 05 Hub and tasks | [app-hubs/03](app-hubs/03-hub-tasks.md) (BR-HUB) |
| 06 Board | [app-hubs/04](app-hubs/04-board.md) (BR-BRD) |
| 07 Gate policy and approval | [app-hubs/05](app-hubs/05-gate-approval.md) (BR-GATE) |
| 08 Runner | [app-hubs/06](app-hubs/06-runner.md) (BR-RUN) |
| 09 Affected repos | [app-hubs/07](app-hubs/07-affected-repos.md) (BR-REPO) |
| 10 GitHub | [app-hubs/08](app-hubs/08-github.md) (BR-GH) |
| 11 AI profiles | [app-hubs/09](app-hubs/09-ai-profiles.md) (BR-AI) |
| 12 Extensions | [app-hubs/10](app-hubs/10-extensions.md) (BR-EXT); Mode 1 layer → [cli/05](cli/05-project-extensions.md) |

Requirement IDs (`BR-<AREA>-nn`) are kept; a moved requirement names its old ID.

## BRD template

Every BRD uses the same sections:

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

# BRDs — App and hubs `dtech-aidlc-web`

Document version 2.0 · 2026-12-21. The local web app shows the machine-wide Monitor in both modes; in a hub it adds the Board, the runner that spawns `claude -p`, the two-layer Extensions screen and the hub Settings. Every action here, except those of the Assistant, also has a CLI command ([CLI-06](../cli/06-hub-commands-parity.md)). Shared rules, modes and glossary are in the [overview](../00-overview.md). Hub setup is in the [installation guide](../../installation.md#5-set-up-a-hub-optional).

| # | BRD | Area | Covers |
|---|---|---|---|
| 01 | [App shell, access and settings](01-app-shell-settings.md) | ACC | Sidebar, token, port, Settings sections, Agents, Machine → Tools, themes, mobile, settings audit |
| 02 | [Monitor](02-monitor.md) | MON | Telemetry dashboard across every registered root |
| 03 | [Hub and tasks](03-hub-tasks.md) | HUB | `init --hub`, tasks, types, status rules, edit/delete, follow-ups, repo hints |
| 04 | [Board](04-board.md) | BRD | Board with Needs-you inbox, task page, intent page (PR header, decision card, questions, live log, WIP) |
| 05 | [Gate policy and approval](05-gate-approval.md) | GATE | `delegated` / `human`, approve / reject / go back, revision binding, Approve anyway, audit |
| 06 | [Runner](06-runner.md) | RUN | Queue, states (`needs_input`, `paused`), spawn, env, deny rules, live log, intent model |
| 07 | [Affected repos](07-affected-repos.md) | REPO | AI picks repos at Design, freeze, worktree per repo, one PR per repo |
| 08 | [GitHub repos and auth](08-github.md) | GH | Repo list, Check access, `gh` login, PAT, PR and CI read, hub `gh` allowlist |
| 09 | [AI profiles](09-ai-profiles.md) | AI | Profile kinds, keys, model mapping, Test, Fetch models, Sign in with Claude, OpenAI proxy |
| 10 | [Hub extensions](10-extensions.md) | EXT | Hub + repo layers, Extensions screen, validation, stale |
| 11 | [CI at the deploy gate](11-deploy-ci.md) | CI | CI on the decision card, back to Build with the failure, `ci_auto_back`, follow-up intent |
| 12 | [Assistant](12-assistant.md) | ASK | Chat about the hub, proposals a person confirms, memory, resources of the machine |

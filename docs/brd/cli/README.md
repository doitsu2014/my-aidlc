# BRDs — CLI `dtech-aidlc`

Document version 2.0 · 2026-12-21. The CLI installs dtech-aidlc into a repo, runs the intent loop, holds the people-only gate commands, and offers every hub setting and Board action from the terminal. Shared rules, modes and glossary are in the [overview](../00-overview.md). How to use it day to day is in the [CLI runbook](../../cli-runbook.md); how to install it is in the [installation guide](../../installation.md).

| # | BRD | Area | Covers |
|---|---|---|---|
| 01 | [Intent workflow and gates](01-workflow.md) | WF | Six stages, `start/status/next/report/review/ask`, gates `approve/reject/back/skip/close`, `decide`, revisions, `/dtech-aidlc-loop`, slash commands |
| 02 | [Install and project configuration](02-install-config.md) | INST | `install`, files it writes, deny rules, telemetry hook, `.mcp.json`, `config model/reload`, `repos`, `lessons.md` |
| 03 | [Machine registry and database](03-machine-registry.md) | REG | `roots` table, `registry`, `DTECH_AIDLC_HOME`, one machine database, migration |
| 04 | [Telemetry, usage and the text monitor](04-telemetry.md) | TEL | Events, `telemetry collect-session`, `usage`, `monitor` |
| 05 | [Project extensions (Mode 1)](05-project-extensions.md) | PEXT | Single project layer, validation, stale marking, `/dtech-aidlc-expand` |
| 06 | [Hub commands and CLI ↔ web parity](06-hub-commands-parity.md) | PAR | `settings`, `repos`, `task`, `intent …`, `hub run`, `token`, `github`, `ai`, `extensions`, parity table |

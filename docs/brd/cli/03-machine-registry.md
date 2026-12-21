# BRD CLI-03 — Machine registry and database

| Field | Value |
|---|---|
| Area | REG |
| Component | CLI `dtech-aidlc` (shared by every app) |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.14.0 (`kind` 2.15.0, CLI 2.19.0, one machine database 2.20.0) |
| Related | [CLI-04 Telemetry](04-telemetry.md), [App-02 Monitor](../app-hubs/02-monitor.md), [App-03 Hub and tasks](../app-hubs/03-hub-tasks.md) |

## 1. Summary

The machine keeps one list of every dtech-aidlc root — installed repos and hubs — in the `roots` table of `~/.dtech-aidlc/dtech-aidlc.db`. The same SQLite file holds all machine-local state (registry, port, audits, tasks, runner state, AI test results, telemetry), so the CLI and the web app never race on it.

## 2. Problem

Each repo's state and telemetry were isolated, and nothing on the machine knew which repos used dtech-aidlc. Several JSON files written by two processes could lose updates.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Every installed root is known | Roots missing after `install` / `init --hub` | 0 |
| Deleted roots break nothing | Errors caused by a missing root | 0 |
| No lost writes | Lost updates between CLI and web app on machine state | 0 |

## 4. Scope

**In:** `roots` table, registration on `install` and `init --hub`, missing-root handling, `DTECH_AIDLC_HOME`, `registry [remove]`, one-time import of the old JSON files.
**Out:** syncing registries across machines; relinking a moved root.

## 5. Users

Developers and hub owners (directly with `registry`, indirectly through Monitor and Board).

## 6. Process

```mermaid
flowchart LR
    I["dtech-aidlc install"] --> R[("~/.dtech-aidlc/dtech-aidlc.db<br/>roots")]
    H["dtech-aidlc init --hub"] --> R
    R --> S["dtech-aidlc-web, dtech-aidlc monitor"]
    S --> C{"Root path exists?"}
    C -->|"yes"| OK["Read its state and telemetry"]
    C -->|"no"| M["Show as missing<br/>(registry remove / Settings → Registry)"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-REG-01 | `install` registers the repo root; running it again changes nothing | M |
| BR-REG-02 | `init --hub` registers the hub with `kind: hub` | M |
| BR-REG-03 | A root whose folder is gone is shown as "missing", never as an error | M |
| BR-REG-04 | `dtech-aidlc registry [remove <name>]` and Settings → Registry list roots (name, path, kind, status) and remove a missing one | S |
| BR-REG-05 | The home folder can be overridden with `DTECH_AIDLC_HOME` | M |
| BR-REG-06 | An invalid `registry.json` or `app.json` found at migration stops every command with an error naming its full path; nothing is imported and the file is left untouched | M |
| BR-REG-07 | All machine-local state is one SQLite file `<home>/dtech-aidlc.db` (0600 on Unix, WAL); a symlinked database file is refused | M |
| BR-REG-08 | Registry add/remove, task id allocation, runner updates, AI test results and audit appends each run in one `BEGIN IMMEDIATE` transaction | M |
| BR-REG-09 | The first open imports the old files once and renames them `*.migrated` (never deleted) | M |

## 8. Non-functional requirements

- Home folder created with owner-only permissions.
- Tests never create or read the real `~/.dtech-aidlc`.
- Busy database: 2 s busy timeout, then a clear error.

## 9. Data

Table `roots(id, path UNIQUE, name UNIQUE, hub)`; list order is `id`, `hub` marks `kind: hub`.

| id | path | name | hub |
|---|---|---|---|
| 1 | `/Users/me/src/payments-api` | `payments-api` | 0 |
| 2 | `/Users/me/hubs/payments` | `payments-hub` | 1 |

Other tables: `app` (port), `audit`, `tasks`, `runner`, `ai_tests`, `events`, `usage_turns`; rows keyed by root path. `config.json`, `repos.json`, `state.json`, intent markdown, extensions, `token`, `runs/` and `runner.lock` stay files.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-REG-01 | After `install` in two repos, both appear once in the registry |
| AC-REG-02 | Deleting one repo folder shows it as missing in Monitor, Settings and `registry` |
| AC-REG-03 | The test suite leaves `~/.dtech-aidlc` absent |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Permissions are re-applied to an existing home folder | Minor |
| Rows are keyed by root path: `registry remove` keeps them, and a moved root's rows stay under the old path (no relink) | Follow-up |
| Downgrading over an existing database is unsupported; rollback means deleting `dtech-aidlc.db*` and renaming the `.migrated` files back | Documented |

## 12. Risks, dependencies, open questions

- **Risk:** one file holds every root's state; a damaged or locked file affects all roots. Mitigation: WAL, busy timeout, backup by copying the file while no dtech-aidlc process runs.
- **Open:** a `registry relink <name> <new-path>` command for moved roots.

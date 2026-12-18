# BRD 02 — Machine registry

| Field | Value |
|---|---|
| Area | REG |
| Delivered in | P1 · 2.14.0 (`kind` in P2a, CLI in P3b) |
| Related | [03 Monitor](03-monitor.md), [05 Hub and tasks](05-hub-tasks.md) |

## 1. Summary

Keep one list per machine of every dtech-aidlc root — installed repos and hubs — in the `roots` table of the machine database `~/.dtech-aidlc/dtech-aidlc.db`, so the app can show all of them.

## 2. Problem

Each repo's state and telemetry are isolated. Nothing on the machine knows which repos use dtech-aidlc.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Every installed root is known | Roots missing from the registry after install / init | 0 |
| Deleted roots do not break anything | Errors caused by a missing root | 0 |

## 4. Scope

**In:** registry table, automatic registration on `install` and `init --hub`, missing-root handling, overridable home, remove-root from Settings.
**Out:** syncing registries across machines.

## 5. Users

Developers and hub owners (indirectly, through the Monitor and Board).

## 6. Process

```mermaid
flowchart LR
    I["dtech-aidlc install"] --> R[("~/.dtech-aidlc/dtech-aidlc.db<br/>roots table")]
    H["dtech-aidlc init --hub"] --> R
    R --> S["dtech-aidlc-web, dtech-aidlc monitor"]
    S --> C{"Root path exists?"}
    C -->|"yes"| OK["Read its state and telemetry"]
    C -->|"no"| M["Show as missing<br/>(Settings → Registry can remove it)"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-REG-01 | `install` registers the repo root; running it again changes nothing | M |
| BR-REG-02 | `init --hub` registers the hub with `kind: hub` | M |
| BR-REG-03 | A root whose folder is gone is shown as "missing", never as an error | M |
| BR-REG-04 | Settings → Registry and `dtech-aidlc registry [remove <name>]` list roots (name, path, kind, status) and remove a missing one | S |
| BR-REG-05 | The home folder can be overridden with `DTECH_AIDLC_HOME` | M |
| BR-REG-06 | An invalid `registry.json` found at migration stops the migration and every command with an error naming its full path; nothing is imported and the file is left untouched | M |

## 8. Non-functional requirements

- Home folder created with owner-only permissions.
- Tests never create or read the real `~/.dtech-aidlc`.

## 9. Data

Table `roots(id, path UNIQUE, name UNIQUE, hub)` in `~/.dtech-aidlc/dtech-aidlc.db`; the list order is `id`, `hub` marks `kind: hub`.

| id | path | name | hub |
|---|---|---|---|
| 1 | `/Users/me/src/payments-api` | `payments-api` | 0 |
| 2 | `/Users/me/hubs/payments` | `payments-hub` | 1 |

The first open imports the old `registry.json` once and renames it `registry.json.migrated` (never deleted).

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-REG-01 | After `install` in two repos, both appear once in the registry |
| AC-REG-02 | Deleting one repo folder shows it as missing in Monitor and Settings |
| AC-REG-03 | The test suite leaves `~/.dtech-aidlc` absent |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| `install` fails when no home folder can be resolved (e.g. CI without `HOME`) | Documented in CHANGELOG; may affect CI jobs |
| Permissions are re-applied to an existing home folder | Minor |

## 12. Risks, dependencies, open questions

- **Risk:** registry and repo folders drift (moved repos). Mitigation: missing status plus manual remove.
- **Note:** data rows (tasks, runner state, audit, telemetry) are keyed by root path. `registry remove` never deletes them; re-registering the same path shows them again. A moved root's rows stay under the old path; there is no relink yet (follow-up intent).

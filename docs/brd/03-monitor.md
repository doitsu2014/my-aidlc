# BRD 03 — Monitor

| Field | Value |
|---|---|
| Area | MON |
| Delivered in | P1 · 2.14.0 (Board links P2a, Leptos P3a, text monitor P3b) |
| Related | [02 Machine registry](02-machine-registry.md), [04 App shell](04-app-access-settings.md), [06 Board](06-board.md) |

## 1. Summary

The telemetry dashboard moves into the app as `/monitor` and shows every registered root, with a Repo filter.

## 2. Problem

The v2 monitor shows one repo at a time and starts with a new random token on every run.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One view across repos | Registered roots visible in Monitor | 100% |
| Keep v2 capability | v2 monitor features available | All |

## 4. Scope

**In:** all v2 monitor panels, Repo filter and column, `root=` API parameter, cross-links with the Board, a central telemetry database (`dtech-aidlc.db`).

## 5. Users

Developers (Mode 1), hub owners (Mode 2).

## 6. Process

```mermaid
flowchart LR
    S["dtech-aidlc-web"] --> DB[("dtech-aidlc.db<br/>roots, events, usage_turns<br/>rows keyed by root path")]
    S --> UI["/monitor<br/>Repo filter: All | one root"]
    UI -->|"click intent row (hub)"| B["/board/intent/id"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-MON-01 | Keep v2 panels: tiles (sessions, agent time, tokens, errors), Activity chart, agents and models, sessions, intents, events with filters, timeline, auto refresh, theme, timezone | M |
| BR-MON-02 | Read every registered root's telemetry from the machine database `~/.dtech-aidlc/dtech-aidlc.db`, rows keyed by root path; a missing root is skipped | M |
| BR-MON-03 | Repo filter (All repos or one root); Repo column when showing all | M |
| BR-MON-04 | `/api/events` and `/api/usage` accept a validated `root=` parameter; unknown parameters and path traversal are rejected | M |
| BR-MON-05 | In a hub, clicking an intent row opens its Board page | S |
| BR-MON-06 | Intent rows show runner state and concrete model ids | S |
| BR-MON-07 | `dtech-aidlc monitor [<id>] [--repo] [--limit] [--json]` prints the same data as text, without a server | S |

## 8. Non-functional requirements

- Reads ~50 roots without noticeable delay.
- No telemetry for refused requests (e.g. unknown intent ids).

## 9. Data

Read-only over the `events` and `usage_turns` tables in `dtech-aidlc.db`, keyed by `root` (the canonical root path). If the database cannot be opened, the whole request returns 503 `store_unavailable`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-MON-01 | Two repos and one hub appear; filtering to one hides the others' rows and the Repo column |
| AC-MON-02 | A missing root does not break the page |
| AC-MON-03 | `root=../x` and unknown parameters return 400 |
| AC-MON-04 | `/monitor` shows only the Monitor view (no other screens on the page) |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| README screenshots show the v2 monitor (sidebar, light theme) | Docs only |

## 12. Risks, dependencies, open questions

- **Risk:** one file holds every root's telemetry, so it grows with all of them and a damaged or locked file breaks Monitor for every root. Mitigation: WAL, a 2 s busy timeout, backup by copying the file while no dtech-aidlc process runs.

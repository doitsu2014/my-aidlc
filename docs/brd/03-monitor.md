# BRD 03 — Monitor

| Field | Value |
|---|---|
| Area | MON |
| Delivered in | P1 · 2.14.0 (Board links in P2a) |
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

**In:** all v2 monitor panels, Repo filter and column, `root=` API parameter, cross-links with the Board.
**Out:** a central telemetry database.

## 5. Users

Developers (Mode 1), hub owners (Mode 2).

## 6. Process

```mermaid
flowchart LR
    R[("registry.json")] --> S["app serve"]
    S --> D1[("repo A telemetry.db")]
    S --> D2[("repo B telemetry.db")]
    S --> D3[("hub telemetry.db")]
    S --> UI["/monitor<br/>Repo filter: All | one root"]
    UI -->|"click intent row (hub)"| B["/board/intent/id"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-MON-01 | Keep v2 panels: tiles (sessions, agent time, tokens, errors), Activity chart, agents and models, sessions, intents, events with filters, timeline, auto refresh, theme, timezone | M |
| BR-MON-02 | Read each root's own `telemetry.db`; no central database | M |
| BR-MON-03 | Repo filter (All repos or one root); Repo column when showing all | M |
| BR-MON-04 | `/api/events` and `/api/usage` accept a validated `root=` parameter; unknown parameters and path traversal are rejected | M |
| BR-MON-05 | In a hub, clicking an intent row opens its Board page | S |
| BR-MON-06 | Intent rows show runner state and concrete model ids | S |

## 8. Non-functional requirements

- Reads ~50 roots without noticeable delay.
- No telemetry for refused requests (e.g. unknown intent ids).

## 9. Data

Read-only over existing `telemetry.db` files (`events`, `usage_turns`, `meta`).

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-MON-01 | Two repos and one hub appear; filtering to one hides the others' rows and the Repo column |
| AC-MON-02 | A missing root does not break the page |
| AC-MON-03 | `root=../x` and unknown parameters return 400 |
| AC-MON-04 | `/monitor` shows only the Monitor view (no other screens on the page) |

## 11. Status and known gaps

Done in code (P1); hub links added in P2a.

| Gap | Impact |
|---|---|
| ~~CSS lacks `[hidden]{display:none}`: Settings and Board render below Monitor on every route~~ Closed in v3 P3a: each route renders only its own view (Leptos) | AC-MON-04 met |
| Visual style still the v2 monitor (light theme), not the mockup | NFR-USE-01 |
| README screenshots show the old sidebar | Docs only |

## 12. Risks, dependencies, open questions

- **Risk:** many large databases slow the page. Upgrade path: a central index, only if measured.

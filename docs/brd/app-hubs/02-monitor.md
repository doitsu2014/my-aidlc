# BRD App-02 — Monitor

| Field | Value |
|---|---|
| Area | MON |
| Component | Web app `dtech-aidlc-web` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.14.0 (Board links 2.15.0, Leptos 2.19.0, machine database 2.20.0, v4 layout 2.22.0) |
| Related | [CLI-03 Registry](../cli/03-machine-registry.md), [CLI-04 Telemetry](../cli/04-telemetry.md), [App-04 Board](04-board.md) |

## 1. Summary

`/monitor` is the telemetry dashboard for every registered root — Mode 1 repos and hubs — with a Repo filter. It works in both modes. The same data is available as text with `dtech-aidlc monitor`.

## 2. Problem

The v2 monitor showed one repo at a time and started with a new random token on every run.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One view across repos | Registered roots visible in Monitor | 100% |
| Keep v2 capability | v2 monitor panels available | All |

## 4. Scope

**In:** tiles, charts, agents and models, sessions, intents, events, timeline, range and Live switches, Repo filter and column, `root=` API parameter, links to the Board.
**Out:** recording telemetry ([CLI-04](../cli/04-telemetry.md)); alerting.

## 5. Users

Developers (Mode 1), hub owners (Mode 2).

## 6. Process

```mermaid
flowchart LR
    S["dtech-aidlc-web"] --> DB[("dtech-aidlc.db<br/>roots, events, usage_turns")]
    S --> UI["/monitor<br/>Repo filter: All | one root"]
    UI -->|"click intent row (hub)"| B["/board/intent/id"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-MON-01 | Panels: sparkline tiles (sessions, agent time, tokens, errors), Activity chart with stage-coloured series, Agents and models, Sessions, Intents, Events with filters, grouped timeline, range switch, Live switch (refresh every 5 s), empty states for an empty range and for no repos | M |
| BR-MON-02 | Read every registered root's telemetry from `~/.dtech-aidlc/dtech-aidlc.db`, rows keyed by root path; a missing root is skipped | M |
| BR-MON-03 | Repo filter (All repos or one root); Repo column when showing all | M |
| BR-MON-04 | `/api/events` and `/api/usage` accept a validated `root=` parameter; unknown parameters and path traversal are rejected | M |
| BR-MON-05 | In a hub, clicking an intent row opens its Board page | S |
| BR-MON-06 | Intent rows show a six-segment stage rail, runner state and concrete model ids | S |

BR-MON-07 (text monitor) moved to [BR-TEL-05](../cli/04-telemetry.md).

## 8. Non-functional requirements

- Reads ~50 roots without noticeable delay.
- Charts redraw on a theme change; no `eval` (configs go through `JSON.parse`).

## 9. Data

Read-only over `events` and `usage_turns`, keyed by `root`. If the database cannot be opened, the whole request returns 503 `store_unavailable`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-MON-01 | Two repos and one hub appear; filtering to one hides the others' rows and the Repo column |
| AC-MON-02 | A missing root does not break the page |
| AC-MON-03 | `root=../x` and unknown parameters return 400 |
| AC-MON-04 | `/monitor` shows only the Monitor view |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| README screenshots may lag the v4 layout | Docs only |

## 12. Risks, dependencies, open questions

- **Risk:** one file holds every root's telemetry, so a damaged or locked file breaks Monitor for every root. Mitigation: WAL, a 2 s busy timeout, backup by copying the file while no dtech-aidlc process runs.

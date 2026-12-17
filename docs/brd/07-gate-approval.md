# BRD 07 — Gate policy and approval

| Field | Value |
|---|---|
| Area | GATE |
| Delivered in | P2a · 2.15.0 |
| Related | [06 Board](06-board.md), [08 Runner](08-runner.md) |

## 1. Summary

Each stage's gate has a policy: `delegated` (an agent reviewer decides) or `human` (a person decides). People decide on the Board or the CLI; both call one core function. Every decision is bound to an artifact revision and audited.

## 2. Problem

In v2 every gate needs the CLI, and the loop manager never goes past Test. A hub that runs end to end needs a safe, policy-driven way to decide gates.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Humans keep the critical gates | Agent decisions on `human` stages | 0 |
| Traceable decisions | Decisions without an audit entry | 0 |

## 4. Scope

**In:** policy per stage, approve/reject on Board and CLI, revision binding, audit.
**Out:** multi-person approval, roles.

## 5. Users

Hub owner, reviewer, loop manager agent (delegated stages only).

## 6. Process

```mermaid
flowchart TD
    S["Stage artifact reported<br/>(ready, revision)"] --> P{"Policy?"}
    P -->|"delegated"| D["Separate reviewer agent"]
    D -->|"approve"| OK["Stage approved"]
    D -->|"reject, repairs left"| F["Repair in stage (max 2)"]
    F --> S
    D -->|"reject, no repairs left"| B["Runner: blocked"]
    P -->|"human"| W["Runner: awaiting_approval"]
    W --> H{"Person on Board or CLI"}
    H -->|"approve"| OK
    H -->|"reject + reason"| F
    OK --> A["Audit entry"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-GATE-01 | `config.json → gates`; default plan/design/build/test `delegated`, deploy/maintain `human` | M |
| BR-GATE-02 | Edited in Settings → Workflow; a change applies only to stages not yet started | M |
| BR-GATE-03 | `POST /api/intents/<id>/gate` and `dtech-aidlc approve\|reject` call the same core function | M |
| BR-GATE-04 | A decision names the artifact revision; a stale or wrong-stage revision returns 409 | M |
| BR-GATE-05 | Agent review is refused on a `human` stage | M |
| BR-GATE-06 | Reject requires a reason | M |
| BR-GATE-07 | Audit entry: `stage, decision, actor, via (cli/board/agent-review), revision, reason, at` | M |
| BR-GATE-08 | The CLI may still decide a `delegated` stage (human override); the Board refuses it | S |

## 8. Non-functional requirements

- Gate endpoint: 401 (token), 403 (Origin), 421 (Host), 405, 415, 413, 400, 404, 409; state unchanged on every refusal.
- No telemetry event for a refused or unknown intent.

## 9. Data

Decisions stored in the intent's `state.json` history.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-GATE-01 | Board and CLI approvals produce the same state |
| AC-GATE-02 | Stale revision returns 409 and changes nothing |
| AC-GATE-03 | Agent review on a `human` stage is refused |
| AC-GATE-04 | Every decision has an audit entry |

## 11. Status and known gaps

Done (P2a); 205+ tests including endpoint error cases.

| Gap | Impact |
|---|---|
| A wrong Host returns 421 (kept from P1) rather than 403 | Accepted by owner |
| An invalid `config.json` now blocks more Mode 1 commands (fail before write) | Documented in CHANGELOG |

## 12. Risks, dependencies, open questions

- **Risk:** an agent with shell access calls the CLI to approve. Mitigation: deny rules in spawned sessions (BRD 08) and agent review refused on `human` stages.

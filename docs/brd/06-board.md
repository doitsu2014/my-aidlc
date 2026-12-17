# BRD 06 — Board

| Field | Value |
|---|---|
| Area | BRD |
| Delivered in | P2a (pages), P2b (runner, affected repos), P2c (AI info), P2d (extension badges) |
| Related | [05 Hub and tasks](05-hub-tasks.md), [07 Gate approval](07-gate-approval.md), [08 Runner](08-runner.md) |

## 1. Summary

Three hub screens in the app: a task kanban, a task page and an intent page. The intent page shows the six stages, affected repos, the runner and the audit trail, and holds the approval panel.

## 2. Problem

Without a board, a person must read files and run CLI commands to see where each intent stands.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| See status at a glance | Clicks from `/board` to any intent's current stage | ≤ 2 |
| Decide in one place | Gate decisions possible from the intent page | Yes |

## 4. Scope

**In:** `/board`, `/board/task/<id>`, `/board/intent/<id>` (Stages and Telemetry tabs), Run and Retry, approval panel.
**Out:** drag-and-drop between columns, editing artifacts in the browser.

## 5. Users

Hub owner, reviewer.

## 6. Process

```mermaid
flowchart LR
    K["/board<br/>New · Active · Done"] -->|"open task"| T["/board/task/id<br/>intents · usage · + Add intent"]
    T -->|"open intent"| I["/board/intent/id"]
    I --> S["Stages tab<br/>6 columns · policy · gate · revision · ext badge"]
    I --> R["Affected repos<br/>branch · PR · CI per repo"]
    I --> N["Runner panel<br/>state · pid · elapsed · retries · log · AI profile · model"]
    I --> A["Approval panel<br/>(human gate waiting)"]
    I --> TL["Telemetry tab"]
    I --> AU["Audit timeline"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-BRD-01 | `/board`: kanban New / Active / Done; task cards show hints, intent count and stage progress | M |
| BR-BRD-02 | "+ New task" modal with title, description and multi-select repo hints | M |
| BR-BRD-03 | `/board/task/<id>`: intents table (id, title, repos, stage, runner state, last update), usage summary, "+ Add intent" | M |
| BR-BRD-04 | `/board/intent/<id>` Stages tab: per stage artifact link, gate policy, gate status, revision, extension badge | M |
| BR-BRD-05 | Affected repos panel: "chosen at Design" before approval; afterwards per repo why, deploy order, branch, PR, CI, vs-hints | M |
| BR-BRD-06 | Runner panel: state, pid, elapsed vs timeout, retries used, log tail, AI profile, concrete model | M |
| BR-BRD-07 | Approval panel for a waiting `human` gate: artifact and revision, reason box, Approve, Reject (reason required) | M |
| BR-BRD-08 | Run and Retry buttons (bearer + Origin) | M |
| BR-BRD-09 | Telemetry tab: per stage agent, model, time, tokens, retries, outcome | S |
| BR-BRD-10 | Audit timeline of decisions | M |

## 8. Non-functional requirements

- Matches the mockup layout and dark theme.
- Board pages exist only in Mode 2; Mode 1 returns 404 for them.

## 9. Data

Reads task, intent state, `runner.json`, telemetry; writes only through the gate, task, run and retry APIs.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-BRD-01 | Creating a task and an intent from the Board updates the kanban without reload |
| AC-BRD-02 | Intent page shows the right stage, runner state and repos |
| AC-BRD-03 | Approve on the Board advances the stage and adds an audit entry `via: board` |
| AC-BRD-04 | Each Board route shows only its own screen and matches the mockup |

## 11. Status and known gaps

All data and actions present.

| Gap | Impact |
|---|---|
| ~~Board renders below Monitor and Settings on every route (`[hidden]` CSS missing)~~ Closed in v3 P3a: each board route renders only its own view | AC-BRD-04 met (mockup look: manual check) |
| Plain light styling; cards and panels simpler than the mockup | NFR-USE-01 |
| No browser click-through has been done | Manual check pending |

## 12. Risks, dependencies, open questions

- **Dependency:** BRD 07 (gate API), BRD 08 (runner state), BRD 09 (repos).

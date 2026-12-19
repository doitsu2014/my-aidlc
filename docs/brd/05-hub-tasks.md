# BRD 05 — Hub and tasks

| Field | Value |
|---|---|
| Area | HUB |
| Delivered in | P2a · 2.15.0 (empty-hub warning in P2d) |
| Related | [06 Board](06-board.md), [09 Affected repos](09-affected-repos.md), [10 GitHub](10-github.md) |

## 1. Summary

A **hub** is a standalone folder, outside any code repo, where a person creates **tasks**. Each task holds one or more **intents** that run the AIDLC flow. Tasks carry optional **repo hints**.

## 2. Problem

There is nowhere to track user requests above the intent level, and no place that coordinates work across many repos.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Users own the backlog | Tasks created by a person (Board or CLI) | Supported |
| Clear progress | Task status reflects its intents without manual edits, except Done | Yes |

## 4. Scope

**In:** `init --hub`, task CRUD on Board and CLI, task status rules, intents under a task, multi-select repo hints, empty-hub warning.
**Out:** task priority, assignees, due dates, comments.

## 5. Users

Hub owner.

## 6. Process

```mermaid
stateDiagram-v2
    direction LR
    [*] --> New: task created
    New --> Active: first intent starts
    Active --> Done: all intents done and person confirms
    Done --> Active: intent added
```

```mermaid
flowchart LR
    T["Task<br/>title, description, repo hints"] -->|"1 : n"| I1["Intent A"]
    T --> I2["Intent B"]
    I1 -->|"inherits hints, editable"| H["repo_hints[]"]
    I1 --> S["6 stages"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-HUB-01 | `dtech-aidlc init --hub <dir> [--name <n>]` creates a hub and registers it; running it twice changes nothing | M |
| BR-HUB-02 | `init --hub` refuses a folder already registered as a repo | M |
| BR-HUB-03 | Create tasks on the Board or with `dtech-aidlc task new "<title>" [--type feature\|story\|bug] [--description] [--hints a,b]`; list, show, done | M |
| BR-HUB-04 | Task status: New on create; Active automatically when the first intent starts; Done only when a person confirms | M |
| BR-HUB-05 | When every intent of a task is done, the Board suggests "Mark Done?" | S |
| BR-HUB-06 | A task holds many intents; `dtech-aidlc start "<idea>" --task <id> [--hints]` adds one | M |
| BR-HUB-07 | Repo hints are a multi-select from the hub's repo list; intents inherit the task's hints and may change them | M |
| BR-HUB-08 | If the hub has no repos, the Board and CLI warn "Add a repo in Settings → Repos" when a task or intent is created (warning only) | M |
| BR-HUB-09 | If adding an intent to its task fails, nothing is left half-written | M |

## 8. Non-functional requirements

- Task ids are stable and unique (`t-0001`, …).
- Text and JSON CLI output are both clean (no stray lines).

## 9. Data

```json
{"id": "t-0007", "title": "Rate-limit public API",
 "description": "Per-key token bucket", "type": "feature", "status": "Active",
 "repo_hints": ["payments-api", "web-portal"],
 "intents": ["token-bucket-limiter-middleware"]}
```

`type` is `feature` (default), `story` or `bug`: a label shown on the Board card and task page and used by the Board's type filter; it changes no workflow or template. Tasks created before 2.24 have no `type`, show no chip and appear only under the filter's "all".

Stored in the `tasks` table of `~/.dtech-aidlc/dtech-aidlc.db` (`hub`, `id`, `n`, `json`), keyed by the hub's root path. Ids stay `t-NNNN`, highest + 1 per hub, allocated in one transaction.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-HUB-01 | New task is New; adding an intent moves it to Active |
| AC-HUB-02 | Task cannot become Done without a person's action |
| AC-HUB-03 | Empty hub shows the Settings → Repos warning on create |
| AC-HUB-04 | `task new` and `task list` print no unrelated lines |

## 11. Status and known gaps

Done. No open gaps.

## 12. Risks, dependencies, open questions

- **Open:** may the Planner split one task into several intents automatically, or only the user adds intents? (Currently user only.)

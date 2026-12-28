# BRD App-05 — Gate policy and approval in a hub

| Field | Value |
|---|---|
| Area | GATE |
| Component | Hub (web app and CLI) |
| Document version | 2.1 · 2026-12-28 |
| Delivered in | 2.15.0 (Go back and "Approve anyway" 2.28.0; Go back without a decision card 2.32.0; ready-without-decision waits 2.27.0; decisions in the status panel with reason forms 2.38.0); 2.42.0 (a person can edit a stage file) |
| Related | [CLI-01 Workflow](../cli/01-workflow.md), [App-04 Board](04-board.md), [App-06 Runner](06-runner.md), [App-11 Deploy and CI](11-deploy-ci.md) |

## 1. Summary

In a hub, each stage's gate has a policy: `delegated` (a separate reviewer agent decides) or `human` (a person decides). People decide on the Board or the CLI; both call one core function. Every decision is bound to an artifact revision and audited.

## 2. Problem

In v2 every gate needed the CLI, and the loop manager never went past Test. A hub that runs end to end needs a safe, policy-driven way to decide gates.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Humans keep the critical gates | Agent decisions on `human` stages | 0 |
| Traceable decisions | Decisions without an audit entry | 0 |

## 4. Scope

**In:** policy per stage, approve / reject / back on Board and CLI, revision binding, audit, policy snapshot.
**Out:** multi-person approval, roles. Mode 1 gates are in [CLI-01](../cli/01-workflow.md).

## 5. Users

Hub owner, reviewer, loop manager agent (delegated stages only).

## 6. Process

```mermaid
flowchart TD
    S["Stage artifact reported<br/>(ready, revision)"] --> P{"Policy?"}
    P -->|"delegated"| D["Separate reviewer agent<br/>dtech-aidlc review"]
    D -->|"approve"| OK["Stage approved"]
    D -->|"reject, repairs left"| F["Repair in stage (max 2)"]
    F --> S
    D -->|"no decision"| W
    D -->|"reject, no repairs left"| B["Runner: blocked"]
    P -->|"human"| W["Runner: awaiting_approval"]
    W --> H{"Person on Board or CLI"}
    H -->|"approve"| OK
    H -->|"reject + reason"| F
    H -->|"go back + reason"| BK["Earlier stage reopens"]
    OK --> A["Audit entry"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-GATE-01 | `config.json → gates`; default plan/design/build/test `delegated`, deploy/maintain `human` | M |
| BR-GATE-02 | Edited in Settings → Workflow or with `dtech-aidlc settings workflow --gates`; the policy is snapshotted when a stage opens, so a change applies only to stages not yet started | M |
| BR-GATE-03 | `POST /api/intents/<id>/gate` and `dtech-aidlc approve\|reject\|back` call the same core function | M |
| BR-GATE-04 | A decision names the artifact revision; a stale or wrong-stage revision returns 409 `stale_revision` | M |
| BR-GATE-05 | Agent review is refused on a `human` stage | M |
| BR-GATE-06 | Reject and back require a reason | M |
| BR-GATE-07 | Audit entry: `stage, decision, actor, via (cli/board/agent-review/ask), revision, reason, at` | M |
| BR-GATE-08 | The CLI may decide a `delegated` stage (human override); the Board refuses it (409 `policy_delegated`) | S |
| BR-GATE-09 | "Go back…" for every waiting decision, in the status panel or its `⋯` menu: `POST /api/intents/<id>/gate` `{"decision": "back", "to": <stage>}`, bound to the reviewed revision, reason required. When CI failed, "Back to Build with the CI failure…" opens the same form with Build chosen and the failure in the reason | S |
| BR-GATE-10 | "Go back…" on the intent page when no decision waits (delegated or unfinished stage, questions, blocked run): `POST /api/intents/<id>/back` `{from, to, reason}`. Closes pending questions, queues a waiting intent; refused while a session runs or when the stage moved. The route depends on whether a decision waits, not on the button: a waiting decision never uses `/back`, because that would skip the revision check | S |
| BR-GATE-10 | A stage that is `ready` but whose delegated review made no decision waits for a person (`awaiting_approval`) with Approve and Reject | M |
| BR-GATE-11 | A deploy whose CI fails or still runs, whose release decision is `not-ready`, or that has unpushed commits, no pull request or an unreadable PR state, can be approved on the Board only as "Approve anyway…", which opens a form for the required reason; `A` opens the same form (409 `override_reason_required` otherwise), recorded as `Override (<what>): <reason>` | M |
| BR-GATE-12 | Approving Design freezes the affected repos (see [App-07](07-affected-repos.md)) | M |
| BR-GATE-13 | In a hub, approving Build, Test or Deploy is refused with `changed_after_report` while a worktree has uncommitted files; the status panel says so before the click, also while a reason form is open | M |
| BR-GATE-14 | Approving Deploy with commits that are not pushed needs a note in every channel (Board, CLI, `decide`) | M |
| BR-GATE-15 | A person can save a stage file on the intent page. The stage waits for its gate at the new version, later stages are reset, and open questions are closed. A delegated stage is reviewed as it is, not rewritten first. An edited `plan.md` shows "Accept plan", and Build runs again after it | M |
| BR-GATE-16 | A save is refused while a session may work, when the file changed since it was opened (both versions are shown), when a required heading is missing, for a skipped, stale or finished stage, and at Test or Deploy with uncommitted code. The history names the person, both versions and the reset stages | M |
| BR-GATE-17 | Every write of an intent's state is compared and saved under a lock. A decision never moves to another version. When other writers keep the state busy the answer is 409 `state_busy` and nothing changed | M |

## 8. Non-functional requirements

- Gate endpoint: 401 (token), 403 (Origin), 421 (Host), 405, 415, 413, 400, 404, 409; state unchanged on every refusal.
- No telemetry event for a refused or unknown intent.
- A broken `config.json` fails closed.

## 9. Data

Decisions stored in the intent's `state.json` history; policy snapshot in `stages.<stage>.policy`.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-GATE-01 | Board and CLI approvals produce the same state |
| AC-GATE-02 | Stale revision returns 409 and changes nothing |
| AC-GATE-03 | Agent review on a `human` stage is refused |
| AC-GATE-04 | Every decision has an audit entry |
| AC-GATE-05 | Board approve of a deploy with failing CI and no reason returns 409 `override_reason_required` |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| A wrong Host returns 421 rather than 403 | Accepted by owner |
| `dtech-aidlc approve` does not require the override reason (BR-GATE-11 is Board only, except unpushed commits, BR-GATE-14) | By decision |
| The repair limit (2 per stage) is prompt text, not code | Accepted |

## 12. Risks, dependencies, open questions

- **Risk:** an agent with shell access calls the CLI to approve. Mitigation: deny rules in spawned sessions ([App-06](06-runner.md)) and agent review refused on `human` stages.
- **Open:** should the CLI `approve` also require an override reason on a failing deploy?

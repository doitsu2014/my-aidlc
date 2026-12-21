# BRD CLI-01 — Intent workflow and gates

| Field | Value |
|---|---|
| Area | WF |
| Component | CLI `dtech-aidlc` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | v2 (loop and gates), 2.15.0 (gate policy), 2.27.0 (`ask`), 2.29.1 (Build pass 2 brief) |
| Related | [00 Overview](../00-overview.md), [CLI-02 Install](02-install-config.md), [MCP-01](../mcp/01-mcp-server.md), [App-05 Gate approval](../app-hubs/05-gate-approval.md), [CLI runbook](../../cli-runbook.md) |

## 1. Summary

The CLI runs one **intent** through six stages. Each stage follows the same four steps: read the brief (`next`), write the artifact, `report` it, and decide the gate. Agents do steps 1–3; people (or, for `delegated` stages, a separate reviewer agent) do step 4. The same commands work in a Mode 1 repo and in a hub.

## 2. Problem

AI agents write code fast but drift without structure: no recorded intent, no reviewed design, no plan before code, no evidence that tests passed. A person needs a small, fixed loop that an agent can follow and that refuses to move on without the right artifact and a decision bound to it.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Every change has its artifacts | Stages approved without a reported artifact holding all required sections | 0 |
| Decisions bind to what was reviewed | Approvals on a changed artifact | 0 |
| Humans own production | Deploy or Maintain approved by an agent | 0 |
| Low ceremony | Commands per stage for a person (Mode 1) | 1 (the gate) |

## 4. Scope

**In:** `start`, `status`, `next`, `report`, `review`, `ask`; gates `approve`, `reject`, `back`, `skip`, `close`; `decide`; the six stages, templates and required headings; revisions; history; `/dtech-aidlc-loop`; `--json` output and exit codes.
**Out:** the runner and Board decisions (see [app-hubs/](../app-hubs/README.md)); MCP transport (see [mcp/](../mcp/README.md)).

## 5. Users

Developer (Mode 1), hub owner (hub CLI override), AI agents (`next`, `report`, `review`, `ask`).

## 6. Process

| # | Stage | Artifact | Agent (default model) | What the gate checks |
|---|---|---|---|---|
| 1 | Plan | `intent.md` | dtech-aidlc-planner (opus) | The problem, goal and success signals are right |
| 2 | Design | `spec.md` | dtech-aidlc-designer (opus) | Requirements and design in one pass; in a hub, the affected repos |
| 3 | Build | `plan.md` + commits | dtech-aidlc-builder (sonnet) | Pass 1: plan accepted (`plan-accept`). Pass 2: code and tests match the plan |
| 4 | Test | `test-report.md` | dtech-aidlc-tester (sonnet) | Every acceptance criterion has evidence |
| 5 | Deploy | `review.md` + PR | dtech-aidlc-releaser (sonnet) | Release decision; the person merges |
| 6 | Maintain | `maintain.md` → next intent | dtech-aidlc-operator (sonnet) | Outcome checked, lessons recorded |

```mermaid
stateDiagram-v2
    [*] --> pending: stage opens
    pending --> ready: report (required headings present, revision recorded)
    ready --> approved: approve @revision
    ready --> pending: reject @revision + note (this and later stages reset, artifacts stale)
    pending --> skipped: skip + reason
    ready --> skipped: skip + reason
    approved --> pending: back from a later stage
    approved --> [*]
    skipped --> [*]
```

`close` (with a reason) ends the whole intent from any stage. The current stage is computed: the first stage neither approved nor skipped; `done` when none is left; `closed` when closed.

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-WF-01 | `start "<idea>" [--parent <id>]` creates an intent at Plan with an id derived from the title; `--parent` links a follow-up intent and lets its brief read the parent's files | M |
| BR-WF-02 | `status [<id>]` lists open intents, or shows one intent's stages, artifacts, revisions and history | M |
| BR-WF-03 | `next [<id>]` returns the brief: agent, model, input files, output path, required headings, template (with extensions) and the next action; `<id>` is optional when exactly one intent is open | M |
| BR-WF-04 | `report [<id>] <stage>` works only on the current stage; it checks every required `##` heading has content (template, extensions, and "Affected repos" at a hub's Design); on a gap it lists the missing sections and changes nothing, else the stage becomes `ready` with its revision | M |
| BR-WF-05 | Build has two passes: pass 1 writes `plan.md` and needs a `plan-accept` for that plan revision; pass 2 implements it. A changed `plan.md` drops the acceptance. When the plan is accepted, `next` says to run pass 2, not to review the plan again | M |
| BR-WF-06 | `approve <id> <stage> [--note] [--revision <r>]` and `reject <id> <stage> --note <n> [--revision <r>]`; a named revision that is not current fails with `stale_revision` and changes nothing | M |
| BR-WF-07 | `back <id> <stage> --note` returns to an earlier stage; `skip <id> <stage> --reason`; `close <id> --reason` ends the intent at any stage. Reject and back reset that stage and every later one and mark their artifacts stale | M |
| BR-WF-08 | Reject, back, skip and close need a note or reason (≤ 2000 characters) | M |
| BR-WF-09 | Build approve is refused without a `plan-accept` for the current plan | M |
| BR-WF-10 | `review <id> <stage> <approve\|reject\|plan-accept> <revision> [--note]` records a delegated reviewer's decision (`via: agent-review`); only for Plan to Test, refused when the stage policy is `human`, when the revision is not both current and reported, or when extensions are stale | M |
| BR-WF-11 | `decide <id> <approve\|reject\|back\|skip\|close\|plan-accept> [<stage>] [--note]` is the gate entry Claude Code runs after a person answered in the session; it records `via: ask` and stays behind the harness permission prompt | M |
| BR-WF-12 | `install` denies `approve`, `reject`, `back`, `skip`, `close` to Claude Code; the MCP server offers no gate tool | M |
| BR-WF-13 | `ask <id>` takes questions as JSON on stdin (1–8 questions, ≤ 8 options each, optional `multi` and free text), stores them in the intent's `questions.json`, and the session then stops without reporting. Refused on a finished intent | S |
| BR-WF-14 | Every decision appends `{at, action, stage, by, via, origin, note}` to the intent history; gate entries add `decision, actor, revision, reason`, and a telemetry event (e.g. `gate.approved`) | M |
| BR-WF-15 | `/dtech-aidlc-loop` (loop manager) runs Plan → Test with delegated reviews: at most 2 repairs per stage, stops at the Test boundary, never dispatches Deploy or Maintain, never uses `decide` | S |
| BR-WF-16 | Slash commands `/dtech-aidlc-plan` … `/dtech-aidlc-maintain` and `/dtech-aidlc-status` run one stage or show status from Claude Code | M |
| BR-WF-17 | Plan reads `.dtech-aidlc/lessons.md` when present; Maintain records lessons and drafts the next intent | S |
| BR-WF-18 | `--json` on any command prints the raw core result. Exit codes: 0 done, 1 refused, 2 bad usage. Errors start with `dtech-aidlc:` and say how to fix the problem | M |
| BR-WF-19 | Gate policy: when `config.json` defines no `gates` (Mode 1 default) people decide every gate on the CLI and only `/dtech-aidlc-loop` delegates Plan–Test. When it defines gates (hubs), see [App-05](../app-hubs/05-gate-approval.md); the CLI may still decide a `delegated` stage as a human override | M |

## 8. Non-functional requirements

- The CLI calls core in-process: no daemon, no network (except the GitHub and AI commands that say so).
- A broken `config.json` fails closed: the transition errors and nothing is written.
- Deny rules stop mistakes, not a determined agent (`sh -c` is not matched).

## 9. Data

```text
<root>/.dtech-aidlc/intents/<id>/
├── state.json       stages, statuses, revisions, history, model, repos (hub), closed
├── intent.md · spec.md · plan.md · test-report.md · review.md · maintain.md
├── questions.json   newest questions (ask)
└── answers.md       every answer, read first by the next session
```

Revisions are `fnv1a64:<16 hex>:<length>`; Build uses `plan:` for the plan and `build:` + a hash of the git diff and untracked files for the implementation.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-WF-01 | `report` with a missing required section lists it and leaves the stage `pending` |
| AC-WF-02 | `approve --revision <old>` after the artifact changed fails and changes nothing |
| AC-WF-03 | Build approve without `plan-accept` for the current plan is refused |
| AC-WF-04 | `reject` at Test resets Test and later stages and marks their artifacts stale |
| AC-WF-05 | In an installed repo, Claude Code is denied `dtech-aidlc approve` |
| AC-WF-06 | `review … approve` on a `human` stage is refused |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| The "2 repairs per stage" limit is prompt text in the loop manager, not a code check | Accepted |
| `review` records `identity_authenticated: false`: a separate reviewer is a convention, not an authenticated identity | Accepted |
| No per-intent lock; two writers to one intent can lose an update | Out of scope |

## 12. Risks, dependencies, open questions

- **Risk:** an agent with shell access runs a gate command through a wrapper. Mitigation: deny rules, revision binding, `via`/`origin` in the history.
- **Open:** should `decide` get its own allow/deny default in `install` (today it relies on the harness prompt)?

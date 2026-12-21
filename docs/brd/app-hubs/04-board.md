# BRD App-04 — Board

| Field | Value |
|---|---|
| Area | BRD |
| Component | Web app `dtech-aidlc-web` (hub only) |
| Document version | 2.1 · 2026-12-21 · Final |
| Delivered in | 2.15.0 (pages) → 2.19.0 (PR and CI); 2.21.0–2.22.0 (v4 intent page, Needs-you inbox); 2.24.0 (live log); 2.27.0 (questions, WIP); 2.29.0 (PR header, block reasons); 2.30.0 (Operations band); 2.31.0 (Markdown and Mermaid) |
| Related | [App-03 Hub and tasks](03-hub-tasks.md), [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-11 Deploy and CI](11-deploy-ci.md) |

## 1. Summary

Three hub screens: the task board with a "Needs you" inbox, a task page, and an intent page. The intent page shows the six stages; then what waits on a person (block notice, the survey for a session's questions, the decision card for a waiting gate); then an Operations band with the runner and its live log beside the affected repos (PR and CI per repo) and work in progress; then the artifacts beside past answers and the audit trail.

## 2. Problem

Without a board, a person must read files and run CLI commands to see where each intent stands and what waits on them.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| See what needs you | Clicks from `/board` to a waiting decision | 1 |
| See status at a glance | Clicks from `/board` to any intent's current stage | ≤ 2 |
| Decide in one place | Gate decisions, answers and retries possible from the intent page | Yes |

## 4. Scope

**In:** `/board`, `/board/task/<id>`, `/board/intent/<id>`, Needs-you inbox, Run / Retry / Pause / Resume, decision card, questions survey, Reply on a blocked run, WIP card, live log, model for next run.
**Out:** drag-and-drop between columns, editing artifacts in the browser.

## 5. Users

Hub owner, reviewer.

## 6. Process

```mermaid
flowchart LR
    K["/board<br/>Needs you · New · Active · Done · type filter"] -->|"open task"| T["/board/task/id<br/>intents · usage · Edit · Delete · + Add intent"]
    K -->|"Review / Answer / Retry"| I
    T -->|"open intent"| I["/board/intent/id"]
    I --> H["Header · stepper"]
    I --> D["Block notice · Questions survey (needs_input) · Decision card (human gate)"]
    I --> O["Operations band: Runner + Live log | Affected repos (PR, CI) · WIP"]
    I --> A["Artifact tabs | Answers · Audit"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-BRD-01 | `/board`: New / Active / Done columns; task cards show type chip, hint chips, intent count and stage rail; a type filter (not applied to Needs you) | M |
| BR-BRD-02 | "+ New task" dialog with title, type, Markdown description and multi-select repo hints; `N` opens it | M |
| BR-BRD-03 | `/board/task/<id>`: intents table (id, title, repos, stage rail, runner state, last update) with Pause / Resume, usage summary, Edit, Delete, "+ Add intent", "Mark Done?" when suggested | M |
| BR-BRD-04 | Intent page: stepper with six stages (done, current, awaiting you, blocked; state also in text); artifacts as tabs (raw text, Copy) scrolling in their own panel; per stage gate policy, status, revision and extension badge | M |
| BR-BRD-05 | Affected repos panel, beside the runner under the stepper: "chosen at Design" before approval; afterwards one card per repo with deploy order, branch and base, PR pill, CI badge, failing and pending checks as links, and the why (two lines, full text under "Files & why"); the header counts repos and open PRs and shows the worst CI. PR and CI read with `gh pr list`, at most once a minute per repo | M |
| BR-BRD-06 | Runner panel, first in the Operations band: state, stage and Pause / Resume / Retry in its header; stage, elapsed, retries, pid and concrete model as tiles; "Model for next run"; live log as a terminal (follows the end, Follow toggle, Copy, refresh 1.5 s) | M |
| BR-BRD-07 | Decision card for a waiting `human` gate: artifact and revision, Markdown reason, Approve, Reject (reason required), Go back; bound to the revision shown, and if the artifact changed it records nothing and offers "Reload to review"; `A` approves and `R` focuses the reason | M |
| BR-BRD-08 | Run and Retry buttons (bearer + Origin); the CLI has `dtech-aidlc intent run\|retry` | M |
| BR-BRD-09 | Telemetry per stage: agent, model, time, tokens, retries, outcome | S |
| BR-BRD-10 | Audit timeline of decisions, newest first; the newest six show, the rest behind "Show all" | M |
| BR-BRD-11 | "Needs you" inbox: gates waiting, intents needing input, blocked intents and tasks ready to close, with Review, Answer, Retry and Mark Done; count on the sidebar Board entry | M |
| BR-BRD-12 | Header shows the PR (number, state, link) and CI result, above the stage steps | S |
| BR-BRD-13 | Blocked notice in plain language: stage, reason (e.g. `stage_timeout 30m exceeded`), times it happened, last time and a next step; the board card folds out the full reason | S |
| BR-BRD-14 | Questions survey for `needs_input`: each question with its options (single or multiple), free answer and a note; Send writes `answers.md` and queues the stage again | M |
| BR-BRD-15 | Reply on a blocked run: a note for the next session, written to `answers.md`, and the stage is queued again; Retry stays | S |
| BR-BRD-16 | Work in progress card: Commit & push (`aidlc/<id>` in every frozen repo), Open draft PR (one per repo, `[WIP] <title>`, an open PR reused), Close (reason), Ship WIP & close; a running session is paused first; the intent stays open when a repo fails | S |

## 8. Non-functional requirements

- Follows the v4 design (`docs/design/`), light and dark, usable at 375 px (stacked layout, stepper in two rows).
- Board pages exist only in a hub; Mode 1 returns 404 for them.
- The task list is fetched once per navigation.

## 9. Data

Reads tasks, intent state, runner state (`runner` table), telemetry, `questions.json`; writes only through the task, gate, run, retry, pause, resume, answer, model, commit, pr, ship, close and followup APIs.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-BRD-01 | Creating a task and an intent from the Board updates the board without reload |
| AC-BRD-02 | Intent page shows the right stage, runner state, repos and PR |
| AC-BRD-03 | Approve on the Board advances the stage and adds an audit entry `via: board` |
| AC-BRD-04 | Each Board route shows only its own screen |
| AC-BRD-05 | A session's questions appear in Needs you; sending answers queues the stage and the answers are in `answers.md` |
| AC-BRD-06 | Approving after the artifact changed records nothing and offers Reload |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Design conformance is checked by eye (`docs/design/`) | Manual check |
| Back-to-Design for a repo-set change has no dedicated button (use Go back or `dtech-aidlc back`) | Minor |

## 12. Risks, dependencies, open questions

- **Dependency:** [App-05](05-gate-approval.md) (gate API), [App-06](06-runner.md) (runner state), [App-07](07-affected-repos.md) (repos), [App-11](11-deploy-ci.md) (CI).

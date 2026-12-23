# BRD App-04 — Board

| Field | Value |
|---|---|
| Area | BRD |
| Component | Web app `dtech-aidlc-web` (hub only) |
| Document version | 2.1 · 2026-12-21 · Final |
| Delivered in | 2.15.0 (pages) → 2.19.0 (PR and CI); 2.21.0–2.22.0 (v4 intent page, Needs-you inbox); 2.24.0 (live log); 2.27.0 (questions, WIP); 2.29.0 (PR header, block reasons); 2.30.0 (Operations band); 2.31.0 (Markdown and Mermaid); 2.35.0 (title suggestion, removal line); 2.37.0 (table view, delete dialog) |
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
    K["/board<br/>Needs you · New · Active · Done · type filter<br/>or a table with filters and pages"] -->|"open task"| T["/board/task/id<br/>intents · usage · Edit · Delete · + Add intent"]
    K -->|"Review / Answer / Retry"| I
    T -->|"open intent"| I["/board/intent/id"]
    I --> H["Header"]
    I --> D["Status panel: what happened, one primary action (questions, decision card, go back, retry)"]
    I --> A["Stage cards: result, time, proof + the open report and its screenshots"]
    I --> C["Changes: repo · commit · file · diff"]
    I --> O["Operations band: Runner + Live log | Affected repos (PR, CI) · WIP"]
    I --> U["Answers · Audit"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-BRD-01 | `/board`: New / Active / Done columns; task cards show type chip, hint chips, intent count and stage rail; a type filter (not applied to Needs you). "Columns" and "Table" in the page bar switch the view; Needs you shows in both ([BR-BRD-22](#7-functional-requirements)) | M |
| BR-BRD-02 | "+ New task" dialog with title, type, Markdown description and multi-select repo hints; `N` opens it | M |
| BR-BRD-03 | `/board/task/<id>`: intents table (id, title, repos, stage rail, runner state, last update) with Pause / Resume, usage summary, Edit, Delete, "+ Add intent", "Mark Done?" when suggested | M |
| BR-BRD-04 | Intent page: one card per stage with its result (also in text), time and proof; a click or the arrow keys open its report below (Markdown Preview / Source, Copy, revision, extension badges, screenshots) in a panel that scrolls on its own; a stage not started is a disabled card | M |
| BR-BRD-05 | Affected repos panel, beside the runner: "chosen at Design" before approval; afterwards one card per repo with deploy order, branch and base, PR pill, CI badge, failing and pending checks as links, and the why (two lines, full text under "Files & why"); the header counts repos and open PRs and shows the worst CI. PR and CI read with `gh pr list`, at most once a minute per repo | M |
| BR-BRD-06 | Runner panel, first in the Operations band: state, stage and Pause / Resume in its header (Run and Retry are in the status panel); stage, elapsed, retries, pid and concrete model as tiles; "Model for next run"; live log as a terminal (follows the end, Follow toggle, Copy, refresh 1.5 s) | M |
| BR-BRD-07 | Decision card for a waiting `human` gate: artifact and revision, Markdown reason, Approve, Reject (reason required), Go back; bound to the revision shown, and if the artifact changed it records nothing and offers "Reload to review"; `A` approves and `R` focuses the reason | M |
| BR-BRD-08 | Run and Retry buttons (bearer + Origin); the CLI has `dtech-aidlc intent run\|retry` | M |
| BR-BRD-09 | Telemetry per stage: agent, model, time, tokens, retries, outcome | S |
| BR-BRD-10 | Audit timeline of decisions, newest first; the newest six show, the rest behind "Show all" | M |
| BR-BRD-11 | "Needs you" inbox: gates waiting, intents needing input, blocked intents and tasks ready to close, with Review, Answer, Retry and Mark Done; count on the sidebar Board entry | M |
| BR-BRD-12 | The status panel at Deploy says when CI was read and reloads it (`POST /api/intents/<id>/ci`); PR and CI are in the Affected repos cards and on the Deploy card | S |
| BR-BRD-13 | One status panel leads the intent page: the server derives one of 27 situations (`situation.kind`) from the intent, its runner, PRs and commits; the panel says what happened in plain language, gives the fix steps and has exactly one primary action. The board cards, the task page and the page header show the same label. The git message, log file and retries fold under "Technical detail" | M |
| BR-BRD-14 | Questions survey for `needs_input`: each question with its options (single or multiple), free answer and a note; Send writes `answers.md` and queues the stage again | M |
| BR-BRD-15 | Reply on a blocked run: a note for the next session, written to `answers.md`, and the stage is queued again; Retry stays | S |
| BR-BRD-16 | Work in progress card: Commit & push (`aidlc/<id>` in every frozen repo), Open draft PR (one per repo, `[WIP] <title>`, an open PR reused), Close (reason), Ship WIP & close; a running session is paused first; the intent stays open when a repo fails | S |
| BR-BRD-17 | Changes panel: the commits of the intent as a tree, repo · commit (stage, time) · file · diff, with uncommitted and unpushed counts. It still shows after the worktrees are removed. A commit outside the intent is 404; a diff is cut at 256 KiB | M |
| BR-BRD-18 | Proof per stage: Build shows commits and files, Test the pass / fail / not checked counts, Deploy the release decision, PRs and CI. Screenshots an agent saves in `intents/<id>/proof/<stage>/` (PNG, JPEG, WebP; at most 5 MiB) show under the report. "UI tested: yes" without one says so | M |
| BR-BRD-19 | Close asks with the work it leaves: repos without a pull request, commits not pushed, PR state unknown. Delete on the task page opens a dialog with the plan, and a second step for unsaved work with a checkbox that enables its button ([BR-HUB-15, BR-HUB-16](03-hub-tasks.md)). The focus starts on the button that deletes nothing, Tab stays inside, Escape cancels. No answer from the hub is shown as "may still be running", not as a failure | S |
| BR-BRD-20 | Add intent has a Suggest button: one click asks the hub's AI for a title and shows it below the field with "Use this title". It never fills the field itself, blocks no other button, and says that the task's title and description go to the AI provider. Without a usable answer the title comes from the task text, with the reason ([BR-AI-17](09-ai-profiles.md)) | S |
| BR-BRD-21 | The page of an intent removed on [Monitor](02-monitor.md) still opens and says "Removed from Monitor by `<name>` on `<date>`. Its worktrees were deleted." | S |
| BR-BRD-22 | Table view: one row per task with id, title (link), type, status, all repo hints and intent count; 25 per page, newest first; filters for text (id, title, description), status, type and repo hint combine over all tasks; the number of matches and the page show; a filter change shows page 1. View, filters and page stay when a person opens a task and comes back, and reset on a reload. Below 1024 px each row is a block with a label for every value | S |

## 8. Non-functional requirements

- Follows the v4 design (`docs/design/`), light and dark, usable at 375 px (stacked layout, stage cards in two columns).
- Board pages exist only in a hub; Mode 1 returns 404 for them.
- The task list is fetched once per navigation.

## 9. Data

Reads tasks, intent state, runner state (`runner` table), telemetry, `questions.json`; writes only through the task, gate, run, retry, pause, resume, answer, model, commit, pr, ship, close, followup, suggest-title and task delete APIs.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-BRD-01 | Creating a task and an intent from the Board updates the board without reload |
| AC-BRD-02 | Intent page shows the right stage, runner state, repos and PR |
| AC-BRD-03 | Approve on the Board advances the stage and adds an audit entry `via: board` |
| AC-BRD-04 | Each Board route shows only its own screen |
| AC-BRD-05 | A session's questions appear in Needs you; sending answers queues the stage and the answers are in `answers.md` |
| AC-BRD-06 | Approving after the artifact changed records nothing and offers Reload |
| AC-BRD-07 | A title typed while Suggest is still asking is the one the new intent gets |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| Design conformance is checked by eye (`docs/design/`) | Manual check |
| Back-to-Design for a repo-set change has no dedicated button (use Go back or `dtech-aidlc back`) | Minor |

## 12. Risks, dependencies, open questions

- **Dependency:** [App-05](05-gate-approval.md) (gate API), [App-06](06-runner.md) (runner state), [App-07](07-affected-repos.md) (repos), [App-11](11-deploy-ci.md) (CI).

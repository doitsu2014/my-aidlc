# BRD App-04 — Board

| Field | Value |
|---|---|
| Area | BRD |
| Component | Web app `dtech-aidlc-web` (hub only) |
| Document version | 2.2 · 2026-12-28 |
| Delivered in | 2.15.0 (pages) → 2.19.0 (PR and CI); 2.21.0–2.22.0 (v4 intent page, Needs-you inbox); 2.24.0 (live log); 2.27.0 (questions, WIP); 2.29.0 (PR header, block reasons); 2.30.0 (Operations band); 2.31.0 (Markdown and Mermaid); 2.35.0 (title suggestion, removal line); 2.37.0 (table view, delete dialog); 2.38.0 (Needs-you list, capped columns, status panel with menu, intent tabs); 2.42.0 (image gallery, mockups, edit a stage file) |
| Related | [App-03 Hub and tasks](03-hub-tasks.md), [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-11 Deploy and CI](11-deploy-ci.md) |

## 1. Summary

Three hub screens: the task board with a "Needs you" list, a task page, and an intent page. The intent page has a header, then the status panel with what waits on a person (block notice, a session's questions, the decision of a waiting gate), then one row with the six stages, then six tabs: Report, Changes, Repos, Run log, History and Telemetry. Rare actions are in the `⋯` menu.

## 2. Problem

Without a board, a person must read files and run CLI commands to see where each intent stands and what waits on them.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| See what needs you | Clicks from `/board` to a waiting decision | 1 |
| See status at a glance | Clicks from `/board` to any intent's current stage | ≤ 2 |
| Decide in one place | Gate decisions, answers and retries possible from the intent page | Yes |

## 4. Scope

**In:** `/board`, `/board/task/<id>`, `/board/intent/<id>`, Needs-you list, Run / Retry / Pause / Resume, gate decisions, questions survey, Reply on a blocked run, the Commit, PR or close dialog, live log, model for next run.
**Out:** drag-and-drop between columns.

## 5. Users

Hub owner, reviewer.

## 6. Process

```mermaid
flowchart LR
    K["/board<br/>Needs you · New · Active · Done · type filter<br/>or a table with filters and pages"] -->|"open task"| T["/board/task/id<br/>intents · usage · + Add intent · Mark Done<br/>⋯ Edit · Delete"]
    K -->|"Review / Answer / Retry"| I
    T -->|"open intent"| I["/board/intent/id"]
    I --> H["Header: title · task · repos or hints"]
    I --> D["Status panel: what happened, at most one primary action, others beside it, the rest in ⋯"]
    I --> A["Stage row: result and proof; a click opens the report"]
    I --> B["Tabs"]
    B --> P["Report: text, brief, decision note, screenshots"]
    B --> C["Changes: repo · commit · file · diff"]
    B --> R["Repos: PR and CI per repo"]
    B --> O["Run log: runner facts, live log, model for next run"]
    B --> U["History: answers, audit"]
    B --> E["Telemetry"]
    D -->|"⋯ Commit, PR or close…"| W["Dialog: commit, draft PR, ship, close"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-BRD-01 | `/board`: New / Active / Done columns; task cards show type chip, hint chips, intent count and stage rail; a type filter (not applied to Needs you). A column shows its newest 4 New, 4 Active and 1 Done tasks, then "Show n more". A phone shows one column at a time, Active first. "Columns" and "Table" in the page bar switch the view; Needs you shows in both ([BR-BRD-22](#7-functional-requirements)) | M |
| BR-BRD-02 | "+ New task" dialog with title, type, Markdown description and multi-select repo hints; `N` opens it | M |
| BR-BRD-03 | `/board/task/<id>`: intents table (id, title, repos, stage rail, runner state, last update) with Pause / Resume, usage on one line, "+ Add intent" and "Mark Done" (it leads when all intents are done or closed). Edit and Delete are in the `⋯` menu | M |
| BR-BRD-04 | Intent page: one compact row with a card per stage: its result (also in text) and proof, with the time in the tooltip. A click or the arrow keys open its report in the Report tab (Markdown Preview / Source, Copy, revision, time, "Brief", the decision note, screenshots), which scrolls on its own; a stage not started is a disabled card | M |
| BR-BRD-05 | Repos tab: "chosen at Design" before approval; afterwards one card per repo with deploy order, branch and base, PR pill, CI badge, failing and pending checks as plain text (the status panel links them), and the why (two lines, full text under "Files & why"); the first line counts repos and open PRs and shows the worst CI. PR and CI read with `gh pr list`, at most once a minute per repo | M |
| BR-BRD-06 | Run log tab: the runner's facts (stage, state, times, process, AI profile, session model, subagent model); live log as a terminal (follows the end, Follow toggle, Copy, refresh 1.5 s); "Model for next run". Run, Retry, Pause and Resume are in the status panel or its `⋯` menu. A state change of the run reloads the page on every tab | M |
| BR-BRD-07 | A waiting decision is in the status panel (`#decision`): artifact and revision, Approve, "Add a note…", "Go back…" and "Reject…". It stays visible when another state leads, for example a paused run. A reason form opens in place of the buttons; Cancel keeps its draft, and each form has its own. A decision is bound to the revision shown. If the hub refuses the revision, nothing is recorded and the panel offers "Reload to review". If a new revision arrives while a reason is open or written, the text is kept and the person presses "Review new revision" before sending. `A` approves when no reason is needed, else it opens the reason form; `R` opens the reject form. A plain Approve never sends a hidden draft | M |
| BR-BRD-08 | Run and Retry in the status panel or its `⋯` menu (bearer + Origin); the CLI has `dtech-aidlc intent run\|retry` | M |
| BR-BRD-09 | Telemetry tab, per stage: agent, model, time, tokens, retries, outcome | S |
| BR-BRD-10 | History tab: earlier answers, and the audit timeline of decisions, newest first; the newest six show, the rest behind "Show all" | M |
| BR-BRD-11 | "Needs you" list: gates waiting, intents needing input, blocked intents and tasks ready to close. It shows 3 rows, then "+n more". A row has the state, the title as a link, one line of reason (the full text in its tooltip) and its action: Review, Answer, Reply or Open with Retry, or Mark Done. Count on the sidebar Board entry | M |
| BR-BRD-12 | The status panel at Deploy says when CI was read and reloads it (`POST /api/intents/<id>/ci`); PR and CI are in the Repos tab and on the Deploy card. While a Deploy decision waits and its CI runs, the page refreshes every 30 s on every tab; a written reason pauses this, also in a closed form | S |
| BR-BRD-13 | One status panel leads the intent page: the server derives one of 27 situations (`situation.kind`) from the intent, its runner, PRs and commits; the panel says what happened in plain language, gives the fix steps and has at most one primary action. The next actions are beside it and the rest are in the `⋯` menu. The situation also names the tab that opens first. The Needs-you rows and the task page show the same label. The git message, log file and retries fold under "Technical detail" | M |
| BR-BRD-14 | Questions survey for `needs_input`, in the status panel: each question with its options (single or multiple), free answer and a note ("Add a note…"); Send writes `answers.md` and queues the stage again | M |
| BR-BRD-15 | "Reply…" on a blocked run opens a form in the status panel: a note for the next session, written to `answers.md`, and the stage is queued again; Retry stays | S |
| BR-BRD-16 | "Commit, PR or close…" in the `⋯` menu opens a dialog: Commit & push (`aidlc/<id>` in every frozen repo), Open draft PR (one per repo, `[WIP] <title>`, an open PR reused), Close (reason), Ship WIP & close; a running session is paused first; the intent stays open when a repo fails. The result per repo stays until the dialog is closed | S |
| BR-BRD-17 | Changes tab: the commits of the intent as a tree, repo · commit (stage, time) · file · diff, with uncommitted and unpushed counts. It still shows after the worktrees are removed. A commit outside the intent is 404; a diff is cut at 256 KiB | M |
| BR-BRD-18 | Proof per stage: Build shows commits and files, Test the pass / fail / not checked counts, Deploy the release decision, PRs and CI. Screenshots an agent saves in `intents/<id>/proof/<stage>/` (PNG, JPEG, WebP; at most 5 MiB) show under the report. "UI tested: yes" without one says so | M |
| BR-BRD-19 | Close asks with the work it leaves: repos without a pull request, commits not pushed, PR state unknown. "Delete…" in the `⋯` menu of the task page opens a dialog with the plan, and a second step for unsaved work with a checkbox that enables its button ([BR-HUB-15, BR-HUB-16](03-hub-tasks.md)). The focus starts on the button that deletes nothing, Tab stays inside, Escape cancels. No answer from the hub is shown as "may still be running", not as a failure | S |
| BR-BRD-20 | Add intent has a Suggest button: one click asks the hub's AI for a title and shows it below the field with "Use this title". It never fills the field itself, blocks no other button, and says that the task's title and description go to the AI provider. Without a usable answer the title comes from the task text, with the reason ([BR-AI-17](09-ai-profiles.md)) | S |
| BR-BRD-21 | The page of an intent removed on [Monitor](02-monitor.md) still opens and says "Removed from Monitor by `<name>` on `<date>`. Its worktrees were deleted." | S |
| BR-BRD-22 | Table view: one row per task with id, title (link), type, status, all repo hints and intent count; 25 per page, newest first; filters for text (id, title, description), status, type and repo hint combine over all tasks; the number of matches and the page show; a filter change shows page 1. View, filters and page stay when a person opens a task and comes back, and reset on a reload. Below 1024 px each row is a compact block, and Status, Type and Repo hint fold under one button | S |
| BR-BRD-23 | The report shows 4 small images and "View all n images": every PNG, JPEG and WebP of the stage, subfolders included, in the groups this run, before the last return, and too large. An image opens large, with Previous, Next and the arrow keys | M |
| BR-BRD-24 | The Design card opens the intent's HTML mockups (`mockups/*.html`, at most 2 MiB each) in a closed frame: scripts run, but nothing reaches the hub or the network. The page says so | M |
| BR-BRD-25 | "Edit" on a stage's report opens its Markdown file. When it is not allowed, the button is off with the reason beside it. Before a save, a dialog names the stages that are reset ([BR-GATE-15](05-gate-approval.md)) | M |

## 8. Non-functional requirements

- Follows the v4 design (`docs/design/`), light and dark, usable at 375 px (stacked layout, stage cards in three columns).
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
| Design conformance is checked by eye (`docs/design/`); size, repeats, contrast and sideways scroll are checked by `browser-check/layout.mjs` | Partly manual |

## 12. Risks, dependencies, open questions

- **Dependency:** [App-05](05-gate-approval.md) (gate API), [App-06](06-runner.md) (runner state), [App-07](07-affected-repos.md) (repos), [App-11](11-deploy-ci.md) (CI).

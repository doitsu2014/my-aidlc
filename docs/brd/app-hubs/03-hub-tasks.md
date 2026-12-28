# BRD App-03 — Hub and tasks

| Field | Value |
|---|---|
| Area | HUB |
| Component | Hub (web app and CLI) |
| Document version | 2.1 · 2026-12-28 |
| Delivered in | 2.15.0 (empty-hub warning 2.18.0, task type 2.24.0, edit and delete 2.25.0, follow-up intents 2.28.0); 2.42.0 (images in descriptions) |
| Related | [App-04 Board](04-board.md), [App-07 Affected repos](07-affected-repos.md), [App-08 GitHub](08-github.md), [Installation § hub](../../installation.md#5-set-up-a-hub-optional) |

## 1. Summary

A **hub** is a standalone folder, outside any code repo, where a person creates **tasks**. Each task holds one or more **intents** that run the six-stage flow. Tasks carry a type and optional **repo hints**.

## 2. Problem

There was nowhere to track user requests above the intent level, and no place that coordinated work across many repos.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Users own the backlog | Tasks created by a person (Board or CLI) | Supported |
| Clear progress | Task status reflects its intents without manual edits, except Done | Yes |
| The system never closes work by itself | Tasks set Done without a person | 0 |

## 4. Scope

**In:** `init --hub`, task create / list / show / edit / delete / done on Board and CLI, task type, status rules, intents under a task, follow-up intents, repo hints, empty-hub warning.
**Out:** task priority, assignees, due dates, comments.

## 5. Users

Hub owner.

## 6. Process

```mermaid
stateDiagram-v2
    direction LR
    [*] --> New: task created
    New --> Active: first intent added
    Active --> Done: person confirms (final)
    New --> Done: person confirms (final)
```

```mermaid
flowchart LR
    T["Task<br/>title, type, description, repo hints"] -->|"1 : n"| I1["Intent A"]
    T --> I2["Intent B"]
    I1 -->|"inherits hints, editable"| H["repo_hints[]"]
    I1 --> S["6 stages"]
    I1 -.->|"CI failed after merge"| F["Follow-up intent (child, same task)"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-HUB-01 | `dtech-aidlc init --hub <dir> [--name <n>]` creates a hub and registers it; running it twice changes nothing | M |
| BR-HUB-02 | `init --hub` refuses a folder already registered as a repo | M |
| BR-HUB-03 | Create tasks on the Board or with `dtech-aidlc task new "<title>" [--type feature\|story\|bug] [--description] [--hints a,b]`; list, show, done | M |
| BR-HUB-04 | Task status: New on create; Active automatically when the first intent is added; Done only when a person confirms, and Done is final (adding an intent to a Done task is refused, 409) | M |
| BR-HUB-05 | When every intent of a task is done or closed (at least one done), the Board suggests "Mark Done?" | S |
| BR-HUB-06 | A task holds many intents; `dtech-aidlc start "<idea>" --task <id> [--hints]` or "+ Add intent" adds one | M |
| BR-HUB-07 | Repo hints are a multi-select from the hub's repo list; intents inherit the task's hints and may change them | M |
| BR-HUB-08 | If the hub has no repos, the Board and CLI warn "Add a repo in Settings → Repos" when a task or intent is created (warning only) | M |
| BR-HUB-09 | If adding an intent to its task fails, nothing is left half-written | M |
| BR-HUB-10 | Task type `feature` (default), `story` or `bug`: a label on cards and the task page and a Board filter; it changes no workflow or template; any other value is 400 `invalid_field` | S |
| BR-HUB-11 | Edit a task's title, type, description and repo hints (Board or `task edit`) | S |
| BR-HUB-12 | Delete a task (Board or `task delete`): running sessions of its intents are stopped, its open intents are closed, and the worktrees of all its intents are deleted from disk and from git's list. Intent folders, branches, pull requests, telemetry and other tasks' worktrees stay. The task answers 404 afterwards and its id is never reused. Unsaved work needs a second confirmation first ([BR-HUB-16](#7-functional-requirements)) | S |
| BR-HUB-15 | Before a deletion changes anything, the plan names the intents that will be closed, the sessions that will be stopped, the worktrees and git-ignored files that will be deleted, and what is kept. A deletion carries the code of that plan; if the task changed since, nothing is deleted and the new plan is shown | M |
| BR-HUB-16 | Unsaved work (changed or untracked files, edits hidden by `skip-worktree` or `assume-unchanged`, commits on no branch) needs a second confirmation that names intent, repo, files and commits. A worktree whose loss cannot be listed completely (locked, another worktree, submodule or git repository inside, not readable) needs it too, with the reason. If the work changed after it, nothing is deleted and it is asked again | M |
| BR-HUB-17 | Everything is checked a second time after the worktrees were moved aside. When a folder cannot be deleted, the task stays, the answer names the repo and the folder, and a new try finishes it, also after a crash. A base clone inside one of the worktrees refuses the deletion, because its branches must stay | M |
| BR-HUB-18 | Only a person can delete a task: the routes need the token and our `Origin`, the command refuses inside an agent session, sessions and installed projects are denied it, and there is no MCP tool. Each deletion records who, when, how, the task, and how much unsaved work was discarded, without file names | M |
| BR-HUB-13 | "Start follow-up intent" on an intent whose PR merged with failing CI creates a child intent in the same task, queued, with the failure in `ci-failure.md` (see [App-11](11-deploy-ci.md)) | S |
| BR-HUB-14 | A task description holds up to 65,536 bytes (64 KiB). A longer one is refused with that limit on the Board, over HTTP and in the CLI; the form keeps the text and counts the bytes from three quarters of the limit | M |
| BR-HUB-19 | A description can hold up to 10 images (PNG, JPEG, WebP; 5 MiB each, 20 MiB together), added by file, paste or drop. Preview shows them and loads no other image. The page says that they go to the AI provider unmasked | M |
| BR-HUB-20 | Stage sessions of the task's intents get the images as read-only files. For a model marked "no" they get only the names; for "no" and "unknown" the intent page warns | M |
| BR-HUB-21 | An image that the saved text no longer names is deleted. Deleting the task deletes its images and the copies in Claude Code's transcripts and temporary folders. A failed deletion is reported and tried again at the next start. Images added but never saved go after 24 hours | M |

## 8. Non-functional requirements

- Task ids are stable and unique (`t-0001`, …), highest + 1 per hub, allocated in one transaction.
- Text and JSON CLI output are both clean.

## 9. Data

```json
{"id": "t-0007", "title": "Rate-limit public API",
 "description": "Per-key token bucket", "type": "feature", "status": "Active",
 "repo_hints": ["payments-api", "web-portal"],
 "intents": ["token-bucket-limiter-middleware"]}
```

Stored in the `tasks` table of `~/.dtech-aidlc/dtech-aidlc.db` (`hub`, `id`, `n`, `json`), keyed by the hub's root path. Tasks created before 2.24 have no `type`: no chip, shown only under the filter's "all". `task list --json` and `GET /api/tasks` add `intents_detail` (id, title, stage, status, repos, runner) per task.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-HUB-01 | New task is New; adding an intent moves it to Active |
| AC-HUB-02 | Task cannot become Done without a person's action |
| AC-HUB-03 | Empty hub shows the Settings → Repos warning on create |
| AC-HUB-04 | `task new` and `task list` print no unrelated lines |
| AC-HUB-05 | Adding an intent to a Done task is refused |
| AC-HUB-06 | A deleted task's id is not given to the next new task |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| A moved hub loses its tasks and runner state in the view (rows keyed by path, no relink) | Follow-up |
| BR-HUB-16: the edit of a stopped `git rebase --autostash`, and commits on no branch that are not at `HEAD`, are deleted without the second confirmation ([runbook 7.6](../../cli-runbook.md#76-delete-a-task)) | Work can be lost; accepted by owner `doitsu2014` for 2.37.0, also for `intent remove` |
| BR-HUB-16: the edit of a stopped `git merge --autostash` is not named, and is deleted, without the second confirmation when `git status` shows nothing ([runbook 7.6](../../cli-runbook.md#76-delete-a-task)) | Work can be lost; found in Test, accepted by owner `doitsu2014` for 2.37.0, also for `intent remove` |
| A link in place of a worktree whose target holds another git worktree cannot be deleted until that worktree is moved out | Rare; accepted for 2.37.0 |

## 12. Risks, dependencies, open questions

- **Open:** may the Planner split one task into several intents automatically, or only the user adds intents? (Currently user only.)
- **Open:** should a Done task be reopenable? (Currently final.)

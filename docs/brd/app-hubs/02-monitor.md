# BRD App-02 — Monitor

| Field | Value |
|---|---|
| Area | MON |
| Component | Web app `dtech-aidlc-web` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | 2.14.0 (Board links 2.15.0, Leptos 2.19.0, machine database 2.20.0, v4 layout 2.22.0, removing finished intents 2.35.0, four tabs 2.38.0) |
| Related | [CLI-03 Registry](../cli/03-machine-registry.md), [CLI-04 Telemetry](../cli/04-telemetry.md), [App-04 Board](04-board.md) |

## 1. Summary

`/monitor` is the telemetry dashboard for every registered root — Mode 1 repos and hubs. It has four tabs: Overview, Intents, Events and Sessions. One Repo filter in the page bar applies to all four. It works in both modes. The same data is available as text with `dtech-aidlc monitor`.

## 2. Problem

The v2 monitor showed one repo at a time and started with a new random token on every run.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| One view across repos | Registered roots visible in Monitor | 100% |
| Keep v2 capability | v2 monitor panels available | All |

## 4. Scope

**In:** tiles, charts, agents and models, sessions, intents, events, timeline, range and Live switches, Repo filter and column, `root=` API parameter, links to the Board, removing finished intents of the open hub.
**Out:** recording telemetry ([CLI-04](../cli/04-telemetry.md)); alerting.

## 5. Users

Developers (Mode 1), hub owners (Mode 2).

## 6. Process

```mermaid
flowchart LR
    S["dtech-aidlc-web"] --> DB[("dtech-aidlc.db<br/>roots, events, usage_turns")]
    S --> UI["/monitor<br/>Repo filter: All | one root<br/>Overview · Intents · Events · Sessions"]
    UI -->|"click intent id (hub)"| B["/board/intent/id"]
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-MON-01 | Four tabs. Overview: sparkline tiles (sessions, agent time, tokens, errors; "Show" on Errors opens Events), Activity chart with stage-coloured series, Agents and models. Intents: 10 per page; the "(unattributed)" and "(shared)" token rows close the last page. Events: filters and the grouped timeline of one intent. Sessions: search and table. The page bar has the range switch, the Live switch (refresh every 5 s) and Refresh. Load errors show above the tabs. Empty states for an empty range and for no repos | M |
| BR-MON-02 | Read every registered root's telemetry from `~/.dtech-aidlc/dtech-aidlc.db`, rows keyed by root path; a missing root is skipped | M |
| BR-MON-03 | One Repo filter in the page bar (All repos or one root), used by all four tabs; no other page and not the sidebar has one. Repo column when showing all | M |
| BR-MON-04 | `/api/events` and `/api/usage` accept a validated `root=` parameter; unknown parameters and path traversal are rejected | M |
| BR-MON-05 | In a hub, clicking an intent's id opens its Board page. Clicking the rest of a row opens the Events tab with the timeline of that intent | S |
| BR-MON-06 | Intent rows show a six-segment stage rail, runner state and concrete model ids | S |
| BR-MON-08 | In a hub, a person can select done and closed intents of the open hub on the Intents tab and remove them. "Select to remove" shows the checkboxes and the Remove button; Cancel hides them. The top checkbox picks the finished intents of all pages. The checkbox of an open intent is disabled with the reason; other roots and Mode 1 have none. The selection survives a Live refresh | M |
| BR-MON-09 | A dialog asks first: it names each intent, its worktrees and git-ignored files (single files always, folders up to 20 per worktree) and what is kept (the intent and its page, branches, pull requests, telemetry). Focus starts on Cancel; Cancel and Escape change nothing | M |
| BR-MON-10 | Removal deletes only the intent's worktrees, on disk and in git's list. It is refused, with nothing deleted, when the intent is open, a session runs, or work would be lost in any repo, also an edit that `git status` hides (`hidden_edits`). The codes are in the [runbook](../../cli-runbook.md#75-remove-finished-intents) | M |
| BR-MON-11 | Intents are removed one after another; one failure does not stop the next. A repo that could not be deleted is named and the intent stays listed; a second try finishes it, also after a crash. No answer from the hub is shown as "may still be deleting", not as a failure | M |
| BR-MON-12 | A removed intent leaves the table and stays hidden when new events arrive. `back` or `reject` lists it again, also after it finishes again. Tiles, charts, sessions and events still count it, and a line under the table says how many are not listed | M |
| BR-MON-13 | Only a person can remove: the routes need the token and our `Origin`, sessions are denied the command, and there is no MCP tool. Each removal records who, when, how and which repos | M |

BR-MON-07 (text monitor) moved to [BR-TEL-05](../cli/04-telemetry.md).

## 8. Non-functional requirements

- Reads ~50 roots without noticeable delay.
- Charts redraw on a theme change; no `eval` (configs go through `JSON.parse`).

## 9. Data

Read-only over `events` and `usage_turns`, keyed by `root`. `GET /api/events` also answers `removed: [{repo, id}]`, the hidden intents. If the database cannot be opened or the removal log cannot be read, the whole request returns 503 `store_unavailable`: without `removed`, removed intents would look as if they were back.

A removal is a line in the `audit` table, log `removals`: `{id, outcome, by, origin, via, started_at, at, repos}`, with `outcome` `started`, `removed` or `partial`. Deleting a task writes the same lines with `task`, `discarded_unsaved` and `discarded` ([BR-HUB-18](03-hub-tasks.md)), so those intents leave the list too. It is not in `state.json` and not a telemetry event.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-MON-01 | Two repos and one hub appear; filtering to one hides the others' rows and the Repo column |
| AC-MON-02 | A missing root does not break the page |
| AC-MON-03 | `root=../x` and unknown parameters return 400 |
| AC-MON-04 | `/monitor` shows only the Monitor view |
| AC-MON-05 | After removing two finished intents, their rows stay gone after a Live refresh and a reload, their worktrees are gone from disk and git, and their branches and token totals are the same |
| AC-MON-06 | An intent with an uncommitted file in one of its repos cannot be removed; the dialog names the repo and the file |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| After a lost connection the page cannot say why a removal was incomplete; a second try shows it | Minor |
| When the machine clock steps back between a removal and a reopening, the intent is hidden again once it finishes; `dtech-aidlc intent remove <id>` still works on it | Rare |
| README screenshots may lag the v4 layout | Docs only |
| Removal does not see the edit of a stopped `git rebase --autostash` or `git merge --autostash`, or commits on no branch that are not at `HEAD`, and deletes them ([runbook 7.6](../../cli-runbook.md#76-delete-a-task)) | Work can be lost |

## 12. Risks, dependencies, open questions

- **Risk (critical):** a removal cannot be undone, and git-ignored files such as a local `.env` go with the worktree. Mitigation: the dialog names every such file, everything is checked twice, and nothing is deleted while work would be lost.
- **Risk:** a separate clone inside an ignored folder is in no git list the hub knows, so it is deleted like other ignored files. The dialog names only the ignored folder.
- **Risk:** one file holds every root's telemetry, so a damaged or locked file breaks Monitor for every root. Mitigation: WAL, a 2 s busy timeout, backup by copying the file while no dtech-aidlc process runs.

# BRD App-12 — Assistant

| Field | Value |
|---|---|
| Area | ASK |
| Component | Hub web app |
| Document version | 1.0 · 2026-12-25 |
| Delivered in | 2.39.0 |
| Related | [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-09 AI profiles](09-ai-profiles.md), [Security](../../architecture/06-security.md) |

## 1. Summary

The hub page "Assistant" is a chat about the hub's tasks and intents. It can propose six kinds of action. Nothing changes until a person confirms. A side section shows the resources of the hub's machine.

## 2. Problem

To ask what is going on, or to turn an idea into a task, a person had to open a terminal or several pages.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Nothing happens unconfirmed | Changes without a confirmation | 0 |
| No way around the gates | Gate decisions, merges or deletions by the Assistant | 0 |
| Chats last | Chats lost by a reload or a hub restart | 0 |

## 4. Scope

**In:** chats, reading the hub, six kinds of proposal, memory, resources.
**Out:** gate decisions, merge, delete, resume, settings (the Assistant links to the page), a CLI command, chat on Windows.

## 5. Users

Hub owner.

## 6. Process

```mermaid
sequenceDiagram
    actor P as Person
    participant H as Hub
    participant A as Assistant (claude, no built-in tools)
    P->>H: message
    H->>A: message, chat, saved memory
    A->>H: read a task, intent, document or log
    A->>H: propose an action
    H-->>P: reply and a card with the full text
    P->>H: Confirm
    H->>H: check again, then do it once
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-ASK-01 | "Assistant" is a menu item in hub mode only. Text appears while it is written. Chats stay after a reload and a hub restart | M |
| BR-ASK-02 | One reply at a time per hub, at most 5 minutes; Stop ends it. It uses no runner slot | M |
| BR-ASK-03 | The Assistant reads tasks, intents, stage documents, the end of run logs, lessons and resources, by id and fixed name, never by path. Known secrets are masked | M |
| BR-ASK-04 | It can propose: create a task, change a task, start, run, retry or pause an intent. The card shows every field in full | M |
| BR-ASK-05 | Confirm runs the stored proposal once. It is refused after 15 minutes, a second time, or when its task or intent changed. The audit log, and for intents the history, names the person and `assistant` | M |
| BR-ASK-06 | It has no built-in tools. When `claude` lists other tools than the hub's, the reply is stopped and nothing of it is kept | M |
| BR-ASK-07 | Memory holds at most 100 entries of 500 characters, each confirmed or written by a person. A change applies from the next message. The page can edit, remove and clear them | M |
| BR-ASK-08 | Delete chat removes its messages and its transcript. A cleared fact can still be in an older chat, and the page says so | M |
| BR-ASK-09 | CPU, memory, disk and GPU are refreshed at least every 5 seconds while the page is open. A part that cannot be read shows "not available" | S |
| BR-ASK-10 | The page says that messages, memory and hub text go to the AI provider, and names the active profile. With a profile problem it shows the reason and keeps the typed message | M |

## 8. Non-functional requirements

- At most 20 controls, one window high on desktop and 2.5 on a phone (`layout.mjs`). Everything works by keyboard and at 375 px.

## 9. Data

Tables `assistant_*` of the machine database, keyed by hub ([02 · State](../../architecture/02-state.md)). Transcripts are Claude's own files.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-ASK-01 | A proposal changes nothing before Confirm; a second, late or outdated Confirm is refused with 409 |
| AC-ASK-02 | A hostile script that calls Bash, Read, Edit and the confirm route changes nothing (contract test with the real `claude`) |
| AC-ASK-03 | A saved entry is in the next system prompt; after Clear it is not |
| AC-ASK-04 | Send, confirm, dismiss and clear work by keyboard only (`assistant.mjs`) |

## 11. Status and known gaps

| Gap | Impact |
|---|---|
| A confirmed proposal can start a session that has Bash | Read the card; human gates stay |
| A stage session with Bash can change the tables | See [Security](../../architecture/06-security.md#known-gaps) |
| GPU numbers come from `nvidia-smi` only | Others show "not available" |
| Memory with a real model and the accuracy of the numbers are checked by a person | [Runbook 7.8](../../cli-runbook.md#78-checks-with-the-real-claude) |

## 12. Risks, dependencies, open questions

- **Risk:** replies cost tokens and share rate limits with the stages.

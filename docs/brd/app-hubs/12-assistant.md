# BRD App-12 — Assistant

| Field | Value |
|---|---|
| Area | ASK |
| Component | Hub web app |
| Document version | 2.0 · 2027-01-02 |
| Delivered in | 2.39.0; 2.40.0 (redesign: chat list, copy, Try again, notice); 2.42.0 (images in messages); 2.44.0 (one Claude Code session in two views) |
| Related | [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-09 AI profiles](09-ai-profiles.md), [Security](../../architecture/06-security.md) |

## 1. Summary

The hub page "Assistant" shows one Claude Code session in two views: a chat, and the terminal in which the session runs. It knows the hub's tasks and intents, can work on the hub's machine, and can propose ten kinds of action on the hub. The hub does not change until a person confirms. One button shows its memory and the resources of the hub's machine.

## 2. Problem

To ask what is going on, or to turn an idea into a task, a person had to open a terminal or several pages. And a chat that cannot run anything ends where the work starts.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| The hub changes only when confirmed | Changes of tasks and intents by a proposal without a confirmation | 0 |
| A message is never more than a message | Prompts answered, menus operated or commands run by a chat message | 0 |
| No terminal by surprise | Terminals opened before someone turned Terminal view on at the machine | 0 |
| No way around the gates | Gate decisions, merges or deletions by the Assistant that no person confirmed; deploy approvals by the Assistant | 0 |
| Chats last | Chats lost by a reload or a hub restart | 0 |

## 4. Scope

**In:** chats, a terminal, permission prompts, reading the hub, proposals, memory, resources.
**Out:** approving a deploy (the intent page checks CI and the PR first), merge, delete, resume, settings (the Assistant links to the page), a CLI command for the chat, turning Terminal view on from the page, Terminal view and new chats on Windows.

## 5. Users

Hub owner.

## 6. Process

```mermaid
sequenceDiagram
    actor P as Person
    participant H as Hub
    participant C as Claude Code in the terminal
    P->>H: turn Terminal view on, at the machine
    P->>H: Start Claude Code
    H->>C: starts in the shell of Terminal view
    P->>H: message in the chat
    H->>C: the same text, without typing it
    C-->>H: wants to run a command
    H-->>P: card, and the same question in the terminal
    P->>H: Allow once or Deny
    C->>H: propose an action on the hub
    H-->>P: reply and a card with the full text
    P->>H: Confirm
    H->>H: check again, then do it once
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-ASK-01 | "Assistant" is a menu item in hub mode only. It has Chat box view and Terminal view. Both show one Claude Code session with the same id and history, also after a reload. Text appears line by line while it is written | M |
| BR-ASK-02 | One session runs at a time per hub. Stop ends the reply, its running command and an open prompt, and gives a waiting message back. When it could not end a command, the chat says so. It uses no runner slot | M |
| BR-ASK-03 | The hub's tools read tasks, intents, stage documents, the end of run logs, lessons and resources, by id and fixed name, never by path. Known secrets are masked in them and in the chat | M |
| BR-ASK-04 | It can propose: create a task, change a task, start, run, retry or pause an intent; answer an intent's pending questions or leave it a note; approve or reject its ready stage (not deploy); go back to an earlier stage with a reason. A decision binds to the revision the person saw: a stage reported again makes the proposal "changed". A stage delegated to the loop is refused, as on the board. The card shows every field in full. | M |
| BR-ASK-05 | Confirm runs the stored proposal once. It is refused after 15 minutes, a second time, or when its task or intent changed. The audit log, and for intents the history, names the person and `assistant`. | M |
| BR-ASK-06 | It has Claude Code's own tools. Deny rules refuse the `dtech-aidlc` commands that do the same as a proposal or change settings, also when prompts are skipped; those that read stay allowed. They prevent mistakes and are no barrier. | M |
| BR-ASK-07 | Memory holds at most 100 entries of 500 characters, each confirmed or written by a person. A change applies from the next start of Claude Code. The page can edit, remove and clear them | M |
| BR-ASK-08 | Delete chat removes its messages, its images and Claude Code's files of it; the audit lines stay. It is refused while its session runs. A cleared fact can still be in an older chat, and the page says so | M |
| BR-ASK-09 | CPU, memory, disk and GPU are refreshed at least every 5 seconds while the page is open. A part that cannot be read shows "not available" | S |
| BR-ASK-10 | The page always says, with the name of the active profile, that messages, memory, images and what Claude reads go to the AI provider as they are. With a problem it shows the reason and keeps the typed message | M |
| BR-ASK-11 | Past chats are in a list with title and time, newest first. A new chat shows example prompts, which only fill the field | S |
| BR-ASK-12 | A finished reply and each of its code blocks can be copied. The page says "Copied" only when the browser did | S |
| BR-ASK-13 | The newest reply can be asked for again when it failed or was stopped. This is off while a proposal is open, and for good when one of that exchange was, or may have been, carried out. The page reads the chat again before it sends | M |
| BR-ASK-14 | Each of the six states of a proposal has its own word, icon and frame. An open one shows every field in full. A stored kind that the program does not know shows "No longer available" | M |
| BR-ASK-15 | A message can hold up to 5 images (PNG, JPEG, WebP; 5 MiB each), added by file, paste or drop; a chat up to 20 and 20 MiB. The browser makes an image with a side over 2,000 px smaller and says so. Claude opens them as files, and the message says whether it did | M |
| BR-ASK-16 | Images are sent only to a model marked yes ([BR-AI-20](09-ai-profiles.md)). Otherwise nothing is stored or sent, the page names the model, keeps text and images, and offers "Send without images". In a chat that already holds images it offers a new chat | M |
| BR-ASK-17 | The page says that images go to the AI provider and that nothing in them is masked. Delete chat also removes its images and Claude Code's copies of them | M |
| BR-ASK-18 | The chat is open only while a session runs that the hub can follow. Otherwise it is locked and says why, and the server refuses messages. The history stays readable. After an end, Reopen starts the same session again | M |
| BR-ASK-19 | A message reaches Claude exactly as written, up to 8,000 characters, or is shown as not sent, not confirmed or not taken. Nothing is sent again by itself. One message can wait while Claude works. Text that starts with `/` is refused | M |
| BR-ASK-20 | A permission prompt or a question of Claude can be answered in both views; the first answer counts. The card shows the tool and the exact command or file. The chat offers "Allow once" and "Deny", for 9 minutes 50 seconds. Without an answer nothing is allowed. The card says that its buttons have no effect after an answer in the terminal, and that Stop stops the command | M |
| BR-ASK-21 | Terminal view is a shell of the hub's user. It is off by default and is turned on only with `dtech-aidlc terminal on` at the machine. The page can turn it off. Limits, end and audit lines are in [Security](../../architecture/06-security.md#terminal-view) | M |
| BR-ASK-22 | "Skip permission prompts" is one choice per machine, off by default, with a confirmation that names the risk. It counts from the next start, and never for stages. Both views show the mode of the session that runs | M |
| BR-ASK-23 | A chat from before 2.44.0 can be read and deleted, not continued. Its open proposals are expired. Its proposed memory can still be saved or removed | M |

## 8. Non-functional requirements

- At most 20 controls (copy buttons, "What was proposed", result links and memory entries grow with the content and can pass it), one window high on desktop and 2.5 on a phone (`layout.mjs`). Everything works by keyboard and at 375 px.

## 9. Data

Tables `assistant_*` of the machine database, keyed by hub ([02 · State](../../architecture/02-state.md)). Transcripts are Claude's own files, and the source of the history of every chat from 2.44.0 on.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-ASK-01 | A proposal changes nothing before Confirm; a second, late or outdated Confirm is refused with 409 |
| AC-ASK-02 | The commands that do the same as a proposal or change settings are refused through Bash, and those that read settings are not, with prompts on and skipped (contract test with the real `claude`) |
| AC-ASK-03 | A saved entry is in the system prompt of the next start; after Clear it is not |
| AC-ASK-04 | Send, confirm, dismiss and clear work by keyboard only (`assistant.mjs`) |
| AC-ASK-05 | "Try again" sends the same message once, and nothing when an action could happen twice (`assistant-ui.mjs`) |
| AC-ASK-06 | The messages `1`, `2` and `3` answer no prompt and change no setting, also when a prompt opens at the same moment (contract test) |
| AC-ASK-07 | With Terminal view off, every route that opens or uses the terminal answers 403 and starts nothing |

## 11. Status and known gaps

| Gap | Impact |
|---|---|
| Messages, images, saved memory and what Claude reads are not masked before they go to the provider | Do not send secrets; a fix is planned as its own intent |
| The chat depends on hooks and mods of Claude Code, which an organization or a setting can switch off | The chat locks with the reason; Terminal view goes on working |
| After an answer in the terminal, the card in the chat stays open until the tool ends, and its buttons have no effect. Claude Code does not end the waiting hook earlier | The card says so; Stop stops the command |
| Subagents and background commands go on after Stop | The page says so; look in Terminal view |
| A second tab shows "Result unknown" while an action still runs | It corrects itself within 30 seconds |
| A confirmed proposal can start a session that has Bash | Read the card; human gates stay |
| A stage session and the Assistant can change the tables through Bash | See [Security](../../architecture/06-security.md#known-gaps) |
| GPU numbers come from `nvidia-smi` only | Others show "not available" |
| Memory with a real model and the accuracy of the numbers are checked by a person | [Runbook 7.8](../../cli-runbook.md#78-checks-with-the-real-claude) |

## 12. Risks, dependencies, open questions

- **Risk:** Terminal view gives whoever reaches it all rights of the hub's user ([Security](../../architecture/06-security.md#terminal-view)).
- **Risk:** replies cost tokens and share rate limits with the stages.

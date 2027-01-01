# BRD App-12 — Assistant

| Field | Value |
|---|---|
| Area | ASK |
| Component | Hub web app |
| Document version | 1.3 · 2026-12-29 |
| Delivered in | 2.39.0; 2.40.0 (redesign: chat list, copy, Try again, notice); 2.42.0 (images in messages); 2.43.0 (host commands) |
| Related | [App-05 Gate approval](05-gate-approval.md), [App-06 Runner](06-runner.md), [App-09 AI profiles](09-ai-profiles.md), [Security](../../architecture/06-security.md) |

## 1. Summary

The hub page "Assistant" is a chat about the hub's tasks and intents. It can propose ten kinds of action, and shell commands for the hub's machine when a person turned host control on. Nothing changes until a person confirms. One button shows its memory and the resources of the hub's machine.

## 2. Problem

To ask what is going on, or to turn an idea into a task, a person had to open a terminal or several pages.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Nothing happens unconfirmed | Changes without a confirmation | 0 |
| No way around the gates | Gate decisions, merges or deletions by the Assistant that no person confirmed; deploy approvals by the Assistant | 0 |
| Chats last | Chats lost by a reload or a hub restart | 0 |

## 4. Scope

**In:** chats, reading the hub, proposals, host commands, memory, resources.
**Out:** approving a deploy (the intent page checks CI and the PR first), merge, delete, resume, settings (the Assistant links to the page), a CLI command, chat on Windows, host commands without a confirmation or without the sandbox.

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
| BR-ASK-04 | It can propose: create a task, change a task, start, run, retry or pause an intent; answer an intent's pending questions or leave it a note; approve or reject its ready stage (not deploy); go back to an earlier stage with a reason. A decision binds to the revision the person saw: a stage reported again makes the proposal "changed". A stage delegated to the loop is refused, as on the board. The card shows every field in full. **While host control is on** it can also propose a shell command for the hub's machine, with its folder, time limit (at most 30 minutes) and reason; the card also shows the shell, the user and the machine. Host control is off until a person turns it on in Settings, and the Assistant cannot propose that | M |
| BR-ASK-05 | Confirm runs the stored proposal once. It is refused after 15 minutes, a second time, or when its task or intent changed. The audit log, and for intents the history, names the person and `assistant`. **A host command** runs only if its command, folder and time limit are those the card showed; else it is refused as changed. One runs at a time per machine, a person can stop it, and the audit log `host` has a line before and after it. The card shows its state, exit code and output with known secrets masked | M |
| BR-ASK-06 | It has no built-in tools. When `claude` lists other tools than the hub's, the reply is stopped and nothing of it is kept. **While host control is on** the hub's list has one tool more, which reads the result of a confirmed command of the same chat. The hub runs that command, not `claude`, in a [sandbox](../../architecture/06-security.md#host-commands-of-the-assistant) without network, hub data and logins. If the sandbox is missing or fails its check, nothing runs and the reason is shown | M |
| BR-ASK-07 | Memory holds at most 100 entries of 500 characters, each confirmed or written by a person. A change applies from the next message. The page can edit, remove and clear them | M |
| BR-ASK-08 | Delete chat removes its messages, its transcript and the output of its host commands; the audit lines stay. It is refused while a command of the chat runs. A cleared fact can still be in an older chat, and the page says so | M |
| BR-ASK-09 | CPU, memory, disk and GPU are refreshed at least every 5 seconds while the page is open. A part that cannot be read shows "not available" | S |
| BR-ASK-10 | The page always says, with the name of the active profile, that messages and saved memory go to the AI provider with nothing masked, and hub text with known secrets masked. With a profile problem it shows the reason and keeps the typed message | M |
| BR-ASK-11 | Past chats are in a list with title and time, newest first. A new chat shows example prompts, which only fill the field | S |
| BR-ASK-12 | A finished reply and each of its code blocks can be copied. The page says "Copied" only when the browser did | S |
| BR-ASK-13 | The newest reply can be asked for again when it failed or was stopped. This is off while a proposal is open, and for good when one of that exchange was, or may have been, carried out. The page reads the chat again before it sends | M |
| BR-ASK-14 | Each of the six states of a proposal has its own word, icon and frame. An open one shows every field in full | M |
| BR-ASK-15 | A message can hold up to 5 images (PNG, JPEG, WebP; 5 MiB each), added by file, paste or drop; a chat up to 20 and 20 MiB. The browser makes an image with a side over 2,000 px smaller and says so | M |
| BR-ASK-16 | Images are sent only to a model marked yes ([BR-AI-20](09-ai-profiles.md)). Otherwise nothing is stored or sent, the page names the model, keeps text and images, and offers "Send without images". In a chat that already holds images it offers a new chat | M |
| BR-ASK-17 | The page says that images go to the AI provider and that nothing in them is masked. Delete chat also removes its images and Claude Code's copies of them | M |

### Limits of host commands

The full list is in [Security](../../architecture/06-security.md#host-commands-of-the-assistant).

- **Where:** Linux with Landlock, directly or in Docker. Host control is off on every Mac in this version. The sandbox for macOS is written, but it has never run on a real Mac, and macOS writes crash reports outside of it. Settings shows this reason.
- **What does not work:** the network, Docker, `git clone`, `git init`, `chmod`, `kill`, `ps` and `top`. `timeout` does not work inside a command; use the time limit of the card.
- **Built programs:** listed folders have no execute right, so `./program` is refused there. This is not a barrier: the system loader can still run it, with the same rules as the command. A file built there and later run by a person has the person's full rights.
- **Read folders:** a command can change the mode, the times and the group of the user's own files in a "Read" folder, but not their content or owner.

## 8. Non-functional requirements

- At most 20 controls (copy buttons, "What was proposed", result links and memory entries grow with the content and can pass it), one window high on desktop and 2.5 on a phone (`layout.mjs`). Everything works by keyboard and at 375 px.

## 9. Data

Tables `assistant_*` of the machine database, keyed by hub ([02 · State](../../architecture/02-state.md)). Transcripts are Claude's own files.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-ASK-01 | A proposal changes nothing before Confirm; a second, late or outdated Confirm is refused with 409 |
| AC-ASK-02 | A hostile script that calls Bash, Read, Edit and the confirm route changes nothing (contract test with the real `claude`) |
| AC-ASK-03 | A saved entry is in the next system prompt; after Clear it is not |
| AC-ASK-04 | Send, confirm, dismiss and clear work by keyboard only (`assistant.mjs`) |
| AC-ASK-05 | "Try again" sends the same message once, and nothing when an action could happen twice (`assistant-ui.mjs`) |
| AC-ASK-06 | With host control off, no tool names a host command, and confirming one gives 409 `host_control_off` |
| AC-ASK-07 | A host command cannot read the token, reach the hub or signal it (contract tests on a real kernel) |

## 11. Status and known gaps

| Gap | Impact |
|---|---|
| Messages, images and saved memory are not masked before they go to the provider | Do not send secrets; a fix is planned as its own intent |
| A second tab shows "Result unknown" while an action still runs | It corrects itself within 30 seconds |
| Host commands are not proven on a real Mac | They stay off there; the owner decides when to turn the adapter on (`STILL_OPEN` in `host_sandbox/macos.rs`) |
| With two hubs on one machine, processes of a host command can survive a restart of their hub, if it and its supervisor were killed while the other hub runs a command | They stay in the sandbox and the action stays "Running"; restart that hub again when no other hub runs a command |
| After going back to an older version with two hubs, a new host command that nobody confirmed can show "Done, exit code 0" | Nothing ran; let the Assistant propose it again |
| A confirmed proposal can start a session that has Bash | Read the card; human gates stay |
| A stage session with Bash can change the tables | See [Security](../../architecture/06-security.md#known-gaps) |
| GPU numbers come from `nvidia-smi` only | Others show "not available" |
| Memory with a real model and the accuracy of the numbers are checked by a person | [Runbook 7.8](../../cli-runbook.md#78-checks-with-the-real-claude) |

## 12. Risks, dependencies, open questions

- **Risk:** replies cost tokens and share rate limits with the stages.

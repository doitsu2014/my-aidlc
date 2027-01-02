# Changelog

Each release lists the behaviour changes a user or a script can notice.

## 2.44.0

Upgrade when no intent session is running: see [First upgrade to 2.44.0](docs/installation.md#first-upgrade-to-2440). Restart open Claude Code sessions and run `dtech-aidlc install` in each project. The version in the sidebar must be 2.44.0. **Copy the database first:** it changes to version 5, and only the copy takes you back to an older version.

**Coming from 2.41.0?** Read the notes of 2.42.0 and 2.42.1 below too: those versions were not published.

**2.43.0 was not released.** What is still true of it is in this section. Its Host control, commands that the Assistant proposed for the hub's machine, is gone: page, routes, sandbox and its two tables. The audit log keeps its lines, and the folder `~/dtech-aidlc-files` is not deleted.

**Docker: `compose.yaml` no longer builds the image, it pulls the published one.** Run `git pull`, set `AIDLC_VERSION=2.44.0` in `deploy/.env`, then run `docker compose -f deploy/compose.yaml up -d` with the same other `AIDLC_*` values as before. Name the version: until 2.44.0 is published, `latest` is an older one. If the image is not there yet, the command fails and the old container keeps running. To keep building, or on arm64, add `-f deploy/compose.build.yaml`. Published images are `amd64` only. Service and volume names stay, and so does your data. New: keep your values in `deploy/.env`.

Install and upgrade:

- **Install without Rust:** a release has archives for Linux x86_64 and macOS (Apple silicon and Intel) with `SHA256SUMS`.
- **Upgrade by hand:** stop the hub, copy its database, and unpack the new archive over the old programs. Each step is in the [installation guide](docs/installation.md#6-upgrade).
- `dtech-aidlc-web` and `dtech-aidlc-mcp` also answer `--version`.

The Assistant has two views of one Claude Code session, **Chat box view** and **Terminal view**:

- **The chat is locked until you turn Terminal view on.** Run `dtech-aidlc terminal on` on the hub's machine, then start Claude Code on the page. [How to use it](docs/installation.md#8-the-assistant-and-terminal-view).
- Both views have the same session and history. What you write in one shows in the other. When Claude Code ends, the chat locks, says why and offers to reopen the session.
- **The Assistant now has Claude Code's own tools.** It can run commands and change files. It asks first, and you answer in the chat or in the terminal. Changes to the hub are still proposals that you confirm. `dtech-aidlc` commands that change settings are refused; that prevents mistakes and is not a hard barrier.
- A message is shown as sent only when Claude Code confirmed it. Otherwise it says why, and nothing is sent again by itself. One message can wait while Claude works. Text that starts with `/` is refused: enter commands in the terminal.
- Images are saved as files that Claude opens itself. The message says whether it did.
- **Chats from before 2.44.0 can be read and deleted, but not continued.** Their open proposals expire.
- Gone: text letter by letter (it now comes line by line), and the limit of 5 minutes for a reply.
- Not on Windows. Old chats can be read there.

**Before you turn Terminal view on:**

- **Rights:** Terminal view is a real shell with all rights of the user who runs the hub. There is no sandbox. It shows secrets as programs print them.
- **Default:** It is off until someone turns it on with a command on the machine that runs the hub.
- **Login:** If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it. Without one, a leaked token is enough to use the terminal.
- **Permission prompts:** "Skip permission prompts" is off by default. Skipping permission prompts means that Claude Code runs any command and changes any file of that user without asking. Sessions of stages never skip them because of this choice.

Know the limits:

- A restart of the hub ends the terminal and what runs in it.
- After Stop, subagents and commands that Claude had started in the background go on. When Stop could not end a running command, the chat says so: look in Terminal view.
- After you answer a permission prompt in the terminal, its card in the chat can stay open until the command ends. Its buttons have no effect then; press Stop to end the command.
- The chat needs Claude Code 2.1.352 or newer, with hooks and mods allowed. If an organization or your settings switch them off, the chat stays locked and Terminal view goes on working.
- [All limits](docs/architecture/06-security.md#terminal-view).

New commands: `dtech-aidlc terminal on`, `off` and `status`. New routes: `GET/PUT /api/assistant/terminal`, `POST /api/assistant/terminal/open`, `/close`, `/input` and `/claude`, `GET /api/assistant/terminal/stream`, `POST /api/assistant/permissions/<id>` and `/terminal-frame`. `GET /api/assistant` has new fields. **Changed:** every unknown API path now answers 404, for every method; before, a write to one got 405.

## 2.42.1

Restart the hub when no intent session is running. The version in the sidebar must be 2.42.1 or newer. No route, command, stored data or permission changes.

**Fixed:** a browser on a slow connection, or one that was busy for more than a second while the page loaded, could get a page that does not work. The hub closed the connection after 1 second without reading. Now up to 8 connections may wait up to 30 seconds. Any further one is still closed after 1 second.

**Know the limit:** clients that never read can now hold up to 8 of the 16 connections for up to 30 seconds. Before, it was 1 second.

## 2.42.0

Restart the hub when no intent session is running, and every open MCP server and terminal session of dtech-aidlc too: an older program does not know the new lock on an intent's state. The version in the sidebar must be 2.42.0 or newer. The machine database gets new tables; an older program can still open it. **Before you go back to 2.41.0,** set the new values of every AI profile to Default and clear its image marks, because 2.41.0 refuses a config that holds them.

Images:

- **Assistant and task descriptions:** add PNG, JPEG or WebP images by file, paste or drop. At most 5 per message, 20 per chat and 10 per description, 5 MiB each. Stage sessions can read the images of their task.
- Images go to your AI provider and **nothing in them is masked**. They are kept outside git and are deleted with the chat or task, also from Claude Code's own files on this machine. If `~/.claude/projects` or a folder in it is a link, a chat with files behind it is not deleted, and the error names the link.
- The Assistant sends images only to a model that is marked as able to see them. Otherwise nothing is sent and your text and images stay.

AI profiles:

- **Reasoning level, thinking off, maximum output tokens, temperature and top_p**, on the page or with `dtech-aidlc ai profile set`. Only values that work on every model of the profile are offered. Without them, sessions start as before.
- **Test** also shows each model a small picture and can try one value: `dtech-aidlc ai test <profile> --try reasoning=max`. This costs a few more tokens per model.
- **Profiles with the OpenAI format:** the hub now passes on the reasoning level as `reasoning_effort`, also the one Claude Code picks by itself, and the images a tool reads. Before, both were dropped. Run Test on such a profile after the update: a provider that refuses either one answers with an error.

Intent page:

- **All images** of a stage, subfolders included, and the **HTML mockups** of an intent, in a closed frame without network.
- **Edit a stage file.** A save sends the stage to its gate again and resets the later stages; a dialog names them first. An edited `plan.md` must be accepted, then Build runs again. Nothing already pushed or merged is undone.

**Fixed:** two programs that wrote the same intent at the same time could lose one of the changes. Each write is now locked and compared. If the state stays busy, the answer is 409 `state_busy` and nothing changed. Still work on an intent in one place at a time.

New routes: `POST /api/images/chat`, `POST /api/images/task`, `GET /api/images/<id>`, `PUT /api/intents/<id>/artifacts/<stage>`, `GET /api/intents/<id>/proof/<stage>`, `GET /api/intents/<id>/mockups`, `GET /api/intents/<id>/mockups/<name>` and `/mockup-frame`. The two upload routes take up to 5 MiB; all others keep 512 KiB.

## 2.41.0

Restart the hub when no intent session is running. The version in the sidebar must be 2.41.0 or newer. No route, stored data or permission changes.

The Assistant can now propose work on an intent that waits for you. As before, nothing happens until you confirm the card:

- **Answer:** answers to the intent's pending questions, by question id and option, and/or a note for the next session. An intent that waited on them is queued again.
- **Approve** or **Send back** (reject, with a reason) the intent's open, ready stage. The decision is bound to the revision you saw: if the stage is reported again before you confirm, the card is refused as changed. A stage delegated to the loop is refused, as on the board. A deploy is still approved on the intent page, which checks CI and the pull request first.
- **Go back** from the open stage to an earlier one, with a reason.

Each confirmed decision is in the intent's history with your name and "via assistant".

## 2.40.1

Restart the hub when no intent session is running. The version in the sidebar must be 2.40.1 or newer. No route, command, stored data or permission changes.

**Fixed:** an AI profile refused a model id with a context suffix such as `[1m]`, so the DeepSeek Anthropic API setup (`deepseek-flash[1m]` at `https://api.deepseek.com/anthropic`) could not be saved. A model id may now end in one bracketed suffix of letters and digits. This applies to a profile's alias table, its default model and an intent's model.

## 2.40.0

Restart the hub when no intent session is running. The version in the sidebar must be 2.40.0 or newer. No route, command, stored data or permission changes.

The Assistant page looks and works like other chat tools:

- **Chats:** a list on the left with title and time, newest first. A phone shows it in place of the chat. The dropdown is gone.
- **New chat:** four example prompts. A prompt only fills the field.
- **Messages:** each shows its sender and time. Your message and "Thinking…" appear as soon as you press Send. New text no longer moves the view when you scrolled up; a button leads to the end.
- **Copy:** a finished reply and each code block in it.
- **Try again:** on the newest reply, when it failed or was stopped. It waits while a proposal is open, and stays off when a proposal of that reply was, or may have been, carried out.
- **Proposals:** each state has its own word, icon and frame. Decided ones fold their fields. An open one still shows everything, and nothing happens before you confirm. An idle page notices within 30 seconds that a proposal expired.
- **Memory and Hub resources** are behind one button. Before, they were always in view on desktop.

**Corrected:** the page said "Known secrets are masked" about everything it sends. Your messages and saved memory go to the AI provider as they are, with nothing masked. Only the hub text the Assistant reads is masked. This was already so in 2.39.0; only the text on the page changes.

## 2.39.0

Restart the hub when no intent session is running. The version in the sidebar must be 2.39.0 or newer. The machine database gets new tables; 2.38 can still open it.

Working sessions, for the sessions the hub starts:

- **Context and status:** the Run log tab and `dtech-aidlc session <id>` show the state, model, running time and compactions of the running session, and the tokens of the main session and each active subagent.
- **Compact:** a button there, or `dtech-aidlc session <id> --compact`, shortens the context while the stage goes on. It starts at the agent's next step, and a summary drops detail. The panel shows the tokens before and after, or why it was not possible.
- **Auto-compact threshold:** Settings, Workflow, or `dtech-aidlc settings workflow --auto-compact <auto|n>`, from 100000 to 1000000 tokens. It applies to new sessions. Claude compacts about 33,000 tokens earlier.
- Sessions you start yourself in a terminal are not covered: use `/context`, `/status` and `/compact` there.
- Stage sessions now get their prompt on stdin. A wrapper set as `DTECH_AIDLC_CLAUDE` must pass stdin on.

Assistant, a new page of the hub:

- A chat about the hub's tasks, intents, documents and logs. It proposes to create or change a task, or to start, run, retry or pause an intent. **Nothing happens before you confirm.** It cannot decide a gate, merge, delete, resume or change settings.
- It remembers only what you confirm or write. You can edit and clear that.
- Messages, memory and the hub text it reads go to your AI provider and cost tokens. Known secrets are masked, others are not.
- The page also shows CPU, memory, disk and NVIDIA GPU use of the hub's machine.
- Not on Windows, like the runner; the resources work there.

New routes: `GET /api/intents/<id>/session`, `POST /api/intents/<id>/compact`, `GET /api/resources` and `/api/assistant…`. `PUT /api/settings/workflow` also accepts `auto_compact`.

## 2.38.0

Restart the hub when no intent session is running. The version in the sidebar must be 2.38.0 or newer. No route, command, stored file or gate rule changes, and every link and shortcut still works.

The pages are regrouped, so each shows first what needs you, with one main action. Details are in tabs, and rare actions are in the "⋯" menu.

- **Intent:** one status panel holds the state, its reason, the warnings and the decision. Report, Changes, Repos, Run log, History and Telemetry are tabs. "Commit, PR or close…" is a dialog behind "⋯". The page keeps its tab, your text and the focus when it refreshes.
- **Decisions:** a clean Approve is still one click. **Reject, Go back and approving over a risk take one more click**, because the reason form opens first. `A` approves only when no reason is needed, otherwise it opens that form; `R` opens the reject form. Nothing is sent before the last button.
- When the report changes while you write a reason, your text is kept, and you review the new revision before you can send it. A decision cannot be sent while the page could not load the report.
- **Monitor:** four tabs (Overview, Intents, Events, Sessions) with one repo filter for all of them. "Select to remove" shows the checkboxes. Intents shows 10 rows per page.
- **Board:** Needs you is a list of three rows and "+n more". The columns show the newest 4 New, 4 Active and 1 Done, then "Show n more". A phone shows one column at a time.
- **Task:** Edit and Delete are in "⋯".
- **Extensions:** the Standard, Hub and Repo tabs also choose the resolved brief. Agents and Templates are a switch. The chosen repo stays when you open another file.
- **Settings:** the groups are Machine (Access, Registry, Tools), Hub and Integrations. The gate policy is one switch per stage: on is `human`, off is `delegated`. "Add repo…", the row menus and "Reload…" open what is rarely needed.
- **Settings, Tools:** on a phone a long tool path keeps to one line beside the name, and scrolls sideways so all of it can be read.
- **Run log:** the log keeps its place and Follow keeps its state when the run stops. Before, it jumped to the end.
- **Dialogs** always fit the window: the buttons stay visible and only the content scrolls.
- Text has more contrast in both themes. No page scrolls sideways on a phone.

Removed, because the same is elsewhere:

- The repo list, repo chips and intents list in the sidebar. Monitor has the filter and the list.
- The second Pause, the second way back to Build, and the repeated status badge and CI messages on the intent page.
- The buttons "Show live log", "Open last report", "Open report", "Open Changes" and "Show note". What they opened is already open.
- The title "<Stage> gate is waiting for you", the second "Checked at", and the AI profile and models in the intent's header. The profile and models are in Run log.
- The Layer switch in Extensions, the Reload button of each agent, the "Admin" group in Settings, and the hub name in the Board's title.

## 2.37.0

Restart the hub when no intent session is running. The version in the sidebar must be 2.37.0 or newer. Run `dtech-aidlc install` again in each project: it adds a deny rule, so an agent cannot delete tasks.

Deleting a task:

- **It now deletes the worktrees of all its intents**, from disk and from git's list, with their git-ignored files. Up to 2.36 they stayed. Intent folders and pages, local and remote branches, pull requests, telemetry and the worktrees of other tasks stay. This cannot be undone.
- On the Board, a dialog first names the intents that will be closed, the sessions that will be stopped, and the worktrees and git-ignored files that will be deleted. Cancel changes nothing.
- **Unsaved work can be deleted, but only after a second confirmation** that lists it: changed and untracked files, edits that `git status` hides, and commits on no branch. When a worktree is locked, holds another worktree, a submodule or another git repository, or cannot be checked, the second confirmation says that the loss cannot be listed completely.
- Files, intents or sessions that appear after a confirmation stop the deletion, and the new state is shown. Nothing is deleted then.
- When a folder cannot be deleted, the task stays, and the message names the repo and the folder. Delete the task again to finish.
- An intent whose worktrees are deleted leaves the Monitor list. Tiles, charts and events still count it.
- `dtech-aidlc task delete <id>` **deletes nothing by itself any more.** It shows the plan and prints the command that deletes, with `--confirm <code>`; unsaved work needs `--discard-unsaved <code>` too. It refuses inside an agent session. Change scripts that used it.
- New routes: `GET /api/tasks/<id>/deletion` and `POST /api/tasks/<id>/delete`. `DELETE /api/tasks/<id>` is gone and answers 405, so a page that is still open from 2.36 cannot delete worktrees behind the old question. Reload it.
- The `removals` log also names the task and says whether unsaved work was discarded and how much. It never holds file names.

Known gaps. Read [runbook 7.6](docs/cli-runbook.md#76-delete-a-task) before you delete:

- The edit set aside by a stopped `git rebase --autostash`, and commits on no branch that are not at `HEAD`, are not listed. Deleting the task or removing the intent loses them.
- The edit set aside by a stopped `git merge --autostash` is not listed either. Deleting the task or removing the intent can lose it.
- A link in place of a worktree whose target holds another git worktree cannot be deleted until you move that worktree out.

Removing finished intents:

- `dtech-aidlc intent remove` and Remove on Monitor refuse with `hidden_edits` when a file is edited but marked `skip-worktree` or `assume-unchanged`, because `git status` does not show such an edit. The message names the file and says how to clear the mark.

Sessions:

- **A change of the clock no longer makes a running session look ended.** In 2.35.0 to 2.36.1, after the clock of a Linux machine was set (WSL2 does this by itself), or after the time zone changed on macOS, `intent remove` and Remove on Monitor could delete the worktrees of a session that was still running. The hub now recognises a session on Linux by its start since the system started, and on macOS by its stored start time.
- **Update and restart every hub and CLI on the machine.** An older one that still runs keeps the defect.
- `intent remove`, Remove on Monitor and Delete of a task refuse with `session_running` when a process has the number of the session and the hub cannot tell whether it is the session. This can happen for sessions that an older version started. The message names the process and says what to do.
- A hub that starts again now also finds and stops sessions that it missed before because the clock had changed. When it is not sure that a process is the session, it stops nothing, and the reason of the blocked run names the process. Look at it before you retry.
- **Resume and Retry no longer start a second session beside one that still runs.** This could happen when a session was paused and resumed within a second, or after the hub had been killed. The first session was then forgotten, and its worktrees could be deleted while it worked. The hub now stops the earlier session first. When it cannot tell whether a process is that session, Resume and Retry still queue the intent, but instead of starting, the run is blocked, and the reason names the process. Retry works once the process has ended.
- At its start, the hub clears the process number of ended sessions that an older version recorded. The Board then shows no PID for them.

Board:

- "Table" in the page bar shows the tasks as a table: 25 rows per page, newest first, with filters for text, status, type and repo hint. The view, filters and page stay when you open a task and come back. A reload shows the columns again.

## 2.36.1

Update and restart the hub to get this change.

- Mermaid diagrams now draw when the hub is opened through a reverse proxy or tunnel. The browser blocked the diagram renderer at any address other than `http://127.0.0.1:<port>`. Only the hub's own page can embed it, as before.

## 2.36.0

Update and restart the hub to get these changes. The version in the sidebar must be 2.36.0 or newer. If you update from 2.34.0 or older, follow the 2.35.0 notes below too.

Mermaid diagrams:

- When the diagram renderer fails to load, the page loads it again by itself (3 tries in all). A document opened after a failure starts a new attempt, so no page reload is needed.
- A slow renderer no longer makes diagrams fail: they draw when it is ready, and waiting behind other diagrams does not count as drawing time. If one diagram gets no answer in 10 seconds, only that one fails.
- A diagram that is not drawn says why: more than 20 diagrams on the page, a source longer than 50,000 characters, a picture larger than 2 MiB, a renderer that did not load, or a drawing that took longer than 10 seconds. The source stays visible. A picture that is too large no longer shows as "Diagram error".
- "Try again" on the last two messages: after a renderer failure it restarts all waiting diagrams, after a slow drawing only that one.
- When the renderer neither loads nor fails, the message now shows after 30 seconds instead of 10.
- Leaving a page or switching reports no longer causes an uncaught browser error from a removed diagram.

## 2.35.0

Update and restart the hub to get these changes. The version in the sidebar must be 2.35.0 or newer. Run `dtech-aidlc install` again in each project: it adds a deny rule, so an agent cannot remove intents.

Removing finished intents:

- On Monitor, a person can select done and closed intents of the open hub and remove them. A dialog first names the worktrees and git-ignored files that will be deleted, which can include a local `.env`. This cannot be undone. The intent and its page, the branches, pull requests and telemetry stay.
- The rows leave the Intents table and the sidebar. Tiles, charts and events still count removed intents. Reopening one with `back` or `reject` lists it again.
- A removal is refused, with nothing deleted, while the intent is open, a session runs, or a repo holds uncommitted files, commits on no branch, another worktree or a submodule. The runbook lists every reason and what to do.
- `dtech-aidlc intent remove <id>...` shows the same plan in a terminal, and `--yes` deletes. It refuses inside an agent session.
- `GET /api/events` and `dtech-aidlc monitor --json` have a new key `removed` with the hidden intents. The text monitor leaves them out and says how many. `/api/events` answers 503 when the log of removals cannot be read.
- A session start waits while the intent's worktrees are being removed; the run stays `queued`.
- New routes: `GET /api/intents`, `GET /api/intents/<id>/removal`, `POST /api/intents/<id>/remove`.

Board:

- Suggest in the Add intent form offers a title. Each click makes one AI call through the hub's active profile and sends the task's title, type and description to that provider. Nothing is sent without a click. When the AI gives no usable title within 30 seconds, the title comes from the task text, with the reason. New route: `POST /api/tasks/<id>/suggest-title`.
- The sidebar shows the dtech-aidlc logo instead of "ai".

## 2.34.0

Update and restart the hub to get these changes. The version in the sidebar must be 2.34.0 or newer.

- The intent page shows two models per run: the main session's (the loop manager from Plan to Test) and the stage agent's. Runs started before this version show only the session's.
- The run log names the model each subagent answers with, and again when it changes: `· dtech-aidlc-designer · model …`.
- Settings > Agents, `GET /api/settings/agents` and `dtech-aidlc config model` list `dtech-aidlc-loop-manager` too, so its model can be set on the board. Scripts that expect six rows now get seven.

## 2.33.0

Update and restart the hub to get these changes. The version in the sidebar must be 2.33.0 or newer.

GitHub push and closing:

- A new GitHub sign-in (Settings or `dtech-aidlc github login`) asks for the `workflow` scope, so an intent that changes `.github/workflows/` can be pushed. The scope lets agents change CI files. A login made earlier keeps its old scopes: sign in again, or run `gh auth refresh -h github.com -s workflow`. A fine-grained token needs `Workflows: Read and write`.
- The hub pushes the intent's branches itself before the Deploy session starts, so a repo's `pre-push` hook now runs in the hub process, for at most 3 minutes. A refused push blocks the intent with the reason and the fix, and "Retry push" goes on with the same intent.
- An intent no longer closes when a push or a pull request failed. Closing asks with the repos that have no pull request, and records the ones left unpushed.
- Approving Deploy without a note is refused while commits are not pushed, in every channel; scripts must pass `--note`. On the board a missing or unreadable pull request also needs a reason.

Commits:

- In a hub, `dtech-aidlc report` commits what is left in each worktree with the trailers `Dtech-Aidlc-Intent` and `Dtech-Aidlc-Stage`. It is refused when a commit hook fails, or when an unignored file lies under `target/` or `.dtech-aidlc/`: remove or ignore it. A file already committed there is not part of the reviewed revision.
- A commit of the current stage without these trailers refuses the report. This includes an intent that was already in Build when you update. To go on, reword the commits, or run `git reset --soft <commit>` to the commit before them and report again.
- Build, Test and Deploy cannot be approved while a worktree has uncommitted files (`changed_after_report`).
- The intent page has a Changes panel: repos, commits, files and diffs as a tree.

Task description:

- A description can hold 64 KiB (65,536 bytes) instead of 4 KiB. A longer one is refused with a message that names the limit, and the form keeps the text.

Intent page:

- One status panel leads the page. It says what happened, how to fix it, and has one main action. The board, the task page and the intent page use the same words. Run and Retry moved there from the Runner card.
- "Reload CI" reads GitHub again at once, and the page shows when CI was read.
- A follow-up intent for a pull request merged with failing CI can start from Deploy too.
- Each stage is a card with its result, time and proof; it opens the stage's report. Agents save UI screenshots in the intent's `proof/<stage>/` folder (kept out of git), and the page shows them under the report.
- Past answers, the resolved brief and the Standard and Repo extension layers show as Markdown with the Preview / Source switch, as reports and descriptions already do.

## 2.32.0

- The intent page always offers "Go back to an earlier stage" when no decision card does: under a session's questions or a blocked run it is open, otherwise folded. It needs a reason, closes the pending questions and queues the chosen stage. Pause a running session first. Before, a delegated or unfinished stage could only go back with `dtech-aidlc back` in a terminal. New route: `POST /api/intents/<id>/back` `{from, to, reason}`.
- Runner sessions point the person to that card instead of asking them to confirm they moved the intent.
- The sidebar shows the hub's version, and the Events table on an intent's Telemetry tab is paged, 50 rows a page.

## 2.31.0

Markdown in the board:

- A task description and every `.md` intent artifact now show as rendered Markdown (headings, lists, tables, links, code, task lists) instead of raw text. A Preview / Source switch above each one shows the raw text again; Copy still copies the raw file. The board card shows a plain-text excerpt.
- Mermaid fences (` ```mermaid `) draw as diagrams in both themes. The diagram source runs only in a sandboxed `/mermaid-frame` page (opaque origin, nonce'd scripts, no network) and comes back as a picture; an invalid diagram shows its error and its source. Vendored Mermaid 13.0.0 (MIT) adds about 2.7 MB to the binary.
- Raw HTML in Markdown is shown as text, images are not fetched (alt text and a link instead), and only `http`, `https` and `mailto` links are active.
- The page CSP gains `frame-src 'self'` and `img-src blob:`; the frame has its own CSP.

Runner:

- The runner session and every stage agent now wait on long builds and tests instead of sleeping a guessed time: they run them in the foreground with a high enough Bash timeout or, past the tool's maximum, in the background with a marker file and a short poll. One build or test runs at a time per worktree.

## 2.30.0

- The hub's intent page puts the Runner and Affected repos on the first screen. Under the stage steps, an Operations band holds the Runner on the left: state, stage and Pause or Retry in its header, Stage, Elapsed, Retries, PID and Model as tiles, and the log in a taller terminal with Follow and Copy. On the right are Affected repos and Work in progress. Each repo is a card with the deploy order, branch and base, a PR pill, the CI badge, and the failing and pending checks as links. The why shows two lines, with the full text under "Files & why". The card's header counts the repos and open PRs and shows the worst CI result. The PR strip in the header is gone. The artifacts take the wide column below. Past answers fold in the rail, with their count, and the audit shows the newest six with "Show all". A blocked run or the session's questions still come first, above the band. Below 1100px every band is one column.

## 2.29.1

- Fix: the run log no longer stands still while the builder works. In Plan to Test the runner session is now the loop manager itself (`claude --agent dtech-aidlc-loop-manager`), so the stage agent and the reviewer are its direct subagents and their steps reach the Live log. Before, the loop manager was a subagent and the builder a subagent of it, and `claude` streams no events from a nested subagent. Deploy and Maintain are unchanged. The hub's `claude` needs the `--agent` flag.
- Fix: a respawned Build session no longer reviews and plan-accepts the same plan again. When the plan is accepted and pass 2 is due, `dtech-aidlc next` now says so ("The plan is accepted for revision …: do not review it again. Run Build pass 2 …") instead of "plan.md is ready for review".

## 2.29.0

The hub's intent page, tools and block reasons:

- The intent detail page shows the PR (number, state, link, CI result) in its header, above the stage steps, so it is visible without scrolling. The side column runs Affected repos, Runner, WIP, Audit, and the artifact text scrolls inside its own panel.
- New Settings group **Admin** with a **Tools** tab (hub only, behind the hub token and the Origin check). It lists the installed versions of gh, claude, node, npm, rustc and cargo. One action, "Update Rust to stable", runs two fixed `rustup` commands into `/opt/rustup`. Only one job runs at a time, it is refused while a runner session runs, it answers 409 `not_managed` when `rustup` is missing, and each update writes an audit row. gh, claude, node and npm are read-only: change them in `deploy/Dockerfile` and rebuild.
- A blocked intent now says why. Every block (for example `stage_timeout 30m exceeded`) is written to the intent's history with its reason, stage and time. The intent page shows a plain-language notice with the stage, the timeout, how many times it happened, the last time and a next step, and the board card folds out the full reason instead of cutting it at two lines.

## 2.28.2

- Fix: the CI failure note now holds only the failure on a real CI log. `gh` prints colors as the characters `^[`, which are now dropped too; a line counts as a failure only when it starts like one (`error:`, `error[`, `##[error]`, `left:`, `---- ` and the like) or carries a test runner's `FAILED` or panic, so crate names such as `thiserror` in `Downloaded` and `Compiling` lines and a step script's `::error::` no longer fill it.

## 2.28.1

- Fix: the CI failure note of the deploy gate and of a follow-up intent now shows the failing test, its panic and its values. Passing tests whose names contain "error" or "failed" (`… ok`), skipped tests and terminal colors are left out, and a long log is cut at its end instead of its start, so the first failure stays.
- Fix: the runner integration tests allow `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, which sessions get since 2.27.2 (Linux and macOS CI were red).

## 2.28.0

The deploy gate knows about CI:

- The intent detail lists each PR's failing and still-running checks (`failed`, `pending`: name and link) and the review's `release_decision` (`ready`, `ready-with-risks` or `not-ready`, read from `## Release decision` in `review.md`).
- The deploy decision card shows the CI and the release decision. When CI fails it lists the failing checks with links and offers "Back to Build with the CI failure": it loads the failing checks and the error lines of one failed job log per repo (`gh run view --log-failed`, now on the hub's `gh` allowlist) into the reason, ready to send. While CI runs, the card reloads every 30 s until you type a reason.
- Approving a deploy whose CI fails or still runs, or whose release decision is `not-ready`, is "Approve anyway": the board and `POST /api/intents/<id>/gate` refuse it without a reason (`409 override_reason_required`), and record it as `Override (<what>): <reason>`. `dtech-aidlc approve` is unchanged.
- Every decision card has "Go back" to an earlier stage, like `dtech-aidlc back`: `POST /api/intents/<id>/gate` with `"decision": "back"` and `"to"`, bound to the reviewed revision, a reason required.
- The runner reads the CI of a deploy that waits on you once a minute and shows it as the run's reason. With `"ci_auto_back": <n>` (0 to 5, default 0) in the hub's `config.json`, it sends a deploy whose CI failed back to Build on its own, with the failure as the note, at most `n` times per intent.
- After Deploy, an intent whose PR was merged while CI fails shows a callout with the failing checks and "Start follow-up intent": a child intent in the same task (`POST /api/intents/<id>/followup`), queued, whose `ci-failure.md` holds the failure. Plan reads `ci-failure.md` when it exists.
- The releaser names the failing checks and error lines when CI fails; the operator checks the CI of merged PRs in Maintain.

## 2.27.2

- Fix: a runner session no longer loses the work of a subagent it started in the background. `claude -p` stopped background subagents 10 minutes after the main turn ended, so a Build loop that handed pass 2 to a background builder accepted the plan again and again without writing code. Sessions now get `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0` (`stage_timeout` still ends a runaway session), and the runner rules tell them to run subagents in the foreground.

## 2.27.1

- Fix: a Build whose plan was accepted but whose implementation was never reported no longer waits for you with an Approve button that always failed with "The artifact changed since this page loaded". The runner queues Build pass 2 instead when the session that accepted the plan stops; if a later session stops again without reporting, the stage is blocked with a reason that says so. Intents already waiting this way are queued on the next runner tick.

## 2.27.0

The runner asks instead of blocking:

- A session that needs a person no longer just stops: it runs `dtech-aidlc ask <id>` (or the MCP `ask` tool) with its questions as JSON, and the runner waits in the new state `needs_input` instead of `blocked`. The board puts it first in Needs you with an Answer button; the intent page shows the questions as a survey (options, several choices, a free answer, a note). Sending writes the answers to `<intent>/answers.md` and queues the stage again; every runner session reads that file first. `dtech-aidlc intent answer <id>` does the same with JSON on stdin.
- A stage that is `ready` but whose delegated review made no decision now waits for you (`awaiting_approval`) with Approve and Reject on the intent page, instead of `blocked` with Retry. Intents already blocked that way move over on the next runner tick.
- A blocked card shows the runner's reason and a Reply button: write what the next session should do, and the stage is queued again with your note in `answers.md`. Retry stays.

Work in progress from the board:

- A Work in progress card on the intent page: Commit & push (`aidlc/<id>` in every frozen repo), Open draft PR (one per repo, `[WIP] <title>`; an open PR is reused), Close (with a reason), and Ship WIP & close (all of it; the intent stays open when a repo fails). A running session is paused first. The CLI has `dtech-aidlc intent commit|pr|ship <id>`; the board routes are `POST /api/intents/<id>/commit|pr|ship|close|answer`.
- The hub may now run `gh pr create` (never merge, edit or close).

Runner image:

- `deploy/Dockerfile` installs what sessions need to build and test the repos: build-essential, pkg-config and OpenSSL headers, Node 18 with npm, Chromium, a shared Rust toolchain (`/opt/cargo`, wasm target, clippy, rustfmt), and the pinned cargo-leptos, Tailwind, wasm-bindgen and binaryen. `--build-arg RUNNER_TOOLCHAIN=0` leaves them out. Sessions now get `CARGO_HOME` and `RUSTUP_HOME`.

## 2.26.1

- Sign in with Claude in the AI profile dialog no longer closes the dialog: it saved the profile and redrew the AI panel, which dropped the dialog with its sign-in link and code field. The panel now refreshes when the dialog closes (Save or Close).

## 2.26.0

Sign in with Claude:

- A Claude account (`oauth`) profile no longer shows an API key field: Sign in with Claude stores the token. The waiting step shows an Open sign-in page button and the link itself, to copy.
- Starting a sign-in replaces one that is still waiting. Before, a sign-in left open (its dialog closed without Cancel) blocked every new one with `409 a Claude sign-in is already running` until the hub restarted, so no link was shown.

Roomier Markdown editing:

- New task and Edit task open in a wide dialog (880 px) with a document-size description editor: about half the window high and resizable.
- Every Markdown editor has an Expand button that fills the window, and Collapse to go back; the status line counts lines and characters.
- The task page shows the description with its line breaks and indentation kept.
- Design: `docs/design` (design system, Board, Task, Settings pages) shows the editor sizes, the wide task dialogs and the Claude account profile.

Telemetry:

- A process keeps one database connection for its telemetry writes instead of opening one per event. Opening is the slow, contended part (on Windows several ms, up to a few hundred under load); a write holds the lock for under a millisecond. 8 processes × 100 events went from about 3.2 s to 0.2 s each on Windows, and the per-writer time bound in the concurrency test is 5 s on every OS again.

## 2.25.0

Agent models from the board:

- Settings → Agents is editable: each stage agent has a model picker (Default, opus, sonnet, haiku, fable, inherit, or a custom `claude-…` id) and a Reload button that writes the agent's model to its installed agent files again. `PUT /api/settings/agents` takes `{"agent","model"}` (`default` clears the entry) or `{"reload": agent}` and returns the GET body; 400 names `agent` or `model`. Audited like `dtech-aidlc config model`. New CLI: `dtech-aidlc config reload <agent>`.

Task edit and delete:

- The task page has Edit (title, type, description, repo hints) and Delete. `PUT /api/tasks/{id}` takes any of `title`, `description`, `type`, `repo_hints`; `DELETE /api/tasks/{id}` closes the task's open intents (the runner stops a running session within a tick) and deletes the task. A deleted task answers 404 and leaves the lists; its id is never given to a new task. Intent folders and worktrees stay. CLI: `dtech-aidlc task edit <id> [--title] [--type] [--description] [--hints]`, `dtech-aidlc task delete <id>`.

Pause and resume:

- A queued, running, waiting or blocked intent can be paused (Runner card and the task page's intents table): runner state `paused`; a running session is stopped on the runner's next tick and nothing is spawned until Resume queues it again at its current stage. `POST /api/intents/{id}/pause|resume` (409 `not_managed`, `already_paused`, `not_paused`, `intent_finished`). CLI: `dtech-aidlc intent pause|resume <id>`.

Stopping sessions in the Docker image:

- The runner signals a session's process group with kill(2) instead of the `kill` command. In the Docker image (Debian bookworm, procps-ng 4) `kill -s TERM -<pgid>` answered 0 and signalled nothing, so a stage timeout, a moved stage or the app stopping never ended the session and the runner thread waited on it forever. Pause depends on this too.

Token usage of runner sessions:

- Usage stayed "unknown" for hub runner sessions: the telemetry hook refused them because they run in the intent folder or worktree, not the hub root. The collector now takes any folder inside the project; runner sessions carry `DTECH_AIDLC_INTENT`, so all their turns and subagents count for that intent.
- The runner starts each session with its own `--session-id` and records its usage from the transcript every 15 s while it runs and once when it ends, is paused, times out or the app stops, so the task and intent pages show tokens during a run (and for killed sessions, which never reach the Stop hook).

## 2.24.0

Mobile layout (below 1024 px):

- The sidebar becomes a drawer behind a menu button in the page bar, which also shows the Needs-you count. The drawer is a modal: focus moves into it, Esc, the backdrop, its Close button or a nav link close it, focus returns to the menu button, and the page's `A` / `R` / `N` shortcuts do not fire while it is open. The page bar wraps.
- Board: the Needs-you cards and the New, Active and Done columns stack full width (columns keep their counts); the type filter and New task stay in the page bar.
- Task page: the header wraps; the intents table reads as stacked rows (id, title, stage rail, status, repos).
- Intent page: the stepper shows its six stages in two rows of three; one column in the order decision card, artifact tabs, Runner, Affected repos, Audit. Approve and Reject are full width and at least 44 px tall; the artifact tab bar scrolls sideways.
- Monitor, Extensions and Settings stack their panes and keep wide tables scrolling inside their cards, so no page scrolls sideways at 375 px. Buttons are at least 44 px tall on narrow screens. Desktop (1024 px and wider) is unchanged.

Task types:

- A task has a type: `feature` (default), `story` (user story) or `bug`. Set it with `dtech-aidlc task new "<title>" --type feature|story|bug` or the Type control of the Board's New task dialog; `POST /api/tasks` takes an optional `type` and answers 400 `{"error":"invalid_field","field":"type"}` for any other value.
- `task list` / `task show` (text and `--json`) and `GET /api/tasks[/{id}]` return `type`; the text `task list` gains a type column (`-` when unset).
- The Board shows the type as a chip on task cards and the task page header, and its toolbar filters the task columns by type (Needs-you is not filtered). The type changes no workflow or template.
- Tasks created before this release have no `type`: no chip, and they show only under the filter's "Type: all". Nothing is backfilled.
- The AI endpoint URL placeholders no longer spell out a URL scheme (the CSP source check bans `https://` in app sources).

Live session output and a per-intent model:

- Runner sessions run `claude -p … --output-format stream-json --verbose`. The runner turns each event into a readable line as it arrives (`thinking: …`, assistant text, `→ Tool: input`, `← first line of the result (+N lines)`, `✓ result: success · N turns · time · $cost`; subagent lines indented with `│`) and appends it to `intents/<id>/runs/<stage>-<n>.log`, masking the AI profile key and the GitHub token. The log was the final answer only; it is now the whole session. Other stderr and non-JSON lines are kept as they are.
- `GET /api/intents/<id>/log[?after=<byte offset>]` returns `{log, state, from, next, text}`: the new text of the current (or last) run log, at most 64 KiB, or its last 64 KiB without `after`. `after=<digits>` is the only query this route takes; every other intent route still answers `400 bad_query` to a query.
- Intent page → Runner: a Live log that updates every 1.5 s while the run is queued or running (the last run's log otherwise), follows the end until you scroll up, with a Follow toggle; the page reloads when the run state changes.
- Per-intent model: `dtech-aidlc intent model <id> <model|default>` or the Runner card's "Model for next run" select (`PUT /api/intents/<id>/model {"model"}`) stores `model` in the intent's `state.json` and logs a `model` history entry. It drives the runner's top-level session (the loop manager, or the releaser and operator at Deploy and Maintain) as its `--model`; the stage agents that session calls keep their configured models in `--agents`. Precedence for that session: intent model > the agent's `config model` > the agent's default; `inherit` means the AI profile's default model. It applies from the next stage or retry: a running `claude -p` session keeps its model. `status` and `GET /api/intents/<id>` return `model`; `next` still reports the stage agent's configured model. Sessions are denied `dtech-aidlc intent model`.

## 2.23.0

Docker image with gh and Claude Code; stronger AI profiles:

- The Docker image now carries `gh` (GitHub's apt repo) and Claude Code (native build, `CLAUDE_CODE_VERSION` build arg, auto-update off), so Settings -> GitHub sign-in and the hub runner work in a container. `compose.yaml` adds the `aidlc-user` volume on `/home/aidlc` to keep the gh and Claude logins.
- Secret store for hosts with no keychain: with `DTECH_AIDLC_SECRET_DIR` set (unix), AI keys, Claude tokens and the GitHub PAT are 0600 files in that 0700 folder; the keychain label is `file`. The image sets it to `/data/secrets`, so `apikey`, `endpoint`, `oauth` profiles and GitHub method B work in a container.
- New AI profile kind `oauth` (Claude account): Settings -> AI -> Sign in with Claude runs `claude setup-token` on the server, shows the claude.ai sign-in link, takes the code you paste, and stores the long-lived token as the profile's key. Sessions get it as `CLAUDE_CODE_OAUTH_TOKEN`. A token from `claude setup-token` can also be pasted, or set with `ai set-key`.
- Endpoint profiles gain `format`: `anthropic` (default, as before) or `openai`. An `openai` endpoint's `base_url` is the OpenAI base with `/v1`; sessions reach it through a local proxy (127.0.0.1, per-process token) that turns Claude Code's Anthropic Messages requests, streaming and tool use included, into Chat Completions. A `claude-*` model id the profile does not map goes upstream as its default model. `auth` is optional for `openai`.
- Fetch models: the profile form lists the endpoint's models (`GET /v1/models` for Anthropic, `GET /models` for OpenAI) with the key typed in the form (used once, not stored) or the stored key, and offers them for each alias. New routes `POST /api/settings/ai/models`, `GET|POST|DELETE /api/settings/ai/login`; new CLI `dtech-aidlc ai models <profile> [--json]`.
- Outbound calls for Fetch models and the proxy use `curl`, with the URL, headers and body on its stdin, never in its arguments.

## 2.22.0
v4 UI: Board inbox, Monitor, Extensions, Settings and Vim (P3, P5, P6):
- `GET /api/tasks` and `task list --json` gain `intents_detail` on every task: the same rows (`id`, `title`, `stage`, `status`, `repos`, `runner`) that `GET /api/tasks/<id>` and `task show --json` already carry; an unreadable intent is `"status": "unreadable"`. The key is additive; a script that compares the whole JSON of `task list --json` sees it. Nothing else in the CLI or the API changes.
- Board: a "Needs you" strip (gates waiting, blocked intents, tasks ready to close) with Review, Retry and Mark Done, a count on the sidebar's Board entry, New, Active and Done columns, empty-state hints, a narrow New task dialog, and `N` for New task (outside input fields and dialogs). The task list is fetched once per navigation instead of once per card. The Review and "Open Settings" links carry the token in the URL fragment, like in-app navigation.
- Monitor: v4 layout with a range switch, a Live switch, sparkline tiles, stage-coloured series, Agents, Intents, Events and Sessions cards, an intent list in the sidebar, a grouped timeline with a clear button, and empty states for an empty range and for no repos.
- Markdown editor with a VIM switch (New task description, gate reason, Extensions, the Expand wizard). The switch is off by default and kept in the browser (`localStorage` key `dtech-aidlc.vim`). Vim on: modes with a status pill, relative line numbers, `:w`, `:wq`, `:x`, `:q`, `:q!` where the page gives the editor a Save or Close. The gate reason editor has no ex commands, so no Vim command approves or rejects. Page shortcuts (`A`, `R`, `N`, `?`, Ctrl+K) never fire inside an editor. Vim off, or a bundle that fails to load, leaves a plain textarea. Checked in Chrome only; Firefox and Safari are not checked.
- Editor bundle: `/editor.min.js` (CodeMirror 6 and `@replit/codemirror-vim`, about 696 KB, pinned versions, MIT licences in `crates/web/editor/THIRD_PARTY_NOTICES.txt`) is served like `/chart.umd.min.js` and loaded only on pages that mount an editor. It mounts in a shadow root, so the CSP is unchanged. Rebuild by hand: `cd crates/web/editor && npm ci && ./build.sh`.
- Extensions: a tree with hub and repo presence marks and conflict badges, an editor card with layer tabs (`:w` saves the hub layer after validation), a resolved pane that marks hub and repo additions, and an Audit tab. Mode 1 stays read-only.
- Settings: a grouped vertical section list (Machine, Hub, Integrations) with deep links, a Workflow page with six gate tiles, a policy sentence and an unsaved-changes bar, and restyled panels.
## 2.21.0

v4 UI: stage rail and intent page (P2, P4):

- Every intent shows a six-segment stage rail (Monitor, Board cards) and a stepper in the intent header: done, current, awaiting you, blocked. The state is also in the rail's label, not only its colour.
- Runner, stage, outcome and CI states use one set of status badges.
- The intent page has an h2 title with its task, repos and AI profile; the artifacts as tabs (raw text, Copy); the runner and affected repos in a rail; and the decisions as a timeline, newest first.
- A decision card appears when the current stage waits on a human gate. It binds your decision to the revision shown and, if the artifact changed since the page loaded, records nothing and offers "Reload to review". `A` approves and `R` goes to the reason field, outside input fields. A deep link to `#decision` scrolls to the card.

## 2.20.0

v4 UI shell (P1):

- A left sidebar replaces the dark top bar: it lists the current mode's pages with badges, and each screen gets a page bar.
- Light and dark themes come from the v4 design tokens. The choice is kept in the browser (`localStorage` key `dtech-aidlc.theme`) and applied before the first paint; the CSP is unchanged.
- ⌘K / Ctrl+K, outside input fields, opens a command palette.

One machine database:

- All machine-local state is in one SQLite file, `<home>/dtech-aidlc.db` (home = `$DTECH_AIDLC_HOME`, else `~/.dtech-aidlc`), mode 0600 on Unix, WAL; a symlinked database file is refused. It holds the registry, the saved port, the settings and extensions audits, hub tasks, runner state, AI test results and the telemetry of every root, rows keyed by the root's path. The old `registry.json`, `app.json`, `settings-audit.jsonl`, `extensions-audit.jsonl`, `tasks/t-NNNN/task.json`, `intents/<id>/runner.json`, `ai-tests.json` and per-root `.dtech-aidlc/telemetry/` (`telemetry.db`, `events-*.jsonl`) are no longer read or written; no per-root `telemetry/` folder or `.gitignore` is created. `config.json`, `repos.json`, `state.json`, intent markdown, extensions, the `token`, `runs/` and `runner.lock` stay files.
- Upgrade: stop `dtech-aidlc-web` and `hub run` before upgrading. The first command imports the old files once and renames them: `<name>.migrated` (or `.migrated.<n>`), `tasks/` → `tasks.migrated/`, `runner.json` → `runner.json.migrated`, `telemetry/` → `telemetry.migrated/`. They are never deleted. Each registered root whose folder exists is imported once; an invalid hub file is reported on stderr and as a machine audit row (group `migration`) and kept. Old telemetry of a root that was never registered is not imported.
- An invalid `registry.json` or `app.json` now blocks every command, with an error naming its full path, until it is fixed; nothing is imported and the file is left untouched.
- If `tasks/` or an audit file was tracked in git, it shows as renamed after the import.
- Rows are keyed by root path: `registry remove` keeps them, and re-registering the same path shows them again. A moved hub loses its tasks and runner state in the view until a relink exists (follow-up).
- Registry add/remove, task id allocation (ids stay `t-NNNN`, highest + 1 per hub), runner updates, AI test results and audit appends each run in one SQLite `BEGIN IMMEDIATE` transaction, so the CLI and the web server no longer race on them; the registry is no longer last-write-wins.
- Backup: copy `dtech-aidlc.db` while no dtech-aidlc process runs.
- Rollback: stop every dtech-aidlc process, delete `dtech-aidlc.db*`, rename the `.migrated` files and folders back, and accept that the changes made since the upgrade are lost. Downgrading over an existing database is unsupported.
- Runner sessions get a new deny rule `Edit(/<home>/dtech-aidlc.db*)`; it replaces the `Edit` denies on `settings-audit.jsonl`, `intents/*/runner.json` and `extensions-audit.jsonl`. An agent can still reach the database through Bash; the denies stop mistakes, not a determined agent.
- If the database cannot be opened, `/api/events` and `/api/usage` answer 503 `store_unavailable` for the whole Monitor request. `DTECH_AIDLC_TELEMETRY=off` still writes no event and no usage row; reads still work.

## 2.19.0

CLI and web app parity (v3 P3b):

- New CLI commands, each calling the same core function as the board: `settings general|workflow`, `repos add|edit|delete|check`, `extensions list|show|save`, `intent run|retry`, `registry [remove <name>]`, `port [<n>|default]`, `ai profile set|delete`, `github switch <login>`, `github test [--stdin]` and `github login --device` (one-time code; Enter cancels; exit 0 signed in, 1 expired, cancelled or a gh error). Exit codes: 0 done, 1 refused, 2 bad usage. `repos add` needs `--description`, as the board does.
- `github status --json` prints the hub's GitHub view (`method`, `keychain`, `a` = the machine accounts, `b` = the PAT); the accounts moved under `a`. `ai status --json` adds `env_preview` and `warn_machine_unverified`; both text outputs add warning lines. `config model` in a hub prints each agent's resolved model.
- `status <id>` in a hub shows each frozen repo's PR and CI, read live with `gh pr list` (read-only; `pr merge` stays refused). Mode 1 `status` is unchanged and runs no `gh`.
- `/api/intents/<id>` rows in `repos` gain `pr` (`{number, url, state}`), `ci` (`none|pending|pass|fail`) and `pr_error`, read at most once a minute per repo; only `https://github.com/` URLs become links. No routes were added.
- `dtech-aidlc-web --no-run` serves the board without running queued intents (no lock, no recover, no spawn). SIGINT or SIGTERM now stops the app cleanly: every session group is killed and its run is marked `blocked` (`stopped: dtech-aidlc-web exited`). `dtech-aidlc hub run` still leaves its sessions on Ctrl-C (known gap).
- Runner sessions deny hub state paths with `Edit(path)` rules only; Claude Code rejects `Write(path)` file rules.
- Settings audit lines gain `"via": "cli"|"board"`; `actor` stays `"local"`. Every setter audits itself, so the CLI and the board record the same lines. Registry, port and token changes go to the new machine file `<home>/settings-audit.jsonl` (token rotation used to go to the active hub's file). A failed audit append no longer fails a CLI command; it prints `audit: append failed for <group>`. Hub extension audit lines gain `via`.
- A hub extension write refuses a symlinked `.dtech-aidlc`, `agents` or `templates` dir before creating anything (409 `extension_unsafe`).
- The web server closes a connection whose write stays blocked for 1 s (a client that stops reading), bounds the busy writers to 16 and reads the request head before its 503. `build.rs` embeds the site only when `pkg/` holds js, wasm and css. `-0` prints as `0` on the dashboard.
- Windows: the workspace builds and the non-unix tests run; there is no runner and no OS keychain (`no OS keychain on this platform: use the machine AI profile and GitHub method A`).
- CI fetches the site tools (Tailwind, wasm-bindgen, wasm-opt) with pinned SHA-256 sums.
- Accepted: the empty-body 400/431 answers written by the HTTP parser carry no security headers (loopback only).
- New dependency: tokio's `signal` feature adds `signal-hook-registry`.

Web app on Leptos (SSR + hydrate) and Tailwind:

- `dtech-aidlc-web` is a Leptos app rendered on the server, then hydrated in the browser; HTTP is axum on hyper. Every `/api` route keeps its methods, status codes, JSON bodies, `Allow` and `WWW-Authenticate` headers; the token, Host, Origin and body-size rules are unchanged.
- One screen per route: `/monitor`, `/settings`, `/extensions` (Mode 1), `/board`, `/board/task/<id>`, `/board/intent/<id>`, `/board/extensions` (hub). `/` opens the Monitor, or the board in a hub. A single dark top bar holds Board · Monitor · Extensions · Settings, the Repo picker and the Mode, GitHub and connection pills. Settings is a tab list (Arrow keys, Home and End); `/settings#hub-repos` opens Repos. Task cards show repo-hint chips and stage dots. Range, Auto-refresh, theme and Refresh moved into the Monitor's own toolbar; dark is the default and the theme no longer follows the OS.
- Install is two steps: `cargo leptos build --release`, then `cargo install --path crates/web --locked` (see README "Install"). `cargo install` alone gives a server whose pages are not interactive, with a build warning and a startup line `monitor: UI assets not embedded; build with cargo leptos build --release`.
- Page responses carry `Content-Security-Policy` with a fresh `'nonce-…'` and `'wasm-unsafe-eval'` added to `script-src` (no `'unsafe-inline'`, no `'unsafe-eval'`); every other response keeps the old CSP. The old `/app.js`, `/app.css`, `/hub.js` and `/ext.js` are gone (404); the client is under `/pkg/`.
- Socket-level differences (well-formed requests answer exactly as before): a stalled request head is closed after 5 s instead of a 408 JSON reply; a head that cannot be parsed gets an empty-body 400 instead of `{"error":"bad_request"}`; a head over 8 KiB gets an empty-body 431 instead of `{"error":"header_too_large"}`; responses carry a `Date` header and pages are sent chunked (no `Content-Length`); the server no longer drains unread request bytes after an error reply.

Two apps on one core:

- The workspace is `crates/core` (library), `crates/cli` and `crates/web`. The CLI and the web app each depend only on core, never on each other. The hub runner loop and session spawning moved into core.
- `dtech-aidlc-app` is gone. `dtech-aidlc-app serve` is now `dtech-aidlc-web [--port <n>] [--hub <name>]`, installed with `cargo install --path crates/web --locked`. `dtech-aidlc monitor` no longer starts a server: it prints the Monitor's data as text (`monitor [<id>] [--repo <name>] [--limit <n>] [--json]`). `--port` and `--hub` are gone from it; use `dtech-aidlc-web`.
- `token`, `github` and `ai` moved to the CLI: `dtech-aidlc token show|rotate`, `dtech-aidlc github …`, `dtech-aidlc ai …`, with the same arguments, output and exit codes. Errors start with `dtech-aidlc:`. `dtech-aidlc-app mcp` is gone; use `dtech-aidlc-mcp`, which `install` already writes to `.mcp.json`.
- New: `dtech-aidlc hub run [--hub <name>]` runs a hub's queue in a terminal, without the web app (Unix).
- One runner per hub: whichever process takes `<hub>/.dtech-aidlc/runner.lock` first runs the queue. `hub run` exits with an error when another process holds the lock. `dtech-aidlc-web` still serves the board and prints `runner: not started here: …`.
- Runner sessions deny `Bash(dtech-aidlc token:*)` in place of `Bash(dtech-aidlc-app token:*)`. Messages that named `dtech-aidlc-app` now name `dtech-aidlc` or `dtech-aidlc-web`.

## 2.18.0

P2c fixes:

- AI Test masks every secret it can see with one policy: the profile key or bearer and, under GitHub method B, `GH_TOKEN`. A value of 12 or more chars shows as `…` plus its last 4 chars, a shorter one as `****`; the longest secret is masked first and empty values are ignored. This covers the probe output, `ai-tests.json`, the HTTP body, the CLI output and every error AI Test returns. A runner session's own log is still whatever the agent prints.
- AI Test: a probe whose wait fails kills and reaps its process group, and its reader threads are joined.
- `ai-tests.json` is read, merged and written under a lock, so two concurrent tests keep both entries (per process; the CLI and serve can still race).
- Deleting an AI profile saves `config.json` first and deletes the keychain item after. A failed save keeps the key; a failed keychain delete still returns success and is audited as `<profile>.keychain: delete_failed`.
- Settings, GitHub Sign in: the login lock is never held across a `gh` call. A second Sign in while one is starting gets 409 `sign_in_running` at once, `GET /api/settings/github/login` answers at once, and a Cancel during the start ends the flow with 409 `sign_in_cancelled`.

Empty hub:

- `dtech-aidlc start` and `dtech-aidlc task new` in a hub with no repos print `dtech-aidlc: warning: this hub has no repos. Add a repo in Settings → Repos …` on stderr. stdout (also `--json`) and the exit code are unchanged. Mode 1 and MCP `start` print nothing.
- The board shows the same advice as a banner on `/board`, the task page and the New task / Add intent dialogs, with a link to Settings → Repos.
- A Design `report` that misses or breaks `## Affected repos`, and a Design approve with an unknown repo, end with `Fix the hub's repo list in Settings → Repos.`

Two-layer extensions in a hub:

- A hub resolves each stage as standard → hub layer (`<hub>/.dtech-aidlc/agents/`, `templates/`) → repo layer (the same paths inside each frozen repo, in `## Affected repos` order). Each layer adds to the one before and never replaces it. Plan and Design use the hub layer only; Build and later add the repo layers.
- The repo layer is read from the repo's base commit, recorded once per frozen repo in `state.json` `repos[i].base` when Build starts (`git merge-base HEAD origin/<default branch>` in the worktree) and never moved. A base that is not 40 hex blocks the run and never reaches git. Changes in the worktree or newer commits on origin do not change what the stage reads.
- Validation in a hub collects every error: a heading that matches a standard heading, a heading in two layers (case-insensitive, `duplicate template heading: ## <h> in <A> and <B>`), text before the first heading, an empty file, a repo file that is a symlink or over 64 KiB, or a base that cannot be read. No side wins automatically; the brief, `report` and Run fail with `extensions invalid:` and the list.
- The hub brief adds `extensions` (`revision`, `hub`, `repo`, `layers`, each agent layer with its inline `text`). Agents apply that text instead of reading `agent_extension`.
- `report` records the stage's extension revisions in `state.json` `stages.<s>.extensions` (approve keeps them). When the hub files or a base change after `report`, the ready stage is stale: `status` shows `ext_stale` and `stale: extensions changed`, the brief asks for a fresh report, a board or CLI decision with a revision gets 409 `stale_revision`, and the agent review refuses to approve.
- A hub `status` with invalid extensions now succeeds with `extension_error` and a Blocked action (it used to fail). Mode 1 is unchanged.
- Mode 1 behaves as in 2.17.0: one project layer, the same brief bytes, the same first-error messages, no new state or brief key.
- **Existing hubs:** a hub whose frozen repos already carry Mode 1 extensions that clash with the hub layer or with each other now blocks at Build start (runner `blocked` with the list) where 2.17.0 ran. Fix one side, then Retry.
- The runner checks the stage brief before every spawn (every stage): an extension error blocks before any session starts.
- Runner sessions get Edit/Write denies on the hub `.dtech-aidlc/agents/**`, `.dtech-aidlc/templates/**` and `extensions-audit.jsonl`.

Board and routes:

- `/board/extensions` (hub): Agents (7) and Templates (6) with H/R marks and a `conflict` tag, the standard / hub / repo / resolved-brief columns, live validation, Save for the hub layer (disabled while errors exist), the audit, and an Expand wizard (type, layer, target, existing content, example; Save writes the hub layer, the repo layer offers Copy suggestion).
- `/extensions` (Mode 1): the same view, read-only, over the registered projects' working copies.
- The intent page shows `ext: hub · <rev>` / `ext: repo · <rev>` per stage; a click opens the stage's resolved brief and says when it changed since the stage ran. `extension_error` is an error callout.
- `GET /api/extensions`, `GET /api/extensions/<agent|template>/<name>`, `GET /api/intents/<id>/extensions/<stage>`.
- `PUT /api/extensions/hub/<kind>/<name>` with `{content, revision, dry_run?}`: allow-listed names only, bearer + Origin + Host checks, a 64 KiB body cap (other routes keep 4 KiB), `content` at most 32 KiB, an optimistic `revision` (409 `stale_revision`), empty content deletes the file, 400 `extension_invalid` with `errors`, 409 `extension_unsafe` for a symlink. `PUT …/repo/…` is 403 `repo_layer_read_only`; any other shape is 404 or 405.
- Each hub-layer save appends `{"layer":"hub","kind","name","revision","actor":"local","at"}` to `<hub>/.dtech-aidlc/extensions-audit.jsonl` (no content).

Known ceilings:

- The hub-layer save lock is per process; a hand edit or a second process can still race, caught by the revision check and by stale marking.
- A session's Bash can still write the hub layer: it is detected (the revision changes, the ready stage goes stale, no audit line), not prevented.
- `ext_stale` resolves the layers (up to 3 git calls per frozen repo) on each status/board poll of a ready hub stage.
- A board hub-layer Save is stricter than `next`: it refuses a clash with every hub repo's `origin/<default branch>` layer.

## 2.17.0

P2b fixes:

- Runner: an intent waiting at a `human` gate stays `awaiting_approval` and `runner.json` is written once (no more queued/awaiting flapping). Moves to `awaiting_approval` and `done` never wait for a free `max_parallel` slot.
- Runner restart: `serve` stops a session left from before only when the recorded process identity (pgid, start time, first command word) still matches exactly. Runs recorded by 2.16.0 have no identity and are only marked `blocked`, never signalled.
- Runner: a panic in a tick is caught and printed (`runner: tick panicked: …`); the loop keeps going. Environment variables that are not UTF-8 are skipped instead of crashing serve.
- `task add` / Add intent is all or nothing: if queueing or linking fails, the new intent folder is removed (its `intent.started` telemetry event stays).
- `dtech-aidlc task new` text output prints `description: none` for an empty description. A `github logout` is audited as `account.logout` (the account signed out), plus `account` only when the active login changed.
- Affected repos now apply to every intent in a hub, not only task intents: the Design brief asks for the `## Affected repos` table, `report` checks it, approving Design freezes it, Build works in worktrees. A hub with no repos in `repos.json` cannot pass Design.

AI profiles (Settings, AI and `dtech-aidlc-app ai`):

- `config.json -> ai` holds profiles of kind `machine` (Claude Code's own login on this machine; the default when `ai` is missing), `apikey` (an Anthropic API key) or `endpoint` (an LLM gateway: `base_url`, `auth` `bearer` or `apikey`). Each profile may map the aliases `opus`, `sonnet`, `haiku`, `fable` to model ids and set a `default_model`. No secret is ever in `config.json`; unknown profile keys are refused.
- Session env names: key → `ANTHROPIC_API_KEY`, bearer → `ANTHROPIC_AUTH_TOKEN`, gateway → `ANTHROPIC_BASE_URL`, aliases → `ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL`, `ANTHROPIC_DEFAULT_HAIKU_MODEL`, `ANTHROPIC_DEFAULT_FABLE_MODEL`. Inherited `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN` and `GIT_CONFIG_*` still never reach a session.
- The runner spawns each stage with the active profile, built once per spawn: a profile change affects only the next spawn. A missing key, a keychain error or an invalid profile blocks the stage before any git call or spawn, naming the profile. An agent set to `inherit` gets the profile's `default_model`. `runner.json` records per stage `ai.<stage> = {profile, model, model_source, at}`; the intent page shows `AI profile <p> · model <m> (<source>)`.
- AI Test sends one tiny request per mapped model (Bedrock-style ids allowed) through the same env the runner uses, and reports `ok`, `no_permission`, `model_not_found` or `error` with the latency. Results go to `.dtech-aidlc/ai-tests.json` (no secret). It is the only AI network call; saving never calls out.
- Board: Settings, AI (profiles, Add/Edit with the alias table, write-only key field, Test, Delete, masked env preview, a warning when the machine login is not verified) and Settings, Agents (read-only, with the Resolved model). New routes: `GET|PUT /api/settings/ai`, `POST /api/settings/ai/test`, `GET /api/settings/agents`.
- CLI: `dtech-aidlc-app ai status [--json]`, `ai use <p>`, `ai set-key <p>` (one line from stdin), `ai remove-key <p>`, `ai test <p> [--json]` (exit 1 when a probe fails). Every change is one `ai` audit line, never with a key.

GitHub:

- Method B: a fine-grained PAT stored in the OS keychain (`config.json -> github.method`, `A` by default). Under B every hub `gh` call and every session gets `GH_TOKEN`, an empty `GH_CONFIG_DIR` (no fallback to the machine login) and a process-only git credential helper through `GIT_CONFIG_COUNT` (git 2.31 or later); the token is in no file. Check access under B with no token is 409 `no_token`; a stage is blocked with `GitHub method B: no token set; …`.
- Settings, GitHub: an A/B switch; for B a token field with Test (pasted token, not stored), Save, Replace, Remove, the login, the expiry (`Expiry: unknown (GitHub sent no expiry)` when GitHub sends none) and a warning at 7 days or less, plus the permission checklist (Contents RW, Pull requests RW, Metadata R, Checks R, Actions R; not verified by API). New route `POST /api/settings/github/test`; `GET /api/settings/github` now returns `{method, keychain, a, b}`.
- CLI: `dtech-aidlc-app github method <A|B>`, `github set-token` (stdin), `github remove-token`; audited as `method` and `token`.
- Method A Sign in on the board: device code flow (`gh auth login --web`), one at a time, with the code, the link, Cancel and a 15-minute timeout; the account change is audited once. Routes `GET|POST|DELETE /api/settings/github/login`. If serve crashes mid-flow, gh runs until the code expires.

Keychain and limits:

- Secrets live only in the OS keychain: macOS `/usr/bin/security` (secret on stdin), Linux `secret-tool` from libsecret-tools with a running Secret Service. With neither, only the `machine` profile and method A work (keychain routes answer 503 `keychain_unavailable`).
- `hub_id` (16 hex characters) is added to `config.json` the first time a secret is stored; keychain items are named after it. Copying a hub folder copies the id, so the copy shares its keychain items.
- `DTECH_AIDLC_FAKE_KEYCHAIN=<dir>` stores secrets as plain files for tests and dev builds only; release builds ignore it. The board shows `keychain: fake (test)` when it is active.
- Security limits: agents run with Bash and can read `ANTHROPIC_*` and `GH_TOKEN` from their own env, and same-user processes can read a session's env and the keychain items. Use a key made only for the hub and a fine-grained PAT limited to the hub repos.

## 2.16.0

- Runner (hubs, Unix only): `dtech-aidlc-app serve` on a hub now also runs intents by spawning `claude -p` sessions. It prints a second startup line, `runner: <n> queued, max_parallel <m>`, then checks the queue every second. Each managed intent has `<hub>/.dtech-aidlc/intents/<id>/runner.json` with a state: `queued`, `running`, `awaiting_approval`, `blocked` or `done`. Queued intents start first come first served, at most `max_parallel` at a time; a session past `stage_timeout` has its process group killed and is `blocked`. One spawn per run: a session that exits without moving the stage is `blocked` with the reason and a log tail (`runs/<stage>-<n>.log`), and only Retry spawns it again. After a restart, `queued`, `awaiting_approval` and `blocked` stay as they were; a `running` entry whose process is gone becomes `blocked`. On other platforms serve prints `runner: not supported on this platform`.
- Cost note: new task intents (`dtech-aidlc start --task` and the board's Add intent) are queued when they are created, so a running `serve` on the hub starts a `claude -p` session for them straight away, and every session uses tokens. Plain intents and intents from 2.15.0 run only after you press **Run**.
- Board: the intent page gets a Runner panel (state, stage, PID, elapsed time, retries, reason, log tail). **Retry** shows only when the run is `blocked`, **Run** only when the intent is not managed and not done or closed, and the Approval panel is hidden while a session runs. New endpoints `POST /api/intents/<id>/retry` and `POST /api/intents/<id>/run` take `{}` and the same bearer, `Origin` and `Host` checks as every write. `GET /api/intents/<id>` adds `runner` (null when not managed) and always has `repos`; task detail rows add `runner`.
- Gates under the runner: Plan..Test with policy `delegated` are decided by the session's own agent review; a `human` stage, Deploy and Maintain wait as `awaiting_approval` for a person on the board or CLI, then the next tick queues the next stage.
- Affected repos (hub task intents only: intents started under a task): the Design brief asks for an `## Affected repos` table (Repo, Why, Deploy order) and `report` checks it against the hub `repos.json`. Approving Design freezes the set into the intent state with branch `aidlc/<id>`. The board shows "Affected repos: chosen at Design" until then, and a table with branch, PR "—" and CI "—" after. A Build session that needs a different set writes `repos-change.md` and is `blocked` with the `dtech-aidlc back <id> design` command to run. A task intent whose Design was skipped is `blocked` at Build with "no affected repos frozen". Plain `start` intents in a hub keep 2.15.0 behaviour.
- Worktrees: from Build on, each frozen repo gets a git worktree at `<hub>/.dtech-aidlc/worktrees/<id>/<repo>` on branch `aidlc/<id>`, from the repo's `path` clone or a hub clone at `<hub>/.dtech-aidlc/repos/<name>/`. Only folders under `worktrees/<id>/` are ever removed; branches and your own checkout are never touched. Build's review revision covers every worktree.
- Check access: Settings, Repos gets an Access column and a **Check access** button (`POST /api/settings/repos/check` with `{"name"}`). It asks `gh repo view` for your permission: `push`, `read-only` or `not-found`, and fills an unset default branch. A `gh` failure answers 502 `gh_failed` with gh's first error line and writes nothing. Each change is audited. The unchecked value is now spelled `not-checked` (was "not checked") in the API, the board and `dtech-aidlc repos`.
- GitHub settings: Settings, GitHub lists the machine `gh` accounts with Switch and Sign out (`GET`/`PUT /api/settings/github` with `{"switch": "<login>"}` or `{"logout": "<login>"}`). New CLI: `dtech-aidlc-app github status [--json] [--hub <name>]`, `github login [--hub <name>]` (runs `gh auth login --web` in your terminal) and `github logout [--user <login>] [--hub <name>]`. Each account change on a hub appends one `github`/`account` line to the settings audit; token values never reach the API, the audit or the output. All `gh` calls go through one allowlist (`repo view`, `auth status|switch|logout|login`, `api user`); the hub never merges a PR. Switch needs gh 2.40 or later.
- Environment: `DTECH_AIDLC_CLAUDE` (the `claude` binary; else the hub `config.json` `claude_bin`, else `claude` on `PATH`), `DTECH_AIDLC_GH` (the `gh` binary, else `gh`), `DTECH_AIDLC_GITHUB_URL` (clone URL prefix, default `https://github.com/`) and `DTECH_AIDLC_ROOT` (set by the runner for each session; the CLI uses it as the project root).
- Session limits: a session gets only an allowlisted env (`PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`, `SSH_AUTH_SOCK`, `GH_CONFIG_DIR`, `DTECH_AIDLC_HOME`, `DTECH_AIDLC_TELEMETRY`, plus `DTECH_AIDLC_ROOT`); `ANTHROPIC_API_KEY`, `CLAUDE_CODE_*`, `GH_TOKEN` and `GITHUB_TOKEN` are dropped, so log in with `claude` once before you start serve. Its settings deny the gate commands, `decide`, the token, `gh pr merge` and edits to the hub files that decide gates. Deny rules stop mistakes, not a determined agent.
- Fixed: `dtech-aidlc task new` and `task list` print task-shaped text (no unrelated line, no trailing junk line); `--json` was already right.
- Fixed: a gate command on an intent that does not exist records no telemetry event, so Monitor no longer shows a ghost intent.

## 2.15.0

- Hubs: `dtech-aidlc init --hub <dir> [--name "<n>"]` creates `<dir>/.dtech-aidlc/config.json` with `name`, `description`, the default `gates` (plan..test `delegated`, deploy and maintain `human`), `max_parallel: 1` and `stage_timeout: "30m"`, and registers the folder once in `~/.dtech-aidlc/registry.json` with `"kind": "hub"`. A second run changes nothing. Registry entries without `kind` stay repos and are written back byte-identical; a path already registered as a repo cannot become a hub.
- Tasks (hubs only): `dtech-aidlc task new "<title>" [--description "…"] [--hints a,b]`, `task list`, `task show <id>`, `task done <id>`. Ids are `t-0001`, `t-0002`, … A task is `New`, becomes `Active` when its first intent starts, and is `Done` only when you say so (`task done` or the board's Confirm). When every intent is done or closed and at least one is done, the task carries `suggest_done: true` and the board asks "Mark Done?". Outside a hub the task commands fail with `not a hub`.
- `dtech-aidlc start "<idea>" --task <id> [--hints a,b]` starts an intent under a task: its state gets `task`, `repo_hints` (the task's hints unless `--hints` overrides them) and `repos: []`. A `start` without `--task` writes the same state as 2.14.0.
- Hub `repos.json` uses `{name, github, path?, default_branch?, description}`. Old `{name, url}` entries with a GitHub URL read as `github: owner/repo`; a non-GitHub `url` is an error in a hub. `dtech-aidlc repos` in a hub lists the hub shape. Saving a repo with a `path` checks locally (no process, no network) that the folder is a main clone whose `origin` is that GitHub repo. Mode 1 `repos.json` and `dtech-aidlc repos` output are unchanged.
- Gate policy: a hub's `gates` say per stage whether a `human` or the loop's agent review (`delegated`) decides. The policy is snapshotted into the intent state when a stage opens, so a later change never alters a stage that has started. On a `human` stage, `dtech-aidlc review … approve|reject` fails with "needs a human decision (gate policy human)" and the loop stops there; the board refuses decisions on `delegated` stages. The CLI may decide either. Mode 1 has no `gates` and behaves as before.
- `dtech-aidlc approve|reject <id> <stage> … --revision <r>` binds the decision to the reviewed artifact: it is accepted only if `<r>` equals the reported revision and the artifact on disk now, else it fails with no change. Without `--revision` the 2.14.0 checks apply. Human gate history entries gain `decision`, `actor: "local"`, `revision` and `reason`; approved stage entries gain `revision`. The `--json` output of `approve` and `reject` gains one key, `revision`; the text output is unchanged. A reject note over 2000 characters is refused.
- `dtech-aidlc-app serve` and `dtech-aidlc monitor` take `--hub <registry name>`. With exactly one hub registered (or `--hub`), serve runs in hub mode and prints the board link `http://127.0.0.1:<port>/board#token=…`; with two or more hubs and no `--hub`, it runs in repo mode and prints `monitor: several hubs registered (…); start with --hub <name> to open a board`. The hub is chosen at startup: a hub registered while serve runs needs a restart.
- Board (hub mode): `/board` (New / Active / Done columns, New task with repo-hint chips, Mark Done?), `/board/task/<id>` (intents with a Repos column, usage summed from `/api/usage`, Add intent with the task's hints) and `/board/intent/<id>` (six stages with artifact, policy, status and revision, Stages and Telemetry tabs, the audit timeline, and an Approval panel with Approve and Reject on a ready `human` stage). The board posts the revision it showed to `POST /api/intents/<id>/gate`, which calls the same gate function as the CLI; a changed artifact gives "The artifact changed since this page loaded". The top nav gets a Board link, and the hub name shows in the nav, the tab title and the Repo selector. Monitor intent rows of the hub link to their board page.
- Hub settings at `/settings`: General (name, description), Repos (add, edit, delete; access shows "not checked") and Workflow (gates, `max_parallel`, `stage_timeout`; the last two are only stored for now). Every hub settings write, and a token rotate while a hub is active, appends one line per changed key to `<hub>/.dtech-aidlc/settings-audit.jsonl`; the token value is never written. New endpoints: `GET /api/app`, `/api/tasks*`, `/api/intents/<id>[/artifacts/<stage>|/gate]` and `GET`/`PUT /api/settings/{general,repos,workflow}`. They answer 404 in repo mode. POST, like PUT, needs the bearer token, the exact `Origin`, `Content-Type: application/json` and at most 4 KiB.
- Behaviour change: an invalid `.dtech-aidlc/config.json` now blocks every transition that keeps an intent open, before anything is written, in hubs and in Mode 1. In 2.14.0, `approve`, `skip` and agent-review `approve` already failed on it, but only after writing the state, and the other verbs ignored it. The new failures are `start`, `report`, `reject`, `back`, agent-review `reject` and `plan-accept`. `close`, and the approve that finishes the last stage, still work. Fix `config.json` to continue.

## 2.14.0

- Machine-wide registry: `dtech-aidlc install` now also writes the absolute repo path and a name to `~/.dtech-aidlc/registry.json` (`{"roots":[{"path","name"}]}`). This is a new write outside the repo. Re-run `dtech-aidlc install` in each existing repo to register it; a second run writes nothing. An invalid `registry.json` is an error and is never overwritten (install fails before it touches the repo), and install fails when no home dir can be resolved (neither `HOME`/`USERPROFILE` nor `DTECH_AIDLC_HOME`).
- `DTECH_AIDLC_HOME=<absolute path>` replaces `~/.dtech-aidlc` for the CLI, the app and the tests. A relative value is an error.
- `dtech-aidlc-app serve` shows every registered repo in one dashboard and re-reads the registry on each request. A registered repo whose folder is gone is listed as `missing` and skipped. An invalid `registry.json` or `app.json` stops `serve` at startup with an error naming the file. Started inside an unregistered repo, it prints one hint to run `dtech-aidlc install` there.
- Fixed token in `~/.dtech-aidlc/token` (32 hex characters, file mode `0600`, home dir `0700` on Unix). `dtech-aidlc-app token show` prints it (creating it once); `dtech-aidlc-app token rotate` replaces it. A rotate takes effect at once, with no restart. The startup link is `http://127.0.0.1:<port>/monitor#token=<token>`.
- Fixed port: `--port <n>`, else `~/.dtech-aidlc/app.json` `{"port": n}`, else 7420. A busy port is an error that names the port and suggests `--port`; there is no random-port fallback any more.
- `dtech-aidlc monitor [--port <n>]` is now an alias of `dtech-aidlc-app serve`: same registry, token and port. The single-repo mode and its per-run random token are removed.
- Dashboard: a top nav (Monitor, Settings) replaces the sidebar, a Repo filter ("All repos" or one repo) sits in the top bar, and the intents and events tables show a Repo column under "All repos". `/api/events` and `/api/usage` take `root=<name>`, every row carries `repo`, and responses add `skipped`.
- `/settings` page and endpoints: `GET`/`PUT /api/settings/access` (masked token, save the port, rotate after re-entering the current token) and `GET`/`PUT /api/settings/registry` (list roots with status, remove a missing root). PUT needs the bearer token, an exact `Origin`, `Content-Type: application/json` and a body of at most 4 KiB. Other methods get 405 with `Allow`.

## 2.13.0

- New binary `dtech-aidlc-app` with two commands: `dtech-aidlc-app mcp [--project <dir>]` (the stdio MCP server, same output as `dtech-aidlc-mcp`) and `dtech-aidlc-app serve [--port <n>]` (the read-only dashboard, same as `dtech-aidlc monitor`).
- `dtech-aidlc-mcp` is deprecated. It stays through 2.13.x as a binary of `crates/cli`, and `dtech-aidlc install` still writes it into `.mcp.json`. The release that removes it must first switch `install` to `dtech-aidlc-app` with `["mcp","--project","."]`.
- New install commands: `cargo install --path crates/cli --locked` (installs `dtech-aidlc` and `dtech-aidlc-mcp`) and `cargo install --path crates/app --locked` (installs `dtech-aidlc-app`). `cargo install --path .` no longer works.
- The markdown prompts, commands and templates moved from `core/` to `assets/`, and the Rust code moved into the Cargo workspace `crates/{core,app,cli}`.

## 2.12.0

- Build must be complete before Test in `/dtech-aidlc-loop`: `review <id> build approve` is refused unless the current `plan.md` revision has a `plan-accept`. A `plan.md` changed after acceptance loses it at `report` and must be plan-accepted again. The loop manager may revise and re-accept the plan as a Build repair.
- The `plan.md` template follows the AI-native SDLC playbook: a `From:` line, and headings Steps · Files touched · Risks · Proof (`Test approach` is now `Proof`). `report` checks the new headings, so a Build plan written from the old template must be rewritten. The builder states risks, writes a self-contained plan, and updates `plan.md` in the same commit as a deviation. Run `dtech-aidlc install` to refresh installed files.

## 2.11.0

- `/dtech-aidlc-loop` accepts a new idea as well as an intent id: when `dtech-aidlc status <arg>` reports no intent, it runs `start` with the argument as title and loops the new intent from Plan. Run `dtech-aidlc install` to refresh installed commands.

## 2.10.0

- The loop coordinator agent is renamed from `dtech-aidlc-doer` to `dtech-aidlc-loop-manager` (new prompt file). Run `dtech-aidlc install` to refresh installed agents.

## 2.9.0

- `/dtech-aidlc-loop` delegates to `dtech-aidlc-doer`, which diagnoses recoverable current-stage work problems, states a fix, and retries (at most 2 repairs per stage). Unrecoverable failures, Deploy/Maintain and the Test boundary still stop the loop. This is not Claude Code `/loop` and has no interval or schedule.

## 2.8.0

- New `/dtech-aidlc-loop <id>` coordinates intent stages through Test with delegated agent review and approval, including Build plan acceptance. Reviewer identity and independence are not authenticated.
- Agent decisions record revision-bound review evidence separately from human decisions; the loop stops on rejected, missing or stale evidence and does not start Deploy or Maintain.

## 2.7.0

- `dtech-aidlc install` creates `.dtech-aidlc/config.json` as an empty object when missing and preserves an existing config.
- Configure collaborative repository dependencies in `.dtech-aidlc/repos.json`; `dtech-aidlc repos` validates and lists the configured repositories without cloning them.

## 2.6.0

- New `/dtech-aidlc-expand` command provides read-only guidance for setting up and checking optional project-specific extensions. Run `dtech-aidlc install` after upgrading to install or refresh the command.

## 2.5.0

- Projects can add Markdown knowledge extensions for each agent and optional stage-template sections without changing the standard AIDLC workflow. Extensions are project-root scoped, validated, and documented with an opt-in designer mockup example.

## 2.4.1

- README, runbook and the 2.0.0 changelog entry no longer link to the external SDLC PDF. README has a new License section and footer.
- New `LICENSE` file (MIT); `Cargo.toml` has `license = "MIT"`.
- New logo `.github/logo-fancy.svg`, used in the README and the monitor sidebar.

## 2.4.0

- The monitor header has a `Dark: on` / `Dark: off` button. The page follows the OS until you press it. The choice is not saved (the page keeps no storage), so a reload follows the OS again.
- New logo: a Rust crab walking the six stages of the loop (`.github/logo.svg`). The monitor sidebar shows it inline; the CSP still loads no images.
- README: logo, and a "Watch the loop live" section with dark and light screenshots of the monitor.

## 2.3.0

- The monitor page has a new look: sidebar of intents, four tiles (Sessions, Agent time, Tokens, Errors) with sparklines and % change, a stacked area chart (Agent time or Tokens, by agent or stage), dark by default and light with the OS setting.
- New range picker 7d, 30d (default), 90d, All. It filters tiles, chart, sidebar counts and the tables in the browser.
- New route `GET /chart.umd.min.js` serves the vendored Chart.js 4.6.2 from the binary. CSP is unchanged; no CDN, no new crate. The binary grows by about 207 KB.
- The page now asks for `limit=5000` events and says `latest 5000 only` when it gets that many. The Events table shows the newest 1000 rows.
- The Session token usage table has an `Outcome` badge and a search box.

## 2.2.2

- Fix: telemetry writes take the write lock first (`BEGIN IMMEDIATE`) and the database uses WAL mode. Two processes writing at once no longer lose an event, and a held lock no longer makes a stage command wait past the busy timeout. WAL adds `telemetry.db-wal` and `telemetry.db-shm` beside the database; the folder's `.gitignore` already covers them.

## 2.2.1

- `usage_turns.ts` is now the transcript time of the turn (the earliest row time of the turn), not the time the collector ran. A rerun on an unchanged transcript leaves every row the same.
- A row with no usable transcript time stores `NULL`. The collector never uses its own clock.
- Sessions in `dtech-aidlc usage` keep their order after a rerun.
- Rows written by 2.2.0 keep their run-time `ts` until their session is collected again. No schema change.

## 2.2.0

- Telemetry now lives in SQLite: `.dtech-aidlc/telemetry/telemetry.db` (git-ignored). `record`, `/api/events` and the monitor read and write the database. No new `events-*.jsonl` line is written.
- Old `events-*.jsonl` files are imported once into the database on the first open and left in place, untouched. The import has no file cap. Use `/api/events` or the `sqlite3` tool instead of grep on JSONL.
- Usage per intent. The Stop and SessionEnd hook finds intent ids in the transcript (slash commands, dtech-aidlc MCP and CLI calls) and splits usage per turn. Turns with no id go to the last named intent, else `(unattributed)`; turns naming two or more intents go to `(shared)`. The monitor Intents table shows Input, Output, Cache read and Cache write.
- Subagent transcripts (`<session>/subagents/agent-*.jsonl`) are now counted per intent. This reverses the 2.0.8 limit. The Session token usage card still shows the main transcript only. Old sessions are not backfilled.
- New command `dtech-aidlc usage <id> [--json]` and new route `GET /api/usage[?trace=<id>]`.
- Unknown counts stay unknown (`null`, `unknown` in text and monitor); a `*` marks an intent that adds only the known turns.
- Upgrade `dtech-aidlc` and `dtech-aidlc-mcp` together: an old binary still writes JSONL, and the new one does not read it after the import. Building needs a C compiler (bundled SQLite via `rusqlite` 0.32.1).

## 2.1.0

- Each stage command now ends with a question (AskUserQuestion): Approve, Reject, Go back, Skip or close. Claude runs the gate with the new `dtech-aidlc decide <id> <approve|reject|back|skip|close|plan-accept> [<stage>] [--note "..."]` only after you answer. `decide` is not in the deny list, and `install` adds no allow rule, so the Claude Code permission prompt stays on. A regulated team can put `Bash(dtech-aidlc decide:*)` in managed `ask` or `deny`. Deploy asks a second question ("Accept the release?").
- New gate `dtech-aidlc back <id> <stage> --note "..."` goes back to an earlier stage. A later stage that has an artifact is marked `stale` (also after `reject`). `next` lists the stale files, `status` shows `stale` in the note column, and `report` clears the mark.
- The build command asks about `plan.md` (Accept, Change, Go back to design). Accept is recorded as `plan-accept` in `history` and as telemetry event `plan.accepted`. New event `gate.back`. Field `via` now has the value `ask`.
- The deny list grows from 4 to 5 rules (`back`). Rerun `dtech-aidlc install` to get it. The generated `.claude/commands/` also need `dtech-aidlc install`.
- Known limit: after a go back, the monitor page still shows the later stage (`reject` already did this).

## 2.0.9

Review fixes for 2.0.8. Rerun `cargo install`, then `dtech-aidlc install` in each project.

- The collector hook command is now `dtech-aidlc telemetry collect-session --hook || true`. A Stop hook that exits 2 keeps the turn going, and 2.0.6 and older exit 2 on the unknown `--hook` option, so a stale binary on PATH blocked every turn. `dtech-aidlc install` upgrades the exact 2.0.8 command in place. The repo's own `.claude/settings.json` uses the new command.
- `dtech-aidlc install` stops with an error, and does not change the file, when `hooks` is not an object or `hooks.Stop`/`hooks.SessionEnd` is not an array. 2.0.8 replaced such values and could drop the user's own hooks. Any existing command that contains `collect-session` and `--hook` (an absolute path, a hand-written entry) counts as the collector, so install adds no second one.
- Install adds removed collector entries back on every run; `DTECH_AIDLC_TELEMETRY=off` is the lasting off switch. Docs now say so.
- `collect-session` marks coverage incomplete (`unsupported_transcript`) when a row of an unknown type (not `assistant`, `user`, `system` or `progress`) carries `message.usage`, so such a row cannot pass as complete.
- `dtech-aidlc monitor`: the Events, Errors and Error rate tiles and the Agents table count workflow operations only, not `session.usage` snapshots. A bad `ts` or a non-string `session_id` no longer breaks the Session token usage card.

## 2.0.8

- `dtech-aidlc telemetry collect-session` now reads real Claude Code transcripts. Before, any row type other than `user`, `system`, `progress` or `assistant` (for example `attachment` or `api-request`) set `usage_status` to `partial` with `unsupported_transcript` and all four token counts to `null`. Every real session failed this way. Now only `assistant` rows count and all other rows are skipped. Checked on 20 real transcripts: input, output, cache read and cache creation totals match an independent count.
- `dtech-aidlc install` now adds the collector as a `Stop` and a `SessionEnd` hook in the project `.claude/settings.json` (`dtech-aidlc telemetry collect-session --hook`, timeout 5). Existing hooks, permissions, status line and other settings stay; a rerun adds no duplicate. `DTECH_AIDLC_TELEMETRY=off` turns collection off. Subagent transcripts (`<session>/subagents/*.jsonl`) are still not counted. Rerun `cargo install`, then `dtech-aidlc install` in each project.
- `dtech-aidlc monitor` has a Session token usage card: one row per session with its newest `session.usage` snapshot (updated time, checkpoint, status, responses, input, output, cache read, cache write). A `null` count shows as `unknown`; a `partial` or `unavailable` row shows its reason as an error row. The card stays hidden when there are no session events. The event search also matches `session_id`.

## 2.0.7

- New command `dtech-aidlc telemetry collect-session [--json | --hook]`. It reads a Claude Code hook envelope (`hook_event_name` `Stop` or `SessionEnd`, `session_id`, `cwd`, `transcript_path`) on stdin, sums the session's input, output, cache read and cache creation tokens from the main transcript, and appends one `session.usage` snapshot event to `.dtech-aidlc/telemetry/`. Counts are deduplicated per response id; `null` means unknown, `0` means zero; `usage_status` and `usage_reason` say why a count is missing. Snapshots replace each other: use the newest, never sum them. `--hook` prints nothing and always exits 0. The transcript must be a regular file under `$CLAUDE_CONFIG_DIR/projects/` (or `~/.claude/projects/`) named `<session_id>.jsonl`; stdin is capped at 64 KiB and transcript lines at 4 MiB. `DTECH_AIDLC_TELEMETRY=off` stops all transcript reads.
- The monitor API filters by session: `GET /api/events?session=<id>`, ANDed with `trace=`. Session ids allow 1–128 ASCII letters, digits, `_` and `-`.
- Telemetry writes now refuse a symlinked daily events file or `.gitignore`, not only a symlinked folder.
- Known issue, fixed in 2.0.8: on real transcripts every count comes back `null` (`unsupported_transcript`). Install does not add the hooks; see the runbook to add them by hand.

## 2.0.6

- `dtech-aidlc monitor` has a new look: a sticky header with a primary Refresh button, card sections, larger summary tiles, table headers with row hover and tinted error rows, blue stage bars, and labelled filter fields. New light and dark palettes; all measured text is 4.5:1 or more. Only `index.html`, `tailwind.css` and the generated `app.css` change; `app.js`, the CSP, the token check and telemetry are unchanged. Rerun `cargo install` to pick it up.

## 2.0.5

- `dtech-aidlc monitor`: the Intents table no longer cuts off the Errors column. The tables sit in a wrapping row and stack when an intent id is long. The page markup now uses Tailwind CSS utility classes. `app.css` is generated from `rust-cli/monitor/assets/tailwind.css` with the Tailwind CLI 4.3.5 and committed, so `cargo install` still needs no Node. The look, the CSP, the token check and the telemetry are unchanged. The asset guard test now allows only the exact Tailwind banner at the start of `app.css`. Rerun `cargo install` to pick it up.

## 2.0.4

- Default agent models changed: `dtech-aidlc-planner` sonnet → opus, `dtech-aidlc-builder` opus → sonnet. Designer stays opus; tester, releaser and operator stay sonnet. Models set with `dtech-aidlc config model` still win. Rerun `cargo install` and `dtech-aidlc install` to pick it up.

## 2.0.3

- `dtech-aidlc monitor` page redesign. New: summary tiles (events, errors, error rate), an Intents table with a six-block stage bar and marked errors, a per-intent timeline grouped by `span_id` with gaps, an agent-by-model table, and filters (outcome, event, agent, text). Times show in local time in one format, with the UTC offset in the header. The Origin column is gone (the text filter still matches it). Auto-refresh has a pause checkbox. Read-only, 127.0.0.1 only, token and CSP unchanged; no new telemetry fields. Rerun `cargo install` to pick it up.

## 2.0.2

- New human gate: `dtech-aidlc close <id> --reason "…"` ends an intent at any stage. `state.json` gets a `closed` entry (reason, stage, by, origin, time), `stage` becomes `closed`, and the intent takes no more gates. Stage statuses and artifacts stay. `next` without an id skips closed intents. Telemetry event: `intent.closed`. CLI only; `install` adds a fifth deny rule, `Bash(dtech-aidlc close:*)`. Rerun `dtech-aidlc install` to pick it up.

## 2.0.1

- `spec.md` has a new required section, `## Diagrams`: Mermaid use case and sequence diagrams, plus class / ER / state when the design changes them, or "none" and why. `report <id> design` fails while it is empty. Existing specs must add it. The designer agent draws the diagrams to match the Design section. Rerun `cargo install` and `dtech-aidlc install` to pick it up.

## 2.0.0

Rewrite around the AI-native SDLC loop. Not compatible with 1.x projects.

- Six stages: plan → design → build → test → deploy → maintain. Each has one slash command (`/dtech-aidlc-<stage>`), one subagent (`dtech-aidlc-planner`, `-designer`, `-builder`, `-tester`, `-releaser`, `-operator`) and one artifact (`intent.md`, `spec.md`, `plan.md`, `test-report.md`, `review.md`, `maintain.md`).
- State moves to `.dtech-aidlc/`. One flat folder per intent, at most seven files.
- Removed: scope, depth, AI gate mode, work units, ID registry, regression sweep, prerequisites, knowledge store, onboarding, the DeepSeek harness. Skip a stage with `dtech-aidlc skip <id> <stage> --reason`.
- Gates (`approve`, `reject`, `skip`) are CLI only. `install` adds Bash deny rules so the agent cannot run them by mistake; each gate records whether it ran inside a Claude Code session.
- Model per agent: `dtech-aidlc config model <agent> <model>` writes `.dtech-aidlc/config.json` and the installed subagent's `model:` frontmatter.
- MCP tools: `start`, `status`, `next`, `report`.
- Telemetry is written by the core for CLI and MCP: trace = intent, span = stage, ids and timings only.
- All 1.x tests and goldens replaced by a new suite.

## 1.3.2

- Bundle the delegation policy and result contract with both Claude Code and DeepSeek harness skills. Conductors are instructed to consult them before delegation, validate handoffs, and retain integration and workflow authority. Existing projects receive the files on `dtech-aidlc harness refresh`; CLI/MCP does not mechanically validate delegate results.
- Remove the standalone delegation documents from `docs/`; the harness bundles are the maintained copies.

## 1.3.1

- The Claude Code skill now prefers the `dtech-aidlc-mcp` tools when the session has them, so those calls appear in `dtech-aidlc monitor`. `status`, `queue` and `report` always go through MCP. `next` goes through MCP only when the project declares no environment prerequisites, because checks never run over MCP. Starting an intent and every other command stay on the CLI. The skill also covers redacted paths in MCP results, MCP error codes, and keeps delegates off the `next` and `report` tools. Projects show the skill as behind the engine; run `dtech-aidlc harness refresh`. The new skill hash is appended to `core/data/projection-history.json`.
- Golden snapshots changed only for the version, the projected Claude skill and its hash. The pinned `Cargo.lock` hash in `tests/mcp_packaging.rs` follows the version bump.

## 1.3.0

- Added the `dtech-aidlc-mcp` binary, a local stdio MCP server with the tools `status`, `queue`, `next` and `report` over the same library behaviour as the CLI, which is unchanged. The server, telemetry and monitor are local optional capabilities; the CLI works without them. The minimum Rust version is 1.100. Approver names are self-asserted by the host. The README MCP section is no longer labelled proposed: CI passed on Windows, macOS and Linux, and a live Claude Code `tools/call` succeeded. Not verified: DeepSeek Harness, and host launch of the `.exe` on Windows.
- MCP telemetry is on by default and MCP-only; start the server with `--telemetry off` to record nothing. Events go to `.aidlc/telemetry/` with retention of 5 MiB per file, 7 days and 50 MiB in total. Dropped events are disclosed on stderr, not recorded or counted. The CLI writes no telemetry. Telemetry is not audit. The intent id is made from the first words of the intent text you typed; do not put names or secrets in intent text. The managed `.gitignore` gains a `/telemetry/` line.
- Added `dtech-aidlc monitor`: a read-only dashboard of the MCP telemetry, bound to 127.0.0.1 only, with a per-run token in the URL fragment printed on stderr. Ctrl+C stops it. It adds a `monitor` line to help, completion and validation output.
- Added `dtech-aidlc monitor --port <n>` to listen on a fixed port on 127.0.0.1 (1 to 65535) instead of a free one; a port that is in use or not permitted is refused with exit 1 and never replaced, the token is still new on every run, and `--port` also appears in help, completion and validation output.
- The shell and PowerShell installers now install, upgrade and uninstall both binaries, `dtech-aidlc` and `dtech-aidlc-mcp`. `cargo install --path . --locked` installs both.
- `deps add` now takes the `.aidlc` state lock, so concurrent `deps add` runs no longer lose edges.
- Fixed flaky tests (prerequisite timeout, artifact verification, projection backups) and added characterisation tests for the MCP server follow-ups.
- Golden snapshots changed only for the version, the `monitor` help, completion and validation lines, and the `/telemetry/` ignore line.

## 1.2.2

- Harden Claude Code Workflow guidance against JavaScript prompt-quoting parse errors: load the workflow-authoring skill, use ordinary quoted strings for prompts containing Markdown backticks, and correct parse failures before retrying. Added regression checks and recognized the updated skill projection hash.

## 1.2.1

- Fixed Windows prerequisite commands containing quoted paths or arguments: pass the configured check to `cmd.exe` without Rust's C-runtime argument escaping, preserving `cmd`'s native parsing. Unix shell invocation is unchanged. A Windows-only regression test checks a quoted path containing spaces and `&`, plus a quoted executable path.
- Added `orchestrate revisit --confirm --unit <id> --approved-by <owner>` to record a human owner's confirmation of a closed AI-orchestrator owner decision. Queue, complete and doctor views now distinguish pending from confirmed decisions; confirmation emits `unit.decision-confirmed`.
- `orchestrate next --mode` on an active intent now errors if the requested mode differs from its fixed mode; omit `--mode` to resume.
- A work-unit claim now checks stage preflight prerequisites before handing out the unit. A failing prerequisite keeps the unit unclaimed, reports a warning, and does not stop other in-flight work.
- Claude and DeepSeek instructions now explain explicit-depth approvers, AI mode, project-root-relative artifact paths and the required `failures` array in regression evidence. The knowledge-record template now uses `origin: intent`, matching intent-closure validation; AI open-item tags must begin each list item. Onboarding docs describe methodology materialization under `.aidlc/engine/methodology/`.

## 1.2.0

Parallel work units: up to `unitWorkers` work units (default 3) can be in flight at once. Intents that never claim behave exactly as in 1.1.0.

- New configuration key `unitWorkers` (positive integer, default 3) in `.aidlc/config.json`, validated by `orchestrate next`, `config` and `doctor` like `autoParkThreshold`.
- `orchestrate next --claim` claims one more ready work unit while others are in flight and prints its ordinary directive. A claim only takes a unit whose dependencies are done and that is not in flight. Claims are kept in the new optional `workUnits.claims` list (`[{unit, stage, claimedAt}]`); the current unit stays in `currentStage`/`currentUnit`. With nothing in flight, `--claim` selects like plain `next`. When no unit can be claimed it prints `{"claimed": false, "reason": "workers-busy" | "no-ready-unit", "parallel": …, "hint": …, "warnings"?: …}` and exits 0. It writes only revisits it made, as a stall does.
- `orchestrate next --unit <id>` prints the directive of a unit in flight again, keeping its selection time. Plain `orchestrate next` never claims. While claims exist it resumes the current unit, or promotes the oldest claim when the current unit has left the pool.
- `orchestrate report --unit` and `orchestrate park --unit` accept any unit in flight. `--unit` is required on a report or park while any claimed unit is in flight. A claimed unit's stage preflight checks run before it is handed out; a failing check leaves the unit unclaimed and returns the usual `claimed: false` result with a warning instead of stopping the whole intent. During a parallel run (the new `workUnits.parallelSince`, set at the first claim and removed once nothing is in flight), a unit reported complete or skipped on `red-tests` stays in flight on `build-and-verify`, and plain `next` resumes the current unit instead of re-selecting. A unit leaves the pool when its last step is reported, when it is reported blocked, when it is parked, or when it can no longer run. Parking a claimed unit counts its attempt. `--claim` makes the automatic and drain revisits that plain `next` makes, and without a current unit it first promotes the oldest claim.
- Freshness: a unit's `regression.json` must be written after both the step's selection and the ledger's new `lastSatisfiedAt`, the last time any unit became satisfied during a parallel run. `lastSatisfiedAt` is only stamped during a parallel run, so an intent that never claims gets no new key and no new check. With several, every unit is verified on a tree that holds every finished unit's code.
- Unit directives and `orchestrate queue` carry a `parallel` view (`workers`, `inFlight`, `free`; directives add `claim`), and unit report outputs add `parallel.continues` (the step the unit stays in flight on, or null). `stage.selected` audit rows of a claimed unit carry `claim: true`.
- Claude Code skill: a new Parallel work units section. It claims up to the free workers, runs one `Workflow` agent per unit in its own worktree, and integrates and verifies the units one at a time in the main tree, committing each finished unit on the intent branch only with the owner's consent. It falls back to one unit at a time when `Workflow`, worktrees or commits are not available. The DeepSeek skill runs one unit at a time.

## 1.1.0

Unit-level scheduling of Develop: work units run in dependency order, blocked units are parked while the others continue, failing tests are attributed to their owning unit, design rework is scoped to the named units, and the release-candidate gate moves to a final regression sweep. The crate version is unchanged.

- Develop's repeating stages (`red-tests`, `build-and-verify`) are scheduled per work unit. An intent whose `work-units.json` lists units gets a work-unit ledger, the new optional `workUnits` key of its `state.json` (`schemaVersion: 1`); the top-level `version` stays 2. The next unit is the first one in `work-units.json` order whose `dependsOn` units are done (`green`, `verified` or `done`), so dependencies, not array order, decide the order. Unit statuses are `pending`, `red`, `blocked`, `green`, `verified`, `done` and `parked`.
- The 1.0.0 keys are kept as mirrors that a 1.0.0 binary can still drive: `stages[s].units`, the status of the repeating stage rows and `state.units`. `red-tests` is complete once every unit finished red; `build-and-verify` stays in progress until the release sweep passes.
- The release-candidate gate moved from the last unit's `build-and-verify` to a final release sweep: a `build-and-verify` directive without `currentUnit`, selected once every unit is done, with `stage.phaseGate: true` and a `sweep` object. `--approval` on a per-unit step is refused, and the sweep cannot be skipped. A 1.0.0 binary sees the last unit as unfinished until the sweep passes, so it stops at its own release-candidate gate.
- In-flight 1.0.0 intents migrate on the first `orchestrate next`, `orchestrate report` or `intent rework`: steps and statuses come from the stage rows, results a 1.0.0 rework reset are kept as `priorResults` (information only), and entries such as the one-unit placeholder `"_"` are left in place and listed in `migration.ignoredKeys`. Only `workUnits` is added, so removing it is a rollback. One `units.migrated` audit row is written; older rows are untouched. An intent whose 1.0.0 design rework is still open migrates when `implementation-design` is reported complete.
- `orchestrate report --unit ID` names the work unit being reported; it must be the current unit, and that unit must still be able to run the current step: a report on a parked, finished or waiting unit, or on a step that is not the unit's next one (for example after a 1.0.0 `orchestrate next` moved only `currentUnit`), is refused with "No current stage; run orchestrate next first" and the reason. Unit reports carry `"unit"` in the stage row, the `stage.reported` and `stage.selected` audit rows and the report output, and keep per-unit attempts and a blocked streak. Directives of a unit step gain `unit` and `queue` objects, and `stage.rework` is per unit (`unit`, `attempt`, `blockedStreak`, `autoParkThreshold`).
- `work-units.json` is loaded strictly when the ledger is built. A missing, unreadable or invalid file is an error that starts with "Develop cannot select a work unit:"; there is no one-unit placeholder any more, and the old "runs as one implicit work unit" warning is gone. `{"status": "not-applicable", "reason": ...}` and fast depth still run Develop as one implicit unit. `intent rework` is accepted when the file cannot be loaded, even when nothing is blocked. After the ledger exists, edits to `work-units.json` or `ids.json` are reported as drift and not applied.
- `work-units.json` units may list owned tests in `"tests": ["TS-01", ...]`; reporting `implementation-design` refuses ids that are not `TS-` identifiers or not registered in `ids.json`.
- `status` shows a `units` summary (counts by status and one row per unit with its next step), as a read-only preview with `"migration": "pending"` before the ledger is stored. `intent list` rows of ledger intents gain `workUnits`. `doctor` accepts any repeating stage as current once the stages before Develop's repeat span are finished (red-tests of one unit and build-and-verify of another interleave), fails on a `work-units.json` that cannot be loaded, and warns about drift and about placeholder entries.
- Fix: a design rework requested after `implementation-design` was itself reported blocked is consumed when that stage is selected again; previously the pending request survived and made Develop fall back to one implicit unit. The directive's `stage.rework` then carries the request (`requestedAt`, `fromStage`, `detail`).
- `intent rework [--unit ID]... --detail TEXT` on a ledger intent records the request in the ledger (`workUnits.rework`, with each unit's `inputFingerprint`) and keeps `state.units` and every unit entry. With `--unit` (repeated or comma-separated, `U-01` and `WU-01` name the same unit) one of the named units must be blocked or parked, or the last release sweep report must be blocked (a red sweep or a rejected release gate); without `--unit` any blocked or parked unit, a blocked sweep or the 1.0.0 condition is enough. A second request while one is pending is refused, `implementation-design` cannot be reported `skipped` while one is pending (only `complete` reconciles it), and `--unit` on an intent without a ledger is refused. The output, `state.designRework` and the `design.rework.requested` audit row carry `units`. The `implementation-design` directive's `stage.rework` carries `units` and an `instruction` to change only the named units' rows and sections.
- When `implementation-design` is reported complete after a ledger rework, the units are reconciled by fingerprint (the unit's `work-units.json` row, its `## <id>` section of `work-units.md` without `Status:` items, and the cited registry entries): only the named units, units whose fingerprint changed, and their direct dependants that had a finished or blocked step are reset to `pending` (history kept, a `reopened` row with `by: "rework"`). A changed unit's open park is closed; a reset dependant keeps its park and resumes as `pending`. New ids are added as `pending`, missing ids are kept as `removed`, and every other unit keeps its status with no report appended, so finished units are not replayed with skip reports. `units.reconciled` lists `kept`, `reset`, `added`, `removed` and `changed`. A green sweep goes back to pending when anything was reset, added or removed.
- New `intent split ID --into ID... --detail TEXT` replaces a work unit that is not finished with at least two units through `implementation-design` (audit `intent.split.requested`, output `splitRequested`). `--into` may keep `ID`; new ids must not name another unit, removed ones included. At the `implementation-design` complete report every `--into` id must be listed in `work-units.json` and `ID` must be gone unless it is in `--into`, otherwise the report is refused with nothing written. The `--into` units are reset or added, a dropped `ID` is kept as `removed` with `splitInto`, and the other units are kept.
- A ledger that an older dtech-aidlc changed afterwards is re-synced by the next `orchestrate next`, `report`, `park`, `revisit`, `intent rework` or `intent split` (and shown re-synced by the read-only `queue`, `status` and `doctor`). A stage entry reported after `workUnits.syncedAt` re-derives that unit's step; a 1.0.0 `intent rework` (its `designReworkPending` marker, or a newer `reworkRequestedAt`/`reworkResetAt`) becomes a ledger rework with no named units and, when 1.0.0 already completed `implementation-design`, is reconciled by fingerprint at once instead of resetting every unit; a release-candidate gate that 1.0.0 approved on the projected gate unit is accepted as the sweep (`sweep.via: "1.0.0-gate"`, every unit `done`). Audit `units.resynced` (`units`, `legacyRework`, `legacyGate`), plus `units.reconciled` when a redesign was reconciled.
- New `orchestrate park [--unit ID] --kind dep-unit|foreign-regression|owner-decision|design-defect [--blocked-by ID]... --detail TEXT` sets a blocked work unit aside with a structured reason; `orchestrate next` then continues with the next ready unit. `--unit` defaults to the current unit. `dep-unit` names the units it waits for; `foreign-regression` names failing `TS-` tests (resolved to their owning units through `work-units.json` `tests` and `ids.json` traces) or units; `owner-decision` and `design-defect` may name decision ids such as `CFG-17`. A park is refused when a blocker depends on the parked unit (an inverted dependency), when every blocker is already done, when it would close a wait cycle with other parks, while a design rework is pending, and before Develop reaches its work units. An environment problem stays `orchestrate report --result blocked --needs NAME`; it holds only that unit: while the named check fails, `orchestrate next` runs the next ready unit instead (a `Work unit ... is held` warning, and a `prerequisite.checked` audit row with `unit`), and holds the unit with exit code 3 only when no other unit can run. A park appends a `blocked` report with `"parked": {kind, blockedBy, auto}` and audits `unit.parked`; parking right after a blocked report does not count a second attempt.
- New `orchestrate queue` (read-only) lists ready, waiting, blocked, parked and done units, the sweep status, owner decisions, drift and `priorResults` (`{unit, stage, result, at}` rows recovered by the migration); before a 1.0.0 state migrates it shows a preview marked `"migration": "pending"`.
- New `orchestrate revisit [--unit ID]... [--detail TEXT] [--approved-by NAME]` returns parked units to the queue. Without `--unit` only `dep-unit` and `foreign-regression` parks whose blockers are done come back. An `owner-decision` park needs `--detail` (the decision), and the decider is recorded by the gates' mode rule: in a human-mode intent `--approved-by` (else the git or OS user), in an AI-mode intent always "AI Orchestrator" (another `--approved-by` is refused); an "AI Orchestrator" decision is listed as unconfirmed; a `design-defect` park is cleared only by `intent rework`. Each revisit audits `unit.revisited`.
- `orchestrate next` revisits parked units on its own: a `dep-unit` or `foreign-regression` park comes back as soon as every unit it waits for is done (`blocker-done`), and, when nothing else is ready, once per progress event even if its blockers are not done yet (`drain`). The revisited unit resumes at its blocked step, and `stage.rework.revisit` / `unit.revisit` describe the park it came from. When no unit can run, `orchestrate next` exits with code 3 and prints `{"blocked": true, "reason": "queue-stalled", "parked": [...], "waiting": [...], "hint": ...}`; revisits made by that call are saved, otherwise nothing is written.
- `orchestrate revisit --confirm --unit <id> --approved-by <owner>` records a human owner's confirmation of a closed AI-orchestrator owner decision. `queue`, the complete payload and `doctor` distinguish pending from confirmed decisions; `unit.decision-confirmed` is audited.
- `orchestrate next --mode` on an active intent now errors if the requested mode differs from the intent's fixed mode; omit `--mode` to resume.
- Claude and DeepSeek harness instructions now explain explicit-depth approvers, AI-mode setup, project-root-relative artifact paths and the required `failures` array in regression evidence. The knowledge-record template uses `origin: intent`, matching intent-closure validation; AI open-item tags must begin each list item. Onboarding docs describe methodology materialization under `.aidlc/engine/methodology/`.
- Auto-park: the third consecutive `--result blocked` report of the same unit and step (without `--needs`) also parks the unit as `owner-decision` with `auto: true`; the report output gains `"parked": {"kind": "owner-decision", "auto": true, "count": 3, ...}`. The number is `autoParkThreshold` in `.aidlc/config.json` (a positive integer, default 3); `orchestrate next`, `config agents` and `doctor` reject other values (`config scope` and `config mode` do not validate it, as for `unitSplitThreshold`), and `orchestrate report` falls back to 3. Reports with `--needs` never count.
- `intent rework` is also accepted when a work unit is parked; the reconcile at `implementation-design` complete closes the open parks of the units it resets as changed (`revisitReason: "rework"`).
- The fallback error for an unknown `orchestrate` action reads "Use orchestrate next, report, park, queue or revisit".
- Attributed regression: `--result complete` on a work unit's `build-and-verify` (ledger intents) needs a `regression.json` beside the unit's regression report (`.aidlc/intents/<id>/develop/build-and-verify/<WU>/regression.json`, named by the directive's new `verification` object). It records the run (`schemaVersion: 1`, `unit`, `scope: full|affected`, `commands`, optional `summary`, and `failures` with `test`, `suite`, `ts`, `owner`, `baseline`). The file must be a regular file written after the step was selected; an invalid, stale or missing file refuses the report and writes nothing. Selecting the step that is already current again keeps its selection time.
- Each failure is attributed to an owning work unit: the explicit `owner` (which must own the test's TS ids when the work units declare them), else the owner of the TS id given in `ts` or read from the test name (`ts27a_…` gives `TS-27`), else the reporter when no work unit declares any tests. Failures owned by the reporter or by an already finished unit refuse `complete`, with the list. Failures owned by an unfinished unit are deferred and failures without an owner are recorded as unowned; neither blocks the unit. Both go to the new `workUnits.deferredRegressions` record (open/resolved, first/last seen, reporters), and declared baseline failures go to `workUnits.baselineTests`. A `full` run resolves the open items it no longer lists, and a full run without failures outside the baseline upgrades every `green` unit to `verified`. Each accepted run audits `regression.attributed`, and the report output gains a `regression` object.
- The release sweep needs a fresh full `regression.json` with `"unit": "sweep"` in `.aidlc/intents/<id>/develop/build-and-verify/`, no failure outside the baseline, and no baseline failure that an earlier unit run did not declare; a parked unit (its status, or a park record still open) refuses the gate with its own error. A `regression.json` whose `summary.failed` is above 0 while `failures` is empty is refused, for a unit run and the sweep. The sweep directive's `sweep` object shows the path, open and unowned deferred failures, units reopened earlier, declared baseline tests, the deferred-regressions record and owner decisions before approval. A blocked sweep report that brings a fresh `regression.json` reopens each owning unit (`red`, its `build-and-verify` step cleared, a `reopened` row, audit `unit.reopened`), so `orchestrate next` runs those units again before the sweep; unowned failures keep the sweep `red` and are listed in the next sweep's `stage.rework` with a hint. A stale file on a blocked sweep is ignored with a warning.
- The approved sweep's report output and `gate.decided` audit row gain `ownerDecisions`, `deferredRegressions` and `sweepRun` (`commands`, `baselineFailures`); the `complete` payload of a ledger intent gains `units`, `ownerDecisions` and `deferredRegressions`. `doctor` warns about deferred failures whose owning unit has not started and about unowned failures that will block the sweep. Open deferred failures of a unit that a design rework removes become unowned.

- `doctor` gains early warnings on intents with work units (the stored ledger, or the preview of the one the next command would build): a dependency that may be inverted (a unit already has finished work while a unit it depends on has none), a unit listed before one of its dependencies, registered `TS-` tests that no work unit owns, no declared test ownership at all, more work units than `unitSplitThreshold` with suggested waves (dependency levels, at most the threshold per wave), each parked unit with its kind, time and reason, a park that waits on a unit that depends on or waits for the parked unit, owner decisions recorded by the AI orchestrator that await confirmation, and a ledger that an older dtech-aidlc changed and the next orchestrate command will re-sync, and the `priorResults` a 1.0.0 whole-intent rework reset before the migration (information only; those steps run again).
- The `red-tests` directive of the first unit keeps its split-threshold warning and adds "Suggested waves of at most N units: 1) ...; 2) ...". The `unit` object of a unit directive gains `commands` with the `orchestrate report --unit`, `orchestrate park --unit` and `orchestrate queue` lines for that unit.
- Methodology: `phases/develop.md` describes work-unit scheduling (dependency order, the blocked kinds and `orchestrate park`, auto-park, the stalled hold, attributed regression with `regression.json`, the final sweep that carries the release-candidate gate, and scoped rework and split). `builder-verifier` writes `regression.json` and parks units instead of repeating a block; `implementation-planner` and the work-units template list each unit's owned `tests`, keep `dependsOn` honest instead of inverting it to reorder work, and change only the named units on a scoped rework; the test-strategy template gains a work unit to test mapping that `work-units.json` mirrors. The methodology README and contracts mention parks, attribution, the sweep and `intent rework --unit`.
- Harness skills (Claude Code and DeepSeek Harness) explain `--unit` on reports, `regression.json`, `orchestrate park`, `queue` and `revisit`, auto-parks, the `queue-stalled` hold (exit status 3), owner decisions (never revisited without the owner in human mode; recorded as unconfirmed in AI mode), `intent rework --unit` and `intent split`, and the final sweep. Projects projected by 1.0.0 show the skill as behind the engine; run `dtech-aidlc harness refresh`. The 1.0.0 hashes of the changed skill and methodology files are added to `core/data/projection-history.json`.

## 1.0.0

- The `dtech-aidlc` CLI is a native Rust executable installed with `cargo install --path . --locked --bin dtech-aidlc`. Every command (onboard/init, orchestrate next/report, status, scope, intent, config, harness, knowledge, ids, repos, deps, doctor, completion) runs natively, and the graph, methodology, harness projections and scaffold are embedded in the binary.
- The Node.js CLI (`core/tools/`), the npm package (`package.json`, `package-lock.json`), the Node test suite (`tests/*.mjs`, `scripts/lint.mjs`) and the Node installers (`scripts/install.sh`, `scripts/install.ps1`) are removed; Node is no longer needed to build, test or run dtech-aidlc. Upgrade and uninstall with `cargo install --force` and `cargo uninstall dtech-aidlc`, and delete an old Node installation by hand (see the README). Parity with earlier releases is guarded by golden snapshots under `tests/golden/`, recorded from the Node CLI with 0.7.2-equivalent behaviour; the methodology lint and repository checks are Rust tests in `tests/repo_content.rs`.
- Without `DTECH_AIDLC_HOME`, the embedded methodology is written to `.aidlc/engine/` (git-ignored, refreshed when the binary changes), and directive paths point there.
- Commands that write state now check that `.aidlc/audit.jsonl` can be written before changing anything.
- Known differences from Node: harness files always come from the embedded copies; some symlinked or dangling state paths are refused where Node writes through them; a prerequisite without a check command reports a readable error. Parity was verified on Windows only.

## 0.7.2

- Develop uses test-alongside vertical slices, with test-first focused on behavior where risk justifies it; rework guidance emphasizes local recovery and stopping repeated retries.

## 0.7.1

- `dtech-aidlc intent rework --detail "<reason>"` returns a blocked Develop stage to `implementation-design`. It resets downstream Develop stage and work-unit completion, preserves earlier lifecycle gates, and records the owner-provided reason in workflow state and the audit log.
- Platform-portable path and filesystem assertions in the test suite.

## 0.7.0

Changes from the backup-restore pilot review.

- The directive now returns `contractsFile` (the skills already told agents to read it, but it was never returned), a `template` path on each artifact that has one, `suggestedBranch` (`feature/<intentId>`), and `gateMode`.
- `implementation-design` produces two data outputs listed in the directive's `artifacts`: `work-units.json` and `ids.json`. Reporting the stage fails when either is missing or invalid: unit ids must be `WU-NN` (legacy `U-NN` is still read), unique, with `dependsOn` naming known units and no cycles. Previously a missing `work-units.json` quietly ran Develop as one implicit unit. Graph schema is 1.5.0, with a `data` output kind and a `template` key on outputs.
- ID registry: `ids.json` registers `FN-`, `IF-`, `TS-`, `WU-` and `CFG-` identifiers. `orchestrate report` refuses a Develop or Launch stage whose Markdown cites an identifier that is not registered, or an `AC-`/`US-` identifier that Analyze did not define. New `dtech-aidlc ids check [--stage ID]` lists them, plus registered functions no green verification report cites.
- Named prerequisites: `dtech-aidlc config prerequisite set NAME --check CMD [--hint TEXT] [--applies-to STAGE|PHASE]...`, `remove`, `check`. `orchestrate report --result blocked --needs NAME` records the blocker; `orchestrate next` re-runs its check and, while it fails, returns `blocked: true` with the `needs` list and exits with status 3 instead of re-selecting the stage. `--applies-to` makes a check a preflight before matching stages. The owner can override with `orchestrate next --force-resume --detail TEXT`, which is audited. `doctor` reports each prerequisite.
- AI-mode gates count deferrals: `gate-recommendation.md` needs an `## Open items` section whose items are tagged `[written-approval]` or `[follow-up]`, or `- None`. Any `[written-approval]` item, an untagged item, or a missing section refuses the AI approval. `gate.decided` records the counts.
- `dtech-aidlc config gate-mode GATE human|default` pins a gate to human approval inside AI-mode intents. A gate can never be pinned to AI approval.
- The `PROJECT.md` scaffold gains Commands, Environment prerequisites, and Known baseline failures sections. The directive warns while `PROJECT.md` is still the unedited scaffold, and in Develop when those sections are empty.
- Repeating Develop directives carry `context.baseline` (one baseline file per intent), and the first `red-tests` directive warns when the plan has more work units than `unitSplitThreshold` (default 6).
- Skills: one dynamic workflow per stage directive in AI mode (was one per phase); delegates are briefed with the directive JSON and the phase, agent, contracts and template files rather than a summary; writers cite registered identifiers and never mint them; environment check on the first turn of any stage that runs code; red first for fixes; depth proposal recommends `standard` for pilots and splitting unrelated work.
- Agents: `builder-verifier` checks the environment first, records the baseline once per intent, writes compiling stubs in compiled languages (a compile error is not red evidence), formats new tests before the red run, and applies red first to rework. `implementation-planner` mints and registers identifiers and recommends splitting oversized intents.

## 0.6.4

- The CLI starts again: 0.6.3 removed `model:` from agent Markdown while graph validation still required it, so every command failed with "agent ... id, phase, or model disagrees with Markdown". `phase-graph.json` is now the only source of an agent's model alias, and agent Markdown that declares `model:` is rejected.
- `red-tests` and `build-and-verify` now run once per work unit for every unit in `work-units.json`, in order. Previously only the first unit ran and the intent was reported complete without the rest.
- The release-candidate gate is presented once, on the last work unit's `build-and-verify`. Earlier units report without `--approval`, and their directives carry `stage.phaseGate: false`; passing `--approval` on them is refused.

## 0.6.3

- Agent Markdown files no longer carry a `model:` field; the directive's `stage.model` is the model preference for delegation. (This release fails graph validation on every command; use 0.6.4.)

## 0.6.2

- Claude stage delegation treats the directive's configured model preference as authoritative over methodology agent-file recommendations and verifies the requested model is passed to the Agent tool.

## 0.6.1

- Claude harness delegates stages using the configured model preference when available, and uses dynamic workflows for each lifecycle phase included in AI mode while preserving stage ordering, artifact ownership, and approval gates.

## 0.6.0

- Human gates and material unknowns are presented with direct AskUserQuestion calls: the question names the gate, criteria, and artifacts; options state consequences with the recommendation first and marked `(Recommended)`; `Other` free text is treated as the decision. Skipping a question is never approval.
- Intents run in an orchestration mode: `human` (default, the owner approves every phase gate) or `ai` (the AI orchestrator researches each gate, records a `gate-recommendation.md`, and approves as `"AI Orchestrator"`). Set the project default with `dtech-aidlc config mode ai|human`; override per intent with `orchestrate next --mode`. Directives carry `mode` and `orchestrationMode`; `intent list` and `status` show the mode; the `gate.decided` audit row and `state.gates` record `mode` alongside the approver. The CLI rejects human approver names in AI mode, rejects `"AI Orchestrator"` in human mode, and refuses AI gate approval without a non-empty `gate-recommendation.md`.

## 0.5.0

- Analyze produces user stories; Develop produces a test strategy and work units; Analyze and Ideate produce quality requirements and a threat model.
- Intents can run at depth `full`, `standard`, or `fast`. Choose with `orchestrate next --depth` or `intent depth`.
- `red-tests` and `build-and-verify` repeat per work unit when `work-units.json` is present.
- Optional `.aidlc/config.json` `roles` restrict gate approvers; `intent assign` records an assignee. Identity is self-asserted.
- `repos add` and `repos remove` edit `aidlc.deps.json` when it exists; `repos pull` prints a note on stderr when runtime-only entries are dropped; a stale `.aidlc/deps.lock` is recovered; `repos` and `config agents` write audit rows.
- `npm run lint` syntax-checks `.mjs` files under `core/tools`, `scripts` and `tests`.
- On an existing project that has been scanned, `context-and-risk` cannot be reported complete until `.aidlc/knowledge/_codebase-map.md` exists.
- `install.ps1` matches `install.sh`: layout `lib\dtech-aidlc`, `-Upgrade`, `-Uninstall`, `DTECH_AIDLC_PREFIX` / `DTECH_AIDLC_SOURCE`, `.cmd` and Git Bash launchers.

## 0.4.0

- `install.sh` adds `--upgrade` (replace in place, repair a partial installation, roll back on failure) and `--uninstall`. A plain re-install fails with one line that names all three installed paths. The launcher resolves symbolic links and fails with one line (`installation is incomplete`) when the library is missing. Files that are not dtech-aidlc files are never replaced or removed.
- A project that uses only the DeepSeek harness no longer gets `stage.model` and `stage.modelSource` in `orchestrate next` or a `model` in `scope NAME`; `config agents` shows source `unsupported`, and `config agents set` is refused (claude harness only). Harness manifests declare `modelAliases`.
- `repos pull` follows the remote's default branch for a dependency registered without `--ref`, instead of whichever branch was fetched first.
- `npm run lint` checks that the methodology README's scope lists, agent roster, phase sections and gate ids agree with the graph. The README now has an Archived section and gate ids, and its approval-record fields match the CLI's audit row.
- The root README describes onboarding, project knowledge, what to commit, harnesses, upgrade and uninstall, and environment variables.

## 0.3.0

- Existing documentation is registered by reference in `aidlc.knowledge.json`; BRD files are no longer copied into `.aidlc/shared/brd`, and the `brd` key is removed from `onboard` output and the project profile. Existing copies are left in place and may be deleted.
- `onboard` adds `--docs`, `--no-detect` and `--rescan`; it creates `aidlc.knowledge.json` only when it registers at least one document.
- `init` is an alias of `onboard`; it scans the project, writes `.aidlc/shared/`, and creates a root `aidlc.knowledge.json` when documentation is detected or supplied with `--docs`.
- The project profile is schema version 2, marked generated, and supports the `unknown` project kind. Folders such as `vendor`, `target`, `out`, `obj` and `venv` are excluded from source evidence, and `.kt` files are reported as Kotlin.
- `orchestrate next` directives add `context.profile.kind`, `context.sourceChanges` and `context.codebaseMap`, with warnings for missing or changed registered sources. `doctor` adds a `Knowledge sources:` check.
- The methodology adds the one-time codebase map at `.aidlc/knowledge/_codebase-map.md` and brownfield guidance for Analyze, Ideate and Develop.
- `build-and-verify` requires a fourth output, `regression-report`; intents that have not completed that stage must write it.
- A new project must choose `--harness` on its first `init` or `onboard`; existing projects can add a harness with `harness add`, and `config scope` shows or changes the default scope for new intents.
- Decisions are written once in the decision record; the architecture design only lists them.
- State migrates by itself; run `dtech-aidlc harness refresh` for the skill files and `dtech-aidlc onboard` for PROJECT.md, the manifest and the profile.

## 0.2.0

- State version 2: `.aidlc/state.json` is a pointer and each intent has its own state file. Intents run one after another, with `intent list`, `pause`, `resume` and `abandon`.
- A phase gate cannot be passed without a recorded approval that names the approver, and a stage cannot be reported complete until every file it produces exists at the path the directive lists.
- Project knowledge: `PROJECT.md`, `aidlc.knowledge.json`, the knowledge house `.aidlc/knowledge/` with one record per closed intent, the `knowledge` commands, and a `context` object in the `orchestrate next` directive.
- Harness manifests are JSON data files and projected skill files carry a `.projection.json` stamp. `harness status`, `harness refresh` and `harness add` are new, and `doctor` checks the projection.
- The methodology is no longer copied into projects; the CLI reads it from the installation (see `DTECH_AIDLC_HOME`).
- `--intent-file` and standard input supply the intent text.

## 0.1.3

- Unknown options, options without a value, and unexpected extra arguments now make a command fail before anything is written; the error lists the allowed options.
- `dtech-aidlc --version` prints only the version line.

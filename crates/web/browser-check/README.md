# Browser checks

| Script | Covers | Runs in CI |
|---|---|---|
| `check.mjs` | paged Events table, version badge, auto-compact threshold in Settings | yes, job `site` |
| `intent.mjs` | the intent page: every decision and its request, refresh, links, keys | yes, job `site` |
| `monitor-remove.mjs` | removing finished intents on Monitor | yes, job `site` |
| `logo.mjs` | the logo on every hub page | yes, job `site` |
| `suggest.mjs` | the title suggestion in Add intent | yes, job `site` |
| `task-delete.mjs` | deleting a task with its worktrees | yes, job `site` |
| `board-table.mjs` | the Board's task table | yes, job `site` |
| `assistant.mjs` | the Assistant: chat, confirm, dismiss, memory, resources, all by keyboard | yes, job `site` |
| `chat-states.mjs` | every state of the approved screens of Chat box view | yes, job `site` |
| `terminal.mjs` | every state of the approved screens of Terminal view, a reload, F6, and where the token is | yes, job `site` |
| `no-update.mjs` | a release build looks for no other version, and ignores what an update of a branch build left | yes, job `no-update` of `release-assets.yml` |
| `old-version.mjs` | an older version on the data of this one, and the upgrade by hand | no, it needs the older programs |
| `images.mjs` | images in a message and in a task description, their limits, and models that do not see them | yes, job `site` |
| `profiles.mjs` | the level, the parameters, the image marks and the Test of an AI profile | yes, job `site` |
| `mockup.mjs` | the closed frame of a mockup, attacked | yes, job `site` |
| `artifacts.mjs` | the images of a stage, and its file: edit, resets, refused saves, by keyboard | yes, job `site` |
| `layout.mjs` | every page and dialog: size, repeats, contrast, sideways scroll, keyboard | yes, job `site` |

Build once, then run any of them:

```sh
cargo leptos build --release        # builds the site (wasm) that the binary embeds
touch crates/web/build.rs && cargo build   # rebuild the debug binaries so they embed that site
cd crates/web/browser-check
npm install
node <script>.mjs <screenshot-dir>  # exits 1 if a check fails
```

They need Node 22.12 or newer (`puppeteer-core` 26 asks for it), Chrome (`CHROME`, default `/usr/bin/google-chrome`) and `python3`, which seeds rows that only a
session writes. `BIN_DIR` overrides `target/debug`.

Each prints `ok <AC> <what>` or `FAIL <AC> <what>` per check, ends with `<n> ok, <m> failed`, and runs at
1440x900 and 375x812. They share `fixture.mjs`: a throwaway hub with two git repos, a fake keychain, a fake `gh` and a
fake `claude`, served with `--no-run`. The fake `claude` logs each call and ends as `claude.mode` says (`title`,
`slow`, `junk`, `hang`, `test`, `fail`), so no real model, account or key is used. The fixture unsets `CLAUDECODE`, `CLAUDE_CONFIG_DIR`,
`DTECH_AIDLC_INTENT` and `DTECH_AIDLC_ROOT`, so an agent can run the scripts too. Telemetry stays on, because
Monitor's rows come from events.

The fake `gh` and `claude` are in a deep folder, so the path of each has at least 150 characters on every OS: the Tools
rows in Settings must hold a long path. That length is not in `TMPDIR`, because Chrome does not start with a long one.
Both answer `--version` as the real tools do.

A script error on a page fails its check. The FAIL line has the stack, the places of panics, the page, the time, the
check printed before it and the version of Chrome. The token is cut out. After a trap of the wasm, which says only
"unreachable", `panic at <file>:<line>:<column>` names the place in the Rust code; "no panic" means that the trap is not
a Rust panic. The page writes only the place to the console, never the message of a panic.

`clear(page, id)` empties a Markdown editor. It selects all with Meta on a Mac and Control elsewhere, as CodeMirror
does, and throws if text is left. Use it instead of pressing Ctrl+A, which only moves the cursor on a Mac.

## Imitating macOS on Linux

CI runs these scripts on macOS. To look for a failure there without a Mac, copy the scripts to a folder outside the
repo, set `BIN_DIR` to the absolute path of `target/debug`, and change the copy of `Hub`'s page setup in `fixture.mjs`:

| Difference | How |
|---|---|
| Keys | before the page loads, make `navigator.platform` answer `MacIntel` (`evaluateOnNewDocument`) |
| Long temp paths | `TMPDIR` in a folder of 57 characters, at most 65. From 70 on Chrome says "Socket path too long" |
| Wider text | `letter-spacing: .3px` on everything, with `page.setBypassCSP(true)`. Use it for the sizes in `layout.mjs` only |

The copy needs `tests/` and `assets/` three folders above it (links are enough), and `node_modules` beside it. This does not cover the real
fonts, scrollbars and timing of macOS: only the CI job proves those.

## check.mjs: the Events table and the badge

`#app-version` equals `v<dtech-aidlc --version>` (in the open drawer on a phone). On the Telemetry tab the intent with
120 events shows 50 rows, "Page 1 of 3", Previous disabled; Next gives page 2 from its top, then the last page with 20
rows and Next disabled; Previous goes back. The intent with 12 events has no pager.

## intent.mjs: the intent page

It reads the requests the page sends, so it proves what a decision really does:

- Approve and `A` at a Deploy and a Build gate, over a risk, Reject and `R`, both ways back, a report that changed on
  disk, "Reload to review", a new revision while a reason is being written, no revision, and a paused gate.
- The refresh while CI runs: text and revision change together, a report that cannot be read, a reason pauses it. The
  page asks for 30 s; the script shortens that to 1 s. `REAL_WAIT=1` keeps the real wait. It also waits up to a minute
  for the hub to ask GitHub again.
- A run that ends while another tab is open, the place in its log when it stops, uncommitted files, the header, every link with a hash, the keyboard,
  questions, the extension error, the follow-up intent, diffs, reports, screenshots after a restart without the
  worktrees, the description limit, and the Commit, PR or close dialog.

Lines that end in `(canned answer)` use an answer the hub does not give by itself.

## monitor-remove.mjs, logo.mjs, suggest.mjs, task-delete.mjs, board-table.mjs

- `monitor-remove.mjs`: "Select to remove", picking on two pages, the confirmation (worktrees, ignored files, what is kept, focus),
  Cancel and Escape, two intents and one, Live refresh and reload, a refusal, an edit that `git status`
  hides (`skip-worktree`, `assume-unchanged`), a folder that cannot be
  deleted and the second try, a request without an answer (the script aborts it, so it never reaches the
  hub) and the next intent after it, and the page of a removed intent. It must not run as root: root can
  delete from a read-only folder.
- `logo.mjs`: every hub page in dark and light, on desktop and in the open drawer.
- `suggest.mjs`: no call without a click, one call per click, the four reasons to use the task text
  instead, and a late answer. One case waits the real 30 s limit.
- `task-delete.mjs`: both confirmations and what they name, Cancel, Escape and "Keep the task", work and
  intents that appear between the steps, a folder that cannot be deleted and the second try, losses that
  cannot be listed, a base clone inside a worktree, no answer, and the whole deletion by keyboard. No
  session runs under `--no-run`, so the "session was stopped" note comes from a canned answer, and its
  lines say `(canned answer)`; the real stop is tested in `crates/core`. It must not run as root.
- `board-table.mjs`: 57 tasks in the table: the switch, rows and links, back to the same filters and page,
  every page, combined filters, no match, Clear filters, and labels, widths and the keyboard.

## assistant.mjs: the Assistant page

In the hub's terminal the fake `claude` is `fake-claude.py`, an interactive program. It runs the real hook of the hub,
connects to its real socket as the chat mod does, writes a transcript and uses the real tool server. So the hub, the
launcher, the socket and the page are the real ones. What the real Claude Code does is tested in `tests/claude_contract.rs`.
The shell of that terminal reads a made-up `HOME`, so its prompt is `sam@hub-host`.

- `hub.live({ chat, skip })` opens a terminal and starts a session, or opens `chat` again. `hub.noTerminal()` ends it, and
  `hub.types(text)` types into it.
- `hub.chatHas(name, yes)` changes the fake: `trust` and `warns` ask something before the session starts, `nomod` starts
  without the chat mod, `silent` never confirms a message, and `stuck` has a command that Stop cannot end.
- `chatMayEnd(false)` holds a reply open, to look at the page while it is written.

The script sends, confirms, dismisses and clears by keyboard only, reloads, and shows a gate request, the end of the
session and a machine without a GPU. The host name in the pictures is made up.

`assistant-ui.mjs` runs after that on the same hub, at both sizes, and prints its own count (`assistant-ui: n ok, m failed`).
`node assistant.mjs <screenshot-dir> ui` runs only this part. Its labels are `UI-AC1` and so on: the acceptance criteria of
the intent that redesigned the page. It covers the chat list, a new chat, messages and their copy buttons, a message while
the hub has not answered, motion, scrolling, the six states of a proposal, "Try again", the message field, the notice, the
page on a system without a terminal, and the keyboard.

- `hub.chat(title, {messages, proposals, facts, minutes})` makes a chat whose session ended: rows in the hub's
  database and a transcript, for states that a person cannot make quickly (expired, result unknown). With `old: true` it
  is from before Terminal view. `hub.noChats()` empties the page and ends the terminal.
- A word in the message picks the fake reply: "Fail" fails, "Think" waits for `chatMayStart(true)` before its first word,
  "report" gives a table and two code blocks, and "explain" proposes something and then goes on, so that it can be stopped.
  "logs" asks for permission, "Ask me" asks a question and "Plan it" shows a plan.
- The clipboard is the real one. The checks of a refused and a missing one replace it in the page.
- One check waits up to 35 s for a proposal to expire on an idle page, on desktop only.

## chat-states.mjs and terminal.mjs: the approved screens

Both go through every state at 1280x812 and 375x812, check its text and that the page does not scroll sideways, and save
`chat-<state>-<width>.png` and `terminal-<state>-<width>.png`. They end, kill and restart the hub and its sessions for real.
A line that ends in `(canned answer)` uses an answer that this hub does not give: no connection, Windows, an old Claude
Code, a refused start of the shell, a Stop that came too late. Two checks wait for real limits: 20 seconds for a session
that does not open, and 10 for a message that is not confirmed.

`terminal.mjs` also searches the addresses of all requests, the output of the hub after its first link and all its files,
with the audit, for the token.

## images.mjs: images in messages and descriptions

It pastes, picks and removes made-up pictures, sends them, reloads and restarts the hub. It also adds files that are refused
and pictures that are made smaller, looks at Preview in the form of a new and an old task, and reads what the page says when the model is
marked "no" or not marked. No model is called.

- `fake-claude.py` opens the images that the hub's hook names and answers "I see 2 images". "Ignore" in the message opens
  none. `hub.chatCalls()` lists each message that it got, with the note of the hook.
- `hub.ai(edit)` changes the AI settings in the hub's config, for example the image mark of a model.
- `hub.png(name, width, height)` makes a picture, and `pick(page, input, ...files)` chooses files.

## profiles.mjs: what an AI profile sends

Claude, DeepSeek with thinking on and off, and a provider the hub knows nothing about: what can be chosen, the reason for the
rest, what Save sends, and that the other form keeps it. A Test whose fake `claude` accepts a level makes it a choice. The
picture of that Test is answered wrongly, so its models are marked "no". Its last part changes `config.json` by hand, to see on the
Assistant page which values a reply does not send. The two provider addresses are only text: no request leaves the machine.

## mockup.mjs and artifacts.mjs: what a stage leaves

- `mockup.mjs`: a mockup tries to move its own frame, to load, to send and to leave, each time to the hub (behind a proxy
  that writes down every request) and to a second server; then WebRTC, reading the page, storage and cookies. Each attack
  that the sandbox alone does not stop also runs in a single sandboxed frame, where it must be seen. If such a control
  fails, the check above it proves nothing.
- `artifacts.mjs`: a running Build with 64 images, 40 of them in subfolders; images from before a return, one of 26 MB and
  a symlink. `picture(n)` of the fixture makes the images. Then the editor: each of the six files, the stages a save
  resets, a session that starts and a file that changes meanwhile. A second argument `images` or `files` runs one half.

## no-update.mjs: no look for another version

`node no-update.mjs <screenshot-dir> <folder with the programs>` needs a **release build** with its site inside, and takes 10
minutes: the time in which nobody may be asked.

- **No look-up:** a recorder stands in for `curl` and would answer with version 99.0.0. The script opens every page and tab at 1280
  and 375 px, and reads the record at the end. The own version stays in the sidebar.
- **What a branch build left:** a hub starts on a home with the rows and files of an unfinished update. A session and
  a reply run as usual. It starts the hub with its runner (`serve({ run: true })`).
- **Keys:** a release build ignores the fake keychain of the fixture, so the script sets `DTECH_AIDLC_SECRET_DIR` to a folder
  of its own.

## old-version.mjs: an older version of the hub

`OLD_BIN=<folder> node old-version.mjs <screenshot-dir>` needs the debug programs of 2.42.1, with their site inside:

```sh
git archive 0f4b74e | tar -xf - -C <empty folder>
cd <that folder> && cargo leptos build --release --frontend-only && cargo build -p dtech-aidlc -p dtech-aidlc-web
```

- **Going back:** the new version makes a proposal in each state. 2.42.1 then shows every card, and the new version shows
  all of them as before.
- **The upgrade by hand:** an old hub gets the new programs as [Installation](../../../docs/installation.md) says. Tasks,
  intents, chats, memory and settings are compared, and the copy of the database has the task and the chat.
- `node old-version.mjs <screenshot-dir> upgrade` runs only the second part. Run it also with the programs of 2.41.0, the
  last published version before this one: `git archive v2.41.0`, then the same build.

## layout.mjs: how much each page shows

`node layout.mjs <screenshot-dir>` opens each screen of its list at 1440x900 and 375x812, in dark and light,
saves one picture of each and checks:

| Check | Meaning |
|---|---|
| screens | document height / window height, against `LIMITS` at the top of the file |
| controls | visible buttons, links, fields and fold headers in the page area, on desktop |
| in view | what needs a person is inside the first window, on desktop |
| repeats | the same name or the same link target twice on one item: a row, a card or the page |
| sideways | the document is never wider than the window |
| contrast | 4.5:1 for text, 3:1 for large text, over everything painted behind it; disabled controls are skipped |
| tool paths | on a phone each tool's name is on one line, and a long path scrolls to its painted end, also with the keyboard |
| dialog | it fits the window, its buttons are visible, a long body scrolls |
| keyboard | the focus stays in a dialog, is always visible, and goes back to its button |
| policy | the served security policy is the known one, and no page breaks it |

A second argument looks only at the screens whose name contains it, for work on one page:
`node layout.mjs <screenshot-dir> settings`.

A new page, tab, state or dialog is one more entry in the screen lists of `HUBS`. When a limit fails, regroup the page;
raising a limit needs the hub operator's approval.

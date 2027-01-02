# 06 · Security

The design keeps three things apart for the **stages** of an intent: **people** (who hold the board token and decide human gates), **agents** (who do the work in a restricted session) and **secrets** (which only the runner reads, and only to build a session's environment). The Assistant is different: its session and its terminal run with the rights of the hub's user ([Terminal view](#terminal-view)).

## Trust boundary

```mermaid
flowchart LR
    subgraph Human["Human side: holds the board token"]
        TK["~/.dtech-aidlc/token (0600)"]
        BR["Board (browser)"]
        CL["CLI"]
        GT["core: gate / decide"]
    end
    subgraph Secrets["Secrets: OS keychain"]
        KA["AI key"]
        KG["GitHub PAT (method B)"]
    end
    subgraph Agent["Agent side: no board token"]
        RN["Runner builds a fresh env"]
        AG["claude -p in its worktree"]
    end
    TK --> BR
    TK --> CL
    BR -->|"POST /gate · bearer + Origin"| GT
    CL --> GT
    KA --> RN
    KG --> RN
    RN -->|"AI env + GH_TOKEN"| AG
    TK -.->|"never"| AG
    AG -.->|"denied: approve, reject, back, skip, close, decide,<br/>intent remove, task delete, token, gh pr merge, hub state writes"| GT
```

## Controls by layer

| Threat | Control | Where |
|---|---|---|
| A remote attacker reaches the app | bind `127.0.0.1` only; exact `Host` check (421) | `monitor/mod.rs`, `http::check` |
| A malicious web page drives the API (CSRF, DNS rebinding) | `Origin` must be ours and `Sec-Fetch-Site` same-origin or none (403); writes need exactly one `Origin`; bearer token required | `http::check` |
| Token theft from the browser | token arrives in the URL fragment once, is kept in memory only, and is sent only as a header; `Referrer-Policy: no-referrer`; `no-store`; a test bans browser storage in `src/app` except `theme.rs`, which may store only the keys `dtech-aidlc.theme` and `dtech-aidlc.vim` and cannot reach the session | `client.rs`, `server.rs`, `http.rs` test `token_stays_in_the_header` |
| Script injection in the UI | CSP: `script-src 'self'` + nonce, `style-src 'self'`, `trusted-types 'none'`; Chart configs go through `JSON.parse`; no `eval`; the vendored editor bundle (`/editor.min.js`, pinned, licences in `crates/web/editor/THIRD_PARTY_NOTICES.txt`) mounts in a shadow root and is imported only from the nonce'd loader | `http.rs`, `server.rs`, `chart.rs` |
| Oversized or malformed requests | 16 connections (at most 3 of them are open streams of the terminal), 8 KiB head, 5 s deadline, 4 KiB / 64 KiB JSON bodies, no `Transfer-Encoding`. A write that stays blocked for 1 s ends the connection, unless one of 8 permits is free; then after 30 s in all. So clients that do not read can hold all 16 slots during the first second; after it at most 8 connections can stay blocked, each for up to 30 s without progress | `server.rs`, `http.rs` |
| Timing attack on the token | constant-time comparison; token re-read per request (rotation is immediate) | `http.rs` |
| An agent decides its own human gate | `agent_review` refuses `human` policy; Board can't decide `delegated`; session permission rules deny gate commands; runner waits at human gates | `intent.rs`, `spawn.rs`, `runner.rs` |
| An agent approves stale or unseen content | every decision is bound to a revision (409 when stale); extension changes mark the stage `ext_stale` | `intent.rs` |
| An agent tampers with hub rules | deny writes to `config.json`, `repos.json`, `state.json`, `runs/settings.json`, the machine database (`Edit(/<home>/dtech-aidlc.db*)`) and the hub `agents/**` and `templates/**`; base clones are read-only during Plan and Design | `spawn.rs` |
| An agent merges code | sessions are denied `gh pr merge`; the hub's own `gh` use is limited to `pr list` | `spawn.rs`, `github.rs` |
| Secret leakage | keychain only; secrets passed over stdin to the keychain tool, never in argv; the session env is built from scratch with an allowlist; parent `ANTHROPIC_*`, `GH_TOKEN` and `GITHUB_TOKEN` are dropped; `mask_secrets` for display; telemetry holds no content | `keychain.rs`, `spawn.rs`, `util.rs`, `telemetry.rs` |
| Path escape via extensions | canonicalized reads under the root; symlinks refused; repo blobs ≤ 64 KiB; base must be a 40-hex commit | `extension.rs` |
| An agent removes worktrees or deletes a task | web: bearer token and our `Origin`, which sessions never get; terminal: `intent remove` and `task delete` refuse when `CLAUDECODE` or `DTECH_AIDLC_INTENT` is set, before they read anything, and are denied in runner sessions and installed projects; no MCP tool | `settings.rs`, `task_delete.rs`, `spawn.rs`, `install.rs`, `http.rs` |
| A removal deletes work or another folder | two full checks in all repos, rename before deletion, one function that may delete (`delete_folder`: one entry of a `delete-<ms>` folder); links are removed, never followed; a failed check always refuses | `removal.rs`, `worktree.rs` |
| A deleted task loses work that nobody saw | the loss code covers the content of every unsaved file, hidden edits, commits and what makes a loss unlistable; it is computed again after the move, and any difference puts the worktrees back and asks again; links are never followed, only regular files are read. Not covered: the autostash of a stopped rebase or merge, and commits on no branch that are not at `HEAD` ([runbook 7.6](../cli-runbook.md#76-delete-a-task)) | `task_deletion.rs`, `losses.rs`, `changes.rs` |
| Task text steers the model of Suggest title (prompt injection) | the text is one JSON object the fixed prompt calls data; no tools, one turn, no MCP, no hooks; the answer must be one plain line of at most 200 characters, is shown as text and is used only when a person clicks | `title_suggest.rs`, `runner_loop.rs` |
| Hostile text in a task, log or document steers the Assistant | Claude Code asks a person before it runs a command or changes a file (`--permission-mode manual`, set at every start); the card shows the exact command, with invisible characters made visible. **Not when a person chose to skip the prompts.** The results of the hub's own tools are masked and cut at 40,000 characters | `terminal_launcher.rs`, `visible.rs`, `assistant_tools.rs` |
| The Assistant changes the hub by itself | deny rules stop the `dtech-aidlc` commands that do the same as a proposal or change settings, also when prompts are skipped. Its tools can only store a proposal of a typed kind (create or change a task; start, run, retry or pause an intent; answer, approve, reject or go back, but never a deploy). A person confirms the stored text once, within 15 minutes and while its target is unchanged, through a route that needs the token and our `Origin`. A deploy approval, merge, delete, resume and settings cannot be expressed | `spawn.rs`, `assistant.rs`, `http.rs` |
| A damaged or bad install file | `https` and a checksum that the person compares; a published file that is bad is not noticed ([below](#install-files)) | `release-assets.yml` |
| A chat message answers a prompt, a menu or the shell | chat text never goes to the terminal: the chat mod hands it to Claude Code as a message. The hub itself types only Ctrl+C, which clears an unfinished line, and the fixed start command | `terminal_mod/`, `terminal_service.rs` |
| A leaked token opens a terminal | off by default, and no request turns it on; the login in front ([below](#does-a-leaked-token-open-a-terminal)) | `terminal.rs`, `settings.rs` |
| A planted lasting instruction | a person confirms each proposed memory entry; at most 100 of 500 characters | `assistant.rs` |
| Half-written state | atomic writes (tmp + rename) | `util::write_atomic` |
| Mode 1 interactive sessions run gates | `install` adds `permissions.deny` for approve, reject, back, skip, close, `intent remove` and `task delete` to `.claude/settings.json`; the MCP server exposes no gate tool | `install.rs`, `mcp/mod.rs` |

## What enforces what

Some boundaries are **code checks** that hold no matter what the agent does. Others are **Claude Code permission rules**, which hold only as long as the session runs under those settings.

| Boundary | Code check | Permission rule |
|---|---|---|
| Human gates decided only by people | ✓ (`agent_review` refuses `human`; runner waits) | ✓ |
| Board can't decide delegated gates | ✓ | — |
| No merge | ✓ for hub `gh` calls | ✓ for sessions |
| Stage sessions can't read the board token | ✓ (env scrub) | ✓ (deny read) |
| Agents can't edit hub state or extensions | — | ✓ |
| Only people remove intents | ✓ (token; terminal check of the session variables) | ✓ |
| The Assistant changes the hub only by proposals | ✓ for its hub tools | ✓ for Bash |
| Terminal view is turned on only at the machine | ✓ (no route; the command refuses inside an agent session) | ✓ |
| Decisions bound to revisions | ✓ | — |
| Repair limit (max 2 per stage) | — | prompt text only |

## Images and mockups

- **Uploads:** only `POST /api/images/chat` and `/api/images/task` take up to 5 MiB; every other route keeps 512 KiB. Host, Origin and token are checked before the body is read, at most 2 uploads run at once, and each has 30 s. The type comes from the first bytes: PNG, JPEG or WebP.
- **Mockups** run in two sandboxed frames without the page's origin. The outer page, `/mockup-frame`, allows no address (`default-src 'none'`), so the inner one cannot load, send or move anywhere. It gets no token. `browser-check/mockup.mjs` attacks it with a control that must be caught.

## A hub that others can reach

If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it. Otherwise the token alone guards it. [Terminal view](#terminal-view) has the rules for that login.

## Terminal view

The Assistant page has a terminal, and the chat works on the Claude Code session that runs in it.

- **Rights:** Terminal view is a real shell with all rights of the user who runs the hub. There is no sandbox. On Docker it runs in the container as `aidlc`.
- **Default:** It is off until someone turns it on with a command on the machine that runs the hub.
- **Skipping:** Skipping permission prompts means that Claude Code runs any command and changes any file of that user without asking. This is off by default, and never counts for stages.

| Point | Rule |
|---|---|
| Turn on | `dtech-aidlc terminal on`, refused when `DTECH_AIDLC_INTENT` or `CLAUDECODE` is set. That stops mistakes, not a determined process. A web request to turn it on gets 403 `turn_on_at_machine`; the web can only turn it off |
| Token | the Bearer header on every request, also on the output stream; never in a URL |
| Running stream | token and switch are read again every second; a new token or "off" ends it |
| Display | `xterm.js` in a sandboxed frame without network (`/terminal-frame`). The frame never gets the token |
| Limits | one terminal per hub, 3 viewers, 64 KiB per input, 1 MiB of output kept in memory for a reload, closed after 12 hours without input or output |
| Shell environment | a fixed list of names: `HOME`, `USER`, `LOGNAME`, `SHELL`, `PATH`, `LANG`, `LC_*`, `TERM`, `TMPDIR`, `TZ`, the socket path, and if the hub has them `DTECH_AIDLC_HOME`, `DTECH_AIDLC_SECRET_DIR`, `CLAUDE_CONFIG_DIR`, `CARGO_HOME`, `RUSTUP_HOME`, `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR`. They name places and hold no secret. The key of the AI profile goes only to `claude` |
| Socket | launcher, hooks, chat mod and tool server talk to the hub over a Unix socket: folder 0700, socket 0600, and the peer must be the same user |
| Audit log | log `terminal`: on and off; open and close with reason; start and end of Claude Code with session and permission mode; each permission answer given in the chat. No typed text, no output and no command. If the line for "on" or "open" cannot be written, nothing opens; without the line for an answer, the answer is not given |

### What can go on after close or Stop

When the terminal closes, its programs get SIGHUP, and SIGKILL after 5 seconds. Claude Code ends its own running command then. Two things can go on: a program that a person detached on purpose, and a command that ran when Claude Code itself was ended with `kill -9`.

Stop ends the reply and its running command. Subagents and commands that Claude had started in the background go on. When Stop could not end the command, the chat says that it may still run. Claude is told that a person pressed Stop; that is an instruction to the model, not a barrier.

### An answer in the terminal and the card in the chat

Claude Code does not end the waiting hook of a permission prompt when a person answers in the terminal. So after "allow" there, the card in the chat stays open until the tool ends. A "Deny" on that card gets its line in the audit log, but it stops nothing. The card says so. Stop is the way to end the command.

### What is not masked

Terminal view shows what programs print, keys and passwords included. The hub stores none of it; it keeps the last 1 MiB in memory. The chat and the hub's tools mask the secrets that the hub knows, in live text and in the history. Claude Code's transcript file holds everything as it was.

### Does a leaked token open a terminal?

- **Terminal view off: not directly, but there is a way around.** No request can turn it on. But the token can start a stage session, as it could before. Its Bash runs as the same user, can remove `DTECH_AIDLC_INTENT` and `CLAUDECODE`, and can run `dtech-aidlc terminal on`.
- **Terminal view on: only a login in front stops it.** Without one, the token alone is enough to use the terminal from the internet.

So the login in front is the real protection, in both cases. The hub cannot see whether there is one.

### The login and the proxy in front

A proxy that makes the hub public has to rewrite `Host` and `Origin`, so the checks of both do not help there. The login and the token guard it.

- **The login uses a cookie, not HTTP Basic.** This is a technical condition: Basic uses the same `Authorization` header as the hub token.
- It answers before the hub, for every path.
- The proxy rewrites `Host` to `127.0.0.1:<port>`, and `Origin` to `http://127.0.0.1:<port>` only when it is the public address itself. It leaves `Sec-Fetch-Site` as it is. Then a foreign page is still refused.
- It passes a long response on without buffering. The hub sends `X-Accel-Buffering: no`.

### What the Assistant may do

- **The mode is fixed at each start:** `--permission-mode manual`, or `--dangerously-skip-permissions` when a person chose it. Claude Code's own warning about skipping is answered only by a person, in the terminal.
- **A person can change the mode in the terminal afterwards,** with Shift+Tab or "switch to auto mode" in a prompt. Both views show the mode that Claude Code named last in a hook, and only its asking mode shows as "Permission prompts: on". After Shift+Tab alone no hook runs, so until the next message, tool or reply both views still show the mode from before.
- **The card of a permission prompt shows every field of the request,** each up to 1,000 characters besides the command or the file. It says when a field is cut; the whole request is then only in Terminal view.
- **Deny rules hold in both modes.** They are those of a stage session and the commands that do the same as a proposal: `dtech-aidlc review`, `task new`, `task edit`, `task done`, `start`, `intent run`, `intent resume`, `intent retry`, `intent pause`, `intent answer`, `intent commit`, `intent pr`, `intent ship`, `hub run` and `terminal`. The commands below come on top. All of them prevent mistakes and are not a barrier: a process of this user can read the token or write the database.
- **The Assistant changes no settings with `dtech-aidlc`, it only reads them.** This counts for the Assistant only, not for stage sessions:

  | Refused | Still works |
  |---|---|
  | `install`, `init`, `config model <agent> <model>`, `config reload` | `config model` |
  | `settings general` and `settings workflow` with an option that changes something | both without one |
  | `repos add`, `edit`, `delete`, and `check`, which stores its result | `repos` |
  | `extensions save`, `registry remove`, `port <n>`, `port default` | `extensions list` and `show`, `registry`, `port` |
  | `github login`, `switch`, `logout`, `method`, `set-token`, `remove-token`, and `test`, which stores its result | `github status` |
  | `ai profile`, `use`, `set-key`, `remove-key`, and `test`, which decides what a profile offers | `ai status`, `ai models` |

  An option before the command, such as `--json` or `--hub <name>`, does not get around the rules. **What does:** the program under its full path or another name, a command inside a script, quotes inside a word, or a change of `config.json` or the database by another program. With prompts on, Claude Code asks before these. A new command of `dtech-aidlc` fails a test until someone decides whether the Assistant may run it.
- **The chat mod** is a small plugin that runs inside Claude Code with the same rights. It hands over messages, stops a turn, ends a running command and starts its helper, nothing else. A test compares its calls with a fixed list.
- **A person's own settings and hooks** load only with an AI profile of the kind `machine`, because their `env` could send the chat to another endpoint.

### Review before a release

A person, not an agent, reviews the guards of the Assistant and of Terminal view before a release that changes them. The review names its commit. It stays valid for the head of the pull request when this prints nothing, or when the later changes were reviewed too:

```sh
git diff <reviewed commit>..<PR head> -- \
  crates/core/src/terminal.rs crates/core/src/terminal_pty.rs \
  crates/core/src/terminal_launcher.rs crates/core/src/terminal_link.rs \
  crates/core/src/terminal_mod crates/core/src/visible.rs \
  crates/core/src/assistant.rs crates/core/src/assistant_run.rs \
  crates/core/src/assistant_history.rs crates/core/src/assistant_tools.rs \
  crates/core/src/session_live.rs crates/core/src/images.rs \
  crates/core/src/spawn.rs crates/core/src/keychain.rs crates/core/src/home.rs \
  crates/core/src/audit.rs crates/core/src/db.rs crates/core/Cargo.toml \
  crates/cli/src/settings.rs crates/web/src/main.rs crates/web/src/app/terminal.rs \
  crates/web/src/app/assistant.rs crates/web/src/app/assistant_log.rs \
  crates/web/src/app/assistant_notice.rs crates/web/src/app/assistant_prompt.rs \
  crates/web/src/monitor/assistant.rs crates/web/src/monitor/terminal.rs \
  crates/web/src/monitor/terminal_service.rs crates/web/src/monitor/terminal_chat.rs \
  crates/web/src/monitor/terminal_prompts.rs crates/web/src/monitor/terminal_link.rs \
  crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs \
  crates/web/src/monitor/mod.rs crates/web/src/monitor/assets/xterm.js \
  crates/web/src/monitor/assets/xterm-fit.js \
  crates/web/src/monitor/assets/terminal-frame.js crates/web/Cargo.toml Cargo.lock
```

Open points for this review:

- **Two servers on one hub.** Nothing stops a second `dtech-aidlc-web` for the same hub on another port. When it starts, it marks the live session of the first one as ended and its open messages as not taken, and each server can open a terminal of its own. Run one server per hub.
- **`.claude/settings.local.json` of the work folder.** An "always allow" or other setting written in a session that skips prompts also counts later with prompts on. **Untested.**
- **Deny rules match the text of a command.** The Assistant has rules for an option before the command. Stage sessions do not: `dtech-aidlc --json approve …` is not matched there.
- **On macOS** a program that the hub starts in the moment in which a terminal opens can inherit that terminal.

## Install files

A release has archives and `SHA256SUMS`, and the [installation guide](../installation.md#2-install) compares them. **The sums come from the same release,** so they show damage, not who built the file. A person who can publish releases of the repository can publish a bad one.

## Known gaps

- **Permission rules are the only barrier** against an agent editing hub state files and the machine database. A bug or bypass in the harness rules would expose them, and an agent can still change the database through Bash (`sqlite3`): the denies stop mistakes, not a determined agent.
- **This includes the Assistant's tables.** A stage session, and now also the Assistant itself, can write a memory entry through Bash, or change a proposal before a person confirms it. The card shows the stored text, so read it. The confirmation prevents mistakes; it is no barrier for a process of this user.
- **A confirmed proposal can start a stage session, which does have Bash.** Harmful text that a person confirms reaches it. Human gates stay.
- **Chat, memory and hub text go to the AI provider.** Your messages, saved memory, and every file and command output that Claude Code reads go out as they are, with nothing masked. In the text of the hub's own tools, known secrets are masked; other secrets and personal data are not detected. The page says what is masked. In the chat known secrets are masked too, but only after the provider had them. The masked GitHub token is the hub's own; a machine `gh` login is not known to the tools.
- **Images go to the AI provider unmasked.** Nothing looks for passwords or personal data in them. The Assistant page and the task description say so. Deleting the chat or task deletes the hub's files and Claude Code's local copies, not what the provider holds.
- **A stage file can still be edited on disk.** The hub cannot stop that. The report then says that the file changed after its approval.
- **`git push` and `gh pr create` are allowed** for sessions, because Deploy needs them. Only merging is denied. Branch protection on GitHub is the real guard against an unreviewed change landing.
- **Reviewer identity is not authenticated** (`identity_authenticated: false`). "Separate reviewer" is a process convention.
- **The terminal check of `intent remove` and `task delete` stops mistakes,** not an agent that clears its environment. This is the same limit as for `close`.
- **Suggest title sends task text to the AI provider,** with any secret or personal data in it. The form says so.
- **The token sits in the URL fragment** of the first-open link, of in-app navigation and of the Board "Review" and "Open Settings" links (`Session::link`, same-origin paths only; visible on hover and in copied link addresses, revoked with `token rotate`), so it can end up in browser history on the local machine (BRD 04 accepts this as minor).
- **Real-machine paths are untested by CI:** a real model, `gh` device login, the keychain and LLM gateways all use fakes in tests (NFR-TST-01). The real `claude` runs in CI against a scripted model, without a login.

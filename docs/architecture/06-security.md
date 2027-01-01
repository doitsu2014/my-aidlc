# 06 · Security

The design keeps three things apart: **people** (who hold the board token and decide human gates), **agents** (who do the work in a restricted session) and **secrets** (which only the runner reads, and only to build a session's environment).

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
| Oversized or malformed requests | 16 connections, 8 KiB head, 5 s deadline, 4 KiB / 64 KiB JSON bodies, no `Transfer-Encoding`. A write that stays blocked for 1 s ends the connection, unless one of 8 permits is free; then after 30 s in all. So clients that do not read can hold all 16 slots during the first second; after it at most 8 connections can stay blocked, each for up to 30 s without progress | `server.rs`, `http.rs` |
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
| Hostile text in a task, log or document steers the Assistant | its process has no built-in tools, so no Bash and no files; the hub serves a closed list of nine tools that take ids and fixed names (ten while host control is on, with `host_result_read`); the reply counts only when `claude` reports exactly that list; results are masked and cut at 40,000 characters | `assistant_run.rs`, `assistant_tools.rs` |
| The Assistant acts by itself | it can only store a proposal of a typed kind (create or change a task; start, run, retry or pause an intent; answer, approve, reject or go back, but never a deploy; while host control is on, a [host command](#host-commands-of-the-assistant)). A person confirms the stored text once, within 15 minutes and while its target is unchanged, through a route that needs the token and our `Origin`. A deploy approval, merge, delete, resume and settings cannot be expressed | `assistant.rs`, `http.rs` |
| A host command reaches the token, the gates or another process | off by default; a sandbox that is checked from the inside before every command; no way to run without it ([below](#host-commands-of-the-assistant)) | `host_sandbox/`, `host_run.rs`, `host_control.rs` |
| A damaged or bad install file | `https` and a checksum that the person compares; a published file that is bad is not noticed ([below](#install-files)) | `release-assets.yml` |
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
| Agents can't read the board token | ✓ (env scrub) | ✓ (deny read) |
| Agents can't edit hub state or extensions | — | ✓ |
| Only people remove intents | ✓ (token; terminal check of the session variables) | ✓ |
| The Assistant only proposes | ✓ (no tools; typed proposals; token) | — |
| Host commands stay in their sandbox | ✓ (kernel rules, checked before every command) | — |
| Decisions bound to revisions | ✓ | — |
| Repair limit (max 2 per stage) | — | prompt text only |

## Images and mockups

- **Uploads:** only `POST /api/images/chat` and `/api/images/task` take up to 5 MiB; every other route keeps 512 KiB. Host, Origin and token are checked before the body is read, at most 2 uploads run at once, and each has 30 s. The type comes from the first bytes: PNG, JPEG or WebP.
- **Mockups** run in two sandboxed frames without the page's origin. The outer page, `/mockup-frame`, allows no address (`default-src 'none'`), so the inner one cannot load, send or move anywhere. It gets no token. `browser-check/mockup.mjs` attacks it with a control that must be caught.

## Host commands of the Assistant

Host control lets the Assistant propose one shell command at a time for the hub's machine. It is off on a new install and after the upgrade to 2.43.0; later upgrades keep the choice. Only a person turns it on or off or changes its folders, in Settings → Host control. No CLI command, MCP tool or proposal can.

If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it before you turn host control on. Otherwise the token alone guards it: a proxy that makes the hub public has to rewrite `Host` and `Origin`, so the checks of both do not help there.

### From the proposal to the result

1. The Assistant stores a proposal. It is refused when the text holds a character that a person cannot see, or a secret the hub knows.
2. A person confirms the card. The browser sends the command, folder and time limit that the card showed. If the stored ones differ, the answer is 409 `changed` and nothing runs. The 15 minutes and the single confirmation of the other proposals apply too.
3. The hub checks the setting, the folders and the machine again, and writes a line to the audit log `host`. Without that line nothing runs. One command runs at a time per machine.
4. Three processes of `dtech-aidlc-web` follow. `host-supervise` stays outside the sandbox, watches the command and ends all its processes. `host-inner` applies the rules to itself, checks them from the inside and then becomes the third, the shell. The rules cannot be taken off again.
5. The end is a second line in the audit log. The output reaches the AI provider only when a person sends a later message.

There is no switch to run without the sandbox. If it is missing or one check fails, nothing runs and the page names the reason.

### The sandbox

| Layer (Linux) | What it does | Where |
|---|---|---|
| Landlock | A command reads only programs, a short list of system files and the listed folders. It writes only "Read and write" folders and devices such as `/dev/null`. Everything else is closed, such as the hub home, `/tmp`, `/run`, most of `/etc`, the content of `/proc/<pid>`, and the user's home and `/var` outside the listed folders | `host_sandbox/linux/landlock.rs` |
| seccomp | An allow list of system calls. No socket to the outside, so no network, Docker, D-Bus or hub. No signals, no change of another process, no new rights | `host_sandbox/linux/calls.rs`, `filter.rs` |
| Limits | A marker by which the hub finds all processes again, no crash helper, low priority, first to be ended when memory runs out | `host_sandbox/linux/limits.rs`, `host_run/supervise.rs` |
| Check from the inside | Before every command `host-inner` tries what must fail, for example opening the token and signalling the hub | `host_run/check.rs` |
| Folder rules | Hub data, registered repos, closed system folders, hidden folders of the home and the home itself cannot be listed. Folders with programs, and `/etc`, only as "Read" | `host_control.rs` |

- **Two calls that no filter can refuse:** on x86_64, newer kernels let `uretprobe` (335) and `uprobe` (336) pass every seccomp filter, because the kernel's own probes of programs need them. The filter refuses both, but there it is not asked. They give a command nothing: in a program without such a probe the kernel ends the caller or returns an error. Only an administrator can set a probe.
- **Limits of one command:** 1 second to 30 minutes (2 minutes when nothing is said), and 64 MiB of output, of which the first 64 KiB and the last 192 KiB are kept. The board token, and the AI keys and GitHub token of every registered hub, are masked in it. Other secrets are not found.
- **`.tmp` of the work folder** is emptied before and after each command by `tidy`, in the same sandbox and only after all processes of the command have ended. It never follows a link. It has one system call more than a command, `fchmodat`, to open folders that their mode closes; it cannot set a set-user-id or set-group-id bit with it. `tidy` runs only the hub's own code, never a command.
- **Unsafe code:** the Linux sandbox has two `unsafe` calls, both in `host_sandbox/linux/raw.rs`. The first sends the tries of the check from the inside, and nothing else uses it. The second is made before each start of the sandbox: it marks every open file above the three standard ones to close when the next program starts, so nothing that the parent of the hub left open reaches a command. It closes nothing in the process that makes it. If it fails, the command is refused. The check that only the expected files are open still follows. The sandbox for macOS has more, all in `host_sandbox/macos/raw.rs`: the questions to the system about processes and the tries of its check. No hub uses it in this version. A review of the sandbox covers both files.
- **Docker:** the same rules inside the container. They depend on the kernel of the Docker host and on Docker's own filter, so the check before each command decides there too.
- **macOS:** Host control is off on every Mac in this version. The sandbox for macOS is written, but it has never run on a real Mac, and macOS writes crash reports outside of it. Settings shows this reason.
- **Windows:** not available.

### When it is not available

| Code | Reason |
|---|---|
| `landlock_missing` | Not Linux 5.13 or newer with Landlock, or not x86_64 or aarch64 |
| `admin_user` | The hub runs as root or holds a capability |
| `no_marker` | The hard limit for message queues (`ulimit -Hq`) is under 1024 |
| `crash_limit` | The hard limit for crash files (`ulimit -Hc`) is 0. A limit of 0 does not stop a crash helper, which runs outside the sandbox; 1 does, and it cannot be set any more. Raise the hard limit for the hub (systemd: `LimitCORE=`) |
| `crash_socket` | The system sends crashes to a socket (`core_pattern` starts with `@`) |
| `protected_in_readable` | Hub data is inside a folder that every command can read |
| `no_sandbox` | There is no sandbox for this system |

### What does not work in a command

- **Network and services:** `curl`, `git clone`, `ssh`, `gh`, `docker`, `systemctl`.
- **Processes:** `ps`, `top`, `pgrep`, `kill`. Signals stay refused on every kernel, also where Landlock could limit them to the sandbox.
- **`timeout` does not work inside a command:** it cannot send the signal, so the program runs to its own end, and `timeout` still reports 124. Use the time limit of the card.
- **Rights and times by path:** `chmod`, `chown`, `install`, `git init`. `tar x` and `cp -a` copy the files but end with an error, because they cannot set the times of folders; `tar xm` works.
- **Access lists and other extended attributes of files:** A command cannot set or remove them. The call `fsetxattr` is refused with "not supported", all others with "not permitted" or "not implemented". With "not permitted" there too, `cp -p` of Ubuntu 22.04 ended with an error although the copy was right. They are not copied, and `cp -p` and `cp -a` do not always say so: check who can read the copy of a file with an access list.
- **`tail -f` and Python's `multiprocessing.Process` on newer systems,** such as Ubuntu 26.04: both fail with "Operation not permitted". The `tail` of uutils needs `inotify`, and Python 3.14 or newer starts processes through a Unix socket. The sandbox refuses both on purpose. Use `tail ---disable-inotify -f` (three dashes), and `multiprocessing.get_context("fork")` or `get_context("spawn")`. These forms work on older systems too. With GNU `tail` and older Python the plain forms work.
- **Basic tools of Ubuntu 26.04 as first released,** which are `rust-coreutils` 0.8.0. On a kernel older than Linux 6.4, `ls`, `cat`, `cp` and other basic tools crash with it: update `rust-coreutils` to 0.10.0 or newer. This version asks the kernel for its own start data (`prctl(PR_GET_AUXV)`), which the sandbox allows, but the call exists only since Linux 6.4. `/proc/self/auxv`, where it looks next, stays closed.
- **`git` settings of the machine and of the user:** `/etc/gitconfig` is closed, so a command starts with `GIT_CONFIG_NOSYSTEM=1` and `git` does not ask for it. `~/.gitconfig` is not read either, because `HOME` is the work folder. Settings in the repository apply.
- **Other:** `sudo`, `dmesg`, `df` without a folder (`df -h .` works), and process pools of Python. `sync` reports success but does nothing.

### What a command can still do

- **Built programs:** Listed folders have no execute right, so `./program` is refused there, also after the file was marked executable through `fchmod`. This is not a barrier: the system loader (`ld-linux`) or a program held in memory can still run what a command built. Such a program has the same rules as the command. A file built there and later run by a person has the person's full rights.
- **Read folders:** A command can change the mode, the times and, to another group of the user, the group of the user's own files in a "Read" folder. It cannot change their content or owner. Another person in that group may then be able to read them.
- **Names:** it can list every folder below `/etc`, `/usr` and `/proc`, and see that a file whose path it knows exists, with its size, owner and times. It cannot read what is closed.
- **Load:** it can use processor time, memory, processes and disk space until it ends. Disk space is not limited.
- **Files that are run later:** a file in a "Read and write" folder that a person or a stage session runs, or a folder there that git or an editor opens, has full rights. No sandbox stops that. List folders as "Read" where that is enough.

### Review before a release

A person, not an agent, reviews the sandbox before a release that changes it. The review names its commit. It stays valid for the head of the pull request when this prints nothing, or when the later changes were reviewed too:

```sh
git diff <reviewed commit>..<PR head> -- \
  crates/core/src/host_sandbox crates/core/src/host_run crates/core/src/host_run.rs \
  crates/core/src/host_control.rs crates/core/src/assistant.rs crates/core/src/assistant_tools.rs \
  crates/core/src/db.rs crates/core/Cargo.toml crates/web/src/main.rs \
  crates/web/src/monitor/assistant.rs crates/web/src/monitor/host.rs \
  crates/web/src/monitor/http.rs crates/web/src/monitor/mod.rs Cargo.lock
```

The two folders are compared as a whole, so files that are added to them later count too.

## Install files

A release has archives and `SHA256SUMS`, and the [installation guide](../installation.md#2-install) compares them. **The sums come from the same release,** so they show damage, not who built the file. A person who can publish releases of the repository can publish a bad one.

## Known gaps

- **Permission rules are the only barrier** against an agent editing hub state files and the machine database. A bug or bypass in the harness rules would expose them, and an agent can still change the database through Bash (`sqlite3`): the denies stop mistakes, not a determined agent.
- **This includes the Assistant's tables.** A stage session with Bash can write a memory entry, or change a proposal before a person confirms it. The card shows the stored text, so read it. It can also turn host control on or change its folders there. The hub still applies the folder rules and the sandbox before every command, and a person still confirms each one. The Assistant itself has no Bash; a confirmed host command has one, in the sandbox.
- **A confirmed proposal can start a stage session, which does have Bash.** Harmful text that a person confirms reaches it. Human gates stay.
- **Processes of a host command can survive a restart of their hub** when two hubs share a machine. This needs a hub and its supervisor that were both killed while a command ran, and another hub that runs a command while the first one starts again: the search for old processes is then skipped. They stay in the sandbox, but they have no time limit any more, the action stays "Running", and the hub accepts the next command. Another restart of that hub, while no other hub runs a command, ends them.
- **A new host command can show the result of an old one of another hub.** After going back to an older version with two hubs, a number can be given again, and a proposal that nobody confirmed can show "Done, exit code 0". Nothing ran.
- **Stage sessions are outside the sandbox of host commands.** They have Bash with the user's rights, as before.
- **Chat, memory and hub text go to the AI provider.** Your messages and saved memory go out as they are, with nothing masked. In the hub text that the Assistant reads, known secrets are masked; other secrets and personal data are not detected. The page says what is masked. In a stored reply known secrets are masked too, but only after the provider had it. The masked GitHub token is the hub's own; a machine `gh` login is not known to the tools.
- **Images go to the AI provider unmasked.** Nothing looks for passwords or personal data in them. The Assistant page and the task description say so. Deleting the chat or task deletes the hub's files and Claude Code's local copies, not what the provider holds.
- **A stage file can still be edited on disk.** The hub cannot stop that. The report then says that the file changed after its approval.
- **`git push` and `gh pr create` are allowed** for sessions, because Deploy needs them. Only merging is denied. Branch protection on GitHub is the real guard against an unreviewed change landing.
- **Reviewer identity is not authenticated** (`identity_authenticated: false`). "Separate reviewer" is a process convention.
- **The terminal check of `intent remove` and `task delete` stops mistakes,** not an agent that clears its environment. This is the same limit as for `close`.
- **Suggest title sends task text to the AI provider,** with any secret or personal data in it. The form says so.
- **The token sits in the URL fragment** of the first-open link, of in-app navigation and of the Board "Review" and "Open Settings" links (`Session::link`, same-origin paths only; visible on hover and in copied link addresses, revoked with `token rotate`), so it can end up in browser history on the local machine (BRD 04 accepts this as minor).
- **Real-machine paths are untested by CI:** real `claude -p`, `gh` device login, the keychain and LLM gateways all use fakes in tests (NFR-TST-01).

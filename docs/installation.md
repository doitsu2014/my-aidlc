# Install dtech-aidlc

How to install the binaries, add dtech-aidlc to a project, and set up a hub. How to use it afterwards is in the [CLI runbook](cli-runbook.md).

## 1. Requirements

| Need | For |
|---|---|
| Linux x86_64, or macOS (Apple silicon or Intel) | the install files of a release; other systems build from source |
| `curl` and `tar` | the install and an upgrade |
| [Claude Code](https://code.claude.com) | running the stages (slash commands, subagents, MCP server) |
| `git` (2.31+ for hub GitHub method B) | intents, worktrees |
| `gh` (2.40+ to switch accounts) | hubs only: PRs, CI, repo access checks |
| macOS keychain or Linux `secret-tool` (libsecret-tools) | hubs only: storing AI keys and a GitHub PAT |
| Rust 1.100 (`rustup`) | only to [build from source](#3-build-from-source) |

## 2. Install

Each [release](https://github.com/doitsu2014/my-aidlc/releases) from 2.44.0 on has one archive per system with all three programs: `dtech-aidlc` (CLI), `dtech-aidlc-mcp` (MCP server) and `dtech-aidlc-web` (Monitor, Settings and, in a hub, the Board and runner). You need no Rust.

Choose the version and your system:

```sh
VERSION=2.44.0
TARGET=x86_64-unknown-linux-musl   # macOS: aarch64-apple-darwin (Apple silicon) or x86_64-apple-darwin (Intel)
```

Download the archive and the checksums:

```sh
archive=dtech-aidlc-$VERSION-$TARGET.tar.gz
curl -fLO "https://github.com/doitsu2014/my-aidlc/releases/download/v$VERSION/$archive"
curl -fLO "https://github.com/doitsu2014/my-aidlc/releases/download/v$VERSION/SHA256SUMS"
```

Compare the checksum. It must say `OK`; if not, stop here:

```sh
if command -v sha256sum >/dev/null; then sum=sha256sum; else sum="shasum -a 256"; fi
grep "  $archive\$" SHA256SUMS | $sum -c -
```

Unpack the programs:

```sh
mkdir -p "$HOME/.local/bin"
tar -xzf "$archive" -C "$HOME/.local/bin" dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp
PATH="$HOME/.local/bin:$PATH"
dtech-aidlc --version
```

If `~/.local/bin` is not on your `PATH` yet, add the `PATH` line to your shell profile. Keep the three programs in one folder.

**Docker instead:** `docker compose -f deploy/compose.yaml up -d` runs the web app with a hub in a container. See [deploy/README.md](../deploy/README.md).

## 3. Build from source

For other systems, or to run a version that is not released. Run all of it from the repo root:

```sh
git clone https://github.com/doitsu2014/my-aidlc && cd my-aidlc
cargo install --path crates/cli --locked   # installs dtech-aidlc and dtech-aidlc-mcp
dtech-aidlc --version
```

`dtech-aidlc-web` is a Leptos app: build the site first, then install.

```sh
rustup target add wasm32-unknown-unknown
cargo install cargo-leptos --locked --version 0.3.13
LEPTOS_TAILWIND_VERSION=v4.3.5 cargo leptos build --release
cargo install --path crates/web --locked   # embeds target/site
```

cargo-leptos downloads the pinned Tailwind CLI, `wasm-bindgen-cli` and `wasm-opt`; no Node or npm is needed. If you skip the site build, the server and `/api` still work but the pages are not interactive (the build prints `site not built: …`). Tested on macOS and Linux; Windows is best effort.

## 4. Add dtech-aidlc to a project

```sh
cd ~/your-project
dtech-aidlc install          # Claude Code is the default harness; safe to rerun
```

Then restart Claude Code and approve the `dtech-aidlc` MCP server.

`install` writes:

| Path | What |
|---|---|
| `.claude/agents/` | 7 subagents: planner, designer, builder, tester, releaser, operator, loop-manager |
| `.claude/commands/` | 9 slash commands: one per stage, plus `status`, `loop` and `expand` |
| `.claude/settings.json` | deny rules for the typed gates (`approve`, `reject`, `back`, `skip`, `close`) and for `intent remove` and `task delete`, and `Stop`/`SessionEnd` hooks for usage telemetry |
| `.mcp.json` | the `dtech-aidlc` MCP server (`dtech-aidlc-mcp`) |
| `.dtech-aidlc/config.json` | created as `{}` if missing; an existing file is left alone |
| `~/.dtech-aidlc/dtech-aidlc.db` | registers the project for the Monitor |

Your other settings, hooks, permissions and MCP servers stay. A `hooks` value that is not an object stops install with an error instead of being overwritten.

**Check it works:** in Claude Code, `/dtech-aidlc-status` should answer with no open intents.

### Related repositories (optional)

List related git repositories in `.dtech-aidlc/repos.json` (you edit it; `install` never writes it). `dtech-aidlc repos` lists them. Nothing is cloned.

```json
{ "repos": [ { "name": "payments-api", "url": "https://github.com/org/payments-api.git" } ] }
```

## 5. Set up a hub (optional)

A hub groups tasks across repos and runs stages for you (Unix).

```sh
dtech-aidlc init --hub ~/hubs/payments --name "Payments Hub"
cd ~/hubs/payments
dtech-aidlc repos add payments-api --github org/payments-api --description "Payments API"
dtech-aidlc-web              # prints http://127.0.0.1:7420/board#token=…
```

Then, on the web app's Settings (or with the CLI):

1. **AI access.** The default `machine` profile uses `claude`'s own login on this machine: run `claude` and log in once. For an API key or gateway, add an `apikey` or `endpoint` profile and store its key: `printf '%s\n' "$KEY" | dtech-aidlc ai set-key <profile>`. Check with `dtech-aidlc ai test <profile>`.
2. **GitHub access.** Method A uses the machine `gh` login (`dtech-aidlc github login`). Method B uses a fine-grained PAT limited to the hub repos (Contents RW, Pull requests RW, Metadata R, Checks R, Actions R): `dtech-aidlc github method B`, then `printf '%s\n' "$PAT" | dtech-aidlc github set-token`.
3. **Repo access.** `dtech-aidlc repos check <name>` must report `push`; Design refuses a repo that is `read-only` or `not-found`.

A hub with no repos cannot pass Design. Keys and the PAT live only in the OS keychain (or in 0600 files under `DTECH_AIDLC_SECRET_DIR`); without one, only the `machine` profile and method A work.

If you keep a hub in git, ignore `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/`, `.dtech-aidlc/repos/`, `.dtech-aidlc/gh-b/` and `.dtech-aidlc/ai-test/`.

## 6. Upgrade

Upgrade when no intent session runs. The app does not look for new versions: see the [releases page](https://github.com/doitsu2014/my-aidlc/releases) and the [changelog](../CHANGELOG.md). For Docker, see [Upgrade in deploy/README.md](../deploy/README.md#upgrade).

1. Find the folder of the programs that you, or your service, start:

   ```sh
   command -v dtech-aidlc-web
   ```

2. Download the archive of the new version and compare its checksum, as in [step 2](#2-install).
3. Stop the hub the way you started it: Ctrl-C, or your service manager.
4. While it is stopped, copy its database. Take all files `dtech-aidlc.db*`, because new data can be in the one that ends in `-wal`. With `DTECH_AIDLC_HOME` set, they are in that folder.

   ```sh
   mkdir -p -m 700 ~/dtech-aidlc-copy
   cp ~/.dtech-aidlc/dtech-aidlc.db* ~/dtech-aidlc-copy/
   ```

5. Unpack over the old programs, into the folder of step 1, here `~/.local/bin`. Do not leave a second copy in another folder: the first one on your `PATH` would run.

   ```sh
   tar -xzf "$archive" -C "$HOME/.local/bin" dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp
   ```

6. Start the hub again. The sidebar shows the new version.
7. Restart your open Claude Code sessions, and run this in each project:

   ```sh
   dtech-aidlc install          # refreshes agents, commands, deny rules and hooks
   ```

Tasks, intents, chats and settings stay. Project extensions in `.dtech-aidlc/agents/` and `.dtech-aidlc/templates/` stay in the project and are not touched.

### First upgrade to 2.44.0

Take the steps above. 2.43.0 was not released; some machines run a local build of it. These things are special:

- **Programs:** 2.44.0 is the first version with archives, so yours are probably from `cargo install`. Then the folder of steps 1 and 5 is `~/.cargo/bin`.
- **The copy of step 4 is the only way back.** The first start changes the database to version 5. It adds two tables and deletes the two that only 2.43.0 had. To go back to an older version, stop the hub and put the copy back: an older program may open the new file, but misses what was deleted.
- **Assistant:** chats from before are kept, and you can read and delete them, but not continue them. Their open proposals expire. Proposed memory entries stay, and you can still save or remove them. New chats need [Terminal view](#8-the-assistant-and-terminal-view), which is off after the upgrade.
- **From a local 2.43.0:** the folder `~/dtech-aidlc-files` is not deleted, because it can hold your files. Delete it yourself when you do not need it. The audit log keeps all its lines.

### Upgrade a build from source

Stop the hub and copy its database as above, then:

```sh
git pull
cargo install --path crates/cli --locked
# and the web app, as in step 3
```

## 7. Web app access

`dtech-aidlc-web` listens on `127.0.0.1` only, port `--port <n>`, else the saved port (`dtech-aidlc port <n>`), else 7420. It prints the URL with the access token once; `dtech-aidlc token show` prints it again. `DTECH_AIDLC_HOME=<absolute path>` moves `~/.dtech-aidlc`, useful to try things without touching your real registry.

Only the token guards the app. If others can reach your hub, for example through a tunnel or a proxy, put a login in front of it.

## 8. The Assistant and Terminal view

The Assistant of a hub has two views of one Claude Code session: a chat, and the terminal in which that session runs. The chat is locked until you turn Terminal view on.

### Know what you turn on

- **Terminal view is a real shell with all rights of the user who runs the hub. There is no sandbox.** On Docker it runs inside the container, as the user `aidlc`.
- **It is off until someone turns it on with a command on the machine that runs the hub.** The page can only turn it off.
- **While it is on, the token of the hub is enough to use this shell.** Do not turn it on for a hub that others can reach before a login stands in front of it.
- **Terminal view hides nothing.** It shows keys and passwords as programs print them. The chat hides the secrets that the hub knows, and no others.

### Turn it on and off

Run this on the machine, in a plain terminal:

```sh
dtech-aidlc terminal on          # also: off, status
docker compose -f deploy/compose.yaml exec aidlc dtech-aidlc terminal on     # Docker
```

The command is refused inside an agent session. An open page follows within a second or two. "Turn off Terminal view" on the page, or `dtech-aidlc terminal off`, closes the terminal, ends the programs in it and locks the chat.

### Use it

1. Open **Assistant**, **Terminal view**, and then a terminal. It needs Claude Code 2.1.352 or newer.
2. Press **Start Claude Code**. The first time, Claude Code asks whether you trust its work folder. Answer in the terminal.
3. Use either view. Both show the same session. When Claude Code ends, the chat locks and offers to reopen that session.

In the terminal, Tab goes to the shell. **F6 leaves the terminal** and goes to the buttons above it.

A session follows the chat only when it was started with the button, or with the same command: `dtech-aidlc-web claude`. A `claude` that you type yourself runs, but the chat stays locked.

A hub has one terminal, and at most 3 pages can show it. It goes on when you close the page. It ends after 12 hours without input or output, and when the hub stops. Two things can go on after that: a program that you detached on purpose, for example with `setsid`, and a command that was running when Claude Code itself was ended with `kill -9`. Stop in the chat ends the reply and its running command, but not subagents and commands that Claude had started in the background.

### Permission prompts

Claude Code asks before it runs a command or changes a file. You can answer in both views; the first answer counts. In the chat you can answer for 9 minutes and 50 seconds, later only in the terminal. "Always allow" is offered only in the terminal. It counts for all later chats of this hub; `/permissions` in the terminal takes it back.

**After an answer in the terminal, the card in the chat can stay open until the command ends.** Claude Code does not tell the hub earlier. The buttons of that card have no effect any more: "Deny" does not stop the command. To stop it, press Stop.

"Skip permission prompts" in Terminal view is one choice for the whole machine, and it is off by default. **Skipping permission prompts means that Claude Code runs any command and changes any file of that user without asking.** Text in a web page, a log or a task can then trick it into harmful commands. The choice counts from the next start of Claude Code. Sessions of stages never use it.

**You can also change the mode in the terminal,** with Shift+Tab or "switch to auto mode" in a prompt. Then Claude Code acts without asking too. Both views name such a mode, such as "Auto mode: acts without asking you". Claude Code tells the hub its mode only with the next message, tool or reply, so right after Shift+Tab both views still show the mode from before.

Changes to the hub, such as a new task or an approval, are still proposals that you confirm on the card. The Assistant can read the settings of `dtech-aidlc`, but its commands that change them are refused, also when prompts are skipped. That prevents mistakes; it is [not a hard barrier](architecture/06-security.md#what-the-assistant-may-do).

### What it loads

- Your own Claude Code settings, hooks included, load only with an AI profile of the kind `machine`. With every other kind Claude Code also shows its warning about skipped prompts at each start.
- Claude Code's own memory, `CLAUDE.md` files and `@file` stay off in the Assistant, as before. Claude can still open a file when you name it.
- New chats are kept in Claude Code's configuration folder: `CLAUDE_CONFIG_DIR` of the hub, else `~/.claude`. Before 2.44.0 it was always `~/.claude`.

### A login in front of the hub

If the hub has a public address, the login is the real protection. In such a setup a proxy that makes the hub public has to rewrite `Host` and `Origin`, so the checks of both do not help there.

- **Use a login with a cookie,** for example an access service or an OAuth proxy, and not HTTP Basic. This is a technical condition: Basic uses the same `Authorization` header as the hub token.
- **It must answer before the hub, for every path.**
- **Rewrite** `Host` to `127.0.0.1:<port>`, and `Origin` to `http://127.0.0.1:<port>` only when it is the public address itself. Leave `Sec-Fetch-Site` as it is. Then a foreign page is still refused.
- **Pass long responses on without buffering.** The output of the terminal is one response without an end. The hub sends `X-Accel-Buffering: no`.

More about the limits of this protection: [Security](architecture/06-security.md#terminal-view).

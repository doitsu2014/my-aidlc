# Install dtech-aidlc

How to install the binaries, add dtech-aidlc to a project, and set up a hub. How to use it afterwards is in the [CLI runbook](cli-runbook.md).

## 1. Requirements

| Need | For |
|---|---|
| Linux x86_64, or macOS (Apple silicon or Intel) | the install files of a release; other systems build from source |
| `curl` and `tar` | the install, and updates from the app |
| [Claude Code](https://code.claude.com) | running the stages (slash commands, subagents, MCP server) |
| `git` (2.31+ for hub GitHub method B) | intents, worktrees |
| `gh` (2.40+ to switch accounts) | hubs only: PRs, CI, repo access checks |
| macOS keychain or Linux `secret-tool` (libsecret-tools) | hubs only: storing AI keys and a GitHub PAT |
| Rust 1.100 (`rustup`) | only to [build from source](#3-build-from-source) |

## 2. Install

Each [release](https://github.com/doitsu2014/my-aidlc/releases) from 2.43.0 on has one archive per system with all three programs: `dtech-aidlc` (CLI), `dtech-aidlc-mcp` (MCP server) and `dtech-aidlc-web` (Monitor, Settings and, in a hub, the Board and runner). You need no Rust.

Choose the version and your system:

```sh
VERSION=2.43.0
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

If `~/.local/bin` is not on your `PATH` yet, add the `PATH` line to your shell profile. Keep the three programs in one folder that you can write: the [Update button](#update-from-the-app) needs that.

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

**Host control** is off. Turned on in Settings → Host control, it lets the Assistant propose shell commands for this machine; you confirm each one. Read [what a command can and cannot do](architecture/06-security.md#host-commands-of-the-assistant) first.

If you keep a hub in git, ignore `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/`, `.dtech-aidlc/repos/`, `.dtech-aidlc/gh-b/` and `.dtech-aidlc/ai-test/`.

## 6. Update

Always update when no intent session runs. Afterwards restart your open Claude Code sessions, and run this in each project:

```sh
dtech-aidlc install          # refreshes agents, commands, deny rules and hooks
```

Project extensions in `.dtech-aidlc/agents/` and `.dtech-aidlc/templates/` stay in the project and are not touched.

### First upgrade to 2.43.0

Versions up to 2.42.1 have no Update button, so this one upgrade is by hand. For Docker, see [Upgrade in deploy/README.md](../deploy/README.md#upgrade).

1. Find the folder of the programs that you, or your service, start. After `cargo install` it is `~/.cargo/bin`:

   ```sh
   command -v dtech-aidlc-web
   ```

2. Download the archive of 2.43.0 and compare its checksum, as in [step 2](#2-install).
3. Stop the hub the way you started it: Ctrl-C, or your service manager.
4. Unpack over the old programs, into the folder of step 1. Do not leave a second copy in another folder: the first one on your `PATH` would run.

   ```sh
   tar -xzf "$archive" -C "$HOME/.cargo/bin" dtech-aidlc dtech-aidlc-web dtech-aidlc-mcp
   ```

5. Start the hub again. The version in the sidebar must be 2.43.0.

Tasks, intents, chats and settings stay, and host control is off. The machine database gets two new tables; 2.42.1 can still open it.

### Update from the app

Settings → Updates shows whether a newer release exists. The hub asks GitHub at its start and once a day, or when you press **Check now**, and sends no hub data. A failed check changes nothing.

When you press **Update to …**, the hub:

1. refuses, with the reason, while a session, a reply or a host command runs in any registered hub, and holds new ones until it is done;
2. downloads the archive and compares its checksum;
3. tries the new programs on a copy of the database;
4. saves a copy of the database in `~/.dtech-aidlc/backups/` (the last two are kept), keeps each old program as `<name>.previous`, and puts the new ones in place;
5. restarts itself in the same process, with the same options. A service manager notices nothing, and the page reconnects.

If a step fails, or the new version ends before it serves, the old programs come back and the page says why. If a new version does not even start, stop the hub and put them back by hand, in their folder:

```sh
for name in dtech-aidlc dtech-aidlc-mcp dtech-aidlc-web; do mv "$name.previous" "$name"; done
```

There is no command for updates, on purpose: an agent session must not start one. Where the hub cannot update itself, the page says so:

| Install | What the page shows |
|---|---|
| Docker | the version and the command to run on the Docker host |
| Windows, other processors, a folder the hub cannot write, a build folder | the reason, and a link to this guide |

### Update a build from source

```sh
git pull
cargo install --path crates/cli --locked
# and the web app, as in step 3
```

## 7. Web app access

`dtech-aidlc-web` listens on `127.0.0.1` only, port `--port <n>`, else the saved port (`dtech-aidlc port <n>`), else 7420. It prints the URL with the access token once; `dtech-aidlc token show` prints it again. `DTECH_AIDLC_HOME=<absolute path>` moves `~/.dtech-aidlc`, useful to try things without touching your real registry.

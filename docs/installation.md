# Install dtech-aidlc

How to install the binaries, add dtech-aidlc to a project, and set up a hub. How to use it afterwards is in the [CLI runbook](cli-runbook.md).

## 1. Requirements

| Need | For |
|---|---|
| Rust 1.100 (`rustup`) | building every binary |
| [Claude Code](https://code.claude.com) | running the stages (slash commands, subagents, MCP server) |
| `git` (2.31+ for hub GitHub method B) | intents, worktrees |
| `gh` (2.40+ to switch accounts) | hubs only: PRs, CI, repo access checks |
| macOS keychain or Linux `secret-tool` (libsecret-tools) | hubs only: storing AI keys and a GitHub PAT |

## 2. Install the CLI and MCP server

```sh
git clone https://github.com/doitsu2014/my-aidlc && cd my-aidlc
cargo install --path crates/cli --locked   # installs dtech-aidlc and dtech-aidlc-mcp
dtech-aidlc --version
```

## 3. Install the web app (optional)

`dtech-aidlc-web` serves the Monitor, Settings and, in a hub, the Board and runner. It is a Leptos app: build the site first, then install. Run both from the repo root.

```sh
rustup target add wasm32-unknown-unknown
cargo install cargo-leptos --locked --version 0.3.13
LEPTOS_TAILWIND_VERSION=v4.3.5 cargo leptos build --release
cargo install --path crates/web --locked   # embeds target/site
```

cargo-leptos downloads the pinned Tailwind CLI, `wasm-bindgen-cli` and `wasm-opt`; no Node or npm is needed. If you skip the site build, the server and `/api` still work but the pages are not interactive (the build prints `site not built: …`). Tested on macOS and Linux; Windows is best effort.

**Docker instead:** `docker compose -f deploy/compose.yaml up -d --build` runs the web app with a hub in a container. See [deploy/README.md](../deploy/README.md).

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

```sh
git pull
cargo install --path crates/cli --locked
# and the web app, as in step 3
dtech-aidlc install          # in each project: refreshes agents, commands, deny rules and hooks
```

Project extensions in `.dtech-aidlc/agents/` and `.dtech-aidlc/templates/` stay in the project and are not touched.

## 7. Web app access

`dtech-aidlc-web` listens on `127.0.0.1` only, port `--port <n>`, else the saved port (`dtech-aidlc port <n>`), else 7420. It prints the URL with the access token once; `dtech-aidlc token show` prints it again. `DTECH_AIDLC_HOME=<absolute path>` moves `~/.dtech-aidlc`, useful to try things without touching your real registry.

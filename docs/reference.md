# dtech-aidlc reference

Details that used to live in the README. For how to run the loop, read the [runbook](runbook.md); for every command with its flags, the [cheatsheet](cheatsheet.md); for how it is built, the [architecture docs](architecture/README.md).

## Install details

The web toolchain is pinned: Rust 1.100 with the `wasm32-unknown-unknown` target, cargo-leptos 0.3.13, and the standalone Tailwind CLI v4.3.5 (cargo-leptos downloads it, and the matching `wasm-bindgen-cli` and `wasm-opt`; no Node or npm). Run both web commands from the repo root (`.cargo/config.toml` sets `LEPTOS_OUTPUT_NAME`).

`cargo install --path crates/web` without the site build still installs a working server and `/api`, but the pages are not interactive: the build prints `site not built: …` and the server prints `monitor: UI assets not embedded; …` at startup. The site build is tested on macOS in CI and on Linux by the Docker release build; on Windows it is best effort. Soft budgets, not gates: binary ≤ 25 MB, wasm ≤ 3 MB, a cold CI `site` job ≤ 15 min.

To run the web app in a container instead, see [deploy/README.md](../deploy/README.md).

### What `dtech-aidlc install` writes

`install` writes the 6 subagents and 8 slash commands to `.claude/`, adds the 5 typed-gate deny rules to `.claude/settings.json` and registers the MCP server in `.mcp.json`. If `.dtech-aidlc/config.json` is missing, it is created as `{}`; an existing file is left unchanged. Your other settings and servers stay. Restart Claude Code and approve the `dtech-aidlc` server. Rerun `dtech-aidlc install` after upgrading the binary to refresh installed prompts and commands.

### Related repositories (`repos.json`)

Related git repositories belong in `.dtech-aidlc/repos.json` (user-edited; install never creates or rewrites it):

```json
{
  "repos": [
    { "name": "payments-api", "url": "https://github.com/org/payments-api.git" }
  ]
}
```

The required `repos` array contains entries with a unique, non-empty `name` and a non-empty `url`. Run `dtech-aidlc repos` to list them. URLs are listed only; repositories are not cloned or fetched. Inside a hub the shape is `{name, github, path?, default_branch?, description}`, managed with `dtech-aidlc repos add|edit|delete|check` or Settings → Repos.

## CLI at a glance

```text
dtech-aidlc install [--harness claude]
dtech-aidlc init --hub <dir> [--name "<n>"]         create and register a hub
dtech-aidlc config model [<agent> <model>]          opus | sonnet | haiku | fable | inherit | claude-<id> | default
dtech-aidlc repos                                   list .dtech-aidlc/repos.json (the hub shape inside a hub)

dtech-aidlc task new "<title>" [--type feature|story|bug] [--description "…"] [--hints a,b]   hubs only
dtech-aidlc task list | show <id> | done <id>
dtech-aidlc start "<idea>" --task <id> [--hints a,b]

dtech-aidlc start "<idea>" [--parent <id>]
dtech-aidlc status [<id>]
dtech-aidlc next [<id>]
dtech-aidlc report [<id>] <stage>

dtech-aidlc approve <id> <stage> [--note "…"] [--revision <r>]   people only
dtech-aidlc reject  <id> <stage> --note "…" [--revision <r>]     people only
dtech-aidlc back    <id> <stage> --note "…"         people only: go back to an earlier stage
dtech-aidlc skip    <id> <stage> --reason "…"       people only
dtech-aidlc close   <id> --reason "…"               people only

dtech-aidlc decide <id> <approve|reject|back|skip|close|plan-accept> [<stage>] [--note "…"]   Claude, after you answer a question

dtech-aidlc hub run [--hub <name>]                  run the hub's queue in this terminal, no web app (Unix)
dtech-aidlc intent model <id> <model|default>       the model for the intent's next sessions (a running one keeps its own)
dtech-aidlc monitor [<id>] [--repo <name>] [--limit <n>]   the Monitor data as text: intents, events, one intent's timeline
dtech-aidlc-web [--port <n>] [--hub <name>]         dashboard for all registered repos (default port 7420); board in hub mode
dtech-aidlc token show|rotate                       print or replace the fixed access token
dtech-aidlc github status [--json] | login | logout [--user <l>]   [--hub <name>]: the machine gh accounts
dtech-aidlc github method <A|B> | set-token | remove-token        [--hub <name>]: method B PAT (stdin)
dtech-aidlc ai status [--json] | use <p> | set-key <p> | remove-key <p> | test <p> [--json] | models <p>   AI profiles
dtech-aidlc telemetry collect-session [--hook]      JSON envelope on stdin
```

Add `--json` to any command. MCP tools: `start`, `status`, `next`, `report`. The full table, settings commands and error fixes are in the [cheatsheet](cheatsheet.md#commands).

## Hub runner notes

The runner itself (states, worktrees, Retry, binaries) is described in the [runbook](runbook.md#the-runner-in-a-hub-unix) and [04 · Runner](architecture/04-runner.md). A few points not spelled out there:

- **Cost.** A new task intent (`start --task` or the board's Add intent) is queued at once, so a running `dtech-aidlc-web` starts a session for it straight away. Plain intents run only after **Run** on the intent page.
- **AI profiles** (Settings → AI or `dtech-aidlc ai`): `machine` (Claude Code's login on this machine, the default; log in with `claude` once first), `apikey`, `endpoint` (an LLM gateway, `format` `anthropic` or `openai`) and `oauth` (Sign in with Claude). Map `opus`/`sonnet`/`haiku`/`fable` to model ids; **Test** sends one tiny request per model through the runner's own env. Each stage records the profile and model it ran with.
- **Live log and model.** Each session's events land in `.dtech-aidlc/intents/<id>/runs/<stage>-<n>.log` as readable lines while it runs (`tail -f` it, or watch the intent page's Live log). An intent's model (`dtech-aidlc intent model` or the Runner card) sets the `--model` of that intent's next top-level runner session; stage agents keep their `config model`; `inherit` means the AI profile's default. The running `claude -p` keeps the model it started with.
- **GitHub method B** scopes: a fine-grained PAT with Contents RW, Pull requests RW, Metadata R, Checks R and Actions R, limited to the hub repos. Sessions and Check access then use `GH_TOKEN` and an env-only git credential helper (git 2.31+), never the machine login. Method A keeps the machine `gh` accounts, with a device-code **Sign in** on the board. The hub never merges a PR.
- **What a hub kept in git should ignore:** `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/`, `.dtech-aidlc/repos/`, `.dtech-aidlc/gh-b/`, `.dtech-aidlc/ai-test/` and `.dtech-aidlc/ai-tests.json`.

Security limits (allowlisted env, deny rules, keychain) are in the [runbook](runbook.md#the-runner-in-a-hub-unix) and [06 · Security](architecture/06-security.md).

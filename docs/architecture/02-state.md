# 02 · State

All durable state is files. JSON and Markdown hold workflow state; SQLite holds telemetry. There is no server-side database and no network store.

## Machine home

Path: `$DTECH_AIDLC_HOME` (must be absolute), else `$HOME/.dtech-aidlc` (`USERPROFILE` on Windows). The directory is mode 0700.

| File | Content | Written by |
|---|---|---|
| `registry.json` | `{"roots":[{path, name, kind?:"hub"}]}` | `install` (repo), `init --hub` (hub), Settings → Registry |
| `token` | Board token, 32 hex characters, mode 0600 | first start of `dtech-aidlc-web`; `token rotate` |
| `app.json` | `{"port": n}` (default 7420) | Settings → Access, `dtech-aidlc port` |
| `settings-audit.jsonl` | Machine-scope settings changes | `audit::record` |

Other environment variables read by core: `DTECH_AIDLC_ACTOR` (actor name in audit), `CLAUDECODE` (marks the origin as Claude), `DTECH_AIDLC_TELEMETRY=off` (disables telemetry), and `CLAUDE_CONFIG_DIR` (transcript location).

## Mode 1 repo

`dtech-aidlc install` writes:

```text
<repo>/
├── .claude/
│   ├── agents/<agent>.md          7 agents, model: line rewritten from config
│   ├── commands/<cmd>.md          9 slash commands
│   └── settings.json              + permissions.deny for gate commands
│                                  + hooks Stop/SessionEnd → telemetry collect-session
├── .mcp.json                      mcpServers.dtech-aidlc = dtech-aidlc-mcp --project .
└── .dtech-aidlc/
    ├── config.json                {"agents": {agent: model}}
    ├── repos.json                 optional
    ├── lessons.md                 optional, fed into Plan
    ├── agents/  templates/        optional project extension layer
    ├── intents/<id>/
    │   ├── state.json             stages, statuses, revisions, history
    │   └── intent.md · spec.md · plan.md · test-report.md · review.md · maintain.md
    └── telemetry/
        ├── telemetry.db           SQLite (WAL)
        ├── .gitignore             "*"
        └── events-*.jsonl         legacy, imported once
```

## Hub

`dtech-aidlc init --hub <dir>` creates a hub and registers it. On top of the Mode 1 layout (intents, extensions, telemetry), a hub has:

```text
<hub>/.dtech-aidlc/
├── config.json              name, description, gates, max_parallel (1–16), stage_timeout,
│                            claude_bin, ai (profiles), github (method), hub_id — no secrets
├── repos.json               [{name, github: "owner/repo", path?, default_branch?, description}]
├── tasks/t-NNNN/task.json   {id, title, description, status, repo_hints, intents}
├── intents/<id>/
│   ├── state.json · *.md
│   ├── runner.json          runner state for this intent
│   └── runs/<stage>-<n>.log session output
├── repos/<name>/            base clones (unless the repo has its own path)
├── worktrees/<id>/<repo>/   one worktree per intent per repo, branch aidlc/<id>
├── ai-tests.json            last AI profile test results
├── settings-audit.jsonl     hub settings changes
├── extensions-audit.jsonl   hub extension saves
└── runner.lock              exclusive lock held by the active runner
```

Secrets (AI keys, GitHub PAT) are **never** in these files. They live in the OS keychain under service `dtech-aidlc-hub/<hub_id>/…`; see [04](04-runner.md#secrets).

## Intent `state.json`

| Field | Meaning |
|---|---|
| `id`, `title`, `parent`, `created` | identity; `parent` links an intent that continues an earlier one |
| `task` | owning task id (hub only) |
| `stage` | cached current position, rewritten on every save (`plan` … `maintain`, `done`, `closed`) |
| `stages.<stage>.status` | `pending` · `ready` · `approved` · `skipped` |
| `stages.<stage>.policy` | `delegated` or `human`, snapshotted once when the stage opens, only when `config.json` defines gates (hubs) |
| `stages.<stage>.artifact_revision` · `revision` · `review_revision` | hashes recorded by `report`; decisions must name them |
| `stages.<stage>.stale` | artifact predates a reject or back |
| `repos` | affected repos, frozen when Design is approved (hub only) |
| `history[]` | `{at, action, stage, by, via, origin, note}`; gate entries add `decision, actor, revision, reason` |
| `closed` | `{at, note}` when the intent was closed |

Revisions use the format `fnv1a64:<16 hex>:<length>` (`util::fingerprint`). For Build, `revision` is prefixed `plan:` and `review_revision` is `build:` + a hash of the git diff and untracked files.

## Telemetry store

- `telemetry.db` (SQLite, WAL). The `events` table receives every core operation, because each one is wrapped in `traced()`, so the CLI, MCP and web record the same way.
- Events carry ids, names, outcomes and timings only: no content, no secrets.
- Token usage comes from Claude Code's `Stop` and `SessionEnd` hooks, which run `dtech-aidlc telemetry collect-session --hook`.
  - `session_usage::collect` reads the hook JSON and checks that `cwd` matches the project root.
  - It then parses the transcript JSONL (plus subagent files) and attributes the turns to intent ids found under `intents/`.
  - Each snapshot replaces that session's `usage_turns` rows.
- Writes use `BEGIN IMMEDIATE`, a process mutex and a 2 s busy timeout.

## Atomic writes and locks

| Mechanism | Covers | Scope |
|---|---|---|
| `util::write_atomic` (write `<path>.tmp`, then rename) | `state.json`, `config.json`, `task.json`, `registry.json`, install outputs, extensions | crash-safe single file |
| `create_dir` reservation | new intent and task ids | cross-process |
| `runner.lock` (`try_lock`) | one runner per hub | cross-process |
| `EXT_LOCK` + expected revision (409) | hub extension saves | in-process mutex + optimistic check |
| SQLite busy timeout + mutex | telemetry | cross-process |
| `O_APPEND` without a lock | `*-audit.jsonl` | line-atomic in practice |

**Not locked:**
- **One intent:** concurrent writers to the same intent can lose an update (no per-intent lock; out of scope per BRD 00 §9).
- **Registry:** writes are last-write-wins.
- **`runner.json` and `ai-tests.json`:** their locks are per process only, so the CLI and the web server can race on them.

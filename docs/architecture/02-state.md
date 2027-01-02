# 02 · State

Durable state is files plus one machine SQLite database. JSON and Markdown hold workflow state (intents, config, extensions); `<home>/dtech-aidlc.db` holds the registry, saved port, audits, hub tasks, runner state, AI test results and the telemetry of every root. There is no server-side database and no network store.

## Machine home

Path: `$DTECH_AIDLC_HOME` (must be absolute), else `$HOME/.dtech-aidlc` (`USERPROFILE` on Windows). The directory is mode 0700.

| File | Content | Written by |
|---|---|---|
| `dtech-aidlc.db` | The machine database (SQLite, WAL, mode 0600 on Unix; a symlinked file is refused), see below | `db::open` (any command); the first open runs the one-time import |
| `token` | Board token, 32 hex characters, mode 0600 | first start of `dtech-aidlc-web`; `token rotate` |
| `assistant/<hub fingerprint>/` | Work folder of the Assistant's Claude Code, so `--resume` finds a chat. `.claude/settings.local.json` in it holds what a person allowed with "always allow" | `terminal_launcher`, Claude Code |
| `images/<hub fingerprint>/` | Images of chats and task descriptions, in `drafts/`, `chats/<chat>/` and `tasks/<task>/`. Folders 0700, files 0600. Outside the hub, so git never sees them | `images` |

### Machine database

`db::open(home)` creates the schema (`PRAGMA user_version = 5`; versions 2 to 4 only add tables. Version 5 adds two, drops the two that only 2.43.0 had, and expires the open proposals, in one transaction. To go back to an older version, put the copy of the file back). No foreign keys: rows of a root are keyed by its canonical path (`db::key`), so `registry remove` never deletes data rows and re-registering the same path shows them again. A moved hub's rows stay under the old path (no relink yet).

| Table | Content | Written by |
|---|---|---|
| `meta(key, value)` | `machine_imported` marker | migration |
| `imported_roots(path, at)` | roots already imported | migration |
| `roots(id, path UNIQUE, name UNIQUE, hub)` | the registry; order = `id` | `install` (repo), `init --hub` (hub), Settings → Registry |
| `app(key, value)` | saved port (default 7420); `terminal.on` and `terminal.skip_permissions`, `1` or no row (off) | Settings → Access, `dtech-aidlc port`, `dtech-aidlc terminal` |
| `audit(id, scope, log, json)` | `scope` `machine` or the hub's key; `log` `settings`, `extensions`, `assistant` (confirmed proposals: the person, `via` `assistant`) or `terminal` (Terminal view: on and off, open and close, start and end of Claude Code, permission answers given in the chat; no text that was typed or shown), or `removals` (`{id, outcome, by, origin, via, started_at, at, repos}`, `outcome` `started`, `removed` or `partial`; a task deletion adds `task`, `discarded_unsaved` and `discarded`) | `audit::record`, extension saves, `removal::remove`, `task_deletion::delete`, `assistant::confirm`, `terminal`, `terminal_service` |
| `tasks(hub, id, n, json)` | hub tasks `{id, title, description, type, status, repo_hints, intents}` (`type` absent on older rows) | `task` |
| `runner(hub, intent, json)` | runner state per intent | `runner::update` |
| `ai_tests(hub, profile, json)` | last AI profile test results | `ai::record_test` |
| `session_live(hub, intent, json)` | what the newest hub session of an intent shows: state, main session and active subagents with their tokens, and the last compaction request | `runner_loop` (the view, on its tick, only when it changed), `session_live::request_compact` (the request) |
| `assistant_chats`, `assistant_messages`, `assistant_actions`, `assistant_memory` (all with `hub`) | chats, their messages, proposals, and saved or proposed memory. The history of a chat with a session row is read from Claude Code's transcript; its messages have a row only for what was sent from the chat | `assistant`, `assistant_run`, `assistant_tools` (proposals only) |
| `assistant_sessions(hub, chat, config, mode, ended_ms, reason, stopped_ms)` | the Claude Code session of a chat: its configuration folder, permission mode, end and a Stop that Claude does not know of yet. A chat without a row is from an older version | `assistant` |
| `assistant_deliveries(message, line)` | the transcript line of a message sent from the chat | `assistant` |
| `images`, `message_images` | an image (owner, name, type, size, sides) and the images of a message in order | `images` |
| `image_sessions(hub, task, session, config, tmp)` | sessions that could read the images of a task, with the folders where Claude Code keeps their copies; needed to delete them with the task | `images`, from `runner_loop` before the session starts |
| `events(id, root, ts, event, trace_id, …, json)` | telemetry events; indexes on `root`, `(root, trace_id)`, `(root, session_id)` | `store::record_event` |
| `usage_turns(root, session_id, source, turn, owner, …)` | token usage per turn | `store::record_session` |

**One-time import (`migrate`).** The first open imports `registry.json`, `app.json` and `settings-audit.jsonl` in one transaction, sets `meta.machine_imported`, then renames each to `<name>.migrated` (never deleted; `.migrated.<n>` if that exists). An invalid `registry.json` or `app.json` stops the migration and every command with an error naming its full path; nothing is imported and the file is untouched. Each registered root whose folder exists is then imported once, in its own transaction recorded in `imported_roots`: its audits, `tasks/` (→ `tasks.migrated/`), each `runner.json` (→ `runner.json.migrated`), `ai-tests.json`, and `telemetry/telemetry.db` (else `events-*.jsonl`), with `telemetry/` → `telemetry.migrated/`. An invalid hub file is reported on stderr and as a machine audit row (group `migration`) and kept. Old files changed or re-created after the import are ignored.

### A compaction request

```mermaid
stateDiagram-v2
    [*] --> requested: Compact, or session <id> --compact
    requested --> done: an agent of the session compacted
    requested --> failed: 10 minutes · request rejected · targets ended · main turn ended with no target active · session ended or runner restarted
    done --> [*]
    failed --> [*]
```

A failed request never changes the run. How the runner carries it out is in [04](04-runner.md#session-view-and-compaction).

Backup: copy `dtech-aidlc.db` while no dtech-aidlc process runs.

### Folder of an open terminal

While a terminal is open, the hub has a folder with a random name (mode 0700) in the temp directory: the private socket, and for each start of Claude Code the system prompt with the saved memory, the chat mod and the session settings. It is removed when the terminal closes.

Other environment variables read by core: `DTECH_AIDLC_ACTOR` (actor name in audit), `CLAUDECODE` (marks the origin as Claude), `DTECH_AIDLC_TELEMETRY=off` (disables telemetry), and `CLAUDE_CONFIG_DIR` (transcript location).

## Mode 1 repo

`dtech-aidlc install` writes:

```text
<repo>/
├── .claude/
│   ├── agents/<agent>.md          7 agents, model: line rewritten from config
│   ├── commands/<cmd>.md          9 slash commands
│   └── settings.json              + permissions.deny for gate commands, intent remove and task delete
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
    └── telemetry.migrated/        only after the one-time import of an old telemetry/ folder
```

Telemetry rows live in the machine database, keyed by the repo's path; no per-root `telemetry/` folder or `.gitignore` is created.

## Hub

`dtech-aidlc init --hub <dir>` creates a hub and registers it. On top of the Mode 1 layout (intents, extensions), a hub has:

```text
<hub>/.dtech-aidlc/
├── config.json              name, description, gates, max_parallel (1–16), stage_timeout, auto_compact,
│                            claude_bin, ai (profiles), github (method), hub_id — no secrets
├── repos.json               [{name, github: "owner/repo", path?, default_branch?, description}]
├── intents/<id>/
│   ├── state.json · *.md
│   └── runs/<stage>-<n>.log session output
├── repos/<name>/            base clones (unless the repo has its own path)
├── worktrees/<id>/<repo>/   one worktree per intent per repo, branch aidlc/<id>
├── worktrees/.trash/        worktrees a removal moved aside, and the locks; ignored by git
│   ├── <id>.lock            lock of a removal, a session start or a save of a stage file; empty, never deleted
│   ├── <id>.state.lock      lock of one write of the intent's state.json; empty, never deleted
│   └── <id>/checking/       moved, not yet approved for deletion: complete, goes back
│       <id>/delete-<ms>/    checked twice and recorded: may only be deleted
└── runner.lock              exclusive lock held by the active runner
```

Tasks, runner state, AI test results and the hub's settings and extensions audits are rows in the machine database, keyed by the hub's path (see [Machine database](#machine-database)).

Secrets (AI keys, GitHub PAT) are **never** in these files. They live in the OS keychain under service `dtech-aidlc-hub/<hub_id>/…`; see [04](04-runner.md#secrets).

### Removed worktrees

`core::removal` never deletes a worktree in place. It renames `worktrees/<id>` to `checking`, checks everything again, records `started`, renames to `delete-<ms>` and only then deletes, repo by repo. So `worktrees/<id>` always holds complete worktrees or does not exist, and the folder name tells the next removal or session start what to do after a crash. An intent id has no dot, so `.trash` is never an intent's folder.

`core::task_deletion` uses the same folders, locks and records for every intent of a task. Before the move it computes a code of the unsaved work, and after the move it computes it again; the paths in the code are relative to the worktree, so both are equal unless something changed. A changed code puts every worktree back. The task is marked deleted last, so after a crash it is still listed and the next try goes on: what is in `checking` is put back and checked again, and what is in `delete-<ms>` was approved and is deleted without a question.

An intent is hidden on Monitor when the `removals` log has a `removed` line for it, it is still done or closed, and its history has no `back` or `reject` at or after that line's `started_at`. `state.json` and the telemetry are not changed.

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
| `stages.<stage>.edited` | `{by, at}` when a person saved the file on the intent page; removed by the next report, reject or back |
| `repos` | affected repos, frozen when Design is approved (hub only) |
| `model` | the model the intent's next runner sessions use (alias, `inherit` or id); absent = the agents' configured models (hub runner only) |
| `history[]` | `{at, action, stage, by, via, origin, note}`; gate entries add `decision, actor, revision, reason`; a model change is `action: "model"` with the model (or `default`) as `note` |
| `closed` | `{at, note}` when the intent was closed |

Revisions use the format `fnv1a64:<16 hex>:<length>` (`util::fingerprint`). For Build, `revision` is prefixed `plan:` and `review_revision` is `build:` + a hash of the git diff and untracked files.

## Telemetry store

- The `events` and `usage_turns` tables of `dtech-aidlc.db`, every row keyed by `root`. The `events` table receives every core operation, because each one is wrapped in `traced()`, so the CLI, MCP and web record the same way.
- Events carry ids, names, outcomes and timings only: no content, no secrets.
- Token usage comes from Claude Code's `Stop` and `SessionEnd` hooks, which run `dtech-aidlc telemetry collect-session --hook`.
  - `session_usage::collect` reads the hook JSON and checks that `cwd` matches the project root.
  - It then parses the transcript JSONL (plus subagent files) and attributes the turns to intent ids found under `intents/`.
  - Each snapshot replaces that session's `usage_turns` rows.
- Writes (`store::record_event`, `store::record_session`) are one `BEGIN IMMEDIATE` transaction each, retried while the database is busy for up to 2 s in all. With `DTECH_AIDLC_TELEMETRY=off` they return before opening the database; reads still work.
- Reads: `telemetry::query` / `usage` open the default database (an open failure is 503 `store_unavailable` for the whole Monitor request); `query_with` / `usage_with` take a given connection.

## Atomic writes and locks

| Mechanism | Covers | Scope |
|---|---|---|
| `util::write_atomic` (write `<path>.tmp`, then rename) | `state.json`, `config.json`, `repos.json`, install outputs, extensions | crash-safe single file |
| `create_dir` reservation | new intent ids | cross-process |
| SQLite `BEGIN IMMEDIATE` transaction (WAL, busy timeout) | registry add/remove, task id allocation (`MAX(n)+1` + insert), runner `update`, AI test results, audit appends, telemetry | cross-process |
| `runner.lock` (`try_lock`) | one runner per hub | cross-process |
| `worktrees/.trash/<id>.lock` (`try_lock`) | a removal, a task deletion, a session start and a save of a stage file of one intent | cross-process |
| State lock `worktrees/.trash/<id>.state.lock` | every write of an intent's `state.json`, only in `state_file` | cross-process |
| `EXT_LOCK` + expected revision (409) | hub extension saves | in-process mutex + optimistic check |

**One writer of `state.json`.** `state_file` reads and checks without a lock, then takes the state lock, compares the file byte for byte with what was read, and saves. When it changed, nothing is saved and the writer starts again, at most 5 times. After that, or after 2 s of waiting for the lock, the answer is 409 `state_busy`. Git, hooks, network, database and telemetry never run under this lock. The order is worktree lock first, then state lock. Programs before 2.42.0 do not know it, so restart them all at the update.

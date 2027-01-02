# 04 · Runner

The runner drives hub intents end to end. It spawns one unattended `claude -p` session per stage and waits at human gates. It lives in `core::runner` (state) and `core::runner_loop` (the loop, Unix only).

## Who runs it

| Host | How | Notes |
|---|---|---|
| `dtech-aidlc-web` | a thread started with `run_until` | skipped with `--no-run`, or when another process holds the lock |
| `dtech-aidlc hub run` | `run_forever` in the CLI | stopped with Ctrl-C it leaves its sessions running; the web host kills them (BRD 08) |

Only one runner per hub can be active. It holds an exclusive OS file lock on `<hub>/.dtech-aidlc/runner.lock`.

## Loop

```mermaid
flowchart LR
    S([start]) --> REC["recover<br/>stop leftover sessions that are surely ours → blocked"]
    REC --> T["tick (every 1 s)"]
    T --> D["for each run: decide(state, intent) → move"]
    D --> A["apply: spawn / kill / requeue / await / done"]
    A --> T
    T -->|stop| SH["shutdown: kill all sessions → blocked"]
```

**How a session is recognised** (`process.rs`, `runner_loop::session`). Beside the pid, the run records when the process was born: on Linux its start in clock ticks since the system started, with the boot id; on macOS the start time that the system stored, read in UTC. Neither moves when the clock is set. What `ps` shows on Linux does move, so it is only used for runs of versions up to 2.36.1, which recorded nothing else.

| Answer | `recover` (runs in `running` or `paused`) | Deleting worktrees (`intent remove`, task Delete) | Starting the next session |
|---|---|---|---|
| surely the session | stops its group | refused | it is stopped first |
| not known | signals nothing; the block reason names the process | refused; the message names the process and what to do | signals nothing and **starts no session**: the run is blocked, keeps the process, and the reason names it |
| surely gone | nothing to stop; clears the pid of a run without a birth | not refused for this reason | starts |

**One session per run.** The run records one process, so a second session would make the hub forget the first. `Runner::start` is the only place that spawns a stage session. With the intent's lock held it reads the run again, starts nothing when the run is no longer `queued`, and asks about the earlier session (`end_earlier`). Resume, Retry, Answer and Go back do not ask: they succeed and queue the run, and the next start decides. A session that outlives KILL (for example in a disk wait) keeps the run `queued` with "its earlier session is still stopping"; it is signalled once, and later ticks only ask whether it has ended. A session that this runner started and whose run is no longer `running` is stopped on the next tick, also when the run was resumed in between and waits for a slot.

Each step is wrapped so that a panic doesn't kill the thread. Runs are first come, first served, ordered by `(queued_at, id)`. A new session is spawned only while fewer than `max_parallel` are running; moves that spawn nothing don't use a slot.

## Runner states

```mermaid
stateDiagram-v2
    [*] --> queued: Run (Board / CLI)
    queued --> running: spawn claude -p
    queued --> awaiting_approval: stage ready and policy human
    queued --> blocked: an earlier session may still run
    running --> queued: stage moved on
    running --> blocked: timeout · session exited without report · ready but no delegated decision · repos-change.md written
    awaiting_approval --> queued: no longer ready, or stage moved
    blocked --> queued: Retry (retries + 1)
    queued --> done: intent finished or closed
    done --> [*]
```

- **Limits:** `max_parallel` defaults to 1 (range 1–16). `stage_timeout` defaults to `30m` (accepts `m` and `h`); the timeout in force is saved with each spawn.
- **Retries:** the runner never retries on its own. Only an explicit **Retry** from `blocked` re-queues, and it increments `retries`, which resets when the stage changes.
- **Stop:** each session runs in its own process group. `kill_group` sends TERM, waits 5 s, then sends KILL. If the stage moves on while a session is running, the session gets a 10 s grace period first.

### Persistence

- Runner state is a row in the `runner` table of `<home>/dtech-aidlc.db` (keyed by hub path and intent id). Each `update` runs in one SQLite `BEGIN IMMEDIATE` transaction, so the CLI and the web server cannot race on it. A rolled-back `add_intent` also drops the row (`runner::forget`).
- `runs/settings.json` and `<hub>/.dtech-aidlc/runner.lock` (an OS lock, released when the process dies) stay files.
- Logs are in `<intent>/runs/<stage>-<n>.log`, as readable text (see Live log below). The intent view's `log_tail` is the last 40 lines, capped at 8 KiB; the Live log reads it incrementally.

## Spawning `claude -p`

| Part | Value |
|---|---|
| Prompt | `-p --input-format stream-json`; the prompt is the first message on stdin: the loop command for plan to test, the deploy or maintain command otherwise |
| Output | `--output-format stream-json --verbose`: one JSON event per line as it happens |
| Auto-compact | `--autocompact <n>` when the hub sets a number; without the flag Claude's default applies |
| Rules | `--append-system-prompt RUNNER_RULES`: report with the CLI, no MCP, push and open PRs at Deploy, never merge |
| Settings | `--settings runs/settings.json`: permission deny rules (see [06](06-security.md)) and a telemetry Stop hook |
| Agents | `--agents <json>` from the embedded assets with resolved extensions; `--model` when set. Every agent's model and `--model` come from the intent's `model` when set (below) |
| Session agent | `--agent dtech-aidlc-loop-manager` for plan to test: the session is the loop manager itself, so the stage agent and reviewer are its direct subagents. `claude` streams no events from a nested subagent, so with the loop manager as a subagent the run log stood still while the builder worked. Deploy and maintain get no `--agent` |
| MCP | `--strict-mcp-config`: no MCP servers load |
| Dirs | `--add-dir` for the base clones (plan, design) or the intent folder (build and later) |
| cwd | the intent folder before Build; `<hub>/.dtech-aidlc/worktrees/<id>` from Build on |
| stdin / out | stdin stays open for control requests (below) and has its own writer thread; stdout and stderr are piped to two `live_log::pump` threads that append to the run log |

### Session view and compaction

`core::session_live` follows the same stdout lines as the live log. It keeps the state, the active subagents and the control replies, and reads the transcripts for the tokens of the newest response and for each compaction. The runner stores the view on its tick, only when it changed; `GET /api/intents/<id>/session` and `dtech-aidlc session <id>` read it. An unknown number is `null` and shown as "unknown".

**Active subagents** enter at `task_started` with `task_type: local_agent`, in the foreground or background, and leave at their final status.

**Compact** writes a request into that row. The runner then:

1. targets the active subagents, or the main session when there are none. It refuses when no session runs, the session is finishing, a request is open, or every target is under 40,000 tokens.
2. sends `apply_flag_settings` with a low `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`. The agent compacts before its next step, in the same turn, so no work is lost. When two more steps pass without a compaction, it halves the percent.
3. sends `100` when any agent has compacted, all targets ended, the main turn ended with no target active, or 10 minutes passed. It repeats this until `claude` confirms. An override that stays low would end an agent with "Autocompact is thrashing".

**Closing stdin.** `claude` ends only after stdin is closed. The runner closes it at a `result` when no subagent is active and the undo is confirmed. It waits at most 10 seconds for that confirmation. When no new turn starts within 60 seconds after the last subagent ended, it closes too.

**Limits.** Compaction waits for the current step, so a long build command delays it, and a summary drops detail. This uses control requests of `claude` 2.1.355: run the contract test ([runbook](../cli-runbook.md#78-checks-with-the-real-claude)) when `claude` is updated.

### Live log

`core::live_log::pump` reads each stdout line as it arrives and writes its readable form: `· session started · model …`, `thinking: …` (cut at 2000 chars), assistant text (cut at 4000), `→ Tool: <command, file_path, pattern, … or the input JSON>` and `← <first line of the result> (+N lines)` (one line, cut at 200), and `✓|✗ result: <subtype> · N turns · time · $cost`. A subagent's events (`parent_tool_use_id`) are indented with `  │ `. Lines that are not JSON (stderr, an older `claude`) are kept as they are; other event types are dropped. The AI profile key and the GitHub token are masked (`util::mask_secrets`) before the write. The pumps end when the process group closes the pipes, so the last lines may land just after the runner sees the exit.

The board polls `GET /api/intents/<id>/log?after=<offset>` (`runner::live`, `runner::log_since`): at most 64 KiB from a byte offset, ending before a cut UTF-8 char, or the last 64 KiB from its first whole line without `after` or when `after` is past the end. The answer names the `log` file and the run `state`, so the page restarts on a new run's log and reloads on a state change. The recorded log path must be relative and inside the intent folder (same guard as `log_tail`).

Sessions **report back through the CLI** (`dtech-aidlc report`, `dtech-aidlc review`), not through MCP. Before spawning, the runner validates the agent brief and extensions; an invalid brief blocks the run instead of spawning.

### Environment and secrets

```mermaid
flowchart LR
    P["parent env"] -->|"env_clear()"| X(( ))
    A["ALLOW_ENV (14 names)"] --> E["session env"]
    R["DTECH_AIDLC_ROOT"] --> E
    K1["Keychain: AI key"] --> AI["ai::spawn_vars<br/>ANTHROPIC_API_KEY / AUTH_TOKEN / BASE_URL<br/>ANTHROPIC_DEFAULT_*_MODEL"] --> E
    K2["Keychain: GitHub PAT (method B)"] --> GB["GH_TOKEN, empty GH_CONFIG_DIR,<br/>in-process git credential helper"] --> E
    E --> S["claude -p"]
```

- **Built from scratch:** the child environment is cleared, then rebuilt from the allowlist, the hub root, the AI profile variables and the GitHub method B variables.
- **Never passed:** parent `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN` and `GITHUB_TOKEN`, or any value that contains the board token. A test enforces this.

### Secrets

Keys are read from the OS keychain with `/usr/bin/security` on macOS or `secret-tool` on Linux. The secret travels over stdin, never in argv, and reaches the session only as environment variables.

## The Assistant's process

The Assistant does not use the runner, its queue or its slots. Its Claude Code runs in the terminal of the Assistant page, as an interactive session, and the chat uses the same session.

```mermaid
flowchart LR
    TV["Terminal view"] -->|"input, output"| HUB["terminal_service.rs"]
    CV["Chat box view"] -->|"messages, answers"| HUB
    HUB --> SHELL["Shell in the PTY"]
    SHELL --> LAUNCH["dtech-aidlc-web claude"]
    LAUNCH --> CLAUDE["claude in the same PTY"]
    HUB -->|"chat text, Stop, private socket"| MOD["chat mod inside claude"]
    CLAUDE -->|"hooks"| HUB
    CLAUDE -->|"writes"| LOG["Transcript"]
    LOG -->|"history, masked"| HUB
```

| Part | Value |
|---|---|
| Start | "Start Claude Code" enters `'<path>/dtech-aidlc-web' claude` into the shell, and ` --resume <id>` for Reopen. This launcher refuses a `claude` older than 2.1.352, writes the files of the session and waits for the end of `claude` |
| Session | `--session-id` for a new chat, `--resume` for one that has a transcript |
| Permission mode | `--permission-mode manual`, or `--dangerously-skip-permissions` when a person chose it |
| Settings | `--settings` with the hooks, the [deny rules](06-security.md#what-the-assistant-may-do) and a read rule for the images of the hub's chats; `--setting-sources user,local` for an AI profile of the kind `machine`, `local` for the others |
| Tools | Claude Code's own, and one tool server of the hub: `--mcp-config`, `--strict-mcp-config`, `--allowedTools mcp__hub` |
| Prompt | `--append-system-prompt-file` with the instructions and the saved memory, also after a reopen |
| Env | `spawn::child_env` and the profile's variables, without the hub root, GitHub login or board token; `CLAUDE.md`, auto-memory and `@file` are off |
| Chat to Claude | the chat mod calls `$.prompt.submit`; nothing is typed into the terminal. A message counts as delivered when the mod and the `UserPromptSubmit` hook both name its exact text |
| Claude to chat | `MessageDisplay` hooks while a reply runs, then the transcript |

The chat is open only while the hub has both the session's hooks and the mod. They have 20 seconds; after that the page says so, and a late answer still opens the chat.

## Worktrees and repos

- **Paths:**
  - Base clone: the repo's own `path`, else `<hub>/.dtech-aidlc/repos/<name>`.
  - Worktree: `<hub>/.dtech-aidlc/worktrees/<id>/<name>` on branch **`aidlc/<id>`**.
  - Branches are never deleted.
- **Preparing a Build:** at Build start the runner refuses to continue when no repos are frozen, blocks repos with `read-only` or `not-found` access, and pins each base commit. `worktree::prepare` then sorts repos by `(deploy_order, name)` and, for each one, clones if needed, fetches, and creates or reuses the branch from `origin/<default>`. It also removes worktrees of repos that left the set.
- **PRs:** at Deploy the **agent** pushes `aidlc/<id>` and opens one PR per repo, in deploy order.
- **PR and CI status:** read on demand with `gh pr list --head` per repo, cached in memory, at most one call per repo per 60 s from the Board. CI is classified as none, pending, pass or fail. There is no background polling.
- **Merging:** nobody in the system merges. The hub's own `gh` calls are limited to `pr list`, and sessions are denied `gh pr merge`.

- **Removal:** a session start, `removal::remove` and `task_deletion::delete` take the same lock, `worktrees/.trash/<id>.lock`. `Runner::start` holds it until the session's pid is recorded; if a removal holds it, the run stays `queued` with "its worktrees are being removed" until a later tick. Before `prepare`, `worktree::put_back` returns worktrees that a stopped removal left in `checking`, and blocks the run with both paths when it cannot. `prepare` also drops git's entry of a worktree whose folder is gone, then makes it again from the kept branch. A task deletion first pauses the running sessions of its intents and waits until their processes are gone, 15 seconds at most for all together. See [02](02-state.md#removed-worktrees).

## GitHub auth

| Method | Credential | Session gets |
|---|---|---|
| **A** (default) | the machine's `gh` login | nothing extra; `gh` uses its own config |
| **B** | fine-grained PAT in the keychain, service `dtech-aidlc-hub/<hub_id>`, account `github-pat` | `GH_TOKEN`, an empty `GH_CONFIG_DIR` and a process-only git credential helper |

Device login (method A) runs one `gh auth login --web` flow per process, shared by the Board and the CLI. The code expires after 900 s, and account changes are audited.

## AI profiles

| Kind | Meaning |
|---|---|
| `machine` (default when none is configured) | use the machine's Claude login |
| `apikey` | an Anthropic API key from the keychain (`dtech-aidlc-hub/<id>/ai/<profile>`) |
| `endpoint` | a gateway: `base_url` plus `auth` set to bearer or apikey |

- **Model resolution:** aliases `opus`, `sonnet`, `haiku` and `fable` map to model ids. `inherit` uses the profile's default; anything else is used as a literal model id.
- **Which model:** the intent's `model` (state.json, set with `dtech-aidlc intent model` or the Runner card) > the agent's `config model` > the agent's default (`intent::model_for`). The intent model is the top-level session's `--model` only (the loop manager, releaser or operator); every stage agent in `--agents` keeps its configured model (`spawn::agents_json`). It is read at spawn, so a change applies from the next stage or retry; a running session keeps its model. Sessions are denied `dtech-aidlc intent model`.
- **Active profile:** `ai.active`.
- **Per stage:** each spawn records `run.ai[stage] = {profile, model, model_source, at, agent, stage_agent}`: the main session's model and agent, and `{agent, model, model_source}` of the stage agent it runs. The board shows both. The live log also names the model each subagent really answers with (`· <agent> · model …`).
- **Agent per stage:** the loop manager for plan to test (the session itself, `--agent`), the releaser for deploy, the operator for maintain.
- **Test:** sends one probe per mapped model with all tools denied, and writes the results to the `ai_tests` table of `dtech-aidlc.db` (`ai::record_test`, one `INSERT OR REPLACE`). Failures are classified as `model_not_found`, `no_permission` or `error`.
- **Suggest title:** `runner_loop::ask_once` asks the active profile one question, outside any session and only when a person clicks Suggest in the Add intent form. It is one `claude -p` with `--tools ""`, one turn, no MCP, no saved session and hooks off, in `.dtech-aidlc/ai-test`, killed with its process group after 30 s. The env comes from `spawn::ai_env`, which has no GitHub login; the task text goes on stdin. `--setting-sources` is `user` for a `machine` profile, else empty, because a user `env` block could send the text to another endpoint. `title_suggest` holds the prompt, the check of the answer and the title from the task text.

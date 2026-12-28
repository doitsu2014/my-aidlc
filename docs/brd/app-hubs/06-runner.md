# BRD App-06 — Runner

| Field | Value |
|---|---|
| Area | RUN |
| Component | Hub runner (in `dtech-aidlc-web` or `dtech-aidlc hub run`) |
| Document version | 2.1 · 2026-12-28 |
| Delivered in | 2.16.0; 2.19.0 (`hub run`, `--no-run`, clean stop); 2.24.0 (live log, intent model); 2.25.0 (pause); 2.27.0 (`needs_input`); 2.29.0 (block reasons); 2.29.1 (session is the loop manager); 2.35.0 (waits for a removal); 2.39.0 (session view, compaction, auto-compact threshold); 2.42.0 (task images, level and parameters of the profile) |
| Related | [App-05 Gate approval](05-gate-approval.md), [App-07 Affected repos](07-affected-repos.md), [App-09 AI profiles](09-ai-profiles.md), [App-11 Deploy and CI](11-deploy-ci.md) |

## 1. Summary

The runner queues hub intents and spawns one unattended `claude -p` session per stage, with a fresh environment and deny rules, until a `human` gate, a question for a person, or a stop. It runs inside `dtech-aidlc-web` (default) or `dtech-aidlc hub run`, one runner per hub. Unix only.

## 2. Problem

A person had to open Claude Code and drive each stage by hand.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Hands-off stages | Person actions between `human` gates when nothing fails | 0 |
| Safe sessions | Spawned sessions with the board token | 0 |
| Bounded cost | Parallel sessions above `max_parallel` | 0 |
| Visible work | Running sessions without a live log | 0 |

## 4. Scope

**In:** queue, runner states, `max_parallel`, `stage_timeout`, spawn, env, deny rules, Run / Retry / Pause / Resume, questions (`needs_input`), live log, per-intent model, block reasons, restart recovery, context and compaction of the running session.
**Out:** sessions a person starts in a terminal (the page points to `/context`, `/status` and `/compact`), scheduling by time, distributed runners, Windows.

## 5. Users

Hub owner (Run, Retry, Pause, Answer), AI agent (spawned session).

## 6. Process

```mermaid
stateDiagram-v2
    direction LR
    [*] --> queued: Run
    queued --> running: slot free, spawn
    queued --> awaiting_approval: ready and human gate (or no delegated decision)
    running --> queued: stage moved on
    running --> needs_input: session asked a person
    needs_input --> queued: answered
    running --> blocked: timeout, exit without report, profile error, restart
    blocked --> queued: Retry or Reply
    awaiting_approval --> queued: decided
    queued --> paused: Pause
    running --> paused: Pause (session stopped)
    paused --> queued: Resume
    queued --> done: intent finished or closed
```

```mermaid
sequenceDiagram
    participant R as Runner
    participant K as Keychain
    participant A as claude -p
    R->>R: Pick next queued intent (FIFO, max_parallel)
    R->>K: Read active AI profile secret, GitHub credential
    R->>R: Build env from scratch (allowlist)
    R->>R: Write runs/settings.json with deny rules
    R->>A: Spawn (Plan–Test: --agent dtech-aidlc-loop-manager)
    A-->>R: stream-json events → live log
    A-->>R: Exit or timeout
    R->>R: Record state, usage, model, AI profile
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-RUN-01 | FIFO queue limited by `max_parallel` (default 1, 1–16) | M |
| BR-RUN-02 | `stage_timeout` (default 30m, 1m–24h): kill the session, mark blocked with the reason | M |
| BR-RUN-03 | Repairs use the loop limit (2 per stage); no automatic respawn beyond Retry, Reply, answers and Build pass 2 | M |
| BR-RUN-04 | Plan/Design run in the hub intent folder with read-only clones; Build onward run in the intent's worktrees | M |
| BR-RUN-05 | Env built from scratch: an allowlist (PATH, HOME, …), the hub root, `DTECH_AIDLC_INTENT`, AI profile, GitHub credential, `CARGO_HOME`/`RUSTUP_HOME`, `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0`; inherited `ANTHROPIC_*`, `CLAUDE_CODE_*`, `GH_TOKEN`, `GITHUB_TOKEN` removed; non-UTF-8 variables skipped | M |
| BR-RUN-06 | Session settings deny: gate commands and `decide`, reading the board token, token commands, `intent model`, `intent remove`, `task delete`, `gh pr merge`, edits to hub state, config and `dtech-aidlc.db*` (file denies are `Edit(path)` rules) | M |
| BR-RUN-07 | Board token never passed to the session; sessions load no MCP server (`--strict-mcp-config`) and report with the CLI | M |
| BR-RUN-08 | Run and Retry from the Board or `dtech-aidlc intent run\|retry`; Retry spawns exactly one session | M |
| BR-RUN-09 | On restart, `running` intents become `blocked` with a note; recovery signals only a process that is surely the recorded session. The identity is the start of the process since the system started (Linux) or its stored start time (macOS), so setting the clock does not change it; runs of versions up to 2.36.1 are compared by group, start time and argv0. When it is not known whether a process is the session, nothing is signalled, no new session is started, the note names the process, and deleting the worktrees is refused. Retry and Resume queue the run, and its next start blocks it again. This lasts only as long as the process | M |
| BR-RUN-10 | `dtech-aidlc-web --no-run` serves the board without spawning; SIGINT or SIGTERM stops every session group (kill(2) on the process group, TERM then KILL after 5 s) and marks the run `blocked` | M |
| BR-RUN-11 | Runner thread survives panics; state written only on real change | M |
| BR-RUN-12 | The `claude` binary is configurable (`DTECH_AIDLC_CLAUDE`) for tests and custom installs | M |
| BR-RUN-13 | One runner per hub: the first process to take `<hub>/.dtech-aidlc/runner.lock` runs the queue; `hub run` exits with an error when the lock is held | M |
| BR-RUN-14 | Sessions stream events (`--output-format stream-json --verbose`); the runner writes them to `runs/<stage>-<n>.log` as readable lines (thinking, text, tool calls, short results, final result; subagents indented), secrets masked; `GET /api/intents/<id>/log?after=<offset>` serves at most 64 KiB | M |
| BR-RUN-15 | Per-intent model (`dtech-aidlc intent model <id> <model\|default>` or the Runner card) is the `--model` of the intent's next top-level session (loop manager, releaser or operator); stage agents keep their configured models; applies from the next stage or retry; each change is a `model` history entry | M |
| BR-RUN-16 | Plan to Test: the session is the loop manager itself (`--agent dtech-aidlc-loop-manager`), so stage agent and reviewer steps reach the live log; Deploy runs the releaser, Maintain the operator | M |
| BR-RUN-17 | A session that needs a person runs `dtech-aidlc ask` and stops; the runner waits in `needs_input`; answers (Board survey or `intent answer`) go to `answers.md` and queue the stage; every session reads `answers.md` first | M |
| BR-RUN-18 | Pause (Board or `intent pause`) holds a queued, running, waiting or blocked intent; a running session stops on the next tick, also when the intent was resumed before that tick, and always before a new session starts; Resume queues it at its current stage. 409 `not_managed`, `already_paused`, `not_paused`, `intent_finished` | S |
| BR-RUN-19 | Every block writes its reason, stage and time to the intent history (shown on the intent page, [BR-BRD-13](04-board.md)) | S |
| BR-RUN-20 | When a Build session accepted the plan and stopped without reporting the implementation, the runner queues Build pass 2; a second such stop blocks with a reason that says so | M |
| BR-RUN-21 | Each session gets its own `--session-id`; its usage is recorded from the transcript every 15 s and when it ends, pauses, times out or the app stops | S |
| BR-RUN-22 | Before spawning, the brief and extensions are validated; an invalid brief blocks the run instead of spawning | M |
| BR-RUN-23 | Before a Deploy session starts, the hub pushes `aidlc/<id>` of every repo itself, at most 3 minutes per push, so a repo's `pre-push` hook runs in the hub. A failed push blocks the run and keeps the intent open: `push_workflow_login`, `push_workflow_token` (no `workflow` permission) or `push_failed`. Retry pushes again. A branch the remote has moved on is not a failure and is never forced | M |
| BR-RUN-24 | A report in a hub commits what is left in each worktree, with the trailers `Dtech-Aidlc-Intent` and `Dtech-Aidlc-Stage`. It is refused, and the stage stays open, when a commit hook fails (`commit_failed`), when a commit of this stage has no trailers, or when an unignored file lies under `target/` or `.dtech-aidlc/` | M |
| BR-RUN-25 | A session start and a removal of the same intent ([BR-MON-10](02-monitor.md)) take the same lock. While a removal holds it, the run stays `queued` with "its worktrees are being removed" and tries again on the next tick. The start holds it until the session's pid is recorded. Worktrees that a stopped removal moved aside go back first; if they cannot, the run is `blocked` with both paths | M |
| BR-RUN-26 | While a hub session runs, the Run log tab and `dtech-aidlc session <id>` show state, model, session id, running time, number of compactions, and tokens, window and percent of the main session and each active subagent. An unknown value reads "unknown", never 0 | M |
| BR-RUN-27 | A person can ask for a compaction (Compact, or `session <id> --compact`). It is shown as requested, done with the tokens before and after, or failed with the reason. It never ends a turn, tool call or subagent, and a failure never changes the run. Sessions may not run the command | M |
| BR-RUN-28 | `auto_compact` is `auto` or a whole number from 100000 to 1000000 (`settings workflow --auto-compact`). It applies to sessions started after the change. Claude compacts about 33,000 tokens before it | M |
| BR-RUN-29 | A session gets the reasoning level and parameters of its AI profile ([App-09](09-ai-profiles.md)). A value that is not known to work with a model of the session is left out; thinking off, temperature and top_p are left out together. The run log and the intent page name the model | M |
| BR-RUN-30 | A session of a task with images gets the image folder read-only. Its id and folders are recorded before it starts, so that the copies can be deleted with the task | M |

## 8. Non-functional requirements

- Tests use a fake `claude` script; never the real binary.
- Probe and log output masks every secret.

## 9. Data

Runner state (state, stage, pid, identity, spawns, retries, reason, per-stage AI record) is a row in the `runner` table of `~/.dtech-aidlc/dtech-aidlc.db`, keyed by hub and intent. The per-intent model is `model` in `state.json`. `intents/<id>/runs/` (settings, logs), `questions.json`, `answers.md` and `<hub>/.dtech-aidlc/runner.lock` are files.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-RUN-01 | With `max_parallel` 1, a second intent waits as queued |
| AC-RUN-02 | Killing a session marks blocked; Retry spawns one new session |
| AC-RUN-03 | Session env contains no board token and no inherited `ANTHROPIC_*` |
| AC-RUN-04 | A real `claude -p` session cannot run gate commands or merge PRs |
| AC-RUN-05 | `dtech-aidlc-web --no-run` spawns nothing; stopping `dtech-aidlc-web` leaves no `claude` child |
| AC-RUN-06 | A running session's thinking, tool calls and results, including the builder's, appear in the Live log without a reload; the log holds no raw JSON |
| AC-RUN-07 | After `intent model <id> haiku`, the next session gets `--model haiku`; stage agents keep their models; the running session is not restarted |
| AC-RUN-08 | A session that runs `ask` leaves the intent in `needs_input`, not `blocked` |
| AC-RUN-09 | Pause on a running intent stops its session and spawns nothing until Resume |
| AC-RUN-10 | With the real `claude` and a scripted model, a compaction runs every step exactly once and the override is undone, for the main session, a foreground and a background subagent |

## 11. Status and known gaps

Done, with the gaps below.

| Gap | Impact |
|---|---|
| `dtech-aidlc hub run` stopped with Ctrl-C does not stop its sessions (only the web app does) | Known gap |
| Compaction with a real model is checked by a person ([runbook 7.8](../../cli-runbook.md#78-checks-with-the-real-claude)) | Manual check |
| Windows has no runner | NFR-COM-01 |
| Real `claude` flags (`--settings`, `--agent`, `--output-format stream-json`, …) and the `Edit(path)` denies checked only by hand (AC-RUN-04) | Manual check |
| A model change cannot reach a running session | By design |
| Agents can still reach the database or hub files through Bash; denies stop mistakes, not a determined agent | Accepted |

## 12. Risks, dependencies, open questions

- **Risk:** deny rules stop mistakes, not a determined agent running as the same OS user.
- **Dependency:** the hub's `claude` must support `--agent` (2.29.1).
- **Open:** should `hub run` stop its sessions on Ctrl-C like the web app?

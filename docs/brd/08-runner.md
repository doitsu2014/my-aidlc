# BRD 08 — Runner

| Field | Value |
|---|---|
| Area | RUN |
| Delivered in | P2b · 2.16.0 (fixes in P2c, P2d; `hub run`, `--no-run`, clean stop in P3b) |
| Related | [07 Gate approval](07-gate-approval.md), [09 Affected repos](09-affected-repos.md), [11 AI profiles](11-ai-profiles.md) |

## 1. Summary

The runner queues hub intents and spawns one unattended `claude -p` session per stage, with a fresh environment and deny rules, until a `human` gate or a stop. It runs inside `dtech-aidlc-web` (default) or `dtech-aidlc hub run`, one runner per hub.

## 2. Problem

A person must open Claude Code and drive each stage by hand.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Hands-off stages | Person actions between `human` gates | 0 |
| Safe sessions | Spawned sessions with the board token | 0 |
| Bounded cost | Parallel sessions above `max_parallel` | 0 |

## 4. Scope

**In:** queue, runner states, `max_parallel`, `stage_timeout`, spawn, env, deny rules, Run/Retry, restart recovery.
**Out:** scheduling by time, distributed runners.

## 5. Users

Hub owner (Run, Retry), AI agent (spawned session).

## 6. Process

```mermaid
stateDiagram-v2
    direction LR
    [*] --> queued
    queued --> running: slot free
    running --> awaiting_approval: human gate
    awaiting_approval --> running: approved
    running --> blocked: timeout, repairs used, profile error, restart
    blocked --> running: Retry
    running --> done: Maintain approved
```

```mermaid
sequenceDiagram
    participant R as Runner
    participant K as Keychain
    participant A as claude -p
    R->>R: Pick next queued intent (FIFO, max_parallel)
    R->>K: Read active AI profile secret, GitHub credential
    R->>R: Build env from scratch, clear ANTHROPIC_* and CLAUDE_CODE_*
    R->>R: Write session settings with deny rules
    R->>A: Spawn for current stage (cwd: hub or worktrees)
    A-->>R: Exit or timeout
    R->>R: Record state, log, model, AI profile
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-RUN-01 | FIFO queue limited by `max_parallel` (default 1) | M |
| BR-RUN-02 | `stage_timeout` (default 30m): kill the session, mark blocked with log | M |
| BR-RUN-03 | Repairs use the loop limit (2 per stage); no automatic respawn beyond Retry | M |
| BR-RUN-04 | Plan/Design run in the hub intent folder with read-only clones; Build onward run in the intent's worktrees | M |
| BR-RUN-05 | Env built from scratch: PATH, HOME, AI profile, GitHub credential; inherited `ANTHROPIC_*` / `CLAUDE_CODE_*` removed; non-UTF-8 variables skipped | M |
| BR-RUN-06 | Session settings deny: gate commands, reading the board token, token commands, `gh pr merge`, edits to hub state and config files (file denies are `Edit(path)` rules) | M |
| BR-RUN-07 | Board token never passed to the session | M |
| BR-RUN-08 | Run and Retry from the Board or `dtech-aidlc intent run\|retry`; Retry spawns exactly one session | M |
| BR-RUN-09 | On restart, `running` intents become `blocked` with a note; recovery signals only processes whose recorded identity (pgid, start time, argv0) matches | M |
| BR-RUN-10 | `dtech-aidlc-web --no-run` serves the board without spawning; SIGINT or SIGTERM stops every session group and marks the run `blocked` | M |
| BR-RUN-11 | Runner thread survives panics; state file written only on real change | M |
| BR-RUN-12 | The `claude` binary is configurable (`DTECH_AIDLC_CLAUDE`) for tests and custom installs | M |
| BR-RUN-13 | One runner per hub: the first process to take `<hub>/.dtech-aidlc/runner.lock` runs the queue; `hub run` exits with an error when the lock is held | M |
| BR-RUN-14 | Sessions stream their events (`--output-format stream-json --verbose`); the runner writes them to the run log as readable lines (thinking, text, tool calls, short results, final result) as they arrive, secrets masked; the intent page shows them live (polling `GET /api/intents/<id>/log?after=<offset>`, 1.5 s) | M |
| BR-RUN-15 | Per-intent model (`dtech-aidlc intent model <id> <model\|default>` or the Runner card): wins over `config model` for the `--model` of the intent's next top-level runner session (the loop manager, releaser or operator); stage agents keep their configured models; it applies from the next stage or retry, never to the running session; each change is a `model` history entry | M |

## 8. Non-functional requirements

- Tests use a fake `claude` script; never the real binary.
- Probe and log output masks every secret.

## 9. Data

The per-intent model is `model` in the intent's `state.json`. Runner state (state, stage, pid, identity, spawns, retries, per-stage AI record) is a row in the `runner` table of `~/.dtech-aidlc/dtech-aidlc.db`, keyed by hub and intent. `intents/<id>/runs/` (settings, logs) and `<hub>/.dtech-aidlc/runner.lock` stay files.

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-RUN-01 | With `max_parallel` 1, a second intent waits as queued |
| AC-RUN-02 | Killing a session marks blocked; Retry spawns one new session |
| AC-RUN-03 | Session env contains no board token and no inherited `ANTHROPIC_*` |
| AC-RUN-04 | A real `claude -p` session cannot run gate commands or merge PRs |
| AC-RUN-05 | `dtech-aidlc-web --no-run` spawns nothing; stopping `dtech-aidlc-web` leaves no `claude` child |
| AC-RUN-06 | A running session's thinking, tool calls and results appear in the intent page's Live log without a reload; the log file holds the same readable lines and no raw JSON |
| AC-RUN-07 | After `intent model <id> haiku`, the next session gets `--model haiku` while every stage agent in `--agents` keeps its configured model; the running session is not restarted |

## 11. Status and known gaps

Done, with the gaps below.

| Gap | Impact |
|---|---|
| `dtech-aidlc hub run` stopped with Ctrl-C does not stop its sessions (only the web app does) | Known gap |
| Windows has no runner | NFR-COM-01 |
| Real `claude` flags (`--settings`, `--append-system-prompt`, `--output-format stream-json`, …) and the `Edit(path)` denies checked only by hand (AC-RUN-04) | Manual check |
| A model change cannot reach a running `claude -p`; it waits for the next stage or Retry | By design (BR-RUN-15) |

## 12. Risks, dependencies, open questions

- **Risk:** deny rules stop mistakes, not a determined agent running as the same OS user.
- **Answered (2.19.0):** the runner starts with `dtech-aidlc-web` by default; `--no-run` serves the board without it.

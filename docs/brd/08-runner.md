# BRD 08 — Runner

| Field | Value |
|---|---|
| Area | RUN |
| Delivered in | P2b · 2.16.0 (fixes in P2c, P2d) |
| Related | [07 Gate approval](07-gate-approval.md), [09 Affected repos](09-affected-repos.md), [11 AI profiles](11-ai-profiles.md) |

## 1. Summary

The runner, inside `app serve`, queues hub intents and spawns one unattended `claude -p` session per stage, with a fresh environment and deny rules, until a `human` gate or a stop.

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
| BR-RUN-06 | Session settings deny: gate commands, reading the board token, token commands, `gh pr merge`, edits to hub state and config files | M |
| BR-RUN-07 | Board token never passed to the session | M |
| BR-RUN-08 | Run and Retry from the Board; Retry spawns exactly one session | M |
| BR-RUN-09 | On restart, `running` intents become `blocked` with a note; recovery signals only processes whose recorded identity (pgid, start time, argv0) matches | M |
| BR-RUN-10 | A mode to start `serve` without spawning, and stopping `serve` stops its child sessions | M |
| BR-RUN-11 | Runner thread survives panics; state file written only on real change | M |
| BR-RUN-12 | The `claude` binary is configurable (`DTECH_AIDLC_CLAUDE`) for tests and custom installs | M |

## 8. Non-functional requirements

- Tests use a fake `claude` script; never the real binary.
- Probe and log output masks every secret.

## 9. Data

`<root>/.dtech-aidlc/intents/<id>/runner.json` (state, stage, pid, identity, spawns, retries, per-stage AI record) and `runs/` (settings, logs).

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-RUN-01 | With `max_parallel` 1, a second intent waits as queued |
| AC-RUN-02 | Killing a session marks blocked; Retry spawns one new session |
| AC-RUN-03 | Session env contains no board token and no inherited `ANTHROPIC_*` |
| AC-RUN-04 | A real `claude -p` session cannot run gate commands or merge PRs |
| AC-RUN-05 | Starting `serve` in no-run mode spawns nothing; stopping `serve` leaves no `claude` child |

## 11. Status and known gaps

Delivered P2b; recovery, flapping and panic fixes in P2c.

| Gap | Impact |
|---|---|
| ~~Starting `serve` spawns `claude -p` immediately for queued intents~~ Closed in v3 P3b: `dtech-aidlc-web --no-run` serves the board without the runner (AC-RUN-05) | — |
| ~~Stopping `serve` leaves the child `claude` running~~ Closed in v3 P3b: SIGINT or SIGTERM stops every session group and marks the run blocked (AC-RUN-05) | — |
| ~~Path deny rules ignored by Claude Code~~ Closed in v3 P3b: file denies are `Edit(path)` only (AC-RUN-04; the real `claude -p` check is manual at Test) | — |
| `dtech-aidlc hub run` stopped with Ctrl-C does not stop its sessions (only the web app does) | Known gap |
| Real `claude` flags (`--settings`, `--append-system-prompt`, …) verified only once | Manual check |

## 12. Risks, dependencies, open questions

- **Risk:** deny rules stop mistakes, not a determined agent running as the same OS user.
- **Answered (v3 P3b):** the runner starts with `serve` by default; `--no-run` serves the board without it.

# BRD CLI-04 — Telemetry, usage and the text monitor

| Field | Value |
|---|---|
| Area | TEL |
| Component | CLI `dtech-aidlc` |
| Document version | 2.0 · 2026-12-21 · Final |
| Delivered in | v2 (events, hook), 2.19.0 (text monitor), 2.20.0 (machine database), 2.25.0 (runner session usage), 2.26.0 (one connection per process), 2.35.0 (removed intents) |
| Related | [CLI-03 Registry](03-machine-registry.md), [App-02 Monitor](../app-hubs/02-monitor.md), [App-06 Runner](../app-hubs/06-runner.md) |

## 1. Summary

Every core operation records a telemetry event, and Claude Code's `Stop` and `SessionEnd` hooks record each session's token usage per intent. The CLI reads both back as text: `monitor` for all registered roots and `usage` for one intent. The web Monitor shows the same data as a dashboard.

## 2. Problem

Without numbers, nobody knows which stage is slow, which agent burns tokens, or where errors happen. The v2 telemetry was per repo and needed a running server to read.

## 3. Goals and success metrics

| Goal | Metric | Target |
|---|---|---|
| Every operation counted | Core operations without an event | 0 |
| Usage per intent | Sessions whose turns are attributed to an intent they touched | All |
| No content leaks | Artifact text, prompts or secrets in telemetry | 0 |

## 4. Scope

**In:** event recording, `telemetry collect-session [--hook]`, `usage <id>`, `monitor [<id>] [--repo] [--limit] [--json]`, `DTECH_AIDLC_TELEMETRY=off`.
**Out:** the dashboard (see [App-02](../app-hubs/02-monitor.md)); export to external systems.

## 5. Users

Developer, hub owner; Claude Code (runs the hook).

## 6. Process

```mermaid
flowchart LR
    OP["core operation<br/>(CLI, MCP, web)"] -->|"traced()"| EV[("events")]
    CC["Claude Code Stop / SessionEnd"] -->|"telemetry collect-session --hook"| SU["parse transcript + subagents"]
    SU --> UT[("usage_turns")]
    RN["Runner (every 15 s, and at end)"] --> SU
    EV --> M["dtech-aidlc monitor / usage"]
    UT --> M
    EV --> W["dtech-aidlc-web /monitor"]
    UT --> W
```

## 7. Functional requirements

| ID | Requirement | Priority |
|---|---|---|
| BR-TEL-01 | Every core operation records an event (ids, names, outcome, timing; no content) in the `events` table keyed by root path, whichever app called it | M |
| BR-TEL-02 | `telemetry collect-session [--hook]` reads the hook JSON on stdin, accepts a `cwd` anywhere inside the project, parses the transcript and its subagent files, and attributes turns to the intent ids they touch; each snapshot replaces that session's rows. `--hook` is silent and always exits 0 | M |
| BR-TEL-03 | A session started by the runner carries `DTECH_AIDLC_INTENT`, so all its turns and subagents count for that intent; the runner also records its usage from the transcript every 15 s and when it ends, is paused, times out or the app stops | M |
| BR-TEL-04 | `usage <id> [--json]` prints token usage, sessions, events and errors of one intent | S |
| BR-TEL-05 | `monitor [--repo <name>] [--limit <n>] [--json]` prints intents and the newest events of all registered roots (at most 5000 events); `monitor <id>` prints one intent's timeline; no server is started (was BR-MON-07). Intents a person removed are left out of the intent list, with a line that counts them; their events still show. `--json` has them in `removed` ([BR-MON-12](../app-hubs/02-monitor.md)) | S |
| BR-TEL-06 | `DTECH_AIDLC_TELEMETRY=off` writes no event and no usage row; reads still work | M |
| BR-TEL-07 | A telemetry write failure never fails the operation | M |
| BR-TEL-08 | No telemetry for refused requests (e.g. unknown intent ids) | S |

## 8. Non-functional requirements

- One database connection per process for writes; each write is one `BEGIN IMMEDIATE` transaction, retried up to 2 s while busy.
- Eight processes writing 100 events each finish within 5 s on every OS (concurrency test).

## 9. Data

`events` and `usage_turns` tables in `~/.dtech-aidlc/dtech-aidlc.db`, keyed by `root` (canonical root path).

## 10. Acceptance criteria

| ID | Criterion |
|---|---|
| AC-TEL-01 | After a Claude Code session that ran `next` for an intent, `usage <id>` shows its tokens |
| AC-TEL-02 | A hub runner session's tokens appear on the intent while it runs |
| AC-TEL-03 | With `DTECH_AIDLC_TELEMETRY=off`, no row is written |
| AC-TEL-04 | `monitor --json` prints valid JSON with rows from every registered root |

## 11. Status and known gaps

Done.

| Gap | Impact |
|---|---|
| A killed interactive session never reaches the `Stop` hook; its last turns are lost until the next snapshot | Minor |

## 12. Risks, dependencies, open questions

- **Dependency:** Claude Code's hook JSON and transcript format; a format change breaks attribution.
- **Open:** retention or pruning of old telemetry rows (the database grows with every root).

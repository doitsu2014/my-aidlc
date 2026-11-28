# dtech-aidlc user guide

A how-to for the people who own the work: set up a project, drive work through the AI assistant, connect the MCP server, and pull logs from the monitor. For the rules the assistant follows, see the [operating guidelines](guidelines.md). For every command and flag, see the [CLI cheatsheet](cheatsheet.md).

## 1. What you do vs. what the assistant does

| You (owner) | The assistant | The CLI |
|---|---|---|
| Say what you want built | Turns it into an intent and runs each stage | Decides the next stage and records state |
| Pick scope, depth and mode | Writes and checks the artifacts | Keeps the audit trail under `.aidlc/` |
| Approve or reject each phase gate | Asks you at every gate and waits | Refuses a gate with no approval |

You never edit `.aidlc/state.json` or `.aidlc/audit.jsonl` by hand, and you don't need to run `orchestrate` yourself.

## 2. Install and set up a project (once)

```sh
# from the dtech-aidlc checkout: installs dtech-aidlc and dtech-aidlc-mcp
cargo install --path . --locked

# from your project root
dtech-aidlc onboard --harness claude --scope solo   # or --harness deepseek; --scope team|enterprise
```

Then:

1. **Fill in `PROJECT.md`**: architecture, conventions, and the exact build, test, lint and format commands. Every agent reads it first.
2. **Declare what the environment needs** so the CLI can check it before code is written:
   ```sh
   dtech-aidlc config prerequisite set docker --check "docker info" --hint "Start Docker Desktop" --applies-to develop
   dtech-aidlc config prerequisite check
   ```
3. **Register your docs** (read in place, never copied):
   ```sh
   dtech-aidlc knowledge sources add api-spec docs/openapi.yaml --kind api-spec
   ```
4. **Check health**: `dtech-aidlc doctor` and `dtech-aidlc harness status`.

## 3. Pick scope, depth and mode

| Choice | Values | What it controls |
|---|---|---|
| Scope | `solo`, `team`, `enterprise` | Which phases run |
| Depth | `full`, `standard`, `fast` | Which stages and outputs each phase needs |
| Mode | `human` (default), `ai` | Who approves gates: you, or the AI with a written `gate-recommendation.md` |

- For a first intent or a pilot, use `standard`. Save `full` for risky work.
- Preview a combination with `dtech-aidlc scope solo --depth fast`.
- Set project defaults with `dtech-aidlc config scope team` and `dtech-aidlc config mode human`.
- In AI mode you can still keep key gates for yourself: `dtech-aidlc config gate-mode solution-direction human`.
- Split unrelated work into separate intents, one branch per intent (`feature/<intentId>`).

## 4. Day-to-day: run work through the slash command

In Claude Code, from the project root (in DeepSeek Harness the command is `/aidlc`):

```text
/dtech-aidlc Add pagination to the customer API
```

1. Write the outcome you want in plain language, not CLI flags. It is saved to `.aidlc/request.md`.
2. The assistant proposes a depth. Confirm one.
3. It runs each stage, writes artifacts under `.aidlc/intents/<intent-id>/`, and shows you the paths and a summary.
4. **At each phase gate** it asks a question with options. Pick one, or choose `Other` and type your decision, e.g. `approved — Jane Doe`. Nothing moves until you answer. Silence or a skipped question is not approval.
5. To continue later, type `/dtech-aidlc` again. To start something else, give `/dtech-aidlc <new request>`.
6. When the CLI reports `complete: true`, the intent is done.

Quick checks:

```text
/dtech-aidlc --status     # where the active intent stands
/dtech-aidlc --doctor     # validate project state
/dtech-aidlc --version
```

Juggling several intents: `dtech-aidlc intent list`, `intent pause`, and `intent resume <id>`. Approving a release candidate does **not** authorize deployment. Deploys, notifications and destructive changes each need their own explicit go-ahead.

## 5. Use the MCP server

`dtech-aidlc-mcp` lets the assistant call the workflow as MCP tools instead of shell commands. It runs locally over stdio only, with no network listener.

### Connect it

Claude Code, once per project:

```sh
claude mcp add --transport stdio aidlc -- dtech-aidlc-mcp --project <dir>
```

Or commit a `.mcp.json` at the project root (this repository ships one):

```json
{
  "mcpServers": {
    "aidlc": { "command": "dtech-aidlc-mcp", "args": ["--project", "."] }
  }
}
```

The server accepts only two options, in any order:

| Option | Values | Default |
|---|---|---|
| `--project DIR` | project root | the working directory |
| `--telemetry on\|off` | turn local telemetry recording on or off | `on` |

If the host can't find the binary, make sure `~/.cargo/bin` (or `%USERPROFILE%\.cargo\bin` on Windows) is on its `PATH`, or give the full path as `command`. For DeepSeek Harness, see the README's [MCP server](../README.md#mcp-server) section.

Once the server is connected, the `/dtech-aidlc` skill uses `status`, `queue` and `report` over MCP on its own. It uses `next` over MCP only when the project declares no prerequisites (`dtech-aidlc config prerequisite` prints `[]`), because prerequisite checks never run over MCP. Starting an intent and every other command still go through the CLI, so those appear only in `.aidlc/audit.jsonl`, not in the monitor. After upgrading, run `dtech-aidlc harness refresh` so the project gets this version of the skill.

### The four tools

| Tool | Changes state? | Inputs |
|---|---|---|
| `status` | no | `intent_id` (optional) |
| `queue` | no | none |
| `next` | **yes** | `claim` (bool), `unit` |
| `report` | **yes** | `stage`, `unit`, `result` (`complete`/`blocked`/`skipped`), `approval` (`approved`/`rejected`), `approved_by`, `approval_note`, `detail`, `needs` (list) |

Things to know:

- **Don't auto-allow `next` or `report`** in your host's permission settings, because they change project state. Auto-allowing `status` and `queue` is fine.
- `next` continues an existing intent and can't start one. Start new work with the slash command or `dtech-aidlc orchestrate next --intent-file .aidlc/request.md`.
- Prerequisites are never run over MCP. A stage that needs one is finished from the CLI.
- An approval needs `approved_by`. The name is self-asserted and doesn't authenticate anyone. Without it the call fails with `approver_required`.
- `state_conflict` means the state changed underneath. Run `status`, then retry.

## 6. Watch activity and take logs from the monitor

The MCP server writes telemetry, one JSON line per event, to `.aidlc/telemetry/`. `dtech-aidlc monitor` serves a read-only dashboard over it. Only MCP calls are recorded: commands run through the plain CLI do not appear.

### Open the dashboard

```sh
dtech-aidlc monitor              # picks a free port
dtech-aidlc monitor --port 8787  # fixed port, 1-65535
```

It prints one line on stderr:

```text
monitor: http://127.0.0.1:8787/#token=<token>  (Ctrl+C to stop)
```

Open that **full** URL in a browser on the same machine. The token changes on every run, so a bookmark won't keep working. If the page says `Token missing`, reopen the full URL (a reload drops the token). Press Ctrl+C to stop.

### Option A: copy the raw log files

The simplest way to get logs is to take the files themselves. No monitor needed:

```sh
ls .aidlc/telemetry/
# mcp-20261128T091500Z-41234-1a2b3c4d-000.jsonl   (start time, pid, session, part)

# all events, newest files last
cat .aidlc/telemetry/mcp-*.jsonl

# only failures, with jq
cat .aidlc/telemetry/mcp-*.jsonl | jq -c 'select(.outcome == "error")'

# archive them for a bug report
tar czf aidlc-telemetry.tgz .aidlc/telemetry
```

Files rotate at 5 MiB and are pruned after 7 days or once the folder passes 50 MiB, so copy them out if you need them longer.

### Option B: query the monitor's API

While the monitor runs, `GET /api/events` returns filtered events as JSON. Pass the token from the startup URL as a bearer token:

```sh
TOKEN=<token from the monitor URL>
PORT=8787
curl -s -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:$PORT/api/events?range=86400&outcome=error&limit=200" | jq .
```

| Query parameter | Values | Default |
|---|---|---|
| `range` | seconds to look back, 1-604800 (7 days) | `3600` |
| `limit` | events per page, 1-200 | `50` |
| `component` | `mcp`, `application` | all |
| `name` | `status`, `queue`, `next`, `report`, `unknown`, `protocol` | all |
| `outcome` | `ok`, `blocked`, `error` | all |
| `stage` | a stage id, e.g. `implementation-design` | all |
| `session` | 32-char session id | all |
| `trace` | trace id (`<session>-<n>`) | all |
| `cursor` | `nextCursor` from the previous page | first page |

The response holds `events` (newest first), a `summary`, `coverage` (files read, skipped lines) and `nextCursor`. To page through everything, repeat the same query with `&cursor=<nextCursor>` until `nextCursor` is `null`. Values must not be percent-encoded, and each key may appear only once.

### What a log line contains

```json
{"schemaVersion":1,"eventId":"…","timestamp":"2026-11-28T09:15:02.123Z","component":"mcp","caller":"mcp",
 "processId":41234,"sessionId":"…","traceId":"…-7","spanId":"…","parentSpanId":null,
 "event":"mcp.tool.completed","name":"report","intentId":"add-pagination-…","stageId":"red-tests",
 "durationMs":38,"outcome":"error","errorCode":"approver_required"}
```

Event kinds: `mcp.request.started`, `mcp.tool.completed`, `mcp.protocol.error`, `operation.started`, `operation.completed`, `workflow.stage_selected`, `workflow.stage_reported`, `workflow.gate_decided`. The first three have `component` `mcp`; the rest are `application`.

Never recorded: tool arguments or results, file contents or paths, approver names, prompt text, environment values or credentials. The intent id is built from the first words of your request, so keep names and secrets out of request text.

### Privacy and limits

- The monitor listens on `127.0.0.1` only and is read-only: it can't approve or change anything.
- The token ends up in terminal scrollback and browser history, so treat it like a short-lived password.
- Telemetry is not the audit record. Gate approvals live in `.aidlc/` state and audit files.
- When the writer can't keep up it drops events and prints one line on stderr, so a log can have gaps.
- To record nothing, start the server with `--telemetry off`.

## 7. When something goes wrong

| Symptom | Do this |
|---|---|
| Not sure where things stand | `dtech-aidlc status` |
| Errors, or state looks wrong | `dtech-aidlc doctor`, then fix what it reports |
| `orchestrate next` exits 3 with `blocked: true` | A prerequisite is failing. Fix the environment, then rerun `dtech-aidlc config prerequisite check` |
| Skill out of date after an upgrade | `dtech-aidlc harness status`, then `dtech-aidlc harness refresh --dry-run` |
| Monitor says `Cannot bind 127.0.0.1:N` | The port is taken. Pick another one or drop `--port` |
| Reporting a bug | Include `dtech-aidlc version`, the `doctor` output, and the telemetry files from section 6 |

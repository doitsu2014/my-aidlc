# dtech-aidlc cheatsheet

One page. For the why, read the [runbook](runbook.md).

## The loop

```
plan → design → build → test → deploy → maintain ─┐
  ↑                                                │
  └──────────── next intent (--parent) ────────────┘
```

| Stage | Slash command | Subagent | Artifact | Required sections |
|---|---|---|---|---|
| Plan | `/dtech-aidlc-plan <idea>` | `dtech-aidlc-planner` | `intent.md` | Problem · Who · Outcome · Signals of success · Out of scope |
| Design | `/dtech-aidlc-design` | `dtech-aidlc-designer` | `spec.md` | Requirements · Design · Diagrams · Acceptance criteria · Risks · Skills applied |
| Build | `/dtech-aidlc-build` | `dtech-aidlc-builder` | `plan.md` | Steps · Files touched · Risks · Proof |
| Test | `/dtech-aidlc-test` | `dtech-aidlc-tester` | `test-report.md` | Commands run · Results · Acceptance criteria check · Gaps |
| Deploy | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` | `review.md` | PR · Findings · CI status · Release decision |
| Maintain | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` | `maintain.md` | Observed · Diagnosis · Action · Lessons · Next intent |

`/dtech-aidlc-status` lists open intents and the next action.

`/dtech-aidlc-loop <id>` coordinates through Test (an unknown id is treated as a new idea and started as a new intent first) via `dtech-aidlc-loop-manager`, showing the current stage and stopping reason. It is not Claude Code `/loop` and not a recurring job: no interval parameter, no scheduled rerun. Within this loop only, delegated reviewers decide Plan, Design, Build and Test gates, plus separate Build plan acceptance. Decisions are tied to the reviewed artifact revision. On a recoverable current-stage failure the loop manager diagnoses, states a fix and retries (at most 2 repairs per stage); missing, stale or ambiguous evidence still stops. Reviewer identity and independence are not authenticated or security guarantees. Existing human workflows outside the loop remain unchanged. Resume after a decision to re-read state. It never starts Deploy or Maintain. Do not run concurrent operations on the same intent: no per-intent lock exists.

## Setup

```sh
cargo install --path crates/cli --locked   # installs dtech-aidlc and dtech-aidlc-mcp (alias)
cargo install --path crates/web --locked   # installs dtech-aidlc-web (dashboard and board)
dtech-aidlc install                  # in your project; safe to rerun
```

## Every stage, the same four steps

```sh
/dtech-aidlc-<stage> [<id>]                     # 1. Claude: brief → subagent → artifact → report
# 2. you read .dtech-aidlc/intents/<id>/<artifact>
# 3. answer Claude's gate question: Approve, Reject, Go back, Skip or close
#    (Claude runs `dtech-aidlc decide <id> …`; the permission prompt stays on)
/dtech-aidlc-<next stage>                       # 4. go on
```

No AskUserQuestion? Type the gate: `! dtech-aidlc approve <id> <stage>`, `! dtech-aidlc reject <id> <stage> --note "…"` or `! dtech-aidlc back <id> <stage> --note "…"`.

## Commands

| Command | Who | Does |
|---|---|---|
| `dtech-aidlc install [--harness claude]` | you | agents, commands, deny rules, MCP server |
| `dtech-aidlc start "<idea>" [--parent <id>]` | you, Claude | new intent at plan |
| `dtech-aidlc init --hub <dir> [--name "<n>"]` | you | create a hub (tasks, board, gate policy) and register it |
| `dtech-aidlc task new "<title>" [--type feature\|story\|bug] [--description "…"] [--hints a,b]` | you | new task `t-NNNN` in a hub (`New`, type `feature` by default) |
| `dtech-aidlc task list` / `task show <id>` | you | tasks with `suggest_done`; one task with its intents |
| `dtech-aidlc task done <id>` | you | task → `Done` (final) |
| `dtech-aidlc task edit <id> [--title] [--type] [--description] [--hints]` | you | change a task (Board: Edit) |
| `dtech-aidlc task delete <id>` | you | delete a task; its open intents are closed (Board: Delete) |
| `dtech-aidlc start "<idea>" --task <id> [--hints a,b]` | you | intent under a task (task → `Active`), hints from the task unless given |
| `dtech-aidlc status [<id>]` | you, Claude | all intents, or one in full |
| `dtech-aidlc next [<id>]` | you, Claude | brief: agent, model, inputs, output, template |
| `dtech-aidlc report [<id>] <stage>` | you, Claude | check sections → `ready` |
| `dtech-aidlc approve <id> <stage> [--note "…"] [--revision <r>]` | **you only** | `ready` → `approved`, opens the next stage; with `--revision`, only if the artifact is still that revision |
| `dtech-aidlc reject <id> <stage> --note "…" [--revision <r>]` | **you only** | stage and every later one → `pending` |
| `dtech-aidlc back <id> <stage> --note "…"` | **you only** | earlier stage and every later one → `pending`; later artifacts → `stale` |
| `dtech-aidlc decide <id> <action> [<stage>] [--note "…"]` | Claude, after your answer | runs approve, reject, back, skip, close or plan-accept with `via: ask`; not denied, permission prompt stays |
| `dtech-aidlc skip <id> <stage> --reason "…"` | **you only** | current stage → `skipped` |
| `dtech-aidlc close <id> --reason "…"` | **you only** | ends the intent at any stage → `closed` |
| `dtech-aidlc config model [<agent> <model>]` | you | list, or set a model |
| `dtech-aidlc config reload <agent>` | you | write the agent's model to its installed agent files again (Settings → Agents: Reload) |
| `dtech-aidlc repos` | you | list `.dtech-aidlc/repos.json` repository dependencies (hub shape `{name, github, path?, default_branch?, description}` inside a hub) |
| `dtech-aidlc-web [--port <n>] [--hub <name>]` | you | telemetry dashboard for all registered repos on 127.0.0.1 (port: `--port`, else `app.json`, else 7420); settings at `/settings`. One hub registered, or `--hub`: board at `/board` with gate approval. Two or more hubs need `--hub`. New hubs need a restart |
| `dtech-aidlc monitor [<id>] [--repo <name>] [--limit <n>]` | you | the web Monitor's data as text, no server: intents (stage, last event, events, errors, tokens) and the newest `--limit` events (default 20); with `<id>`, that intent's timeline |
| `dtech-aidlc hub run [--hub <name>]` | you | run the hub's queue in this terminal, without the web app (Unix); Ctrl+C stops it |
| `dtech-aidlc token show\|rotate` | you | print or replace the fixed token in `~/.dtech-aidlc/token` (`DTECH_AIDLC_HOME` moves the folder) |
| `dtech-aidlc github status [--json] [--hub <name>]` | you | the machine `gh` accounts, `(active)` marked |
| `dtech-aidlc github login [--hub <name>]` | you | `gh auth login --web` in this terminal; audited on the hub |
| `dtech-aidlc github logout [--user <login>] [--hub <name>]` | you | sign out one account (default: the active one); audited on the hub |
| `dtech-aidlc github method <A\|B> [--hub <name>]` | you | A: machine `gh` login; B: the hub's fine-grained PAT |
| `printf '%s\n' "$PAT" \| dtech-aidlc github set-token [--hub <name>]` | you | store the PAT in the OS keychain (one stdin line; a terminal echoes it) |
| `dtech-aidlc github remove-token [--hub <name>]` | you | delete the PAT from the keychain |
| `dtech-aidlc ai status [--json] [--hub <name>]` | you | AI profiles, active, masked keys (`****abcd`), last Test, keychain backend |
| `dtech-aidlc ai use <profile>` | you | make a profile active for the next spawns |
| `printf '%s\n' "$KEY" \| dtech-aidlc ai set-key <profile>` | you | store the profile's key in the OS keychain (stdin only) |
| `dtech-aidlc ai remove-key <profile>` | you | delete the profile's key |
| `dtech-aidlc ai test <profile> [--json]` | you | one tiny request per model: `ok`, `no_permission`, `model_not_found`, `error`; exit 1 when one fails |
| `dtech-aidlc ai profile set <name> < profile.json` | you | add or replace a profile from one JSON object on stdin (its fields, no name) |
| `dtech-aidlc ai profile delete <name>` | you | delete a profile and its key |
| `dtech-aidlc github login --device [--json]` | you | one-time code sign-in; prints the code and URL; Enter cancels; `signed in as <login>`, `expired` or `cancelled` |
| `dtech-aidlc github switch <login>` | you | make another signed-in account active; audited on the hub |
| `dtech-aidlc github test [--stdin] [--json]` | you | check the hub's PAT (or one from stdin, not stored) with `gh api user` |
| `dtech-aidlc settings general [--name <n>] [--description <d>]` | you | print or change the hub's name and description |
| `dtech-aidlc settings workflow [--gates <stage=policy,...>] [--max-parallel <n>] [--stage-timeout <d>]` | you | print or change gates and runner limits; given flags merge with the rest |
| `dtech-aidlc repos add <name> --github <owner/repo> --description <d> [--path <dir>] [--default-branch <b>]` | you | add a hub repo (`repos edit <name> [flags]`, `repos delete <name>`, `repos check <name>` likewise) |
| `dtech-aidlc extensions list` / `extensions show <kind> <name>` | you | the hub's extensions; `extensions save <kind> <name> --revision <r\|none> [--dry-run] < file` writes the hub layer |
| `dtech-aidlc intent run <id>` / `intent retry <id>` | you | queue an intent for the hub runner / queue a blocked one again |
| `dtech-aidlc intent pause <id>` / `intent resume <id>` | you | hold an intent (a running session stops) / queue it again |
| `dtech-aidlc intent model <id> <model\|default>` | you | the model for the intent's next sessions (wins over `config model`); a running session keeps its own |
| `dtech-aidlc registry` / `registry remove <name>` | you | the registered folders; drop one that no longer exists |
| `dtech-aidlc port` / `port <n>` / `port default` | you | the saved `dtech-aidlc-web` port (used at the next start) |
| `dtech-aidlc status <id>` (in a hub) | you | also each frozen repo's PR and CI, read live with `gh pr list` |
| `dtech-aidlc-web --no-run` | you | serve the board without running queued intents |

Every settings write is audited with `"via": "cli"` or `"via": "board"`: hub settings in `<hub>/.dtech-aidlc/settings-audit.jsonl`, the registry, port and token in `<home>/settings-audit.jsonl`.

Add `--json` to any command. `<id>` is optional for `next` and `report` when only one intent is open.

## Runner (hub, Unix)

`dtech-aidlc-web` (or `dtech-aidlc hub run`) on a hub spawns `claude -p` per stage (startup line: `runner: <n> queued, max_parallel <m>`). Only one process runs a hub's queue: the first to take `<hub>/.dtech-aidlc/runner.lock`. A second one stops (`hub run`) or serves the board without running (`dtech-aidlc-web` prints `runner: not started here: …`). New task intents queue at creation and cost tokens at once; plain intents need **Run** on the intent page.

| Runner state | Means | You |
|---|---|---|
| `queued` | waiting for a free slot (`max_parallel`) | nothing |
| `running` | a session works on the stage (Approval panel hidden) | wait, or watch the Live log (or `tail -f` the run log) |
| `awaiting_approval` | a `human` stage, Deploy or Maintain is ready | Approve or Reject on the board or CLI |
| `blocked` | timeout, a session that exited without moving the stage, a missing binary, or a repo-set change | read the reason, fix, then **Retry** (or run the `dtech-aidlc back` command shown) |
| `done` | Maintain approved | nothing |

Settings, Repos: **Check access** (`push` / `read-only` / `not-found`; unchecked is `not-checked`). Settings, GitHub: method A (Switch, Sign out, **Sign in** with a device code, or `dtech-aidlc github login`) or B (a fine-grained PAT: Test, Save, Replace, Remove, expiry warning at 7 days). Worktrees: `<hub>/.dtech-aidlc/worktrees/<id>/<repo>` on `aidlc/<id>`. Every hub intent needs an Affected repos table at Design; a hub with no repos cannot pass Design.

Settings, AI: profiles `machine` (default), `apikey`, `endpoint` (gateway `base_url` + `auth bearer|apikey`), alias map `opus`/`sonnet`/`haiku`/`fable`, `default_model` for `inherit` agents, **Test**. Keys only in the OS keychain (macOS `security`, Linux `secret-tool`); no keychain → only `machine` and method A. A missing key or keychain error blocks the stage before it spawns. Settings, Agents shows each agent's Resolved model. Limits: agents can read their own env; same-user processes can read keychain items; `DTECH_AIDLC_FAKE_KEYCHAIN` is test-only.

## Extensions (hub and Mode 1)

Order: standard → hub layer → repo layers (Build on, read from `repos[i].base`). Conflicts are errors; no side wins.

| Where | What |
|---|---|
| `/board/extensions` | hub: browse, edit and Save the hub layer, Expand wizard, audit |
| `/extensions` | Mode 1: read-only view of registered projects |
| `GET /api/extensions` | items with H/R marks, `conflict`, repos, audit |
| `GET /api/extensions/<agent\|template>/<name>` | standard, hub, repo texts, errors, preview |
| `PUT /api/extensions/hub/<kind>/<name>` | `{content, revision, dry_run?}`; 64 KiB body, 32 KiB content; 409 `stale_revision`, 400 `extension_invalid` |
| `GET /api/intents/<id>/extensions/<stage>` | the stage's resolved brief, `changed` |

Empty hub: `start` / `task new` warn on stderr; add a repo in Settings → Repos before Design.

## Session usage (installed hooks or explicit)

Checked against 20 real Claude Code transcripts. All fixtures/examples are constructed synthetic data; `available` validates the assumed adapter contract, not real-version/billing compatibility.

```sh
dtech-aidlc telemetry collect-session --json < synthetic-envelope.json
dtech-aidlc telemetry collect-session --hook < synthetic-envelope.json  # silent, exit 0
```

Use the [copyable synthetic setup](runbook.md#synthetic-manual-collection), not live transcripts. It produces `(input, output, cache reads, cache creation) = (150, 30, 500, 40)`, two responses; it includes the SQLite event and authenticated `/api/events?session=Synthetic_A` inspection. Session and trace filters are ANDed; legacy events lacking a session ID are skipped. IDs accept 1–128 ASCII letters/digits/underscores/hyphens.

| Meaning | Rule |
|---|---|
| Input / output | Fresh input; source output already includes reported thinking, never add it twice |
| Cached / writes | Cache reads are hits; aggregate cache creation is separate, not a hit or sum of its subcategories |
| Processed input | Input + reads + creation = 690 in the synthetic example, only if all are known |
| Zero / null | Explicit `0` versus unknown `null`; inspect `usage_status` and allowlisted `usage_reason` |
| Deduplication | Owning session + response ID, last usage object replaces earlier objects |
| Scope | Main transcript only; excludes foreign/fork ancestors, sidechains/subagents, teammates and unrecorded/background requests |
| Lifecycle | Same-ID resume rescans retained history; new/forked ID is separate; Stop = turn, SessionEnd = graceful end |
| Snapshots | Replacements, not deltas: newest timestamp, returned order for ties; never sum or hide newer unavailable data |
| History/window | Truncation can lower counts; no automatic backfill; newest 31 files, default 1,000 / max 5,000 events after filtering |
| Failure/privacy | Sanitized errors, local metadata-only git-ignored best-effort writes; explicit output is not a save guarantee |

`DTECH_AIDLC_TELEMETRY=off` prevents transcript reads and telemetry writes. Explicit errors exit nonzero; valid unavailable observations return null counts. `--hook` is valueless, silent even on failure, and incompatible with `--json`. Stdin is bounded to 64 KiB, transcript lines to 4 MiB. PATH failure, hook timeout/crash/disablement can leave stale or absent snapshots. The monitor's Session token usage card shows the newest snapshot per session; `unknown` means `null`.

Install **adds the [Stop/SessionEnd hooks](runbook.md#stop-and-sessionend-hooks)** (five-second timeout) to project settings, once, keeping other hooks, permissions, status line and MCP. To disable for good, set `DTECH_AIDLC_TELEMETRY=off`; removed entries come back on the next `dtech-aidlc install`.

## Models

```sh
dtech-aidlc config model                              # list
dtech-aidlc config model dtech-aidlc-tester haiku     # set
dtech-aidlc config model dtech-aidlc-tester default   # back to the prompt's default
```

Values: `opus` · `sonnet` · `haiku` · `fable` · `inherit` · a full id such as `claude-opus-5-5` · `default`.
Defaults: planner and designer `opus`, the rest `sonnet`.

## Who approves

Claude runs a gate only with `decide`, after you answer. The Claude Code permission prompt for `decide` stays on: `install` adds no allow rule. A regulated team puts `Bash(dtech-aidlc decide:*)` in managed `ask` or `deny`. Each gate records `origin` (`claude-session` or `terminal`; a typed `!` command also shows `claude-session`) and `via` (`ask` = `decide`, `cli` = typed verb). Check `via`. Details: [runbook](runbook.md#why-claude-cannot-approve).

## Stage status

| Status | Means |
|---|---|
| `pending` | not reported yet (or sent back, with a `rejected: …` or `back: …` note). `stale` shows when a later artifact is out of date; reporting the stage clears it |
| `ready` | artifact passed `report`; waiting for you |
| `approved` | you accepted it |
| `skipped` | you skipped it, with a reason |

An intent's `stage` is `closed` if you closed it; otherwise the first stage that is not approved or skipped, or `done`.

## Common errors

| Message | Fix |
|---|---|
| `plan is pending; its artifact must be reported first` | run the stage command, or `dtech-aidlc report <id> plan` |
| `… is incomplete: - empty section: ## Who` | fill that section; template hints (`<!-- -->`) do not count |
| `… does not exist; write it first` | the subagent has not written the artifact yet |
| `<id> is at stage build, not design` | approve or reject the current stage first |
| `several open intents (a, b); pass an intent id` | add the id |
| `design has nothing to reject yet` | only a reported or approved stage can be rejected |
| `build is the open stage or not reached; use reject` | `back` needs an earlier stage; use `reject` for the open one |

## Files

```
.dtech-aidlc/config.json            model per agent              commit (created as {} on install if missing)
.dtech-aidlc/repos.json             related git repositories     commit (user-edited; install does not write it)
.dtech-aidlc/lessons.md             lessons from maintain        commit
.dtech-aidlc/intents/<id>/          state.json + 6 artifacts     commit
.dtech-aidlc/telemetry/             telemetry.db                  ignored
.claude/settings.json               typed-gate deny rules        commit
.claude/agents|commands/            generated by install         your choice
.mcp.json                           dtech-aidlc MCP server       commit
.dtech-aidlc/intents/<id>/runner.json  runner state (hub)        your choice
.dtech-aidlc/intents/<id>/runs/     session logs, settings (hub)  ignore
.dtech-aidlc/worktrees/             per-intent worktrees (hub)    ignore
.dtech-aidlc/repos/                 hub clones (hub)              ignore
```

## Environment

| Variable | Effect |
|---|---|
| `DTECH_AIDLC_ACTOR` | name recorded as `by` on gates (default: OS user) |
| `DTECH_AIDLC_TELEMETRY=off` | no telemetry |
| `DTECH_AIDLC_CLAUDE` | the `claude` binary the runner spawns (else the hub `config.json` `claude_bin`, else `claude`) |
| `DTECH_AIDLC_GH` | the `gh` binary for Check access and GitHub settings (else `gh`; switch needs gh 2.40+) |
| `DTECH_AIDLC_GITHUB_URL` | clone URL prefix for hub clones (default `https://github.com/`) |
| `DTECH_AIDLC_ROOT` | set by the runner for each session; the CLI uses it as the project root |

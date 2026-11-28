# dtech-aidlc CLI cheatsheet

This page lists every command and parameter of `dtech-aidlc` 1.3.1 and of the `dtech-aidlc-mcp` server. For a walkthrough, see the [user guide](user-guide.md). The rules for running the workflow are in the [operating guidelines](guidelines.md). If this page and `dtech-aidlc help` disagree, `dtech-aidlc help` is the authority. Where the help text and the code disagree, this page follows the code and says so in a footnote.

Global option on every command: `--project DIR` sets the project root. The default is the current directory.

## Contents

- [Quick reference](#quick-reference)
- [Global options and parsing](#global-options-and-parsing)
- [Setup & health](#setup--health)
- [Workflow engine / orchestrate](#workflow-engine--orchestrate)
- [Work units](#work-units)
- [Intents](#intents)
- [IDs](#ids)
- [Configuration](#configuration)
- [Knowledge](#knowledge)
- [Harnesses](#harnesses)
- [Dependency repos & deps](#dependency-repos--deps)
- [Monitor & telemetry](#monitor--telemetry)
- [MCP server (dtech-aidlc-mcp)](#mcp-server-dtech-aidlc-mcp)
- [Shell & meta](#shell--meta)
- [Slash command forms](#slash-command-forms)
- [Common enumerations](#common-enumerations)

## Quick reference

| Command | Purpose |
|---|---|
| `help` / `--help` | Print the version and the full help |
| `version` / `--version` | Print the version |
| `onboard` / `init` | Initialize the project, or re-apply onboarding: config, harness skill files, detection, knowledge manifest |
| `onboard --rescan` | Re-scan an initialized project and report documentation changes |
| `scope [NAME]` | List scopes, or show the stages of one scope |
| `status` | Show the active intent (or `--intent ID`) and its stage progress |
| `doctor` | Health report for graph, config, projection, deps, knowledge, state, prerequisites, audit and roles |
| `orchestrate next` | Start an intent or continue the active one; prints the next directive |
| `orchestrate report` | Report the result of a stage or work unit, and record the gate approval |
| `orchestrate park` | Set a blocked work unit aside with a structured reason |
| `orchestrate queue` | Read-only view of the work-unit queue |
| `orchestrate revisit` | Return parked units to the queue, or confirm an AI owner decision |
| `intent list` | List every intent and its status |
| `intent pause` | Clear the active-intent pointer |
| `intent resume <id>` | Make a paused intent active again |
| `intent abandon [<id>]` | Close an intent as abandoned |
| `intent depth NAME` | Change the depth of the active intent |
| `intent rework` | Send blocked Develop work back to implementation-design |
| `intent split ID` | Replace a work unit with several new units |
| `intent assign NAME` | Set the assignee of the active intent |
| `ids check` | Find cited IDs that are missing from the ID registry |
| `config agents [set\|reset]` | List agent models, or pin or reset one agent's model |
| `config scope [NAME]` | Show or set the default scope for new intents |
| `config mode [ai\|human]` | Show or set the default mode for new intents |
| `config gate-mode [GATE] [MODE]` | List, show, pin or clear human-only gates |
| `config prerequisite [set\|remove\|check]` | List, declare, remove or run environment prerequisites |
| `knowledge init` | Create the PROJECT.md scaffold and `.aidlc/knowledge/` |
| `knowledge sources [list\|add\|remove]` | Manage the sources in `aidlc.knowledge.json` |
| `knowledge list` | List knowledge records |
| `knowledge show <id>` | Show one knowledge record |
| `knowledge check` | Validate knowledge records |
| `knowledge index` | Write `.aidlc/knowledge/_index.md` |
| `harness add NAME` | Project another harness into the project |
| `harness status` | Show the state of each harness's projected files |
| `harness refresh [NAME]` | Update projected skill files to this engine version |
| `repos add` | Register a dependency repository |
| `repos list` | List registered repositories |
| `repos pull [name]` | Clone or fast-forward repositories |
| `repos remove <name>` | Unregister a repository and keep its checkout |
| `deps add <id> <dep>` | Record a dependency edge in the active intent |
| `deps list` | List dependency edges |
| `deps pull <id>` | Show the direct dependencies of an item and their status |
| `monitor` | Serve the read-only telemetry dashboard on 127.0.0.1 |
| `completion zsh` | Print the zsh completion function |
| `dtech-aidlc-mcp` | MCP stdio server with the tools `status`, `queue`, `next` and `report` |
| `/dtech-aidlc`, `/aidlc` | Harness slash commands for Claude Code and DeepSeek |

## Global options and parsing

```
dtech-aidlc [--project DIR] [--help] [--version] <command> [args] [options]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--project` | string | no | DIR; default: current directory | Project root. Every command except `help`, `version` and `completion` safety-checks `.aidlc` and refuses a symlinked or unsafe path. |
| `--help` | boolean | no | takes no value | Print the full help and exit 0. Works anywhere on the line. |
| `--version` | boolean | no | takes no value | Print the version and exit 0. It wins over `--help`. |

Notes:
- Only long options exist. `-h` counts as a positional, so you get "Unknown command".
- `--name value` and `--name=value` both work.
- A value must not be empty, `--`, or a known option name. A value that starts with `--` but is not a known option name is accepted.
- A string option given twice is an error. List options (`--docs`, `--unit`, `--needs`, `--blocked-by`, `--into`, `--applies-to`) accumulate. A boolean option given a value (`--flag=x`) is an error.
- `--unit`, `--blocked-by` and `--into` also split on commas. `--needs` and `--docs` do not.
- `--` ends option parsing.
- A flag that is not allowed for the command gives `Unknown option --X for '<cmd>'. Allowed options: ...`. Extra positionals give `Unexpected argument 'X' for '<cmd>'.`
- Two-word commands: `orchestrate`, `config`, `repos`, `deps`, `completion`, `intent`, `knowledge`, `harness`, `ids`.
- Errors go to stderr as `dtech-aidlc: <message>` with exit code 1. All other output is JSON on stdout.
- `DTECH_AIDLC_HOME` points at an external engine root (or its `core/` directory) that supplies the phase graph.

## Setup & health

### onboard / init

```
dtech-aidlc onboard|init [--harness claude|deepseek] [--scope solo|team|enterprise] [--docs PATH]... [--no-detect]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--harness` | string | yes for a new project | `claude` \| `deepseek` | Harness to project. On an initialized project it must already be configured. |
| `--scope` | string | no | `solo` \| `team` \| `enterprise`; default `solo`, or the existing scope | Default workflow scope. On an initialized project it must equal the existing scope. |
| `--docs` | list | no | existing path strictly inside the project | Register a documentation path. Repeatable. |
| `--no-detect` | boolean | no | | Skip automatic documentation detection. |
| `--rescan` | boolean | no | | Switch to rescan mode (next section). |

Notes:
- `init` is an exact alias of `onboard` and accepts the same flags.[^init]
- To change the scope later, run `config scope`. To add a harness, run `harness add`.

### onboard --rescan

```
dtech-aidlc onboard|init --rescan [--docs PATH]...
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--rescan` | boolean | yes | | Re-scan the project and report changes since the last scan. |
| `--docs` | list | no | existing path inside the project | Register an extra documentation path. |

Notes:
- Cannot be combined with `--harness`, `--scope` or `--no-detect`. The project must be initialized.

### scope

```
dtech-aidlc scope [solo|team|enterprise] [--depth full|standard|fast]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `NAME` | positional | no | `solo` \| `team` \| `enterprise` | Show the stages of one scope (agent, model, artifacts). Without it, all scopes are listed. |
| `--depth` | string | no | `full` (default) \| `standard` \| `fast` | Show only the stages in that depth.[^depth] |

### status

```
dtech-aidlc status [--intent ID]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--intent` | string | no | intent ID; default: the active intent | Show this intent instead. It does not have to be active. |

### doctor

```
dtech-aidlc doctor
```

There are no command flags. It checks the methodology graph, config and agent models, the harness projection (and whether `dtech-aidlc` is on PATH), dependency repos, the knowledge manifest and sources, workflow state, prerequisites (it runs their check commands), the audit log, a leftover `.aidlc/methodology` copy, and approver roles.[^doctor]

Notes:
- Each row is `pass`, `warn` or `fail`. Exits 1 only when a row is `fail`. A failing prerequisite check, a missing knowledge source, a parked unit or a gate with no configured approver is a `warn` and still exits 0. The report is still printed on stdout.

## Workflow engine / orchestrate

### orchestrate next

```
dtech-aidlc orchestrate next [--intent TEXT | --description TEXT | --intent-file PATH|-]
  [--scope S] [--depth D] [--mode human|ai] [--approved-by NAME] [--detail TEXT]
  [--force-resume] [--claim | --unit ID]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--intent` | string | no | non-empty text | Intent text. Starts a new intent when none is active or the active one is finished. If an unfinished intent is active, the text must match it. |
| `--description` | string | no | text | Alias of `--intent`. |
| `--intent-file` | string | no | PATH, or `-` for stdin; max 100000 bytes | Read the intent text from a file. A relative PATH resolves against the shell's current directory, not `--project`. |
| `--scope` | string | no | `solo` \| `team` \| `enterprise`; default config scope, else `solo` | Scope of a new intent. It cannot change after the intent starts. |
| `--depth` | string | no | `full` (default) \| `standard` \| `fast` | Depth of a new intent. To change it later, use `intent depth`. |
| `--mode` | string | no | `human` \| `ai`; default config mode, else `human` | Mode of a new intent. It cannot change after the intent starts. |
| `--approved-by` | string | with a non-full `--depth` on a new intent | 1-200 chars, no control characters | Approver of the depth choice. |
| `--detail` | string | with `--force-resume` | text | Reason. Also stored in the depth audit row. |
| `--force-resume` | boolean | no | needs `--detail` | Select a stage or unit whose prerequisite check still fails. |
| `--claim` | boolean | no | | Claim one more ready work unit, up to `unitWorkers` (default 3). |
| `--unit` | list | no | exactly one ID | Print the directive of a work unit already in flight. |

Notes:
- Give only one of `--intent`, `--description` and `--intent-file`.
- `--claim` and `--unit` cannot be combined with each other or with intent text.
- Exit 3 means blocked: a prerequisite check failed. The `{blocked:true, needs, hint}` payload is on stdout, and a new intent is not created.
- Directive, complete and busy payloads exit 0.
- `--force-resume` is meant for the owner only, but the code checks only that `--detail` is given.[^force]

### orchestrate report

```
dtech-aidlc orchestrate report --result complete|blocked|skipped [--detail TEXT] [--stage ID] [--unit ID]
  [--approval approved|rejected] [--approved-by NAME] [--approval-note TEXT] [--needs NAME]...
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--result` | string | yes | `complete` \| `blocked` \| `skipped` | Outcome of the current stage or unit. |
| `--detail` | string | with `blocked` or `skipped` | text | Reason or owner feedback. |
| `--stage` | string | no | default: current stage | Must equal the current stage. |
| `--unit` | list | when several units are in flight | one unit ID; default: current unit | Unit being reported. Work-unit stages only. |
| `--approval` | string | `approved` is required to complete or skip a phase-gate stage | `approved` \| `rejected` | Gate decision. Accepted only on a gate stage.[^reject] |
| `--approved-by` | string | no (needs `--approval`) | 1-200 chars; default: git `user.name`, then OS user | Gate approver. |
| `--approval-note` | string | no (needs `--approval`) | text | Note stored with the approval. |
| `--needs` | list | no | declared prerequisite names; not comma-split | Prerequisites that block the stage. Only with `--result blocked`. |

Notes:
- `rejected` must be reported with `--result blocked --detail`. `approved` cannot be combined with `blocked`.
- AI-mode gate: the approver must be exactly `AI Orchestrator`. `gate-recommendation.md` needs an `## Open items` section, and none of its items may be tagged `[written-approval]`.
- Human-mode gate (or a gate pinned with `config gate-mode`): `AI Orchestrator` is refused. When `roles.approvers[gate]` or `roles.owner` is set, the approver must be listed there.
- Completing the release-candidate sweep requires every unit to be done and none to be parked.

## Work units

### orchestrate park

```
dtech-aidlc orchestrate park [--unit ID] --kind KIND [--blocked-by ID]... --detail TEXT
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--unit` | list | when several units are in flight or none is current | one ID; default: current unit | Unit to park.[^park] |
| `--kind` | string | yes | `dep-unit` \| `foreign-regression` \| `owner-decision` \| `design-defect` | Why the unit is blocked. |
| `--blocked-by` | list | for `dep-unit` and `foreign-regression` | up to 20 IDs: WU IDs, TS IDs (foreign-regression), or plain IDs | What the unit waits for. |
| `--detail` | string | yes | text | Reason. |

Notes:
- For a missing environment prerequisite, use `orchestrate report --result blocked --needs NAME`. `env-prerequisite` is not a park kind.
- Refuses dependency cycles (inverted dependency or deadlock) and a unit that is done or already parked.

### orchestrate queue

```
dtech-aidlc orchestrate queue
```

There are no command flags. It is read-only and lists ready, waiting, blocked, parked and done units, the parallel view, and drift. The intent must have a work-unit ledger.

### orchestrate revisit

```
dtech-aidlc orchestrate revisit [--unit ID]... [--detail TEXT] [--approved-by NAME] [--confirm]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--unit` | list | for `--detail`, `--approved-by` and `--confirm` | parked unit IDs; repeatable or comma-separated | Units to return. Without it, only units whose blockers are done return. |
| `--detail` | string | for an `owner-decision` park | text | Text of the owner decision. |
| `--approved-by` | string | with `--confirm` | AI mode: omit or `AI Orchestrator`; `--confirm`: a human name | Who decided or who confirms. |
| `--confirm` | boolean | no | needs `--unit` and `--approved-by`; no `--detail` | A human owner confirms a closed owner decision made by `AI Orchestrator`. |

Notes:
- `design-defect` parks cannot be revisited. Use `intent rework --unit X --detail ...` instead.

## Intents

```
dtech-aidlc intent list
dtech-aidlc intent pause [--detail TEXT]
dtech-aidlc intent resume <id>
dtech-aidlc intent abandon [<id>] --detail TEXT
dtech-aidlc intent depth NAME --approved-by NAME --detail TEXT
dtech-aidlc intent rework [--unit ID]... --detail TEXT
dtech-aidlc intent split ID --into ID... --detail TEXT
dtech-aidlc intent assign NAME
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| list | (none) | | | | All intents. `status` is active, paused, complete, abandoned or unreadable. |
| pause | `--detail` | string | no | text | Reason, written to the audit row. |
| resume | `id` | positional | yes | `[a-z0-9-]{1,64}` | Paused intent to activate. Another intent must not be active. |
| abandon | `id` | positional | no | default: active intent | Intent to close. |
| abandon | `--detail` | string | yes | text | Reason. |
| depth | `NAME` | positional | yes | `full` \| `standard` \| `fast` | New depth of the active intent. |
| depth | `--approved-by` | string | yes | 1-200 chars; no git or OS fallback | Approver. |
| depth | `--detail` | string | yes | text | Reason. |
| rework | `--unit` | list | no | unit IDs; comma-split | Only these units. Needs a work-unit ledger. |
| rework | `--detail` | string | yes | non-blank text | Reason. |
| split | `ID` | positional | yes | existing unit that is not finished | Unit to replace. |
| split | `--into` | list | yes | 2 or more distinct `WU-n` (or legacy `U-n`) IDs, 1-5 digits; comma-split | Replacement units. |
| split | `--detail` | string | yes | non-blank text | Reason. |
| assign | `NAME` | positional | yes | text (quote it if it has spaces) | Assignee of the active intent. |

Notes:
- `rework` without a ledger works only after a blocked Develop stage. With a ledger, a unit must be blocked or parked, or the release sweep must be blocked.
- `split` needs a work-unit ledger and no pending design rework.

## IDs

```
dtech-aidlc ids check [--stage ID]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--stage` | string | no | a stage in the active intent; default: all develop and launch stages | Stage to check. |

Notes:
- Checks citations of the form `FN-`, `IF-`, `TS-`, `WU-`/`U-` and `CFG-` plus 1-5 digits against `develop/implementation-design/ids.json`. `AC-` and `US-` citations are checked against the Analyze acceptance criteria and user stories.
- Exits 1 when a citation is unregistered or the registry is invalid. The JSON is printed either way.

## Configuration

```
dtech-aidlc config agents
dtech-aidlc config agents set <agent-id> <opus|sonnet|haiku|fable>
dtech-aidlc config agents reset <agent-id>
dtech-aidlc config scope [solo|team|enterprise]
dtech-aidlc config mode [ai|human]
dtech-aidlc config gate-mode [GATE] [human|default]
dtech-aidlc config prerequisite
dtech-aidlc config prerequisite set NAME --check CMD [--hint TEXT] [--applies-to STAGE]...
dtech-aidlc config prerequisite remove NAME
dtech-aidlc config prerequisite check [NAME]
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| agents | (none) | | | | List agents with their effective model and its source (default, project or unsupported). |
| agents set | `agent-id` | positional | yes | an agent ID (see [enumerations](#common-enumerations)) | Agent to pin. |
| agents set | `model` | positional | yes | `opus` \| `sonnet` \| `haiku` \| `fable` | Model alias. Needs the claude harness. |
| agents reset | `agent-id` | positional | yes | agent ID | Remove the override. |
| scope | `NAME` | positional | no | `solo` \| `team` \| `enterprise`; default `solo` | Show, or set, the default scope for new intents. |
| mode | `MODE` | positional | no | `human` \| `ai`; default `human` | Show, or set, the default mode for new intents. |
| gate-mode | `GATE` | positional | no | a gate ID | Gate to show or set. Without it, all pins are listed. |
| gate-mode | `MODE` | positional | no (needs `GATE`) | `human` \| `default` | Pin the gate to human approval, or clear the pin. `ai` is refused. |
| prerequisite | (none) | | | | List prerequisites. There is no `list` word.[^prereq] |
| prerequisite set | `NAME` | positional | yes | 1-32 chars of `[a-z0-9-]`, starting with a letter or digit | Prerequisite name. |
| prerequisite set | `--check` | string | yes | one-line shell command, up to 1000 bytes | Command run in the project root. |
| prerequisite set | `--hint` | string | no | up to 500 bytes | Shown when the check fails. |
| prerequisite set | `--applies-to` | list | no | stage or phase IDs | Stages whose preflight runs this check. |
| prerequisite remove | `NAME` | positional | yes | a declared name | Prerequisite to remove. |
| prerequisite check | `NAME` | positional | no | a declared name; default: all | Run the checks. The timeout is 60 s by default, or the declaration's `timeoutSeconds` (1-600). |

Notes:
- Setting any value requires an initialized project. Every change writes an audit row.
- `config prerequisite check` exits 1 when any check fails.
- `config agents` reads `config.json` strictly. The other `config` commands treat malformed JSON as `{}`.
- Flags are checked per command, not per action: `--check`, `--hint` and `--applies-to` are accepted and ignored on `remove`, `check` and the bare form.

## Knowledge

```
dtech-aidlc knowledge init
dtech-aidlc knowledge sources [list]
dtech-aidlc knowledge sources add <id> <path> [--kind KIND] [--description TEXT]
dtech-aidlc knowledge sources remove <id>
dtech-aidlc knowledge list
dtech-aidlc knowledge show <id>
dtech-aidlc knowledge check
dtech-aidlc knowledge index
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| init | (none) | | | | Create the PROJECT.md scaffold (or the manifest's project source) and `.aidlc/knowledge/` if missing. |
| sources [list] | (none) | | | | List sources with their status (ok, missing, symlink, unsafe).[^sources] |
| sources add | `id` | positional | yes | 1-80 chars of `[A-Za-z0-9._-]`; unique | Source ID. |
| sources add | `path` | positional | yes | relative POSIX path inside the root, not under `.git` or `.aidlc` | Source path. |
| sources add | `--kind` | string | no | a knowledge kind; default `docs` | Source kind. Only one `project` source is allowed. |
| sources add | `--description` | string | no | up to 300 chars | One-line description. |
| sources remove | `id` | positional | yes | an existing source ID | Remove the source. |
| list | (none) | | | | List the records in `.aidlc/knowledge`. |
| show | `id` | positional | yes | record ID | Show one record. |
| check | (none) | | | | Validate the records. Always exits 0, even when `ok` is false. |
| index | (none) | | | | Write `.aidlc/knowledge/_index.md`. |

Notes:
- The manifest holds at most 50 sources.

## Harnesses

```
dtech-aidlc harness add NAME
dtech-aidlc harness status
dtech-aidlc harness refresh [NAME] [--dry-run] [--force]
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| add | `NAME` | positional | yes | `claude` \| `deepseek` | Harness to project. Running it again for a configured harness changes nothing. |
| status | (none) | | | | Each harness's state (current, behind, ahead, modified or missing) and each file's state (current, behind, modified or missing). |
| refresh | `NAME` | positional | no | a configured harness; default: all | Harness to refresh. |
| refresh | `--dry-run` | boolean | no | | Show the planned actions without writing. |
| refresh | `--force` | boolean | no | | Back up and replace modified files, and refresh even when the projection is ahead. |

Notes:
- `refresh` exits 1 when an action is `refused-ahead` or `refused-not-a-regular-file`.
- Skill directories: claude uses `.claude/skills/dtech-aidlc`, deepseek uses `.dsh/skills/aidlc`.

## Dependency repos & deps

```
dtech-aidlc repos add <name> <url> [--ref REF]
dtech-aidlc repos list
dtech-aidlc repos pull [name] [--file FILE]
dtech-aidlc repos remove <name>
dtech-aidlc deps add <id> <dependency-id>
dtech-aidlc deps list
dtech-aidlc deps pull <id>
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| repos add | `name` | positional | yes | 1-80 chars of `[A-Za-z0-9._-]` | Repository name. |
| repos add | `url` | positional | yes | `https://`, `ssh://`, `git@host:path`, or an absolute local path; no embedded credentials | Repository URL. |
| repos add | `--ref` | string | no | branch, tag or commit; 40-64 hex characters means a pinned commit | Ref to check out. |
| repos list | (none) | | | | Rows with status not-cloned, cloned, unsafe or invalid. |
| repos pull | `name` | positional | no | a registered name; default: all | Repository to pull. |
| repos pull | `--file` | string | no | JSON manifest; default `<project>/aidlc.deps.json` if present | Declared manifest to import before pulling. A relative path resolves against the shell's current directory. |
| repos remove | `name` | positional | yes | a registered name | Unregister the repository. The checkout is kept. |
| deps add | `id`, `dependency-id` | positional | yes | 1-80 chars of `[A-Za-z0-9._-]`; must differ | Record the edge id -> dependency-id. |
| deps list | (none) | | | | List the edges. |
| deps pull | `id` | positional | yes | item ID | Direct dependencies with their stage status. |

Notes:
- `repos add` and `repos remove` also edit `aidlc.deps.json` when it exists. `remove` also edits `.aidlc/deps-lock.json`.
- `repos pull`: when a declared manifest is used, runtime-only entries are dropped and a note goes to stderr. Dirty checkouts and non-fast-forward updates are refused, and a pinned commit is never moved. Exits 1 if any repository fails.[^repos]
- Every `deps` command needs an active intent.

## Monitor & telemetry

```
dtech-aidlc monitor [--port N]
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--port` | string | no | 1-65535; default: a free port | Fixed loopback port. There is no fallback when the port is in use. |

Notes:
- Prints `monitor: http://127.0.0.1:<port>/#token=<hex>` on stderr and runs until Ctrl+C.
- It serves only GET requests on 127.0.0.1. `/api/events` needs `Authorization: Bearer <token>`.
- `/api/events` query parameters: `range` (1-604800 s, default 3600), `limit` (1-200, default 50), `component` (`mcp` \| `application`), `name` (`status` \| `queue` \| `next` \| `report` \| `unknown` \| `protocol`), `outcome` (`ok` \| `blocked` \| `error`), `stage`, `session`, `trace`, `cursor`.
- How to export and filter logs: [user guide, section 6](user-guide.md#6-watch-activity-and-take-logs-from-the-monitor).
- Only `dtech-aidlc-mcp` writes telemetry. Files are `.aidlc/telemetry/mcp-*.jsonl`, limited to 5 MiB per part, 50 MiB in total and 7 days of age.

## MCP server (dtech-aidlc-mcp)

```
dtech-aidlc-mcp [--project DIR] [--telemetry on|off]
claude mcp add --transport stdio aidlc -- dtech-aidlc-mcp --project <dir>
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `--project` | string | no | an existing directory; default: current directory | Project root. |
| `--telemetry` | string | no | `on` (default) \| `off` | Record telemetry to `.aidlc/telemetry/`. |

Notes:
- There is no `--help` or `--version`. Any other argument exits 1. Each flag may be given once.
- The repository's `.mcp.json` registers it as server `aidlc` with `--project .`. The binary must be on PATH.

MCP tools:

| Tool | Argument | Type | Required | Values | Meaning |
|---|---|---|---|---|---|
| `status` | `intent_id` | string | no | `[a-z0-9-]{1,64}` | Same as `status [--intent]`. Read-only. |
| `queue` | (none) | | | | Same as `orchestrate queue`. Read-only. |
| `next` | `claim` | boolean | no | | Same as `--claim`. |
| `next` | `unit` | string | no | `[A-Za-z0-9-]{1,64}` | Same as `--unit`. Cannot be combined with `claim`. |
| `report` | `stage` | string | no | `[a-z0-9-]{1,64}` | Stage ID. |
| `report` | `unit` | string | no | `[A-Za-z0-9-]{1,64}` | Work unit. |
| `report` | `result` | string | yes | `complete` \| `blocked` \| `skipped` | Outcome. |
| `report` | `approval` | string | no | `approved` \| `rejected` | Gate decision. |
| `report` | `approved_by` | string | with `approval` | 1-200 chars; no git or OS fallback | Approver. |
| `report` | `approval_note` | string | no | up to 4096 chars | Note. |
| `report` | `detail` | string | with `blocked` or `skipped` | up to 16384 chars | Reason or owner feedback. |
| `report` | `needs` | string[] | no | up to 16 items of `[a-z0-9-]{1,32}` | Blocking prerequisites. |

Notes:
- Over MCP, `next` cannot start an intent, and it does not run prerequisite checks: a check that fails or has not run is returned as `blocked`.
- Unknown argument keys are rejected. Error codes: `invalid_arguments`, `approver_required`, `state_conflict` (retryable), `operation_failed`, `unknown_tool`, `internal_error`.

## Shell & meta

```
dtech-aidlc help | --help
dtech-aidlc version | --version
dtech-aidlc completion zsh > "${fpath[1]}/_dtech-aidlc"
```

| Command | Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|---|
| help | (none) | | | | Full help. There is no per-command help: `help <cmd>` and `<cmd> --help` print the same text. |
| version | (none) | | | | Prints `dtech-aidlc 1.3.1`. |
| completion | `shell` | positional | yes | `zsh` | Print the completion function. `--project` is ignored. |

## Slash command forms

Onboarding installs these into the harness as skills.

```
/dtech-aidlc [request | --status | --doctor | --version]   # Claude Code
/aidlc       [request | --status | --doctor | --version]   # DeepSeek Harness
```

| Parameter | Type | Required | Values / default | Meaning |
|---|---|---|---|---|
| `request` | free text | no | | Start or continue an intent through `orchestrate next --intent-file .aidlc/request.md`. |
| `--status` | boolean | no | | Runs `dtech-aidlc status`. |
| `--doctor` | boolean | no | | Runs `dtech-aidlc doctor`. |
| `--version` | boolean | no | | Runs `dtech-aidlc version`. |

## Common enumerations

| Name | Values |
|---|---|
| Scopes | `solo` (phases analyze, ideate, develop, archived), `team` (adds launch), `enterprise` (adds launch, curate) |
| Depths | `full` (all stages); `standard`: problem-framing, context-and-risk, option-generation, direction-selection, implementation-design, red-tests, build-and-verify, release-readiness, operational-handoff, outcome-review, knowledge-maintenance, intent-record, knowledge-writeback; `fast`: problem-framing, implementation-design, red-tests, build-and-verify, knowledge-writeback |
| Modes | `human` (default), `ai` |
| Report results | `complete`, `blocked`, `skipped` |
| Approvals | `approved`, `rejected` |
| Park kinds | `dep-unit`, `foreign-regression`, `owner-decision`, `design-defect` |
| Harnesses | `claude` (`/dtech-aidlc`), `deepseek` (`/aidlc`) |
| Model aliases | `opus`, `sonnet`, `haiku`, `fable` (claude harness only) |
| Agent IDs | brief-analyst, context-risk-analyst, solution-explorer, decision-facilitator, implementation-planner, builder-verifier, release-coordinator, operations-handoff, outcome-curator, knowledge-steward, record-keeper, knowledge-archivist |
| Knowledge kinds | `project`, `docs` (default), `requirements`, `architecture`, `adr`, `api-spec`, `runbook`, `conventions`, `readme` |
| Gate IDs (phase) | `analysis-baseline` (analyze), `solution-direction` (ideate), `release-candidate` (develop), `launch-and-handoff` (launch), `closure` (curate), `intent-closure` (archived) |
| Gate modes | `human`, `default` |
| Special approver | `AI Orchestrator` (required for AI-mode gates, refused for human-mode gates) |
| Exit codes | `0` success; `1` error, a `doctor` report with a `fail` row or `config prerequisite check`, unregistered IDs in `ids check`, a failed `repos pull`, or a refused `harness refresh`; `3` `orchestrate next` is blocked by a prerequisite |
| Environment | `DTECH_AIDLC_HOME`: external engine root |

[^init]: `help` shows `init [--harness NAME] [--scope NAME]` only, but `init` shares the `onboard` flag table and accepts `--docs`, `--no-detect` and `--rescan`. It also shows `--docs PATH` without `...`, but the option can be repeated.
[^depth]: `help` does not list the depth values. They come from `core/data/phase-graph.json`.
[^doctor]: `help` describes `doctor` only as "Validate graph, state, config, and projection". The code runs the wider set of checks listed here.
[^force]: The "(owner only)" in `help` is advisory. The code does not check who runs the command.
[^reject]: `help` and the zsh completion show only `--approval approved`. The code also accepts `rejected`, which must be reported with `--result blocked --detail`.
[^park]: `help` shows `--unit` as optional, but it is required when several units are in flight or no unit is current.
[^prereq]: `help` says "Declare, remove, run or list". Listing is the bare `config prerequisite`; `config prerequisite list` is an error.
[^sources]: `help` shows `knowledge sources [--kind KIND] [--description TEXT]` only. The actions are `list`, `add <id> <path>` and `remove <id>`, and the flags apply to `add`.
[^repos]: `help` says `repos pull` clones "from aidlc.deps.json". Without that file it uses `.aidlc/deps.json`.

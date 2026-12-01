---
description: dtech-aidlc Maintain stage — check production, record lessons, seed the next intent
argument-hint: [intent-id]
---
Intent: $ARGUMENTS (if empty, use the intent from `dtech-aidlc status`).

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not maintain, tell the user which stage is open and stop.

## Work
Delegate to the `dtech-aidlc-operator` subagent with the output path, template and input files, plus any metric or log sources the user names.
If `maintain.md` has a Next intent other than "none", offer the user: `/dtech-aidlc-plan --parent <id> <seed>`.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> maintain`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> maintain`
- `! dtech-aidlc reject <id> maintain --note "..."`

You must not run approve, reject, skip or close yourself.

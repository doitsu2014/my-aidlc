---
description: dtech-aidlc Design stage — turn the approved intent into spec.md
argument-hint: [intent-id]
---
Intent: $ARGUMENTS (if empty, use the intent from `dtech-aidlc status`).

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not design, tell the user which stage is open and stop.

## Work
Delegate to the `dtech-aidlc-designer` subagent. Pass it the output path, the template and the input files from the brief. Tell it to load every organization skill that applies.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> design`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> design`
- `! dtech-aidlc reject <id> design --note "..."`

You must not run approve, reject, skip or close yourself.

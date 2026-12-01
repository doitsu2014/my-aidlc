---
description: dtech-aidlc Plan stage — capture an idea as intent.md
argument-hint: <idea, ticket link or incident> | <intent-id>
---
Input: $ARGUMENTS

## Start
If the input is an existing intent id, use it. Otherwise start a new intent: MCP tool `start` with the input as title (or `dtech-aidlc start "<input>"`). Add `--parent <id>` when the input names a parent intent.

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not plan, tell the user which stage is open and stop.

## Work
Delegate to the `dtech-aidlc-planner` subagent. Pass it: the input text, the output path, the template, and the list of input files from the brief.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> plan`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> plan`
- `! dtech-aidlc reject <id> plan --note "..."`

You must not run approve, reject, skip or close yourself.

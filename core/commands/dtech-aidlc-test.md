---
description: dtech-aidlc Test stage — check every acceptance criterion with evidence
argument-hint: [intent-id]
---
Intent: $ARGUMENTS (if empty, use the intent from `dtech-aidlc status`).

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not test, tell the user which stage is open and stop.

## Work
Delegate to the `dtech-aidlc-tester` subagent with the output path, template and input files.
If it reports failing criteria, tell the user. The usual next step is `! dtech-aidlc reject <id> build --note "..."` and `/dtech-aidlc-build`.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> test`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> test`
- `! dtech-aidlc reject <id> test --note "..."`

You must not run approve, reject, skip or close yourself.

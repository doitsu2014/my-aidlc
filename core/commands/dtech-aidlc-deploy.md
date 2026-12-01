---
description: dtech-aidlc Deploy stage — agentic review, PR, CI, release decision
argument-hint: [intent-id]
---
Intent: $ARGUMENTS (if empty, use the intent from `dtech-aidlc status`).

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not deploy, tell the user which stage is open and stop.

## Work
Delegate to the `dtech-aidlc-releaser` subagent with the output path, template and input files. It opens or updates the PR and writes the review.
Approving this gate means the human accepts the release. Merging and deploying follow the team's normal pipeline.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> deploy`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> deploy`
- `! dtech-aidlc reject <id> deploy --note "..."`

You must not run approve, reject, skip or close yourself.

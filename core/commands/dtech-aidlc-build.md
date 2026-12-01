---
description: dtech-aidlc Build stage — plan, then implement the approved spec
argument-hint: [intent-id]
---
Intent: $ARGUMENTS (if empty, use the intent from `dtech-aidlc status`).

Get the stage brief: MCP tool `next` with the intent id (or `dtech-aidlc next <id> --json`). It returns the stage, agent, input files, output path and template.
If the current stage is not build, tell the user which stage is open and stop.

## Work
1. **Plan pass.** Delegate to the `dtech-aidlc-builder` subagent with "pass 1: plan". It writes `plan.md` and changes nothing else.
2. Show the user the plan. Ask them to accept it or say what to change. Repeat pass 1 until they accept.
3. **Implement pass.** Delegate to `dtech-aidlc-builder` with "pass 2: implement". For independent steps marked parallel, you may run separate builder subagents in separate git worktrees.
4. If the builder reports the spec is wrong, stop and tell the user. The fix is `! dtech-aidlc reject <id> design --note "..."`.

## Gate
Run `report` for this stage (MCP tool `report`, or `dtech-aidlc report <id> build`). Fix any missing heading it lists.
Then stop. Show the user the artifact path and a 3-line summary, and tell them to review it and run one of:
- `! dtech-aidlc approve <id> build`
- `! dtech-aidlc reject <id> build --note "..."`

You must not run approve, reject, skip or close yourself.

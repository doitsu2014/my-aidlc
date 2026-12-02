# Intent: Use AskUserQuestion for stage gates and build plan review; add a way to go back to an earlier stage

## Problem

The requester (owner of dtech-aidlc) wrote:

> "I need this tool use AskUserQuestion tool in harness to survey user in cases: Approve / Reject the stage; Continue to implement in build stage / Accept or Reject the plan in build stage"
>
> "I need this tool have a methodology to switch back previous stage ... I am working on building stage, but I found some problems in design stage ... I need to switch back to stage design and revise the spec."

**1. Gates need typed commands.** Each stage command (`core/commands/dtech-aidlc-{plan,design,build,test,deploy,maintain}.md`) ends the same way: show the artifact, then tell the user to type `! dtech-aidlc approve <id> <stage>` or `! dtech-aidlc reject <id> <stage> --note "..."`. Each command says: "You must not run approve, reject, skip or close yourself." `.claude/settings.json` denies `Bash(dtech-aidlc approve|reject|skip|close:*)`, and the MCP server does not offer the gates (`rust-cli/intent.rs` lines 5-6). So the user must copy the intent id and stage name by hand at every gate. Real count: intent `enhance-telemetry-traces-logs-with-sessi` took 8 typed gate commands (5 approve, 2 reject, 1 close). The other two finished intents took 3 and 4.

**2. The build plan review is free text.** `dtech-aidlc-build.md` step 2: "Show the user the plan. Ask them to accept it or say what to change. Repeat pass 1 until they accept." There is no fixed choice, and no record in `state.json` that the user accepted the plan.

**3. Going back exists, but users do not find it.** `reject` on an earlier stage already rolls back (`rust-cli/intent.rs` `reject`, lines 356-391):
- The target stage goes to `pending` with note `rejected: <note>`. Every later stage goes to `pending`, and their approvals leave `stages` (they stay in `history`).
- Artifacts stay on disk. A stale `plan.md` or `test-report.md` can stay after the spec changes.
- A note is required. The target stage must be reached and not `pending`.

The history of `enhance-telemetry-traces-logs-with-sessi` shows it works: `reject build`, then `reject design` while at build, then design re-approved. But only `dtech-aidlc-build.md` (spec wrong) and `dtech-aidlc-test.md` (back to build) name it. The design, deploy and maintain commands do not. The requester did not know it exists. The word "reject" also does not say "go back to revise".

**4. Audit trail cannot tell how a gate was decided.** Every gate logs `via: "cli"` (hard-coded), and `origin` is `claude-session` for all gates in all four intents, even for `!` commands the human typed. If Claude asks with AskUserQuestion and then acts, today's records cannot show the difference.

Proposed by requester: use the AskUserQuestion tool for gates and plan review; add a "switch back to stage" method.

## Who

- **Affected:** engineers who run dtech-aidlc stages in Claude Code.
- **Asked:** the dtech-aidlc owner (requester above).
- **Decides:** the dtech-aidlc owner. The human stays the only one who approves, rejects, skips or closes a stage.

## Outcome

- At each stage gate, the user answers one question with fixed choices (approve, reject with a note, and so on), and does not type the CLI command by hand.
- In the build stage, the user accepts the plan, asks for changes, or stops through fixed choices. The plan decision is on record.
- From any stage, the user can go back to an earlier stage, give a reason, and revise its artifact. Every stage command tells the user how.
- After a go-back, the user and agents can see which later artifacts are stale.
- `state.json` history and telemetry show, per gate, whether the human typed the command or answered a question in the session.
- The rule "only a human decides" still holds and the docs state how.

## Signals of success

1. In a test session, for each of the 6 stage commands, the gate shows an AskUserQuestion prompt with approve and reject choices. Pass: 6 of 6.
2. In a test session, the build command asks about `plan.md` with AskUserQuestion and has at least "accept" and "change" choices. Pass: accept starts pass 2; change reruns pass 1.
3. Gate commands typed per intent for a normal run (plan to deploy, no rejects): today 5 or more; target 0.
4. While at build, the user goes back to design in one step with a reason. Pass: `dtech-aidlc status` shows design as the open stage, build and later stages are `pending`, and the reason is in `history`.
5. After a go-back, the open stage's brief (`next`) names the later artifacts that may be stale. Pass: a test checks the brief text.
6. Every stage command file names the way to go back. Pass: `grep` finds it in all 6 files under `core/commands/`.
7. A gate decided through AskUserQuestion has a `history` entry and telemetry event that differ from a typed `!` gate (for example a different `via`). Pass: a test or manual run shows both values.
8. Claude still cannot approve without a human answer: MCP does not offer an approve tool that needs no human input, and the deny rules stay or are replaced by a documented guard. Pass: reviewer checks `README.md` and `docs/runbook.md` "Why Claude cannot approve".
9. All existing tests pass (`cargo test`).

## Out of scope

- Changing the stage order or adding stages.
- Auto-approve, or any gate decided without a human answer.
- Deleting or archiving artifacts on go-back (only marking them stale is in scope).
- Non-Claude-Code harnesses that have no AskUserQuestion tool. The typed `!` commands must keep working for them.

Open questions:
- If the user picks "approve" in AskUserQuestion, who runs the gate? Claude running `dtech-aidlc approve` breaks the current deny rule and the line "You must not run approve ... yourself". Options include an MCP gate tool that needs the question answer, or Claude printing the exact `!` command. Which one does the owner accept?
- Is an AskUserQuestion answer enough proof of a human decision for regulated teams (`docs/runbook.md` mentions managed settings)? Should it need a confirm step for approve of deploy?
- Go back: keep the name `reject <id> <stage>`, or add a new verb (for example `back`) that does the same reset? Should going back need a note, as reject does today?
- Should the build plan decision become a gate in `state.json`, or only a `history` entry?
- `origin` shows `claude-session` for typed `!` commands too. Is that a bug to fix here, or a separate intent?

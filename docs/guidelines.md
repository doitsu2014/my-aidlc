# dtech-aidlc guidelines

How to run the loop well. The commands are on the [cheatsheet](cheatsheet.md). The method comes from Anthropic's [AI-Native SDLC Playbook](ai-native-sdlc-playbook.md).

## The idea in four lines

1. Code is no longer the slow part. The steps around it are: planning, review, release.
2. So each stage ends with **one committed artifact**, and the next stage starts by reading it.
3. Claude writes every artifact. **You approve every gate.**
4. Maintain feeds what it learns back into a new intent. The line becomes a loop.

## Roles

| Who | Does | Never does |
|---|---|---|
| **You** | Start intents, read artifacts, approve, reject or skip, authorize production changes | Write the artifacts yourself (correct them instead) |
| **Claude** (main session) | Runs the stage command, hands work to the subagent, checks the artifact with `report` | Approves, rejects or skips |
| **Subagent** | Does one stage's work, writes one artifact | Touches another stage's artifact |
| **dtech-aidlc** | Owns state, checks sections, records history and telemetry | Decides anything |

## Stage by stage

### Plan → `intent.md`

Capture *what* and *why*, in the originator's words. No solution yet.

- Give the planner real sources: ticket links, chat threads, metrics. It should quote them.
- Each **signal of success** must be checkable: a metric with a band, or a behavior a test can see.
- Approve when a product owner could read it in two minutes and agree.

### Design → `spec.md`

Requirements and design in one pass, shaped by your organization's skills.

- Put your standards (security, API style, brand) in skills under `.claude/skills/`. The designer loads them and lists them under **Skills applied**.
- Each requirement traces to the intent. Each acceptance criterion is testable.
- Look hard at **Risks**: anything marked *regulated* or *critical* needs a human reviewer at deploy.

### Build → `plan.md` + commits

Two passes. The builder writes `plan.md` and changes nothing else. You accept the plan in the chat. Then it implements.

- Accept the plan only if an engineer who missed the conversation could build from it.
- Steps marked parallel can run in separate git worktrees.
- If the builder says the spec is wrong, do not patch around it: `reject <id> design --note "…"`.

### Test → `test-report.md`

Evidence, not claims. Every acceptance criterion gets *pass*, *fail* or *not checked*, with the command and output that prove it.

- Give Claude one command each for build and tests in `CLAUDE.md`. That is its feedback loop.
- A failing criterion usually means `reject <id> build --note "…"`, then `/dtech-aidlc-build`.
- Read **Gaps**. An unchecked criterion is a risk you are accepting.

### Deploy → `review.md` + PR

The agentic review layer. The releaser reviews the diff against spec and plan, opens the PR, reads CI and gives a decision: `ready`, `ready-with-risks` or `not-ready`.

- Approving this gate means *you accept the release*. Merge and deploy through your normal pipeline.
- Changes to auth, payments, data migrations or infrastructure need a human code review as well.

### Maintain → `maintain.md`

Check each success signal against real data after release.

- The operator proposes actions. It never changes production. You authorize rollbacks and fixes.
- Lessons go to `.dtech-aidlc/lessons.md`. Plan and design read that file next time.
- If **Next intent** is not "none", start it with `--parent <id>`. That closes the loop.

## Gates

**Approve** when the artifact is complete, correct and you would sign your name under it. Your name goes into `state.json`.

**Reject** with a note that says *what to change*, not just "wrong". You can reject an earlier stage: rejecting `design` while at build sends design, build and everything after back to `pending`. The artifacts stay, and the agent revises them using your note.

**Skip** only with a real reason, for example "one-line fix, the intent is the spec". The reason is recorded. Prefer skipping design for tiny changes. Do not skip test.

### Why Claude cannot approve

`dtech-aidlc install` adds deny rules to `.claude/settings.json` for `approve`, `reject` and `skip`, and the MCP server does not offer them. Claude Code documents Bash rules as a guard against mistakes, not a security boundary, so each gate also records:

- `by`: `$DTECH_AIDLC_ACTOR` or your OS user
- `origin`: `claude-session` when the command ran inside Claude Code, otherwise `terminal`

Run gates from your own terminal, or with `!` in Claude Code. Review `history` in `state.json` if in doubt.

## Writing good artifacts

- **Short.** If a section needs a scroll, split the intent.
- **Concrete.** File paths, numbers, commands, links. No "improve performance".
- **Traceable.** Requirement → acceptance criterion → test result → release decision → observed signal.
- **Template hints don't count.** `report` ignores `<!-- … -->`, so an untouched template fails.

## Choosing models

| Stage | Default | When to change |
|---|---|---|
| Design, Build | `opus` | Keep. Mistakes here cost the most. |
| Plan, Test, Deploy, Maintain | `sonnet` | `haiku` for the tester on a cheap, well-tested repo. `opus` for the releaser on regulated code. |

`inherit` uses the main session's model. Set models with `dtech-aidlc config model`. The subagent file is rewritten, so the change takes effect without editing any prompt.

## What to commit

Commit `.dtech-aidlc/intents/`, `.dtech-aidlc/lessons.md`, `.dtech-aidlc/config.json`, `.claude/settings.json` and `.mcp.json`. The chain of artifacts and their history *is* the audit trail: who asked for what, what the agent produced, who approved it.

Telemetry under `.dtech-aidlc/telemetry/` is git-ignored automatically.

## Telemetry

Every operation from the CLI or MCP writes one event: trace = intent, span = stage, plus agent, model, via, origin, outcome and duration. Titles, notes and artifact text are never written.

`dtech-aidlc monitor` shows events per intent on `127.0.0.1`. Use it to see where intents wait: a long gap before `gate.approved` is a review bottleneck, not a coding one.

## Start small

You do not need all six stages on day one.

1. Write a `CLAUDE.md` with your build and test commands.
2. Run plan → build → test on one real change. Skip the others with a reason.
3. Add design once you have one skill worth enforcing.
4. Add deploy and maintain when the first three feel routine.

# dtech-aidlc runbook

How to run a change through the loop, stage by stage. Commands are on the [cheatsheet](cheatsheet.md).
The method comes from Anthropic's [AI-Native SDLC Playbook](https://assets.claude.com/5f640b0ae71b855ddd9989d43952da707f62866f.pdf) (Louis Claxton). This runbook keeps the parts you can act on. Each stage says what dtech-aidlc does for you and what you must set up yourself.

## The idea in five lines

1. Code is no longer the slow part. The steps around it are: planning, review, release.
2. So each stage ends with **one committed artifact**, and the next stage starts by reading it.
3. Claude writes every artifact. **You approve every gate.**
4. Maintain feeds what it learns back into a new intent. The line becomes a loop.
5. The chain of artifacts is the audit trail: who asked for what, what the agent made, who approved it.

```
plan → design → build → test → deploy → maintain ─┐
  ↑                                                │
  └──────────── next intent (--parent) ────────────┘
```

## Roles

| Who | Does | Never does |
|---|---|---|
| **You** | Start intents, read artifacts, approve, reject, skip or close, authorize production changes | Write the artifacts yourself (correct them instead) |
| **Claude** (main session) | Runs the stage command, hands work to the subagent, checks the artifact with `report` | Approves, rejects, skips or closes |
| **Subagent** | Does one stage's work, writes one artifact | Touches another stage's artifact |
| **dtech-aidlc** | Owns state, checks sections, records history and telemetry | Decides anything |

## One-time setup

1. **Install.** `cargo install --path . --locked`, then `dtech-aidlc install` in your project. Restart Claude Code and approve the `dtech-aidlc` MCP server.
2. **Write `CLAUDE.md`** at the repo root. Run `/init`, then cut it to one page:
   - one command each for build, test and lint, with an example of healthy output;
   - the conventions that matter;
   - the mistakes Claude keeps making. When Claude makes a mistake twice, add the fix here.
3. **Write skills** for standards that must hold every time (security, API style, brand, diagrams). One folder per skill: `.claude/skills/<name>/SKILL.md`. Its `description` says when it applies. The policy owner signs off each change. Test it: ask for the task in three different ways and check the skill loads each time.
4. **Back hard rules with hooks.** A skill is advice; a hook in `.claude/settings.json` blocks the action. Use hooks for protected paths, secrets in the diff, and edits to test files during a fix.
5. **Pick one source of truth per artifact.** If Jira or another tool already holds the record, either make the repo the source and link to it, or make the tool the source and keep the markdown as a copy. At the minimum, each artifact names the ticket id and each ticket names the commit.

## Each stage, the same four steps

```sh
/dtech-aidlc-<stage> [<id>]                     # 1. Claude: brief → subagent → artifact → report
# 2. you read .dtech-aidlc/intents/<id>/<artifact>
! dtech-aidlc approve <id> <stage>              # 3a. accept
! dtech-aidlc reject  <id> <stage> --note "…"   # 3b. or send back
/dtech-aidlc-<next stage>                       # 4. go on
```

Each stage below lists: what to give Claude, when to approve, what to set up beyond dtech-aidlc, and how to measure it.

---

### 1. Plan → `intent.md`

Capture *what* and *why*, in the requester's words. No solution yet.

**Start:** `/dtech-aidlc-plan <idea, ticket link or incident>`. Add `--parent <id>` when the idea comes from a past intent's maintain stage.

**Give Claude:** real sources: ticket links, chat threads, metrics. The planner quotes them and does not invent users or data.

**Sections:** Problem · Who · Outcome · Signals of success · Out of scope.

**Approve when:**
- a product owner can read it in two minutes and agree;
- each signal of success is checkable: a metric with a band, or a behavior a test can see;
- a proposed solution, if any, is marked "proposed by requester", not treated as the answer.

**Reject when:** it invents data, names a solution as the problem, or a signal cannot be checked.

**Beyond dtech-aidlc:** people who are not engineers can write intents in claude.ai with a GitHub connector. Claude commits the file for them.

**Measure:**
- Leading: time from `start` to plan approved (`history` in `state.json`). Expect hours, not weeks.
- Lagging: share of intents approved, not abandoned. Edits to `intent.md` after design starts.

### 2. Design → `spec.md`

Requirements and design in one pass, shaped by your skills.

**Start:** `/dtech-aidlc-design`.

**Give Claude:** the skills in `.claude/skills/`. The designer loads every skill that applies and lists them under **Skills applied**.

**Sections:** Requirements · Design · Diagrams · Acceptance criteria · Risks · Skills applied.

**Approve when:**
- each requirement traces to the intent's Problem or Outcome;
- each acceptance criterion is testable (Given / When / Then, or a command and its expected result);
- the diagrams (Mermaid) match the Design section, or the spec says "none" and why;
- the open questions from the intent are answered or carried forward.

**Read Risks first.** Anything marked *regulated* or *critical* goes to its policy owner before you approve, and needs a human reviewer at deploy. For high-risk work, ask a tech lead too.

**Beyond dtech-aidlc:** for front-end work, mock the screen in a design tool from the intent, then hand the mock to build.

**Measure:**
- Leading: time from plan approved to design approved.
- Lagging: rework. Count `reject … design` entries in `history` after build started.

### 3. Build → `plan.md` + commits

Nothing is built without an accepted plan.

**Start:** `/dtech-aidlc-build`. It runs in two passes:
1. **Plan pass.** The builder reads the code and writes `plan.md`. It changes no other file.
2. You accept the plan in the chat, or say what to change. Ask: what can this break, which step is most risky, what did you choose not to do?
3. **Implement pass.** The builder follows the plan, tests each step and commits with the intent id.

**Sections:** Steps · Files touched · Test approach.

**Accept the plan when:** an engineer who missed the conversation could build from it alone.

**During the build:**
- Steps marked parallel can run in separate git worktrees. Start with two or three. Add more only while your review keeps up.
- If the build departs from the plan, the builder updates `plan.md` to match.
- If the builder says the spec is wrong, do not patch around it: `! dtech-aidlc reject <id> design --note "…"`.

**Approve the gate when:** every plan step is committed and its test passes, or the blocked step is named with a reason.

**Beyond dtech-aidlc:** Claude Code auto mode for routine work with a tight spec, small blast radius and good test cover. Build-time hooks: run the formatter after each edit, block protected paths.

**Measure:**
- Leading: share of builds approved without a reject.
- Lagging: how often the merged diff still matches `plan.md` (the releaser checks this).

### 4. Test → `test-report.md`

Evidence, not claims.

**Start:** `/dtech-aidlc-test`.

**Give Claude:** a feedback loop. One command each for build and tests in `CLAUDE.md`, each exits non-zero on failure. For UI work, a browser or screenshot tool.

**Sections:** Commands run · Results · Acceptance criteria check · Gaps.

**Approve when:** every acceptance criterion has *pass*, *fail* or *not checked*, with the command and output that prove it.

**Read Gaps.** An unchecked criterion is a risk you accept by approving.

**On failure:** usually `! dtech-aidlc reject <id> build --note "…"`, then `/dtech-aidlc-build`. The tester may add tests but never changes product code.

**For bug fixes:** write the failing test first, see it fail for the right reason, commit it. Then fix the code without editing the test. A hook that blocks test-file edits during the fix makes this hold.

**Beyond dtech-aidlc:** evals in CI. Collect 20 to 50 real tasks with their accepted outcome. Run them with `claude -p` on a schedule and on every change to `CLAUDE.md`, `.claude/**` or skills. Add one eval per production incident.

**Measure:**
- Leading: first-pass CI success for agent-written changes.
- Lagging: review time per PR; change failure rate.

### 5. Deploy → `review.md` + PR

The agentic review layer. The agent goes up to the production gate and never past it.

**Start:** `/dtech-aidlc-deploy`. The releaser reviews the diff against spec and plan, opens or updates the PR, reads CI and writes a decision.

**Sections:** PR · Findings · CI status · Release decision.

**Findings** are ranked blocker, major, minor, with file and line. The releaser fixes nothing; findings go back to build.

**Decision:** `ready`, `ready-with-risks` or `not-ready`, with one line of reason.

**Approve when:** you accept the release. Merge and deploy through your normal pipeline.

**Always add a human code review** for auth, payments, data migrations, infrastructure, and anything marked regulated or critical.

**Beyond dtech-aidlc:**
- `REVIEW.md` at the repo root: the review passes (bugs, security, match to spec and plan), what counts as important versus a nit, what to skip.
- Branch protection: a code owner must approve. The agent has no route to push to main.
- A production gate hook: blocks a production deploy until a named person authorizes it.
- When a review flags the same mistake twice, add the fix to `CLAUDE.md`.

**Measure:**
- Leading: time to first review; share of review comments fixed without a human touching the branch.
- Lagging: defects caught before merge versus defects that reach production.

### 6. Maintain → `maintain.md`

Check each signal of success against real data after release.

**Start:** `/dtech-aidlc-maintain`. Name the metric and log sources Claude can reach.

**Sections:** Observed · Diagnosis · Action · Lessons · Next intent.

**Approve when:** each signal has a verdict with a number and its source, and Next intent is filled ("none" or a seed).

**Rules:**
- The operator proposes actions (rollback, fix, config change). It never changes production. You authorize.
- Lessons go to `.dtech-aidlc/lessons.md`. Plan and design read that file next time.
- If Next intent is not "none", start it: `/dtech-aidlc-plan --parent <id> <seed>`. That closes the loop.

**Beyond dtech-aidlc (the self-running loop):**
1. Pick one metric with a stable baseline: CI failure rate, post-deploy 5xx rate, PR cycle time.
2. Write a detection script with no model in it: rolling mean and standard deviation. Test it.
3. Set tiers in version-controlled config: 1σ log, 2σ Claude diagnoses read-only, 3σ Claude opens a PR or runs a pre-approved runbook such as rollback.
4. Claude writes the finding as a new intent. A person triages it: fix now, schedule, or dismiss.
5. Make rollback one command and rehearse it in staging before the agent ever needs it.

**Measure:**
- Leading: time from breach to an intent in the queue.
- Lagging: share of findings that become merged fixes; repeat incidents of the same kind.

---

## Gates

**Approve** when the artifact is complete, correct and you would sign your name under it. Your name goes into `state.json`.

**Reject** with a note that says *what to change*, not just "wrong". You can reject an earlier stage: rejecting `design` while at build sends design, build and every later stage back to `pending`. The artifacts stay, and the agent revises them with your note.

**Skip** only with a real reason, for example "one-line fix, the intent is the spec". dtech-aidlc records the reason. Prefer skipping design for tiny changes. Do not skip test.

**Close** ends an intent at any stage: `! dtech-aidlc close <id> --reason "…"`. Use it when the work is dropped, replaced by another intent, or finished outside the loop. Stage statuses and artifacts stay; the intent takes no more gates. If work remains later, start a new intent with `--parent <id>`.

### Why Claude cannot approve

`dtech-aidlc install` adds deny rules to `.claude/settings.json` for `approve`, `reject`, `skip` and `close`, and the MCP server does not offer them. Claude Code treats Bash rules as a guard against mistakes, not a security boundary, so each gate also records:

- `by`: `$DTECH_AIDLC_ACTOR` or your OS user
- `origin`: `claude-session` when the command ran inside Claude Code, otherwise `terminal`

Run gates from your own terminal, or with `!` in Claude Code. Check `history` in `state.json` if in doubt.

For a regulated team, put the deny rules and hooks in managed settings that engineers cannot change. See [settings](https://code.claude.com/docs/en/settings).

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

`inherit` uses the main session's model. Set models with `dtech-aidlc config model`. dtech-aidlc rewrites the subagent file, so the change takes effect without editing any prompt. Rerun your evals after a model change.

## What to commit

Commit `.dtech-aidlc/intents/`, `.dtech-aidlc/lessons.md`, `.dtech-aidlc/config.json`, `.claude/settings.json`, `.mcp.json`, `CLAUDE.md` and `.claude/skills/`. Review changes to `CLAUDE.md` and skills like code.

dtech-aidlc tells git to ignore `.dtech-aidlc/telemetry/`.

## Telemetry

Every operation from the CLI or MCP writes one event: trace = intent, span = stage, plus agent, model, via, origin, outcome and duration. It never writes titles, notes or artifact text.

`dtech-aidlc monitor` shows events per intent on `127.0.0.1`. Use it to see where intents wait: a long gap before `gate.approved` is a review bottleneck, not a coding one.

## Start small

You do not need all six stages on day one.

1. Write a `CLAUDE.md` with your build and test commands.
2. Run plan → build → test on one real change. Skip the others with a reason.
3. Add design once you have one skill worth enforcing.
4. Add deploy once you have `REVIEW.md` and branch protection.
5. Add maintain once rollback is one rehearsed command.

## Further reading

- [Set up Claude Code for your organization](https://code.claude.com/docs/en/admin-setup)
- [Settings](https://code.claude.com/docs/en/settings) · [Permissions](https://code.claude.com/docs/en/permissions) · [Sandboxing](https://code.claude.com/docs/en/sandboxing)
- [Hooks guide](https://code.claude.com/docs/en/hooks-guide) · [Hooks reference](https://code.claude.com/docs/en/hooks)
- [Skills](https://code.claude.com/docs/en/skills) · [Plugin marketplaces](https://code.claude.com/docs/en/plugin-marketplaces)
- [Monitoring (OpenTelemetry)](https://code.claude.com/docs/en/monitoring-usage)

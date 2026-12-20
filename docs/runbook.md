# dtech-aidlc runbook

How to run a change through the loop, stage by stage. Commands are on the [cheatsheet](cheatsheet.md).
This runbook keeps the parts you can act on. Each stage says what dtech-aidlc does for you and what you must set up yourself.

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
| **You** | Start intents, read artifacts, answer the gate question (approve, reject, go back, skip or close), authorize production changes | Write the artifacts yourself (correct them instead) |
| **Claude** (main session) | Runs the stage command, hands work to the subagent, checks the artifact with `report`, asks the gate question, runs `dtech-aidlc decide` after your answer | Decides a gate without your answer; runs the typed verbs |
| **Subagent** | Does one stage's work, writes one artifact | Touches another stage's artifact |
| **dtech-aidlc** | Owns state, checks sections, records history and telemetry | Decides anything |

## One-time setup

1. **Install.** `cargo install --path crates/cli --locked` (and `cargo install --path crates/web --locked` for the web app, `dtech-aidlc-web`), then `dtech-aidlc install` in your project. Restart Claude Code and approve the `dtech-aidlc` MCP server.
2. **Write `CLAUDE.md`** at the repo root. Run `/init`, then cut it to one page:
   - one command each for build, test and lint, with an example of healthy output;
   - the conventions that matter;
   - the mistakes Claude keeps making. When Claude makes a mistake twice, add the fix here.
3. **Write skills** for standards that must hold every time (security, API style, brand, diagrams). One folder per skill: `.claude/skills/<name>/SKILL.md`. Its `description` says when it applies. The policy owner signs off each change. Test it: ask for the task in three different ways and check the skill loads each time.
4. **Back hard rules with hooks.** A skill is advice; a hook in `.claude/settings.json` blocks the action. Use hooks for protected paths, secrets in the diff, and edits to test files during a fix.
5. **Pick one source of truth per artifact.** If Jira or another tool already holds the record, either make the repo the source and link to it, or make the tool the source and keep the markdown as a copy. At the minimum, each artifact names the ticket id and each ticket names the commit.

## Project-specific agent knowledge and templates

The standard prompts and required artifact sections remain the default. You can opt in to project-specific additions beneath the project root:

- `.dtech-aidlc/agents/<agent>.md` supplements one exact standard agent: `dtech-aidlc-planner`, `dtech-aidlc-designer`, `dtech-aidlc-builder`, `dtech-aidlc-tester`, `dtech-aidlc-releaser`, or `dtech-aidlc-operator`.
- `.dtech-aidlc/templates/<stage>.md` adds required sections for one exact stage: `plan`, `design`, `build`, `test`, `deploy`, or `maintain`. Use one or more top-level `## ` headings with substantive bodies. Do not repeat standard or extension headings, even with different capitalization; the fragment adds section requirements, not text automatically copied into the artifact.

Standard instructions take precedence over extension guidance. Extensions are project-authored Markdown, not an enforcement/security boundary, and conflicts with standard constraints or human gates must be surfaced for review. Missing files mean no extension. A present unreadable, invalid UTF-8, malformed, or project-root-escaping file causes a path-specific error; there is no silent fallback or home/global lookup. Extension content is read from the current project on each `next`/`report` and is not stored in state or telemetry. Since reports use the current template, edits made after a brief may change section requirements and cause report failure; refresh the brief and update the artifact.

For example, these optional extensions request a grounded, illustrative design mockup:

`.dtech-aidlc/agents/dtech-aidlc-designer.md`:

```markdown
When useful, create a supporting HTML mockup at `mockups/design-preview.html`
under the current intent directory. Never overwrite an existing file. Make it
self-contained and locally previewable without network access, external fonts,
CDNs, remote scripts/services, credentials, or real personal data. Use clearly
illustrative data. In the spec's `## Screen designs`, link every depicted screen
and interaction to requirement IDs and relevant system paths; explicitly identify
missing evidence rather than inventing it. The mockup is supplementary; preserve
the standard spec and human gate.
```

`.dtech-aidlc/templates/design.md`:

```markdown
## Screen designs
For every screen/interaction in an optional mockup, list requirement IDs and
system paths that ground it, or explicitly state that evidence is missing. Label
the mockup illustrative and supplementary.
```

After `/dtech-aidlc-design`, inspect the spec's relative artifact link and mapping, then open the HTML locally. Verify that the mockup is grounded in supplied requirements and system files, uses only illustrative data and local resources, does not overwrite existing files, and looks correct. Automated section/link checks cannot establish visual correctness or semantic grounding; a human must review before approval. These extensions stay in the project and are not installed into `.claude`; rerun `dtech-aidlc install` after upgrading the binary to refresh the embedded standard commands and agents.

## Each stage, the same four steps

```sh
/dtech-aidlc-<stage> [<id>]                     # 1. Claude: brief → subagent → artifact → report
# 2. you read .dtech-aidlc/intents/<id>/<artifact>
# 3. Claude asks the gate question (AskUserQuestion): Approve, Reject, Go back, Skip or close
#    you answer; Claude runs `dtech-aidlc decide <id> …`
/dtech-aidlc-<next stage>                       # 4. go on
```

No AskUserQuestion in your harness? Claude prints the typed gates. Run them yourself:
`! dtech-aidlc approve <id> <stage>`, `! dtech-aidlc reject <id> <stage> --note "…"`, `! dtech-aidlc back <id> <stage> --note "…"`.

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
- the diagrams (Mermaid) match the Design section and render in the preview, or the spec says "none" and why;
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

**Sections:** Steps · Files touched · Risks · Proof.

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

**Go back** revises an earlier stage: `! dtech-aidlc back <id> <stage> --note "…"`, or choose Go back at the gate. The stage must be earlier than the open one (for the open stage, use reject). That stage and every later stage return to `pending`, and the stage note reads `back: <note>`. Artifacts stay on disk. A later stage that has an artifact is marked `stale`: `next` lists those files and the agent rewrites them from the new inputs. Reporting the stage clears its mark. In build, the plan has its own question (Accept, Change, Go back to design); Accept is recorded as `plan-accept` in `history`.

**Skip** only with a real reason, for example "one-line fix, the intent is the spec". dtech-aidlc records the reason. Prefer skipping design for tiny changes. Do not skip test.

**Close** ends an intent at any stage: `! dtech-aidlc close <id> --reason "…"`. Use it when the work is dropped, replaced by another intent, or finished outside the loop. Stage statuses and artifacts stay; the intent takes no more gates. If work remains later, start a new intent with `--parent <id>`.

### Why Claude cannot approve

Claude runs a gate only with `dtech-aidlc decide`, and only after you answer the gate question. `dtech-aidlc install` adds deny rules to `.claude/settings.json` for the typed verbs `approve`, `reject`, `back`, `skip` and `close` (rerun `install` to get the `back` rule), and the MCP server offers none of them. `decide` is not denied. `install` adds no allow rule for it, so the Claude Code permission prompt for `Bash(dtech-aidlc decide:*)` stays on by default: your answer is the first human step and the prompt is the second. Claude Code treats Bash rules as a guard against mistakes, not a security boundary, so each gate also records:

- `by`: `$DTECH_AIDLC_ACTOR` or your OS user
- `origin`: `claude-session` when the command ran inside Claude Code, otherwise `terminal`. Claude Code sets the same variable for a typed `!` command, so `origin` cannot tell a typed gate from a Claude gate.
- `via`: `ask` for a gate run by `decide`, `cli` for a typed verb, `mcp` for `report`. This is the field to check. Old entries show `cli` for every gate.

The deploy command asks a second question ("Accept the release?") before it approves.

### Gates in a hub

A hub (`dtech-aidlc init --hub <dir>`) has a gate policy per stage in its `config.json` `gates`: `human` or `delegated`. Defaults: plan..test `delegated`, deploy and maintain `human`. Change them on `/settings` (Workflow).

- `human`: the loop's agent review is refused (`stage <s> needs a human decision (gate policy human)`). The loop stops, and a person decides on the board (`/board/intent/<id>`, Approval panel) or with `dtech-aidlc approve|reject`.
- `delegated`: the loop's agent review decides. The board refuses a decision; the CLI is still allowed.
- The policy is snapshotted when a stage opens. A change applies only to stages that have not started.
- The board always sends the revision it showed. Pass `--revision <r>` to the CLI for the same check (`report` and `next` print it; for build use `review_revision`). A changed artifact fails with no state change.
- Each human decision adds `decision`, `actor: "local"`, `revision` and `reason` to its `history` entry. A board decision has `via: "board"` and `origin: "app"`; the timeline shows `agent-review` as "delegated" and `ask` as "cli (ask)".
- An invalid `config.json` blocks every transition that keeps an intent open (since 2.15.0, also in Mode 1). Fix the file to continue; `close` still works.

### The runner in a hub (Unix)

`dtech-aidlc-web` on a hub runs intents by spawning `claude -p`, one session per stage, at most `max_parallel` at a time; a session past `stage_timeout` loses its process group and the run is `blocked`. The web app prints `runner: <n> queued, max_parallel <m>` as its second startup line. `dtech-aidlc hub run [--hub <name>]` runs the same queue in a terminal, without the web app. Only one process runs a hub's queue: the first to take `<hub>/.dtech-aidlc/runner.lock`. A second one stops (`hub run`) or serves the board without running (`dtech-aidlc-web` prints `runner: not started here: …`).

While a deploy waits on a person, the runner reads its PRs' CI once a minute and shows it as the run's reason (failing checks, running checks, or passed). The deploy decision card shows the same, with links. When CI fails, use "Back to Build with the CI failure" on the card: the failing checks and error lines become the note, Build fixes them, and Test and Deploy run again. Approving over failing or running CI, or a `not-ready` release decision, needs a reason and is recorded as an override. To let the runner send a failing deploy back to Build by itself, set `"ci_auto_back": 1` (up to 5 times per intent) in `<hub>/.dtech-aidlc/config.json`. If a PR was merged while CI fails, the intent page offers a follow-up intent seeded with the failure.

1. Pick how sessions reach a model (Settings, AI): the `machine` profile uses `claude`'s own login on this machine (log in once; run **Test**), an `apikey` profile or an `endpoint` gateway profile uses a key you store with the key field or `printf '%s\n' "$KEY" | dtech-aidlc ai set-key <profile>`. Then pick GitHub access (Settings, GitHub): method A uses the machine `gh` login (**Sign in** shows a device code, or `gh auth login` / `dtech-aidlc github login`), method B a fine-grained PAT (`printf '%s\n' "$PAT" | dtech-aidlc github set-token`), needed if the hub clones private repos. Check repos on Settings, Repos with **Check access**: Design refuses a repo that is `read-only` or `not-found`.
2. New task intents (`dtech-aidlc start "<idea>" --task <id>` or the board's Add intent) are queued at once and start as soon as a slot is free. This costs tokens straight away. Other intents start with **Run** on `/board/intent/<id>`.
3. Plan..Test with policy `delegated` are decided by the session's agent review. A `human` stage, Deploy and Maintain end as `awaiting_approval`: decide on the board or with the CLI, and the next stage is queued.
4. While a session runs, the intent page's Runner card shows its Live log (thinking, assistant text, tool calls, short results; the same readable lines as `.dtech-aidlc/intents/<id>/runs/<stage>-<n>.log`). To try another model, pick it in **Model for next run** (or `dtech-aidlc intent model <id> <model|default>`): it applies from the next stage or retry; the running `claude -p` keeps its model, so stop or wait for the current session first. A `blocked` run shows its reason and log tail on the intent page. Fix the cause, then press **Retry**; nothing respawns on its own. A Build that needs a different repo set shows the `dtech-aidlc back <id> design --note "…"` command to run.
5. From Build on, the session works in `<hub>/.dtech-aidlc/worktrees/<id>/<repo>` on branch `aidlc/<id>`, made from the repo's `path` clone (a fetch, a branch and a worktree entry are added there) or a hub clone in `<hub>/.dtech-aidlc/repos/`. dtech-aidlc removes only folders under `worktrees/<id>/` and never deletes a branch.

Binaries and URLs come from `DTECH_AIDLC_CLAUDE` (else the hub `config.json` `claude_bin`, else `claude`), `DTECH_AIDLC_GH` (else `gh`; account switch needs gh 2.40+) and `DTECH_AIDLC_GITHUB_URL` (default `https://github.com/`). The runner sets `DTECH_AIDLC_ROOT` to the hub for each session; the CLI uses it as the project root. `dtech-aidlc github status|login|logout` manages the machine `gh` accounts from a terminal; Settings, GitHub offers Switch and Sign out. Account changes are audited on the hub, never with token values.

AI profiles and GitHub method B: keys and the PAT live in the OS keychain (macOS `/usr/bin/security`, Linux `secret-tool` from libsecret-tools), or, when `DTECH_AIDLC_SECRET_DIR` is set (unix; the Docker image sets `/data/secrets`), in 0600 files in that folder; with none of these, only `machine` and method A work. `config.json` gets a `hub_id` the first time a secret is stored, and keychain items are named after it, so a copied hub folder shares them. Each spawn builds its env once: the allowlist, `DTECH_AIDLC_ROOT`, the profile's `ANTHROPIC_*` names, then under B `GH_TOKEN`, an empty `GH_CONFIG_DIR` and a `GIT_CONFIG_COUNT` credential helper (git 2.31+). A missing key, token or keychain blocks the stage before any git call or spawn, with a reason that names the profile or method; an auth failure inside a session is `blocked` and never respawned. `DTECH_AIDLC_FAKE_KEYCHAIN` stores secrets as plain files for tests and dev builds and is ignored by release builds; the board shows `keychain: fake (test)`.

Security limits: agents run with Bash and can read `ANTHROPIC_*` and `GH_TOKEN` from their own env, and same-user processes can read a session's env and the keychain items; use a key made only for the hub and a PAT limited to the hub repos. A session runs with `allow: Bash`, an allowlisted env and deny rules for the gate commands, `decide`, the token, `gh pr merge` and edits to the hub's `config.json`, `repos.json`, `settings-audit.jsonl`, `state.json`, `runner.json` and session settings. Deny rules stop mistakes, not a determined agent (`sh -c` or a `gh api` call is not matched). A session uses the machine `gh` account, so it can push wherever that account can. The hub itself never merges.

If you add `Bash(dtech-aidlc decide:*)` to `allow`, your answer is the only human step. For a regulated team, put `Bash(dtech-aidlc decide:*)` in managed `ask` (always prompt) or `deny` (typed `!` gates only), and put the deny rules and hooks in managed settings that engineers cannot change. See [settings](https://code.claude.com/docs/en/settings). Check `history` in `state.json` if in doubt.

### Hub repos and extensions

**Empty hub.** A hub with no repos in `repos.json` cannot pass Design (every hub intent needs `## Affected repos`). `start` and `task new` warn on stderr, and the board shows a banner. Add a repo in Settings → Repos (`dtech-aidlc-web`, then `/settings#hub-repos`), then report Design again.

**Layers.** Each stage reads standard → hub layer (`<hub>/.dtech-aidlc/agents/<agent>.md`, `templates/<stage>.md`) → repo layers (the same paths in each frozen repo, from Build on). Edit the hub layer on `/board/extensions` (Save validates first; the Expand wizard guides a new one). Change a repo layer through a commit or PR in that repo: Build and later read it from the repo's base commit in `state.json` `repos[i].base`, never from the worktree. The endpoints are `GET /api/extensions`, `GET /api/extensions/<kind>/<name>`, `PUT /api/extensions/hub/<kind>/<name>` and `GET /api/intents/<id>/extensions/<stage>`.

**Extension conflicts.** `extensions invalid:` lists every problem with its layer label, for example `duplicate template heading: ## Extra in hub .dtech-aidlc/templates/build.md and repo a:.dtech-aidlc/templates/build.md@1a2b3c4`. No side wins: rename or remove the heading in one layer (hub on `/board/extensions`, repo by a commit), then Retry the run. A repo fix reaches only intents whose base includes it; an intent already past Build start keeps its base, so fix the hub side, or send the intent back to Design for a new freeze. Existing hubs: repos that already carried Mode 1 extensions can now clash at Build start.

**Stale after an extension edit.** Editing a hub file (or a base change) after `report` marks the ready stage `stale: extensions changed`; decisions with a revision get `stale_revision`. Get a fresh brief, bring the artifact in line, and report again. The `ext: hub · <rev>` badge on the intent page opens the resolved brief and says whether it changed.

**Save is stricter than `next`.** A board hub-layer Save also refuses a clash with every hub repo's `origin/<default branch>` layer, not only the frozen repos of some intent. So a Save can be refused while every current intent still resolves; fix the repo side or choose another heading.

**Audit and tamper.** Each Save appends to `<hub>/.dtech-aidlc/extensions-audit.jsonl` (no content). Runner sessions cannot Edit or Write the hub layer; a Bash write is not blocked but changes the revision, so the stage goes stale with no audit line.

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

In a hub, one intent can use another model for its runner sessions: `dtech-aidlc intent model <id> <model|default>` or **Model for next run** on the intent page. It sets the model of that intent's top-level runner session (the loop manager, or the releaser and operator) from its next stage or retry; the stage agents that session calls keep the models from `config model`.

`inherit` uses the main session's model. Set models with `dtech-aidlc config model`. dtech-aidlc rewrites the subagent file, so the change takes effect without editing any prompt. Rerun your evals after a model change.

## What to commit

Commit `.dtech-aidlc/intents/`, `.dtech-aidlc/lessons.md`, `.dtech-aidlc/config.json`, `.dtech-aidlc/repos.json` (related git repositories; `dtech-aidlc repos` lists them), `.claude/settings.json`, `.mcp.json`, `CLAUDE.md` and `.claude/skills/`. Missing `config.json` is created as `{}` on `dtech-aidlc install`. Review changes to `CLAUDE.md` and skills like code.

dtech-aidlc tells git to ignore `.dtech-aidlc/telemetry/`.

A hub kept in git should ignore `.dtech-aidlc/intents/*/runs/`, `.dtech-aidlc/worktrees/` and `.dtech-aidlc/repos/` (session logs, worktrees and hub clones).

## Telemetry

Every operation from the CLI or MCP writes one event: trace = intent, span = stage, plus agent, model, via, origin, outcome and duration. It never writes titles, notes or artifact text.

`dtech-aidlc-web` shows events per intent for every registered repo on `127.0.0.1`. Use it to see where intents wait: a long gap before `gate.approved` is a review bottleneck, not a coding one. `dtech-aidlc monitor` prints the same data as text in a terminal (intents with stage, events, errors and tokens, then the newest events; `monitor <id>` for one intent's timeline; `--json` for the raw rows), with no server.

- **Registry.** `dtech-aidlc install` registers the repo in `~/.dtech-aidlc/registry.json`; re-run it once in repos installed before 2.14.0. `serve` re-reads the registry on each request. A repo whose folder is gone shows as `missing` and is skipped; remove it on `/settings`. Started inside an unregistered repo, `serve` prints a hint to run `dtech-aidlc install` there.
- **Token.** `serve` prints `http://127.0.0.1:<port>/monitor#token=<token>` once. The token is fixed and lives in `~/.dtech-aidlc/token` (`0600`). `dtech-aidlc token show` prints it; `dtech-aidlc token rotate` (or Rotate on `/settings`, after re-entering the current token) replaces it at once, and other open tabs then ask you to sign in again.
- **Port.** `--port <n>`, else `~/.dtech-aidlc/app.json` (saved on `/settings`, applies after a restart), else 7420. A busy port is an error; start with `--port <n>` to pick another.
- **Home.** `DTECH_AIDLC_HOME=<absolute path>` moves `~/.dtech-aidlc` for the CLI, the app and the tests. Use a temp dir to try things without touching your real registry.
- **Hub mode.** `serve` picks the hub once at startup. With exactly one hub registered it runs in hub mode and prints `monitor: hub "<name>" → http://127.0.0.1:<port>/board#token=…`; `--hub <registry name>` picks one when two or more are registered. Without `--hub`, two or more hubs mean repo mode and the line `monitor: several hubs registered (a, b); start with --hub <name> to open a board`. A hub registered while `serve` runs needs a restart. If the hub folder disappears, the hub API routes answer 503 `hub_unavailable` and `/monitor` keeps working.
- **Board.** `/board` (tasks in New / Active / Done, New task, Mark Done?), `/board/task/<id>` (intents, usage, Add intent) and `/board/intent/<id>` (stages, telemetry, audit timeline, Approval). Hub settings on `/settings` (General, Repos, Workflow) append every change to `<hub>/.dtech-aidlc/settings-audit.jsonl`, and a token rotate adds `{"group":"access","key":"token","new":"token rotated"}` without the value.

The page has a top nav (Monitor, Settings) and a Repo filter in the top bar ("All repos" adds a Repo column to the intents and events tables). Monitor shows tiles, a chart and the intents table (click a row to select the intent), with a 7d / 30d / 90d / All range picker (default 30d). It reads the newest 5000 events and says `latest 5000 only` when older data may be missing. Chart.js 4.6.2 is vendored in `crates/web/src/monitor/assets/chart.umd.min.js` and served at `/chart.umd.min.js`; at each release check `npm view chart.js version` and its advisories, then re-vendor (steps in the comment above `CHART_JS` in `http.rs`).

### Session usage contract and limits

Checked against 20 real Claude Code transcripts. The fixtures below and in `tests/session_usage.rs` / `crates/core/src/session_usage.rs` were constructed for this change, not captured or sanitized from real conversations. Synthetic passes validate only an assumed adapter contract; no real fixture is required for these tests, and no real-version support claim follows from them.

Assumed transcript row shape: top-level `type: "assistant"`, owner `sessionId`, object `message` with stable `id` and object `usage`. Its four independently optional fields are `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`. Synthetic exclusions use boolean top-level `isSidechain: true` and `isSubagent: true`; these spellings are fixture conventions, not verified real-version aliases. Rows of any other `type` are skipped. A row of an unknown type (not `user`, `system` or `progress`) that carries a `message.usage` object invalidates exact coverage (`unsupported_transcript`). Foreign owners are excluded; absent ownership/ID or unsupported assistant shape invalidates exact coverage.

Fresh input excludes cache reads and writes. Output is the source's reported output, including any reported thinking already; never add thinking again. Cached tokens mean reads/hits, not creation/writes. Aggregate cache creation is not added to its five-minute/one-hour breakdowns. Processed input = fresh input + reads + creation only when all three are known. Counts must be nonnegative JSON integers fitting `u64`, summed with overflow checks. Numeric zero means explicitly reported zero; `null` means unavailable, never a fabricated zero or a lower partial sum. Each category is independently nullable, unless missing coverage invalidates all totals.

Status is `available` for four exact components under this synthetic contract, `partial` for some usable data with unknown totals, otherwise `unavailable`. Fixed reason priority (first applicable): `source_unavailable`, `collection_limit`, `malformed_transcript`, `unsupported_transcript`, `missing_identity`, `overflow`, `invalid_usage`, `missing_fields`, `no_usage`, `complete`.

Response identity is `(sessionId, message.id)`: last usage object replaces earlier copies in full, with no inheritance of missing/invalid fields; duplicate assistant content blocks and hook deliveries do not inflate counts. Distinct retry/model-response IDs count once. Only the explicitly supplied main transcript is rescanned; child/sidechain/subagent files, independent teammates and auxiliary/background/unrecorded failed requests are not discovered or included. This is not account/billing reconciliation. No fake intent trace, stage span, configured model or agent is attached to a session snapshot.

Resume with the same session ID recomputes retained responses plus new IDs. New/forked IDs are independent, and foreign/fork-ancestor records are excluded. Stop marks a completed turn, not the end of the session; SessionEnd is a graceful-end checkpoint, not guaranteed capture of every background request or abrupt crash. Source deletion, rewriting, retention or truncation can lower a later snapshot; there is no durable ledger, automatic backfill or reconstruction of lost history.

Snapshots are **replacements, not deltas**. Select the newest `ts` for the session; for ties use the last event in returned order. Never sum snapshots, and never conceal a newer unavailable observation with an older available one. Queries retain oldest-first order within the selected newest window: default 1,000 events, maximum 5,000. Session/trace filters are ANDed before the event limit, legacy events without session IDs are skipped by session queries, and absent events mean unknown, not zero. The monitor's Session token usage card applies this rule: one row per session, newest snapshot; the SQLite store and the authenticated API expose every field.

### Synthetic manual collection

Install/build the new binary first. This exact shell example requires `dtech-aidlc` on PATH, Python 3 and `mktemp`; it uses only disposable synthetic roots, no live transcript, settings, account or model request. Keep the terminal open until inspection is finished.

```sh
# SYNTHETIC ONLY: constructed assumed adapter shape, never a real transcript.
SYNTHETIC=$(mktemp -d)
export SYNTHETIC
python3 -I - <<'PY'
import json, os
from pathlib import Path
base = Path(os.environ['SYNTHETIC']).resolve()
project = base / 'project'
config = base / 'config'
project.mkdir()
source = config / 'projects' / 'custom-synthetic-directory' / 'Synthetic_A.jsonl'
source.parent.mkdir(parents=True)
def record(response, input, output, reads, creation):
    return {'type': 'assistant', 'sessionId': 'Synthetic_A', 'message': {
        'id': response, 'usage': {'input_tokens': input, 'output_tokens': output,
        'cache_read_input_tokens': reads, 'cache_creation_input_tokens': creation}}}
rows = [record('r1', 100, 5, 300, 40), record('r1', 100, 20, 300, 40),
        record('r1', 100, 20, 300, 40), record('r2', 50, 10, 200, 0)]
source.write_text(''.join(json.dumps(row) + '\n' for row in rows))
(base / 'envelope.json').write_text(json.dumps({'session_id': 'Synthetic_A',
    'transcript_path': str(source), 'cwd': str(project), 'hook_event_name': 'Stop'}))
PY
(
  cd "$SYNTHETIC/project" || exit 1
  CLAUDE_CONFIG_DIR="$SYNTHETIC/config" DTECH_AIDLC_TELEMETRY=on \
    dtech-aidlc telemetry collect-session --json < "$SYNTHETIC/envelope.json"
)
python3 -I - <<'PY'
import json, os
from pathlib import Path
base = Path(os.environ['SYNTHETIC'])
import sqlite3
db = sqlite3.connect(base / 'project/.dtech-aidlc/telemetry/telemetry.db')
event = json.loads(db.execute('SELECT json FROM events ORDER BY id DESC LIMIT 1').fetchone()[0])
keys = ['input_tokens', 'output_tokens', 'cache_read_input_tokens', 'cache_creation_input_tokens']
assert [event[k] for k in keys] == [150, 30, 500, 40]
assert event['usage_record_count'] == 2 and event['usage_status'] == 'available'
assert event['usage_scope'] == 'main_transcript' and event['checkpoint'] == 'turn'
print(json.dumps(event, indent=2))
PY
```

The explicit JSON and persisted version-1 SQLite event both contain `(150, 30, 500, 40)`, two responses, `complete`, `main_transcript`; processed input is 690, not fresh input 690 or cache reads 540. Repeating collection produces another replacement with identical totals. Change the synthetic envelope event to `SessionEnd` to obtain `checkpoint: "session_end"`.

For API inspection, register the disposable project in a disposable home and start the dashboard in another terminal (export the same `SYNTHETIC` there first):

```sh
export DTECH_AIDLC_HOME="$SYNTHETIC/home"
(cd "$SYNTHETIC/project" && dtech-aidlc install)
dtech-aidlc-web --port 8765
```

Back in the first terminal, read the token into `TOKEN` locally (do not put it in a URL), then query:

```sh
TOKEN=$(DTECH_AIDLC_HOME="$SYNTHETIC/home" dtech-aidlc token show)
curl --silent --show-error --header "Authorization: Bearer $TOKEN" \
  'http://127.0.0.1:8765/api/events?session=Synthetic_A&limit=1000'
```

The same endpoint accepts `trace=<existing-intent>&session=Synthetic_A` and applies both filters; a whole-session snapshot has no invented trace, so that combination normally excludes it. Session IDs allow 1–128 ASCII letters/digits/underscores/hyphens. Each row carries `"repo": "project"`; add `&root=project` to read only that repo. Stop the disposable server, then remove only the disposable root (it holds the disposable home too) with `rm -rf -- "$SYNTHETIC"`.

### Stop and SessionEnd hooks

`dtech-aidlc install` merges the collector into the **project** `.claude/settings.json`: one `Stop` and one `SessionEnd` entry, each `dtech-aidlc telemetry collect-session --hook || true` with a five-second timeout. `|| true` keeps a stale 2.0.6 or older binary (which exits 2 on `--hook`) from blocking every turn. Install treats any existing Stop/SessionEnd command containing `collect-session` and `--hook` as the collector, and stops with an error instead of overwriting a `hooks` value that is not an object or a `Stop`/`SessionEnd` value that is not an array. Existing hooks, permissions, status line and other settings stay. Rerunning install adds no duplicate. Restart Claude Code or review `/hooks` to load them.

```json
{
  "hooks": {
    "Stop": [
      {"hooks": [{"type": "command", "command": "dtech-aidlc telemetry collect-session --hook || true", "timeout": 5}]}
    ],
    "SessionEnd": [
      {"hooks": [{"type": "command", "command": "dtech-aidlc telemetry collect-session --hook || true", "timeout": 5}]}
    ]
  }
}
```

Requirements: `dtech-aidlc` is on the hook's PATH; the hook's working directory is the project; the source is a regular non-symlink file at `$CLAUDE_CONFIG_DIR/projects/<single-directory>/<session_id>.jsonl` (or `$HOME/.claude/projects/...`). To turn collection off without editing settings, set `DTECH_AIDLC_TELEMETRY=off`.

To stop collection for good, set `DTECH_AIDLC_TELEMETRY=off`: `dtech-aidlc install` adds the hooks back on every run. To remove the entries anyway, read current settings again, remove **only** the exact collector command objects from Stop/SessionEnd (and empty wrappers introduced solely for them), preserve all other entries, and validate JSON/schema/diff again. Restore a backup only if doing so cannot erase subsequent user edits. MCP and permissions need no change.

Hook mode is valueless `--hook`, incompatible with `--json`, exits 0 with no stdout or content-bearing stderr even for invalid input, unavailable sources or failed persistence, and emits no hook decision. Explicit mode reports sanitized validation errors nonzero; a valid safe envelope with missing/unreadable source returns an unavailable all-null observation. Arbitrary envelope fields, content, paths, titles, notes and credentials are never forwarded. Stdin is limited to 64 KiB, lines to 4 MiB; limits withhold exact totals. Full rescans can exceed the five-second timeout. A missing binary/PATH, hook timeout, disabled hooks, crashes or abrupt exit can leave observations stale/absent; SessionEnd is not a durability guarantee.

`DTECH_AIDLC_TELEMETRY=off` prevents transcript access and telemetry creation, with a disabled result containing no token numbers in explicit mode and silence in hook mode. Writes remain local, metadata-only, git-ignored and best effort; directory, daily output and `.gitignore` symlinks are rejected. Storage failure does not fail workflow operations or imply that explicit output was saved. No automatic source scanning or backfill occurs; install is the only step that adds the hooks.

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

## Usage per intent

`dtech-aidlc telemetry collect-session` (the Stop and SessionEnd hook) also splits the session's usage per turn and stores one row per turn in `usage_turns` in `.dtech-aidlc/telemetry/telemetry.db`. The owner of a turn is the intent id named in its `/dtech-aidlc-* <id>` slash command or in a dtech-aidlc tool call (MCP tools and `dtech-aidlc` CLI calls). A turn that names no id goes to the last intent the session named, or to `(unattributed)`. A turn that names two or more intents goes to `(shared)`. Files in `<session>/subagents/agent-*.jsonl` are counted too (since 2.2.0), owned by the id in the subagent's first prompt. A newer snapshot replaces the older rows of the same session. `ts` is the transcript time of the turn (`NULL` when the transcript gives none), and a rerun does not change it. Unknown counts stay `NULL`, shown as `unknown`.

- CLI: `dtech-aidlc usage <id> [--json]`.
- API: `GET /api/usage` (all owners) or `GET /api/usage?trace=<id>`, same bearer token as `/api/events`.
- Monitor: the Intents table has Input, Output, Cache read and Cache write columns. A `*` means some turns are unknown and the number adds the known turns only.
- Old `events-*.jsonl` files are imported once on the first open and left in place. Use `/api/events` or the `sqlite3` tool to read events.

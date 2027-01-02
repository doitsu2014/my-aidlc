# dtech-aidlc CLI runbook

How the loop works, what each stage and step means, and which commands and features you can use. To install, read the [installation guide](installation.md). For how it is built, read the [architecture docs](architecture/README.md).

## 1. The core idea

1. Writing code is no longer the slow part. Planning, review and release are.
2. So every change runs through six stages. Each stage ends with **one committed artifact**, and the next stage starts by reading it.
3. Claude writes every artifact. **You decide every gate.**
4. Maintain feeds what it learned into a new intent, so the line becomes a loop.
5. The chain of artifacts plus `state.json` history is the audit trail: who asked, what the agent made, who approved it.

```
plan → design → build → test → deploy → maintain ─┐
  ↑                                                │
  └──────────── next intent (--parent) ────────────┘
```

**Words you will see**

| Word | Means |
|---|---|
| **Intent** | One change, from idea to production. Lives in `.dtech-aidlc/intents/<id>/`. |
| **Stage** | One of the six steps above. Each has one slash command, one subagent and one artifact. |
| **Artifact** | The Markdown file a stage writes, with required `## ` sections. |
| **Brief** | What `next` prints: agent, model, inputs, output path, required headings, template. |
| **Report** | `report` checks that every required section exists and has content, then marks the stage `ready`. |
| **Gate** | Your decision on a `ready` stage: approve, reject, go back, skip or close. |

## 2. Who does what

| Who | Does | Never does |
|---|---|---|
| **You** | Start intents, read artifacts, answer the gate question, authorize production changes | Write artifacts yourself (correct them through a reject note instead) |
| **Claude** (main session) | Runs the stage command, hands work to the subagent, runs `report`, asks the gate question, runs `dtech-aidlc decide` after your answer | Decides a gate without your answer; runs the typed gate verbs |
| **Subagent** | Does one stage's work and writes one artifact | Touches another stage's artifact |
| **dtech-aidlc** | Owns state, checks sections, records history and telemetry | Decides anything |

## 3. Before you start (once per project)

1. **Install** dtech-aidlc and run `dtech-aidlc install` in the project: see the [installation guide](installation.md).
2. **Write `CLAUDE.md`** at the repo root. Run `/init`, then cut it to one page: one command each for build, test and lint (each exits non-zero on failure), the conventions that matter, and the mistakes Claude keeps making. When Claude makes a mistake twice, add the fix here.
3. **Write skills** for standards that must hold every time (security, API style, brand, diagrams): `.claude/skills/<name>/SKILL.md`. Its `description` says when it applies. The designer loads every skill that applies.
4. **Back hard rules with hooks.** A skill is advice; a hook in `.claude/settings.json` blocks the action. Use hooks for protected paths, secrets in the diff, and edits to test files during a bug fix.
5. **Pick one source of truth per artifact.** If Jira or another tool holds the record, link both ways: the artifact names the ticket id, the ticket names the commit.

## 4. Every stage, the same four steps

```sh
/dtech-aidlc-<stage> [<id>]        # 1. Claude: brief → subagent → artifact → report
# 2. you read .dtech-aidlc/intents/<id>/<artifact>
# 3. Claude asks the gate question: Approve, Reject, Go back, Skip or close
#    you answer; Claude runs `dtech-aidlc decide <id> …` (the permission prompt stays on)
/dtech-aidlc-<next stage>          # 4. go on
```

| Step | What happens | Command underneath |
|---|---|---|
| 1. Brief | dtech-aidlc prints what the stage needs: agent, model, input files, output path, headings | `dtech-aidlc next [<id>]` |
| 2. Work | The stage subagent reads the inputs and writes the artifact | — |
| 3. Report | Every required section must exist and have real content; template hints `<!-- … -->` do not count. Passing marks the stage `ready` | `dtech-aidlc report [<id>] <stage>` |
| 4. Gate | You decide; the next stage opens on approve | `decide` (Claude, after you answer) or a typed verb (you) |

No AskUserQuestion in your harness? Claude prints the typed gate; run it yourself with `!`:
`! dtech-aidlc approve <id> <stage>`, `! dtech-aidlc reject <id> <stage> --note "…"`, `! dtech-aidlc back <id> <stage> --note "…"`.

`<id>` is optional for `next` and `report` when only one intent is open. `/dtech-aidlc-status` lists open intents and the one next action.

## 5. The six stages

| Stage | Command | Subagent (default model) | Artifact | Required sections |
|---|---|---|---|---|
| Plan | `/dtech-aidlc-plan <idea>` | `dtech-aidlc-planner` (opus) | `intent.md` | Problem · Who · Outcome · Signals of success · Out of scope |
| Design | `/dtech-aidlc-design` | `dtech-aidlc-designer` (opus) | `spec.md` | Requirements · Design · Diagrams · Acceptance criteria · Risks · Skills applied |
| Build | `/dtech-aidlc-build` | `dtech-aidlc-builder` (sonnet) | `plan.md` + commits | Steps · Files touched · Risks · Proof |
| Test | `/dtech-aidlc-test` | `dtech-aidlc-tester` (sonnet) | `test-report.md` | Commands run · Results · Acceptance criteria check · Gaps |
| Deploy | `/dtech-aidlc-deploy` | `dtech-aidlc-releaser` (sonnet) | `review.md` + PR | PR · Findings · CI status · Release decision |
| Maintain | `/dtech-aidlc-maintain` | `dtech-aidlc-operator` (sonnet) | `maintain.md` | Observed · Diagnosis · Action · Lessons · Next intent |

In a hub, Design also requires `## Affected repos`.

### 5.1 Plan → `intent.md`: what and why

Capture the request in the requester's words. No solution yet.

- **Start:** `/dtech-aidlc-plan <idea, ticket link or incident>`. Add `--parent <id>` when the idea comes from an earlier intent's Maintain.
- **Give Claude:** real sources (ticket links, chat threads, metrics). The planner quotes them and does not invent users or data. Lessons in `.dtech-aidlc/lessons.md` are read too.
- **Approve when:** a product owner agrees after two minutes of reading; each signal of success is checkable (a metric with a band, or a behavior a test can see); a requester's proposed solution is marked "proposed by requester".
- **Reject when:** it invents data, names a solution as the problem, or a signal cannot be checked.

### 5.2 Design → `spec.md`: requirements and design in one pass

- **Start:** `/dtech-aidlc-design`.
- **Give Claude:** your skills in `.claude/skills/`. The designer lists the ones it used under **Skills applied**.
- **Approve when:** each requirement traces to the intent's Problem or Outcome; each acceptance criterion is testable (Given/When/Then, or a command and its expected result); the Mermaid diagrams match the Design section, or the spec says "none" and why; open questions are answered or carried forward.
- **Read Risks first.** Anything marked *regulated* or *critical* goes to its policy owner before you approve, and needs a human reviewer at Deploy.

### 5.3 Build → `plan.md` + commits: nothing is built without an accepted plan

Build runs in two passes:

1. **Plan pass.** The builder reads the code and writes `plan.md`. It changes no other file.
2. **Plan acceptance.** Claude asks: Accept, Change, or Go back to design. Ask yourself: what can this break, which step is riskiest, what was left out? Accept is recorded as `plan-accept` in history. A plan changed after acceptance must be accepted again.
3. **Implement pass.** The builder follows the plan, tests each step and commits with the intent id. If the work departs from the plan, it updates `plan.md`.

- **Accept the plan when:** an engineer who missed the conversation could build from it alone.
- **Approve the gate when:** every plan step is committed and its test passes, or a blocked step is named with a reason.
- **If the builder says the spec is wrong,** do not patch around it: go back to Design.

### 5.4 Test → `test-report.md`: evidence, not claims

- **Start:** `/dtech-aidlc-test`.
- **Give Claude:** a feedback loop: the build and test commands in `CLAUDE.md`; for UI work, a browser or screenshot tool.
- **Approve when:** every acceptance criterion is *pass*, *fail* or *not checked*, each with the command and output that prove it.
- **Read Gaps.** An unchecked criterion is a risk you accept by approving.
- **On failure:** reject Build with a note, then run `/dtech-aidlc-build`. The tester may add tests but never changes product code.
- **Bug fixes:** commit a failing test first, see it fail for the right reason, then fix the code without editing the test.

### 5.5 Deploy → `review.md` + PR: up to the production gate, never past it

- **Start:** `/dtech-aidlc-deploy`. The releaser reviews the diff against spec and plan, opens or updates the PR, reads CI and writes a decision.
- **Findings** are ranked blocker, major, minor, with file and line. The releaser fixes nothing; findings go back to Build.
- **Decision:** `ready`, `ready-with-risks` or `not-ready`, with one line of reason. Claude asks a second question ("Accept the release?") before approving.
- **Approve when:** you accept the release. Merge and deploy through your normal pipeline.
- **Always add a human code review** for auth, payments, data migrations, infrastructure and anything marked regulated or critical. Protect the main branch so the agent has no route to push to it.

### 5.6 Maintain → `maintain.md`: check the outcome, close the loop

- **Start:** `/dtech-aidlc-maintain`. Name the metric and log sources Claude can reach.
- **Approve when:** each signal of success has a verdict with a number and its source, and Next intent is filled ("none" or a seed).
- The operator proposes actions (rollback, fix, config change). It never changes production; you authorize.
- Lessons go to `.dtech-aidlc/lessons.md`, which Plan and Design read next time.
- If Next intent is not "none": `/dtech-aidlc-plan --parent <id> <seed>`.

## 6. Gates

| Decision | Use when | Effect |
|---|---|---|
| **Approve** | The artifact is complete, correct and you would sign it | `ready` → `approved`; your name goes into history; the next stage opens |
| **Reject** | Something must change. The note says *what*, not just "wrong" | That stage and every later one → `pending`. Works on the open stage or an earlier one. Artifacts stay; the agent revises them with your note |
| **Go back** | An earlier stage needs a revision | That earlier stage and every later one → `pending`, note `back: <note>`. Later artifacts are marked `stale`; `next` lists them and the agent rewrites them |
| **Skip** | A real reason exists, e.g. "one-line fix, the intent is the spec" | Stage → `skipped`, reason recorded. Prefer skipping Design for tiny changes; do not skip Test |
| **Close** | Work dropped, replaced, or finished outside the loop | Intent → `closed` at any stage. Start a follow-up with `--parent <id>` |

**Stage status:** `pending` (not reported, or sent back) · `ready` (passed `report`, waiting for you) · `approved` · `skipped`. An intent's stage is the first one not approved or skipped, `done`, or `closed`.

**Revision check.** `report` and `next` print the artifact's revision. `approve` and `reject` accept `--revision <r>` and refuse if the artifact changed since you read it.

**Hub: pushed and committed work.** In a hub, `report` commits what is left in each worktree with the trailers `Dtech-Aidlc-Intent: <id>` and `Dtech-Aidlc-Stage: <stage>`, and refuses commits of this stage without them. Add them with `git commit --amend` or `git rebase`, or run `git reset --soft <the commit before>` and report again. Build, Test and Deploy cannot be approved while a worktree has uncommitted files: report again. Approving Deploy with commits that are not pushed needs `--note`.

**Hub: GitHub refuses a push that changes `.github/workflows/`.** The sign-in has no `workflow` permission. Run `gh auth refresh -h github.com -s workflow` (then `gh auth setup-git` if it is refused again), or give the saved token `Workflows: Read and write` (classic token: the `workflow` scope). Then press Retry push. The permission lets agents change CI files.

### Why Claude cannot approve

- `dtech-aidlc install` adds deny rules for the typed verbs `approve`, `reject`, `back`, `skip` and `close`, and for `intent remove` and `task delete`, which delete worktrees. The MCP server offers none of them. After an upgrade, run `dtech-aidlc install` again in each project to get new rules.
- Claude runs a gate only with `dtech-aidlc decide`, after you answer. `install` adds no allow rule for it, so the Claude Code permission prompt stays on: your answer is the first human step, the prompt is the second.
- Bash deny rules are a guard against mistakes, not a security boundary. Each gate records `by` (`$DTECH_AIDLC_ACTOR` or your OS user), `origin` (`claude-session` or `terminal`) and `via` (`ask` = `decide`, `cli` = typed verb, `board` = web app). Check `via` in `state.json` history.
- A regulated team puts `Bash(dtech-aidlc decide:*)` in managed `ask` (always prompt) or `deny` (typed gates only), and keeps deny rules and hooks in managed settings.

## 7. Features you can use

### 7.1 Let it run to Test: `/dtech-aidlc-loop`

`/dtech-aidlc-loop <id>` hands one intent to the `dtech-aidlc-loop-manager`, which shows the current stage and the stopping reason. An unknown id is treated as a new idea and started as a new intent.

- Within this loop only, a delegated reviewer decides the Plan, Design, Build and Test gates and the separate Build plan acceptance, each tied to the reviewed artifact revision. Reviewer identity and independence are not authenticated or a security guarantee.
- On a recoverable failure in the current stage it diagnoses, states a fix and retries, at most 2 repairs per stage. Missing, stale or ambiguous evidence still stops it.
- It never starts Deploy or Maintain. Human workflows outside the loop are unchanged.
- It is not Claude Code `/loop` and not a recurring job: no interval, no scheduled rerun. Resume it after a decision to re-read state.
- Do not run concurrent operations on the same intent. Each write of the state is locked, but the work of a stage is not.

### 7.2 Models per agent

```sh
dtech-aidlc config model                              # list
dtech-aidlc config model dtech-aidlc-tester haiku     # set
dtech-aidlc config model dtech-aidlc-tester default   # back to the prompt's default
```

Values: `opus` · `sonnet` · `haiku` · `fable` · `inherit` (the main session's model) · a full id such as `claude-opus-5-5` · `default`. dtech-aidlc rewrites the installed subagent file, so no prompt edit is needed. Keep Design on `opus`; mistakes there cost the most. Use `haiku` for the tester on a cheap, well-tested repo, or `opus` for the releaser on regulated code. In a hub, `dtech-aidlc intent model <id> <model|default>` picks the model for one intent's next runner sessions.

### 7.3 Project extensions

Add project knowledge to an agent, or extra required sections to an artifact, without changing the loop. `/dtech-aidlc-expand` guides you through choosing and writing one; it creates nothing itself.

| File | Adds | Names |
|---|---|---|
| `.dtech-aidlc/agents/<agent>.md` | Instructions for one standard agent | `dtech-aidlc-planner`, `-designer`, `-builder`, `-tester`, `-releaser`, `-operator`, `-loop-manager` |
| `.dtech-aidlc/templates/<stage>.md` | Required sections for one stage's artifact | `plan`, `design`, `build`, `test`, `deploy`, `maintain` |

Rules for a template file: one or more top-level `## ` headings, each with real guidance; no prose before the first heading; no heading that repeats a standard or another extension heading (case-insensitive). The heading becomes required; its guidance is not copied into the artifact.

- Extensions are read from the project root on every `next` and `report`. A missing file means no extension; an unreadable, invalid UTF-8, malformed or root-escaping file fails with its path. No home or global fallback. Contents are never stored in state or telemetry.
- Standard instructions, standard templates and human gates win over extensions. Conflicts are surfaced for review, not followed. Extensions are trusted project text, not a security boundary. Never put secrets in them.
- If you edit a template after a brief, run `next` again and bring the artifact in line before `report`.
- `report` checks that sections exist and have content, not that the instructions were followed. Review the output yourself.

Example: ask the designer for an illustrative HTML mockup. `.dtech-aidlc/agents/dtech-aidlc-designer.md`:

```markdown
When useful, create a supporting HTML mockup at `mockups/design-preview.html`
under the current intent directory. Never overwrite an existing file. Keep it
self-contained: no network, CDNs, external fonts, credentials or real personal
data. In the spec's `## Screen designs`, link each screen to requirement IDs and
system paths, or say that evidence is missing.
```

`.dtech-aidlc/templates/design.md`:

```markdown
## Screen designs
For each screen in an optional mockup, list the requirement IDs and system paths
that ground it, or state that evidence is missing. Label the mockup illustrative.
```

In a hub, extensions have layers (standard → hub → each affected repo from Build on); see the [app and hub BRDs](brd/README.md).

### 7.4 Hub mode from the terminal

A hub groups tasks across several repos, and a runner starts one `claude -p` session per stage for you. Setup is in the [installation guide](installation.md#5-set-up-a-hub-optional).

```sh
dtech-aidlc task new "Refunds" --type feature --hints payments-api   # task t-0001 in New
dtech-aidlc start "Refund API" --task t-0001                          # intent, queued at once (costs tokens)
dtech-aidlc hub run                                                   # run the queue here (Unix), or use dtech-aidlc-web
dtech-aidlc status <id>                                               # stages, plus each repo's PR and CI
```

- Each stage has a gate policy, `human` or `delegated` (`dtech-aidlc settings workflow --gates design=human,…`). Defaults: Plan to Test `delegated`, Deploy and Maintain `human`. A `human` stage waits as `awaiting_approval` for `dtech-aidlc approve|reject` or the board.
- Runner states: `queued` → `running` → `awaiting_approval`, `needs_input` (the session asked questions: answer with `dtech-aidlc intent answer <id>` or on the board) or `blocked` (read the reason, fix, then `dtech-aidlc intent retry <id>`; nothing respawns on its own).
- Control an intent: `intent run|pause|resume|retry <id>`; ship work in progress with `intent commit|pr|ship <id>`.
- See the context of a running session with `dtech-aidlc session <id>`, and shorten it with `--compact`. `dtech-aidlc settings workflow --auto-compact 150000` makes new sessions compact by themselves about 33,000 tokens before that number; `auto` is Claude's default. Sessions you start yourself use `/context`, `/status` and `/compact`.
- Build and later work in `<hub>/.dtech-aidlc/worktrees/<id>/<repo>` on branch `aidlc/<id>`. The hub never merges a PR.

### 7.5 Remove finished intents

A done or closed intent keeps its worktrees, often many gigabytes of build output. Remove it on **Monitor** (select, then Remove) or in a plain terminal:

```sh
dtech-aidlc intent remove <id>...          # shows what would be deleted; deletes nothing
dtech-aidlc intent remove <id>... --yes    # deletes the worktrees and hides the rows
```

- **Deleted:** the intent's worktrees, with their git-ignored files. This includes a local `.env`; the plan names every such file. It cannot be undone.
- **Kept:** the intent and its page, all branches (also commits never pushed), pull requests and telemetry. Totals still count the intent.
- **People only.** The command refuses inside an agent session (`CLAUDECODE` or `DTECH_AIDLC_INTENT` is set), and `install` adds a deny rule for it.
- The exit code is 1 if any intent was refused or not removed completely. The others are still removed.
- A separate clone that you made inside an ignored folder is not in any git list the hub knows. It is deleted like other ignored files, and the plan names only the folder.
- The check does not see the edit set aside by a stopped `git rebase --autostash` or `git merge --autostash`, or commits on no branch that are not at `HEAD`. They are lost. Look for them before you remove: see the known gaps in [7.6](#76-delete-a-task).

**When it is refused.** Nothing was deleted, except where the table says so. The page and the terminal show the message; `--json` also shows the code.

| Code | Means | What to do |
|---|---|---|
| `no_intent` | the id is unknown or not valid | check the id with `dtech-aidlc status` |
| `intent_open` | the intent is not done or closed | finish it or close it first |
| `session_running` | a session of the hub still runs for it | wait until it has stopped; the hub stops the session of a closed intent within seconds. If the message names a process number, the hub cannot tell whether that process is the session: look at it with `ps -fp <pid>`. If it is the session, wait until it ends, or stop it. If it is another program, restart that program so that it gets another number. Then try again. Retry and Resume of such an intent are accepted and queue it, but the hub starts no session beside that process: the run is blocked again with the same text until the process has ended |
| `busy` | another removal or a session start works on it | try again in a few seconds; a large deletion can take minutes |
| `uncommitted_files` | a repo has changed or untracked files | commit or delete the named files |
| `hidden_edits` | a file is edited but marked `skip-worktree` or `assume-unchanged`, so `git status` does not show it | save the edit elsewhere, or clear the mark with `git update-index --no-skip-worktree <file>` or `--no-assume-unchanged <file>`, then commit or undo it |
| `unsaved_commits` | the worktree is on a commit that no branch, remote branch or tag has | save it: `git branch <name> <commit>` |
| `nested_worktree` | another git worktree is inside this one | save what you need, then run the `git worktree remove` command of the message |
| `not_a_worktree` | a folder there is not a git worktree of its repo, so its files cannot be checked | save what you need, then delete or move the named folder yourself |
| `worktree_locked` | a person locked the worktree in git | `git worktree unlock <path>` |
| `has_submodules` | a submodule there can have commits of its own | push them, then remove the worktree yourself |
| `worktrees_changed` | a worktree came or went during the check | try again |
| `move_failed` | the folder could not be renamed, often because a program has a file open | close the program, then try again |
| `put_back_failed` | worktrees that were moved aside cannot go back | see "A folder left in `checking`" below |
| `git_failed` | git could not read a repo or worktree | fix what the message names |
| `repos_invalid` | `repos.json` cannot be read | fix the file |
| `lock_failed`, `state_unavailable`, `runner_unavailable` | the hub cannot read or write its own files | check the disk and the permissions of the hub folder and `~/.dtech-aidlc` |
| `record_failed` | the removal could not be recorded | as above. If the message says that the **end** was not recorded, the worktrees are already deleted: remove the intent again |

**When it is not removed completely.** The message names the repo and the folder in `.dtech-aidlc/worktrees/.trash/<id>/delete-<ms>/`, and the intent stays listed. Make that folder deletable, then remove the intent again: it goes on where it stopped. The same is true after a crash.

**A folder left in `checking`.** `.trash/<id>/checking/` holds complete worktrees that a stopped removal moved aside. Do not delete it. The next removal or session start moves it back to `worktrees/<id>` by itself. If something new is at that path, you get `put_back_failed` with both paths: save what you need from the new folder, move it away, and try again.

**Reopen a removed intent.** `dtech-aidlc back <id> <stage> --note "…"` (or `reject`) on a **done** intent lists it again. A closed intent cannot be reopened. All commits are on the kept branches; git-ignored files do not come back.

- The next session from Build on makes the worktrees again. An intent added from a task whose run is `done` starts no session, so make them by hand, once per repo:

  ```sh
  git -C <base clone> worktree add <hub>/.dtech-aidlc/worktrees/<id>/<repo> aidlc/<id>
  ```

  The base clone is the repo's own `path`, else `<hub>/.dtech-aidlc/repos/<repo>`.
- Until a repo has its worktree, Commit & push, Open draft PR and Ship WIP skip it with "no worktree yet".
- If the machine's clock stepped back between the removal and the reopening, the intent is hidden again after it finishes. `dtech-aidlc intent remove <id>` still works on it.

### 7.6 Delete a task

Deleting a task also deletes the worktrees of **all its intents**, open ones too. Use Delete on the task's page, or a plain terminal:

```sh
dtech-aidlc task delete <id>                                             # shows the plan; deletes nothing
dtech-aidlc task delete <id> --confirm <code>                            # deletes, if there is no unsaved work
dtech-aidlc task delete <id> --confirm <code> --discard-unsaved <code>   # deletes the unsaved work too
```

Each step prints the next command with its codes. A code stands for exactly what was shown, so copy the command as it is.

- **Deleted:** the task, and the worktrees of its intents with their git-ignored files, such as a local `.env`. It cannot be undone.
- **Closed and stopped:** open intents are closed without a pull request, and running sessions are stopped first. Without a running hub this can take 15 seconds.
- **Kept:** intent folders and pages, all branches (also commits never pushed), pull requests, telemetry, and the worktrees of other tasks. Intents whose worktrees are deleted leave the Monitor list.
- **People only.** The command refuses inside an agent session, as `intent remove` does.
- **Exit code:** 0 for the plan and for a complete deletion; 1 when it was refused, needs the second code or is incomplete; 2 for a wrong command. `--json` prints the hub's answer.

**Unsaved work.** The second step lists changed and untracked files, edits that `git status` hides (`skip-worktree`, `assume-unchanged`), and commits on no branch, remote branch or tag that `HEAD` of the worktree holds. It does not find all unsaved work: see the known gaps below. It also comes when the loss cannot be listed completely, and says why:

| Reason | Means |
|---|---|
| `locked` | a person locked the worktree in git |
| `nested_worktree` | another git worktree is inside; it is deleted too |
| `submodule` | a submodule can have commits of its own; an empty path means that it was removed or deinitialised but its commits are still in the worktree's git folder |
| `git_repository` | another git repository is inside; its commits, branches and files are not listed |
| `not_a_worktree`, `clone_unreadable`, `git_failed` | git cannot say what is there: look at the folder yourself |
| `link_or_file` | it is a link or a file; only that is deleted, never the target of a link |
| `unreadable_entry` | a file or folder there cannot be read |

**When nothing was deleted.** The worktrees are where they were. A session that was stopped stays paused; Resume continues it.

| Code | Means | What to do |
|---|---|---|
| `plan_changed` | the task has other intents, sessions or worktrees than the plan said | look at the new plan and confirm it |
| `unsaved_work` | the second confirmation is needed, or the work changed since | look at the list and confirm it, or save the work first |
| `base_clone_inside` | the clone of a repo is inside one of the worktrees, and deleting it would delete branches | move the clone, then change its path in Settings → Repos |
| `not_a_worktree` | the folder of the worktrees is itself a link or a file, or the name of something in it is not valid UTF-8, so it cannot be shown for confirmation | save what you need, then move, rename or delete what the message names |
| `runner_unavailable` | it cannot be read whether a session still runs | try again; restart the hub if it stays |
| `busy`, `move_failed`, `put_back_failed`, `repos_invalid`, `record_failed` and others | as in [7.5](#75-remove-finished-intents) | as there; then delete the task again |

**When it is not complete.** The task stays, and the message names the repo and the folder in `.dtech-aidlc/worktrees/.trash/<id>/delete-<ms>/`. Make that folder deletable, then delete the task again. The same is true after a crash. What was confirmed and moved there is deleted without a new question.

**Known gaps (2.37.0): look before you delete.** In the first three cases, Delete removes work that the plan does not name, and it cannot be undone. Check each worktree in `<hub>/.dtech-aidlc/worktrees/<id>/` of every intent of the task. The same three cases apply to `intent remove` and to Remove on Monitor.

1. **A stopped `git rebase --autostash` loses the uncommitted edit.** Git keeps the edit only in the worktree's git folder, and `git status --porcelain` shows nothing. In each worktree, run `git -C <worktree> status`. If it says that a rebase is in progress, run `git -C <worktree> rebase --continue` or `git -C <worktree> rebase --abort`, and check that it says `Applied autostash`. The edit is then an uncommitted file, which the plan lists.
2. **A stopped `git merge --autostash` loses the uncommitted edit.** This also happens with `git pull` when it merges, with `merge.autostash` set in git's config, and with `--squash`. Git keeps the edit only in the file `MERGE_AUTOSTASH` in the worktree's git folder. `git status` does not show it, and after `--squash` it does not even say that a merge is in progress. When `git status --porcelain` shows nothing, one confirmation deletes the edit. When it shows conflicts or merged files, Delete asks for the second confirmation, but the list does not name the edit, and `intent remove` refuses only for the listed files. In each worktree, look for the file:

   ```sh
   ls "$(git -C <worktree> rev-parse --git-path MERGE_AUTOSTASH)"   # "No such file" means nothing is set aside
   ```

   If it is there, run `git -C <worktree> merge --quit` and check that it says `Your changes are safe in the stash`. This gives up the merge and leaves the merged and conflicted files as they are. The edit is now in `git stash list`, which deletion keeps. To get it back after the deletion, run `git -C <base clone> worktree add <new folder> <branch>` with the branch that the worktree was on, then `git -C <new folder> stash apply`. Name the entry, such as `stash@{1}`, if it is not the newest.
3. **Commits on no branch that are not at `HEAD` are lost.** Examples: a commit made on a detached `HEAD` before you checked a branch out again, or a commit that only a `refs/worktree/…` ref holds. In each worktree, run:

   ```sh
   git -C <worktree> log --oneline --reflog --not --branches --remotes --tags
   git -C <worktree> for-each-ref refs/worktree
   ```

   For each commit that you want to keep, run `git -C <worktree> branch <name> <commit>`. Deletion keeps branches. The first command can also list old versions of commits that you amended or rebased.
4. **A link in place of a worktree can make Delete fail every time.** This happens when the worktree's folder was moved away and replaced by a link to it, and it holds another git worktree. Each try, also with the second confirmation, says that the unsaved work changed, and nothing is deleted. Move the other worktree out first. Find its path, under `<hub>/.dtech-aidlc/worktrees/<id>/<repo>/`, with `git -C <base clone> worktree list` on the repo it belongs to. Then run:

   ```sh
   git -C <base clone> worktree unlock <path>               # only if it is locked
   git -C <base clone> worktree move <path> <new folder outside the hub's worktrees>
   ```

   Then delete the task as usual: the link is deleted and its target stays. Do not only delete the link by hand: the task can then be deleted, but the other worktree's files are left without their git record, and git no longer works in that folder.

**Limits**

- A git filter whose command points outside the worktree with a relative path (`../tool`) can give another result after the move. Then the second step comes back each time and nothing is deleted. Use an absolute path in the filter.

### 7.7 Telemetry and usage

Every CLI and MCP operation writes one event (intent, stage, agent, model, via, origin, outcome, duration) to the machine database. It never stores titles, notes or artifact text. The `Stop` and `SessionEnd` hooks that `install` adds also record token usage per session and per intent.

```sh
dtech-aidlc monitor              # intents and newest events of every registered repo
dtech-aidlc monitor <id>         # one intent's timeline
dtech-aidlc usage <id>           # tokens, sessions, events and errors of one intent
dtech-aidlc-web                  # the same data in the browser: Monitor
```

Use it to see where intents wait: a long gap before `gate.approved` is a review bottleneck, not a coding one. Set `DTECH_AIDLC_TELEMETRY=off` to turn it off. The intent list leaves out removed intents and says how many; their events still count, and `--json` lists them in `removed`. Usage numbers that are unknown show as `unknown`, never as a made-up zero.

### 7.8 Checks with the real claude

Run the contract tests when `claude` is updated. They use the installed `claude` with a scripted local model, so they need no login and cost nothing:

```sh
cargo build && cargo test --test claude_contract -- --ignored --nocapture
```

They need no login and no key. CI runs them on Linux, on macOS and in the Docker image with `CLAUDE_CONTRACT=1`, so that a missing `claude` is a failure.

Four checks need a real model or a person. They use a scratch hub, cost tokens, and run in a plain terminal, logged in to `claude`. Write no prompt text, token or key into the evidence files.

```sh
cd <my-aidlc checkout>
cargo leptos build --release && touch crates/web/build.rs && cargo build
export PATH="$PWD/target/debug:$PATH"
export DTECH_AIDLC_HOME="$(mktemp -d)"       # its own database, token and registry
HUB="$(mktemp -d)/scratch"
dtech-aidlc init --hub "$HUB" --name Scratch && cd "$HUB"
dtech-aidlc repos add demo --github <owner/repo> --description "Demo"   # a repo you may push to
dtech-aidlc-web --port 7599                  # open the printed link; use a second terminal, with the same exports, below
```

The boundary lines of a session, main and subagents. `dtech-aidlc session <id>` prints the session id:

```sh
S=<session id>
find ~/.claude/projects -path "*$S*" -name '*.jsonl' | while read -r f; do
  echo "$(basename "$f"): $(grep -c '"subtype":"compact_boundary"' "$f")"
  grep '"subtype":"compact_boundary"' "$f" | grep -o '"\(pre\|post\)Tokens":[0-9]*'
done
```

| Check | Steps | Passes when |
|---|---|---|
| Compact (`signal-3.md`) | `dtech-aidlc task new "Small change"`, `dtech-aidlc start "Small change" --task t-0001`. Repeat `dtech-aidlc session <id>` until **exactly one** subagent runs and has over 40,000 tokens. Press Compact once, or run `dtech-aidlc session <id> --compact`. Let the stage finish. Save the boundary lines, the tokens before and after, and `dtech-aidlc status <id>` | only the named agent has a boundary, exactly one; the second number is lower; the stage reported |
| Threshold (`signal-5.md`) | `dtech-aidlc settings workflow --auto-compact 100000`, then run an intent whose task makes the session read about 80,000 tokens of files. Do not press Compact | an agent has a boundary with `preTokens` near 67,000 |
| Memory (`signal-7.md`) | `dtech-aidlc terminal on`. On Assistant, add an entry such as "The release day is Tuesday". Start Claude Code and ask "Which day is the release day?". Clear the memory, press New chat, ask again | the first reply uses the fact, the second does not |
| Resources (`signal-10.md`) | Under a steady load, compare five readings of the Assistant page with `top`, `free -b`, `df -B1 "$HUB"` and `nvidia-smi` (on WSL `/usr/lib/wsl/lib/nvidia-smi`) | each differs by at most 5 points |

With several subagents the first check can only show at most one compaction per agent, so use one.

## 8. Command reference

Add `--json` to any command. `dtech-aidlc help` prints the full list.

**Loop**

| Command | Who | Does |
|---|---|---|
| `dtech-aidlc start "<idea>" [--parent <id>] [--task <id>]` | you, Claude | new intent at Plan |
| `dtech-aidlc status [<id>]` | you, Claude | all intents, or one in full |
| `dtech-aidlc next [<id>]` | you, Claude | brief for the current stage |
| `dtech-aidlc report [<id>] <stage>` | you, Claude | check sections → `ready` |
| `dtech-aidlc approve <id> <stage> [--note "…"] [--revision <r>]` | **you only** | approve, open the next stage |
| `dtech-aidlc reject <id> <stage> --note "…" [--revision <r>]` | **you only** | that stage and later → `pending` |
| `dtech-aidlc back <id> <stage> --note "…"` | **you only** | earlier stage and later → `pending`; later artifacts `stale` |
| `dtech-aidlc skip <id> <stage> --reason "…"` | **you only** | current stage → `skipped` |
| `dtech-aidlc close <id> --reason "…"` | **you only** | end the intent at any stage |
| `dtech-aidlc decide <id> <approve\|reject\|back\|skip\|close\|plan-accept> [<stage>] [--note "…"]` | Claude, after your answer | runs that gate with `via: ask` |
| `dtech-aidlc review <id> <stage> <approve\|reject\|plan-accept> <revision> [--note "…"]` | delegated reviewer | agent review in `/dtech-aidlc-loop` and hub `delegated` stages |
| `dtech-aidlc ask <id>` | runner session | questions for a person as JSON on stdin, then stop |

**Setup and settings**

| Command | Does |
|---|---|
| `dtech-aidlc install [--harness claude]` | agents, commands, deny rules, hooks, MCP server; safe to rerun |
| `dtech-aidlc config model [<agent> <model>]` / `config reload <agent>` | list or set a model / rewrite the installed agent file |
| `dtech-aidlc repos` | list `.dtech-aidlc/repos.json` |
| `dtech-aidlc init --hub <dir> [--name "<n>"]` | create and register a hub |
| `dtech-aidlc registry` / `registry remove <name>` | registered repos and hubs / drop a missing one |
| `dtech-aidlc port [<n>\|default]` / `token show\|rotate` | web app port / access token |
| `dtech-aidlc terminal on\|off\|status` | Terminal view of the Assistant, off by default. `on` is for **you only** and is refused inside an agent session; not available on Windows. [Read this first](installation.md#8-the-assistant-and-terminal-view) |

**Hub** (add `--hub <name>` when several hubs are registered)

| Command | Does |
|---|---|
| `dtech-aidlc task new\|list\|show\|edit\|done …` | manage tasks |
| `dtech-aidlc task delete <id> [--confirm <code> [--discard-unsaved <code>]]` | **you only**: show, then delete a task with the worktrees of its intents ([7.6](#76-delete-a-task)) |
| `dtech-aidlc hub run` | run the queue in this terminal (Unix) |
| `dtech-aidlc session <id> [--compact]` | context, state and compactions of the running session; `--compact` asks it to compact |
| `dtech-aidlc intent run\|pause\|resume\|retry\|answer\|commit\|pr\|ship\|model <id> …` | control one intent's runner |
| `dtech-aidlc intent remove <id>... [--yes]` | **you only**: show, then delete the worktrees of finished intents ([7.5](#75-remove-finished-intents)) |
| `dtech-aidlc settings general\|workflow …` | hub name, gate policy, `max_parallel`, `stage_timeout`, auto-compact threshold |
| `dtech-aidlc repos add\|edit\|delete\|check <name> …` | hub repos and access check |
| `dtech-aidlc extensions list\|show\|save …` | hub extension layer |
| `dtech-aidlc github status\|login\|switch\|logout\|method\|set-token\|remove-token\|test` | GitHub access |
| `dtech-aidlc ai status\|use\|set-key\|remove-key\|test\|models\|profile set\|profile delete` | AI profiles |

**Monitor and telemetry:** `dtech-aidlc monitor [<id>] [--repo <n>] [--limit <n>]`, `dtech-aidlc usage <id>`, `dtech-aidlc telemetry collect-session [--hook]`.

## 9. Common errors

| Message | Fix |
|---|---|
| `plan is pending; its artifact must be reported first` | run the stage command, or `dtech-aidlc report <id> plan` |
| `… is incomplete: - empty section: ## Who` | fill that section; template hints do not count |
| `… does not exist; write it first` | the subagent has not written the artifact yet |
| `<id> is at stage build, not design` | decide the current stage first |
| `several open intents (a, b); pass an intent id` | add the id |
| `design has nothing to reject yet` | only a reported or approved stage can be rejected |
| `build is the open stage or not reached; use reject` | `back` needs an earlier stage; use `reject` for the open one |
| `extensions invalid: …` | fix the named extension file (duplicate or empty heading, bad file) |

An invalid `.dtech-aidlc/config.json` blocks every transition that keeps an intent open; fix the file (`close` still works).

## 10. What to commit

| Path | Commit? |
|---|---|
| `.dtech-aidlc/intents/`, `lessons.md`, `config.json`, `repos.json`, `agents/`, `templates/` | yes |
| `.claude/settings.json`, `.mcp.json`, `CLAUDE.md`, `.claude/skills/` | yes; review changes to `CLAUDE.md` and skills like code |
| `.claude/agents/`, `.claude/commands/` | your choice (`install` regenerates them) |
| Hub: `intents/*/runs/`, `worktrees/`, `repos/` | ignore |

## 11. Start small

You do not need all six stages on day one.

1. Write a `CLAUDE.md` with your build and test commands.
2. Run Plan → Build → Test on one real change. Skip the others with a reason.
3. Add Design once you have one skill worth enforcing.
4. Add Deploy once you have a review checklist and branch protection.
5. Add Maintain once rollback is one rehearsed command.

## Environment variables

| Variable | Effect |
|---|---|
| `DTECH_AIDLC_ACTOR` | name recorded as `by` on gates (default: OS user) |
| `DTECH_AIDLC_TELEMETRY=off` | no telemetry, no transcript reads |
| `DTECH_AIDLC_HOME` | moves `~/.dtech-aidlc` (absolute path); use a temp dir to experiment |
| `DTECH_AIDLC_ROOT` | project root; the runner sets it for each session |
| `DTECH_AIDLC_CLAUDE` / `DTECH_AIDLC_GH` | the `claude` / `gh` binary the hub uses |
| `DTECH_AIDLC_GITHUB_URL` | clone URL prefix for hub clones (default `https://github.com/`) |

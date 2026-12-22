# Spec: Hub intent overhaul: gh workflow scope, commit tree per intent, larger task body, clearer intent states, stage proof and Markdown preview

Source: approved `intent.md` (signals S1-S16, defaults Q1-Q5). Code read at 2.32.0 (`3d819b7`).

## Requirements

"Hub intent" means an intent in a hub with frozen repos, so with worktrees. Delivery order is P1, P3, P2, P4. P1 and P3 depend on nothing else here and can be released alone.

### P1. GitHub permission

- **R1** (S1). Both sign-in paths, `github::login_interactive` (CLI) and `github::login_device` (hub), pass `--scopes workflow`. `github::ALLOWED` holds command pairs only and `auth login` is already in it, so it does not change.
- **R2** (S2). The hub pushes the intent's branches itself before it starts a Deploy session. A refused push blocks the run at Deploy with a reason that says what failed. The intent stays open, and Retry pushes again and continues the same intent.
- **R3** (S2). A push refused for the missing workflow permission is named as such, with the fix for the active sign-in method:
  - **Login (method A):** sign in again from Settings, GitHub, which now asks for the scope; or run `gh auth refresh -h github.com -s workflow`. If it is refused again, git is using another stored credential: run `gh auth setup-git`.
  - **Saved token (method B):** on GitHub, give a fine-grained token `Workflows: Read and write` (it also needs Contents and Pull requests), or a classic token the `workflow` scope. The value stays the same, so nothing is saved again unless the token was regenerated.
- **R4** (S3). `ship::ship_close` already refuses to close when a repo failed. The other ways to finish must not look like a shipped change either:
  - Approving Deploy with unpushed commits needs a reason on every path: board, CLI and `decide`. This check is local.
  - On the board, approving Deploy without a PR, or with an unreadable PR state, also needs a reason. The CLI gate does not read GitHub, as today; the page then shows `finished_no_pr` or an unknown PR state.
  - Board Close, CLI `close`, `decide close` and task delete record which repos had unpushed work.
  - The page says there is no PR, or that its state is unknown, before the person confirms Close and in the final state.

### P3. Text limits

- **R5** (S6, S7). A task description may hold 65,536 bytes of UTF-8. This text limit is separate from the request body cap and applies to the board, CLI and any other caller of `task::new` and `task::update`.
- **R6** (S6, S8). One body cap, 512 KiB, covers every PUT and POST route. It exceeds the worst JSON form of every advertised limit (table in D3). The refusal stays 413 `body_too_large`.
- **R7** (S7). Text over a limit is refused with a message that names the limit. The form stays open with the typed text.

### P2. Commits

- **R8** (S5). The hub, not only the prompt, commits the work of a hub intent when Build, Test or Deploy is reported. The report succeeds only when every existing worktree is clean and the stage's local commits name the intent and the stage. No change means no commit. Work that changes after the report is never committed by an approval: the approval is refused instead.
- **R9** (S5). When that commit fails, the stage does not become ready, the reason is recorded in the history, and the page shows it.
- **R10** (S5). **Not covered:**
  - Plan and Design (no worktree yet), intents whose Design was skipped, and single-project (Mode 1) use. `report` never commits a person's own checkout.
  - Maintain. It checks production and must not change code. If its session leaves changes, the page shows them as uncommitted.
- **R11** (S4). The intent page shows the commits since the recorded base as a tree: repo, commit, file, diff. It still works after the worktree is removed.

### P4a. Intent states

- **R12** (S9). Every intent has exactly one situation, computed in one place on the server. The page shows what happened and one primary action (state table in D5).
- **R13** (S10). The status panel comes directly under the page header, before every other panel, at every width.
- **R14** (S11). CI can be reloaded from the page, and the time of the last check is shown.
- **R15** (S12). Every action of the 2.32.0 intent page stays available (inventory in D6).

### P4b. Proof of completion

- **R16** (S13). Each of the six stages has a card with its result, completion time and proof. A click, or the keyboard, opens that stage's report.
- **R17** (S14). Screenshots are stored in the hub's intent folder, not in the worktree, and shown with their stage.
- **R18** (S15). A stage without screenshots shows its other proof. A stage that says it tested UI but saved none says so.

### P4c. Markdown

- **R19** (S16). Every Markdown file viewed in the hub opens in Preview with a Preview/Source switch. This includes the two views that lack one today: "Answers given so far" and the resolved brief of a stage. It also includes the read-only Standard and Repo layer files on the Extensions page.
  - **Excluded:** the coloured "Resolved brief" pane on the Extensions page (its colours mark the source layer, and Preview would remove them) and the short excerpt in the extension wizard (part of an editor).

### Traceability

| Signal | Requirements | Acceptance criteria |
|---|---|---|
| S1 | R1 | AC1 |
| S2 | R2, R3 | AC2, AC3, AC4, AC5 |
| S3 | R4 | AC6, AC7, AC8, AC34 |
| S4 | R11 | AC16, AC17, AC18 |
| S5 | R8, R9, R10 | AC12, AC13, AC14, AC15, AC35 |
| S6 | R5, R6 | AC9 |
| S7 | R5, R7 | AC10 |
| S8 | R6 | AC11 |
| S9 | R12 | AC19, AC20, AC33 |
| S10 | R13 | AC21 |
| S11 | R14 | AC22 |
| S12 | R15 | AC23 |
| S13 | R16 | AC24, AC25 |
| S14 | R17 | AC26, AC27, AC36 |
| S15 | R18 | AC28 |
| S16 | R19 | AC29, AC30 |

## Design

### D1. Modules

Rules live in `crates/core`; the web crate stays an adapter. The web client does not link core, so the server sends the computed situation as JSON. No new crate is needed.

| Where | Change |
|---|---|
| `crates/core/src/github.rs` | `--scopes workflow` in both logins; `push_refusal(stderr, method)` names a workflow refusal |
| `crates/core/src/changes.rs` (new) | `commit_all`, `commit_stage`, `dirty`, `push`, `summary`, `commits`, `patch` for an intent's branches |
| `crates/core/src/ship.rs` | `commit_one` uses `changes::commit_all` and `changes::push`; WIP commits get the same trailers |
| `crates/core/src/intent.rs` | `report` calls `commit_stage`; `gate_inner` and `agent_review` refuse changes made after the report; `close_via` records `unpushed`; `detail` adds `at`, `proof` and change counts |
| `crates/core/src/runner_loop.rs` | `try_start` pushes before a Deploy session |
| `crates/core/src/runner.rs` | new `BlockKind`s for push and commit failures |
| `crates/core/src/pr_status.rs` | `checked_at` field; `deploy_risks` gains the PR risks |
| `crates/core/src/situation.rs` (new) | `of(detail, prs)`, a pure function; `attach(detail)` runs it after `pr_status::attach` |
| `crates/core/src/proof.rs` (new) | lists and reads screenshots; reads `UI tested:` and criteria counts from a report |
| `crates/core/src/task.rs` | `DESCRIPTION_MAX`; `intent_rows` adds the `situation` without PR data |
| `crates/core/src/spawn.rs`, `assets/agents/`, `assets/templates/` | trailers, proof folder, "the hub already pushed" |
| `crates/web/src/monitor/http.rs` | one body cap, new routes, a binary response |
| `crates/web/src/app/intent_status.rs`, `stage_cards.rs`, `changes.rs` (new) | status panel, stage cards, commit tree |
| `crates/web/src/app/board.rs`, `format.rs`, `client.rs`, `extensions.rs` | page order, state texts, error messages, Markdown views |

### D2. GitHub permission and finishing

**Sign-in.** Append `"--scopes", "workflow"` to both argument lists. `gh` adds it to its default scopes.

**Push before Deploy.** In `Runner::try_start`, after `worktree::prepare` and only when the stage is `deploy`, call `changes::push` for each frozen repo whose branch has commits since its base:

- It runs `git push -u origin HEAD:refs/heads/aidlc/<id>` with the session's git env and `GIT_TERMINAL_PROMPT=0`, so it never waits for a password.
- It never forces. A non-fast-forward rejection does not block: the session starts and the releaser handles it, as today.
- Any other failure blocks the run. `Retry` runs `try_start` again, so it pushes again.
- The first push moves from the releaser to just before it. The human Deploy gate does not move, and nothing is merged. `RUNNER_RULES` and the releaser prompt say the branch is already pushed and to push again only after new commits.

This is why the page can name the cause. Today the push happens inside the agent session, and the hub sees only "session exited".

**Naming the refusal.** `push_refusal` searches all of stderr, not only its first line. The match is `refusing to allow` together with `workflow`, which covers the OAuth and token messages. The reason starts with a constant prefix, like the existing ones read by `BlockKind::classify`:

| `BlockKind` | When |
|---|---|
| `push_workflow_login` | workflow refusal, method A |
| `push_workflow_token` | workflow refusal, method B |
| `push_failed` | any other push failure; the reason holds the masked git message |
| `commit_failed` | the run is blocked, and the newest `report` or `commit-failed` history entry of the stage is a `commit-failed` at or after the run's `started_at`. An entry from an earlier session never explains a later block |

`ship::commit_push`, `open_pr` and `ship_close` use the same function, so the manual actions show the same text. All text goes through `util::mask_secrets`.

**Finishing without shipping.**

- `changes::summary` gives each repo `commits`, `uncommitted` and `unpushed`, without network. `intent::detail` adds them to each `repos` row.
- `unpushed` counts branch commits reachable from no `origin` branch (so commits already on `origin/<default>` count as shipped) and not from `repos[].pushed`. That new state field is the last commit known to be on the remote branch. The hub sets it after its own push and when Deploy is reported (from the tracking branch). It keeps the count right after a squash merge, when the remote branch is deleted and pruned.
- An intent from before this release has no `pushed`. When its PR is merged and the tracking branch is gone, the board counts it as shipped and records `pushed` before it calls the gate, so nobody is asked for a reason.
- `gate_inner`, approving `deploy`: when any repo has `unpushed > 0` and there is no note, refuse with 409 `not_pushed`. This covers board, CLI and `decide`.
- `deploy_risks` (core, and its mirror in `format.rs`) adds, only for repos with commits that are not on `origin/<default>`: `commits not pushed`; `pull request status unknown` when `pr_error` is set; else `no pull request` when there is none. The board already asks for a reason for any risk.
- `close_via` stores `closed.unpushed: [names]` when there are any and returns it. Close itself is never refused for this: abandoning work is a valid choice.
- `ship_close` treats a repo with a missing worktree as failed when its branch still has unpushed commits.
- The Close confirmation in `WipPanel` adds, when true: `No pull request exists for api, web. 3 commits are not pushed.` With `pr_error` it says `Pull request status unknown for api` instead. The task delete confirmation adds that open intents close without a pull request.

### D3. Text limits

`http::MAX_BODY` becomes 512 KiB for every route. `EXT_MAX_BODY` and `max_body(path)` are deleted, and `body_len` uses the constant.

| Form | Advertised limit | Worst JSON size |
|---|---|---|
| Task description | 65,536 bytes | 384 KiB (every byte a control character, 6 bytes each) |
| Answers | 8 answers of 2,000 characters and an 8,000 character note | 144 KiB |
| Extension content | 32 KiB | 192 KiB |
| Gate, reject, go-back and close reasons | 2,000 characters | 12 KiB |

- `task::DESCRIPTION_MAX = 65_536` bytes is checked in `task::new` and `task::update`, only when a description is given. A longer one already stored stays readable and other fields can still be edited. The error is 400: `the description is 70,112 bytes; the limit is 65,536 bytes (64 KiB)`.
- `task_err` returns that message with field `description`.
- `NewTask` and `EditTask` check the byte length before sending and show the same message. A byte counter shows from 75% of the limit.
- `ApiError`'s `Display` prefers the server's `message` when there is one. Today it shows only the code. A 413 reads `The text is too long for one request (limit 512 KiB).`
- `runner::answer` and the reason checks keep their character limits. They already match the forms; only the body cap was wrong.

### D4. Commits

**Commit on report.** `intent::report` calls `changes::commit_stage(root, st, stage)` for `build`, `test` and `deploy`, after the artifact headings pass and before any revision is computed. The order matters: `worktree::evidence` hashes an untracked file differently from a committed one, so a later commit would make the revision stale.

`commit_stage`, for each frozen repo whose worktree exists:

1. Refuse when a changed or untracked file is under `.dtech-aidlc/` or `target/`, and name the files. `worktree::evidence` leaves these paths out, so a reviewer would not see them in the revision. The agent removes them, adds them to `.gitignore`, or commits them itself on purpose. Skipping them silently would leave the worktree dirty and could lose work.
2. `changes::commit_all`: `git add -A`, then commit if something changed. The fallback identity from `ship::commit_one` moves here.
3. The subject is `<stage>: <title>` and the body has the trailers `Dtech-Aidlc-Intent: <id>` and `Dtech-Aidlc-Stage: <stage>`.
4. Repository hooks run (no `--no-verify`): the agent is present and can fix what a hook refuses. The person's WIP commit keeps `--no-verify`.
5. Refuse if the worktree is still not clean.
6. Refuse if a commit of this stage lacks the trailers. That is a non-merge commit on the branch, on no remote, with a committer date at or after the previous stage's approval. The message lists the commits and says: reword them, or run `git reset --soft <commit>` and report again. Commits from before this release and commits already pushed are left alone, so nothing forces a history rewrite on a remote.

A failure writes a `commit-failed` history entry with the reason and returns an error, so the status does not become `ready`.

**Changes after the report.** An approval never commits and never runs repository hooks. `gate_inner` and `agent_review`, approving Build, Test or Deploy of a hub intent, call `changes::dirty` first. If any worktree is not clean they refuse with 409 `changed_after_report` and change nothing. The message names each repo and up to 10 files, then the ways out:

- Report the stage again, which commits the changes and gives the reviewer a new revision.
- Reject the stage or go back.
- For Test and Deploy, Commit and push in Work in progress, when the person has looked at the changes and wants to keep them. For Build this makes the revision stale, so report again instead.

The check applies to every caller, including CLI `approve` and `decide`, which pass no revision. For Build of a hub intent, `gate_inner` also compares the reported `review_revision` with the current one when no revision is passed, so a commit made after the report is refused as `stale_revision`. Mode 1 keeps its current checks. The decision card shows the same warning before the person clicks, from the `uncommitted` count.

**WIP commits.** `ship::commit_push` adds the same trailers after the person's message. Otherwise it behaves as today, including which files it adds: it is a person's explicit action.

**Reading commits.** Two read-only routes, for valid ids in hub mode:

- `GET /api/intents/<id>/commits` returns `{"repos": [{name, branch, base, uncommitted, unpushed, error, truncated, commits: [{sha, subject, author, at, stage, merge, files: [{path, added, deleted}]}]}]}`, newest first, at most 200 per repo. `stage` comes from the trailer, else null.
- `GET /api/intents/<id>/commits/<repo>/<sha>` returns `{"files": [{path, patch, binary, truncated}]}`, at most 256 KiB in total.

Both read the base clone (`worktree::base`), which shares branches with the worktree, so they work after the worktree is gone. They use `git log --first-parent -m --no-renames` from the recorded `repos[].base`, so a merge of the default branch shows as one commit. A `sha` must be 40-hex and in that range, and `repo` must be frozen; anything else is 404. Output is text only and git runs with `--no-ext-diff --no-textconv`. One repo's error does not hide the others.

Known limit: after a rebase onto a newer default branch, the list also shows the new base commits, because the recorded base stays fixed.

**Changes panel.** A nested tree of native `<details>`. The patch of a commit loads when one of its files is first opened.

```text
Changes                                              2 repos · 5 commits
v api   aidlc/add-login   base 1a2b3c4                          3 commits
| v 9f8e7d6  test: Add login         [Test]    21 Dec 15:20    2 files
| | > tests/login.rs                                             +40 -0
| | v src/login.rs                                                +3 -1
| |     @@ -10,3 +10,5 @@
| |     -    todo!()
| |     +    check(password)
| > 5c4d3e2  build: Add login        [Build]   21 Dec 14:02    6 files
v web   aidlc/add-login   base 7d6e5f4                          2 commits
  ! 1 uncommitted file
```

Empty states: `No commits yet: Build starts them.` and `This intent has no repos.`

### D5. Situations

`situation::of(detail, prs)` returns the first match in the order of this table as `{kind, stage}`.

- **With PR data.** `intent::detail` leaves `pr`, `ci` and `pr_error` null, and `pr_status::attach` fills them later. So `detail` does not compute the situation. `situation::attach` does, always after `pr_status::attach`: in `http::detail_with_ci` (used by the intent GET and by the CI reload route) and in the CLI status that reads PRs.
- **Without PR data.** `task::intent_rows` has no PR read. It passes `prs = NotRead`, and then missing PR data never means "no PR". `ci_failed` and `ci_pending` come from the runner's stored reason, `closed_no_pr` only from `closed.unpushed`, and rows 3, 4, 22 and 23 are not used. The runner refreshes that reason about once a minute, so a board row can lag behind the intent page.
- **Unknown is not absent.** "Without a PR" in rows 1, 4 and 23 means GitHub was read, `pr_error` is null, `pr` is null, and the repo has commits that are not on `origin/<default>`. With `pr_error`, a finished or closed page adds `Pull request status unknown for api`, and a ready Deploy is row 22.

`format.rs` maps each kind to its text, badge and action; an unknown kind shows the raw stage and status.

"Board label" is shown on the Needs-you card, the board's task card and the task page's intent row. "Page status" and "Primary action" are shown in the status panel of the intent page.

| # | `kind` | When | Board label | Page status: what happened | Primary action |
|---|---|---|---|---|---|
| 1 | `closed_no_pr` | closed, and a repo without a merged PR has `closed.unpushed` work or commits without a PR | closed · not shipped | Closed without shipping api: no pull request (or: commits not pushed). Reason: ... | Open Changes |
| 2 | `closed` | closed | closed | Closed at Test by a person. Reason: ... | Open last report |
| 3 | `ci_failed_after_merge` | a merged PR has failing CI, and the stage is deploy and ready, maintain, or done, with no block, question or pause | CI failed after merge | Merged while CI fails: api #12. The default branch may be broken. | Start follow-up intent |
| 4 | `finished_no_pr` | done, a repo has commits but no PR | done · no PR | Finished, but api has no pull request. | Open Changes |
| 5 | `finished` | done | done | All stages are complete. | Open last report |
| 6 | `extensions_invalid` | `extension_error` is set | blocked · extensions | The extension files conflict, so no stage can start. | Open Extensions |
| 7 | `running` | runner `running` | running | Build has been running for 12 min. Nothing for you to do. | Show live log |
| 8 | `waiting_answers` | runner `needs_input` or `blocked` with pending questions | needs answers | The Build session needs your answers. | Send answers and continue |
| 9 | `push_refused_workflow` | blocked, `push_workflow_login` or `push_workflow_token` | push refused | GitHub refused the push of api: the login (or saved token) has no `workflow` permission. Steps from R3. | Retry push |
| 10 | `push_failed` | blocked, `push_failed` | push failed | The push of api failed: ... No PR was opened. | Retry push |
| 11 | `commit_failed` | blocked, `commit_failed` | commit failed | Build is not complete: its changes could not be committed. Reason: ... | Retry |
| 12 | `repos_change` | blocked, `repos_change` | needs go back | Build needs other repos than Design chose. | Go back to Design |
| 13 | `timed_out` | blocked, `stage_timeout` | blocked · timeout | Build ran past the 30 min limit and was stopped. | Retry |
| 14 | `interrupted` | blocked, `stopped` or `restarted` | blocked · stopped | The hub stopped while Build was running. | Retry |
| 15 | `session_ended` | blocked, `session_exit` | blocked | The Build session ended without a report or a question. | Retry |
| 16 | `blocked` | blocked, any other reason | blocked | The runner's reason in full | Retry |
| 17 | `paused` | runner `paused` | paused | Paused by a person at 14:02. | Resume |
| 18 | `sent_back` | stage pending with a `back` or `reject` newer than its last report; runner `queued` or none | sent back | Sent back to Build by a person (or by the hub after failed CI): the note. Waiting for a free slot. | Show note; Run when not managed |
| 19 | `queued` | runner `queued` | queued | Build waits for a free slot. | Show live log |
| 20 | `ci_failed` | deploy ready, CI fails, PR not merged | CI failed | CI failed on api #12: `test (ubuntu)`. | Back to Build with the CI failure |
| 21 | `ci_pending` | deploy ready, CI runs | CI running | Waiting for CI: `test (macos)`. Checked at 14:02. | Reload CI |
| 22 | `ci_unknown` | deploy ready, `pr_error` on a repo with commits | CI unknown | GitHub could not be read: ... Checked at 14:02. | Reload CI |
| 23 | `no_pr` | deploy ready, a repo has commits but no PR | no PR | Deploy is ready, but api has no pull request. | Open draft PR |
| 24 | `decide_in_terminal` | ready, runner waits, the policy is `delegated` and the board may not decide | needs you | Deploy waits for a decision that this hub allows only in a terminal. | Copy command |
| 25 | `waiting_approval` | stage ready and a person may decide | needs approval | Test is ready for your decision. CI result when there is one. | Approve |
| 26 | `in_review` | stage ready, none of the above | in review | The loop's reviewer checks Test. | Open report |
| 27 | `not_started` | not managed, stage pending | not started | Plan has not started. | Run |

- **Go-back cases.** For rows 10 to 16, `Go back to an earlier stage` is the first secondary action, and it is primary in row 12. The server's "pause first" rule while a session runs stays.
- **After the hub's automatic return.** With `ci_auto_back`, a CI failure becomes row 18 with the CI note. When the limit is used up it stays at row 20.
- **Merged PR.** Row 20's return to Build is not offered once the PR is merged, because the branch is finished; row 3 offers the follow-up. `FollowUpPanel` therefore also works at Deploy. When no task exists it shows the existing command.
- **Primary action in place.** In rows 8 and 25 the existing `AskPanel` and `GatePanel` are the body of the status panel, so the primary button is the panel's own.
- **CI reload.** `POST /api/intents/<id>/ci` with `{}` drops the cached read (`pr_status::forget`), reads GitHub again, computes the situation again and returns the intent. The button is disabled while it runs; each repo has the existing 10 s limit. Every `pr_status` row carries `checked_at`, stored with the cached value.

### D6. Intent page

Order at every width: header, status panel, stage cards with the open report, Changes, then Runner beside Affected repos and Work in progress, then Answers and Audit. From 1100 px the operations band has two columns, as today. The old `Stepper`, `BlockedCallout` and artifact tabs are replaced, so no fact is shown in two panels.

Blocked, 1440 px:

```text
t-0012 / add-login                                    [Stages|Telemetry]
Add login          Task t-0012 · Repos api, web
+----------------------------------------------------------------------+
| x  Push refused · Deploy                              14:02          |
| GitHub refused the push of api: the login has no `workflow`          |
| permission. The intent is still open and nothing was lost.           |
|  1. Sign in again: Settings, GitHub  (or gh auth refresh ...)        |
|  2. Press Retry push.                                                |
| [Retry push]  [Go back...]  [Reply to the session...]  [Pause]       |
| > Technical detail (git message, log file, retries)                  |
+----------------------------------------------------------------------+
[Plan ok][Design ok][Build ok][Test ok][Deploy blocked][Maintain -]
```

CI failed:

```text
+----------------------------------------------------------------------+
| x  CI failed · Deploy                       Checked 14:02 [Reload CI]|
| CI failed on api #12: test (ubuntu), lint                            |
| [Back to Build with the CI failure]  [Approve anyway...]  [Reject...]|
| > Decide: reason, back to, bound revision 3f2a91c                    |
+----------------------------------------------------------------------+
```

Stage cards. The open card is the selected tab, and its report shows below:

```text
+----------------+ +----------------+ +================+
| Build       ok | | Test        ok | | Deploy  ready  |
| 21 Dec 14:02   | | 21 Dec 15:20   | | 21 Dec 15:41   |
| 4 commits      | | 18 pass 0 fail | | PR #12 · CI ok |
| 2 screenshots  | | 3 screenshots  | | ready          |
+----------------+ +----------------+ +================+
review.md   rev 3f2a91c                 [Preview|Source] [Copy]
(report, then screenshots)
```

390 px: the same blocks in one column. The status panel is first, its primary button is full width, and the cards are a two-column grid.

```text
Add login
+--------------------------+
| x  Blocked · Build       |
| The session ended        |
| without a report.        |
| [        Retry         ] |
| [Go back...] [Reply...]  |
+--------------------------+
[Plan ok]    [Design ok]
[Build x]    [Test -]
```

**Accessibility.** The status uses text as well as colour. The cards reuse the tab pattern and `next_tab` keys (arrows, Home, End). A pending stage has a disabled card that says `Not started`. The panel only scrolls itself into view for questions and decisions, as today, not for a block.

**2.32.0 actions and where they are now:**

| Action | Place |
|---|---|
| Approve, Approve anyway, Reject, Go back from the decision card, keys `A` and `R` | status panel (`GatePanel`) |
| Answer questions, reply to a blocked session | status panel (`AskPanel`); reply is folded when blocked |
| Go back without a decision card | status panel, whenever an earlier stage exists |
| Retry, Run, Pause, Resume | status panel; Pause also in Runner |
| Load the CI failure into the reason | status panel |
| Start follow-up intent | status panel; when another status is on top, it stays in the operations band |
| Model for next run, live log, follow, copy log | Runner |
| Commit and push, Open draft PR, Ship WIP and close, Close | Work in progress |
| Copy an artifact, open the extension brief | open report |
| PR, CI and check links | Affected repos |
| Past answers, Audit, Telemetry | unchanged |

### D7. Proof

- **Folder:** `<hub>/.dtech-aidlc/intents/<id>/proof/<stage>/`. It is outside the worktree, so it survives a restart and worktree removal. The intent folder can be tracked in the hub's own git repository, so the hub creates `proof/.gitignore` with `*` before any screenshot is written; screenshots then stay out of git unless a person adds them by force. The stage brief carries the folder as `proof_dir`, and the builder and tester prompts tell the agent to save UI screenshots there.
- **What counts:** regular files (no symlinks) with a name of ASCII letters, digits, `.`, `_` and `-`, whose content starts as PNG, JPEG or WebP, at most 5 MiB each and 20 per stage. SVG is refused because it can carry script. Other files are counted as "not shown". Screenshots older than the last return or rejection that reset the stage are not shown, so an old run is not proof of a new one.
- **Route:** `GET /api/intents/<id>/proof/<stage>/<name>` with the detected image type, `X-Content-Type-Options: nosniff` and the same token check. An `<img>` cannot send the token, so the page fetches the bytes and shows a Blob URL, which the page's `img-src blob:` policy already allows. A failed load shows its text, not a broken image.
- **UI declaration:** the `plan.md` and `test-report.md` templates gain a line `UI tested: yes` or `UI tested: no`. `yes` without a screenshot shows `UI was tested, but no screenshot was saved`. A missing line shows nothing about UI, so older reports stay valid.
- **Other proof per stage:** Plan and Design, the artifact and its revision; Design also its repos; Build, commits and changed files from the trailers; Test, pass, fail and not-checked counts from its criteria list, else `Report available`; Deploy, release decision, PRs and CI; Maintain, its report.
- **Times:** `detail` adds `at` per stage: the approval or skip time, else the last report time.

### D8. Markdown

`AskPanel` ("Answers given so far"), `ExtBadges` (resolved brief) and `layer_text` in `extensions.rs` use the existing `ViewToggle` and `DocBody`. The new report panel uses them too. No new parser.

The hub on the requester's machine predates the switch. The changelog says a hub must be updated and restarted to show it; `#app-version` in the sidebar shows which version runs.

### D9. Release and documentation

- Build does **not** bump the version. The repo does it in a separate `Release x.y.z` commit, which belongs to Deploy. Build adds its entries under `## Unreleased` in `CHANGELOG.md`.
- P1 and P3 are the first commits, each complete with tests and changelog, so 2.32.1 can be cut from them. The whole change is 2.33.0.
- Build updates `docs/brd/app-hubs/` 03 to 08, 10 and 11, `docs/cli-runbook.md` (sign-in scope, token permissions) and `parity::ROWS` for the new routes.

## Diagrams

Modules:

```mermaid
flowchart LR
  subgraph web["crates/web"]
    page["intent_status, stage_cards, changes views"]
    http["monitor http.rs"]
  end
  subgraph core["crates/core"]
    situation["situation.rs"]
    intent["intent.rs"]
    changes["changes.rs"]
    proof["proof.rs"]
    ship["ship.rs"]
    loop_mod["runner_loop.rs"]
    github["github.rs"]
    prs["pr_status.rs"]
  end
  page -->|"JSON and image bytes"| http
  http --> intent
  http --> situation
  http --> changes
  http --> proof
  http --> prs
  http --> ship
  intent --> changes
  intent --> proof
  ship --> changes
  loop_mod --> changes
  changes --> github
```

Deploy with a refused push:

```mermaid
sequenceDiagram
  participant P as Person
  participant H as Hub page
  participant R as runner_loop
  participant C as changes
  participant G as GitHub
  R->>C: push each repo with commits
  C->>G: git push aidlc branch
  G-->>C: refused, no workflow permission
  C-->>R: reason with the push_workflow prefix
  R->>R: block at Deploy, intent stays open
  H-->>P: Push refused, with the fix steps
  P->>G: sign in again or edit the token
  P->>H: Retry push
  H->>R: queue the same intent
  R->>C: push again
  C->>G: git push aidlc branch
  G-->>C: accepted
  R->>R: start the Deploy session
```

Reporting a stage:

```mermaid
flowchart TD
  report["report build, test or deploy"] --> headings{"headings complete"}
  headings -->|"no"| refused["error, stage not ready"]
  headings -->|"yes"| trees{"worktrees exist"}
  trees -->|"no"| ready["revision computed, stage ready"]
  trees -->|"yes"| commit["commit_stage: commit leftovers with trailers"]
  commit --> clean{"clean and commits named"}
  clean -->|"yes"| ready
  clean -->|"no"| failed["commit-failed in history"]
  failed --> refused
```

Main path of an intent:

```mermaid
stateDiagram-v2
  [*] --> queued
  queued --> running
  running --> waiting_answers
  waiting_answers --> queued
  running --> blocked
  blocked --> queued : Retry
  blocked --> sent_back : Go back
  running --> waiting_approval
  waiting_approval --> queued : Approve
  waiting_approval --> ci_pending : Deploy with CI
  ci_pending --> waiting_approval : pass
  ci_pending --> ci_failed : fail
  ci_failed --> sent_back : Back to Build
  sent_back --> running
  waiting_approval --> finished : Maintain approved
  finished --> ci_failed_after_merge : merged CI fails
  finished --> [*]
```

## Acceptance criteria

All automated tests run offline, with the existing fake `gh`, fake `claude`, temporary hubs and bare git remotes. "Browser check" means a hub built from this change, on a separate port with a temporary `DTECH_AIDLC_HOME` and hub, driven by `crates/web/browser-check`, with screenshots saved in this intent's folder.

**P1**

- **AC1.** Given the fake `gh`, when `login_interactive` and `login_device` run, then each logged command line contains `--scopes workflow`.
- **AC2.** Given a hub intent at Deploy, method A, and a bare remote whose `pre-receive` hook prints GitHub's OAuth workflow refusal, when the runner ticks, then no session starts, the run is `blocked` with kind `push_workflow_login`, and the intent is still at Deploy.
- **AC3.** Given the state of AC2, when the hook is removed and Retry is used, then the branch is on the remote and a Deploy session starts for the same intent id.
- **AC4.** Given method B and the token form of the refusal, then the kind is `push_workflow_token`, and no stored reason, log or response contains the token.
- **AC5.** Given rendered pages for both kinds, then each names the `workflow` permission. The login page shows the sign-in step and the token page shows `Workflows: Read and write`; neither shows the other's step.
- **AC6.** Given a ready Deploy with unpushed commits, when it is approved without a note from the board, CLI or `decide`, then it is refused and the stage stays ready. Given pushed commits but no PR, or an unreadable PR state, the board refuses without a reason.
- **AC7.** Given `ship` with a failing push, and separately a failing `gh pr create`, then the intent is not closed and the result names the repo.
- **AC8.** Given an intent with commits and no PR, then the Close confirmation names the repos without a PR; after closing, `closed.unpushed` lists the unpushed repos and the page status is `closed_no_pr`.

- **AC34.** Given a pushed branch whose PR was merged, by merge commit and by squash, when the remote branch is deleted and pruned, then `unpushed` is 0, Deploy approval asks for no reason about unpushed commits, and closing records nothing unpushed. The same holds on the board for an intent without the `pushed` field. A commit made after the merge still counts as unpushed.

**P3**

- **AC9.** Given a description of exactly 65,536 bytes of accented Vietnamese text with quotes and line breaks, when it is created and then edited over HTTP, then both succeed and a read returns identical bytes.
- **AC10.** Given 65,537 bytes, when it is sent over HTTP or the CLI, then it is refused with a message containing `65,536 bytes`. In the browser check the form stays open, shows the limit and keeps the text.
- **AC11.** Given the maximum advertised length in Vietnamese characters, when sent to the answer (all questions and note), gate, go-back, close and extension routes, then none returns 413. A body over 512 KiB returns 413 `body_too_large`.

**P2**

- **AC12.** Given a hub intent with changed and untracked files in two worktrees, when Build, Test and Deploy are each reported, then `git status --porcelain` is empty in both and the new commits carry both trailers with the right id and stage. Reporting again without changes adds no commit.
- **AC13.** Given a repo whose `pre-commit` hook fails, when Build is reported, then the command fails with the hook's message, Build is not `ready`, and the history has `commit-failed`. When that run blocks, the page status is `commit_failed` with the reason. Given a `commit-failed` entry older than the run's `started_at`, a later block has its own kind.
- **AC14.** Given a local commit made in this stage without trailers, then the report is refused and names it. Given such a commit made before the stage opened, or already on the remote, then the report succeeds.
- **AC15.** Given Mode 1, or a hub intent with no frozen repos, when a stage is reported, then no git commit is made. Given a file changed after the report of Build, Test or Deploy, when that stage is approved from the board, CLI, `decide` or agent review, then it is refused with `changed_after_report`, naming the repo and file; no commit is made, no hook runs and the stage stays ready. Given a commit made after the Build report, CLI `approve` and `decide` refuse it as `stale_revision`.
- **AC35.** Given an untracked file under `target/` or `.dtech-aidlc/` that is not ignored, when a stage is reported, then the report is refused, names the file and commits nothing. When the file is removed or ignored, the report succeeds.
- **AC16.** Given two commits with different files, when `GET .../commits` is read, then both are returned with the right message, time, stage and files, grouped by repo. The result is the same after the worktree is removed.
- **AC17.** Given a commit in the intent, its patch route returns the changed lines. A `sha` outside the intent, a malformed `sha` and an unknown repo each return 404.
- **AC18.** Browser check: opening repo, commit and file shows the diff, by mouse and by keyboard. Screenshot saved.

**P4a**

- **AC19.** A table test in `situation.rs` has at least one case per row of the D5 table and checks the order where two rows match, for example blocked with a merged failing PR, and questions with a paused run.
- **AC20.** For each of the 27 kinds, a render test finds exactly one status panel, the status text and exactly one primary button in it, with the D5 label. Board and task page rows show the board label.
- **AC21.** Browser check for `session_ended`, `push_refused_workflow` and `ci_failed`: at 1440 x 900 the status and primary button are inside the viewport without scrolling; at 390 px the status panel comes before every other panel. Screenshots of each at both sizes.
- **AC22.** Given a cached CI result, when Reload CI is used and the fake `gh` now answers differently, then the response has the new result, a newer `checked_at` and the matching `situation.kind`, and the page shows them.
- **AC23.** For each row of the D6 action table, a render test finds the control in a state where 2.32.0 offered it. The existing go-back tests, including go back without a decision card, still pass.

- **AC33.** HTTP test with a ready Deploy that has pushed commits. When the fake `gh` reports a PR with failed CI, `GET /api/intents/<id>` returns `situation.kind` `ci_failed`; with a passing PR it returns `waiting_approval`, not `no_pr`; when `gh` fails it returns `ci_unknown`; with no PR it returns `no_pr`. A finished or closed intent with `pr_error` and nothing unpushed is not `finished_no_pr` or `closed_no_pr`. A board row, which has no PR data, never reports `no_pr`.

**P4b**

- **AC24.** Given an intent with approved, skipped, ready and pending stages, then six cards show the right result, time and proof, and a pending card is disabled.
- **AC25.** Browser check: a click, and arrow keys, on a card open that stage's report. Screenshot saved.
- **AC26.** Given a PNG in `proof/test/`, when the Test card is opened, then the image shows. It still shows after the hub restarts and the worktree is removed.
- **AC27.** The proof route refuses an SVG, a text file named `.png`, a symlink, a name with `..`, a file over 5 MiB and a request without the token.
- **AC36.** Given a hub folder that is a git repository, when a screenshot is saved in `proof/test/`, then `git status --porcelain --untracked-files=all` in the hub does not list it.
- **AC28.** Without screenshots no `<img>` is rendered and the other proof shows. `UI tested: yes` with none shows the missing-screenshot text. Screenshots from before a return to that stage are not shown.

**P4c**

- **AC29.** Render tests cover the task description, all six stage reports, past answers, the resolved brief, and the Standard and Repo extension layers. Each opens in Preview, has the switch, and shows the raw text in Source.
- **AC30.** Browser check: the switch works both ways in a stage report and in past answers. Screenshots saved.

**Whole change**

- **AC31.** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` and `cargo leptos build --release` succeed.
- **AC32.** `Cargo.toml` still says 2.32.0, and `CHANGELOG.md` has the changes under `## Unreleased`.

## Risks

| Risk | Level | Handling |
|---|---|---|
| Sign-in asks for more GitHub power: `workflow` allows changing CI files, which can reach repository secrets | **critical**, human review | Requested and accepted in the intent. Only new sign-ins get it; the changelog says so |
| The hub pushes before the releaser reviews, so branch CI may start slightly earlier | human review | Only at Deploy, after Test is approved; never forced, never merged |
| `git add -A` can commit a secret or a large file that is not ignored | **critical**, human review | Files under `.dtech-aidlc/` and `target/` are refused and named. Hooks run for stage commits, and commits stay local until Deploy, where the review sees them |
| Screenshots can show personal data or keys | **regulated**, human review | The intent folder may be tracked in the hub's git, so `proof/` is git-ignored by default (D7). A backup or copy of the hub folder still contains them. Served only with the token; the prompt asks for test data |
| Commits, diffs and screenshots are untrusted input | **critical** | Text nodes only, image content checks, no SVG, fixed git arguments, `sha` and repo checked against the intent |
| A larger body cap lets a local client send 512 KiB before the token check | low | The server listens on 127.0.0.1; the 5 s deadline and Origin check stay |
| A repo hook that hangs delays the report | low | `stage_timeout` ends the session and the page shows `timed_out` |
| GitHub changes its refusal text | medium | It falls back to `push_failed`, which shows GitHub's own message and Retry |
| Git uses a stored credential other than `gh`, so signing in again does not help | medium | The `gh auth setup-git` hint in R3 |
| A large page rewrite loses an action | medium | The D6 inventory with AC23 |
| Compatibility | low | API and state changes only add fields; older intents without `at`, trailers or proof still render. No migration |
| The fix is not seen because an old hub keeps running | medium | The requester must update and restart; Build does not touch running hubs |

Not checked: the two stopped intents themselves, and real GitHub refusals. Tests use GitHub's known message text with a fake remote.

## Skills applied

- **rust-engineering:** rules in `core`, thin web adapter, no new crate, the fmt, clippy and test gate.
- **clean-architecture:** one situation rule shared by the board and the page; HTTP and CLI call the same functions.
- **clean-code:** duplicate CI, block and artifact panels are replaced rather than added to; states are an enum.
- **clean-test:** offline fakes, behaviour tests, a failing test first for P1 and P3.

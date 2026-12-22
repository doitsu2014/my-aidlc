# Intent: Hub intent overhaul: gh workflow scope, commit tree per intent, larger task body, clearer intent states, stage proof and Markdown preview

## Problem

Intents run in App Hub cannot always be finished, and the intent page makes it hard to see what happened and what to do next. The requester reported four points. "Checked" means confirmed in the 2.32.0 source or on this machine.

**P1. Intents cannot close, or close without a PR.** Requester's finding: "Cả hai intent đều dừng ở Deploy vì token GitHub của runner thiếu scope workflow."
- Checked: both `gh auth login` calls in `crates/core/src/github.rs` request no extra scope, and nothing in the hub mentions the `workflow` scope.
- Not checked: the two stopped intents themselves.
- Logins made before a fix still lack the scope.
- Proposed by requester, and accepted: add `--scopes workflow` to both login calls, update the allowed list and tests, then release a patch.
- Checked: the allowed list holds only command pairs, and `auth login` is already in it. The flag alone needs no change there.

**P2. An intent's changes cannot be previewed.** "Một intent làm việc là 1 worktree nên tôi muốn preview được changed trong intent theo dạng cây của các commits, và bảo đảm mỗi stage làm xong phải commit lên trước."
- Checked: the hub commits a worktree only through the manual work-in-progress action. The Build agent is told to commit; the hub does not enforce it.

**P3. A long task body is refused.** "Task body không thể nhập nhiều vào được, bị limit 409."
- Checked: the hub server refuses any request body over 4096 bytes, except on extension routes (64 KiB). The refusal is HTTP 413 `body_too_large`, not 409, so "409" is probably a misreading of 4096 or 413.
- The limit counts bytes, so accented Vietnamese text reaches it sooner. The form shows no limit.
- Other forms have the same fault: the answer note allows 8000 characters, but the server refuses it above 4096 bytes.

**P4. The intent page is confusing.**
- **a. States.** Cases such as an error that needs go back, or a reload after failed CI, are "có bắt được trên màn hình nhưng mà rối lắm". Checked: blocked, questions, decision, go back, runner, CI follow-up and work-in-progress are separate panels that can show together.
- **b. Proof.** A finished stage shows no proof of completion. The requester wants screenshots kept when UI was built and tested, and wants to click a stage card to read its report. Checked: the hub has no screenshot storage or display.
- **c. Markdown.** Files still appear as raw Markdown with no switch. Checked: a Preview/Source switch, Preview by default, has existed since 2.31.0 (21 Dec) for the task description and stage artifacts. The hub running on this machine started on 18 Dec, and the installed binary (19 Dec) does not contain the switch. An old binary is the likely cause.

## Who

- **Affected:** people who run and review intents in App Hub, and the runner that works for them.
- **Asked and decides:** Duc Tran Huu (ductranhuu), at each human gate.

## Outcome

- An intent whose change touches GitHub workflow files can be pushed, get its PR and close. An existing login that lacks permission has a clear way forward.
- A reviewer can see what each intent changed, commit by commit, and no finished stage leaves work uncommitted.
- A long task description can be saved.
- For any state an intent is in, the page says what happened and what to do next.
- Each finished stage can be opened to see its report and proof, with Markdown rendered.

## Signals of success

**GitHub permission (P1)**
- **S1.** Every GitHub sign-in started from the hub or the CLI asks for the `workflow` scope. A test checks the arguments of both login paths.
- **S2.** With an existing login that lacks the scope, a refused push leaves the intent open. The page names the missing `workflow` permission and gives the step that fixes it. After that step, a retry continues the same intent. Tested with a fake `gh` and git remote.
- **S3.** A failed push or PR creation never closes an intent as if it had shipped. If the user closes an intent that has changes but no PR, the page says there is no PR before they confirm.

**Commits (P2)**
- **S4.** The intent page shows the intent's commits since its base as a tree, grouped by repo. Each commit shows its short id, message, time and changed files, and opening a file shows its diff. A test with two commits finds both, with the right files.
- **S5.** When Build, Test or Deploy is reported complete in a hub intent, every worktree of that intent is clean and the stage's changes are in a commit that names the intent and stage. If the commit fails, the stage is not shown as complete and the reason is shown. A stage that changed nothing makes no empty commit.

**Text limits (P3)**
- **S6.** A task description of 64 KiB of UTF-8 Vietnamese text can be created and edited, and reads back unchanged.
- **S7.** Text over the limit is refused with a message that names the limit, and the typed text stays in the form.
- **S8.** Every other hub form accepts text up to the length it advertises, including accented Vietnamese.

**Intent states (P4a)**
- **S9.** The spec lists every state an intent can be in, including: running, waiting for approval, waiting for answers, blocked by an error, sent back, CI pending, CI failed before merge, CI failed after merge, push refused, finished and closed. For each, the page shows one main status with what happened, and one primary next action. A render test covers each state.
- **S10.** In the blocked and CI-failed states, the status and its action (retry, go back or reload CI) are visible without scrolling at 1440 x 900, and come before all other panels at 390 px wide. Screenshots confirm both.
- **S11.** CI results can be reloaded from the page, and the time of the last check is shown.
- **S12.** Every action available on the 2.32.0 intent page is still available, including go back without a decision card.

**Proof of completion (P4b)**
- **S13.** Each completed stage has a card showing its result, completion time and proof. Clicking it, or using the keyboard, opens that stage's report.
- **S14.** When a stage tested UI, its screenshots are saved with the intent and shown with that stage. They are still there after the hub restarts and after the worktree is removed.
- **S15.** A stage without screenshots shows its other proof, such as test results, and does not show an empty or broken image. A UI stage that should have screenshots but has none says so.

**Markdown (P4c)**
- **S16.** Every Markdown file viewed in the hub opens in Preview and has a visible switch to raw Markdown and back. This covers the task description, all stage artifacts and the new stage reports. Tests cover each view, and a browser check of a hub built from this change confirms it.

## Out of scope

- Publishing the patch release, which belongs to Deploy. The spec decides whether Build prepares the version bump.
- Stopping, restarting or upgrading any running hub or installed binary. The requester must update and restart their hub to see any of this, including the existing Markdown switch.
- Real GitHub sign-ins during the work, and repairing the two stopped intents by hand.
- Redesigning board pages other than those needed to show an intent and its stages.
- Editing, reverting or reordering commits from the page.
- Preview inside text editors. The request is about viewing files.

**Open questions, with the default used unless the requester says otherwise**
- **Q1.** Which stages must commit? Default: Build, Test and Deploy. In a hub, worktrees exist only after Design is approved, so Plan and Design have none to commit. Their reports stay in the hub.
- **Q2.** Does "commit" include pushing after each stage? Default: no, a local commit is enough. Pushing stays with Deploy and the existing manual action.
- **Q3.** Is 64 KiB enough for a task description? Default: yes, it is 16 times today's limit and matches the extension routes.
- **Q4.** Is the hub the requester uses the one on this machine? If it already runs 2.31.0 or later, P4c has another cause, and a screenshot of the page is needed.
- **Q5.** Do the stopped intents use a `gh` login or a saved access token? A saved token cannot be fixed by signing in again, so S2 must cover both.

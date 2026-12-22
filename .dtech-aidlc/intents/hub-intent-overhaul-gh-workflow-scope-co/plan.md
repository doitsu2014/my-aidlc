# Plan: Hub intent overhaul: gh workflow scope, commit tree per intent, larger task body, clearer intent states, stage proof and Markdown preview

From: approved `intent.md` and `spec.md` (Design approved 2026-12-22, revision `fnv1a64:70ea0f4d3f82016a:44210`). Code read at 2.32.0, commit `3d819b7`.

Read this plan with `spec.md` open. "D5 row 9" and "AC12" point to it. The spec has the exact texts; this plan says where they go, in what order, and what proves them.

## Steps

**Layers.** `crates/core` holds rules and git/gh calls. `crates/cli` and `crates/web/src/monitor` are thin adapters. `crates/web/src/app` is the Leptos UI, which cannot link core, so it only reads JSON.

**For every step**

- Bug fixes (S1, S2, S3, S5, S6) start with the failing test. Test names follow `<unit>_<condition>_<expected>`.
- Run the named test, then `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`, then make one commit: `hub-intent-overhaul-gh-workflow-scope-co S<n>: <what>`.
- Do not change the version. Do not stop, restart or replace the installed `dtech-aidlc*` programs. Do not run a real `gh auth login`.

**Order and parallel work**

| Track | Steps | Can run beside |
|---|---|---|
| P1 | S1, S2, S3, S4 (in order) | P3, in its own worktree |
| P3 | S5 | P1, in its own worktree |
| P2 | S6, S7, S8, S9 (in order, after P1) | - |
| P4 | S10, S11 (after P2) | S12 server part and S14, in their own worktrees |
| P4 | S13 (after S11 and S12), then S15 | - |

P1 and P3 both edit `http.rs` and `CHANGELOG.md`, in different places; merge P1 first. A 2.32.1 patch can be cut after S5. `board.rs` is the merge hotspot, so S9, S11 and S13 never run in parallel.

### P1. GitHub permission

**S1. Ask for the `workflow` scope at sign-in** (core) — AC1

- `github.rs`: add `"--scopes", "workflow"` at the end of the argument arrays in `login_interactive` and `login_device`. `ALLOWED` holds command pairs, so it does not change.
- Test: extend `login_device_parses_code` and add `login_interactive_asks_for_workflow_scope`; both read the fake `gh.log`. They prove that each sign-in requests the scope.

**S2. The hub pushes before Deploy and names a refused push** (core, web text) — AC2, AC3, AC4, AC5

- New `changes.rs`, with only what P1 needs: `push(wt, branch, env)`, moved out of `ship::commit_one`. It runs `git push -u origin HEAD:refs/heads/aidlc/<id>`, never forces, sets `GIT_TERMINAL_PROMPT=0`, and returns all of stderr. The `ship::git` helper returns only the first stderr line, which is why the cause is lost today.
- `github::push_refusal(stderr, method)`: a match needs both `refusing to allow` and `workflow`. Method A gives the `push_workflow_login` prefix, method B `push_workflow_token`, anything else `push_failed`. Prefixes are constants beside the existing ones in `runner.rs`; `BlockKind::classify` and `as_str` learn them. Mask the text with `util::mask_secrets` before it is stored.
- `runner_loop.rs::try_start`: after `worktree::prepare` and `intent::record_bases`, only for stage `deploy`, push each frozen repo that has commits since its base. A non-fast-forward rejection does not block. Any other failure returns `Err(reason)`, and the existing `start` path blocks the run. Retry already runs `try_start` again.
- `ship::commit_push`, `open_pr` and `ship_close` report push errors through `push_refusal`.
- `spawn::RUNNER_RULES`, `assets/agents/dtech-aidlc-releaser.md` and `assets/commands/dtech-aidlc-deploy.md`: the hub has already pushed the branch; push again only after new commits.
- `format.rs::block_notice`: text for the three kinds, with the R3 steps for the active method only. S11 reuses these texts.
- Tests:
  - `tests/runner.rs`: `deploy_push_refused_for_workflow_blocks_then_retry_continues` uses `flow_fixture` with a `pre-receive` hook that prints GitHub's OAuth text. It proves that no session starts, the kind and stage are right, and that after the hook is removed Retry pushes and starts Deploy for the same id. `deploy_push_refused_under_token_leaks_nothing` proves the token kind and searches state, logs and responses for the token.
  - `github.rs`: `push_refusal_*` for OAuth, token, other and multi-line text.
  - `board.rs`: a render test per kind proves each page shows its own step and not the other's.

**S3. Finishing without shipping is visible and needs a reason** (core, CLI through core, web) — AC6, AC7, AC8, AC34

- `changes::summary(root, st)`, local git only, read from the base clone so it works without a worktree. Per repo:
  - `commits`: since the recorded base.
  - `uncommitted`: 0 without a worktree.
  - `unpushed`: `git rev-list --count <branch> --not --remotes=origin [<pushed>]`. Use `pushed` only when it is 40-hex and `git cat-file -e` finds it.
  - `ahead`: commits not on `origin/<default>`. This is an extra field; the spec's "has commits that are not on `origin/<default>`" needs it.
- `intent::detail` adds these to each `repos` row, and exposes `closed` (with `unpushed`).
- `repos[].pushed` is the commit known to be on the remote. **Every** hub push sets it: the runner's (S2) and `ship::commit_push`, which `open_pr` and `ship_close` go through. A Deploy report sets it from `refs/remotes/origin/aidlc/<id>` when that ref exists. `intent::freeze_repos` rebuilds the rows; carry `pushed` over for a repo that stays.
- `gate_inner`, approving `deploy` without a note while any `unpushed > 0`: 409 `not_pushed`. Board, CLI and `decide` all pass here.
- `pr_status.rs`: ask `gh pr list` for `headRefOid` too and expose it as `pr.head`. `deploy_risks` adds, for repos with `ahead > 0`, `commits not pushed`, then `pull request status unknown` or `no pull request`. Mirror it in `format.rs`.
- Merged-PR fallback for intents without `pushed` (board only). It runs only when the PR state is merged, `pr_error` is null, `pushed` is missing and the tracking branch is gone. It records the merged PR's **head**, not the branch tip, so a later commit still counts as unpushed. An invalid or missing head means no fallback. The intent GET only recalculates `unpushed` in its response; `post_gate` and board Close store it before they call core. Board Close must therefore read `detail_with_ci` first.
- `close_via` stores and returns `closed.unpushed` when it is not empty. Close is never refused for it. `ship_close` treats a missing worktree as failed when its branch has unpushed commits.
- `http.rs::post_gate`: return the core message with `err_msg`; today `Response::err` drops it.
- `board.rs`: `WipPanel` Close confirmation and the task delete confirmation, with the D2 texts.
- Tests:
  - `changes.rs`: `summary_after_merge_commit_and_prune_is_zero`, `summary_after_squash_and_prune_is_zero`, `summary_commit_after_merge_counts`.
  - `intent.rs`: `approve_deploy_with_unpushed_commits_needs_a_note` for the CLI and `decide` paths; `close_records_unpushed_repos`.
  - `ship.rs`: `ship_with_failing_push_keeps_intent_open`, `ship_with_failing_pr_create_keeps_intent_open`. The fake `gh` gains a failure switch file for `pr create`.
  - `http.rs`: `gate_deploy_without_pr_needs_reason`, `gate_deploy_with_unreadable_pr_needs_reason`, `gate_deploy_merged_pr_without_pushed_field_asks_nothing`.
  - `board.rs`: the Close confirmation names the repos. The page-status half of AC8 is proven in S10 and S11.
  - Update the test that compares the exact `row_of` JSON.

**S4. P1 changelog and docs** — part of AC32

- `CHANGELOG.md`: create `## Unreleased` with the P1 entries. Say that only new sign-ins get the scope, that `workflow` allows changing CI files, and that a running hub must be updated and restarted.
- `docs/cli-runbook.md` (sign-in scope, token permissions), `docs/brd/app-hubs/` 06, 07 and 08.
- Proof: S1 to S3 tests plus `cargo test`.

### P3. Text limits

**S5. One body cap and a real description limit** (core, HTTP, UI) — AC9, AC10, AC11

- `http.rs`: `MAX_BODY = 512 * 1024` for every route. Delete `EXT_MAX_BODY` and `max_body(path)`; `body_len` uses the constant. The 413 stays `body_too_large` and carries `The text is too long for one request (limit 512 KiB).`
- `task.rs`: `DESCRIPTION_MAX = 65_536` bytes, checked in `new` and `update` only when a description is given, with the D3 message. `task_err` maps it to field `description`.
- `client.rs`: `ApiError`'s `Display` prefers the server's `message`; keep the special `stale_revision` and `gh_failed` texts.
- `board.rs`: `NewTask` and `EditTask` check the byte length before sending, keep the form and text, and show a byte counter from 75%. Use one helper in `format.rs`.
- Changelog; BRD 01, 03 and 10 where they state 4 KiB and 64 KiB.
- Tests:
  - `http.rs`: `task_description_at_limit_round_trips` (accented Vietnamese, quotes, line breaks; create and edit), `task_description_over_limit_names_it`, `advertised_limits_never_413` (answer, gate, go-back, close, extension), `body_over_cap_is_413`.
  - Move the existing 413 tests in `http.rs` and `oversized_bodies_are_413` in `server.rs` to the new cap.
  - `tests/hub.rs`: the CLI refusal. `client.rs`: message preference. The form half of AC10 is in S15.

### P2. Commits

**S6. A report commits the stage's work** (core) — AC12, AC13, AC14, AC35

- `changes::commit_all(wt, message, no_verify, env)`: moved from `ship::commit_one`, with its fallback identity. `ship` calls it with `no_verify = true` and adds the same two trailers after the person's message.
- `changes::commit_stage(root, st, stage)`, for each frozen repo whose worktree exists, in the D4 order:
  1. Check **all** repos for changed or untracked files under `.dtech-aidlc/` or `target/` (`git status --porcelain -z --untracked-files=all`) before committing any. Refuse and name them: `Remove them or add them to .gitignore. Files you commit there on purpose are outside the revision the reviewer sees.`
  2. `commit_all` with subject `<stage>: <title>`, trailers `Dtech-Aidlc-Intent` and `Dtech-Aidlc-Stage`, and hooks on.
  3. Refuse if the worktree is still not clean.
  4. Refuse if a non-merge commit in `HEAD --not --remotes=origin`, with a committer date at or after the previous stage's approval or skip time, lacks the trailers. Compare in whole seconds, because git stores seconds. The intent id must match, and any known stage is accepted: after a return from Test to Build, an earlier `test` commit is legitimate.
- `intent::report`: call it for `build`, `test` and `deploy`, after the heading checks and before any revision is computed. On an error, save a `commit-failed` history entry with the masked reason, then return the error.
- `runner::block_info`: kind `commit_failed` when the run is blocked and the stage's newest `report` or `commit-failed` entry is a `commit-failed` at or after `started_at`.
- `spawn::RUNNER_RULES`, builder and tester prompts: the trailers, and that the report commits what is left.
- Tests:
  - `changes.rs` or `tests/intent_flow.rs`: `report_commits_every_worktree_with_trailers` (three stages, two repos, and a repeat that adds nothing), `report_with_failing_pre_commit_is_not_ready`, `report_refuses_untagged_commit_of_this_stage`, `report_accepts_older_or_pushed_untagged_commit` (dates set with `GIT_COMMITTER_DATE`), `report_refuses_unignored_target_and_aidlc_files`, `report_after_return_accepts_other_stage_trailer`.
  - `runner.rs`: `block_info_commit_failed_only_for_this_run`.

**S7. An approval never accepts changes made after the report** (core, web text) — AC15

- `changes::dirty(root, st)`: repos with up to 10 files each. `gate_inner` and `agent_review` call it first when they approve Build, Test or Deploy of a hub intent. They refuse with 409 `changed_after_report`, with the D4 ways out. They do not commit and run no hook.
- `gate_inner` for hub Build without a passed revision also compares the reported and current `review_revision`, and refuses with `stale_revision`.
- `GatePanel`: warn from `uncommitted` before the click.
- Tests: `intent.rs` `approve_after_file_change_is_refused` over CLI approve, `decide` and agent review for the three stages, with a hook that would leave a marker file; `approve_build_after_new_commit_is_stale`; `report_in_mode_1_makes_no_commit` and the no-repos case; `http.rs` for the board route and its message.

**S8. Commit and patch routes** (core, HTTP) — AC16, AC17

- `changes::commits` runs git in `worktree::base`, range `<recorded base>..aidlc/<id>`, with `--first-parent -m --no-renames --no-ext-diff --no-textconv`, at most 200 per repo.
  - Metadata: `git log -z` with a fixed number of NUL-separated fields. A commit message cannot contain NUL, so it cannot forge a row.
  - Files: a second `git log --numstat --format=%H` with `core.quotePath=false`.
- `changes::patch`: `repo` must be frozen, `sha` must be 40-hex and listed by `rev-list --first-parent` of the range, else 404. Cap the total at 256 KiB. Split on lines that start with `diff --git `, which cannot occur inside a hunk, and take the paths from `--name-only` in the same order.
- `http.rs`: the two GET routes in `route`, `METHODS`, `hub_api`; `parity::ROWS`.
- Tests: `http.rs` `commits_are_grouped_and_survive_worktree_removal`, `commits_error_in_one_repo_keeps_the_others`, `patch_returns_changed_lines`, `patch_outside_intent_is_404` (foreign sha, malformed sha, unknown repo).

**S9. Changes panel** (UI) — AC18

- New `app/changes.rs`: nested native `<details>`, as in the D4 sketch, with the empty states. A commit's patch loads when one of its files is first opened. Everything is a text node.
- `board.rs`: place the panel after the stages. BRD 04 and 07, changelog for P2.
- Tests: render tests for the tree, uncommitted line, error row and both empty states. Mouse and keyboard use is in S15.

### P4. States, proof, Markdown

**S10. One situation per intent, and CI reload** (core, HTTP, CLI) — AC19, AC22, AC33, part of AC8

- New `situation.rs`: enum `Kind` with the 27 rows of D5 in order, pure `of(detail, prs) -> {kind, stage}`, where `prs` is `Read` or `NotRead`, and `attach`. `NotRead` never uses rows 3, 4, 22 and 23, takes the CI kinds from the runner's stored reason and `closed_no_pr` only from `closed.unpushed`.
- `runner::view`: add the start time and stage timeout that rows 7 and 13 show.
- `http::detail_with_ci` and CLI `hub_status` call `attach` after `pr_status::attach`. `task::intent_rows` adds the `NotRead` situation.
- `pr_status.rs`: `checked_at` is stored with the cached value and added to `FIELDS`, so a cached answer keeps its real time.
- `POST /api/intents/<id>/ci` with `{}`: `pr_status::forget`, then `detail_with_ci`. Add it to `route`, `METHODS`, `hub_api`, the `old_allowed` test and `parity::ROWS`.
- Tests: `situation.rs` table test with at least one case per row, plus overlaps (blocked with a merged failing PR; questions with a paused run); `http.rs` `situation_follows_pr_state` (failed, passing, `gh` failing, no PR, finished and closed with `pr_error`), `ci_reload_returns_new_result_and_time`; `task.rs` `intent_rows_never_report_no_pr`.

**S11. Status panel and page order** (UI) — AC5, AC8, AC20, AC21, AC22, AC23

- New `app/intent_status.rs`: one panel from `situation`, with title, text, one primary button, secondary actions and folded technical detail. Kind to text, badge and action is one table in `format.rs`; an unknown kind shows the raw stage and status.
- `AskPanel` and `GatePanel` become the panel body in rows 8 and 25, so the primary button is theirs. In a blocked state the reply is folded. The panel scrolls into view only for questions and decisions.
- Row 25 keeps one primary button when it reads `Approve anyway`. Row 20 fills the gate reason with the CI failure; when the board has no decision card (delegated policy) it uses the `/back` route through `BackPanel`. It is not offered once the PR is merged. `FollowUpPanel` also works at Deploy.
- `board.rs`: the D6 order at every width; remove `BlockedCallout` and `Stepper` from the intent page; board label on the Needs-you card, task card and task page row. Keep the artifact tabs until S13, so every commit works. `tailwind.css`: 390 px and 1100 px rules.
- Tests: `status_panel_every_kind_has_one_primary_button` over the 27 kinds; board-label tests; `every_2_32_action_is_still_offered`, one case per row of the D6 action table; existing go-back tests unchanged. Update the tests for the old order (`intent_page_*`, `blocked_callout_*`) to the new one; do not delete the behaviour they check. Viewport checks are in S15.

**S12. Proof storage** (core, HTTP, assets) — AC27, AC36, data for AC26 and AC28

- New `proof.rs`: list and read `<intent>/proof/<stage>/` with the D7 rules (name characters, PNG, JPEG or WebP by content, no symlink, 5 MiB, 20 per stage, nothing older than the last return or rejection that reset the stage). Read `UI tested:` and the criteria counts from a report.
- Where the hub brief for Build and Test is built (`intent::brief`), create `proof/.gitignore` with `*` and add `proof_dir`.
- `intent::detail`: `at` and `proof` per stage.
- `GET /api/intents/<id>/proof/<stage>/<name>`. `Response` gains an optional byte body that `server.rs::to_axum` sends when set; every other response stays as it is. `secure()` already sends `nosniff`. Add the parity row.
- `assets/templates/plan.md` and `test-report.md`: `UI tested: yes` or `no`. Builder and tester prompts: save screenshots with test data in `proof_dir`.
- Tests: `proof.rs` `list_ignores_files_from_before_a_return`; `http.rs` `proof_route_refuses_*` (SVG, text named `.png`, symlink, `..`, over 5 MiB, no token) and `proof_route_serves_png_after_worktree_removal`; `proof_screenshots_stay_out_of_hub_git`.

**S13. Stage cards and report panel** (UI) — AC24, AC25, AC26, AC28

- New `app/stage_cards.rs`: six cards using the existing tab pattern and `next_tab`. The selected card opens its report, with revision, extension badges, Preview/Source, Copy, then its screenshots. A pending card is disabled and says `Not started`. It replaces the artifact tabs; remove code that is no longer used.
- `client.rs`: fetch bytes with the token and make a Blob URL; revoke it on cleanup. The `web-sys` features `Blob`, `BlobPropertyBag` and `Url` are already on. A failed load shows its text.
- Tests: render tests for results, times and proof per state, no `<img>` without screenshots, and the missing-screenshot text.

**S14. Preview and Source for every Markdown view** (UI) — AC29

- `AskPanel` past answers, `ExtBadges` resolved brief (`board.rs`), and `layer_text` for the Standard and Repo layers (`extensions.rs`) use the existing `ViewToggle` and `DocBody`. The coloured resolved pane and the wizard excerpt stay as they are.
- Tests: render tests for the task description, six stage reports, past answers, resolved brief and both layers: Preview first, switch present, raw text in Source.

**S15. Browser proof, docs and the full gate** — AC10, AC18, AC21, AC22, AC25, AC26, AC30, AC31, AC32

- New `crates/web/browser-check/intent.mjs`, beside `check.mjs` and with the same start and stop code: random port, temporary `DTECH_AIDLC_HOME` and hub, fake `gh`, synthetic data. It ends only the server it started. It covers the form over the limit, the commit tree, the three states at 1440 x 900 and 390 px, CI reload, the cards by click and arrow keys, a screenshot after a hub restart, and both Markdown switches.
- Run on this Mac: `cargo leptos build --release`, `touch crates/web/build.rs && cargo build`, `npm install` in `browser-check`, then `CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" node intent.mjs <this intent folder>/proof/build`. Look at each screenshot before calling a criterion proven.
- BRD 03 to 08, 10 and 11 where the earlier steps did not update them, the `browser-check` README, and P4 entries under `## Unreleased`.
- Run the four AC31 commands and record the results.

## Files touched

| Path | Reason | Steps |
|---|---|---|
| `crates/core/src/github.rs` | sign-in scope, `push_refusal` | S1, S2 |
| `crates/core/src/changes.rs` (new) | push, summary, stage commit, dirty check, commits, patch | S2, S3, S6, S7, S8 |
| `crates/core/src/ship.rs` | use `changes`, record `pushed`, trailers | S2, S3, S6 |
| `crates/core/src/runner.rs`, `runner_loop.rs` | block kinds, push before Deploy, view fields | S2, S6, S10 |
| `crates/core/src/intent.rs` | gate, close, report, detail, brief | S3, S6, S7, S12 |
| `crates/core/src/pr_status.rs` | PR head, risks, `checked_at` | S3, S10 |
| `crates/core/src/task.rs` | description limit, row situation | S5, S10 |
| `crates/core/src/situation.rs`, `proof.rs` (new), `lib.rs` | one state rule, screenshots, module list | S2, S10, S12 |
| `crates/core/src/spawn.rs`, `parity.rs` | session rules, route rows | S2, S6, S8, S10, S12 |
| `crates/cli/src/main.rs` | situation in `status <id>` | S10 |
| `crates/web/src/monitor/http.rs`, `server.rs` | cap, messages, routes, byte body | S3, S5, S7, S8, S10, S12 |
| `crates/web/src/app/board.rs`, `format.rs`, `client.rs` | page, texts, errors, images | S2, S3, S5, S7, S9, S11, S13, S14 |
| `crates/web/src/app/changes.rs`, `intent_status.rs`, `stage_cards.rs` (new), `mod.rs` | the three new page parts | S9, S11, S13 |
| `crates/web/src/app/extensions.rs` | Markdown switch | S14 |
| `crates/web/style/tailwind.css` | page layout | S9, S11, S13 |
| `assets/agents/dtech-aidlc-{builder,tester,releaser}.md`, `assets/commands/dtech-aidlc-deploy.md`, `assets/templates/{plan,test-report}.md` | what the hub now does, proof folder | S2, S6, S12 |
| `tests/runner.rs`, `tests/intent_flow.rs`, `tests/fixtures/fake-gh.sh`, `tests/hub.rs` | end-to-end behaviour | S2, S3, S5, S6 |
| `crates/web/browser-check/intent.mjs` (new), its README | real browser proof | S15 |
| `CHANGELOG.md`, `docs/cli-runbook.md`, `docs/brd/app-hubs/*.md` | user-visible changes | S4, S5, S9, S15 |

No new crate or npm package. `Cargo.toml` is not changed.

## Risks

**What this could break**

- **Agent sessions that report today** can now be refused: a failing repo hook, an untagged commit, or an unignored `target/`. Each refusal says how to continue, and the page shows it as `commit_failed`.
- **Revisions.** Stage commits must happen before the revision is computed, or every Build approval becomes stale. The existing delegated flow test in `tests/runner.rs` runs report, review and approval in sequence and catches this.
- **Scripts that approve Deploy.** An approval without a note is refused while commits are unpushed. The changelog says so.
- **The intent page.** Its order and many render tests change. S11 keeps one test per 2.32.0 action.
- **HTTP.** The larger cap and the byte body touch code shared by every route. The token, Origin and 5 s deadline checks stay in place.

**Riskiest steps**

1. **S6 and S7**: `git add -A` can commit a secret that is not ignored (critical, human review), and a wrong date or trailer rule can stop every report.
2. **S11**: the largest UI change, where an action could disappear.
3. **S3**: `pushed` and the merged-PR fallback decide whether work counts as shipped. A wrong value hides unshipped commits, so any doubt counts as unpushed.

Also for human review: the `workflow` scope (S1), the earlier push (S2) and screenshots that may show personal data (S12).

**Options rejected**

| Option | Why not |
|---|---|
| Let the agent keep pushing and read its log for the refusal | the text varies, and the hub cannot retry only the push |
| Commit when a stage is approved | the reviewer would approve something else than what is committed |
| Record the branch tip as `pushed` for a merged PR | it would hide commits made after the merge |
| Accept only the current stage in trailers | reports would fail after a normal return from Test to Build |
| Skip files under `target/` silently | the worktree stays dirty and work can be lost |
| Work out the state in the browser | the board and the page could disagree, as they do now |
| Store screenshots in the worktree or in state JSON | lost with the worktree, or a very large state file |
| A route-specific body cap | this is the cause of today's 413 on answers |

**Known limits**

- Task delete does not read GitHub. For an old intent without `pushed` it can record merged work as unpushed; the intent page corrects this once it reads the merged PR.
- After a rebase the commit list also shows new base commits (spec D4).
- Real GitHub refusals are not tested; tests use GitHub's known text. If the text changes, the person sees `push_failed` with GitHub's own message.
- The fix is visible only after the person updates and restarts their hub.

## Proof

Nothing has been run yet: this pass only read code. Pass 2 records each command and result. The test report must list all 36 criteria.

| AC | Step | Proof |
|---|---|---|
| AC1 | S1 | `github.rs` tests on the fake `gh` log |
| AC2, AC3 | S2 | `tests/runner.rs`, refused push, then Retry |
| AC4 | S2 | `tests/runner.rs`, token form, search for the token |
| AC5 | S2, S11 | render test per kind, on the final panel |
| AC6 | S3 | `intent.rs` (CLI, `decide`) and `http.rs` (board, no PR, unreadable PR) |
| AC7 | S3 | `ship.rs`, failing push and failing `pr create` |
| AC8 | S3, S10, S11 | Close confirmation, `closed.unpushed`, `closed_no_pr` |
| AC9 | S5 | `http.rs` round trip at 65,536 bytes |
| AC10 | S5, S15 | HTTP and CLI refusal; browser check that the form keeps its text |
| AC11 | S5 | `http.rs`, all advertised limits, and 413 above the cap |
| AC12 | S6 | three reports in two worktrees |
| AC13 | S6 | failing `pre-commit`; `block_info` for this and an older run |
| AC14 | S6 | untagged commit: this stage, older, pushed |
| AC15 | S7 | four approval paths, three stages, no commit, no hook |
| AC16, AC17 | S8 | `http.rs` route tests |
| AC18 | S9, S15 | browser check, mouse and keyboard, screenshot |
| AC19 | S10 | `situation.rs` table test |
| AC20 | S11 | render test over 27 kinds, board labels |
| AC21 | S11, S15 | browser check, three states at two sizes, six screenshots |
| AC22 | S10, S11, S15 | HTTP reload test; browser check of the page |
| AC23 | S11 | one case per D6 action; existing go-back tests |
| AC24 | S13 | render test with four stage states |
| AC25 | S13, S15 | browser check, click and arrow keys, screenshot |
| AC26 | S12, S13, S15 | route test after worktree removal; browser check after a restart |
| AC27 | S12 | `http.rs` refusals |
| AC28 | S12, S13 | proof list test and render tests |
| AC29 | S13, S14 | render tests for every Markdown view |
| AC30 | S14, S15 | browser check, both views, screenshots |
| AC31 | S15 | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo leptos build --release` |
| AC32 | S4, S5, S9, S15 | `git diff` shows no version change; entries under `## Unreleased` |
| AC33 | S10 | `http.rs` and `task.rs` situation tests |
| AC34 | S3 | merge commit, squash, prune, missing `pushed`, later commit |
| AC35 | S6 | unignored file refused, then removed or ignored |
| AC36 | S12 | `git status` in a hub that is a git repository |

Screenshots go to this intent's `proof/build/` folder and contain only synthetic data.

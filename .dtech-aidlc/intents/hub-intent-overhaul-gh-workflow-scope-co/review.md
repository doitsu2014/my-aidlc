# Review: Hub intent overhaul: gh workflow scope, commit tree per intent, larger task body, clearer intent states, stage proof and Markdown preview

## PR
https://github.com/doitsu2014/my-aidlc/pull/59 (merged by the user as d6fa834, final head 44c255e, version 2.33.0)

Human review required: yes. The change touches GitHub authentication (token scope), runs git commit and git push automatically, changes the Deploy approval gate and serves new files from the board.

Since the Test approval only the push-refused texts, the AC23 render test and the version bump changed. `test-report.md` still says the AC23 test is not in the repo. It is now (`crates/web/src/app/stage_cards.rs:389`). The report was approved and is left as it is.

The local gate reported by the caller (fmt, clippy, 873 tests, release build, browser check 45/45) ran on macOS. This review did not rerun it.

## Findings

### Blocker (resolved before the merge)
- resolved — Fixed in 84a6688: the CLI limit check runs on Unix only. Clippy then failed on Windows because the test helper `hook` was unused there; fixed in 44c255e. Both change test code only. Original finding: `tests/hub.rs:224` — CI fails on Windows. `task_new_list_show` passes a 65,537-byte `--description` on the command line. Windows limits a command line to 32,767 characters, so the process cannot start: `Os { code: 206, "The filename or extension is too long." }` at `tests/common/mod.rs:130`. The test line is new in this PR; main passes this job. Because the step failed, "Clippy core and CLI" was skipped, so clippy has not run on Windows for this change. The core test `description_limit_counts_bytes_and_only_new_text` already covers the limit, so the CLI check can be limited to unix. A side effect for users: on Windows `--description` cannot carry the advertised 64 KiB; only the board can.

### Major (accepted by the design and named in the PR; a human should confirm each)
- major — `crates/core/src/github.rs:510`, `crates/core/src/github.rs:579` — Agents get the `workflow` permission. Scenario: an agent, or text that steers it, adds a workflow with `on: push`. The hub pushes `aidlc/<id>` before the Deploy session (`crates/core/src/runner_loop.rs:659`), and a same-repo branch workflow can run with the repo's secrets before anyone reads the diff. The login is the machine's own `gh` login, so the wider scope also applies to the user's other `gh` use. View: needed to fix the stopped intents, but protect secrets with environments or branch rules on affected repos.
- major — `crates/core/src/changes.rs:164` — `git add -A` commits any file that is not ignored. Only root `.dtech-aidlc/` and `target/` are refused (`changes.rs:197`). Scenario: a Test session leaves `.env.local`, a key file, a log or an unignored `node_modules/`; `report` commits it and the hub pushes it before Deploy review. Removing it later does not remove it from branch history. View: acceptable only where `.gitignore` is complete; a refusal list for common secret names is a sensible follow-up.
- major — `crates/core/src/changes.rs:301` — The repo's `pre-push` hook runs in the hub process, now automatically at Deploy. With a `core.hooksPath` inside the repo, the hook is branch content that an agent can edit, and it runs outside the agent session's permission rules; under method B it sees `GH_TOKEN`. View: the board's "Commit and push" already ran this hook, and agents already run code with the token, so the new part is that no person starts it. Acceptable for trusted repos only.

### Minor
- minor — `crates/core/src/runner_loop.rs:659` — `push_all` runs inside the single runner tick. A slow hook or network holds every other intent (start, pause, timeout) for up to 180 s per repo, and a board action that waits for a session to pause can time out. A repo whose `pre-push` runs tests for more than 180 s is blocked on every Retry until someone pushes by hand.
- minor — `crates/core/src/changes.rs:343` — Process-group kill on push. View: acceptable. The group is the child's own, `signal_group` refuses 0 and 1, and the call runs only for a push that failed or exceeded the limit. After a failed push the child is already reaped (`changes.rs:328`), so a reused id is possible in theory but very unlikely. On Windows there is no group kill, so hook processes can outlive the push.
- minor — `crates/core/src/changes.rs:164` — `commit_stage` does not check for an unfinished merge or rebase. Scenario: a session leaves a conflicted merge and reports; `git add -A` marks the conflicts resolved and the commit keeps the conflict markers. Found by reading the code, not reproduced.
- minor — `crates/core/src/proof.rs:25` — Screenshots may hold personal data. View: acceptable. They are git-ignored, need the board token and are served only as PNG, JPEG or WebP by content. "Test data only" is an instruction to the agent, not a check, and the files stay on disk until removed by hand. If `proof/.gitignore` already exists with other content it is not rewritten.
- minor — `crates/core/src/intent.rs:62` — State files have no lock, and `write_atomic` uses one shared `state.tmp` name (`crates/core/src/util.rs:152`). `record_pushed` adds writers (runner and board). Scenario: a runner write and a board decision at the same moment, and one is lost. `report` reloads the state after slow hooks, which closes the largest window. View: an existing design limit, acceptable for one user.
- minor — `crates/core/src/intent.rs:1041` — The `commit-failed` note stores up to 1,500 characters of hook output in `state.json`. Only the GitHub token variables are masked, and `state.json` is committed in repos that track `.dtech-aidlc/`, so other secrets or local paths printed by a hook can end up there.
- minor — `crates/core/src/intent.rs:1872` — Each intent detail read now runs several git commands, including a numstat log once Build has a result. Long branches will make the page slower.

No new problem was found in the screenshot route, the patch route (commit ids are checked against the intent's own range, no external diff or textconv) or the 512 KiB body cap (the token is checked before the body is read).

Never tried: a real GitHub sign-in with `--scopes workflow`, a real push and a real refusal. Tests use GitHub's message text in a local hook and a fake `gh`. Whether the new scope clears the two stopped intents is not verified.

## CI status
pass — final PR head 44c255e: https://github.com/doitsu2014/my-aidlc/actions/runs/50989873050 ; main after the merge, d6fa834: https://github.com/doitsu2014/my-aidlc/actions/runs/50991387500

- build-test (ubuntu-latest): pass on both
- build-test (macos-latest): pass on both
- build-test (windows-latest): pass on both, tests and clippy (the first PR run failed, see the resolved blocker)
- site (macos-latest): pass on both
- GitGuardian Security Checks: pass

## Release decision
ready-with-risks — CI is green, and the PR is merged and published as v2.33.0. Accepted risks: the three major findings above. A real GitHub sign-in, push and refusal were not tried. This section and the CI status were updated by the coordinator after the independent review, which covered head 54c3c40.

# Intent: v3 P2b: runner spawns claude -p, worktrees, AI-chosen repos, GitHub auth (docs/plans/v3-core-app-hub)

## Problem

Source: plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (status "ready", decided 2026-12-16), sections "P2: Mode 2, hub độc lập", "Approve trên hub" (runner states, `max_parallel`, `stage_timeout`, "Agent không được tự approve"), "Repo do AI chọn", "Repo GitHub" (including "GitHub auth quản lý trên hub"), and figures in `architecture.html` (runner + gate flow, approve security boundary). Parent: P2a (`v3-p2a-hub-init-tasks-board-and-gate-app`, version 2.15.0, at Deploy).

After P2a, a hub stores tasks, intents, repos and a gate policy, and lets a person approve a gate on the board. **Nothing runs an intent.** The plan's decision 6 says "hub tự spawn `claude -p` cho từng stage ... đồng thời theo dõi process, log và timeout" ("the hub spawns `claude -p` per stage and watches the process, its log and timeout"). Today:

- `max_parallel` and `stage_timeout` are stored in `config.json` (`crates/core/src/config.rs`, `hub.rs`) but nothing reads them to schedule work.
- Intents in a hub carry `repos: []` forever. No `## Affected repos` exists in `assets/templates/spec.md`, and `report` design checks nothing about repos.
- No worktree or `aidlc/<intent-id>` branch is ever created. P2a spec notes: "`review_revision` for build needs a git work tree; a non-git hub cannot report Build until P2b adds worktrees."
- `repos.json` entries always show `"access": "not checked"` (`crates/core/src/repos.rs:191`). There is no way to check GitHub access or to see which GitHub account the hub uses.
- The only process spawns in code are `git` calls (`intent.rs:482`, `monitor/http.rs:1690`). There is no spawn of `claude`, no env scrubbing, and no deny rules for a spawned session. The plan requires: the board token "không truyền vào env của process `claude -p`" and spawned sessions deny `Bash(dtech-aidlc approve:*)`, `Bash(dtech-aidlc reject:*)`.
- The loop manager rule "Never dispatch Deploy or Maintain" (`assets/agents/dtech-aidlc-loop-manager.md:22`) is reversed by the plan for the hub: the hub runs all 6 stages, Deploy and Maintain stop at a `human` gate.

Two P2a defects, found in P2a's `test-report.md` and decided by the user as "Follow-up, sửa ngay đầu P2b":

1. `dtech-aidlc task new "<title>"` prints `No intents yet. Start one with /dtech-aidlc-plan <idea> ...` instead of the new task, and `task list` text output ends with a stray `-   -   -   -` row. Cause: task commands fall through to the generic `render()` (`crates/cli/src/main.rs:221`). `--json` output is correct.
2. `POST /api/intents/nope/gate` returns 404 but still writes a telemetry event, so `/monitor` lists a phantom intent `nope` ("plan 1/6, 1 error"). Likely cause: `traced()` (`crates/core/src/intent.rs:127`) records an event for any valid-looking id even when the operation fails because the intent does not exist. The same may happen on Mode 1 CLI paths (`approve`, `reject`, `back`, `skip`, `close`, `next`, `report` on an unknown id).

Proposed by requester (the coordinator, from the plan): a runner inside `app serve` with a FIFO queue, runner states `queued -> running -> awaiting_approval | blocked -> done`, a per-stage `claude -p` with a scrubbed env and deny settings, a configurable claude binary for tests, AI-chosen repos frozen at Design approval, worktrees per repo at Build, Settings -> Repos "Check access" via `gh repo view`, Settings -> GitHub using the machine `gh` login, and CLI `dtech-aidlc-app github ...`.

Decisions already made by the user in P2a (keep): a wrong Host header returns 421, a wrong Origin returns 403; the CLI may approve a `delegated` stage even though the board does not offer it.

Open questions for Design are listed under Out of scope.

## Who

- A developer or tech lead running multi-repo work from a hub (Mode 2). Today they must run every stage by hand in a terminal; the board only shows state.
- The maintainer of this repo, who asked for P2b and decides scope. The user decides gates; agents never do.
- Mode 1 users: they must see no change except the two bug fixes.

## Outcome

In hub mode, an intent started from a task runs on its own through Plan to Maintain. `app serve` spawns one agent session per stage, schedules intents first-come first-served within `max_parallel`, kills a stage that exceeds `stage_timeout`, and shows on the board what each intent's process is doing (runner state, pid, elapsed time, retries, log tail). It stops for a human at `human` gates and lets the loop decide `delegated` gates. A blocked intent can be retried from the board.

Plan and Design only read the repos. Design names the affected repos in `spec.md`, core checks them, and Design approval freezes them. From Build on, each affected repo gets its own worktree on branch `aidlc/<intent-id>`. If Build needs a different set of repos, the intent goes back to Design.

A spawned session can reach GitHub (push, PR) with the hub's GitHub credential, but it can never get the board token or decide a gate. The user can check each repo's GitHub access and see, switch or sign out of the machine `gh` account from Settings. Only "Check access" and explicit GitHub actions use the network; the test suite never does.

The two P2a defects are fixed first.

## Signals of success

All tests use temp dirs and `DTECH_AIDLC_HOME`, a FAKE claude script and fake `gh`/git remotes (local bare repos). No test runs the real `claude` or `gh`, opens a network connection, or touches the real home: `~/.dtech-aidlc/` keeps the same existence and mtime before and after `cargo test --workspace`.

**P2a follow-ups (done first)**

1. `dtech-aidlc task new "X"` text output shows the new task id and title, and never the "No intents yet" line. `task list` and `task show` text output has no row made only of `-`. `--json` output is unchanged. CLI test.
2. A gate POST for a non-existent intent returns 404 and adds no telemetry event; `/monitor` lists no intent with that id. The same holds for Mode 1 CLI commands on an unknown intent id (each command that goes through `traced`). Test counts events before and after.

**Runner**

3. Each hub intent has a persisted runner state, separate from its stage, with values `queued`, `running`, `awaiting_approval`, `blocked`, `done`. It survives an `app serve` restart. Test.
4. With `max_parallel = 1` and three intents started in order A, B, C, only A is `running` and B, C are `queued`; when A stops running, B starts before C. With `max_parallel = 2`, two run at once. Test with the fake claude.
5. A fake claude that sleeps past a short `stage_timeout` is killed (no process left), the intent becomes `blocked`, and the board shows the reason and the log tail. Test.
6. The runner does not respawn a failed stage by itself. Repairs happen only through the loop's existing limit (2 repair attempts per stage). After that, the intent is `blocked`. Test: fake claude that always fails is spawned the bounded number of times, then the intent is `blocked`.
7. `/board/intent/<id>` shows runner state, pid, elapsed time, retries and a log tail. A `blocked` intent has a Retry button. Its POST requires the bearer token and the board Origin (401 / 403 as in P2a, 421 on a bad Host). On success, the intent goes back to `queued`. Route test.
8. At a `human` gate, the intent becomes `awaiting_approval` and no process runs until a board or CLI decision; after approval the next stage is queued. At a `delegated` gate, a loop-style review decides with no human step. Deploy and Maintain run in the hub with the default `human` gate. Test with the fake claude.

**Spawned session**

9. The claude binary path comes from an env var or `config.json`. Tests set it to a fake script that records its argv, cwd and env to a file.
10. The recorded env of a spawned session holds only an allowlist (PATH, HOME, ... plus the GitHub credential variable when one is in use). It contains no `ANTHROPIC_*` or `CLAUDE_CODE_*` variable inherited from the parent and no board token value. No file in the intent folder or any worktree contains the token. Test.
11. The spawned session settings deny `dtech-aidlc approve|reject|back|skip|close|decide`, `Read(~/.dtech-aidlc/token)` and `Bash(dtech-aidlc-app token:*)`. Test reads the settings the fake claude received.
12. Plan and Design run with cwd in the hub intent folder and no worktree exists; Build, Test, Deploy and Maintain run with the intent's worktrees. Test reads the recorded cwd and arguments.

**AI-chosen repos**

13. In Mode 2, the spec template has a required `## Affected repos` table (Repo | Why | Deploy order) with notes on repos kept out of or added beyond the hints. Mode 1's template is unchanged. Test.
14. `report` of Design in a hub is refused with a clear message when the section is missing or empty, a repo is not in `repos.json`, a repo is duplicated, or a repo's access was checked as read-only or not found. A valid section is accepted. Unit test per case.
15. On Design approval, the intent state gets `repos[]` with the spec revision. Before that, the board intent shows "Affected repos: chosen at Design". After, it shows one row per repo with why, deploy order, branch, and PR and CI placeholders. Test plus a manual look.
16. At Build start, each repo in `repos[]` gets one worktree on branch `aidlc/<intent-id>` from `origin/<default_branch>`: from the local clone when `path` is set (after a fetch), or from a one-time clone into `<hub>/.dtech-aidlc/repos/<name>/` when it is not. A second intent reuses the clone. Test against local bare repos.
17. When Build needs a different repo set, the intent goes back to Design with the spec stale, and the worktrees of dropped repos are removed. Test.

**GitHub**

18. Settings -> Repos "Check access" sets each repo's status to `push`, `read-only` or `not-found` (default `not-checked`), and fills a missing `default_branch`. It is the only repo action that runs `gh`. Saving a repo still runs no `gh`. Test with a fake `gh`.
19. Settings -> GitHub shows the machine `gh` account and status, and offers switch and sign out. `dtech-aidlc-app github status|login|logout` work from the terminal. Every `gh`/network call sits behind one seam; tests use a fake. Each auth change appends one settings-audit line with no secret value.
20. Deploy is allowed to push `aidlc/<intent-id>` and open one PR per repo with the spawned session's GitHub credential (the releaser's existing behaviour). The hub never merges. Test: the fake claude's env gives `gh` access; no code path in the hub calls a merge.

**Build**

21. `cargo test --workspace` and `cargo clippy --workspace` pass. P1 and P2a behaviour (Monitor, Settings, board gate, CLI gates) is unchanged apart from signals 1 and 2.

## Out of scope

Cut to a follow-up intent (coordinator to schedule; can join P2c), to keep P2b shippable:

- **GitHub method B**: fine-grained PAT in the OS keychain (`security` on macOS, secret-service on Linux), Test/Save/Replace/Remove, expiry warning, last-4 display, `GH_TOKEN` plus in-process git credential helper, CLI `set-token|remove-token`. P2b uses only the machine `gh` login (method A).
- **Device code shown in the UI** for "Sign in with GitHub". In P2b, sign-in is `dtech-aidlc-app github login` in a terminal; the UI shows status, switch and sign out.

Also out:

- P2c: AI profiles, keys and model mapping (Settings -> AI); two-layer extensions and `/board/extensions`. P2b spawns with today's `agents` model config.
- Board "Mark Done" changes, PR/CI live status from GitHub (placeholders only), GitHub App, GitHub Enterprise Server.
- Plan-wide exclusions: bind outside localhost, more than one user or token, multi-machine sync, per-intent locking, a central telemetry DB.

Constraints for later stages: tests never run the real `claude` or `gh`, use the network, or touch the real home. Branch `feat/v3-p2b-runner` is created before Build. No pushes.

Open questions for Design (not answered here):

1. **Delegated review.** Is the `delegated` gate decided by a second spawned session (reviewer) as the loop does today, or by the stage session itself following the loop command? How is the evidence recorded (`via: agent-review` vs `delegated`)?
2. **Loop rule conflict.** The loop's "Never dispatch Deploy or Maintain" and "stop at the Test boundary" rules: does the hub runner bypass the loop for Deploy/Maintain, or does the loop get a hub mode?
3. **Restart.** On `app serve` restart, what happens to an intent that was `running` (its child is gone): back to `queued`, or `blocked` with a note?
4. **What starts the runner.** Does starting an intent on the board queue it at once, or is there an explicit Run action? Can CLI actions on a running intent conflict with the runner (no per-intent lock)?
5. **Retry semantics.** Does a board Retry reset the repair counter, and does it count in the "retries" shown?
6. **Network at Plan start.** The plan says missing clones are cloned (read-only) when Plan begins. Is that allowed without a Check access first, and how does Plan read a repo with no clone yet?
7. **Build `review_revision` with many worktrees.** Which revision binds a Build or Test decision when several repos change?
8. **Repos check timing.** Signal 14 rejects repos checked read-only or not found. Is a `not-checked` repo accepted at Design, or must Check access run first (plan: "intent trên repo đó không được start")?

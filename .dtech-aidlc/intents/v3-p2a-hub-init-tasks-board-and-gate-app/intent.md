# Intent: v3 P2a, hub init, tasks, board and gate approval on the board

## Problem

Source: plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (status "ready", decided 2026-12-16), phase "P2: Mode 2, hub độc lập", plus the sections "Approve trên hub", "Repo GitHub → repos.json của hub", "Settings" and the screens in `mockup.html` / `architecture.html` (figures 2, 9, 10). P2 is too large for one intent, so it is split. **This intent is P2a**: the hub, its data and the board, with no runner and no network. P2b and P2c follow.

Where the code is after P1 (version 2.14.0, intent `v3-p1-machine-wide-registry-monitor-in-a`):

- `crates/core/src/home.rs` gives a machine home (`$DTECH_AIDLC_HOME`, else `~/.dtech-aidlc`), `registry.json` roots, a fixed `0600` token, and port `7420`. `dtech-aidlc-app serve` serves `/monitor` and `/settings` (Access, Registry) with `PUT /api/settings`.
- Each repo is a separate root with no grouping above the intent. The plan's Mode 2 says "Một thư mục hub riêng, không nằm trong repo code nào, gồm Board, Task và Intent" ("a separate hub folder, not inside any code repo, holding Board, Task and Intent"). None of this exists: there is no `init --hub`, no task entity, and no board.
- Gates can only be decided from the terminal. `intent::approve` / `intent::reject` (`crates/core/src/intent.rs:509,550`) record `via: "cli"` (or `"ask"` through `decide`). The plan reverses this: "approve/reject gate ngay trên board (v3 bỏ yêu cầu bắt buộc approve qua CLI)" ("approve/reject the gate right on the board; v3 drops the CLI-only rule"). It also requires that "cả `dtech-aidlc approve|reject` và `POST /api/intents/<id>/gate` đều gọi cùng một hàm trong `core`" ("CLI and the endpoint call the same core function").
- `crates/core/src/repos.rs` stores only `{name, url}` and never fetches. The hub needs GitHub-shaped entries `{name, github: "owner/repo", path?, default_branch?, description}`, and the old shape must still be read.
- There is no gate policy (`config.json → gates`), no `max_parallel` / `stage_timeout`, no hub name, and no settings audit log.

Proposed by requester (the plan, scoped by the coordinator for P2a): `dtech-aidlc init --hub <dir> [--name]` that registers the hub as a root of kind hub; `.dtech-aidlc/tasks/<id>/task.json` with `dtech-aidlc task new|list|show|done`; intent fields `task`, `repo_hints[]`, `repos[]`; the hub's `repos.json` and Settings → Repos; Settings → General and Workflow; `/board`, `/board/task/<id>`, `/board/intent/<id>`; `POST /api/intents/<id>/gate`; and `<hub>/.dtech-aidlc/settings-audit.jsonl`.

Open questions for Design (not answered here):

1. **Revision binding on the wire.** Today `approve` checks the stage is `ready` and does not take a revision. Does the board send the revision it showed, so that core rejects the call if the artifact changed? Does the CLI get the same optional check?
2. **Audit shape vs existing log.** Today's state log uses `by`, `origin`, `via: cli|ask|agent-review`. The plan wants `{stage, decision, actor:"local", via:"cli"|"board"|"delegated", revision, reason, at}`. Do we extend the existing entries or add a new list, and where do `ask` and `agent-review` map?
3. **Hub detection.** Does `serve` turn on Board when any registered root is a hub, or only when it is started in or pointed at a hub? What happens with two hubs on one machine?
4. **Registry `kind`.** Old registry entries have no `kind`. Is a missing `kind` read as a normal repo?
5. **Task id format** (the mockup uses `INT-0142` for intents) and how an intent is linked to a task: does `start` take `--task`, or does "Add intent" on the board call start?
6. **"All intents done" for the Mark Done suggestion.** Maintain approved, or the intent `closed`? Plan decision 2 says "mọi intent của task đã qua Maintain" ("every intent of the task has passed Maintain").
7. **Policy snapshot.** "Policy changes apply only to stages not yet started": is the policy stored on the stage when it starts, and what counts as "started" without a runner (first `next`, or `report`)?
8. **`repos.json` `path` check without network.** The plan says saving checks that `origin` of `path` points at `owner/repo`. That is a local git call. Is it in P2a, or is only "path exists" checked?

## Who

- A developer or tech lead who runs work that spans several GitHub repos from one place (Mode 2). Today they have no task above intents, and they must leave the browser for a terminal to approve each gate.
- The maintainer of this repo, who needs the hub data model, the board and the shared gate function in place before P2b (runner, worktrees, GitHub) can drive intents end to end.
- Mode 1 users must not notice a change: no Board, same CLI gates.

## Outcome

A user can create a hub, create tasks with repo hints, add intents under a task, and follow each intent on a 6-stage board in `app serve`. For a stage that waits for a human, they can approve or reject it on the board. Board and CLI decisions go through one core function, are bound to the artifact revision, and leave the same audit record. Hub settings (name, repos, gate policy, max_parallel, stage_timeout) can be edited on `/settings`, and every write is audited. Nothing in P2a spawns agents or calls the network. The security of `app serve` is at least as strong as in P1.

## Signals of success

All tests use temp dirs and `DTECH_AIDLC_HOME`. The real `~/.dtech-aidlc/` keeps the same existence and mtime before and after `cargo test --workspace`.

**Hub and tasks**

1. `dtech-aidlc init --hub <tmp>/hub --name "Payments Hub"` creates `<hub>/.dtech-aidlc/` with `config.json` holding `name` and the default `gates`. It adds exactly one registry entry of kind hub, and running it again adds no second entry. A registry entry without `kind` still loads. Integration test.
2. `task new` creates `tasks/<id>/task.json` with `{id, title, description, status:"New", repo_hints:[], intents:[]}`. `task list` and `task show` print it. An empty title, or a repo hint that is not in `repos.json`, is rejected with a clear error. Test.
3. Starting the first intent of a task moves the task to `Active` and adds the intent id to `intents[]`. The intent's state holds `task`, the inherited `repo_hints[]`, and `repos: []`. Test.
4. A task never becomes `Done` by itself. When all its intents are done (as Design defines it), `GET /api/tasks` marks it as suggest-done and the board shows "Mark Done?". `task done` or the board's confirm sets `Done`. Test for both paths.

**Repos and settings**

5. The hub `repos.json` accepts `{name, github, path?, default_branch?, description}`. A bad `owner/repo`, a duplicate `github` or `name`, or a `path` that does not exist is rejected with a 400 that names the field. The old `{name, url}` with a GitHub URL is read as `github`, and a non-GitHub `url` gives a clear error. Unit tests.
6. Settings → Repos lists, adds, edits and deletes repos. Every repo shows "not checked". Saving makes no network call (test: the save path runs with no network and spawns no `gh`/`git fetch`).
7. Settings → Workflow shows and saves `gates` (each of the 6 stages is `delegated` or `human`, default plan..test delegated and deploy/maintain human), `max_parallel` (default 1) and `stage_timeout` (default 30m). Invalid values get 400. A policy change does not alter a stage that has already started: a test lowers `deploy` to `delegated` while Deploy is `ready` and shows Deploy still needs a human decision.
8. Settings → General edits the hub name. The new name shows in the nav and the page title. In Mode 1, `/settings` still has only Access and Registry. Test.
9. Each settings write appends one line `{group, key, old, new, actor:"local", at}` to `<hub>/.dtech-aidlc/settings-audit.jsonl`. A test greps the file and the logs for the token value and finds none.

**Board**

10. In hub mode, `/board`, `/board/task/<id>` and `/board/intent/<id>` return 200 with a Board link in the nav. In Mode 1 they return 404 and there is no Board link. Route test.
11. `/board` shows the New / Active / Done columns. The New task modal has a multi-select of repo hints taken from `repos.json`. `/board/task/<id>` lists the task's intents (with a Repos column that shows "waiting for Design" while `repos[]` is empty) and a usage summary built from existing telemetry, with no new stored data. "Add intent" pre-fills the task's hints. Route or asset tests plus one manual look in a browser against `mockup.html`.
12. `/board/intent/<id>` shows 6 stage columns with, for each stage, the artifact link, the policy, the gate status and the revision. It has Stages and Telemetry tabs and an audit timeline. A `ready` stage whose policy is `human` shows the Approval panel. Asset test plus a manual look.

**Gate on the board**

13. `POST /api/intents/<id>/gate` with `{stage, decision: approve|reject, revision, reason?}` calls the same core function as `dtech-aidlc approve|reject`. Test: the same decision made once via CLI and once via the endpoint on two identical temp intents gives the same intent state, except `via` and `at`.
14. The audit entry in intent state has `{stage, decision, actor:"local", via:"board"|"cli"|"delegated", revision, reason, at}`. Reject without a non-empty reason gets 400 and no state change.
15. A decision with a revision that is not the current artifact revision gets rejected (409 or 400, as Design picks) and changes nothing. Test edits the artifact after the page loaded, then posts.

**Security**

16. The gate and settings write endpoints are reachable only on `127.0.0.1`. The token comparison is constant-time (code review plus a unit test of the compare helper). Requests are checked like this, in a route test table: no or wrong token → 401; bad Origin or Host → 403; GET or PUT on the gate route → 405; malformed JSON, unknown fields, an unknown stage or a body over the size limit → 400 (or 413 for size), with no state change.
17. The token never appears in a URL, served HTML, title or log line other than the startup `#token=` line. `token_stays_in_the_header` still passes, and a new test asserts that no gate or settings response or audit line contains the token.

**Build**

18. `cargo test --workspace` and `cargo clippy --workspace` pass. P1 behaviour (`/monitor`, Repo filter, Access, Registry) and the Mode 1 CLI gate commands still work unchanged.

## Out of scope

Named follow-ups:

- **P2b (runner and repos at work):** spawning `claude -p` per stage; runner states `queued`/`running`/`awaiting_approval`/`blocked`/`done` and their board display; enforcing `max_parallel` and `stage_timeout` (P2a only stores them); git worktrees and `aidlc/<intent-id>` branches; clones into `<hub>/.dtech-aidlc/repos/`; AI-chosen affected repos at Design (`spec.md § Affected repos`, its validation on `report`, filling `repos[]`); per-repo PRs, CI links; GitHub auth (Settings → GitHub, `gh` login or keychain PAT) and **Check access**; deny rules for spawned sessions and the "no token in spawn env" test.
- **P2c (AI and extensions):** AI profiles, keys and model mapping (Settings → AI, `dtech-aidlc-app ai ...`); 2-layer extensions (hub + repo layer, `core::extension::resolve`) and the `/board/extensions` UI with the Expand wizard.
- Settings → Agents editing in the hub (stays as today).
- Plan-wide exclusions: binding outside localhost, more than one token or user, multi-machine sync, per-intent locking, a central telemetry DB.

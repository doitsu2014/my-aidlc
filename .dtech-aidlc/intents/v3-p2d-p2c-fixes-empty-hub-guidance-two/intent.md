# Intent: v3 P2d: P2c fixes, empty-hub guidance, two-layer extensions + /board/extensions (docs/plans/v3-core-app-hub)

## Problem

Source: plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md`, sections "Expand (extension) trong hub" and "Repo do AI chọn", plus `architecture.html` and `mockup.html` (view `extensions`). Parent: P2c (`v3-p2c-p2b-fixes-ai-profiles-settings-ai`, version 2.17.0, branch `feat/v3-p2c-ai-github`).

Three gaps remain after P2c.

**1. P2c defects.** The P2c test report lists non-blocking reviewer notes. The user chose "Sửa đầu P2d" (fix at the start of P2d):

- a. (security) "`GH_TOKEN` is not masked in AI Test probe output when method B is active: `crates/app/src/runner.rs:418` builds `secrets` only from the `api_key` and `bearer` vars, and line 468 masks only those."
- b. "The probe's `try_wait` error path (`runner.rs:459`, `?` inside the loop) returns without `kill_group` or reaping the child."
- c. "`ai-tests.json` is read-modify-written in `runner.rs` ~474-480 with no lock; concurrent AI Tests can lose a profile's entry."
- d. "`ai::delete_profile` deletes the keychain item (`ai.rs:306`) before saving the config (`ai.rs:310`); a save failure leaves a profile with no key."
- e. "The `LOGIN` static mutex (`http.rs:1207`) is held across `gh auth status`/`login_device` calls ... which blocks other login requests and GET for that time."

**2. An empty hub fails late.** P2c applies Affected-repos rules to every hub intent. A hub with no repos in `repos.json` therefore cannot pass Design. The user accepted this, with the condition "báo rõ trên board" (say so clearly on the board). Today the user only finds out when the Design `report` is rejected (`repos.rs:325`, "missing section Affected repos", or a repo not in `repos.json`). Nothing warns them when they create the task or intent.

**3. A hub has no extension layers.** Mode 1 composes `.dtech-aidlc/agents/<agent>.md` and `.dtech-aidlc/templates/<stage>.md` into the brief (`intent::extension()`, `intent.rs:365`; `artifact::extension_headings`). A hub cannot do the following:
- keep team conventions in a hub layer;
- reuse the extensions an affected repo already has (the plan says "Repo nào đã cài Mode 1 thì extension sẵn có được dùng lại");
- protect those extensions from a `claude -p` agent, which can write in its worktree and "lén thay hướng dẫn cho stage sau" (quietly swap the instructions for a later stage);
- show or edit extensions on the board. `/dtech-aidlc-expand` gives guidance only.

Proposed by the requester (from the plan):
- layer order standard → hub → repo;
- repo layer read from the base commit with `git show <base>:<path>`;
- a shared `core::extension::resolve(stage, layers) -> {inputs, added_headings, revisions}` used by `intent::next` in place of `extension()`;
- the extension revision recorded per stage, with stale marking;
- a `/board/extensions` screen with an Expand wizard;
- `PUT /api/extensions/<layer>/<kind>/<name>`.

Open questions for Design (not answered here):

1. Where are per-stage extension revisions stored: intent state or `runner.json`? Design must justify the choice against the P2b/P2c rules for what each file owns.
2. Revision identity: a hash of each layer file's content, or one hash per stage over all layers? Mode 1 has no revisions today. Does adding them change any Mode 1 output or state?
3. Which "base" commit is used for repo-layer reads once a worktree exists: the commit recorded when the worktree was created, or `origin/<default_branch>` again at each stage? How is the base recorded, so that later stages and the board read the same revision?
4. Which stage becomes stale when an extension changes: only a stage waiting for approval (as the plan says), or also a stage that is running?
5. Is the `/board/extensions` audit list read from the existing `settings-audit.jsonl` or from a separate file?
6. Where is the empty-hub warning shown in the CLI when `start` runs in a hub with no TTY or with `--json`?

## Who

- A tech lead or developer running a hub (Mode 2). They need team-wide agent instructions and template sections, and they want an affected repo's existing extensions to apply without agents being able to tamper with them.
- A new hub user who has not registered a repo yet.
- The maintainer of this repo, who decides scope and every gate.
- Mode 1 users: the brief and validation stay the same. They get a read-only Extensions view.

## Outcome

The P2c defects are fixed first, starting with the secret leak:
- no AI key, token or `GH_TOKEN` value appears in any probe, log or HTTP output;
- a failed probe leaves no child process;
- concurrent AI Tests lose no result;
- deleting a profile never leaves a profile without its key;
- sign-in requests do not block each other.

A hub with no repos warns the user as soon as they create a task or intent, on the board and in the CLI, and points to Settings → Repos. Creation still works. The Design rejection names the same place.

A hub composes extensions in layers: standard → hub layer → repo layer.
- Plan and Design use only the hub layer.
- From Build on, the brief also includes the repo layer of every frozen affected repo. That layer is read from the base commit, never from the working copy.
- The brief lists the paths of each layer.
- Mode 1 behaves exactly as before, through the same shared resolver.
- A heading conflict (between layers, between repos, or with a standard heading), a preamble or an empty file is a validation error. The stage does not run, the board shows the error, and no side wins automatically.
- Each stage records the extension revisions it used. A changed extension marks a pending stage stale.

`/board/extensions` lets a hub user do the following:
- see each agent and template across layers;
- edit and save the hub layer with live validation;
- read the repo layer, with a suggestion to commit;
- preview the composed brief;
- follow an Expand wizard that matches `/dtech-aidlc-expand`;
- see an audit list.

The intent screen shows which extension layer and revision each stage used.

The test suite never touches the real home, keychain, network, `claude` or `gh`.

## Signals of success

All tests use temp dirs, `DTECH_AIDLC_HOME`, the fake keychain, fake claude and fake gh (`tests/fixtures/`), and local `file://` git remotes for base-commit reads. No test calls the real keychain, opens a network connection, or runs the real `claude` or `gh`. `~/.dtech-aidlc/` has the same existence and mtime before and after `cargo test --workspace`.

**P2c fixes (done first, security first)**

1. With GitHub method B and an AI profile that has a key, the AI Test probe output contains none of these values: the AI key, the AI bearer token, `GH_TOKEN`. This holds for the probe's stdout/stderr, the CLI output, the `POST /api/settings/ai/test` body, `ai-tests.json` and the logs. Each value shows only masked (last 4 characters at most). The test uses a fake claude that echoes its env.
2. When the probe's process-status check fails, the child's process group is killed and reaped before the error is returned. A test injects the failure and then finds no leftover process.
3. N concurrent AI Tests on different profiles leave N entries in `ai-tests.json`. A test runs at least 2 in parallel.
4. `delete_profile` saves the config before it deletes the keychain item. If the config save fails, the profile and its key both stay usable. A test injects the save failure.
5. While one sign-in request is waiting on gh (fake gh with a delay), a `GET` of the GitHub status returns without waiting for it. Test.

**Empty-hub guidance**

6. In a hub with zero repos, `dtech-aidlc task new` and `dtech-aidlc start` still create the task or intent (exit 0) and print a warning that contains "Add a repo in Settings → Repos". In a hub with at least one repo, and in Mode 1, there is no warning. CLI tests.
7. In a hub with zero repos, `/board`, `/board/task/<id>` and the New task / Add intent modals show a banner with "Add a repo in Settings → Repos" that links to Settings → Repos. The banner is gone once a repo is added. Covered by a route or asset test plus a manual look.
8. The Design validation error for a missing or empty `## Affected repos`, or for a repo not in `repos.json`, includes "Settings → Repos" in its message. Unit test.

**Two-layer extensions**

9. `core::extension::resolve(stage, layers)` returns `{inputs, added_headings, revisions}`, and `intent::next` uses it. `extension()` is no longer called. In Mode 1, every existing extension test passes unchanged, and the brief for a repo with agent and template extensions is byte-identical to the brief before this change. Tests.
10. In a hub, the Plan and Design briefs include hub-layer extensions and no repo-layer content, even when repo hints exist. The brief lists the hub-layer paths. Test.
11. From Build on, the brief includes the hub layer and then the repo layer of every frozen `repos[]` entry, more specific last. The brief lists each layer's path, per repo. Test with two affected repos.
12. The repo layer is read from the base commit. A test with a local `file://` remote does the following: commits an extension on `origin/<default_branch>`, then changes or deletes that file in the worktree's working copy and commits on the `aidlc/<id>` branch. The brief still shows the base-commit content.
13. Each of these makes `resolve` return a validation error that names the file(s) and heading: the same `## ` heading in two layers, in two affected repos, or matching a standard heading (case-insensitive); a template extension with a preamble; an empty extension file. The stage does not run (no spawn with the fake claude, and `next` reports the error), and the board's intent view shows the message. One test per case.
14. Each completed stage records the extension revisions it used (per layer, per repo). After the hub-layer or base-commit extension changes, a stage waiting for approval is reported stale by `status`/`next` and on the board, the same way a changed artifact is. Test.
15. Where the revisions are stored (intent state or `runner.json`) is stated and justified in the spec, and tests check that location.

**Board `/board/extensions` and API**

16. In a hub, `/board/extensions` has a Hub tab and a Repo tab with a repo select. It lists 7 agents and 6 templates, each with H/R presence badges and a conflict badge. Opening an item shows 4 columns: Standard (read-only), Hub layer (editable), Repo layer (read-only, labelled "edit via commit/PR in the repo — read from base commit"), and the resolved brief preview. Covered by route/API tests for the data plus a manual look.
17. In Mode 1, the screen is read-only: no Save and no write calls. Test.
18. Validation runs live in the editor. Save is disabled while there are errors. After a save, the new revision is shown, and the audit list shows the entry. Covered by an API test plus a manual look.
19. `PUT /api/extensions/hub/<kind>/<name>` behaves as follows:
    - it requires bearer and board Origin (401 / 403, and 421 on a bad Host);
    - it runs the same core validation as `resolve` (400 with the errors, and no file written);
    - on success it writes `<hub>/.dtech-aidlc/agents|templates/<name>.md` and appends one audit line `{layer, kind, name, revision, actor, at}`;
    - `PUT /api/extensions/repo/...` is refused, and the repo is not changed;
    - an unknown kind or name, or a path-traversal name, is rejected.
    One test per case.
20. The Expand wizard modal offers these types: agent instruction, template section, both, none. It also offers a layer choice and a target agent or stage. It shows the existing content and an example, and saves only when the user clicks Save. For the repo layer it offers "Copy suggestion" and the repo path instead of Save. Covered by an asset/route test that confirms no write happens without the click, plus a manual look.
21. On `/board/intent/<id>`, each stage that used extensions shows a badge "ext: hub · <rev>" and/or "ext: repo · <rev>". Clicking a badge opens that stage's resolved brief. Test for the data plus a manual look.

**Build**

22. `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass. P1, P2a, P2b and P2c behaviour is unchanged apart from signals 1 to 21. Every changed earlier test expectation is listed with its reason in the plan's deviations. No new crate dependency, unless Design justifies one.
23. Following the repo convention from P2c's last step, the workspace version is bumped from 2.17.0 and the docs describe the empty-hub warning, the extension layers, `/board/extensions` and the new endpoint.

## Out of scope

- Checks with real tools: the real macOS keychain, real `claude -p` (flags and error text), real `gh auth login --web`, and comparing the UI with `mockup.html`. The user decided "Bạn tự thử sau P2d" (you try it yourself after P2d).
- Anything already done in P2c: AI profiles, GitHub method B (PAT), device-code sign-in.
- Blocking task or intent creation in an empty hub (it only warns).
- Writing repo-layer extensions from the board, and any automatic winner for conflicting headings.
- Deploy and Maintain changes beyond P2d, and PR/CI live status.
- The production misuse risk of `DTECH_AIDLC_FAKE_KEYCHAIN` noted in the P2c test report. It was not part of the user's P2d scope and stays open for the user to decide.
- Plan-wide exclusions: binding outside localhost, more than one user or token, multi-machine sync, per-intent locking.

Constraints for later stages: work on the coordinator's branch (from `feat/v3-p2c-ai-github`); no pushes; do not touch other intents' folders.

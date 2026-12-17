# Intent: v3 P3b: CLI and web app feature parity on one core, PR/CI on board, runner gaps, P3a leftovers (docs/plans/v3-core-app-hub)

## Problem

Source: the user's request "đầu tiên refactor webapp sử dụng leptos + tailwindcss, sau đó filling the gap các tính năng đầy đủ trên CLI và Web App". P3a did the first half (PR #18, branch `feat/v3-p3a-leptos`, stacked on `feat/v3-p2d-extensions`). This intent is the second half. Plan: `docs/plans/v3-core-app-hub/v3-core-app-hub.md`.

The plan's decision 3 says: "cả `dtech-aidlc approve|reject` và `POST /api/intents/<id>/gate` đều gọi cùng một hàm trong `core`". Gates follow that rule. Most other features do not. Five gaps remain.

**1. Logic that lives in the web app, not in core.**
- Settings audit. Core `set_*` functions (`hub::set_general`, `hub::set_workflow`, `ai::upsert_profile`, `github::set_method`, ...) return `Vec<Change>`, and each caller must write the audit itself. The web app does this through its own `audited()` helper (`crates/web/src/monitor/http.rs:545`, 8 call sites). The CLI calls `hub::audit` by hand in `crates/cli/src/admin.rs:79,117,196`. A new caller that forgets this step writes no audit. The plan requires "Mỗi lần lưu ghi audit `{group, key, old, new, actor, at}`".
- GitHub device-code sign-in. The flow state (`struct Flow`, `static LOGIN`, `LOGIN_GEN`, `login_waiter`; `http.rs:1050-1191`) lives in the web crate. The CLI has only `github login`, which runs `gh auth login --web` in the terminal (`github::login_interactive`).
- Composite views are built in HTTP handlers: a task with its intents' stage, status, repos and runner state (`get_hub`, `http.rs:676`); the runner row (`runner_view`, `http.rs:769`); the AI view (`get_ai`, `http.rs:787`); agents with their resolved model (`get_agents`, `http.rs:888`); and the GitHub view (`get_github`, `http.rs:953`). The requester also lists the AI env preview, the unverified-machine warning and the GitHub token expiry warning.
- Login-name validation in `put_github` (`http.rs:1002`) and the repos Check-access orchestration in `post_repos_check` (`http.rs:920`).

**2. The CLI cannot do what the web app can.** Web write routes (`http.rs:264-284`, method table `http.rs:331`) compared with the CLI help (`crates/cli/src/main.rs:12`, `admin.rs:8`):

| Web app | CLI today |
|---|---|
| `PUT /api/settings/general`, `/workflow` | none |
| `PUT /api/settings/repos` (add, edit, delete), `POST /api/settings/repos/check` | `repos` lists only |
| `PUT /api/settings/ai` (upsert or delete a profile) | `ai use/set-key/remove-key/test` only |
| `PUT /api/settings/github` (switch account), `POST /api/settings/github/test` | `github method/set-token/remove-token/login/logout` only |
| `POST/GET/DELETE /api/settings/github/login` (device code) | terminal `gh auth login --web` |
| `GET /api/extensions`, `PUT /api/extensions/hub/<kind>/<name>` | none |
| `POST /api/intents/<id>/retry`, `/run` | none (`hub run` runs the whole queue) |
| `PUT /api/settings/registry` (remove a missing root) | none |
| port (`home::set_port`, `home.rs:285`) | none |

**3. PR and CI are not visible.** Plan, GitHub flow step 4: "Link PR và trạng thái CI của từng repo hiện trên board intent". Step 5: Maintain "đọc trạng thái PR, CI và merge từ GitHub". Board section: "mỗi repo một dòng gồm nhánh, PR, CI". No core code reads PR or CI state today. A search for `pr_url` or `checks` in `crates/core/src` finds nothing related.

**4. Open BRD gaps** (sections "Status and known gaps"):
- `docs/brd/08-runner.md`, AC-RUN-04 ("A real `claude -p` session cannot run gate commands or merge PRs"). The gap reads: "Deny rules written as `Write(path)` are ignored by Claude Code ('only Edit(path)')". The spawn plan still emits both forms (test at `crates/core/src/spawn.rs:295`).
  - **Seen in a real run (2026-12-17, hub `~/hubs/doitsu`, intent `a`).** Claude Code rejected each `Write(...)` rule in `runs/settings.json` with: "Permission deny rule (runs/settings.json): Write(//Users/…/hubs/doitsu/.dtech-aidlc/config.json) is not matched by file permission checks — only Edit(path) rules are. Use Edit(…) instead (Edit rules cover all file-editing tools)." The same message came for all nine protected paths: `config.json`, `repos.json`, `settings-audit.jsonl`, `intents/*/state.json`, `intents/*/runner.json`, `intents/*/runs/settings.json`, `agents/**`, `templates/**`, `extensions-audit.jsonl`. The session then stopped at Plan without doing any work: "Plan is still `pending`, with no `intent.md`, no `report` and no review recorded." So today the runner cannot move an intent at all; this is a blocker for hub mode, not only a hardening gap.
- AC-RUN-05 ("Starting `serve` in no-run mode spawns nothing; stopping `serve` leaves no `claude` child"). Two gaps block it: "Starting `serve` spawns `claude -p` immediately for queued intents (seen in a real run)" and "Stopping `serve` leaves the child `claude` running". BRD 08 also leaves a question open: "should the runner auto-start on `serve`, or only on Run?"
- `docs/brd/12-extensions.md`, AC-EXT-05 ("A symlinked `agents/` folder cannot redirect a hub write"). The gap reads: "`save_hub` checks only the `.dtech-aidlc` prefix; a symlinked `agents/` or `templates/` inside it passes".
- `docs/brd/11-ai-profiles.md`: "Keychain code is unix-only" (NFR-COM-01). `docs/brd/10-github.md`: "GitHub status pill missing from the top bar" (NFR-USE-01).

**5. P3a leftovers and red CI.** From `.dtech-aidlc/intents/v3-p3a-web-app-on-leptos-ssr-hydrate-and/review.md` and `test-report.md`:
- major: `crates/web/src/monitor/server.rs:240-249` sets no write timeout on connections. The old server had a 1 s timeout.
- minor:
  - Responses that hyper writes itself (400 and 431) lack the security headers (`server.rs:242-249`).
  - Over-cap connections each spawn an unbounded `write_busy`, and the 503 is sent without draining the request (`server.rs:230-232`).
  - `crates/web/build.rs:44-48` embeds a partial site when `pkg/` holds any one of `.js`, `.wasm` or `.css`.
  - The `CssStyleDeclaration` web-sys feature is enabled but unused.
  - The CI `site` job downloads tools without checksums.
  - The Trusted Types workaround depends on internal Leptos behaviour (`app/mod.rs:19-26`; mitigated by tests).
  - The Monitor Tokens tile shows `-0` (`compact`, `crates/web/src/app/format.rs:140`).
- Not checked in P3a: parts of AC12 (timezone switch, repo picker, wizard Save, artifact dialog, GitHub and AI Test), and the AC13 visual match.
- CI legs red since P2d. The same failures occur on base `d4e1aa8`, run https://github.com/doitsu2014/my-aidlc/actions/runs/49982286659.
  - `build-test (windows-latest)` fails at Build: "`dtech-aidlc-core` does not compile on Windows (`std::os::unix` in `crates/core/src/keychain.rs:34`, plus `.mode()` calls)". This leg is required.
  - `build-test (ubuntu-latest)` fails at Test: `runner_loop::tests::wait_probe_kills_on_error` ("group ... still alive", `runner_loop.rs:590`).

Proposed by the requester (recorded, not decided here): move the items in gap 1 into core; make each `set_*` audit itself; add the listed CLI commands; show the PR link and CI status per repo on the board and in CLI `status`; and for AC-RUN-04, use `Edit(path)` deny rules.

Open questions for Design:
1. Who is the audit `actor` when the CLI writes and when the web app writes? Today it is always `"local"` (`hub.rs:123`).
2. Which CLI shape does device sign-in take: print the code and URL, then wait? Can the CLI and web flows share one in-progress flow, or does each process have its own?
3. How is PR/CI state read: `gh pr view`/`gh pr checks` on demand, or cached? How fresh must the board be? What does Mode 1 show?
4. AC-RUN-05: does `serve` start the runner only on Run (BRD 08 open question)?
5. Windows: compile-only (keychain and process groups stubbed or refused), or a working Windows build?

## Who

- Hub (Mode 2) users who prefer a terminal or a script. Today they must open the web app for repos, general and workflow settings, extensions, and AI profiles.
- Board users. They need the PR link and CI status per affected repo without leaving the board.
- Anyone running `serve` with queued intents (AC-RUN-05), and anyone relying on deny rules to stop an agent (AC-RUN-04).
- Contributors on Windows and Linux, who see red CI on every PR.
- Asked by, and every gate decided by, the maintainer of this repo.

## Outcome

- Each feature has one core function. The web app and the CLI are thin callers of it.
- Every hub setting write is audited by core, whichever caller made it.
- The CLI can do everything the web app can: every setting, the device-code sign-in, extensions, intent retry and run, registry remove, and port.
- The board and `dtech-aidlc status` show each affected repo's PR link and CI status.
- AC-RUN-04, AC-RUN-05 and AC-EXT-05 hold, and BRD 08 and 12 no longer list them as gaps.
- Every P3a review finding is either closed or explicitly accepted by the user.
- CI is green on every leg.

## Signals of success

1. **Parity table.** The spec holds a table. Each row maps a web route and method, its CLI command and the core function both call. Every row in the gap 2 table has a CLI command. A test or check fails when a web write route has no matching row.
2. **One function per feature.** For each row in the table, the web handler and the CLI command call the same named core function. Each moved item has a core test: the device-login flow, the composite views (task detail, runner row, AI view with env preview and unverified-machine warning, agents' resolved model, GitHub view with expiry warning), login-name validation and repos Check access. `http.rs` no longer holds `struct Flow`, `static LOGIN` or the composite-view assembly.
3. **Audit in core.** A core test calls each setting write (general, workflow, repos add, edit and delete, AI upsert, delete, active and key, GitHub method, token and switch, extensions save, registry remove, port) and finds one audit line per change in `settings-audit.jsonl`. No secret value appears in those lines. The web `audited()` helper and the CLI's manual `hub::audit` calls are gone.
4. **CLI commands work.** Each new command (settings general and workflow; repos add, edit, delete and check; ai profile upsert and delete; github switch and test; extensions list, show and save; intent retry and run; registry remove; port) has a CLI test. Each test checks the exit code, `--json` output and the resulting file state. Each command is listed in `dtech-aidlc help`.
5. **Device login from the CLI.** With a fake `gh`, a CLI command starts device sign-in, prints the code and URL, waits, and reports success, expiry or cancel. A test covers each outcome.
6. **PR and CI visible.** With a fake `gh`, a hub intent with two affected repos shows one row per repo: branch, PR link and CI status (pending, pass or fail). It shows them on `/board/intent/<id>` (route or API test) and in `dtech-aidlc status <id>` (CLI test, text and `--json`). A repo with no PR shows "no PR" and no error.
7. **AC-RUN-04.** The spawn settings contain no `Write(path)` deny rules, and every path-deny rule uses the form current Claude Code honours. A unit test checks the generated settings. A real runner session on a hub produces none of the "is not matched by file permission checks" messages and completes the Plan stage (writes `intent.md` and reports). A manual run with real `claude -p`, recorded in the test report, shows that a gate command and `gh pr merge` are refused.
8. **AC-RUN-05.** Tests with the fake claude show two things. Starting `serve` with queued intents in no-run mode spawns no child. Stopping `serve` (SIGTERM and Ctrl-C) leaves no child process from the runner's process groups.
9. **AC-EXT-05.** A test with a symlinked `.dtech-aidlc/agents/` (and `templates/`) pointing outside the hub makes `save_hub` refuse the write. Nothing is written outside the hub.
10. **P3a findings.** Each finding in the P3a `review.md` has a line in this intent's test report: closed (with the test or probe) or accepted by the user (with the reason). At minimum:
    - a slow-reader probe shows the connection closed by a write timeout;
    - `compact(-0.0)` prints `0` (unit test);
    - `build.rs` refuses a partial `pkg/` (test);
    - the unused `CssStyleDeclaration` feature is removed.
11. **CI green.** On the P3b PR, every `build-test` leg (macOS, Windows, Ubuntu) and every `site` leg pass. `runner_loop::tests::wait_probe_kills_on_error` passes on Ubuntu. Run links go in `review.md`.
12. **Build.** `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass. The `/api` contract from P3a stays the same, except for added routes, which the spec lists. The workspace version is bumped from 2.18.0. BRD 08, 10, 11 and 12 "Status and known gaps" are updated.

## Out of scope

- Changes to the gate model, or new gate commands. Gates already share one core function.
- Writing repo-layer extensions from the CLI or the board (P2d rule: edit via commit or PR in the repo).
- Merging PRs or acting on CI from the board (read-only status). Maintain-stage automation beyond reading PR and CI state.
- A full native Windows experience beyond what the open question on Windows decides.
- AC13 visual match with `mockup.html`, and the leftover manual AC12 items. These stay human checks, unless the user asks to fold them in.
- Binary size (35.4 MB against the plan's 25 MB soft budget): a note, not a target.
- Plan-wide exclusions: binding outside localhost, multiple users or tokens, multi-machine sync, per-intent locking.

Open questions on scope (for the user at this gate):
- **Size.** This intent bundles four separable pieces: (a) core move and CLI parity, (b) PR/CI tracking, (c) runner, extension and CI-platform fixes, and (d) P3a leftovers. Should it be split? A natural split: P3b covers (a), (c) and (d); a separate P3c covers PR/CI on the board and in `status`. (c) and (d) unblock a green CI for PR #18 and could also go first.
- **CI before or after parity.** Should the red Windows and Ubuntu legs be fixed first, on top of P3a? PR #18 is red until they are.
- **Branching.** Stack on `feat/v3-p3a-leptos` (PR #18), or wait for P2d and P3a to merge to `main`?

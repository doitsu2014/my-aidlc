# Intent: v3 P2c: P2b fixes, AI profiles (Settings -> AI), GitHub PAT in keychain + device-code UI (docs/plans/v3-core-app-hub)

## Problem

Source: plan `docs/plans/v3-core-app-hub/v3-core-app-hub.md` (decided 2026-12-16), sections "AI endpoint, key và model cho `claude -p`", "GitHub auth quản lý trên hub", "Repo do AI chọn" and "Settings", plus `architecture.html` and `mockup.html`. Parent: P2b (`v3-p2b-runner-spawns-claude-p-worktrees`, version 2.16.0, branch `feat/v3-p2b-runner`, at Deploy).

P2b's runner spawns `claude -p` with an env built from scratch, but **there is no way to say which AI backend or model it uses**. The plan says the hub spawns "không có người ngồi trước terminal, nên phải cấu hình sẵn cho nó: gọi model qua đâu, xác thực bằng gì, và dùng model nào" ("no one is at a terminal, so it must be set up ahead: where to call the model, how to authenticate, which model"). Today:

- A hub can only use the machine's Claude Code login. A team with an Anthropic API key or a company gateway (for example LiteLLM) cannot run a hub. P2b intent: "P2b spawns with today's `agents` model config."
- An alias like `sonnet` cannot be mapped to a gateway's model name, and the board and state record only the alias, not the real model id. The plan wants the "model id thật" for cost comparison.
- GitHub works only through the machine `gh` login (method A). The plan recommends method B (a fine-grained PAT limited to the hub's repos) "khi agent chạy tự động". Sign-in for method A needs a terminal (`dtech-aidlc-app github login`); the board shows no device code.

P2b also left known defects (`test-report.md`, "Known non-blocking review nits" and "Minor observations"). The user decided "Sửa đầu P2c":

1. Runner `awaiting_approval` can flap with `queued` on a stale `run.stage`, rewriting `runner.json` about twice a second.
2. `recover()` matches the claude binary as a substring of the `ps` command, so on pid reuse it could kill the user's own `claude` process.
3. No panic guard on the runner thread, and `std::env::vars()` (`crates/app/src/main.rs:103`, `crates/app/src/monitor/mod.rs:36`) panics on a non-UTF-8 env variable.
4. A `queued` intent that only needs to move to `awaiting_approval` waits for a free `max_parallel` slot.
5. If `runner::enqueue` fails inside `task::add_intent`, the intent is left outside its task.
6. `task new` prints an empty `description: ` line; `github logout --user bob` for a non-active account writes audit `old: bob`, which is the logged-out login, not the active one.
7. P2b applied Affected-repos rules only to hub task intents. A plain `start` intent in a hub, when Run, reaches Build and is blocked with "no affected repos frozen". User decision: "Áp cho mọi intent trong hub" (apply to every intent in a hub).

Proposed by requester (coordinator, from the plan): AI profiles of kind `machine` / `apikey` / `endpoint` in `config.json -> ai` with secrets in the OS keychain; alias -> model id mapping passed as `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU}_MODEL`; a Test button; CLI `dtech-aidlc-app ai ...`; GitHub method B with `GH_TOKEN` and an in-process git credential helper; a board device-code flow over `gh auth login --web`.

Open questions for Design (not answered here):

1. Env var names. The plan says names "phải được đối chiếu lại với tài liệu Claude Code lúc làm". Does Claude Code read an env var for the `fable` alias? If a name cannot be verified, keep all names in one table in code and note it.
2. Linux keychain: `secret-tool` (libsecret CLI) or another way, with no new dependency? What if neither keychain tool exists (hub refuses B and non-machine profiles with a clear message?).
3. The Test button for a profile: what counts as "a minimal request with exactly the runner env" (a tiny `claude -p` call per mapped model, or a direct HTTP call)? How are "no permission" and "model not found" told apart?
4. Recover identity: what process identity is recorded at spawn (start time from `ps -o lstart`, argv0) and how is it compared on restart?
5. Affected repos for every hub intent: P2a/P2b tests that report Design in a hub with plain `intent::start` must change. Which fixture gets a default `## Affected repos` and `repos.json` entry?
6. Device code: how is the code parsed from `gh auth login --web` output, and what happens if the board tab closes mid-flow or two flows start?
7. PAT expiry: GitHub returns it in the `github-authentication-token-expiration` response header for fine-grained PATs. Is that the source, and what shows when it is unknown?

## Who

- A developer or tech lead running a hub (Mode 2) whose Claude access is an API key or a company gateway, or who wants agents limited to the hub's repos with a PAT.
- The maintainer of this repo, who decides scope and every gate.
- Mode 1 users: no change (no AI tab, no GitHub tab).

## Outcome

The P2b defects are fixed first, so the runner is quiet, safe on restart and pid reuse, and any intent in a hub can run from Plan to Deploy without blocking on missing repos.

In a hub, Settings -> AI lists AI profiles. The user picks the active one, enters a key or token that goes only into the OS keychain, maps aliases to model ids, and checks it with Test. Every spawned stage uses the active profile's env (and nothing inherited from the shell), keeps that profile for the whole stage, and records the profile and the real model id. The board shows them. A bad profile blocks the stage with a clear message.

Settings -> GitHub offers method B: paste a fine-grained PAT, Test, Save, Replace, Remove, see an expiry warning and the required permissions. Agents get the token only through their process env. Method A gains a Sign in button that shows the device code and link on the board.

No secret ever reaches a file, log, telemetry, audit, worktree, `.git/config` or `.claude` settings. The test suite never touches the real keychain, network, home, `claude` or `gh`.

## Signals of success

All tests use temp dirs, `DTECH_AIDLC_HOME`, fake claude and fake gh (`tests/fixtures/`), and a fake keychain. No test calls the real keychain (`security`, `secret-tool`), opens a network connection, or runs the real `claude` or `gh`. `~/.dtech-aidlc/` keeps the same existence and mtime before and after `cargo test --workspace`. A grep of the temp hub, worktrees, logs, telemetry DB and `settings-audit.jsonl` after the secret tests finds no test secret value.

**P2b fixes (done first)**

1. With a stale `run.stage` and the current stage `ready` at a human gate, the runner writes `runner.json` once and stays `awaiting_approval` over many ticks (test counts writes or mtime changes over at least 5 ticks).
2. `recover()` kills a child only when argv0 equals the configured claude path exactly (and its recorded identity matches, per Design). Test: a foreign process whose command line contains the claude path as a substring, or that reuses the pid, is not signalled.
3. A panic inside one runner tick does not stop the runner thread; later ticks still run (test with an injected panic). An env with a non-UTF-8 variable does not panic `serve` or the runner; the variable is skipped (unit test with `OsString`).
4. With `max_parallel = 1` and one intent `running`, a second `queued` intent whose stage is `ready` at a human gate moves to `awaiting_approval` on the next tick. Test.
5. When enqueue fails in `task::add_intent`, the intent is either in the task and queued, or not created at all; never in neither. Test with an injected enqueue failure.
6. `task new "X"` with no description prints no `description:` line (or prints `description: none`). `github logout --user bob` while alice is active writes an audit line whose fields name the logged-out account correctly and do not claim bob was the active account. Tests.
7. A plain `dtech-aidlc start` intent in a hub gets the Mode 2 spec template with `## Affected repos`, its Design `report` is checked like a task intent, and approval freezes `repos[]`. A plain hub intent Run with the fake claude reaches Build with worktrees and never blocks with "no affected repos frozen". Every changed P2a/P2b test expectation is listed with its reason in the plan's deviations or the test report.

**AI profiles**

8. `config.json -> ai` holds `active` and `profiles` of kind `machine`, `apikey` or `endpoint` (with `base_url`, `auth` bearer|apikey, `models` per alias, `default_model`). It never holds a secret. A hub with no `ai` key behaves as `machine`. Unit tests.
9. Validation rejects: a `base_url` that is not `https://` (except `http://localhost` and `http://127.0.0.1`), an unknown alias in `models`, a malformed model id, an `active` naming no profile. Unit test per case.
10. A key set by `PUT /api/settings/ai` or `dtech-aidlc-app ai set-key <p>` is stored through the keychain seam under service `dtech-aidlc-hub/<hub-id>/ai/<profile>`. `GET` returns only the last 4 characters. `remove-key` deletes it. Tests with the fake keychain.
11. The fake claude's recorded env for a spawned stage holds exactly: for `machine`, no `ANTHROPIC_*` variable; for `apikey`, `ANTHROPIC_API_KEY`; for `endpoint`, `ANTHROPIC_BASE_URL` plus `ANTHROPIC_AUTH_TOKEN` or `ANTHROPIC_API_KEY` per `auth`; plus `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU}_MODEL` for each mapped alias. No `ANTHROPIC_*` or `CLAUDE_CODE_*` value from the parent env survives. Env var names live in one table in code. Test per kind.
12. An agent set to `inherit` runs with the profile's `default_model`. The intent state records `ai_profile` and the concrete model id for each stage, and `/board/intent/<id>` shows both. Test.
13. Changing the active profile while a stage runs does not change that stage's recorded profile or env; the next stage uses the new one. Test.
14. A missing key, a keychain error or an unknown profile makes the stage `blocked` with a message naming the profile and the problem, before any spawn. A stage that fails on auth uses the existing repair limit and is not retried forever. Test.
15. The Test button (`POST`) and `dtech-aidlc-app ai test <p>` run through the same env builder as the runner and report per mapped model: ok, no permission or model not found, plus latency. It is the only AI network path; saving never calls the network. Test with the fake claude or a fake network seam asserting the env passed equals the runner env.
16. Settings -> AI shows profiles (name, kind, endpoint, masked key, last Test result, Set active), an add/edit form per kind, the alias table and default model, a masked preview of the spawn env (secret values shown as last 4 only), a warning beside the key field recommending a hub-only key, and a warning when the active profile is `machine` and Claude Code is not logged in. Settings -> Agents shows a "Resolved model" column. Route tests plus a manual look.
17. `dtech-aidlc-app ai status|use|set-key|remove-key|test` work from the terminal with `--json` output. CLI test.
18. Each AI settings change appends one audit line (`ai · active · a -> b`, `ai · <p> · key replaced`, `ai · <p> · models.<alias> · old -> new`) with no secret value. `PUT /api/settings/ai` requires bearer and board Origin (401 / 403, 421 on bad Host). Tests.

**GitHub method B**

19. `config.json -> github.method` is `A` (default) or `B`. With B, a PAT saved through `PUT /api/settings/github` or `dtech-aidlc-app github set-token` goes into the keychain seam under `dtech-aidlc-hub/<hub-id>` (exact key per Design); `GET` returns only the last 4 chars; `remove-token` deletes it. Tests with the fake keychain.
20. Settings -> GitHub for B shows Test, Save, Replace, Remove, the required permissions checklist (Contents RW, Pull requests RW, Metadata R, Checks R, Actions R), the expiry date when known, and a warning when expiry is 7 days or less away. Test with fake gh/network seam for the warning; manual look for the layout.
21. With B, a spawned stage's recorded env has `GH_TOKEN`, and `git push` from a worktree authenticates through a credential helper that lives only in the process. After a Build/Deploy run with the fake claude, no worktree file, `.git/config` or settings file contains the token. Test.
22. Check access uses the active method's credential (B: the PAT). Test with the fake gh recording the env it got.
23. Auth changes append audit lines (`github auth: method A -> B, account <login>`, `token replaced`, `token removed`) with no token value. Test.

**Device-code sign-in (method A)**

24. The board Sign in button starts `gh auth login --web` in the background through the gh seam, shows the one-time code and the `github.com/login/device` link, polls until gh exits, then refreshes the account status. A failure or timeout shows an error and leaves no gh process running. Test with a fake gh that prints a device code and exits after a delay; route requires bearer and Origin.

**Build**

25. `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass. P1, P2a and P2b behaviour is unchanged apart from signals 1 to 7. No new crate dependency unless Design justifies it.

## Out of scope

- **P2d follow-up:** two-layer extensions (hub layer and repo layer, base-commit reads, revisions and stale), the `/board/extensions` screen and the Expand wizard.
- Amazon Bedrock and Google Vertex profile kinds; cost budgets or limits inside the hub (set them at the Console or gateway).
- GitHub App and GitHub Enterprise Server.
- PR and CI live status from GitHub beyond P2b placeholders; Deploy and Maintain changes.
- Plan-wide exclusions: bind outside localhost, more than one user or token, multi-machine sync, per-intent locking.

Constraints for later stages: stay on branch `feat/v3-p2b-runner` (or a branch from it, per the coordinator); no pushes; do not touch other intents' folders.

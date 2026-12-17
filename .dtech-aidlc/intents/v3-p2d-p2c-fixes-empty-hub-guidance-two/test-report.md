# Test report: v3 P2d: P2c fixes, empty-hub guidance, two-layer extensions + /board/extensions

Tested at HEAD `5d9ae6a` (branch `feat/v3-p2d-extensions`, commits `d691b9f..HEAD`, 21 commits). Run by the tester; the Proof in plan.md was re-run, not quoted.

## Commands run

| # | Command | Exit | Result |
|---|---|---|---|
| 1 | `ls -d ~/.dtech-aidlc` (before) | 1 | `No such file or directory` |
| 2 | `cargo test --workspace --locked --no-fail-fast` | 0 | 21 result lines, 381 passed, 0 failed, 0 ignored |
| 3 | `ls -d ~/.dtech-aidlc` (after tests) | 1 | `No such file or directory` (not created) |
| 4 | `cargo clippy --workspace --locked --all-targets -- -D warnings` | 0 | clean |
| 5 | `cargo build --workspace --locked` | 0 | finished |
| 6 | `cargo run -q -p dtech-aidlc -- --version` | 0 | `dtech-aidlc 2.18.0` |
| 7 | `ls -d ~/.dtech-aidlc` (after clippy, build and ~60 single-test runs) | 1 | still absent |
| 8 | Single-test runs, `cargo test --locked --workspace <name>`, about 55 names (listed per AC below) | 0 each | each prints `test ... ok` |
| 9 | `cargo test --locked -p dtech-aidlc-app --test serve` x5; `cargo test --locked --workspace hub_startup` x3 | 0 | 5 of 5 serve runs `11 passed`; `hub_startup_line` and `hub_startup_runner_line` ok 3 of 3 |
| 10 | `grep -rn "security \|secret-tool\|api.github.com" tests crates --include='*.rs'` | 0 | 13 matches, all in `crates/core/src/keychain.rs` |
| 11 | `grep -rnE 'Command::new\("(claude\|gh)"\)' tests crates --include='*.rs'` | 1 | no match |
| 12 | `grep -n "fn extension(" crates/core/src/intent.rs` | 1 | no match |
| 13 | `git diff d691b9f -- Cargo.lock` | 0 | only three `version = "2.17.0"` to `"2.18.0"` lines |
| 14 | `grep -n '^version = "2.18.0"' Cargo.toml`, `grep -n "2.18.0" CHANGELOG.md`, runbook and cheatsheet greps | 0 | see AC24 |
| 15 | `git rev-list --count d691b9f..HEAD`; `git log d691b9f..HEAD --format=%B \| grep -c '^Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>$'`; same with `'^Co-Authored-By:'` | 0 | 21, 21, 21 |
| 16 | `git diff --name-only d691b9f..HEAD \| grep -c '^.dtech-aidlc/intents'`; `git status --short`; `git branch -vv`; `git rev-parse --abbrev-ref '@{u}'` | 0 / 0 / 0 / 128 | 0 intent files committed; intents untracked; branch has no upstream |
| 17 | Read `ext.js`, `app.css`, `extension.rs::save_hub`, `tests/hub.rs`, `tests/runner.rs` and `http.rs` test bodies for the ACs below | n/a | evidence cited per AC |

Not run: the UI in a browser, real keychain, real `claude -p`, real `gh` (see Gaps). No background process of mine is left running. The `dtech-aidlc monitor` and `dtech-aidlc-mcp` processes seen in `ps` were started before this session.

## Results

- Build: pass (exit 0). Clippy with `-D warnings`: pass (exit 0).
- Full suite: 381 passed, 0 failed, 0 ignored (21 result lines, includes `mode1_extension_golden`).
- Hermetic home: `~/.dtech-aidlc` absent before and after the whole run (test, clippy, build, single-test runs).
- Flakiness: `serve` test binary 5 of 5 pass; `hub_startup_line` 3 of 3 pass (plus the full run). The port race the builder saw once did not reproduce (see Gaps).
- AC verdicts: 39 pass, 0 fail, 0 not checked at the automated level. The manual parts of AC7, AC16, AC18, AC20 and AC21 are not checked (UI look). Counted rows: AC0 to AC12 (13) + AC1b, AC5b (2) + AC12b (1) + AC13a-g (7) + AC14 to AC18 (5) + AC19a-f (6) + AC20 to AC24 (5) = 39.

## Acceptance criteria check

Test names below are the real names from the run; each was re-run alone and printed `ok`.

| AC | Verdict | Evidence |
|---|---|---|
| AC0 | pass | Home absent before and after (commands 1, 3, 7). Grep for `security \|secret-tool\|api.github.com`: 13 matches, all in `crates/core/src/keychain.rs` (lines 2, 13, 40, 85, 97, 108, 125, 128, 150, 152, 178, 180, 214). Code that runs: `run("secret-tool", ...)` at 125, 150, 178 (the Linux backend; macOS `security` is reached through `Command::new(bin)` at keychain.rs:53, `bin` set by `Keychain::detect`). Comment, doc or error-string only: 2, 13, 40, 85, 108, 128, 152, 180, 214 (the last is an assert on the error text). No `Command::new("claude")` or `Command::new("gh")` anywhere. `Command::new(&tools.claude)` (runner.rs:307, 478) and `Command::new(bin)` (github.rs:26) take a path that tests point at the fakes. Other `Command::new` hits are `id`, `pgrep`, `mkfifo` and the project's own binaries. All tests set `DTECH_AIDLC_HOME` to a temp dir. |
| AC1 | pass | `ai_test_masks_every_secret` (tests/runner.rs:1010 to 1059, PAT `ghp_TESTSECRET0000000000001`, key `sk-TESTSECRET000000000002`, bearer `bt-TESTSECRET0000000003`, fake claude `probe-env`; asserts no value in `detail`, `holds(&fx.hub, ...) == None` over the whole hub dir so `ai-tests.json`, `runs/` and `ai-test/` are covered), `ai_test_route_masks` (HTTP), `ai_test_cli_masks` (`ai test <p> --json` stdout and stderr), `ai_test_error_equals_block`. All ok. Failed on unfixed code: plan.md Proof records `cargo test --locked -q -p dtech-aidlc --test runner ai_test_masks_every_secret` failing at `tests/runner.rs:1030:17` with `ghp_TESTSECRET0000000000001 in detail: GH_TOKEN=ghp_...`; it passes now. I did not re-create the unfixed code (no product-code edits allowed); I rely on the recorded run. |
| AC1b | pass | `util::tests::mask_secrets_policy` ok (empty secret ignored, short secret becomes `****`, longest nested secret masked whole). |
| AC2 | pass | `runner::tests::wait_probe_kills_on_error` ok. |
| AC3 | pass | `ai_tests_json_keeps_concurrent_entries` ok (20 rounds, barrier, both keys present). |
| AC4 | pass | `ai::tests::delete_profile_save_failure_keeps_key` ok (read-only dir: `Err`, config and fake keychain item kept) and `ai::tests::delete_profile_orphan_audited` ok. |
| AC5 | pass | `monitor::http::tests::login_lock_not_held_across_gh` ok. Source (http.rs:3467 to 3480) asserts GET login `idle` in under 1 s, GET github in under 1 s, second POST 409 `sign_in_running` in under 1 s, `!a.is_finished()` after each, then 200 with `AB12-CD34`. Failed on unfixed 2.17.0 `post_login`: plan.md Proof records `cargo test --locked -q -p dtech-aidlc-app login_lock_not_held_across_gh` failing at `crates/app/src/monitor/http.rs:3318:13`, `GET login took 3.136152417s`. Fixed code passes. |
| AC5b | pass | `monitor::http::tests::login_delete_cancels_start` ok (DELETE at 300 ms returns 200 in under 1 s, POST thread gets 409 `sign_in_cancelled`, GET `idle`, `gh.active` absent after 3 s). |
| AC6 | pass | `empty_hub_warns_on_stderr` (tests/hub.rs:735 to 770): `task new`, `start`, `start --task`, each plain and `--json`, exit 0 with stderr containing `Add a repo in Settings → Repos`; `--json` keys equal to the 1-repo run; no `warning` with 1 repo and in Mode 1. |
| AC7 | pass (automated); manual not checked | `monitor::http::tests::hub_js_empty_hub_banner` ok (string and call-site checks for the banner text, `/settings#hub-repos`, `repoBanner([])` and `repoBanner(rs.repos \|\| [])`). The visual banner on `/board`, task page and both modals was not looked at. |
| AC8 | pass | `intent::tests::affected_errors_name_settings` ok (missing, empty and `ghost` cases name `Settings → Repos`; freeze at approve returns 409 `affected_repos_invalid`; the plan documents the legacy no-revision call form used for the freeze case, same assertion). |
| AC9 | pass | `grep -n "fn extension(" crates/core/src/intent.rs` prints nothing. `mode1_extension_golden` ok (tests/intent_flow.rs:240; 2.17.0 `next --json` golden, no `extensions` key in Mode 1 `state.json` after `report`, and the both-files-bad case with a `[0xff, 0xfe]` agent file and a template with a preamble). Unchanged Mode 1 suites ok in the full run: `mode1_next_unchanged`, `extension_file_errors_are_visible`, `template_extension_validation_rejects_malformed_or_duplicate_sections`, `extensions_are_project_scoped_and_report_reads_them_fresh`, `all_six_stages_compose_their_matching_extension`, `agent_review_is_revision_bound_attributed_and_rejects_stale_evidence`. |
| AC10 | pass | `intent::tests::hub_plan_design_layers` ok. |
| AC11 | pass | `intent::tests::hub_build_layer_order` ok (order standard, hub, `a`, `b`; layers with `repo` and `base`; agent entries with `text`). |
| AC12 | pass | `intent::tests::base_pinned_across_origin_commits` ok (`repos[0].base` unchanged after the remote `main` moved; `next` shows `## Base`, not `## Later`). |
| AC12b | pass | `extension::tests::invalid_base_runs_no_git` ok (loops `--output=<tmp>`, `HEAD`, 39-char and 40-char uppercase strings, extension.rs:859) and `intent::tests::record_bases_refuses_invalid` ok (intent.rs:1577); both expect `invalid base commit in state.json` and no file created. |
| AC13a | pass | `extension::tests::hub_repo_duplicate_case_insensitive` ok. |
| AC13b | pass | `extension::tests::repo_repo_duplicate` ok. |
| AC13c | pass | `extension::tests::hub_heading_matches_standard` ok. |
| AC13d | pass | `extension::tests::hub_preamble` ok. |
| AC13e | pass | `extension::tests::hub_empty_files` and `extension::tests::repo_empty_file` ok. |
| AC13f | pass | `ext_conflict_blocks_build_spawn` (tests/runner.rs; no `calls/3`, `blocked`, reason `extensions invalid:` ... `## Extra`) and `monitor::http::tests::intent_get_extension_error` (status 200, `extension_error`) ok. The plan notes the `runner.json` `stage` stays at the previous run's stage; the test asserts the intent's stage instead. |
| AC13g | pass | `ext_conflict_blocks_plan_spawn` ok (no call dir, `blocked`, message names hub file and heading). |
| AC14 | pass | `intent::tests::ext_stale_after_hub_edit` ok; `monitor::http::tests::stale_revision_on_ext_change` ok (409 `stale_revision`); `monitor::http::tests::stale_revision_board` ok; `agent_review_is_revision_bound_attributed_and_rejects_stale_evidence` ok; `intent::tests::status_tolerates_ext_error` ok. Test-first check recorded in the plan (forcing `ext_stale` to `false` fails the test). |
| AC15 | pass | `intent::tests::ext_revisions_in_state_only` ok (`ext:fnv1a64:` revision in `state.json`, no `extensions` key in `runner.json`, key kept after approve). |
| AC16 | pass (automated); manual not checked | `monitor::http::tests::extensions_list_hub` ok (7 agent and 6 template items, `hub.present`, per-repo flags, `conflict`, detail with `source: origin/main`, `base`, `preview`). The 4-column layout and the "edit via commit/PR in the repo" label were not looked at. |
| AC17 | pass (automated); manual not checked | `monitor::http::tests::extensions_mode1_read_only` ok (`/api/extensions` `mode: "repo"`, PUT 404, nothing written); `pages_and_top_nav` ok (`/extensions` 200 in Mode 1, 404 in a hub); `ext_js_mode_gates_save` ok (Save built only when `mode === 'hub'`). |
| AC18 | pass (automated); manual not checked | `monitor::http::tests::ext_put_invalid` ok (dry run returns 200 with non-empty `errors`, no file, no audit line); `ext_put_writes_and_audits` ok (real PUT returns `revision`, `audit[0]` has it). "Save disabled while errors exist" was not looked at. |
| AC19a | pass | `ext_put_auth_origin_host` ok (401, 403, and 421 for a bad Host, the answer the user chose in the spec). |
| AC19b | pass | `ext_put_invalid` ok (400 `extension_invalid`, bytes and audit file unchanged). |
| AC19c | pass | `ext_put_writes_and_audits` ok (one audit line, keys `layer, kind, name, revision, actor, at`). |
| AC19d | pass | `ext_put_repo_refused` ok (403 `repo_layer_read_only`, clean `git status --porcelain`). |
| AC19e | pass | `ext_put_paths` ok (404 for `skill/x`, `agent/evil`, `agent/..%2F..%2Fconfig`; 405 for the 6-segment path; symlinked `templates` dir gives 409 `extension_unsafe`; nothing written; no audit line). |
| AC19f | pass | `ext_put_caps_and_revision` ok (413 over 64 KiB, 400 field `content` over 32 KiB, 409 `stale_revision`, empty content deletes and audits `revision: null`). |
| AC20 | pass (automated); manual not checked | `ext_js_wizard_shape` and `ext_js_mode_gates_save` ok. My reading of `crates/app/src/monitor/assets/ext.js`: the `'PUT'` literal occurs once (line 24, inside `putExt`; lines 22 and 80 are comments). `putExt` has three callers: `schedule()` (line 85, `dryRun = true`, editor only), `save()` (line 103, editor Save), and the wizard (line 269, inside the `onclick` of the wizard Save button, built only when `W.layer === 'hub'`). The repo layer gets no Save button. The wizard has no dry run. "Copy suggestion" for the repo layer was covered by the asset test, not by sight. Manual look not done. |
| AC21 | pass (automated); manual not checked | `monitor::http::tests::intent_stage_extensions_route` ok (stage rows carry `extensions.hub`, `repo` null; `/api/intents/<id>/extensions/plan` has `preview` and `changed: false`); `hub_js_ext_badges` ok. Badge `ext: hub · <rev>` opening the brief was not clicked. |
| AC22 | pass | `spawn::tests::settings_denies` ok (Edit and Write deny entries for `agents/**`, `templates/**` and `extensions-audit.jsonl` in every stage). |
| AC23 | pass | Command 2 (381 passed, exit 0) and 4 (clippy exit 0). `git diff d691b9f -- Cargo.lock` shows only the three version lines (2.17.0 to 2.18.0 for `dtech-aidlc`, `dtech-aidlc-app`, `dtech-aidlc-core`); no new `[[package]]`. The plan lists the changed earlier expectations in Build deviations (steps 13 and 18). |
| AC24 | pass | `Cargo.toml:6` `version = "2.18.0"`; `CHANGELOG.md:5` `## 2.18.0`; `--version` prints `dtech-aidlc 2.18.0`; runbook lines 296, 298, 300 and cheatsheet lines 107, 109, 110, 111, 114 match; `docs/runbook.md:304` is `**Save is stricter than next.**` with the hub-Save-vs-`next` explanation. |

Other items from the stage brief:

- Commit trailers: 21 commits, 21 lines equal to `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`, 21 `Co-Authored-By:` lines in total, so each commit has exactly one. Pass.
- Nothing under `.dtech-aidlc/intents` is committed in `d691b9f..HEAD` (0 files); the intent folders are untracked. Pass.
- No push: `feat/v3-p2d-extensions` has no upstream (`git rev-parse --abbrev-ref '@{u}'` exits 128) and `git branch -vv` shows no `origin/` entry for it. Pass.

## Gaps

Not done (manual, user does after P2d):

- Real macOS keychain, real `claude -p` (flags and error text), real `gh auth login --web`: never exercised; everything ran against fakes.
- UI against the mockup: banner on `/board`, task page and both modals; `/board/extensions` 4 columns and the repo label; Save disabled while errors exist; wizard flows and "Copy suggestion"; `ext: hub · <rev>` badge opening the brief. I did not open a browser; only string-level asset tests ran.
- AC1 and AC5 "fails on unfixed code" runs were not repeated by me (would need product-code edits). I rely on the failing runs recorded in plan.md Proof; the fixed code passes.

Reviewer notes, checked:

- `save_hub` directory check is real but weak. `crates/core/src/extension.rs` lines 609 to 614 canonicalize `<hub>/.dtech-aidlc` and the `agents` or `templates` dir and only require `cdir.starts_with(&root)`. A `templates` (or `agents`) symlink that points to another directory under `<hub>/.dtech-aidlc` (for example `intents/` or the root itself) passes; only a link leaving `.dtech-aidlc` gets 409 `extension_unsafe`. Impact is small: the file name is still an allow-listed `<name>.md`, and creating the symlink needs local write access already. Fix: compare `cdir` with the exact `root.join("agents" | "templates")`.
- Bash tamper of `repos[i].base`: detected, not prevented. `valid_base` and the stale check catch an edited base (AC12b, AC14), but a stage that can run Bash can still write `state.json`; the deny rules in AC22 cover only the extension files. Accepted by design in the spec.
- `max-h-[70vh]` in `ext.js`: the note is not real. `app.css` already contains `.max-h-\[70vh\]{max-height:70vh}` (`hub.js` uses it too).
- New finding, cosmetic: `ext.js:191` uses `items-start`, which is not in the built `app.css` (only `items-baseline`, `items-center`, `items-end` exist). The nav and editor row falls back to stretch alignment. The other 37 classes used in `ext.js` are in `app.css`. Fix by rebuilding `app.css` or using an existing class.
- `hub_startup_line` port race: not reproduced; the `serve` binary passed 5 of 5 and `hub_startup_line` 3 of 3, and once in the full run. The race may still exist; the tests use real ports, so a rare collision is possible.
- Other coverage notes: AC1 asserts masking in the probe path through hub-wide file search, not per-file named assertions for `ai-tests.json`, `runs/` and `ai-test/`, but `holds(&fx.hub, ...)` covers the whole hub directory. The AC13f test asserts the intent stage rather than `runner.json` `stage` (documented in the plan). AC17 to AC21 UI behaviour is verified at the JS string level only.
- Open questions the spec answers (Host 421, delegated gates, follow-ups) were not re-tested beyond AC19a.

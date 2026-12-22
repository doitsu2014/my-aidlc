# Test report: Hub intent overhaul: gh workflow scope, commit tree per intent, larger task body, clearer intent states, stage proof and Markdown preview

## Commands run
- `cargo fmt --all --check` — 0
- `cargo clippy --workspace --all-targets -- -D warnings` — 0
- `cargo clippy -p dtech-aidlc-web --features ssr --all-targets -- -D warnings` — 0
- `cargo test --workspace` — 0
- `cargo leptos build --release` — 0
- `touch crates/web/build.rs && cargo build` (debug binaries with the new site) — 0
- `CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" node crates/web/browser-check/intent.mjs <scratchpad>/shots` (headless, temp `DTECH_AIDLC_HOME` and hub, fake `gh`, random port) — 0
- `node <scratchpad>/live.mjs <scratchpad>/live` (tester's own script on the same throwaway setup: live HTTP and CLI limits, commit routes, board with tasks, light theme) — 0

## Results
UI tested: yes

- 24 test suites: 872 passed, 0 failed, 0 ignored. Release build succeeded.
- Browser check: 45 of 45 checks ok, no page errors.
- Screenshots (17, looked at) are in `proof/build/` of this intent folder; `proof/.gitignore` holds `*`.
- The reviewed code is unchanged by testing: the hash of the tracked diff plus untracked files in `crates/` and `tests/` is the same before and after (`c03bb4a4…`). HEAD is still `3d819b7`.
- Light theme (board, three intent pages, commit tree) at 1440 px: readable, no broken layout seen.
- No product defect that fails a criterion was found. Cosmetic: the status panel and the board card show literal backticks around `workflow` ("has no \`workflow\` permission").

Process-kill review of the diff (requested by the coordinator):
- No `pkill`, `killall` or pattern-based kill in the diff, `intent.mjs` or the tests.
- `changes.rs` `push` puts `git push` in its own process group and SIGKILLs only that group (`util::signal_group`, which refuses 0 and 1). On a failed push it signals the group after `try_wait` has reaped the leader; if no member is left the call fails harmlessly, and hitting a reused id is theoretically possible but very unlikely.
- `changes.rs` elsewhere and `intent.mjs` (`server.kill()`) signal only the child they spawned.
- `tests/runner.rs` runs `kill -KILL -- -<pid>` on the groups of sessions and children its fixtures spawned. The diff adds no kill line to that file.
- The user's `dtech-aidlc-mcp` (pid 68206) was running before and after. The tester stopped no process itself.

Scratch-only test for AC23 (added to `mod tests` of `stage_cards.rs` in an rsync copy of the repo, run with its own `CARGO_TARGET_DIR`; `cargo test -p dtech-aidlc-web report_header_offers` exit 0, 1 passed). It is not in the repo:

```rust
    #[test]
    fn report_header_offers_the_extension_brief_and_copy() {
        let r = json!({"stage": "build", "artifact": "x/plan.md",
            "extensions": {"hub": "fnv1a64:1111111111111111", "repo": "fnv1a64:2222222222222222"}});
        let html = render(Mode::Hub, move || {
            ui! { <ReportHeader id="i".to_owned() r copy=Callback::new(|()| ())/> }
        });
        assert!(html.contains("ext: hub"), "{html}");
        assert!(html.contains("ext: repo"), "{html}");
        assert!(html.contains(">Copy</button>"), "{html}");
    }
```

## Acceptance criteria check
- AC1 — pass — `login_interactive_asks_for_workflow_scope`; `login_device_parses_code` asserts the logged line has `--scopes workflow`.
- AC2 — pass — `tests/runner.rs::deploy_push_refused_for_workflow_blocks_then_retry_continues` (bare remote with a refusing `pre-receive` hook: blocked, stage unchanged).
- AC3 — pass — same test: hook removed, `runner::retry`, a `deploy` session starts for the same id.
- AC4 — pass — `deploy_push_refused_under_token_leaks_nothing`: kind `push_workflow_token`, token absent from the view, detail and hub files.
- AC5 — pass — `push_refused_shows_the_steps_of_its_method_only`: both name `workflow`; login and token steps do not cross over. Login page seen in `desktop-push_refused_workflow.png`; the token page was checked by render test only.
- AC6 — pass — `approve_deploy_with_unpushed_commits_needs_a_note` (gate, CLI `approve`, `decide`; stage stays ready); `gate_deploy_without_pr_needs_reason`, `gate_deploy_with_unreadable_pr_needs_reason`.
- AC7 — pass — `ship_with_failing_push_keeps_intent_open`, `ship_with_failing_pr_create_keeps_intent_open` (open, repo named).
- AC8 — pass — `close_question_names_unshipped_work`, `close_warning_names_what_is_left`, `close_records_unpushed_repos`, `closed_no_pr` rows in `situation.rs`. The confirmation dialog was not opened in the browser.
- AC9 — pass — live HTTP: exactly 65,536 bytes of accented Vietnamese with quotes and line breaks, create and edit both 200, read-back byte-identical. Also `task_description_limits_round_trip_and_name_themselves`.
- AC10 — pass — live CLI: exit 1, "the limit is 65,536 bytes (64 KiB)"; HTTP test; browser: form stays open with 65,537 characters and names the limit (`description-over-limit.png`).
- AC11 — pass — `advertised_limits_never_413` (answer, gate, back, close, extension); live: 512 KiB + 1 gives 413 `body_too_large`.
- AC12 — pass — `report_commits_every_worktree_with_trailers` (clean status, trailers, no new commit on a repeat report).
- AC13 — pass — `report_with_failing_pre_commit_is_not_ready` (not ready, `commit-failed` in history), `block_info_commit_failed_only_for_this_run`, `situation.rs` `commit_failed` row.
- AC14 — pass — `report_refuses_untagged_commit_of_this_stage`, `report_accepts_older_or_pushed_untagged_commit`.
- AC15 — pass — `report_in_mode_1_makes_no_commit`, `approve_after_file_change_is_refused` (gate, `decide`, agent review; no commit, no hook), `approve_build_after_new_commit_is_stale`, `gate_after_a_file_change_names_the_file`. A hub intent with no frozen repos has no dedicated test seen; the code path loops over frozen repos only.
- AC16 — pass — `commits_are_grouped_and_survive_worktree_removal`; live route returned both repos with stages and files; tree still shown after worktree removal in the browser check.
- AC17 — pass — `patch_returns_changed_lines_of_this_intent_only`; live: unknown sha, malformed sha and unknown repo each 404.
- AC18 — pass — browser: mouse and Enter, Tab, Enter both show the diff (`changes-mouse.png`, `changes-keyboard.png`).
- AC19 — pass — `of_every_row_and_overlap_picks_the_first_match`, `of_not_read_uses_the_runner_reason_and_never_no_pr`.
- AC20 — pass — `status_panel_every_kind_has_one_primary_button` over the 27 kinds, `every_page_shows_the_same_label`; three board labels also seen live.
- AC21 — pass — browser at 1440x900 and 390x844 for the three states; status and primary button in the first screen, status panel first on mobile, no sideways scroll (`desktop-*.png`, `mobile-*.png`). The CI-failed primary button sits inside the decision card, still above the fold at both sizes.
- AC22 — pass — `ci_reload_returns_new_result_and_time`; browser: Reload CI turns "CI failed" into "Needs approval" with a new time (`ci-reloaded.png`).
- AC23 — pass — by D6 row, each named test confirmed to exist and passing in the suite unless noted:
  - Approve, Reject, Go back on the card: `every_2_32_action_is_still_offered` (also Run, Retry, Pause, Resume, reply, Commit and push, Open draft PR, Ship WIP and close, Close, Model for next run). Approve anyway: `gate_panel_deploy_ci_fail_offers_back_and_override`.
  - Keys `A` and `R`: `a_and_upper_a_approve`, `r_and_upper_r_focus_reason` (`palette.rs`).
  - Answer and reply: `ask_panel_offers_a_reply_when_blocked_and_hides_otherwise` (also past answers).
  - Go back without a decision card: `ci_failed_without_a_decision_card_still_goes_back`, `every_2_32_action_is_still_offered`.
  - CI failure into the reason: the render tests above show the control; the reason being filled is shown by the browser check (`intent.mjs`, "the CI failure is in the reason"), not by a render test.
  - Follow-up intent: `follow_up_panel_after_merge_with_failing_ci_from_deploy_on`, `follow_up_without_a_task_copies_the_command`.
  - Audit: `audit_shows_newest_six_then_show_all`, `intent_page_order_is_status_cards_changes_operations_audit`.
  - Copy an artifact, open the extension brief: no test in the repo covers it. A tester test in a scratch copy of the repo (not in the repo) passed: see below. It checks that both `ext:` buttons and Copy render; the click that opens the brief or copies was not exercised.
- AC24 — pass — `stage_cards_show_result_time_and_proof` (includes a skipped stage); cards seen in the screenshots, "Not started" shown for pending.
- AC25 — pass — browser: click opens `spec.md`, two right arrows open `test-report.md` with focus following (`stage-card-test.png`).
- AC26 — pass — `proof_route_serves_png_after_worktree_removal`; browser: image shows, also after a server restart with worktrees removed (`stage-card-test-picture.png`, `picture-after-restart.png`).
- AC27 — pass — `proof_route_refuses_all_but_real_images` (SVG, text as `.png`, symlink, `..`, over 5 MiB, wrong token).
- AC28 — pass — `screenshots_without_files_render_no_image`, `list_ignores_files_from_before_a_return`; missing-screenshot text seen in the browser.
- AC29 — pass — `markdown_texts_have_the_switch_and_raw_source` (description, answers, resolved brief), `every_stage_report_has_the_markdown_switch`, `layer_text_previews_markdown_and_switches_to_source`.
- AC30 — pass — browser: switch works both ways in a report and in past answers (`report-source.png`, `answers-preview.png`, `answers-source.png`).
- AC31 — pass — the commands above all exit 0 (clippy run with `--workspace`, plus the `ssr` feature).
- AC32 — pass — `Cargo.toml` says 2.32.0 and is unchanged; `CHANGELOG.md` has the entries under `## Unreleased`.
- AC33 — pass — `situation_follows_pr_state` (`no_pr`, CI cases, `ci_unknown`), `situation.rs` rows for finished and closed with `pr_error`, `intent_rows_never_report_no_pr`.
- AC34 — pass — `summary_after_merge_commit_and_prune_is_zero`, `summary_after_squash_and_prune_is_zero`, `summary_commit_after_merge_counts`, `merged_heads_shipped_up_to_the_pr_head`, `gate_deploy_merged_pr_without_pushed_field_asks_nothing`.
- AC35 — pass — `report_refuses_unignored_target_and_aidlc_files`.
- AC36 — pass — `proof_screenshots_stay_out_of_hub_git`.

## Gaps
- Follow-up: add the scratch test `report_header_offers_the_extension_brief_and_copy` (in Results) to `stage_cards.rs`; until then the repo has no test for the D6 row "Copy an artifact, open the extension brief".
- A real GitHub refusal is unverified: tests use a bare remote hook with GitHub's message text, and the browser check uses a fake `gh` and a seeded runner state. No real sign-in or GitHub push was done, so whether `--scopes workflow` cures the two stopped intents is not checked.
- Accepted deviation: `patch()` in `changes.rs` uses `git --name-status -z` instead of the `--name-only` of plan step S8.
- D9 is not met: no commits were made in this run, so P1 and P3 are not separate first commits and 2.32.1 cannot be cut from them as written.
- Light theme not checked at 390 px, nor for the decision dialogs, the new-task form or the Extensions page.
- Not seen in a browser (tests only): the token-method push page, Close and delete confirmations, `commit_failed` and most of the 27 states, resolved brief and Extensions layer previews.
- Keyboard check of the commit tree and cards covers Enter, Tab and arrow keys only; no screen reader check.
- The suite was run once, so flakiness is not assessed.
- The screenshots were saved in `proof/build/` as asked, so the Test card of this intent will not list them.
- Cosmetic: literal backticks around `workflow` in the push-refused text.

# Test report: v4 UI P4: Intent page

## Commands run

All from `/Users/ductranhuu/orca/workspaces/my-aidlc/noddy` (HEAD c5c7503), run by the tester. Logs are in `/private/tmp/claude-501/s/903332067631/scratchpad/t/` (`1.log` to `5.log`).

- `cargo fmt --check` — 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — 0
- `cargo leptos build --release` — 0
- `cargo test --locked --workspace --no-fail-fast` — 0
- `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr` — 0 (rebuilt so the server embeds the fresh site)
- `grep -n '"View artifact"\|Revision: \|Policy: ' crates/web/src/app/board.rs` — no output (grep exit 1)
- `grep -n 'fn AiLines' crates/web/src/app/board.rs` — no output (grep exit 1)
- `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` — no output
- `git diff main -- crates/web/src/app | grep -n 'style='` — no output
- Throwaway hub: a copy of the builder's fixture (own `DTECH_AIDLC_HOME`, hub path rewritten in its scratch DB). `dtech-aidlc-web --port 7435 --hub hub --no-run` (startup line: `runner: not started (--no-run)`). Driven by `/private/tmp/claude-501/s/903332067631/scratchpad/t/check.mjs` (headless Chrome over CDP, port 9435, 1440 px). The server and Chrome were stopped afterwards. Port 7420 was not touched and `claude -p` was never triggered.

## Results

- Format, clippy, wasm/hydrate clippy and `cargo leptos build --release`: all exit 0.
- `cargo test --locked --workspace --no-fail-fast`: 24 test binaries, 538 tests `ok`, 0 failed, 0 ignored. Web lib 167/167 (including `monitor::http::tests::hub_js_strings`, which failed in the builder's pass 2 and was fixed in c5c7503). Core 177/177 (the known `github::tests::login_device_parses_code` flake did not fire).
- Product code untouched by the tester. `git status` shows only the untracked intent files. `test-report.md` is the one file I wrote.
- Browser check (own run, real hub): see AC4, AC5, AC6, AC8 and AC15.

## Acceptance criteria check

- AC1 — pass. The four `app::format::tests::decision_row_*` tests are `ok` in `5.log`: `awaiting_approval_ready_human_returns_row`, `delegated_policy_returns_none`, `pending_status_returns_none` and `runner_running_returns_none`.
- AC2 — pass. `gate_body_approve_trims_reason` and `gate_body_approve_empty_reason_is_null` are `ok`. The live browser body was `{"stage":"deploy","decision":"approve","revision":"fnv1a64:b83895f162f0eacb:595","reason":null}`, which has the expected shape and key order.
- AC3 — pass. `a_and_upper_a_approve`, `r_and_upper_r_focus_reason`, `a_in_editable_is_none`, `a_with_ctrl_meta_or_alt_is_none` and `a_with_overlay_open_is_none` are `ok` under `app::palette::tests`.
- AC4 — pass (own browser run). With the `/gate` request paused and failed through CDP `Fetch` (nothing recorded):
  - Clicking `Approve b83895f162` sent 1 POST. Pressing `A` with `document.activeElement` = BODY (after a real reload) sent 1 POST. The two bodies are byte-identical (`identical: true`).
  - Typing `a` then `A` in `#gate-reason` left the field value `aA` and sent 0 requests.
  - `R` with nothing focused moved focus to `gate-reason` and sent 0 requests.
  - After in-app navigation to `/board`, `A` sent 0 requests (the listener is removed).
  - `A` with the shortcuts dialog open sent 0 requests.
  - Code review: `board.rs` has one `decide` closure (line 1041). The Approve button calls `decide(Decision::Approve)` (line 1154), the `A` key arm calls it (line 1092), and Reject goes through the clone at line 1105. I did not separately review the `on_cleanup` code; the 0-POST check after navigating away covers the observable behaviour.
- AC5 — pass, with a partial own check. I appended a line to the artifact on disk, then clicked Approve against the real server. The server answered with a stale revision. Reject and Approve were both `disabled`. The alert read "The artifact changed since this page loaded. Your decision was not recorded." with a `Reload to review` button. `A` while stale sent 0 requests. Clicking `Reload to review` remounted the card with both buttons enabled and no alert. I did not re-verify that the Approve label shows the new revision after reload, because I did not re-run `report` on the fixture; the label stayed `b83895f162`. The new-label evidence is the builder's screenshot `/private/tmp/claude-501/s/903332067631/scratchpad/p4-shots/app-decision-stale-light.png`, which I viewed: stale callout, disabled buttons, and rev `1cbda68bbe` on the card, the Approve label and the artifact tab. The existing `http.rs` stale tests pass.
- AC6 — pass. `gate_body_reject_blank_reason_is_reason_required` is `ok`. In the browser, Reject with an empty reason showed "A reason is required to reject." and sent 0 POSTs. Reject with a whitespace-only reason also sent 0 POSTs.
- AC7 — pass. `artifact_tabs_current_with_artifact_selects_it`, `artifact_tabs_current_without_artifact_selects_last`, `artifact_tabs_none_is_empty_and_zero`, `board::tests::artifact_tabs_render_one_tab_per_artifact_and_select_current` and `artifact_tabs_without_artifacts_say_none_yet` are `ok`. Screenshots show tabs labelled by file name (`intent.md`, `spec.md`, `plan.md`, `test-report.md`, `review.md`), with the current stage's tab selected.
- AC8 — pass. `gate_panel_with_revision_renders_anchor_buttons_and_hint` and `gate_panel_without_revision_disables_both_buttons` are `ok`. Deep link, own run at 1280x500 on a fresh load of `/board/intent/add-apple-pay#token=<t>&decision`: `#decision` top = 0 and scrollY = 293.
- AC9 — pass, with one part from the builder's evidence. Both greps print nothing. `stepper_row_with_revision_and_note_shows_rev_and_title` is `ok`. Screenshots show the Stepper lines with ` · rev <short>`. The ext chip opening the "resolved brief" modal was not re-clicked by me. I viewed `app-default-dark.png`, which shows the `ext: repo · 41959a4d57` chip, and I rely on the builder's recorded modal capture (`app-ext-brief-*.png`, not viewed by me).
- AC10 — pass. `runner_not_run_shows_note_and_run`, `runner_blocked_back_reason_shows_retry_code_and_copy` and `runner_ai_for_stage_shows_model_row` are `ok`. `app-runner-blocked-dark.png` (viewed) shows Retry, the `back` command with Copy, a log box and a Model row. `app-runner-not-run-light.png` (viewed) shows the not-run note and Run.
- AC11 — pass. `affected_repos_empty_says_chosen_at_design`, `affected_repos_pr_error_is_unavailable_with_title` and `badge_class_ci_pass_fail` are `ok`.
- AC12 — pass. `audit_newest_first_reject_has_data_attributes_and_reason` and `audit_empty_says_no_decisions` are `ok`. The Audit in `app-default-dark.png` shows the red `reject deploy` entry with its quoted reason.
- AC13 — pass. `tailwind_classes_match_design` is `ok`. The CSP grep over the `http.rs`/`server.rs` diff and the `style=` grep over the `src/app` diff both print nothing. Note: `http.rs` does have a 4-line diff (the `hub_js_strings` markers, see Gaps). It touches no CSP code or CSP assertion.
- AC14 — pass, from the builder's screenshots, viewed by me. I viewed `app-default-dark`, `app-decision-stale-light`, `app-reject-needs-reason-dark`, `app-runner-blocked-dark`, `app-runner-not-run-light`, `app-telemetry-light` and `app-shortcuts-dialog-dark`. All show the two-column layout with the Stepper header; the decision card, stale callout, reason-needed message, blocked and not-run runner states, and the Telemetry tab (Usage tiles plus Events) are present. I did not view the other `app-*` files or any `mock-*` file, and I did not check the dark/light pair hashes. The builder reports they differ. The side-by-side mockup comparison is a Deploy (PR) item.
- AC15 — pass. `shortcuts_list_a_and_r` is `ok`. In my run, `?` with nothing focused opened the dialog, and its text includes "A Approve the open gate (intent page)" and "R Go to the reject reason (intent page)".
- AC16 — pass. fmt, clippy, wasm clippy, `cargo leptos build --release` and `cargo test --locked --workspace --no-fail-fast` all exit 0 (see Commands run).

Also checked: the header title is an `h2` (user-requested, spec R1 said `h1`). `intent_header_title_is_h2_with_task_repos_and_ai` is `ok`. The rail repo cell wraps (`whitespace-normal`) in the screenshots. `hub_js_strings` now checks `"gate is waiting for you"` and `"stale_revision"` and passes.

## Gaps

- No acceptance criterion failed. None is unchecked.
- After `Reload to review`, I did not re-verify that the Approve label shows the new revision, because I did not re-run `report` on the fixture. I checked the remount, the re-enabled buttons and the cleared callout. The new label is covered only by the builder's screenshots.
- Not re-checked by me, relying on the builder's evidence: the ext-chip brief modal (AC9) and the dark/light pair hash differences (AC14). I viewed 7 of the 15 `app-*` screenshots and none of the `mock-*` files, so the match with `pages/intent.html` was not compared.
- Deviations from the spec text, all recorded in plan.md and approved by the user. The owner should accept them at the gate:
  - The title is an `h2`, not `h1`.
  - `http.rs` is not "unchanged": its `hub_js_strings` source markers were updated in c5c7503 (test-only).
  - The Q1 raw-text artifacts and dropped Raw toggle, listed under Risks in the spec, are still to be accepted at the gate.
- Browser behaviour is checked on one fixture (A: add-apple-pay) at 1440 px (1280x500 for the deep link). Below 1024 px is out of scope. No automated browser test is committed, so the `A`/`R` listener, the 409 path and `#decision` scrolling are covered only by these manual CDP runs.
- A gotcha for repeat runs: `Page.navigate` to the same URL with a fragment is a same-document navigation, not a reload. My first pass was invalid for that reason (a reason typed earlier persisted, and the deep link did not scroll). I fixed the script to go through `about:blank` and re-ran. All figures above come from the second run.
- No flaky tests seen. `login_device_parses_code` passed.

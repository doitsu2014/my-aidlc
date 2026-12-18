# Test report: v4 UI P4: Intent page

Run on branch `doitsu2014/fix-intent-board-design` at ac92efd (step 11 included), pass 3 of Test after the Go back. Rewritten from scratch. Scratch files: `/private/tmp/claude-501/s/903332067631/scratchpad/t2/` (logs `1.log`..`5.log`, `exits`, `check.mjs`/`check.out`, `check2.mjs`/`check2.out`, `check3.mjs`, `shots/`).

## Commands run

- `cargo fmt --check` — 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — 0
- `cargo leptos build --release` — 0
- `cargo test --locked --workspace --no-fail-fast` — 101 (one failure, the known flake `dtech-aidlc-core github::tests::login_device_parses_code`; every other binary green)
- `cargo test --locked -p dtech-aidlc-core --lib github::tests::login_device_parses_code` — run 4 times alone: pass, fail, pass, pass (flaky; fails with "gh did not print a device code"). `git diff main --stat -- crates/core crates/cli` is empty, so this change does not touch it.
- `cargo test --locked -p dtech-aidlc-web --lib palette::tests` — 0 (20 passed, includes `a_and_r_with_dialog_open_is_none`)
- `cargo test --locked -p dtech-aidlc-web --lib format::tests::decision_row` — 0 (4 passed)
- `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design` — 0 (1 passed)
- `cargo test --locked -p dtech-aidlc-web --lib board::tests` — 0 (12 passed)
- `cargo test --locked -p dtech-aidlc-web --lib format::tests` — 0 (23 passed)
- `cargo test --locked -p dtech-aidlc-web --lib app::tests` — 0 (6 passed)
- `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr` — 0; `cargo build --locked --release -p dtech-aidlc` — 0
- AC9/AC13 greps (see AC9, AC13): `grep -n '"View artifact"\|Revision: \|Policy: ' crates/web/src/app/board.rs` — rc 1 (no output); `grep -n 'fn AiLines' crates/web/src/app/board.rs` — rc 1; CSP-keyword diff grep on `http.rs`/`server.rs` — rc 1; `git diff main -- crates/web/src/app | grep -n 'style='` — rc 1.
- Throwaway hub (own `DTECH_AIDLC_HOME=…/t2/home`, copy of the builder's fixture DB; hub `…/p4-fixture/hub`): `DTECH_AIDLC_HOME=… target/release/dtech-aidlc-web --port 7435 --hub hub --no-run` (startup line: `runner: not started (--no-run)`) — stopped afterwards. Headless Chrome via CDP: `node check.mjs <token>` — 0; `node check2.mjs <token>` — 0; `node check3.mjs <token>` — 0. Port 7420 not touched; no `claude -p`.

## Results

- Workspace tests: 24 test binaries, 538 passed, 1 failed (the flake above), 0 ignored. `dtech-aidlc-web` lib: 168 passed, 0 failed. Doc-tests ran.
- fmt, native clippy, wasm/hydrate clippy (compiles `modal_open`, `in_editable`, `reveal` and the listener), and `cargo leptos build --release` all exit 0. The test run came after the leptos build, so `site_css_is_csp_safe` ran on the embedded site.
- Step 11 test-first order is the builder's record (compile failure on `Overlay::Dialog`, then 20 passed); I re-ran the passing state, not the failing one.
- Browser checks against the live server: all four requested checks pass (AC4 below). No gate request reached the server. Every `/gate` request was paused and failed in Chrome (`Fetch.failRequest`), except the stale check in `check2.mjs`, which sent real POSTs that the server refused with 409 (nothing recorded). The fixture intent has no `approve deploy` entry in its Audit.
- Screenshots (dark and light, app next to the matching mockup state) are in `/private/tmp/claude-501/s/903332067631/scratchpad/t2/shots/` (29 files). Every dark/light pair has different hashes. Two read by eye (`app-default-dark.png`, `app-decision-stale-light.png`): two-column layout, Stepper header, decision card, tabs and Audit render correctly, and the theme changed.

## Acceptance criteria check

- AC1 — pass — `format::tests::decision_row` (4 tests: awaiting_approval/ready/human returns the row; delegated, pending, runner running return `None`) 4 passed.
- AC2 — pass — `gate_body_approve_trims_reason` and `gate_body_approve_empty_reason_is_null` passed (exact JSON, `reason` null when empty). Live body seen in browser: `{"stage":"deploy","decision":"approve","revision":"fnv1a64:b83895f162f0eacb:595","reason":null}`.
- AC3 — pass — `palette::tests`: `a_and_upper_a_approve`, `r_and_upper_r_focus_reason`, `a_in_editable_is_none`, `a_with_ctrl_meta_or_alt_is_none`, `a_with_overlay_open_is_none` all passed (20 passed).
- AC4 — pass — Browser (`check.out`, ext brief and the four re-verifications) and `check2.out`:
  - Modal open (ext chip clicked, `aria-modal` dialog "deploy · resolved brief", focus on body, not editable): `a` and `A` sent 0 gate requests and the dialog stayed open. `r` and `R` left focus on `BODY` (not `#gate-reason`), 0 requests, dialog open. After clicking the modal's `Close`, no `aria-modal` element remained; `a` with body focused sent exactly 1 request with the AC4 body shape (`{"stage":"deploy","decision":"approve","revision":"fnv1a64:b83895f162f0eacb:595","reason":null}`).
  - Button vs key: the body from clicking `Approve b83895f162` is byte-identical to the one from pressing `A` (`s6_identical: true`; also `keyboard.identical: true` in `check2.out`).
  - Typing `a` and `A` in `#gate-reason`: field holds `aA`, 0 requests.
  - `R` with nothing focused and no dialog: focus on `TEXTAREA#gate-reason`, 0 requests.
  - After navigating to `/board` in the SPA (no reload, marker kept) pressing `A` sent 0 requests (listener removed by `on_cleanup`).
  - Code review: `decide` is the single closure called by both buttons and the key arm; step 11 passes `modal_open().then_some(Overlay::Dialog)` into `shortcut()`.
- AC5 — pass — `check2.out`: with the artifact edited on disk after load, clicking Approve shows the callout "The artifact changed since this page loaded. Your decision was not recorded." and `Reload to review`; Reject and `Approve b83895f162` both `disabled`. After `Reload to review` the label is `Approve 685ca933cc` (new revision), buttons enabled. Same in light. Screenshots `app-decision-stale-{dark,light}.png`. The `http.rs` stale tests are in the workspace run, green. The stale check used the real 409 path from the server (not recorded).
- AC6 — pass — unit `gate_body_reject_blank_reason_is_reason_required` passed. Browser: Reject with an empty reason, and with whitespace only, shows "A reason is required to reject." (`role="alert"`) and 0 gate requests.
- AC7 — pass — `artifact_tabs_current_with_artifact_selects_it`, `artifact_tabs_current_without_artifact_selects_last`, `artifact_tabs_none_is_empty_and_zero`, SSR `artifact_tabs_render_one_tab_per_artifact_and_select_current` and `artifact_tabs_without_artifacts_say_none_yet` passed. Live page shows tabs intent.md, spec.md, plan.md, test-report.md, review.md with review.md selected.
- AC8 — pass — SSR `gate_panel_with_revision_renders_anchor_buttons_and_hint` and `gate_panel_without_revision_disables_both_buttons` passed. Browser: fresh load of `…#token=<t>&decision` at 1280x500 gives `#decision` top 0, `scrollY` 293; fresh load without `decision` gives top 293, `scrollY` 0 (`check3.mjs`). The plain `#decision` form on a fresh load is not usable because the fragment carries the session token (plan step 3 interpretation, for acceptance at the gate).
- AC9 — pass — both greps print nothing (rc 1). SSR `stepper_row_with_revision_and_note_shows_rev_and_title` passed. Browser: the `ext: repo · 41959a4d57` chip in the artifact header opens the "deploy · resolved brief" modal (dark and light).
- AC10 — pass — `runner_not_run_shows_note_and_run`, `runner_blocked_back_reason_shows_retry_code_and_copy`, `runner_ai_for_stage_shows_model_row` passed.
- AC11 — pass — `affected_repos_empty_says_chosen_at_design`, `affected_repos_pr_error_is_unavailable_with_title`, `badge_class_ci_pass_fail` passed.
- AC12 — pass — `audit_newest_first_reject_has_data_attributes_and_reason`, `audit_empty_says_no_decisions` passed. The live Audit shows the red reject entry with its reason.
- AC13 — pass — `tailwind_classes_match_design` 1 passed. `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` prints nothing; `git diff main -- crates/web/src/app | grep -n 'style='` prints nothing. Note: those two files do differ from main in test-only lines (the `tailwind_classes_match_design` selector list, and the two `hub_js_strings` markers in `http.rs`, accepted earlier as c5c7503).
- AC14 — pass for the captures, PR attachment not checkable here — dark and light screenshots exist for default (decision card), stale, reject-needs-reason, runner blocked, runner not run and Telemetry, each next to its `pages/intent.html` state (`app-*` and `mock-*` in `t2/shots/`, distinct hashes per pair). That they are in the PR is a Deploy-stage step.
- AC15 — pass — `shortcuts_list_a_and_r` passed. Browser: `?` with nothing focused opens the shortcuts dialog with rows "A Approve the open gate (intent page)" and "R Go to the reject reason (intent page)".
- AC16 — pass with the known flake — fmt, clippy and `cargo leptos build --release` exit 0. `cargo test --locked --workspace --no-fail-fast` exits 101 only because of `github::tests::login_device_parses_code` (core, untouched by this change, intermittent: 3 of 4 isolated reruns passed); all other 23 binaries are green.

## Gaps

- `dtech-aidlc-core github::tests::login_device_parses_code` is flaky (300 ms device-code wait), so a strict `cargo test --locked --workspace` can exit 101 for a reason unrelated to P4. It failed in the full run and in 1 of 4 isolated reruns here.
- The "test first" failure of step 11 (compile error before `Overlay::Dialog`) was not re-run; only the passing state was checked.
- AC14: the PR description and its screenshots do not exist yet; they belong to Deploy. The captures are in the scratch directory, not in the repo.
- The plain `#decision` deep link (without the token) cannot work on a fresh load; only `#token=<t>&decision` was tested. This is the plan's stated interpretation.
- Browser checks use headless Chrome at 1440 and 1280 px widths only; below 1024 px is out of scope. Real user clipboard behaviour (Copy) was not exercised.
- Review findings that the Go back explicitly left out of scope (in-flight guard, hint on a disabled card, WCAG 2.1.4, `decision_row` with a blocked runner, the Windows link failure) were not tested.
- Minor: `check2.mjs` mutated the builder's throwaway fixture hub (appended lines to `review.md`, ran `report`). It lives in the scratchpad, not in the repo or the user's home.

# Test report: v4 UI P2: stage rail, stepper and status badges

## Commands run
All from `/Users/ductranhuu/orca/workspaces/my-aidlc/noddy` at HEAD ccab8bf (base and `main` are both df7f4a9).
- `cargo fmt --check` — 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — 0
- `cargo test --locked --workspace --no-fail-fast` — 0 (run twice, both 0: 508 passed, 0 failed)
- `cargo leptos build --release` — 0 (only the known warning "site not built: run cargo leptos build --release before cargo install")
- `cargo clippy --locked -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — finished with no diagnostics (plan step 5, CI parity)
- AC greps (AC4, AC8, AC11, AC13) — outputs under the AC lines below
- `git diff --name-only df7f4a9 HEAD | grep -E 'crates/core|tests/fixtures'` — prints nothing (grep exit 1)
- `cargo test --locked -p dtech-aidlc-core login_device_parses_code` on a throwaway `git worktree` of df7f4a9 (3 runs) — 101 each (FAILED); same command on this branch (4 runs, including one from a background subshell) — 101 each (FAILED). Worktree removed afterwards.
- `cargo test --locked -p dtech-aidlc-core --lib` on base and on branch — 101 each (176 passed, 1 failed: `login_device_parses_code`)
- Throwaway server for the light Board card retake: `target/release/dtech-aidlc-web --port 7431 --no-run` with the scratch `DTECH_AIDLC_HOME` (`.../scratchpad/p2/home`), then headless Chrome via CDP. Stopped afterwards; 7420 untouched, no `claude -p` process.

## Results
- fmt and clippy clean. `cargo leptos build --release` exits 0.
- Workspace suite: 508 passed, 0 failed, in both full runs. Includes `pages_are_csp_safe`, `app_sources_are_csp_safe`, `site_css_is_csp_safe`, `assets_are_csp_safe`, `ext_js_served_and_csp_safe`, all ok.
- Known item 1 (`github::tests::login_device_parses_code`) is pre-existing and flaky, not caused by this change:
  - The branch diff vs df7f4a9 touches 8 files, all in `crates/web` plus the intent `plan.md`. Nothing under `crates/core` or `tests/fixtures`.
  - Run alone (`-p dtech-aidlc-core`), the test fails the same way on df7f4a9 and on this branch ("gh did not print a device code", about 0.32 s).
  - The cause is a 300 ms wait for the fake `gh` script's first output (`DEVICE_WAIT` is 300 ms under `cfg!(test)`, `crates/core/src/github.rs:488`). The test failed in about 0.32 s, which fits a timeout. The script itself works by hand. The failure depends on the machine; on the full `--workspace` run it passed both times here. I did not run the full-workspace command on the base commit.
  - It is not a clean "fails the same way" in every command shape: the builder reported a failing workspace run, mine passed twice. Either way it is unrelated to this change. Report as a flaky pre-existing test.

## Acceptance criteria check
- AC1 — pass. `app::format::tests::rail_covers_six_stages_by_four_states` ok in the workspace run. I read the test: it loops 6 stages x 4 states and asserts each segment class (before: `done`; at stage: `cur` / `wait` / `blocked` / `done`; after: empty) and the label, plus `rail("deploy", Waiting).1 == "deploy 5/6, awaiting you"`.
- AC2 — pass. `rail_finished_and_unknown_stages` ok. It asserts `done` and `closed` give `["done"; 6]` with `done 6/6` / `closed 6/6`, and `""` and `bogus` give six empty classes and an empty label.
- AC3 — pass. `app::tests::stage_rail_deploy_waiting_renders_six_segments_and_label` ok. It asserts the `rail` class, `role="img"`, `aria-label="deploy 5/6, awaiting you"`, six `<i`, the fifth with `wait`.
- AC4 — pass. `grep -rn StageDots crates/` prints nothing. `grep -rnE 'class="dot"|dot-done|dot-current' crates/web/src crates/web/style` prints nothing. `<StageRail` appears at `board.rs:210` (TaskCard), `board.rs:477` (TaskView) and `monitor.rs:835` (Monitor intents row).
- AC5 — pass. `rail_state_from_status_and_runner` ok. All 7 listed cases are in the test.
- AC6 — pass. `progress_and_change_like_app_js` ok. It asserts (`design`, Current, `design 2/6`), (`closed`, Done, `done 6/6, closed`) and (`done`, Done, `done 6/6`).
- AC7 — pass. `stepper_deploy_waiting_marks_four_done_and_current` and `stepper_build_current_marks_two_done` ok. Assertions: six `<li`; steps 1-4 `done`; step 5 `cur` with `aria-current="step"` and `text-warn`; step 6 plain; for `build`, steps 1-2 done, step 3 cur, steps 4-6 plain.
- AC8 — pass. `grep -n "<Stepper" board.rs` shows one call, `board.rs:604`, inside `IntentView` (starts line 570; `StagesTab` starts at 630). `StagesTab` still has "View artifact" (line 663) and `<ExtBadges` (line 665). Light-theme screenshot shows the six stage cards under the Stepper.
- AC9 — pass. `badge_class_matches_design_system` ok; all 11 listed mappings are in the test.
- AC10 — pass. `badge_empty_state_shows_pending` (text `pending`, class words `["badge"]`) and `badge_running_is_info_live` (`badge info live`) ok.
- AC11 — pass. `grep -rnE 'badge-ok|badge-err|status_class|class:err=blocked' crates/web/src crates/web/style` prints nothing. `grep -c "<Badge"`: `board.rs` 3 (lines 478, 660, 824), `monitor.rs` 1 (line 903).
- AC12 — pass. `tailwind_classes_match_design` ok. The diff adds the `.rail*` and `.stepper` / `.step*` selectors, the gone list (`.dot`, `.dot-done`, `.dot-current`, `.badge-ok`, `.badge-err`) and the narrow relaxation (`default.contains_key(name) || css.contains("{name}:")`). Visual half: the Board card in both themes shows each segment's stage hue. The dark capture is `p2-shots/app-board-card-dark.png`; the light capture is my retake, `p2-shots/app-board-card-light-retake.png`, taken with `data-theme=light` and body background rgb(247,247,248). The waiting segment is striped in both.
- AC13 — pass. The `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` prints nothing (exit 1). `http.rs` is not in the diff; the `server.rs` diff is only `tailwind_classes_match_design`. `pages_are_csp_safe`, `app_sources_are_csp_safe` and `site_css_is_csp_safe` are unedited and pass. `grep -rn 'style=' crates/web/src/app` prints nothing. `view! {` count in `src/app` is 2, both in `mod.rs`.
- AC14 — pass. fmt, workspace test, clippy and `cargo leptos build --release` all exit 0 (see Commands run). The workspace test was green in both of my runs; see Gaps for the flaky core test.
- AC15 — not checked (not checkable yet). The criterion is about the PR description, and no PR exists before Deploy. The screenshots are ready in `/private/tmp/claude-501/s/903332067631/scratchpad/p2-shots/`: app and mock pairs for the Board card, Task table, Monitor row and Stepper (waiting and blocked), dark and light. I viewed the app Board card (dark), the retaken light Board card and the waiting-Stepper (light) captures. The other app and mock pairs differ by hash. I did not view them all. Check at Deploy that the PR body embeds them, using the retake for the light Board card.

## Gaps
- AC15 is not checked: the PR does not exist yet. Deploy must attach the screenshots.
- `p2-shots/app-board-card-light.png` is byte-identical to `app-board-card-dark.png` (sha1 c5a12a20...; the page was still dark when captured), so it is not valid evidence. Replaced by my retake `p2-shots/app-board-card-light-retake.png`. Use that one, not the original.
- My retake script's dark pass came out light because the stored theme persisted. The original dark capture is fine (dark body), so no dark retake was needed.
- `login_device_parses_code` is flaky and pre-existing (300 ms `DEVICE_WAIT` in tests). It passed in both full-workspace runs here and fails in isolation on both base and branch. Recommend a separate intent to widen the test wait; not fixed here (no product or `crates/core` change).
- The Blocked state is shown only through the Stepper capture on the scratch hub (runner row set to `blocked` in the scratch DB, per the plan's deviation note). No automated end-to-end test hits it with a live runner. Unit coverage of Blocked (rail, `rail_state`, `badge_class`) is in place.
- Not verified: the monitor sidebar Stepper/Badge pages (out of scope; P5). The `ssr` server binary had to be rebuilt after `cargo leptos build --release` to embed the UI (plan deviation, confirmed: leptos build alone yields "UI assets not embedded").

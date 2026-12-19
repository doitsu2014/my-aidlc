# Test report: v4 UI P3: Board and the Needs-you inbox

Branch `doitsu2014/v4-ui-p3-p5-p6`, implementation commits 4d2e452..99f3b40 on base 2cc02f0. Run from `/Users/ductranhuu/orca/workspaces/my-aidlc/noddy`. No product code was changed.

## Commands run

- `cargo fmt --check` - exit 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` - exit 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` (plan gate item 3, verbatim) - exit 0
- `cargo leptos build --release` - exit 0
- `grep -o '\.max-w-3xl\|\.opacity-75\|aria-invalid' target/site/pkg/dtech-aidlc-web.css | sort -u` - exit 0, prints exactly `.max-w-3xl`, `.opacity-75`, `aria-invalid`
- `cargo test --locked --workspace --no-fail-fast` (run after the leptos build so `site_css_is_csp_safe` runs) - exit 0
- `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` - prints nothing (grep exit 1); same against base 2cc02f0 - nothing
- `grep -n 'style=' crates/web/src/app/*.rs` - prints nothing (exit 1)
- `grep -rn '\.token\.' crates/web/src/app --include='*.rs' | grep -v client.rs` - prints nothing
- `grep -n 'href="/settings#hub-repos"' crates/web/src/app/board.rs` - nothing
- `grep -n 'All intents finished Maintain — Mark Done?' crates/web/src/app/board.rs` - nothing
- `cargo build --locked --release -p dtech-aidlc` and `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr` - exit 0 (for the throwaway server)
- Throwaway browser spot check: `dtech-aidlc init --hub`, `task new`, then `dtech-aidlc-web --port 7439 --no-run` with its own `DTECH_AIDLC_HOME=/private/tmp/claude-501/p3-test/home`, driven by headless Chrome over CDP (`/private/tmp/claude-501/p3-test/scripts/spot.mjs`, results `/private/tmp/claude-501/p3-test/spot.json`) - exit 0. Server and Chrome stopped afterwards. The user's server on 127.0.0.1:7420 (PID 3985) was not touched and is still listening.

## Results

- Test suite: 561 passed, 0 failed, 0 ignored across all workspace targets (unit, integration, doc). `github::tests::login_device_parses_code` passed on this run, so no flake occurred and no rerun was needed.
- Clippy (workspace and wasm/hydrate): clean under `-D warnings`.
- Build: `cargo leptos build --release` succeeds. Built CSS contains `.max-w-3xl`, `.opacity-75` and `aria-invalid`.
- CSP: no change to `CSP` or `page_csp` or any CSP directive line. No `style=` in `crates/web/src/app/*.rs`.
- Browser spot check on a fresh hub (HEAD build): one `GET /api/tasks` and zero `GET /api/tasks/{id}` on a fresh `/board#token=...` load; the Settings link is `/settings#token=<t>&hub-repos`; `N` opened the New task modal; a blank Create showed "Title is required." with `aria-invalid="true"`, `aria-describedby="title-error"`, modal width 480, and 0 `POST /api/tasks`; `N` while the modal was open left one dialog; navigating to Settings caused exactly one more `GET /api/tasks`; the Settings link opened in a new tab without a 401 notice and landed on Settings. Sidebar count was absent with 0 items.

## Acceptance criteria check

Evidence key: TEST = automated test or grep run by me in this session; BROWSER-EXISTING = reused `/private/tmp/claude-501/p3-loop/checks.json` and `shots/` (created 23:33-23:38, a few minutes before the last fix commit 99f3b40 at 23:39; the one-fetch-per-navigation numbers in it match that fix); BROWSER-NEW = my own spot check above.

- AC1 - pass (TEST) - `monitor::http::tests::tasks_api` ok; `/api/tasks` rows with `intents_detail` equal `/api/tasks/t-0001`.
- AC2 - pass (TEST) - `task::tests::list_rows_match_detail` and `task_detail_rows_and_unreadable` ok.
- AC3 - pass (TEST) - `hub` tests `task_json_unchanged` and `start_under_task` ok; `central_db` target ran and passed (all targets 0 failed).
- AC4 - pass (TEST + BROWSER-EXISTING + BROWSER-NEW) - fresh Board: 1 `GET /api/tasks`, 0 per-task GETs (checks.json `ac4_fresh`; spot check `fresh`). After Retry: 1 POST retry then 1 `GET /api/tasks` (`ac8.all_api`). Grep: `board.rs` `api/tasks/` matches are only `NeedsYou` done (line 267) and `TaskView` (592, 617, 718), plus `/api/tasks` POST in `NewTask`; the other `LocalResource`s (Usage, TaskView, intent, events) are not in `TaskCard`. The browser network log "attached to the PR" is not attached by me (see Gaps).
- AC5 - pass (TEST) - `format::tests::needs_you_orders_awaiting_blocked_ready` ok.
- AC6 - pass (TEST) - `board::tests::needs_you_strip_shows_three_then_more` ok. Screenshot `board-default-dark.png` shows 3 cards, "+2 more", heading badge 5.
- AC7 - pass (TEST + BROWSER-EXISTING) - `client::tests::token_link_with_and_without_token` and `needs_you_awaiting_card_links_review_to_decision` ok. checks.json `ac7`: href equals `/board/intent/apple-pay-wallet#token=<t>&decision`; new tab: no sign-in 401 notice, decision card at top 293; same tab: hash `#token=<t>&decision`, card in view.
- AC8 - pass (TEST + BROWSER-EXISTING) - `needs_you_blocked_card_has_retry_and_open` ok. checks.json `ac8`: 1 retry POST, then 1 `GET /api/tasks`, item left the strip, count 5 to 4.
- AC9 - pass (TEST + BROWSER-EXISTING) - `needs_you_ready_card_has_mark_done` ok; old banner grep empty. checks.json `ac9`: 1 done POST, 1 `GET /api/tasks`, task in Done column (count 4), gone from strip, count to 3.
- AC10 - pass (TEST + BROWSER-EXISTING + BROWSER-NEW) - `sidebar::count_tests::needs_you_count_shows_two` and `needs_you_count_hidden_at_zero_none_and_error` ok. checks.json `ac10`: count 5 on Board, Task, Intent, Monitor, Extensions, Settings, and Board again, with 1 `GET /api/tasks` per navigation; Mode 1 (`mode1`): no count, 0 `/api/tasks`. Spot check: no `.count` with 0 items.
- AC11 - pass (TEST) - `format::tests::rail_label_you_blocked_plain_unreadable` and `board::tests::task_card_rails_and_chips` ok.
- AC12 - pass (TEST) - `board::tests::task_columns_counts_and_done_more` ok. Screenshot shows New 1 / Active 3 / Done 3 with "Show 2 more".
- AC13 - pass (TEST + BROWSER-EXISTING + BROWSER-NEW) - `repo_banner_links_to_settings_repos`, `task_columns_empty_show_create_and_placeholders` and `hub_js_strings` ok; the `/settings#hub-repos` grep is empty. Browser: href `/settings#token=<t>&hub-repos`; new tab lands on Settings with Repos selected and no 401 (checks.json `ac13`; spot check `settings_tab`). The spot-check screenshot shows "Nothing running", "—" and the empty-hub banner. "No tasks." plus "Create the first task" is shown in `empty-hub-light.png`.
- AC14 - pass (TEST + BROWSER-EXISTING + BROWSER-NEW) - `board::tests::new_task_static_fields` and `app::tests::modal_narrow_toggles_width` ok; built CSS has `aria-invalid` and `.max-w-3xl`. Browser: "Title is required.", `aria-invalid="true"`, `aria-describedby="title-error"`, Create disabled, 0 POSTs, width 480 (checks.json `ac14`; spot check `validation`). Screenshot `newtask-validation-dark.png` shows the red border, placeholder and "No repos yet — add one in Settings → Repos.".
- AC15 - pass (TEST + BROWSER-EXISTING + BROWSER-NEW) - `palette::tests` `n_and_upper_n_new_task`, `n_in_editable_is_none`, `n_with_ctrl_meta_or_alt_is_none`, `n_with_overlay_or_dialog_is_none`, `shortcuts_list_n` ok. Browser: `N` opens New task; second `N` while open does nothing; `N` in the palette input types "n"; `?` lists N; repeat does not reopen (checks.json `ac15`); spot check reconfirmed the open and the in-modal no-op.
- AC16 - pass (TEST) - CSP and `page_csp` diff prints nothing; `app_sources_are_csp_safe`, `cards_keep_their_padding`, `tailwind_classes_match_design`, `site_css_is_csp_safe` ok; `style=` grep empty.
- AC16b - pass (TEST) - `monitor::http::tests::token_stays_in_the_header` ok; `.token.` grep outside `client.rs` empty.
- AC17 - pass (BROWSER-EXISTING) - dark and light screenshots exist for Board default, empty hub, New task default and validation in `/private/tmp/claude-501/p3-loop/shots/` (`board-default-*`, `empty-hub-*`, `newtask-default-*`, `newtask-validation-*`), with mockup captures `mock-full-dark.png` and `mock-full-light.png`. I viewed the Board dark and light, validation dark and empty-hub light images: they show the expected layout and colours in both themes. I did not do a pixel-level side-by-side with the mockup; attaching them to the PR is a Deploy step.
- AC18 - pass (TEST) - `cargo test --locked --workspace` exit 0, clippy exit 0, `cargo leptos build --release` exit 0.
- AC-P3-01 - pass - see AC1 (and AC3 for the CLI).
- AC-P3-02 - pass - see AC4.
- AC-P3-03 - pass - see AC7, AC8, AC9.
- AC-P3-04 - pass - see AC10.
- AC-P3-05 - pass - see AC13.

## Gaps

- Browser-only parts of AC7, AC8, AC9, AC10 (six pages, Mode 1), AC15 (palette and `?`) and AC17 rest on the existing p3-loop evidence, not re-run by me. That evidence was captured minutes before the final fix commit 99f3b40 ("refetch tasks on every navigation"). My throwaway spot check on the HEAD build re-confirmed the fetch count on load and on navigation, the N shortcut, modal validation and the Settings link; it did not re-run Review, Retry, Mark Done or the six-page count (the throwaway hub has no intents).
- The "browser network log attached to the PR" (AC4) and the screenshots-next-to-mockup in the PR (AC17) are Deploy-stage attachments, not produced here. checks.json `ac7.new_tab.status401` is the request count (11), not a 401 count; `signin_401: false` is the real signal.
- Flakes: none seen. The known `github::tests::login_device_parses_code` passed.
- Not covered: Windows CI link error is pre-existing and was not run; timing-based freshness (no timer by design); out-of-order refresh responses (documented `ponytail:` display-only risk) have no test.

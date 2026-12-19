# Test report: v4 UI P5: Monitor

Branch `doitsu2014/v4-ui-p3-p5-p6`, implementation commits `0494ed7..HEAD` (10 commits, HEAD `072c28d`). Run 2026-12-19 on a heavily loaded machine (load average 56-73 during the first test run).

## Commands run
- `cargo fmt --check` — exit 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — exit 0
- `cargo clippy --locked -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` — exit 0
- `cargo leptos build --release` — exit 0
- `cargo build --release -p dtech-aidlc-web --features ssr` — exit 0 (so the served binary carries the new wasm and assets)
- `cargo test --locked --workspace --no-fail-fast` — exit 101 (2 failures, both explained below; neither is in code changed by this intent)
- `cargo test --locked -p dtech-aidlc-core --lib github::tests::login_device_parses_code` — exit 0 (1 passed; known flake)
- `cargo test --locked -p dtech-aidlc --test central_db concurrent_telemetry_writers` — exit 0 (1 passed in 2.04 s)
- `cargo test --locked -p dtech-aidlc --test central_db` (whole binary, load average down to 25) — exit 0 (17 passed, 0 failed)
- AC grep and diff checks against base `0494ed7` (AC2, AC7, AC14, AC16): see the criteria below.
- Browser run: four fresh throwaway servers, `target/release/dtech-aidlc-web --port <n> --no-run` with a fresh `DTECH_AIDLC_HOME` each under `/private/tmp/claude-501/p5-loop/` (`fresh-hub` :7451, `fresh-m1` :7452, `fresh-old` :7453, `fresh-empty` :7454), seeded with `scripts/seed.py` (hub main + api small; api main + web small; old-only events; empty). Headless Chrome on its own debugging port 9333 and a fresh profile. `node scripts/check.mjs` — exit 0, output `/private/tmp/claude-501/p5-loop/t-check.out`. All servers and Chrome were stopped afterwards by PID; port 7420 (PID 3985) was never touched and is still running. `pgrep -fl "claude -p"` matched only my own shell wrapper (no real `claude -p` process) before and after; the harness starts with `--no-run`.
- Harness safety review: `check.mjs` talks only to `127.0.0.1:7451-7454` (apps) and `127.0.0.1:9333` (DevTools), plus `file://` for the mockup shots. `seed.py` writes only to the given scratch sqlite file.

## Results
- Format, clippy (native, all targets) and wasm (hydrate) clippy: clean, no warnings.
- `cargo leptos build --release`: ok. Release SSR binary rebuilt.
- Workspace test run 1: 576 passed, 2 failed, 0 ignored.
  - `github::tests::login_device_parses_code` (core lib) failed; re-run alone passes. This is the known pre-existing flake. Reported as a flake.
  - `concurrent_telemetry_writers` (`tests/central_db.rs:668`, "child 0 ... ms 10681", asserts each child under 5000 ms) failed twice while the machine load average was 56-73. Passes alone (2.04 s) and passes in the whole `central_db` binary once load dropped (17/17). This test exercises `crates/core`/`crates/cli`, which this intent does not change (`git diff 0494ed7 --stat -- crates/core crates/cli` is empty). Verdict: load-induced timing flake, not a P5 regression. Reported as a flake.
  - Effective result: every test passes on a re-run. All 114 monitor-related tests pass, including the CSP tests (`assets_are_csp_safe`, `ext_js_served_and_csp_safe`, `app_sources_are_csp_safe`, `pages_are_csp_safe`, `site_css_is_csp_safe`) and `tailwind_classes_match_design`.
- Browser: `118/118 passed` (script prints 118 PASS lines, exit 0), in dark and light at 1440 px, in Mode 1 and in a hub, plus the old-events and empty-registry servers.
- Screenshots (16 PNG): `/private/tmp/claude-501/p5-loop/shots/`
  - app: `default-{dark,light}.png`, `intent-selected-{dark,light}.png`, `empty-range-{dark,light}.png`, `no-repos-{dark,light}.png`
  - mockup (from `docs/design/pages/monitor.html`): the same names with `-mock.png`
  - Light differs from dark (sha256 prefixes): default `549f3f6f40e0` vs `69779ee55250`; intent-selected `880d9f4153d0` vs `56bd0f881559`; empty-range `2ac9a8a935ec` vs `71af34b0fda8`; no-repos `ef8d84b58bb9` vs `5e6301ecf6f7`.
  - I opened `intent-selected-light.png`: timeline first, four KPI cards with sparklines, Activity and Agents cards, Intents, Events filter bar, Sessions last, sidebar Intents list with rails. It renders as specified.
- The builder's earlier screenshots were moved to `/private/tmp/claude-501/p5-loop/shots-builder/` (not used as evidence).

## Acceptance criteria check
- AC1 — pass — SSR: `monitor::http::tests::monitor_page_has_every_br_mon_01_panel` ok. Browser: every R1 element exercised in AC3-AC13 (all PASS). The PR checklist mapping each BR-MON-01 item to its id is a Deploy-stage artifact and does not exist yet (not checked).
- AC2 — pass — `app::format::tests::updated_label_formats_local_time_and_offset` ok. `grep -rn "tz_label\|NOREPOS\|Auto-refresh (5 s)" crates/web/src` prints nothing (grep exit 1).
- AC3 — pass — SSR `monitor::http::tests::monitor_toolbar_is_seg_switch_and_refresh` ok. Browser (both mode1 and hub): `PASS AC3 #updated format`, `Live on polls /api/events ~5 s` (2-3 requests in 11 s), `#auto off -> aria-checked=false, no .on`, `Live off: no /api/events for 12 s :: 0`, `#refresh makes exactly one /api/events`.
- AC4 — pass — `PASS AC4 [mode1|hub][dark|light] sparkline colours = computed vars` (four sparklines equal the computed `--color-accent`, `--color-info`, `--color-st-plan`, `--color-err`). Existing `change` tests pass unedited.
- AC5 — pass — Unit tests `app::format::tests::series_var_picks_stage_hue_series_or_other` and `app::monitor::tests::compute_by_stage_only_for_agent_time` ok. Browser in all four mode/theme combinations: `AC5 Stage+Agent time: every dataset = --color-st-<label>`, `Tokens disables Group-by Agent and Stage`, `Tokens never uses stage hues`.
- AC6 — pass — `PASS AC6 [mode1|hub] light: sparklines = light computed vars`, `light: activity = light stage vars`, `light values differ from dark (accent, err, st-*)`, `drawn colours changed dark -> light`, `no refetch, no reload (dark->light)`, `dark again: all charts = dark vars`, `no refetch, no reload (light->dark)` (resource entry count unchanged, `window.__mark === 1`).
- AC7 — pass — `app::tests::stage_chip_renders_known_empty_and_other` ok. `grep -n 'class="stage"' crates/web/src/app/*.rs` matches only `crates/web/src/app/mod.rs:321`.
- AC8 — pass — `app::monitor::tests::compute_agent_without_name_has_empty_stage_and_sorts_last` ok. Browser `PASS AC8 [mode1|hub][dark|light] agents: stage chips, (no agent) row with muted dash, err cells`.
- AC9 — pass — Existing `monitor::http::tests::intents_table_shows_usage`, `repo_column_only_under_all_repos` (http and format) and `pages_and_sidebar_nav` pass unedited (no edits to existing tests in the diff). Browser `PASS AC9 ... intents row click: #trace=key, timeline shown, #count n = row events` (4 runs) and `PASS AC9 [hub] hub-root rows link to /board/intent/<id>, others do not` (dark, light).
- AC10 — pass — SSR `monitor::http::tests::monitor_events_filter_bar_labels_and_count` ok. Browser `PASS AC10 ... Stage cells are .stage chips, Outcome cells .badge ok/err`, `Outcome error then search lowers #count`, `#f-clear resets selects, search and picked intent` (all four runs).
- AC11 — pass — Browser `PASS AC11 ... #timeline is the first visible section, after hidden #cap`, `header id and "n events · k errors"`, `one .stage chip per span group`, `#timeline-clear hides it, #trace = all` (all four runs). Unit tests `compute_trace_input_filters_events_and_builds_timeline`, `compute_timeline_groups_runs_of_one_span` ok.
- AC12 — pass — SSR `monitor::http::tests::monitor_sessions_card_is_last` ok. Browser `PASS AC12 ... #sessions-q filters session rows` (all four runs).
- AC13 — pass — Unit `side_intents_newest_first_capped_at_eight`, `side_intents_rail_matches_intents_row`; SSR `app::sidebar::list_tests::monitor_intents_list_renders_id_count_rail_and_current` and `monitor_intents_list_without_rows_renders_nothing` ok. Browser `PASS AC13 ... sidebar = newest table intents (<=8), same rails and counts`, `sidebar click sets #trace, shows #timeline, aria-current`, `7d drops the 10-day-old intent from table and sidebar`, `repo 'web'|'api' shows only its intents`, `/settings has no Intents list; back on /monitor it returns` (all four runs).
- AC14 — pass — `grep -nE "Tasks|rail_state" crates/web/src/app/monitor.rs` prints nothing (grep exit 1). Browser `PASS AC14 ... no wait/blocked rail segments` (all four runs, rails present).
- AC15 — pass — SSR `monitor::http::tests::monitor_empty_states_render_hidden` ok. Browser `PASS AC15 [old][dark|light] 7d shows #range-empty, hides chart` ("Nothing ran in the last 7 days."), `Show All: All pressed, chart back`, `PASS AC15 [empty][dark|light] #no-repos visible, #tiles not`. Screenshots `empty-range-*.png`, `no-repos-*.png` and the matching `-mock.png` files exist in `/private/tmp/claude-501/p5-loop/shots/`.
- AC16 — pass — Against base `0494ed7`: `git diff 0494ed7 -- crates/web/src/monitor/http.rs` is one hunk (`@@ -3920,0 +3921,160 @@`, inside `pub(crate) mod tests`, after `#[cfg(test)]` at line 1209). `server.rs` is one added line `".switch",` at line 1234, inside `mod tests`. CSP tests pass with no assertion edits. `git diff 0494ed7 -- crates/web/src/app | grep '^+' | grep -c 'style='` prints 0. `grep -E 'class="rail"|"badge '` on added app lines prints nothing. `git diff --stat 0494ed7 -- crates/core crates/cli` is empty. Note: the spec literally says `git diff main`. Against `main` the numbers for `style=` (0) and http.rs/server.rs are the same, but `crates/core/src/task.rs` differs (39 insertions) because of commit `4d2e452` from the earlier P3 work on this branch (before `0494ed7`), not from P5. I used `0494ed7` as instructed.
- AC17 — pass for tests, lint and build; PR part not checked — `cargo test --locked --workspace` is exit 101 on first run only because of two timing flakes (above); each passes on re-run and the monitor and CLI tests pass. clippy exit 0, `cargo leptos build --release` exit 0. The 8 screenshots (default, intent selected, empty range, no repos, each in dark and light) and the 8 matching mockup states exist under `/private/tmp/claude-501/p5-loop/shots/`. Attaching them to a PR is a Deploy-stage step; no PR exists yet, so that part is not checked.

## Gaps
- No acceptance criterion failed.
- Not checked: the PR contents of AC1 (BR-MON-01 checklist) and AC17 (screenshots attached to the PR). The PR is a Deploy-stage artifact. The screenshots are ready.
- Flakes (both outside this intent's changes, both pass on re-run):
  - `github::tests::login_device_parses_code`: known pre-existing flake.
  - `concurrent_telemetry_writers` (`tests/central_db.rs`): asserts each of 8 child processes finishes under 5 s; failed twice at machine load 56-73, passed at load 25 and alone. Consider a CI note, but it is unrelated to P5.
- The Windows CI link error is pre-existing and was not testable here.
- Browser checks are timing-based (Live polling counts, 12 s windows) and ran on a loaded machine; they passed 118/118 on the first run with no retries. The harness is not part of CI (decision T), so AC3-AC6 and the browser parts of AC8-AC15 have no automated regression net beyond the SSR and unit tests.
- Visual comparison against the mockups was by screenshot pair only; I eyeballed only `intent-selected-light.png`. No pixel-diff was run.

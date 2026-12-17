# Test report: v3 P1, machine-wide registry and one monitor in `dtech-aidlc-app serve`

Branch `feat/v3-p1-registry-monitor`, HEAD `cfcee51`. Tree state: only the parent intent's `state.json` modified and this intent's directory untracked; no source file was changed by the tester. `S` = `/private/tmp/claude-501/s/313868899274/scratchpad`.

## Commands run

| # | Command | Exit |
|---|---|---|
| 1 | AC24 guard: `ls ~/.dtech-aidlc` (absent), `touch $S/marker`, `e1=n`, then `cargo test --workspace --locked`, `e2=n`, `find ~/.dtech-aidlc -newer $S/marker` | cargo test 0, printed `HOME-UNCHANGED` |
| 2 | `cargo clippy --workspace --locked --all-targets -- -D warnings` | 0 |
| 3 | `cargo build --workspace --locked` | 0 |
| 4 | AC23 greps: `grep -n "TcpListener::bind" crates/app/src/monitor/mod.rs`; `grep -rnF "0.0.0.0" crates/app/src`; `grep -rnF '"::"' crates/app/src` | 0 / 1 (no match) / 1 (no match) |
| 5 | AC24/AC25 greps: `grep -n "DTECH_AIDLC_HOME" tests/common/mod.rs crates/app/tests/serve.rs tests/registry.rs tests/session_usage.rs tests/telemetry.rs`; `grep -n '^version = "2.14.0"' Cargo.toml`; `grep -n "2.14.0" CHANGELOG.md`; `grep -ln "DTECH_AIDLC_HOME" README.md docs/cheatsheet.md docs/runbook.md` | 0 |
| 6 | Real-app check (AC20/AC26 as far as possible without a browser): `DTECH_AIDLC_HOME=$S/mh/home`, `dtech-aidlc install` in two temp repos (`repoA`, `repoB`), delete `repoB`, `dtech-aidlc-app serve --port 17431`, `dtech-aidlc-app token show`, curl `/`, `/monitor`, `/settings`, `/monitor?x=1`, `/api/settings/registry`, `/api/settings/access`, `/api/events`, `/api/usage`, `/api/events?root=nope`, PUT with no Origin, POST on registry. Server stopped by its own PID (42429); `pgrep` confirms none left. | 0 |

## Results

- `cargo test --workspace --locked`: exit 0. Summed over all `test result:` lines: **138 passed, 0 failed, 0 ignored**. Per binary: artifact 4, config 4, e2e 6, install 9, intent_flow 8, mcp 4, registry 4, repos 7, session_usage 15, telemetry 20 (all in `dtech-aidlc`, root `tests/`); `dtech-aidlc-app` lib 18, `crates/app/tests/serve.rs` 4; `dtech-aidlc-core` lib 35. The cli unit-test binaries, app `main.rs` and doc-tests run 0 tests.
- `cargo clippy --workspace --locked --all-targets -- -D warnings`: exit 0, no warnings.
- `cargo build --workspace --locked`: exit 0.
- Real home `~/.dtech-aidlc`: did not exist before, did not exist after, `find -newer` empty, so `HOME-UNCHANGED` was printed.
- Live server run (details under AC20/AC26): all responses as specified; server printed exactly one startup line, no token in any page body.

## Acceptance criteria check

All named tests were found in the `cargo test` output with `... ok` (command 1).

| AC | Verdict | Evidence |
|---|---|---|
| AC1 | pass | `core home::tests::dir_from_rules` ok |
| AC2 | pass | `tests/registry.rs::install_registers_root_once_and_second_repo_adds_one` ok. Live: two `install` runs in two repos produced a `registry.json` with `repoa` and `repob`, canonical `/private/tmp/...` paths |
| AC3 | pass | `tests/registry.rs::invalid_registry_is_an_error_and_untouched` ok (the core `home::tests::invalid_registry_is_an_error_and_untouched` also ok) |
| AC4 | pass | `home::tests::names_are_unique_and_stable` ok |
| AC5 | pass | `http::tests::missing_root_is_listed_and_all_repos_still_ok` ok. Live: with `repoB` deleted, `GET /api/settings/registry` gave `{"roots":[{"name":"repoa",..."status":"ok"},{"name":"repob",..."status":"missing"}]}`; `/api/events` gave `{"events":[],"skipped":["repob"]}` and `/api/usage` gave `{"usage":[],"skipped":["repob"]}`, both 200 |
| AC6 | pass | `tests/telemetry.rs::query_merges_roots_with_repo_name` ok |
| AC7 | pass | `tests/telemetry.rs::usage_same_trace_in_two_repos_is_one_row_per_repo` ok |
| AC8 | pass | `http::tests::authenticated_session_queries_preserve_route_protections` ok. Live: `/api/events?root=nope` returned 400 |
| AC9 | pass | `http::tests::reads_create_no_db_under_roots_or_home` ok. Live: after serving requests the home dir held only `registry.json` and `token`, and `find $S/mh -name '*.db*'` found nothing |
| AC10 | pass | `home::tests::token_is_0600_reused_and_rotates` ok |
| AC11 | pass | `crates/app/tests/serve.rs::token_show_and_rotate` ok |
| AC12 | pass | `http::tests::rotate_invalidates_old_token_at_once` ok |
| AC13 | pass | `http::tests::settings_put_writes_files` ok |
| AC14 | pass | rows in `authenticated_session_queries_preserve_route_protections` ok (includes PUT `Transfer-Encoding: chunked` expecting 400 at `http.rs:674`). Live: no token 401, PUT without Origin 403, POST on `/api/settings/registry` 405 with `Allow: GET, PUT`. The 415, 413, 421 and body-validation rows are verified by the unit test only |
| AC15 | pass | `http::tests::settings_get_shapes` ok. Live: `{"token_masked":"…f249","port_saved":null,"port_listening":17431,"port_default":7420}`, the full token is not present |
| AC16 | pass | `home::tests::port_precedence` ok; `serve.rs::busy_port_is_an_error` ok |
| AC17 | pass | `serve.rs::startup_prints_token_once_and_hint` ok. Live: stderr was the single line `monitor: http://127.0.0.1:17431/monitor#token=<32 hex>  (Ctrl+C to stop)`; the token matched zero times in the bodies of `/`, `/monitor` and `/settings` (started from a dir with no `.dtech-aidlc/`, so no hint expected; hint is covered by the test) |
| AC18 | pass | `tests/registry.rs::monitor_is_alias_of_serve` ok |
| AC19 | pass | `http::tests::pages_and_top_nav` ok. Live: `/`, `/monitor`, `/settings` all 200 `text/html; charset=utf-8` without auth; `/monitor?x=1` 404; markup has `<header id="topbar"`, links to `/monitor` and `/settings`, 0 matches for `id="side"` and 0 for `/board`, `<select id="repo" aria-label="Repo">` and `<option value="">All repos</option>` |
| AC20 | pass (automated) / gap (manual) | `http::tests::repo_column_only_under_all_repos` ok. Live markup contains `<th id="intents-repo" hidden>Repo</th>` and `<th id="events-repo" hidden>Repo</th>`; `app.js:402-403` contains `$('intents-repo').hidden = repo !== '';` and `$('events-repo').hidden = repo !== '';`. The spec's manual browser step (column visible under All repos, hidden after selecting one repo) was not run, see Gaps |
| AC21 | pass | `http::tests::settings_view_is_mode1_subset` ok |
| AC22 | pass | `token_stays_in_the_header`, `assets_are_csp_safe`, `unauthorized_shows_sign_in_again` all ok |
| AC23 | pass | `mod.rs:24: let listener = TcpListener::bind(("127.0.0.1", port))` is the only bind match. `grep -rnF "0.0.0.0" crates/app/src` and `grep -rnF '"::"' crates/app/src` both return nothing (exit 1). The fixed-string form was used as instructed; the regex form matches the vendored `chart.umd.min.js`. The 401/403/421 rows pass in the route-table test |
| AC24 | pass | The spec command ran with a marker file in `$S`: `e1=n`, tests pass, `e2=n`, printed `HOME-UNCHANGED`. `DTECH_AIDLC_HOME` is set in `tests/common/mod.rs` (lines 60, 88), `crates/app/tests/serve.rs:32`, `tests/registry.rs` (12, 62 `env_remove` for the unset-home test, 78), `tests/session_usage.rs:45`, `tests/telemetry.rs` (128, 286). The `Command::new(CARGO_BIN_EXE_*)` sites I listed in `tests/` and `crates/app/tests/` are all covered |
| AC25 | pass | test exit 0 (138 passed), clippy exit 0; `Cargo.toml:6: version = "2.14.0"`; `CHANGELOG.md:5: ## 2.14.0`; the `DTECH_AIDLC_HOME` grep lists `README.md`, `docs/cheatsheet.md`, `docs/runbook.md` |
| AC26 | pass (automated) / gap (manual) | `http::tests::intents_table_shows_usage`, `chart_js_is_served` ok; all 20 `tests/telemetry.rs` tests ok. Manual single-repo browser look (tiles, charts, tables, timeline, auto refresh, theme, timezone) was not performed, see Gaps |

## Gaps

- **AC20 and AC26 manual browser checks were not run.** There is no browser in this environment. Rendering, the Repo column toggling when the select changes, charts, timeline, auto refresh, theme and timezone are only covered by string-level assertions on `INDEX`/`APP_JS` and by the live curl checks of markup; none of the JavaScript behaviour was executed. A human needs to open `dtech-aidlc-app serve` with two registered repos and look.
- The live server run had no telemetry events, so non-empty merged rows through HTTP were verified only by `tests/telemetry.rs` and the http unit tests, not by curl.
- Windows behaviour (no mode bits, `%USERPROFILE%`) is not checked; AC10 mode assertions are Unix-only.
- The live PUT checks stopped at "no Origin gives 403". Successful PUTs (port save, rotate, remove) are verified only by the in-process unit tests (`settings_put_writes_files`, `rotate_invalidates_old_token_at_once`), not against a running server.
- The stderr hint for an unregistered cwd with `.dtech-aidlc/` was not seen live; it is covered by `startup_prints_token_once_and_hint`.
- No flaky tests observed in the single full run; the suite was run once, so flakiness is not ruled out.
- Review items carried from the spec, not test failures: the human security review of the new PUT surface and the fixed token, and the confirmation of the "no `sessionStorage`" plan deviation.

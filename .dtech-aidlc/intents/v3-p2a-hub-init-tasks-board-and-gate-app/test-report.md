# Test report: v3 P2a, hub init, tasks, board and gate approval on the board

Branch `feat/v3-p2a-hub-board`, commits `cfcee51..HEAD` (14 commits, 30 files, +3899/-191). Binaries tested: `target/debug/dtech-aidlc` and `dtech-aidlc-app`, both `2.15.0`.

## Commands run

| # | Command | Exit | Result |
|---|---|---|---|
| 1 | `test -e ~/.dtech-aidlc ...; stat -f '%m' ~/.dtech-aidlc ~/.dtech-aidlc/registry.json ~/.dtech-aidlc/token` (BEFORE) | 1 per path | all three: `No such file or directory` (absent) |
| 2 | `cargo test --workspace --locked` | 0 | 205 passed, 0 failed, 0 ignored (per binary below) |
| 3 | same `stat` (AFTER) | 1 per path | all three still absent, identical to BEFORE |
| 4 | `cargo clippy --workspace --locked --all-targets -- -D warnings` | 0 | no warnings |
| 5 | `grep -n "Command" crates/core/src/{repos,hub,task}.rs` | 1 (no match) | nothing |
| 6 | `grep -rn "TcpStream\|UdpSocket\|reqwest\|ureq" crates/core/src` | 1 (no match) | nothing |
| 7 | `grep -rn "bind(" crates/app/src` | 0 | only `monitor/mod.rs:29 TcpListener::bind((BIND, port))` with `pub const BIND: Ipv4Addr = Ipv4Addr::LOCALHOST` (other hits are test listeners on `127.0.0.1:0`, plus a minified chart.js match) |
| 8 | `grep -rnE "\bgate\(" crates src tests --include='*.rs'` | 0 | callers listed under AC15 |
| 9 | `git diff feat/v3-p1-registry-monitor -- tests crates/app/tests crates/app/src/monitor/http.rs` | 0 | P1 tests only changed by the documented literal edits (see AC21) |
| 10 | manual smoke with `DTECH_AIDLC_HOME=<scratch>/smoke/home`, `DTECH_AIDLC_ACTOR=tester` (see "Manual smoke") | n/a | see below |
| 11 | `dtech-aidlc-app serve --port 57180` (background, killed afterwards by pid; `ps` confirms stopped) | n/a | startup line `monitor: hub "X" -> http://127.0.0.1:57180/board#token=...` |
| 12 | headless Chrome `--screenshot` / `--dump-dom` against `/board`, `/board/task/t-0001`, `/board/intent/board-gate` | 0 | see AC13 |

## Results

`cargo test --workspace --locked`, per binary (passed / failed):

| Binary | Passed | Failed |
|---|---|---|
| cli unittests (main.rs, `dtech-aidlc-mcp`, doc) | 0 | 0 |
| tests/artifact.rs | 4 | 0 |
| tests/config.rs | 4 | 0 |
| tests/e2e.rs | 6 | 0 |
| tests/hub.rs (new) | 10 | 0 |
| tests/install.rs | 9 | 0 |
| tests/intent_flow.rs | 8 | 0 |
| tests/mcp.rs | 4 | 0 |
| tests/policy.rs (new) | 6 | 0 |
| tests/registry.rs | 6 | 0 |
| tests/repos.rs | 8 | 0 |
| tests/session_usage.rs | 15 | 0 |
| tests/telemetry.rs | 20 | 0 |
| dtech-aidlc-app lib unittests (http.rs etc.) | 42 | 0 |
| dtech-aidlc-app tests/serve.rs | 6 | 0 |
| dtech-aidlc-core lib unittests | 57 | 0 |
| **Total** | **205** | **0** |

Clippy: exit 0, no warnings.

AC22 evidence (real home untouched). Command per spec form, run before and after `cargo test --workspace`:

```
BEFORE: stat: /Users/ductranhuu/.dtech-aidlc: No such file or directory   (x3: dir, registry.json, token) -> absent
AFTER:  stat: /Users/ductranhuu/.dtech-aidlc: No such file or directory   (x3) -> absent
```

Identical (absent stays absent). `ls ~/.dtech-aidlc` also fails at the end of the whole session, after the manual smoke (which used only the scratch home).

Manual smoke (temp home and hub under the scratchpad, no real-home access):

- `init --hub <tmp>/hub --name X` twice: rc 0 both, second says `created: false`; `config.json` and `registry.json` byte-identical after run 2 (`cmp`); config has `name:"X"`, `description:""`, gates plan..test `delegated`, deploy/maintain `human`, `max_parallel:1`, `stage_timeout:"30m"`; registry has one entry with `"kind":"hub"`.
- `task new "Refunds"` -> `t-0001`; `task new "Bad" --hints nope` -> `dtech-aidlc: unknown repo hint nope; add it to repos.json`, rc 1, no new folder; `start "Refund API" --task t-0001` -> `task: t-0001`; `task list --json` / `task show t-0001 --json` show status `Active`, `intents:["refund-api"]`, `suggest_done:false`; `repos` in the hub -> `[]`; `task list` in a non-hub dir -> `not a hub: run dtech-aidlc init --hub <dir>, then run this inside it`, rc 1.
- `serve`: `GET /api/app` without token -> 401; with token -> `{"mode":"hub","hub":{"root":"hub","name":"X","description":""}}`; wrong token -> 401. `PUT /api/settings/workflow` (plan -> human) -> 200 and one line `{"group":"workflow","key":"gates.plan","old":"delegated","new":"human","actor":"local","at":...}` in `settings-audit.jsonl`.
- Gate endpoint (intent `board-gate`, Plan `ready`, snapshot `human`), all with the state file hash unchanged afterwards:

| Request | Observed |
|---|---|
| no token | 401 |
| wrong token | 401 |
| `Origin: http://evil.example` | 403 `origin_rejected` |
| POST without Origin | 403 `origin_rejected` |
| `Host: localhost:<port>` | 421 `host_rejected` |
| GET on gate route | 405, `Allow: POST` |
| PUT on gate route | 405, `Allow: POST` |
| `Content-Type: text/plain` | 415 |
| `Content-Length: 5000` | 413 |
| body `nope!` | 400 `bad_request` |
| unknown key `x` | 400 `bad_request` |
| stale revision | 409 `stale_revision` |
| reject with reason `"  "` | 400 `reason_required` |
| stage `design` while at plan | 409 `not_current_stage` |
| unknown intent | 404 `no_intent` |
| valid approve with the revision from `report` | 200 `status:"approved"`, `next:"design"` |

  Resulting history entry: `{"action":"approve","stage":"plan","by":"tester","via":"board","origin":"app","note":"ok","decision":"approve","actor":"local","revision":"fnv1a64:9a591aed525e2bf7:103","reason":"ok"}`.
- `GET /api/intents/board-gate` -> 6 stage rows with status/policy/revision (plan approved/human/revision set; design pending/delegated).
- Headless Chrome `--dump-dom` (15 s virtual time) of `/board`: `Board · X`, `+ New task`, columns `New (2)` (t-0002, t-0003), `Active (1)` (t-0001, "2 intents"), `Done (0)`. `/board/task/t-0001`: `← Board`, `+ Add intent`, `Mark Done`, `Status: Active`, `Repo hints: none`, intents table with `waiting for Design`, Usage block. `/board/intent/board-gate`: tabs `Stages` / `Telemetry`, 6 stage columns with `Policy`, `Revision`, `View artifact`, `design · current`, and an `Audit timeline` with the board approve line. The monitor intents table at `/board` shows the hub rows as links.
- Server killed by pid; `ps` confirms no `dtech-aidlc-app` and no Chrome left.

## Acceptance criteria check

Evidence named as `file::test` is a test that ran and passed in the 205-test run above.

| AC | Verdict | Evidence |
|---|---|---|
| AC1 init hub, idempotent | PASS | `tests/registry.rs::init_hub_twice_is_idempotent`; manual: two `init --hub` runs, `cmp` identical, config and `kind:"hub"` as specified |
| AC2 registry `kind` compat | PASS | `home::tests::p1_registry_loads_as_repos_and_round_trips`, `home::tests::bad_kind_is_an_error`, `home::tests::hub_on_a_repo_path_fails`, `home::tests::hub_entry_writes_kind`; `tests/registry.rs::init_hub_on_a_repo_fails` |
| AC3 `active_hub` table | PASS | `home::tests::active_hub_table`; `crates/app/tests/serve.rs::two_hubs_prints_several_line` and `hub_startup_line` |
| AC4 task new/list/show | PASS (one cosmetic defect, see Gaps) | `tests/hub.rs::task_new_list_show`, `task::tests::next_id_skips_existing`; manual: `t-0001`, `t-0002`, `t-0003`, `--json` shape, bad hint error and no folder, not-a-hub error |
| AC5 start under task | PASS | `tests/hub.rs::start_under_task`; manual: `start --task t-0001` set status `Active`, `intents:["refund-api"]`, and the state shows `task`, `repo_hints`, `repos`; `http.rs::tasks_api` covers 409 `task_done` |
| AC6 suggest_done | PASS | `http.rs::tasks_api` (false with one done and one at Test, true after the other is closed, status still `Active`, board `POST /done` 200 on `t-0002`, 400 on extra key, 409 `task_done`); `tests/hub.rs::task_done_cli_and_suggest` (CLI path); `task::tests::show_repairs_missing_intent_link` |
| AC7 repos validation, old shape | PASS | `repos::tests::add_hub_field_table`, `github_slug_table`, `load_hub_converts_old_shape`; Mode 1 `tests/repos.rs` (8 tests) pass unchanged; `tests/hub.rs::repos_in_a_hub_lists_hub_shape` |
| AC8 path check, no process/network | PASS | `repos::tests::path_check_reads_git_config`; `http.rs::repos_rows_not_checked` (all `access:"not checked"`); greps 5 and 6 return nothing |
| AC9 workflow validation and snapshot | PASS | `http.rs::settings_put_writes_files` and `repos_put_shapes` (field errors), `http.rs::snapshot_vs_board` (human snapshot survives change and approve 200; fresh delegated -> 409 `policy_delegated`), `tests/policy.rs::{snapshot_on_stage_open, snapshot_survives_config_change, no_policy_on_done_or_closed, mode1_never_gets_policy, invalid_config_fails_closed, invalid_config_blocks_mode1_transitions}`, `config::tests::hub_keys_validate`. Note: I did not re-run the individual workflow 400 field bodies by hand, only the PUT 200 path |
| AC9b agent review refused on human | PASS | `tests/hub.rs::agent_review_refused_on_human`, `loop_skill_stops_on_human_policy`; `assets/commands/dtech-aidlc-loop.md` line 16 contains "needs a human decision (gate policy human)... stop the loop"; `tests/intent_flow.rs` (8) pass unchanged |
| AC10 general settings, hub name | PASS (UI part asset-tested only) | `http.rs::settings_get_shapes`, `registry_rows_kind`, `hub_js_title_and_selector` (`document.title`, `textContent`, `hub_name`), `hub_settings_404_in_mode1`, `settings_view_is_mode1_subset`; manual: nav shows `X`, `GET /api/app` returns name |
| AC11 audit and token secrecy | PASS | `http.rs::audit_three_lines_then_rotate` (3 lines, then rotate line `new:"token rotated"`, port/registry write adds nothing), `tests/hub.rs::serve_stderr_and_audit_never_hold_token`; manual: workflow write produced exactly one audit line without token |
| AC12 board routes, Mode 1 404 | PASS | `http.rs::board_routes_hub_vs_mode1` (incl. `BAD..` -> 404), `hub_js_hub_mode_only`, `hub_folder_missing_is_503`; manual: `/board` 200 in hub mode |
| AC13 board UI | PARTIAL: automated parts PASS, manual mockup comparison NOT DONE visually | `http.rs::hub_js_board_strings` (required strings, no `innerHTML` etc.), `snapshot_vs_board`, `stale_revision_board`; `GET /api/intents/<id>` returns 6 rows with `policy`/`revision` (manual). Rendered DOM structure verified through `--dump-dom` (columns, task page, intent page, audit timeline). A pixel comparison with `docs/plans/v3-core-app-hub/mockup.html` was not done (see Gaps). Approval panel on a ready human stage not seen rendered |
| AC14 hub.root and monitor links | PASS | `http.rs::hub_js_monitor_links`, `board_routes_hub_vs_mode1`/`tasks_api` (`root:"payments-hub"`, `name:"Payments Hub"`); manual: monitor rows for hub intents rendered as links, `GET /api/app` root = registry name `hub` |
| AC15 one gate, CLI == board | PASS | `tests/hub.rs::cli_and_board_decisions_are_equivalent` (approve and reject; `by:"tester"`, `via` cli/board, `origin:"app"`); callers of `intent::gate`: `intent.rs:740` approve, `:746` reject, `:965-966` decide (`via "ask"`), `http.rs:869` board handler, `cli/main.rs:183,189` |
| AC16 history fields, reason required | PASS | `intent::tests::gate_history_fields`, `gate_codes_table`, `http.rs::board_approve_history`, `tests/hub.rs::cli_reject_without_note_unchanged`; manual history entry shown above, `reason_required` -> 400 with state hash unchanged |
| AC17 stale revision | PASS | `http.rs::stale_revision_board`, `tests/hub.rs::cli_revision_check`; manual: stale revision -> 409 `stale_revision`, state unchanged |
| AC18 gate status table | PASS | `http.rs::gate_status_table`; manual run covers 401 x2, 403 x2, 421, 405 (GET and PUT, `Allow: POST`), 415, 413, 400 (garbage, unknown key), 404, 409 `not_current_stage`, 409 `stale_revision`, 400 `reason_required`, 200. Not run by hand: `stage:"ship"`, `decision:"maybe"`, missing revision, `[]`, `not_ready`, `policy_delegated` (covered only by the unit test) |
| AC19 ct_eq, bind | PASS | `http.rs::ct_eq_table`, `bind_is_loopback` (`BIND == Ipv4Addr::LOCALHOST`); `serve.rs::startup_prints_token_once_and_hint` / `hub_startup_line`; manual startup line starts with `monitor: ` and has `http://127.0.0.1:` |
| AC20 token only in header/rotate | PASS | `http.rs::token_stays_in_the_header`, `assets_are_csp_safe`, `token_only_in_rotate_response` (loops over the hub routes, POST/PUT valid and invalid) |
| AC21 build, P1 unchanged, version | PASS | cargo test 205/0 and clippy exit 0; `dtech-aidlc --version` -> `dtech-aidlc 2.15.0`; `git diff` of P1 tests shows only the documented edits: `hub: false` added to `Root` literals in `tests/common/mod.rs` and `tests/telemetry.rs`, `register`/`Ctx`/`serve` call updates in `http.rs` tests; `tests/intent_flow.rs` unmodified, `tests/repos.rs` only gained 25 added lines (no removals); `tests/hub.rs::approve_json_gains_only_revision` |
| AC22 real home untouched | PASS | BEFORE and AFTER both: all three paths absent (output in Results); identical |

## Gaps

1. **AC13 manual mockup comparison not done.** Headless Chrome `--screenshot` captured the page before `hub.js` rendered (the PNG still showed the monitor view with `Board` highlighted, identical across three routes) even with `--virtual-time-budget=20000` and `--timeout=6000`; `--dump-dom` after 15 s shows the correct board DOM. So I verified structure from the DOM text, not visually. A human should open `/board`, a task and an intent next to `docs/plans/v3-core-app-hub/mockup.html` (columns, New task modal with repo-hint chips, Approval panel on a ready human stage). I also did not exercise the New task modal or the Approval panel buttons in a real browser; those rely on asset string tests only.
2. **Defect (cosmetic, not blocking): `dtech-aidlc task new "<title>"` text output prints the unrelated line `No intents yet. Start one with /dtech-aidlc-plan <idea> ...`** instead of the new task id (the `--json` output is correct, and the task is created). The text rendering of `task show` and `task list` goes through the generic `render()` and looks like a loose table (`task list` ends with a stray `-   -   -   -` row). Spec AC4 only checks `--json`, so no AC fails. Source: `crates/cli/src/main.rs` task arms (about lines 153-170) returning to the generic `render` (line 221). Not fixed (tester does not change product code).
3. **Observation: a rejected gate request for a nonexistent intent id (`POST /api/intents/nope/gate`, 404) leaves a telemetry event.** The monitor then lists a phantom intent `nope` ("plan 1/6, 1 error") with a link to `/board/intent/nope`. No folder is created (`ls intents/` shows only `board-gate`, `refund-api`), no state change. Not in the spec; probably the existing `traced` behaviour (P1/Mode 1 equivalent not checked). Worth a look by the reviewer.
4. Not run by hand against the live server (covered only by unit/route tests): gate rows `stage:"ship"`, `decision:"maybe"`, missing revision, body `[]`, `not_ready`, `policy_delegated`; workflow `PUT` 400 field names; repos add/edit/delete over HTTP; `Check access` is P2b and absent as specified.
5. Not checked: Mode 1 live smoke of `serve` (covered by `board_routes_hub_vs_mode1`, `hub_settings_404_in_mode1`, `serve.rs`); several-hubs startup line by hand (covered by `two_hubs_prints_several_line`); Build-stage board approve on a git-backed hub (route test exists per AC13 wording, not re-run manually); Linux (`stat -c %Y`) variant of AC22.
6. No flaky tests seen (single full run; tests with a real child `serve` process in `tests/hub.rs` and `crates/app/tests/serve.rs` use an ephemeral port). The loop-manager/tester reports and `dtech-aidlc review` flows were exercised only through the integration tests.
7. Spec-level deviations accepted in the spec itself and not re-litigated here: `via` values (`agent-review`, `ask`) are not renamed, and a bad `Host` gives 421 (the manual run confirms 421).

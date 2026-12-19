# Test report: v4 UI P6: Extensions, Settings and Vim

Tested at HEAD 535cfea (branch doitsu2014/v4-ui-p3-p5-p6), working tree clean apart from the untracked intent folder. Disk before and after: 391 GB free (56% used), no pressure. `pgrep -fl "claude -p"` before and after: nothing. The user's server (PID 3985, 127.0.0.1:7420) was never touched and was still listening at the end. Throwaway servers on 7461 and 7462 were stopped (`lsof` shows nothing listening).

## Commands run

- `df -h .` (before, and after every gate command) — 0 (391 GB free)
- `cargo fmt --check` — 0
- `cargo clippy --workspace --all-targets -- -D warnings` — 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` (CI "Clippy (wasm)" step) — 0
- `cargo leptos build --release` — 0
- `cargo test --locked --workspace --no-fail-fast` (after the leptos build) — 0
- AC2 grep: `git diff b536149 -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -nE '^[-+].*(const CSP|fn page_csp|format!\("default-src)'` — grep exit 1, prints nothing
- AC15 `git diff b536149 --stat -- crates/core crates/cli` — 0, empty output
- AC15 `git diff b536149 -- crates/web/src/monitor/http.rs | grep -E '^\+.*"/api/'` — grep exit 1, prints nothing
- AC17 `git diff b536149 -- crates/web/src/app | grep -E '^\+.*style='` — grep exit 1, prints nothing
- AC10 awk/grep for `<textarea` before the first `#[cfg(…test…)]` in extensions.rs and board.rs — prints nothing; `grep -c '<MarkdownEditor'` gives extensions.rs 3, board.rs 2
- AC14 awk command from the spec over extensions.rs and settings.rs — prints nothing
- AC3 `grep -rn dtechEditorLoad crates/web/src/app` — only editor.rs (lines 9, 11, 174)
- `cd crates/web/editor && npm ci --prefer-offline` — 0 (cache or network available; esbuild postinstall script reported "not approved", the build still ran)
- `cd crates/web/editor && ./build.sh` — 0 (editor.min.js 696,085 bytes)
- `git diff --exit-code` (after the rebuild) — 0 (bundle and THIRD_PARTY_NOTICES.txt reproduce byte for byte)
- `cargo build --release -p dtech-aidlc-web --features ssr` — 0
- `cargo build --release -p dtech-aidlc` — 0 (up to date)
- Throwaway hub: `DTECH_AIDLC_HOME=/private/tmp/claude-501/p6-loop/test-home/home-hub dtech-aidlc-web --port 7461 --hub hub --no-run` — started, "runner: not started (--no-run)"
- Throwaway Mode 1: `DTECH_AIDLC_HOME=…/test-home/home-m1 dtech-aidlc-web --port 7462 --no-run`, run from `…/test-home/fixture/app` — started
- `node crates/web/editor/check.mjs '<7461 first-open URL>'` — 0 (JSON in `/private/tmp/claude-501/p6-test/check-7461.json`)
- `node crates/web/editor/check.mjs '<7462 first-open URL>'` — 0 (JSON in `/private/tmp/claude-501/p6-test/check-7462.json`)
- `shasum -a 256` of the 14 dark/light screenshots and their design mocks — 0
- Viewed `ext-default-light.png` and its mock, and `settings-workflow-dark.png` and its mock — done

The fixture under `test-home` is a copy of the builder's scratch fixture (hub, repo, one intent waiting at a human gate, state databases with paths rewritten), so the real hub and `~/.dtech-aidlc` were not involved. The hub is registered under the slug `hub`, so `--hub hub` replaced `--hub "P6 check"` (the displayed name is still "P6 check").

## Results

- Build: `cargo leptos build --release` passed. The ssr release binary was rebuilt and served.
- Suite totals: 24 test binaries, **609 passed, 0 failed, 0 ignored**.
  - Per binary (largest): core 178, web lib 237, runner 29, hub 22, session_usage 15, parity 15, central_db 17, serve 10, telemetry 20.
- Failures: none. The known flakes (`github::tests::login_device_parses_code`, `central_db` `concurrent_telemetry_writers`, `tests/serve.rs` `startup_prints_token_once_and_hint`) all passed in the full run, so no re-run was needed and no flake was observed.
- Clippy (native and wasm32) and `cargo fmt --check`: clean, no warnings.
- New and frozen tests seen passing by name: `markdown_editor_ssr`, `editor_js_is_served`, `editor_js_is_csp_safe`, `monitor_loads_editor_only_via_loader`, `editor_defers_owner_callbacks`, `no_textarea_outside_editor`, `gate_reason_call_has_no_callbacks`, `gate_reason_editor_has_no_ex`, `ex_attr_maps_flags`, `editable_target_editor_host_is_editable`, `shortcuts_never_fire_from_editor`, `segments_*` (5), `section_from_hash_selects_the_linked_section`, `next_tab_arrow_up_down`, `policy_preview_describes_the_gate_policy`, `settings_default_gates_match_core`, `workflow_form_ssr`, `settings_v4_section_list`, `ext_page_v4_tree`/`_editor_card`/`_resolved_pane`, `wizard_close_has_aria_label`, `token_stays_in_the_header`, `ext_js_mode_gates_save`, `settings_has_one_tabpanel`, `settings_view_is_mode1_subset`, `hub_js_strings`, `new_task_static_fields`, `pages_are_csp_safe`, `app_sources_are_csp_safe`, `assets_are_csp_safe`, `items_repo_mode_settings_are_access_and_registry`, `settings_put_writes_files`.
- Diff of `http.rs` against b536149: the only removed lines are in `token_stays_in_the_header` (doc comment and the THEME_KEY and `set_item(` assertions); the other changes are additions (`EDITOR_JS`, new tests). `server.rs` has one changed line (the `page_or_asset` list). No frozen test body changed.
- Browser, hub on 7461: `check.mjs` exit 0, `"ok": true`, **23 of 23 checks true**, `violations: []`, `cspConsole: []`, `pageErrors: []`, `failedResponses: []`. The only console error is the expected 404 from the forced bundle-404 fallback case. The only dialog is the expected `confirm "Discard this new task?"`.
- Browser, Mode 1 on 7462: `check.mjs` exit 0, `"ok": true`, **4 of 4 checks true**, `violations: []`, `monitorRequestedEditor: false`.
- No token appears in the JSON or stderr output (grep count 0).
- Screenshots: 14 PNGs (7 states by dark and light) exist; for all 7 states the light sha256 differs from the dark one (and each design mock pair differs too).

## Acceptance criteria check

- AC1 — pass — 7461 run: `mounted: true`, `hubPuts: [{path: /api/extensions/hub/template/design, dry_run: false}]` (exactly one), `saved: true`, `violations: []`, `cspConsole: []`, exit 0. Plan doc P6 section (read in the diff): "Chrome (headless): checked; Firefox: not checked (not installed); Safari: not checked (WebDriver disabled)", the seven pins, esbuild 0.28.2, and the sha256 9f5dc8db… that matches `shasum -a 256 crates/web/src/monitor/assets/editor.min.js` now. The fail-path grep is not applicable (spike passed).
- AC2 — pass — CSP diff grep prints nothing; `pages_are_csp_safe`, `app_sources_are_csp_safe` and `assets_are_csp_safe` pass in the full run; check.mjs shows `violations: []`.
- AC3 — pass — `editor_js_is_served` and `editor_js_is_csp_safe` pass (they cover status, content type, 404 with query, banner with the pins, licence notice text and `== name@` headers); `monitor_loads_editor_only_via_loader` passes; check.mjs `monitorRequestedEditor: false` on both servers; `dtechEditorLoad` appears only in editor.rs; `npm ci && ./build.sh && git diff --exit-code` exit 0, so the notices and bundle are reproducible. Not independently checked: `build.sh` failing on a non-MIT package (builder has a `licfail` scratch; I did not re-run it).
- AC4 — pass — `markdown_editor_ssr` passes. check.mjs: `fallback` (bundle forced to 404): textarea stays, switch disabled; `caret`: textarea gone, host focused, caret at 1:4 after the swap (`caretHeld: true`, `caretAndFocusSurvive`); `storage.keys` is only `dtech-aidlc.vim` (= "true"), and after reload the switch is on with pill NORMAL; gutter absolute (1,2,3) with Vim off and relative (2,1,3 / 1,2,1) with Vim on; `token_stays_in_the_header` passes.
- AC5 — pass — `ex_attr_maps_flags` and `editor_defers_owner_callbacks` pass. check.mjs `newTaskQuit`: Esc gives NORMAL with the modal open, a second Esc keeps it open, `:q` shows the confirm and dismissing keeps the modal; `newTaskForceQuit`: `:q!` closes with no request and `pageErrors: []`.
- AC6 — pass — check.mjs: one hub `PUT` with `dry_run:false` and "Saved" (`saved: true`); an invalid draft gives `E: hub .dtech-aidlc/templates/design.md: template extension has content before its first ## heading` and `savePuts: 0`. `ext_js_mode_gates_save` passes unchanged.
- AC7 — pass — `gate_reason_editor_has_no_ex` and `gate_reason_call_has_no_callbacks` pass; check.mjs: gate editor host has `id="gate-reason"` and `ex: ""`, `gateExWrites: []`, `gateR: "gate-reason"` (R focuses it).
- AC8 — pass — `editable_target_editor_host_is_editable` and `shortcuts_never_fire_from_editor` pass; check.mjs `shortcutsInExtEditor` and `shortcutsInGateEditor`: no overlay opened, `writes: []`, characters inserted (`…ARN?`, `RN?`).
- AC9 — pass — check.mjs `vimOff`: typed `i:j` ends the value, `tabLeaves: true`, `escKeeps: true`, pill "Plain".
- AC10 — pass — awk/grep prints nothing for both files; `<MarkdownEditor` counts 3 and 2; `no_textarea_outside_editor` and `new_task_static_fields` pass; check.mjs `newTaskWq`: one `POST /api/tasks` then path `/board/task/t-0007`.
- AC11 — pass — `ext_page_v4_tree`, `ext_page_v4_editor_card`, `ext_page_v4_resolved_pane`, the five `segments_*` tests and `ext_js_mode_gates_save` pass. Mode 1 read-only and Copy path confirmed in the browser (`mode1Extensions`: `readOnly`, `copyPath`, `editors: 0`, `save: false`). Not verified by me: the exact text of the source test for `preview_map` (AC11 f) beyond its passing; the screenshot shows `.res-hub` highlighting working.
- AC12 — pass — `settings_v4_section_list`, `section_from_hash_selects_the_linked_section`, `tabs_follow_the_grouped_order`, `next_tab_arrow_up_down`, `settings_has_one_tabpanel`, `settings_view_is_mode1_subset` and `hub_js_strings` pass; check.mjs `mode1SettingsTabs: 2`, `mode1SettingsMachineOnly`.
- AC13 — pass — `policy_preview_describes_the_gate_policy`, `settings_default_gates_match_core` and `workflow_form_ssr` pass; check.mjs `workflow`: default callout, toggling shows "Unsaved changes", Discard restores, save body keys `gates`, `max_parallel`, `stage_timeout`; `settings_put_writes_files` passes unchanged. The Settings save was answered in the browser (not written to a server) per check.mjs's own header.
- AC14 — pass — the spec's command prints nothing.
- AC15 — pass — core and cli diff is empty; no new `"/api/` line in the `http.rs` diff; the removed lines in `http.rs` are only inside `token_stays_in_the_header`; the cli tests (inside `--workspace`) pass.
- AC16 — pass with limits — 14 screenshots present, light differs from dark for every state; check.mjs `focusRings` true for the editor frame (`.ed`), a settings tab (`#tab-agents`) and a policy segment (all carry the `--color-accent-ring` colour in box-shadow); `wizard_close_has_aria_label` passes and the Copy path button has `aria-label="Copy path …"` (asserted in `ext_page_v4_editor_card`). Visual comparison of two pairs (Extensions default light, Settings Workflow dark) against the mocks: layout, grouping, tree, H/R marks, tiles, callout and save-bar styling match; small differences remain (the live Workflow page shows Max parallel and Stage timeout inside the gate card instead of a separate "Runner limits" card, the callout does not bold the stage names, and the Extensions hub path line shows the long fixture path). I judge these cosmetic. The screenshots are the builder's (taken at 10:34), not re-captured by me after the final bundle rebuild.
- AC17 — pass — fmt, clippy, wasm32 clippy, `cargo leptos build --release` and the workspace tests all exit 0; the `style=` diff grep prints nothing.

Plan AC-P6 mapping (spec requirement to plan item):

- AC-P6-01 (CSP unchanged, no inline style) — pass — AC2 and AC17 evidence above (CSP diff empty, 0 violations, `style=` grep empty).
- AC-P6-02 (bundle loads only where an editor mounts, vendored and licensed) — pass — AC3 evidence (`monitorRequestedEditor: false`, loader-only reference, reproducible bundle).
- AC-P6-03 (ex commands per editor, `:q` / `:q!` rules) — pass — AC5 evidence.
- AC-P6-04 (`:w` runs the Save closure, validation errors block it) — pass — AC6 evidence.
- AC-P6-05 (gate reason editor: no ex command ever approves or rejects) — pass — AC7 evidence.
- AC-P6-06 (page shortcuts never fire from an editor) — pass — AC8 evidence.
- AC-P6-07 (Vim off behaves like a textarea) — pass — AC9 evidence.
- AC-P6-08 (Workflow preview sentence and unsaved bar) — pass — AC13 evidence.

Total: 17 of 17 spec criteria pass (one with the noted limits), 8 of 8 plan AC-P6 items pass, 0 fail, 0 not checked.

## Gaps

- Browsers: only headless Chrome was checked. Firefox is not installed and Safari's WebDriver is off, so both are "not checked" (as accepted in spec Q1). The textarea fallback is the only protection there, and was verified only through the forced 404 case in Chrome, not a real mount failure.
- Windows CI link error: pre-existing, not checked.
- AC3: the `build.sh` failure on a non-MIT package was not re-run by me (only the success path was reproduced).
- AC11 (f): checked by the passing named tests, but I did not re-read the source test body to confirm it asserts the single `draft.get_untracked()` capture.
- AC16: screenshots were not re-captured by me, so they may predate the final bundle rebuild (the rebuilt bytes are identical to the committed ones, so the pages are the same). Dark and light differences and the two mock comparisons were confirmed by sha256 and by eye; the other 12 pairs were not individually viewed. Keyboard-focus rings were verified for three elements only (editor frame, a Settings tab, a policy segment), not for every tab and segment on every page.
- AC9: Ctrl+K inside a plain editor is checked only as "nothing opens".
- Settings Save was verified at the request-body level in the browser, not against a real settings write (the script answers it in the page by design).
- The three known flaky tests were not observed to flake in this run. No flaky tests found.
- Environment notes: the web builds were warm (cached), so clippy and test timings say nothing about a cold CI run. `npm ci` printed a warning that the esbuild postinstall script is not approved; the build and the bytes were unaffected, but a stricter npm policy on another machine could need `npm install-scripts approve`.
- Missing coverage (by design, repo has no wasm harness): DOM behaviour is covered only by `check.mjs`, which is run by hand, not by CI.

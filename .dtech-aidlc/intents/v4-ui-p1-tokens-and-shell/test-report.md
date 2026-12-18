# Test report: v4 UI P1: tokens and shell

Tested the uncommitted working tree on branch `feat/v4-ui-p1-tokens-and-shell` (build approved at revision `build:fnv1a64:f77345949464e26f:133614:plan:fnv1a64:dd8bc834fccc5f20:48366`). No source was edited and nothing was committed. Logs are in `/private/tmp/claude-501/s/279886569034/scratchpad/logs/`; browser scripts and screenshots are in `.../scratchpad/cdp/` and `.../scratchpad/shots/`.

## Commands run

Run sequentially from the repo root. `.cargo/config.toml` forces `DTECH_AIDLC_HOME=target/test-home` for cargo-run processes.

- `cargo fmt --all --check` — exit 0
- `cargo build --locked --workspace` — exit 0
- `cargo clippy --locked --workspace --all-targets -- -D warnings` — exit 0
- `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` (as in ci.yml line 144) — exit 0
- `cargo test --locked --workspace --no-fail-fast` — exit 101 (one failure, `dtech-aidlc-core github::tests::login_device_parses_code`, the known flaky test; see Results)
- `cargo test --locked -p dtech-aidlc-core --lib github::tests::login_device_parses_code` (re-run alone, 3 times) — exit 101 each time (fails 3 of 3)
- `cargo leptos build --release` — exit 0
- `cargo test -p dtech-aidlc-web --locked` (site embedded, as in ci.yml line 147) — exit 0
- `cargo build --locked -p dtech-aidlc-web` (debug binary with the site embedded, for the scratch servers) — exit 0
- Targeted runs, each exit 0 (all listed tests `ok`):
  - `cargo test --locked -p dtech-aidlc-web --lib` for these filters: `tailwind_tokens_match_design`, `site_css_has_both_themes`, `tailwind_classes_match_design`, `cards_keep_their_padding`, `every_page_renders_in_the_shell`, `sidebar_badges_render`, `pre_hydrate_theme_script_carries_the_nonce`, `theme::`, `token_stays_in_the_header`, `palette::`, `next_tab_keys`
  - `cargo test --locked -p dtech-aidlc-web -- pages_are_csp_safe app_sources_are_csp_safe site_css_is_csp_safe assets_are_csp_safe ext_js_served_and_csp_safe`
  - `cargo test --locked -p dtech-aidlc-web -- pages_and_sidebar_nav hub_js_hub_mode_only hub_js_strings board_routes_hub_vs_mode1 sidebar_badges_render pages_show_only_their_view`
- Spec greps (AC8, AC12, AC13, AC14, AC17): outputs recorded under each AC below.
- A Python script compared the five CSP test function bodies, the `CSP` const and `page_csp` against `git show main:<file>`. Result: identical.
- A Python script computed WCAG contrast ratios from `tailwind.css` token values.
- Headless Chrome (CDP on ports 9333-9338, scripts in `.../scratchpad/cdp/`) against two scratch servers, both started with throwaway `DTECH_AIDLC_HOME` dirs under the scratchpad. Server 1 is Mode 2 (a hub created with `init --hub`) on port 7531. Server 2 is Mode 1 on port 7532. Both used `--no-run`, with no agent runs. Both servers and all Chrome instances were stopped afterwards.

## Results

- Format, build, clippy (native) and clippy (wasm32): all clean, exit 0.
- `cargo test --locked --workspace --no-fail-fast`: 498 passed, 1 failed, 0 ignored.
  - `dtech-aidlc-web`:
    - lib: 128 passed
    - bin: 3 passed
    - `tests/serve.rs`: 10 passed
  - `dtech-aidlc-core` lib: 176 passed, 1 failed.
  - `dtech-aidlc` (root package): all integration suites passed. These are `admin`, `artifact`, `central_db`, `config`, `e2e`, `hub`, `install`, `intent_flow`, `mcp`, `parity`, `policy`, `registry`, `repos`, `runner`, `session_usage` and `telemetry`, plus the unit tests of both bins.
  - Doc-tests: 0 tests.
- The only failure is `github::tests::login_device_parses_code`, with the message `gh did not print a device code` (`crates/core/src/github.rs:1024`).
  - It is the known pre-existing failure. It fails 3 of 3 when run alone in this environment.
  - `crates/core` has no change in the working tree (`git status` empty for `crates/core`), so the diff cannot have caused it. I did not fix it.
  - The builder's timing flakes (`concurrent_telemetry_writers`, `github_login_device`) did not fail in this run.
- `cargo leptos build --release`: exit 0. `target/site/pkg/dtech-aidlc-web.css` is 37162 bytes.
- `cargo test -p dtech-aidlc-web --locked` with the site embedded: 128 + 3 + 10 passed, 0 failed. `site_css_has_both_themes` (`cfg(site_embedded)`) ran and passed.
- Web crate unit tests are 128 in total. They include the new `theme::` (3 tests) and `palette::` (13 tests).

## Acceptance criteria check

- AC1 — pass. `cargo test --locked -p dtech-aidlc-web tailwind_tokens_match_design` gave `ok` (1 passed).
- AC2 — pass.
  - Test part: `site_css_has_both_themes` gave `ok` on the site built by `cargo leptos build --release`.
  - Browser part: headless Chrome on the real app read `getComputedStyle(documentElement).getPropertyValue('--color-bg')`.
    - Dark: `#09090b`, with `--color-accent` `#818cf8`.
    - After clicking Light: `#f7f7f8` and `#4f46e5`.
  - The PR attachment of the DevTools output cannot be checked because no PR exists yet.
- AC3 — pass. `tailwind_classes_match_design` gave `ok`.
- AC4 — pass.
  - `cards_keep_their_padding` gave `ok`.
  - `hub_js_strings` gave `ok`. It carries the `card callout warn` marker.
  - `board.rs:57` reads `class="card callout warn p-4 …"`.
  - In the real hub with no repos, the Board page rendered the warn-styled empty-hub notice: "This hub has no repos. Add a repo in Settings → Repos before Design." Screenshot: `.../shots/m2-board-light.png`.
- AC5 — pass. `every_page_renders_in_the_shell` gave `ok` (11 pairs: exactly one `id="sidebar"`, no `id="topbar"`, and the `/board` link rules). `pages_show_only_their_view` also gave `ok`.
  - Real app: the DOM has 1 `#sidebar` and 0 `#topbar`. The Mode 1 nav is `/monitor,/extensions,/settings`. The Mode 2 nav is `/board,/monitor,/board/extensions,/settings`.
- AC6 — pass. `sidebar_badges_render` gave `ok`.
  - Real app, Mode 2: `pill-mode`, `pill-github`, `pill-conn`, `repo` and `repo-list` all present.
  - Real app, Mode 1: the same ids present except `pill-github`, which is absent as required.
- AC7 — pass for the server-render assertions and the page action; the PR screenshot is not checked.
  - `every_page_renders_in_the_shell` asserts `id="pagebar"`, `Breadcrumb`, `page-title` and `palette-open` on the 11 pairs.
  - Real app: the Monitor page bar shows `Jump to… ⌘K` and Refresh, and the Board page bar shows `+ New task` (screenshots `m2-monitor-dark.png` and `m2-board-light.png`).
  - The PR screenshot cannot be checked because no PR exists.
- AC8 — pass for the tests, the grep and the browser check; the PR record is not checked.
  - `pre_hydrate_theme_script_carries_the_nonce` gave `ok`. `theme::` gave 3 passed (`parse_light_is_light`, `parse_dark_none_or_other_is_dark`, `as_str_round_trips`).
  - `grep -n 'id="theme"\|set_theme\|Dark: on' crates/web/src/app/monitor.rs` printed nothing (rc 1).
  - Live HTTP (`curl -i /monitor`): the `<script nonce="yd4k2IDmZmXv7oA5DFOuyQ">try{if(localStorage.getItem('dtech-aidlc.theme')==='light')…}catch(e){}</script>` sits before `<link rel="stylesheet">`. The nonce equals the one in the response's `Content-Security-Policy` header.
  - Headless Chrome:
    - After clicking `#theme-light`, localStorage held exactly `[["dtech-aidlc.theme","light"]]` and the Light button had `aria-pressed=true`.
    - After reload, `data-theme` was `light`, and `aria-pressed` on Light was `true`.
    - A MutationObserver installed on the new document recorded `data-theme=light` at the moment the stylesheet `<link>` was inserted. That means the attribute is set before first paint (no dark flash).
    - After clicking Dark, localStorage held `[["dtech-aidlc.theme","dark"]]`. After reload, no `data-theme` attribute was set (so the dark default applies) and Dark was pressed.
    - The Monitor chart redraw on theme change was not observed (the scratch hub had no telemetry data); it is covered only by the `draw_charts` source tracking `ThemeSignal`.
- AC9 — pass. `token_stays_in_the_header` gave `ok`. Real app: `localStorage` was `[]` on first load, and the token was kept in memory only.
- AC10 — pass for the tests and the browser walkthrough (macOS ⌘K and Ctrl+K); the PR record is not checked.
  - `palette::` gave 13 passed. They include `k_with_meta_opens_palette`, `upper_k_with_ctrl_opens_palette`, `k_with_ctrl_alt_is_none`, `k_in_editable_is_none`, `escape_with_palette_open_closes_even_in_editable`, `items_repo_mode_has_no_board_targets`, `items_repo_mode_settings_are_access_and_registry`, `items_hub_mode_has_task_and_intent_targets`, `items_skip_missing_repos` and `filter_is_case_insensitive_and_keeps_order`.
  - Headless Chrome keyboard-only walkthrough on Mode 2 `/settings`:
    - Meta+K opened `[aria-label="Command palette"]` with focus on `palette-input`. Sections were Repos, Settings and Actions (no Tasks because the scratch hub has none), with 15 options.
    - ArrowDown moved the selection from "scratchhub" to "Access", and `aria-activedescendant` became `palette-opt-1`.
    - Esc closed the palette and focus returned to `palette-open` (the element that had it before).
    - Ctrl+K opened it again. Typing `monitor` filtered to "Go to Monitor". Enter went to `/monitor` with the hash kept, and `document.activeElement` was `page-title`.
    - Ctrl+K inside a text input did not open the palette.
  - The PR recording cannot be checked because no PR exists.
- AC11 — pass for the tests and the browser check; the PR record is not checked.
  - `palette::` includes `question_mark_opens_shortcuts`, `question_mark_in_editable_is_none` and `arrows_home_end_are_none`, all `ok`. `format::tests::next_tab_keys` gave `ok`, unchanged.
  - Headless Chrome:
    - `?` with the focus on the body opened the dialog "Keyboard shortcuts". Its Close button had focus, and Esc closed it.
    - `?` typed in the `#rotate-current` password input inserted `"?"` and opened no dialog.
    - In the Settings tablist, ArrowRight moved from `tab-access` to `tab-registry` (selected), ArrowLeft moved back to `tab-access`, and End moved to `tab-agents`.
  - The PR record cannot be checked because no PR exists.
- AC12 — pass.
  - `git diff main -- http.rs server.rs | grep -E "^[-+].*(const CSP|default-src 'none'; script-src 'self')"` printed nothing (rc 1).
  - The five CSP tests gave `ok` (5 passed).
  - A script comparing the bodies of `pages_are_csp_safe`, `app_sources_are_csp_safe`, `site_css_is_csp_safe`, `assets_are_csp_safe` and `ext_js_served_and_csp_safe` against `git show main:<file>` reported all five IDENTICAL. The `CSP` const and `page_csp` are also identical.
  - `app_sources_are_csp_safe` still asserts `plain_views == 2` (`server.rs:843`). `grep 'view! {' src/app` shows only the macro at `mod.rs:26` and `mod.rs:61` (the `shell`). `grep 'style=|\.style\(|url\('` in `src/app` printed nothing.
  - The live response CSP header was unchanged in form.
- AC13 — pass. `grep -rn 'topbar\|TOPBAR_RS\|TopBar' crates/web/src` printed nothing (rc 1). `pages_and_sidebar_nav`, `hub_js_hub_mode_only`, `hub_js_strings`, `board_routes_hub_vs_mode1`, `sidebar_badges_render` and `pages_show_only_their_view` all gave `ok` (6 passed).
- AC14 — pass for the grep and the ratios; not checked that the PR carries the table.
  - `grep -n 'aria-pressed="true"' crates/web/style/tailwind.css` line 118: `@apply bg-accent-dim border-accent text-text;` (no `text-on-accent`).
  - Ratios computed from the token values in `tailwind.css` (on bg / surface) match the spec and are all at least 4.5:1:
    - Graphite: text 18.10 / 17.16, muted 7.76 / 7.36, accent 6.67 / 6.32.
    - Porcelain: text 18.45 / 19.75, muted 6.88 / 7.37, accent 5.87 / 6.29.
  - No PR exists yet, so the table in the PR cannot be checked.
- AC15 — fail as literally written (exit 101), caused only by a known pre-existing failure outside this diff. `cargo test --locked --workspace --no-fail-fast` exited 101 solely because of `github::tests::login_device_parses_code` (untouched `crates/core`; 498 other tests passed).
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` exited 0 and `cargo leptos build --release` exited 0.
  - Every test in the changed crate (`dtech-aidlc-web`) passed. See Gaps.
- AC16 — partly checked.
  - I took dark and light screenshots of the running app. The Mode 2 Board, Monitor and Settings pages are `m2-{board,monitor,settings}-{dark,light}.png`, and the Mode 1 Monitor pages are `m1-monitor-{dark,light}.png`, all in `.../scratchpad/shots/`.
  - I took matching dark and light screenshots of `docs/design/pages/{board,monitor,settings}.html` as `design-*-{dark,light}.png`.
  - I compared the Monitor dark and Board light pairs. The shell matches the design: sidebar with logo and hub name, repo select and chips, nav with icons, mode, GitHub and connection badges, the Dark/Light segmented switch, and a page bar with "Jump to… ⌘K" and actions.
  - Expected differences are present, as the spec scopes page bodies to later phases: no Needs-you strip, no KPI sparklines, and Monitor and Settings bodies still in the v3 layout.
  - That the PR contains these screenshots is not checked, because no PR exists.
- AC17 — pass.
  - `grep -n 'topbar.rs\|theme toggle (not saved)\|no inline script' docs/architecture/05-apps.md` printed nothing (rc 1).
  - `grep -n 'theme.rs' docs/architecture/05-apps.md docs/architecture/06-security.md` shows `05-apps.md:67` (file-table row), `05-apps.md:86` (the nonce decision and narrowed guard) and `06-security.md:40` (Token theft row).
  - `grep -n 'top bar' README.md` printed nothing (rc 1).

## Gaps

- No PR exists yet, so the PR-record parts of AC2, AC7, AC8, AC10, AC11, AC14 and AC16 (screenshots, DevTools output, contrast table, keyboard walkthrough) are not checked. I did the underlying checks locally in headless Chrome (above); the PR text must still carry them.
- AC15 strict reading: `cargo test --locked --workspace` exits 101 here because of `github::tests::login_device_parses_code`. It failed 3 of 3 when re-run alone, in `crates/core`, which this diff does not touch. The brief states it fails on untouched main, but I did not run it on main myself. The failure message is `gh did not print a device code`.
- Not observed: the Monitor charts redrawing after a theme change (the scratch hub had no telemetry), and Mode 2 palette Tasks and Intents sections with real data (the scratch hub had no tasks; covered by the unit test `items_hub_mode_has_task_and_intent_targets`).
- Browser checks were done only in headless Google Chrome on macOS. Firefox, Safari and Linux or Windows Ctrl+K were not run; Ctrl+K was tested in Chrome only, via modifier flags.
- Timing flakes seen by the builder (`concurrent_telemetry_writers`, `github_login_device`) did not reproduce in this run.
- Contrast for `.btn-primary` white on `accent-fill` and `subtle` text is out of AC14 scope; the spec lists these as accepted risks for owner review.
- The `target/release/dtech-aidlc-web` binary built by `cargo leptos build --release` reported "UI assets not embedded" because the site was not yet present when it compiled; the CI step order (build site, then test and install) avoids this. I used a rebuilt debug binary for the scratch servers.

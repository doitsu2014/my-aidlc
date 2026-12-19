# Plan: v4 UI P6: Extensions, Settings and Vim

From: intent.md, spec.md <!-- intent revision fnv1a64:dd2ae93af33fe1f2:11347, spec revision fnv1a64:71d72a57f9e62399:62213 -->  (state: intent revision fnv1a64:dd2ae93af33fe1f2:11347, spec revision fnv1a64:71d72a57f9e62399:62213)

Work in `/Users/ductranhuu/orca/workspaces/my-aidlc/noddy` (branch `doitsu2014/v4-ui-p3-p5-p6`). Diff base for every AC grep is `b536149`. There is no `CLAUDE.md` in the repo. The gate comes from the builder extension (`.dtech-aidlc/agents/dtech-aidlc-builder.md`: rust-engineering, clean-code, clean-architecture and clean-test) and spec R17. Each step below names the layer it touches. This is a web-only change: the `crates/web` adapter (Leptos components and pure helpers in `src/app`, plus the HTTP/asset adapter in `src/monitor`). No domain or application code changes, and `crates/core` and `crates/cli` stay untouched.

## Steps

### Conventions for every step

- **One step = one commit.** The subject is `v4-ui-p6-extensions-settings-and-vim step N: <what>`, then a blank line, then `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Stage only the step's files by name. Never `git add -A`, never commit `crates/web/editor/node_modules/`, and never use bare `git stash`. The untracked intent dir is committed only at the end, as one "intent artifacts" commit (P5 precedent), unless a step deviates from this plan (then `plan.md` goes into that step's commit).
- **Step check (S).** Run this after every step that touches Rust. The step lists its extra test filters.
  1. `cargo fmt --check`
  2. `cargo clippy --locked -p dtech-aidlc-web --all-targets -- -D warnings`
  3. `cargo clippy --locked -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`. This is the only check that compiles the hydrate-only `wasm_bindgen` code in `editor.rs` and `palette.rs`.
  4. `cargo test --locked -p dtech-aidlc-web -- <step filters> csp_safe token_stays_in_the_header ext_js_ settings_ hub_js_strings`. The last group is the frozen source and test guards (D-i). Run them on every step, because a stray `console`, `localStorage` (even in a comment), `style=`, `url(` or plain `view! {` in `src/app` fails them. Fix the code, never the guard.
  5. Steps that change `mod.rs` `shell` or `tailwind.css` also run `cargo leptos build --release` before the tests.
- **Test-first** for risky behaviour: the pure functions (`editable_target`, `segments`, `section_from_hash`, `policy_preview`, `Ex::attr`) and the CSP/asset tests. Write these tests and watch them fail before writing the code. Layout SSR tests can be written alongside the code.
- **Tests inside `src/app` hold no `"style="` literal and no plain `view! {`.** SSR render tests that need either go in `crates/web/src/monitor/http.rs` (spec AC4/AC13). `segments` tests also go in `http.rs`, because `Wizard` must stay the last item of `extensions.rs` (`ext_js_mode_gates_save`).

### Browser harness H (used by steps 2 and 14; nothing from it is committed)

- **Scratch root.** Everything lives under `/private/tmp/claude-501/p6-loop/`: the existing `spike/`, plus `fixture/app`, `fixture/hub`, `home-hub/`, `home-m1/`, `chrome/`, `shots/` and `evidence/`.
- **Safety.**
  - Never touch `127.0.0.1:7420` (the user's server, PID 3985) or `~/.dtech-aidlc`. Use ports **7461** (hub) and **7462** (Mode 1). First run `lsof -nP -iTCP:7461 -iTCP:7462 -sTCP:LISTEN`, which must print nothing.
  - Every CLI or server command sets `DTECH_AIDLC_HOME=/private/tmp/claude-501/p6-loop/<home>` on the same command line.
  - Always serve with `--no-run`. The startup line must say the runner is not started. `pgrep -fl "claude -p"` before and after must show no new process.
  - Never run `report`, `approve` or `decide` on this repo's intents, and make no dtech-aidlc MCP workflow calls.
  - Stop both servers and Chrome at the end (`kill` the PIDs you started, never by name).
- **Build.**
  1. `cargo leptos build --release`
  2. Then `cargo build --locked --release -p dtech-aidlc-web --features ssr`. This is the served binary, and it must come after the leptos build so it embeds the new site.
  3. Then `cargo build --locked --release -p dtech-aidlc`.
- **Fixture.**
  - Make `fixture/app` a scratch git repo: `git init`, commit a README, then run `DTECH_AIDLC_HOME=…/home-m1 target/release/dtech-aidlc install` inside it. Add repo layers `.dtech-aidlc/agents/dtech-aidlc-designer.md` and `.dtech-aidlc/templates/design.md` (a few lines each) and commit.
  - Hub: `DTECH_AIDLC_HOME=…/home-hub target/release/dtech-aidlc init --hub /private/tmp/claude-501/p6-loop/fixture/hub --name "P6 check"`. Register `fixture/app` in the hub through the Settings → Repos panel (the same `/api/settings/repos` call the panel makes).
  - For the gate reason editor (step 14 only), work inside `fixture/hub` with `home-hub` and nothing else:
    1. Set `plan` to human in Settings → Workflow.
    2. Run `dtech-aidlc task new "Fixture task"` and `dtech-aidlc start "Fixture idea" --task <id>`.
    3. Write a minimal `intent.md` and run `dtech-aidlc report <id> plan`.
    4. `/board/intent/<id>` now shows `GatePanel`.
- **Serve.**
  - Hub: `DTECH_AIDLC_HOME=…/home-hub target/release/dtech-aidlc-web --port 7461 --hub "P6 check" --no-run`.
  - Mode 1: `DTECH_AIDLC_HOME=…/home-m1 target/release/dtech-aidlc-web --port 7462 --no-run`.
  - Take the first-open URL with `#token=` from each startup line. Never paste the token into a file that gets committed.
- **Run.**
  1. `cd crates/web/editor && npm ci --prefer-offline`. This creates the git-ignored `node_modules`. It is needed once, for `check.mjs` (puppeteer-core) and `build.sh` (esbuild).
  2. `node crates/web/editor/check.mjs '<url>#token=<t>' > /private/tmp/claude-501/p6-loop/evidence/check-<port>.json`.
  3. Chrome is `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome`, headless, with `--user-data-dir=/private/tmp/claude-501/p6-loop/chrome` and a 1440×900 viewport.

### Step 1: spike gate, part 1: vendored bundle and route (R1, R3)

- **Layer:** the build tooling (`crates/web/editor`, Node, run by hand, never by cargo) and the `crates/web` asset adapter (`monitor/http.rs`, `monitor/server.rs`). No page loads the bundle yet.
- **Files:**
  - `crates/web/editor/package.json`. Copy it from `/private/tmp/claude-501/p6-loop/spike/package.json`. Set `"name": "dtech-aidlc-editor"`, `"private": true`, `"license": "MIT"`. Keep exact pins in `dependencies`: @codemirror/state 6.7.6, view 6.44.3, commands 6.11.2, language 6.13.1, search 6.7.3, lang-markdown 6.5.3, @replit/codemirror-vim 6.4.0 and esbuild 0.28.2. Move `puppeteer-core 26.3.0` to `devDependencies`.
  - `crates/web/editor/package-lock.json`. Regenerate it with `npm install --package-lock-only` after the package.json edit, then `npm ci`.
  - `crates/web/editor/entry.js`. Start from `spike/src/entry.js` and implement the full spec "Bundle contract":
    - `attachShadow({mode:"open", delegatesFocus:true})` and `new EditorView({parent: shadow, root: shadow})`.
    - A Vim compartment, and a gutter compartment. Relative numbers use a `gutter` with `lineMarker` and `lineMarkerChange: u => u.selectionSet`, so they update when the cursor moves. Absolute numbers use `lineNumbers()`.
    - `keymap.of([...defaultKeymap, ...historyKeymap])` with **no `indentWithTab`**.
    - `EditorView.theme` that uses only `var(--color-*)` and `font: inherit`/monospace.
    - `contentAttributes` (`aria-label`, `aria-multiline`).
    - A `maxLength` change filter.
    - `selFrom`/`selTo`/`focus`.
    - `onChange`, and `onStatus` (on `vim-mode-change`, on keypress and on selection change; mode `"plain"` when Vim is off).
    - `Vim.defineEx` defined once, globally, for `write`/`w`, `wq`, `xit`/`x` (these three call `onWrite` only if the focused editor's `write` flag is set) and `quit`/`q` (calls `onQuit(bang)` only if its `quit` flag is set). The config is looked up through a `view.dom` property.
    - The handle returns `{setVim, setValue, getValue, focus, destroy}` and sets `window.DtechEditor = {mount}`.
    - No `innerHTML`, `eval`, `new Function` or storage.
  - `crates/web/editor/build.sh`. Start from the spike script and change it to:
    - `esbuild entry.js --bundle --minify --format=iife --target=es2020 --legal-comments=eof --metafile=$TMP/meta.json`.
    - A banner that lists the seven pins and the esbuild version.
    - Write `THIRD_PARTY_NOTICES.txt` from the metafile `inputs`: each distinct `node_modules/<name>` or `node_modules/@scope/<name>`, sorted, written as `== <name>@<version> (<license>) ==` plus its `LICENSE` text. Exit non-zero if a package has no licence file or its licence is not MIT.
    - Append the notices to the bundle as one trailing `/*! … */` comment.
    - Write the bundle to `../src/monitor/assets/editor.min.js`.
  - `crates/web/editor/THIRD_PARTY_NOTICES.txt` (generated).
  - `crates/web/src/monitor/assets/editor.min.js` (generated).
  - `.gitignore`: add `crates/web/editor/node_modules/`.
  - `crates/web/src/monitor/http.rs`: `pub(crate) const EDITOR_JS: &str = include_str!("assets/editor.min.js");`, with a provenance doc comment above it. The comment records the seven pins, esbuild 0.28.2, the sha256 (`shasum -a 256 crates/web/src/monitor/assets/editor.min.js`), the rebuild steps (`cd crates/web/editor && npm ci && ./build.sh`), the notices file, and any `innerHTML` hit (none expected: the spike bundle has 0).
  - `crates/web/src/monitor/server.rs`: route `"/editor.min.js"` → `get(|| async { asset("text/javascript; charset=utf-8", http::EDITOR_JS.as_bytes()) })`, next to `/chart.umd.min.js` (line 87). In `page_or_asset` (line 123), add `"/editor.min.js" => Some(true)`. `page_csp` is untouched.
- **Tests (write them first, in the `http.rs` test module next to `chart_js_is_served`):**
  - `editor_js_is_served` proves the asset is served like Chart.js and carries its licences. Checks:
    - `GET /editor.min.js` returns 200 with type `text/javascript; charset=utf-8`, and the body equals `EDITOR_JS`.
    - The body starts with the pin banner.
    - `?x=1` returns 404, and the request needs no token in Mode 1.
    - `EDITOR_JS` contains all of `include_str!("../../editor/THIRD_PARTY_NOTICES.txt")` and the text `Permission is hereby granted`.
    - There is a `== <name>@` header for each of the 7 pins and for `@lezer/common`, `@lezer/highlight`, `@lezer/markdown`, `style-mod`, `w3c-keyname` and `crelt`.
  - `editor_js_is_csp_safe` proves the bundle has none of `eval(`, `new Function`, `document.write`, `insertAdjacentHTML`, `localStorage` or `sessionStorage`.
- **Verify:**
  - `cd crates/web/editor && npm ci --prefer-offline && ./build.sh && git diff --exit-code THIRD_PARTY_NOTICES.txt ../src/monitor/assets/editor.min.js`. Run this after the first commit-ready build, to prove the build is reproducible.
  - S with filters `editor_js_ chart_js_is_served assets_are_csp_safe pages_are_csp_safe`.
  - `git diff b536149 -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -nE '^[-+].*(const CSP|fn page_csp|format!\("default-src)'` prints nothing.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 1: vendored CodeMirror+Vim bundle served at /editor.min.js

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 2: spike gate, part 2: real-app proof (R1). **GATE: stop-and-report on failure**

- **Layer:** the `crates/web` UI adapter (`app/mod.rs` shell, new `app/editor.rs`, `app/extensions.rs`), the evidence script and the plan doc.
- **Files:**
  - `crates/web/src/app/editor.rs` (new, minimal).
    - `pub const LOADER_JS: &str = "window.dtechEditorLoad=()=>import('/editor.min.js')";`
    - `MarkdownEditor` renders, all through `ui!`: the SSR `<textarea>` (with `prop:value`/`on:input` bound to `value`), and the always-rendered `<div data-dtech-editor hidden>` host with a `NodeRef` and no id while hidden.
    - The externs are hydrate-only, `#[cfg(feature = "hydrate")]`, with `#[wasm_bindgen]` like `chart.rs`: `js_namespace = window, js_name = dtechEditorLoad` → `js_sys::Promise`, and `js_namespace = DtechEditor, js_name = mount, catch`.
    - An `Effect` after hydration calls `dtechEditorLoad()`, awaits it with `wasm_bindgen_futures::JsFuture` in `spawn_local`, and builds the options with `js_sys::Object` + `Reflect` + `Closure` (`value`, `vim: true` **constant for this step only**, `label`, `write: true`, `onChange`, `onWrite`). It then mounts.
    - On success the host drops `hidden` and takes the `id`, and the textarea unmounts.
    - `onWrite` runs `on_write` inside `set_timeout(…, Duration::ZERO)`.
    - `on_cleanup` calls `destroy()`.
    - Any `Err` keeps the textarea.
    - No `console`, no storage words, no URL except `/editor.min.js`.
  - `crates/web/src/app/mod.rs`: `pub mod editor;`, and in `shell` the line `<script nonce=use_nonce()>{editor::LOADER_JS}</script>` right after the theme script (line 68). No other script tag.
  - `crates/web/src/app/extensions.rs`:
    - The hub `<textarea>` (line 286) becomes `<MarkdownEditor label=… value=draft on_write=Callback::new(move |()| save(()))/>`. Its `onChange` keeps calling `schedule()` and clearing `saved`.
    - `save` changes from `move |_|` to `move |()|` (line 194), and the button calls `on:click=move |_| save(())`. There is still exactly one `"PUT"` and still four `put_ext(`.
  - Add `web-sys` features in `crates/web/Cargo.toml` only if the hydrate build asks for them (for example `HtmlTextAreaElement`). This is a feature on an existing dependency, so there is no new crate and `Cargo.lock` is unchanged.
  - `crates/web/editor/check.mjs` (new, puppeteer-core):
    - It takes one argument, the first-open URL with `#token=`, and redacts the fragment in all output.
    - It collects `securitypolicyviolation` (through `evaluateOnNewDocument`), console messages, `pageerror` and the network log.
    - Spike checks:
      - On hub `/board/extensions`, the editor is mounted.
      - Esc, then `:w` + Enter, sends exactly one `PUT /api/extensions/hub/…` with `"dry_run":false`.
      - `violations: []`, and no console text contains "Trusted Type" or "Content Security Policy".
      - A full load of `/monitor` gives `monitorRequestedEditor: false`.
    - It prints JSON and exits non-zero if any check fails.
  - `docs/plans/v4-ui-redesign/v4-ui-redesign.md`: add to the P6 section (around line 160) a "P6.0 spike outcome" paragraph with:
    - the result (pass or fail);
    - "Chrome (headless): checked; Firefox: not checked (not installed); Safari: not checked (WebDriver disabled)";
    - the seven pins;
    - the sha256 of `editor.min.js`;
    - the finding that the editor must mount in a shadow root, and that it loads with `import()` from a nonce'd inline loader.
- **Tests:**
  - `http.rs` `monitor_loads_editor_only_via_loader` proves that `/editor.min.js` is reachable only through the nonce'd loader: the SSR body of `/monitor` contains `/editor.min.js` exactly once, inside a `<script nonce=` element, and contains no `src="/editor.min.js"`.
  - The existing `pages_are_csp_safe`, `app_sources_are_csp_safe` (still exactly 2 plain `view! {`), `token_stays_in_the_header` and `ext_js_mode_gates_save` pass unchanged.
- **Verify:**
  1. S with filters `editor_js_ monitor_loads_editor pages_are_csp_safe ext_js_mode_gates_save`, after `cargo leptos build --release`.
  2. Then harness H (hub only).
  3. `node crates/web/editor/check.mjs '<7461 url>'` exits 0 and prints `mounted: true`, one hub PUT, `violations: []` and `monitorRequestedEditor: false`.
- **Gate outcome:**
  - **Pass:** write the record in the plan doc and commit.
  - **`import('/editor.min.js')` is blocked** (CSP or Trusted Types error on the import): **STOP and report to the human** (spec D-b, critical). Do not commit the step-2 code. The two choices are (a) the spike fail path, which stays inside the spec, or (b) loading on every page, which amends AC-P6-02 and so is a spec change. Never touch `CSP` or `page_csp`.
  - **Mount or style violates the CSP** (or `:w` cannot reach Rust): apply the **fail path**, which stays inside the approved spec.
    1. Revert step 1 (`git revert <step-1 sha>`) and drop the loader, externs and mount code.
    2. Keep `MarkdownEditor` as a styled textarea (R4 fallback).
    3. Write the reason in the plan doc P6 section.
    4. Check that `grep -rn 'dtechEditorLoad\|EDITOR_JS' crates/web/src` prints nothing.
    5. Commit as "step 2: spike failed, editor stays a styled textarea".
    6. Then **stop**: rewrite steps 3-14 of this plan for "no Vim" (R5-R7 and R9 as no Vim, no `check.mjs` Vim checks) and get the plan accepted again before going on.
- **Commit (pass):**
  ```
  v4-ui-p6-extensions-settings-and-vim step 2: lazy editor loader and hub editor mount; spike passed in real app

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 3: complete `MarkdownEditor` and the Vim preference (R4, R5, D-c)

- **Layer:** the `crates/web` UI adapter (`app/editor.rs`, `app/theme.rs`, `app/mod.rs` `App`), plus a deliberate change to one security test in `monitor/http.rs`.
- **Files:**
  - `editor.rs`:
    - The props are exactly those in the spec Interfaces (`label`, `value`, `id`, `placeholder`, `max_length`, `rows`, `on_write`, `on_quit`, `error`).
    - `Ex { write, quit }` with `attr()` returning `""`, `"w"`, `"q"` or `"wq"`, put on the frame as `data-ex`.
    - The `.ed` frame has a bar (the label, and a VIM switch with `role="switch"`, `aria-checked` and `aria-label="Vim mode"`, disabled on load or mount failure). The body holds the textarea and the host.
    - The status line has a mode pill (Plain / NORMAL / INSERT / VISUAL), the pending command, line:col, and `E: …` from `error`. A separate `sr-only` `aria-live="polite"` span carries the mode.
    - The textarea's `selectionStart`/`selectionEnd` and its focus are handed to the mount (`selFrom`, `selTo`, `focus`).
    - An effect calls `setValue` when `value` changes from outside and differs from `getValue()`.
    - `VimSignal` drives `setVim`. This replaces the step-2 constant `true`.
    - `onQuit` runs `on_quit(force)` in `set_timeout(…, Duration::ZERO)`, like `onWrite`.
  - `theme.rs`:
    - `pub const VIM_KEY: &str = "dtech-aidlc.vim";`
    - `vim_pref()` is one line with the only `get_item(`.
    - `set_vim_pref(on)` calls a one-line `store_vim` with the second `set_item(`.
    - `VimSignal(pub RwSignal<bool>)` and `provide_vim()`.
    - The doc comment says "two fixed keys".
  - `mod.rs`: `App` calls `theme::provide_vim()` next to `provide_theme()` (line 85).
  - `http.rs` `token_stays_in_the_header`: edit only the theme.rs asserts at lines 4243-4260, exactly as in spec D-c.
    - Every storage line must contain `THEME_KEY`, `VIM_KEY` or `'dtech-aidlc.theme'`.
    - `set_item(` count is 2. `get_item(` count is 1. `"dtech-aidlc.theme"` count is 1. `"dtech-aidlc.vim"` count is 1.
    - Every other ban is unchanged.
- **Tests (write first):**
  - In the `editor.rs` `#[cfg(test)] mod tests`, `ex_attr_maps_flags` proves the four flag combinations map to the four strings.
  - In `theme.rs` tests, `vim_key_is_fixed` proves `VIM_KEY == "dtech-aidlc.vim"`.
  - In `http.rs`, `markdown_editor_ssr` (AC4) proves the SSR first render is the accessible plain editor. The HTML has:
    - a textarea with `id="X"`, `placeholder="P"` and `aria-label="Description"`;
    - a switch with `role="switch"`, `aria-checked="false"` and `aria-label="Vim mode"`;
    - the pill "Plain", and one `aria-live="polite"`;
    - a `<div data-dtech-editor` with `hidden` and no `id`;
    - exactly one `id="X"`, and no `style=`.
  - In `http.rs`, `editor_defers_owner_callbacks` proves the owner callbacks never run inside the bundle's ex handler: in the `editor.rs` source, both `on_write` and `on_quit` calls sit inside `set_timeout(`.
  - `token_stays_in_the_header` passes with the new counts.
- **Verify:** S with filters `ex_attr vim_key markdown_editor_ssr editor_defers token_stays_in_the_header`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 3: MarkdownEditor status line, ex flags, Vim switch stored in dtech-aidlc.vim

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 4: shortcut guard (R8, AC-P6-06)

- **Layer:** the `crates/web` UI adapter (`app/palette.rs`), as a pure function plus its hydrate caller.
- **Files:**
  - `palette.rs`: add `pub fn editable_target(tag: &str, content_editable: bool, editor_host: bool) -> bool`, which is true for `INPUT`, `TEXTAREA` or `SELECT`, for a content-editable element, or for an editor host.
  - `in_editable` (line 259) calls it with `el.has_attribute("data-dtech-editor")`.
  - `global_keys`, the Board `N` handler (`board.rs:137`) and the Intent `A`/`R` handler (`board.rs:1262`) already call `in_editable`, so they need no change.
  - The host already carries `data-dtech-editor` (step 2).
- **Tests (write first, `palette.rs` tests):**
  - `editable_target_editor_host_is_editable` proves an editor host counts as editable: `("DIV", false, true)` is true, and `("DIV", false, false)` is false.
  - `shortcuts_never_fire_from_editor` proves page shortcuts are blocked while an editor has focus: for `a`, `A`, `r`, `R`, `n`, `N`, `?`, meta+`k` and ctrl+`k`, `shortcut(&press, editable_target("DIV", false, true), None)` is `None`.
  - The existing `escape_with_palette_open_closes_even_in_editable` still passes.
- **Verify:** S with filters `editable_target shortcuts_ escape_with_palette`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 4: page shortcuts ignore keys from the editor host

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 5: Board editors (R7, R10)

- **Layer:** the `crates/web` UI adapter (`app/board.rs`).
- **Files:**
  - `board.rs` `NewTask` (line 452). Split `create()` out of `submit` (line 464), so that `submit` = `ev.prevent_default(); create()`. The description `<Field><textarea…>` (line 490) becomes `<MarkdownEditor label="Description" value=description placeholder="What should change, and why?" on_write=create on_quit=…/>`.
    - `on_quit(force)` closes the modal (`open.set(false)`). When it is not forced and the title or description is non-empty, it asks `client::confirm` first.
    - No `Field` wrapper (spec "Editor uses").
  - `GatePanel` reason (line 1321): `<MarkdownEditor label="Reason" value=reason id="gate-reason" max_length=2000 placeholder="Optional to approve, required to reject"/>` with **no** `on_write` and no `on_quit`.
- **Tests:**
  - In the existing `board.rs` test module (rendered through `ui!`, no `style=` literal), `gate_reason_editor_has_no_ex` proves the gate reason editor has no ex commands: the GatePanel SSR contains `data-ex=""` and `id="gate-reason"`.
  - In `http.rs`, `gate_reason_call_has_no_callbacks` proves no Vim command can decide a gate: the text of the `MarkdownEditor` call inside `fn GatePanel` in `board.rs` has neither `on_write` nor `on_quit`.
  - `new_task_static_fields` and the existing gate-reason SSR test (`board.rs:1481`) pass unchanged.
- **Verify:**
  - S with filters `new_task_static_fields gate_reason board::`.
  - `awk '/^#\[cfg\(.*test/{exit} {print}' crates/web/src/app/board.rs | grep -n '<textarea'` prints nothing.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 5: New task description and gate reason use MarkdownEditor

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 6: CSS ports

- **Layer:** the `crates/web` stylesheet.
- **Files:** `crates/web/style/tailwind.css`. Port from `docs/design/tokens.css` / `design-system.html#editor`: `.ed`, `.ed-bar`, `.ed-bar .vim`, `.ed-body`, `.ed-status`, `.mode.normal/.insert/.visual`, `.eyebrow`, and `.input/.select/.textarea` if they are missing. `.ed:focus-within` gets a `--color-accent-ring` ring. Port from `docs/design/pages/extensions.html` and `settings.html`: `.ext`, `.tree`, `.hr`, `.tabs`, `.res-std`, `.res-hub`, `.res-repo` (`--color-st-deploy`), `.settings`, `.vtabs` and `.policy`. Use no `url(` and no `@import`. Keep the v3 block at line 238.
- **Tests:** in `server.rs` `tailwind_classes_match_design` (test module), add the new selectors to its list. This proves the classes the components use exist in the stylesheet.
- **Verify:** `cargo leptos build --release`, then S with filters `tailwind_classes_match_design pages_are_csp_safe`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 6: editor, extensions and settings CSS ported from the design

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 7: Extensions toolbar and tree (R11, D-e)

- **Layer:** the `crates/web` UI adapter (`app/extensions.rs`, `ExtensionsPage` only).
- **Files:** `extensions.rs`.
  - The four-column grid (line 393) becomes the `.ext` grid.
  - Add a toolbar row at the top of `ExtensionsPage`: a context seg (Hub layer | Repo: select; Mode 1 shows only the repo) and Expand wizard (hub only). `PageBar` is unchanged.
  - The tree has groups "Agents · n" and "Templates · n", `.hr` H/R presence marks, `badge warn plain` "conflict", `aria-current` on the selected item, and a legend.
  - The props `list detail selected saved reload` are unchanged.
- **Tests:** in `http.rs`, `ext_page_v4_tree` (using `ext_fixture`) proves the tree shows counts and the selection. It checks for "Agents · 1", "Templates · 1", `aria-current` and "Expand wizard". `ext_js_mode_gates_save` and `extensions_list_hub` pass unchanged.
- **Verify:** S with filters `ext_page_v4 ext_js_ extensions_`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 7: Extensions toolbar and tree with H/R presence and conflict badges

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 8: Extensions editor card (R6, R11)

- **Layer:** the `crates/web` UI adapter (`app/extensions.rs`).
- **Files:** `extensions.rs`.
  - Add a `role="tablist"` of layer tabs: Standard (read-only text), "Hub ✎" (hub mode only, accessible name "Hub layer, editable"), and "Repo 🔒" ("Repo layer, read-only"). The Repo tab shows the text, an error or "absent".
  - The hub `MarkdownEditor` stays mounted and is hidden with the `hidden` attribute.
  - Show the path and a `rev` chip.
  - The footer has a validation badge (`"badge ok"` or `"badge err"`, written as whole strings) with a count, the saved text, and Save hub layer (disabled while there are errors). The errors list sits in an `aria-live` `"callout err"`.
  - `on_write`: if `errors` is empty, run `save(())`. Otherwise set the editor `error` signal to `E: {first}` plus ` (+n more)`.
  - Mode 1 selects the Repo tab and shows the badge "read-only in Mode 1", the footer "Edit .dtech-aidlc/… in the repo and commit", and Copy path (`client::copy_text`, with an `aria-label`). It has no Save and no wizard.
  - The 300 ms dry run is unchanged.
- **Tests:** in `http.rs`, `ext_page_v4_editor_card` proves the editor card for each mode.
  - Hub: `role="tablist"`, "Standard", "Hub ✎", "Repo 🔒", the path `.dtech-aidlc/templates/design.md`, a `rev` chip, "Save hub layer" and "No validation errors".
  - Mode 1: "read-only in Mode 1", "Copy path" with `aria-label`, and neither "Hub ✎" nor "Save hub layer".
  - `ext_js_mode_gates_save` passes unchanged (one `"PUT"`, four `put_ext(`).
- **Verify:** S with filters `ext_page_v4 ext_js_ extensions_mode1_read_only`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 8: Extensions editor card with layer tabs; :w runs Save hub layer

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 9: Extensions resolved pane (R11, Q4)

- **Layer:** a pure helper plus UI in the `crates/web` adapter (`app/extensions.rs`).
- **Files:** `extensions.rs`.
  - Add `#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum Source { Standard, Hub, Repo }` and `pub fn segments(preview, agent_selected, standard, layers) -> Vec<(Source, String)>`, implementing Q4 rules 1-3. Place both **above `pub fn Wizard(`**, which stays the last item.
  - `preview_map` (line 108) stores `(preview, sent_draft)`. The dry-run closure captures `draft.get_untracked()` once, and passes that same value to `put_ext(` and to `preview_map`. This adds no new `put_ext(`.
  - The resolved pane has tabs Resolved brief / Audit. Audit (hub only) shows the last 10 rows of `list.audit` and uses `role="group"` + `aria-pressed`, not tab roles. The pane renders `.res-std`, `.res-hub` and `.res-repo` spans.
  - The preview key is `"-"` for the Hub context, otherwise the repo name, falling back to `"-"`.
- **Tests (write first, `http.rs`):**
  - `segments_*` cases (a)-(e) from spec AC11. Together they prove:
    - a marker opens a segment;
    - a hub block followed by a repo block gives Hub then Repo segments;
    - a template-selected block ends at the standard text;
    - no marker gives one Standard segment;
    - a stale layer never lets the hub accent run over standard text.
  - `ext_dry_run_keeps_sent_draft` (source test) proves `preview_map` is built from the same draft the dry run sent: the dry-run closure binds `draft.get_untracked()` once and uses that binding in both `put_ext(` and `preview_map.set`.
  - An SSR check of `ExtensionsPage` with a hub-layer fixture proves the pane renders the `res-hub` class.
- **Verify:** S with filters `segments_ ext_dry_run ext_page_v4 ext_js_`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 9: resolved pane marks hub and repo additions; Audit tab

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 10: Wizard (R6, R10)

- **Layer:** the `crates/web` UI adapter (`app/extensions.rs` `Wizard`).
- **Files:**
  - `extensions.rs` `Wizard`:
    - Restyle it with seg controls (Agent / Template / Both / **None**, D-f) and the callout example. The close ✕ gets an `aria-label`.
    - The `<textarea>` (line 562) becomes one `MarkdownEditor` per target (label = path).
    - Hub layer: `on_write` = the wizard `save`, which changes from `move |_|` to `move |()|` (line 574); the button calls `save(())`. `on_quit` closes, with a `confirm` if any text changed and the quit is not forced.
    - Repo layer: only `on_quit`. The Copy suggestion button stays.
    - The props are unchanged, and `Wizard` stays the last item in the file with exactly one `put_ext(` from `pub fn Wizard(` to EOF.
  - `http.rs`: add `no_textarea_outside_editor`.
- **Tests:**
  - `no_textarea_outside_editor` (AC10) proves the only textarea left is the editor's own: the text of `extensions.rs` and `board.rs` before the first `#[cfg(all(test` has no `<textarea`.
  - `wizard_close_has_aria_label` (SSR) proves the icon-only close button has an accessible name.
  - `ext_js_mode_gates_save` passes unchanged.
- **Verify:**
  - S with filters `no_textarea ext_js_ wizard`.
  - `grep -c '<MarkdownEditor' crates/web/src/app/extensions.rs crates/web/src/app/board.rs` prints at least 2 for each file.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 10: Expand wizard restyled with MarkdownEditor and ex flags

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 11: Settings section list (R12, Q5, D-h)

This step can run in parallel with steps 7-10 (see Risks).

- **Layer:** pure helpers plus UI in the `crates/web` adapter (`app/settings.rs`, `app/format.rs`). The palette follows `tabs()`.
- **Files:**
  - `settings.rs`:
    - `tabs()` (line 12) order and labels become access, registry, general, repos, workflow, agents, github, ai ("AI profiles"). The keys and `tab-{key}` ids are unchanged.
    - `pub fn section_from_hash(hash, mode) -> Option<usize>`:
      1. Strip the leading `#`.
      2. Split on `&` and skip `token=` parts.
      3. Strip an optional `hub-` prefix from each remaining part.
      4. Return the index of the first part that matches a key of the current mode.
    - It replaces `location_hash().contains("hub-repos")` (line 39).
    - The `SettingsView` vertical `.vtabs` stays one `role="tablist"` with `aria-orientation="vertical"`. Group eyebrows Machine / Hub / Integrations are `role="presentation"`. Mode 1 shows only Machine.
    - Badges: the Repos count and GitHub ✓, from the existing GETs, in hub mode only.
    - The panel ids `hub-repos`, `hub-github`, `hub-ai` and `hub-agents` are kept.
    - Add a new `#[cfg(test)] mod tests` at the end of the file.
  - `format.rs` `next_tab` (line 9): ArrowDown acts as next and ArrowUp as previous.
- **Tests (write first):**
  - In `settings.rs` tests, the eight `section_from_hash` cases of AC12. They prove deep links (including the `Session::link` `#token=…&hub-repos` form) select the right section, and that keys from the other mode are ignored.
  - In `format.rs` tests, `next_tab_arrow_up_down` proves vertical keyboard navigation: `next_tab(0,"ArrowDown",8)==1` and `next_tab(0,"ArrowUp",8)==7`.
  - In `http.rs`, `settings_v4_section_list` proves the grouped list per mode: the hub page has `aria-orientation="vertical"`, then "Machine", "Hub" and "Integrations" in order, and "AI profiles". Mode 1 has "Machine" and neither "Integrations" nor "Workflow".
  - `settings_has_one_tabpanel`, `settings_view_is_mode1_subset`, `hub_js_strings` and `items_repo_mode_settings_are_access_and_registry` pass unchanged.
- **Verify:** S with filters `section_from_hash next_tab settings_ hub_js_strings items_repo_mode`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 11: Settings grouped vertical section list and deep links

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 12: Settings Workflow (R13, Q3, AC-P6-08)

- **Layer:** a pure helper (`app/format.rs`) plus UI in `app/settings.rs`.
- **Files:**
  - `format.rs`: `pub fn policy_preview(gates: &[&str; 6]) -> (String, String)`, implementing the Q3 wording and the count.
  - `settings.rs`:
    - Add `pub const DEFAULT_GATES: [&str; 6]` (4 × "delegated", 2 × "human").
    - `WorkflowForm` (line 474) becomes `pub(crate)` and shows:
      - six `.policy` tiles (the number, the stage, and a `.seg` delegated/human with `role="group"`, `aria-label="{stage} gate"` and `aria-pressed`; `.cur` when human);
      - the explanation line;
      - an accent callout `<span id="policy-preview">{sentence}</span>. {count}`, live while editing;
      - Max parallel and Stage timeout.
    - The save bar shows "Unsaved changes" + Discard + Save only when the form differs from what was loaded.
    - The `PUT /api/settings/workflow` body keeps exactly the keys `gates`, `max_parallel` and `stage_timeout`.
- **Tests (write first):**
  - In `format.rs` tests, the five `policy_preview` cases of AC13 (default, all delegated, only maintain human, all human, design only). They prove the exact sentence and the human-gate count.
  - In `http.rs`, `settings_default_gates_match_core` proves the UI default policy cannot drift from core: `settings::DEFAULT_GATES` equals the values of `dtech_aidlc_core::config::DEFAULT_GATES`, which is `[(stage, value); 6]`.
  - In `http.rs`, `workflow_form_ssr` proves the default policy renders the AC-P6-08 sentence with no pending changes: six `aria-label="… gate"`, `id="policy-preview"` with the exact sentence, and no "Unsaved changes".
  - `settings_put_writes_files` and `settings_has_one_tabpanel` pass unchanged. The `.seg` groups carry no tab roles.
- **Verify:** S with filters `policy_preview settings_ workflow_form`.
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 12: gate policy as six stage tiles with preview line and save bar

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 13: Settings panels restyled, v3 classes removed (R14)

- **Layer:** the `crates/web` UI adapter (`app/settings.rs`, `app/extensions.rs`).
- **Files:**
  - `settings.rs`: restyle Access, Registry, General, Repos (with an access badge: push=`"badge ok"`, read-only=`"badge warn"`, not-found=`"badge err"`, not-checked=`"badge plain"`), GitHub, AI profiles and Agents to `card-hd`/`h2`, `badge`, `callout`, `btn`, `text-err` and `text-muted`. Behaviour, routes, bodies and ids are unchanged.
  - `extensions.rs`: remove any v3 class that is left.
  - Write class strings that contain `err` whole; never build them with `format!`. The v3 CSS block stays.
- **Tests:** the AC14 awk command (spec AC14, copied exactly) prints nothing. All frozen settings and extensions http tests pass unchanged.
- **Verify:**
  - S with filters `settings_ ext_js_ hub_js_strings extensions_`.
  - Run the AC14 command:
    ```
    for f in crates/web/src/app/extensions.rs crates/web/src/app/settings.rs; do grep -noE '"[^"]*"' "$f" | tr -d '"' | awk -v f="$f" '{n=$0; sub(/:.*/,"",n); s=substr($0,length(n)+2); k=split(s,t," "); ok=0; for(i=1;i<=k;i++) if(t[i]=="callout"||t[i]=="badge") ok=1; for(i=1;i<=k;i++) if(t[i]~/^(card-title|subtab|side-item|label)$/ || (t[i]=="err" && !ok)) print f":"n": "t[i]}'; done
    ```
- **Commit:**
  ```
  v4-ui-p6-extensions-settings-and-vim step 13: Settings panels restyled; no v3 classes in extensions.rs or settings.rs

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

### Step 14: evidence and final gate (R1, R16, R17)

- **Layer:** the evidence script and docs. Code changes only if a check finds a bug; the fix's commit then names the step it fixes.
- **Files:**
  - `crates/web/editor/check.mjs`: extend it with the browser parts of AC3-AC10, AC13 and AC16, all against both 7461 and 7462. Each item is checked on the page or editor named:
    - **AC3:** `monitorRequestedEditor`.
    - **AC4:** mount swap and id; caret preserved at offset 3 with focus on the host; the switch writes only `dtech-aidlc.vim` (`Object.keys(localStorage)` ⊆ {theme, vim}); the switch survives a reload with pill NORMAL; relative gutter with Vim on and absolute with Vim off; a forced 404 of the bundle leaves the textarea and a `disabled` switch.
    - **AC5:** New task modal: Esc → NORMAL and `[aria-modal="true"]` stays; Esc again keeps it open; `:q` with text shows `confirm` (dismissed → open); `:q!` closes with no request and no `pageerror`.
    - **AC6:** valid `:w` → one PUT with dry_run false and "Saved · rev"; a `model:` front-matter draft → no PUT and a status line starting with "E: ".
    - **AC7:** gate reason `:w`, `:wq` and `:x` send no `/gate` POST; `R` focuses the reason editor.
    - **AC8:** `A`, `R`, `N`, `?` and Ctrl+K inside the editors open nothing and send nothing.
    - **AC9:** Vim off: Tab moves focus out, `i:j` is typed, Esc does nothing.
    - **AC10:** `:wq` in New task → one `POST /api/tasks` and navigation to `/board/task/…`.
    - **AC13:** a toggle shows "Unsaved changes"; the Save body keys are exactly `gates`, `max_parallel`, `stage_timeout`; Discard restores the loaded values.
    - **AC16:** focus on a tab, a segment and the editor shows a computed ring containing the `--color-accent-ring` value.
    - All of this with `violations: []`.
  - `docs/plans/v4-ui-redesign/v4-ui-redesign.md`: complete the P6 section with the final sha256 (if the bundle changed), the check results and the browsers checked.
- **Final gate (in this order, from the repo root):**
  1. `cargo fmt --check`
  2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
  3. `cargo clippy --locked -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`
  4. `cargo leptos build --release`
  5. `cargo test --locked --workspace`, run after the leptos build so the site checks run. Known flakes under load: `dtech-aidlc-core` `github::tests::login_device_parses_code` and the CLI `central_db` `concurrent_telemetry_writers`. If one fails, re-run it alone (`cargo test --locked -p <crate> <name>`) and run `--no-fail-fast` to show every other test passing. Report it as the known flake, never as a pass.
  6. `cargo build --locked --release -p dtech-aidlc-web --features ssr` (the served binary, after the leptos build) and `cargo build --locked --release -p dtech-aidlc`.
  7. Greps, each printing nothing unless stated:
     - the AC2 CSP diff grep (step 1);
     - `git diff b536149 -- crates/web/src/app | grep -E '^\+.*style='`;
     - `git diff b536149 --stat -- crates/core crates/cli`;
     - `git diff b536149 -- crates/web/src/monitor/http.rs | grep -E '^\+.*"/api/'`;
     - `grep -rn 'dtechEditorLoad' crates/web/src/app` (must show only `editor.rs`);
     - the AC10 awk loop;
     - the AC14 command;
     - `cd crates/web/editor && npm ci --prefer-offline && ./build.sh && git diff --exit-code THIRD_PARTY_NOTICES.txt ../src/monitor/assets/editor.min.js`.
- **Browser and visual proof (harness H, nothing committed):**
  - Run the full `check.mjs` on 7461 (hub) and 7462 (Mode 1) and save the JSON to `/private/tmp/claude-501/p6-loop/evidence/`. It must exit 0 with `violations: []`.
  - Take 14 app screenshots into `/private/tmp/claude-501/p6-loop/shots/<state>-<dark|light>.png`, each dark and light. The 7 states are:
    - `/board/extensions` default, validation error and wizard (7461);
    - `/extensions` Mode 1 read-only (7462);
    - `/settings` Workflow, Access and Repos (7461).
  - Capture the matching design state from `file://…/docs/design/pages/extensions.html` and `settings.html` as `<state>-<theme>-mock.png`. For the light mock, set `document.documentElement.dataset.theme='light'`.
  - App light: set `localStorage['dtech-aidlc.theme']='light'`, reload, and assert `document.documentElement.dataset.theme === 'light'` before capture. Dark asserts it is not `light`.
  - For each pair, `shasum` dark ≠ light, and a look confirms the theme changed.
  - List the file names and hashes for the PR at Deploy.
  - Afterwards, stop the servers and Chrome and re-check `pgrep -fl "claude -p"`.
- **Commit** (plan doc, and check.mjs if changed):
  ```
  v4-ui-p6-extensions-settings-and-vim step 14: full browser evidence and P6 spike record in the plan doc

  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  ```

## Files touched

- `crates/web/editor/` (new). Steps 1, 2 and 14: `package.json`, `package-lock.json`, `entry.js`, `build.sh`, `THIRD_PARTY_NOTICES.txt` and `check.mjs`. `node_modules/` is git-ignored.
- `crates/web/src/monitor/assets/editor.min.js` (new, generated). Step 1.
- `.gitignore`: `crates/web/editor/node_modules/`. Step 1.
- `crates/web/src/monitor/http.rs`:
  - `EDITOR_JS` + provenance (1);
  - `token_stays_in_the_header` theme.rs asserts per D-c (3);
  - new tests only: `editor_js_is_served`, `editor_js_is_csp_safe` (1); `monitor_loads_editor_only_via_loader` (2); `markdown_editor_ssr`, `editor_defers_owner_callbacks` (3); `gate_reason_call_has_no_callbacks` (5); `ext_page_v4_*` (7-9); `segments_*`, `ext_dry_run_keeps_sent_draft` (9); `no_textarea_outside_editor`, `wizard_close_has_aria_label` (10); `settings_v4_section_list` (11); `settings_default_gates_match_core`, `workflow_form_ssr` (12).
- `crates/web/src/monitor/server.rs`: the `/editor.min.js` route and `page_or_asset` (1); new selectors in `tailwind_classes_match_design` (6). `page_csp` is unchanged.
- `crates/web/src/app/editor.rs` (new). Steps 2 and 3.
- `crates/web/src/app/mod.rs`: `pub mod editor`, the `LOADER_JS` script in `shell` (2), and `provide_vim()` in `App` (3).
- `crates/web/src/app/theme.rs`: `VIM_KEY`, `vim_pref`, `set_vim_pref`, `VimSignal`, `provide_vim` and a test (3).
- `crates/web/src/app/palette.rs`: `editable_target`, `in_editable` and tests (4).
- `crates/web/src/app/board.rs`: `NewTask` (`create` split out) and the `GatePanel` reason → `MarkdownEditor`, plus an SSR test (5).
- `crates/web/src/app/extensions.rs`: steps 2 and 7-10 and 13. `put_ext`, `message` and `DEBOUNCE` are unchanged, and `Wizard` stays last.
- `crates/web/src/app/settings.rs`: steps 11-13, plus a new tests module.
- `crates/web/src/app/format.rs`: `next_tab` Up/Down (11), `policy_preview` (12), and tests.
- `crates/web/style/tailwind.css`: step 6.
- `crates/web/Cargo.toml`: only if hydrate needs extra `web-sys` features (2). No new crate, and no `Cargo.lock` change.
- `docs/plans/v4-ui-redesign/v4-ui-redesign.md`: the P6 spike record (2, 14).
- `.dtech-aidlc/intents/v4-ui-p6-extensions-settings-and-vim/plan.md`: only if pass 2 deviates (same commit as the deviation).
- **Not changed:** `crates/core`, `crates/cli`, every `/api/*` route and handler, `CSP`, `page_csp`, `chart.rs`, `PageBar`, `Field`, and the v3 CSS block.

## Risks

**What could break**

- **Frozen tests** (spec "Frozen test contracts"): `ext_js_mode_gates_save` (prop lists, one `"PUT"`, four `put_ext(`, `Wizard` last), `settings_has_one_tabpanel` (8 tabs, 1 tablist, 1 `aria-selected="true"`: seg controls and resolved/audit toggles must not use tab roles on `/settings`), `settings_view_is_mode1_subset`, `hub_js_strings`, `new_task_static_fields` and `items_repo_mode_settings_are_access_and_registry`. Every step runs them (S item 4).
- **Source guards** (`token_stays_in_the_header`, `app_sources_are_csp_safe`, `pages_are_csp_safe`): one stray word in `editor.rs`, even in a comment (`localStorage`, `console`, `style=`, `url(`, `https://`, a plain `view! {`), fails the build. Fix the code, never the guard. The only guard edit is the D-c allow-list in step 3, which is critical and needs human approval.
- **Hydration mismatch:** the SSR textarea and hidden host must render identically on the client. `mounted` starts `false` on both sides. Only the post-mount effect swaps the elements.
- **Unmount during an ex command:** `:q!` or `:wq` closing a modal destroys the view. Both callbacks are deferred with `set_timeout(0)` (R5) and checked by a source test and by the check.mjs `pageerror` probe.
- **Deep links and palette:** the Board `RepoBanner` link `#token=…&hub-repos` and the palette `tab-{key}` clicks. `section_from_hash` tests and unchanged ids cover them.
- **`R` focus on the gate reason** relies on `delegatesFocus` once the host takes `id="gate-reason"`. check.mjs AC7 checks it.
- **Relative line numbers** need a gutter refresh on every selection change. `lineMarkerChange` handles it, and check.mjs reads the gutter.
- **Supply chain and licences:** about 666 KB of pinned MIT JS. The mitigations are the sha256, the lockfile, the in-repo source, the ban-list test, the notices test, and `build.sh` failing on a non-MIT licence. A human reviews the pins at the gate.

**Riskiest step:** step 2. Nobody has yet shown that `import('/editor.min.js')` from a nonce'd inline loader evaluates an IIFE bundle under `require-trusted-types-for 'script'; trusted-types 'none'` in the real app; the scratch spike used a static `<script src>`. Step 2 is a hard gate with the stop/fail paths above. Next riskiest is step 3 (the mount lifecycle, caret handoff, `setValue` sync loops), then step 9 (the `segments` boundary rules, which is why its tests come first).

**Parallel work:** after step 6, the Settings track (steps 11-12: `settings.rs`, `format.rs`) can run in a separate worktree, in parallel with the Board/Extensions track (steps 5, 7-10). The only overlap is appended tests in the `http.rs` test module (a trivial merge). Step 13 touches both `settings.rs` and `extensions.rs`, so it runs after both tracks merge. The default is serial, with one builder.

**Rejected options**

- A static `<script src="/editor.min.js" defer>` in `shell`, the Chart.js way. Every page would load it, which breaks AC-P6-02.
- A dynamically created `<script>` with `src`. `script.src` is a Trusted Types sink, and `trusted-types 'none'` blocks it.
- Mounting CodeMirror without a shadow root. style-mod puts a `<style>` in `document.head`, and `style-src 'self'` blocks it (spike finding).
- Any CSP hash, nonce for styles or `'unsafe-inline'`. Out of scope; dropping Vim is the fallback.
- CodeMirror only when Vim is on, and a textarea otherwise. Spec D-a chooses CodeMirror in both modes.
- A separate `ex_commands` list. Spec D-g: the presence of a callback is the flag, so the list could never disagree with the callbacks.
- A `wasm-bindgen-test` or Playwright harness. Out of proportion (P5 decision T). The pure-helper tests, SSR tests and `check.mjs` cover the behaviour.
- `segments` tests inside `extensions.rs`. `Wizard` must stay the last item. They go in `http.rs` instead.
- cargo running npm, or committing `node_modules`. The bundle is built by hand and vendored with its provenance.

## Proof

| AC | Evidence (step) |
|---|---|
| AC1 (R1) | step 2 `check.mjs` JSON: `mounted: true`, one hub PUT `dry_run:false`, `violations: []`, exit 0; plan doc P6 record (2, 14) |
| AC2 (R2) | CSP diff grep prints nothing; `pages_are_csp_safe`, `app_sources_are_csp_safe`, `assets_are_csp_safe` pass (1, 14) |
| AC3 (R3) | `editor_js_is_served`, `editor_js_is_csp_safe` (1); `monitor_loads_editor_only_via_loader` (2); `monitorRequestedEditor: false`; reproducible `npm ci && ./build.sh && git diff --exit-code` (14) |
| AC4 (R4) | `markdown_editor_ssr`, updated `token_stays_in_the_header` (3); check.mjs mount swap, caret, storage key, reload, gutter, 404 fallback (14) |
| AC5 (R5) | `ex_attr_maps_flags`, `editor_defers_owner_callbacks` (3); check.mjs modal Esc, `:q` confirm, `:q!` (14) |
| AC6 (R6) | `ext_js_mode_gates_save` unchanged (8); check.mjs valid and invalid `:w` (14) |
| AC7 (R7) | `gate_reason_editor_has_no_ex`, `gate_reason_call_has_no_callbacks` (5); check.mjs no `/gate` POST, `R` focus (14) |
| AC8 (R8) | `editable_target_*`, `shortcuts_never_fire_from_editor` (4); check.mjs keys inside editors (14) |
| AC9 (R9) | check.mjs Vim-off Tab, `i:j`, Esc (14) |
| AC10 (R10) | `no_textarea_outside_editor`, awk loop, `grep -c '<MarkdownEditor'` (10); `new_task_static_fields` unchanged (5); check.mjs `:wq` create (14) |
| AC11 (R11) | `ext_page_v4_*` (7-9), `segments_*`, `ext_dry_run_keeps_sent_draft` (9) |
| AC12 (R12) | `section_from_hash` cases, `next_tab_arrow_up_down`, `settings_v4_section_list`, frozen settings tests (11) |
| AC13 (R13) | `policy_preview` cases, `settings_default_gates_match_core`, `workflow_form_ssr` (12); check.mjs save bar and body keys (14) |
| AC14 (R14) | the AC14 command prints nothing (13) |
| AC15 (R15) | `git diff b536149 --stat -- crates/core crates/cli` empty; no new `"/api/` in the http.rs diff; `cargo test --locked -p dtech-aidlc` passes (14) |
| AC16 (R16) | 14 screenshot pairs with differing dark/light hashes next to the design mocks; `wizard_close_has_aria_label`, Copy path `aria-label` (8, 10); check.mjs focus ring (14) |
| AC17 (R17) | final gate items 1-7 (14) |

Reporting rule: a step counts as done only when its S checks and named tests were run and seen to pass. A test is reported as passed only after a run that showed it passing. A known flake that fails is reported as the flake, with the rest of the suite passing under `--no-fail-fast`.

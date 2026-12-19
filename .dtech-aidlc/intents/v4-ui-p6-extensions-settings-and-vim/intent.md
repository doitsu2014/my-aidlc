# Intent: v4 UI P6: Extensions, Settings and Vim

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P6: Extensions, Settings and Vim** (the P6.0 spike gate, scope, AC-P6-01..08, decisions D1/D3, gap G5 and the cross-cutting rules). Target designs: [pages/extensions.html](../../../docs/design/pages/extensions.html), [pages/settings.html](../../../docs/design/pages/settings.html) and [design-system.html#editor](../../../docs/design/design-system.html) ("Editor · Vim"). Their "Regions & behaviour" tables and the editor rules table are the basis for acceptance. Requirements kept: [BRD 12](../../../docs/brd/12-extensions.md) BR-EXT-07..09 and [BRD 04](../../../docs/brd/04-app-access-settings.md). Parent: `v4-ui-p5-monitor` (no `maintain.md` yet).

P1-P5 moved the shell, rails, Board, Intent page and Monitor to v4. Extensions and Settings still have v3 bodies, and every multi-line Markdown field is a bare `<textarea>`:
- **Extensions** (`crates/web/src/app/extensions.rs`, `ExtensionsPage`): four side-by-side columns (`grid ... xl:grid-cols-4`, `extensions.rs:393`: Standard, Hub layer, Repo layer, Resolved brief). The hub layer editor is `<textarea rows="16">` (`extensions.rs:286`). The wizard editor is another one (`extensions.rs:562`). The design has a tree (Agents / Templates with H/R presence and conflict badges), one editor with layer tabs (Standard, Hub ✎, Repo 🔒), path and revision, and a resolved pane where hub additions show in accent and repo additions in the deploy hue.
- **Settings** (`crates/web/src/app/settings.rs`, `SettingsView`): a horizontal `role="tablist"` of `.subtab` buttons over one card (`settings.rs:62-88`). The gate policy is six `<select>` elements (`WorkflowForm`, `settings.rs:513-523`) with three explanation bullets. The design has a grouped vertical section list (Machine: Access, Registry · Hub: General, Repos, Workflow, Agents · Integrations: GitHub, AI profiles) with status badges, six stage tiles with a delegated/human segmented control, a preview line, and a save bar that shows unsaved changes.
- **v3 classes left**: both files still use the block marked "v3 classes, until the page phases replace them" (`crates/web/style/tailwind.css:238`): `.card-title`, `.subtab`, `.side-item`, `.err`, `.label`.
- **Plain textareas elsewhere**: the New task description (`board.rs:490`) and the gate reason (`board.rs:1321`).
- **No Vim**. Plan goal 4 adds an optional Vim mode to these editors. Gap G5: CodeMirror injects styles (style-mod) and builds DOM, and both must pass the frozen CSP (`CSP`, `crates/web/src/monitor/http.rs:17`; `page_csp`, `server.rs:53`): `script-src 'self'`, `style-src 'self'`, `require-trusted-types-for 'script'; trusted-types 'none'`. Nobody has shown this works yet.

Proposed by the requester (the plan fixes the shape and Design works out the details):
- **P6.0 spike first, at most one day, as the gate for the Vim part.** Build CodeMirror 6 + `@replit/codemirror-vim` into one pinned bundle served at `/editor.min.js` (D3), loaded lazily only when an editor mounts, under the unchanged CSP. Pass = an editor mounts, `:w` fires a Rust callback, and the console shows no CSP or trusted-types violation. **If it fails**, P6 ships without Vim: a plain textarea with the new styling, and the reason is recorded in the plan doc. The CSP is never loosened to make it pass.
- A `MarkdownEditor { value, on_save, vim_allowed, ex_commands }` component used in three places: the Extensions hub-layer editor (`:w` = Save hub layer, `:wq` = Save + close in the wizard), the New task description (`:wq` = Create), and the gate reason (**no ex commands**). VIM switch stored in `localStorage["dtech-aidlc.vim"]` (G3/D1), status line, relative line numbers when Vim is on, `aria-live="polite"` mode announcements.
- Extensions and Settings layouts as in the designs above.

Open questions for Design:
1. **Spike browsers.** The plan says Chrome, Firefox and Safari. The brief accepts headless Chrome, plus Firefox and Safari only if available on the build machine. Which is the bar for "pass"?
2. **Esc in a modal.** Today Esc is handled by the global keys (`palette.rs:47-50`). The editor rule is "Esc inside a modal goes back to NORMAL and never closes the dialog". Does this apply only with Vim on, and how does a plain-mode editor in a modal behave?
3. **Preview line for a non-default policy.** AC-P6-08 fixes the default text. The design adds "2 human gates per intent (default)". What is the exact wording for other policies, such as all delegated or all human?
4. **Resolved-pane highlighting.** Do hub and repo additions come from data the API already returns (`/api/extensions/{key}` preview per repo), or is a new field needed? The default is no API change.
5. **Settings deep link.** `/settings#hub-repos` selects Repos today (`settings.rs:36-46`). Does it keep working with the section list, and do other sections get anchors?

## Who
- **Hub owners (Mode 2)** who edit hub extension layers, set the gate policy, repos, GitHub and AI profiles (BRD 04, BRD 12 section 5).
- **Developers (Mode 1)** who view extensions read-only and the Machine settings (Access, Registry).
- **Anyone who writes task descriptions or gate reasons on the Board**, and in particular keyboard and Vim users (plan goal 4).
- **Asked by:** the repo owner, who wrote the v4 plan and design. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- The Vim question is settled by evidence. Either Vim works under the unchanged CSP, or the plan doc records why it does not and P6 ships the styled plain editor.
- `/board/extensions` (and `/extensions` in Mode 1) matches `pages/extensions.html` in dark and light: tree, editor with layer tabs, and a resolved pane that shows where each part came from. It keeps the validation error, Mode 1 read-only and Expand wizard states.
- `/settings` matches `pages/settings.html`: grouped vertical sections, and a gate policy that reads as six stage tiles with a plain-language preview of where runs will wait for a human.
- The three multi-line Markdown fields share one editor. Vim is an opt-in preference per browser. With Vim off, the editor behaves like a textarea. No Vim command ever decides a gate.
- Page shortcuts never fire while someone is typing in an editor.
- No v3-era styling is left in `extensions.rs` or `settings.rs`.
- Workflow rules, gate semantics, the API, the CLI and the CSP do not change. No code sets a `style` attribute string from Rust.

## Signals of success
- **P6.0 spike outcome**: the plan doc's P6 section records the result (pass or fail), the browsers checked and the pinned CodeMirror and `@replit/codemirror-vim` versions. On pass, the PR has evidence (console log or test output) that the editor mounted, `:w` called the Rust callback, and there were zero CSP or trusted-types violations in headless Chrome, plus Firefox and Safari where available. On fail, the plan doc states the reason, and the three editors are styled plain textareas.
- **AC-P6-01**: the diff leaves `CSP` (`http.rs`) and `page_csp` (`server.rs`) unchanged, including `require-trusted-types-for 'script'; trusted-types 'none'`, and their tests pass with unchanged assertions. Mounting an editor logs no violation (spike evidence attached).
- **AC-P6-02**: `/editor.min.js` is served with the vendored bytes (a test asserts it, like `/chart.umd.min.js`), and a provenance comment records the pinned versions and sha256. It is requested only on pages that mount an editor. Loading `/monitor` makes no request for it (network log or test).
- **AC-P6-03**: in Vim mode inside a modal, Esc returns to NORMAL and the modal stays open. `:q` with unsaved changes asks for confirmation, and `:q!` discards them.
- **AC-P6-04**: `:w` in the Extensions editor sends the same validation and `PUT /api/extensions/hub/{kind}/{name}` as the Save button. With validation errors it sends no `PUT`, and the status line shows the error.
- **AC-P6-05**: in the gate reason editor, `:w`, `:wq` and `:x` send no request. A test asserts that no ex command is registered for that editor.
- **AC-P6-06**: while an editor has focus, pressing `A`, `R`, `N`, ⌘K/Ctrl+K or `?` does not trigger the page action. Checked by a test on the shortcut guard (`palette::shortcut`, and the Intent and Board key handlers) with the editor element as the event target.
- **AC-P6-07**: with Vim off, Tab moves focus out of the editor, and `i`, `Esc`, `:` and `j` type or act as in a textarea (no modal keys).
- **AC-P6-08**: with the default policy (plan..test delegated, deploy and maintain human, `crates/core/src/config.rs:12-19`), the Settings preview reads exactly "Runs go Plan → Test unattended, then wait for you at Deploy and Maintain". For any other policy it states the number of human gates. A unit test covers the default and at least one other policy.
- **Three editors**: the Extensions hub-layer editor (and the wizard), the New task description and the gate reason all use `MarkdownEditor`. Grep finds no `<textarea` left in those three places in `extensions.rs` and `board.rs`. The VIM switch writes only `localStorage["dtech-aidlc.vim"]`, and the choice survives a reload.
- **Extensions layout**: the page shows the tree (Agents (n), Templates (n), H/R presence, conflict badge), one editor with Standard / Hub / Repo tabs, path and revision, and the resolved pane with hub additions in accent and repo additions in the deploy hue. Repo is read-only in the hub UI, and Mode 1 is read-only throughout. Save is disabled while there are errors.
- **Settings layout**: the section list is grouped Machine / Hub / Integrations, and Mode 1 shows only Machine. The Workflow section shows six stage tiles, each with a delegated/human segmented control, the preview line and a save bar for unsaved changes. Saving sends the same `PUT /api/settings/workflow` body as today.
- **v3 styling removed**: grep finds none of `card-title`, `subtab`, `side-item`, the bare `err` class or the bare `label` class in `extensions.rs` or `settings.rs`.
- **Unchanged parity**: the existing extensions and settings http tests and the CLI `extensions` and `settings` tests pass unchanged. No new `/api/` route.
- **Visual check**: the PR has dark and light screenshots of Extensions (default, validation error, Mode 1 read-only, wizard) and Settings (Workflow, Access, Repos), each next to the matching design state.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass. Grep finds no new `style=` string set from Rust.

## Out of scope
- Any CSP change, including adding hashes, nonces or `'unsafe-inline'` for the editor. If Vim needs one, Vim is dropped (spike fail path).
- Workflow, gate, runner or extension-resolution behaviour (BRD 07, 08, 12). Changes to the API, CLI or settings schema. New routes.
- Vim on single-line inputs (titles, URLs, ports). Any ex command that approves or rejects a gate.
- Setting `style=` attribute strings from Rust.
- The Deploy and Maintain stages of this intent (handled later by the loop). Replacing the README monitor screenshots.
- Layouts below 1024 px. Web fonts.
- Open questions 1-5 under Problem are for Design to answer.

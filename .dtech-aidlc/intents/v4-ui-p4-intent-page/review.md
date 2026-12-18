# Review: v4 UI P4: Intent page

## PR
https://github.com/doitsu2014/my-aidlc/pull/26 (Release 2.21.0: v4 UI stage rail and intent page, P2 and P4 in one PR, as the owner decided).
Human review required: yes. It adds a single-key approve (`A`) for human gates and touches the gate decision UI. No auth, payment, migration or infrastructure code changed.
Scope reviewed: the full PR diff, origin/main..HEAD (HEAD ac92efd; `origin/main` is d080889, unchanged since the last review, so no merge was needed). `crates/web` only; `core` and `cli` are untouched, so CLI parity is unaffected. The CSP is unchanged (no `const CSP`, `style-src` or `script-src` line in the diff). No `style=`, `style:`, `inner_html` or storage use in the added Rust. Artifacts and briefs render as escaped text in `<pre>`. Version is 2.21.0 (Cargo.toml, Cargo.lock, CHANGELOG, architecture docs).
Re-run after Go back ("A and R must not fire while any dialog is open; add a test"). Since the last review the only code change is commit ac92efd (board.rs +6/-2, palette.rs +29/-2); the rest of the diff is as already reviewed.

## Findings
Previous major, closed: `A` approving behind the extension-brief modal. Verified in code and evidence. `palette.rs` adds `Overlay::Dialog` and `modal_open()` (DOM query for `[aria-modal="true"]`, hydrate only). `board.rs:1087-1092` passes `overlays.get_untracked().or_else(|| modal_open().then_some(Overlay::Dialog))` to `shortcut()`, which returns `None` for every key except `Escape` while any overlay is set, and the listener ignores `Close`. Both existing dialogs carry `aria-modal="true"` (`Modal`, mod.rs:219; palette, palette.rs:401), and both mount their DOM only while open, so the check is not stale after close. Test `a_and_r_with_dialog_open_is_none` covers `a A r R` with a dialog and the unguarded case. Browser (test-report AC4): with the extension brief open, `a`/`A` sent 0 gate requests, `r`/`R` did not take focus, and after Close `a` sent one request. No remaining blocker or major in this diff.

- major (pre-existing, not from this diff) — crates/web (`dtech-aidlc-web` bin, `monitor::run`) on Windows — `cargo build --workspace` fails at link time on windows-latest since #24 (LNK2019 on `monitor::run`; same on merged #24 and #25), so the Windows job is red on every PR. Needs its own fix; this PR cannot be called fully green until then.
- minor — crates/web/src/app/board.rs:1041-1066 — no in-flight guard. Two separate `A` presses (key repeat is filtered) or a double click send two POSTs; the second surfaces as an error after the first has recorded. Disable the buttons while a request is pending.
- minor — crates/web/src/app/board.rs:1044 — `A` on a disabled card (no revision, or stale) is silently ignored, while the footer hint still says "A approve". Show the reason or hide the hint when disabled.
- minor — crates/web/src/app/palette.rs:53-54 — accepted deviation, recorded for the owner: single-character shortcuts with no way to turn them off fall under WCAG 2.1.4. The guards (editable element, modifiers, overlay or dialog open, key repeat) limit it; a setting or "only while the card is focused" would close it.
- minor — crates/web/src/app/format.rs `decision_row` — shows the card for a `ready` + `human` stage even when the runner is `blocked` or `queued`; only `running` hides it. Confirm that is intended.
- minor — test coverage — the `A`/`R` listener glue (including `modal_open`), the 409 path and `#decision` scrolling have only manual CDP evidence (test-report). The decisions in `shortcut()` are unit-tested; the DOM query in `modal_open` is not.
- Not from this diff: `dtech-aidlc-core github::tests::login_device_parses_code` is flaky (300 ms device wait); it failed once in the Test run and passes alone on retry. `core` is untouched.
- Accepted by the owner, not findings: the h2 title, raw-text artifacts without a Raw toggle, single-key approve with guards, the test-only `hub_js_strings` change (c5c7503), and Monitor rails showing done and current only.
- Scope creep: none found. The removed `.dot*` and `.badge-ok/-err` classes have no remaining user (guarded in `tailwind_classes_match_design`).

## CI status
pending — https://github.com/doitsu2014/my-aidlc/pull/26/checks. The last completed run, on 9a3af05 (before the dialog fix): https://github.com/doitsu2014/my-aidlc/actions/runs/50305000964. build-test macOS and Ubuntu, site macOS and Ubuntu, and GitGuardian pass; build-test (windows-latest) fails in `cargo build --locked --workspace` on the pre-existing link error (job 155168374960; the same error is on #24, run 50261072815, and #25, run 50275215818). A run on the new head starts when this branch is pushed; the result is recorded in a follow-up commit.
Local gate at ac92efd (test-report): `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and wasm/hydrate clippy exit 0; `cargo leptos build --release` exits 0; `cargo test --locked --workspace --no-fail-fast` 538 passed, 1 failed (the flake above), web lib 168 passed.

## Release decision
ready-with-risks — the dialog-key major is fixed and tested, both specs are met, and the local gate and the non-Windows CI jobs pass; remaining risks are the red Windows job inherited from #24 and #25 and the minors above.

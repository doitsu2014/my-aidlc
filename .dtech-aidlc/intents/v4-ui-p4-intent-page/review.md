# Review: v4 UI P4: Intent page

## PR
https://github.com/doitsu2014/my-aidlc/pull/26 (Release 2.21.0: v4 UI stage rail and intent page, P2 and P4 in one PR, as the owner decided; `main` merged in, #25 was `deploy/` only).
Human review required: yes. It adds a single-key approve (`A`) for human gates and touches the gate decision UI. No auth, payment, migration or infrastructure code changed.
Scope reviewed: df7f4a9..HEAD, `crates/web` only. `core` and `cli` are untouched, so CLI parity is unaffected. The CSP is unchanged (no `const CSP`, `style-src` or `script-src` line in the diff). No `style=`, `style:`, `inner_html` or storage use in the added Rust. Artifacts and briefs render as escaped text in `<pre>`. The version is 2.21.0 (Cargo.toml, Cargo.lock, CHANGELOG, architecture docs). The README and the `.github/badges/version.svg` badge (stale at 2.12.0) carry no 2.20.0 string, so they are unchanged.

## Findings
- major — crates/web/src/app/palette.rs:42-53 with crates/web/src/app/board.rs:1090 — `A` approves the gate while an `aria-modal` dialog is open. `shortcut()` only knows the palette and shortcuts overlays. The extension-brief `Modal` (board.rs:869, opened from a chip button, so focus is not in an editable element) is not an overlay, so `a` records an irreversible approval behind the dialog, and `r` moves focus out of it. Fix: have the decision card's listener skip while any `[role=dialog]` is shown, or make `Modal` register in `OverlaySignal`; add a test.
- minor — crates/web/src/app/board.rs:1041-1066 — no in-flight guard. Two quick `A` presses (key repeat is filtered, separate presses are not) or a double click send two POSTs; the second surfaces as an error message after the first has recorded. Disable the buttons while a request is pending.
- minor — crates/web/src/app/board.rs:1044 — `A` on a disabled card (no revision, or stale) is silently ignored. The footer hint still says "A approve". Show the reason or hide the hint when disabled.
- minor — crates/web/src/app/palette.rs:53-54 — accepted deviation, recorded for the owner: single-character shortcuts with no way to turn them off fall under WCAG 2.1.4. The guards (editable, modifiers, overlay, repeat) limit it; a setting or "only while the card is focused" would close it.
- minor — crates/web/src/app/format.rs `decision_row` — shows the card for a `ready` + `human` stage even when the runner is `blocked` or `queued`; only `running` hides it. Confirm that is intended.
- minor — test coverage — the `A`/`R` listener, the 409 path and `#decision` scrolling have only manual CDP evidence (test-report Gaps). The pure `shortcut()` decisions are unit-tested.
- Accepted by the owner, not findings: the h2 title, raw-text artifacts without a Raw toggle, single-key approve with guards, the test-only `hub_js_strings` change (c5c7503, verified: only source markers changed), and Monitor rails showing done and current only.
- Scope creep: none found. Both intents' changes stay in their specs; the removed `.dot*` and `.badge-ok/-err` classes have no remaining user (guarded in `tailwind_classes_match_design`).

## CI status
pending — https://github.com/doitsu2014/my-aidlc/pull/26/checks (build-test on macOS, Ubuntu and Windows, site on macOS and Ubuntu; GitGuardian passed). Local gate on the merged branch passed: `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, wasm/hydrate clippy, `cargo test --locked --workspace --no-fail-fast` (web 167, core 177, no failures; the known `login_device_parses_code` flake did not fire). `cargo leptos build --release` is not re-run after the merge; CI runs it.

## Release decision
ready-with-risks — the work meets both specs and the local gate passes, but `A` can approve a human gate behind an open modal (major, small fix); CI is still pending.

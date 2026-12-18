# Intent: v4 UI P4: Intent page

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P4: Intent page** (scope and AC-P4-01..05). Target design: [docs/design/pages/intent.html](../../../docs/design/pages/intent.html). Its "Regions & behaviour" table is the basis for acceptance. Parent: `v4-ui-p2-stage-rail-stepper-and-status-b`. P2 and P4 ship together in one PR.

The repo owner opened `/board/intent/add-file-a-to-my-cms` on the live app and reported that it does not match `pages/intent.html`. Their screenshot shows a single column of full-width cards: Runner, Affected repos (a 6-column table), six stage cards, then a plain-text audit. The design has a two-column layout: stepper header, decision card first, artifact tabs inline, and a right rail with Runner, Affected repos and Audit.

P2 added the `Stepper` at the top of `IntentView` (`crates/web/src/app/board.rs:604`). P2 then kept the six v3 stage cards on purpose ("temporary duplication: until P4", P2 `spec.md`). They hold things the new layout has no place for yet:
- **"View artifact"**: one button per stage card (`StagesTab`, `board.rs:663`). It opens a `<pre>` viewer below all the cards (`board.rs:703`). The design wants tabs that open at the current stage.
- **Per-stage revision, policy and reviewer note**: shown on the cards (`board.rs:661-664`).
- **`ExtBadges`**: the `ext: hub/repo · <rev>` chips and the resolved-brief modal (`board.rs:728`). The design puts these chips in the artifact tab header.

Other gaps between the code and the design:
- **Approval**: `GatePanel` (`board.rs:916`) is the third card down, after Runner. The design puts it first. Its button says "Approve" with no revision, it has no `A`/`R` shortcuts, and a 409 only shows text (`STALE`) instead of disabling both buttons and showing a reload callout.
- **Runner** (`RunnerPanel`, `board.rs:780`) lists one `AiLines` row per stage. The design shows a compact key/value list (stage, PID, elapsed, retries, model) and a log tail.
- **Audit** is a plain list joined with `·` (`board.rs:670-701`). The design shows a timeline with a dot coloured by the stage hue, red for reject.

Proposed by the requester (the plan fixes the shape; Design works out the details): the layout above, an Approve label with the short revision ("Approve a1b2c3d"), and `A`/`R` shortcuts. `R` only focuses the reason field and never rejects. The states to cover are: not run, blocked, stale revision (409), reject without a reason, the Telemetry tab, and the extension brief modal.

Open questions for Design:
1. **Rendered Markdown.** The design shows rendered Markdown with Raw/Copy. Today the code shows a `<pre>`. The CSP has `trusted-types 'none'`, so `innerHTML` cannot be used. How do we render Markdown: build nodes from a parser in Rust, or keep the raw text and add styling only?
2. **Where per-stage notes and revisions go** now that the stage cards are gone: in the Stepper's status line, the artifact tab header, or the Audit? The design shows the revision in the step tile (`rev 1c0e`) and nothing for the note.
3. **Runner model line.** Does the per-stage `AiLines` history stay (folded away, or moved to Telemetry), or does the rail show only the current stage's model?
4. **Revision for the Approve label.** Should Approve read the revision from the current stage row, as `GatePanel` does today?

## Who
- **Hub owner / tech lead and reviewers (Mode 2).** The intent page is where they review artifacts and approve or reject human gates (personas in `docs/brd/00-overview.md` section 4).
- **Asked by:** the repo owner, who wrote the v4 plan and design, reported the mismatch on the live app, and chose to do P2 then P4 in one PR. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- `/board/intent/:id` matches `pages/intent.html` in dark and light: Stepper header (id, runner badge, title, task link, repos, AI profile/model), a main column with the decision card first and artifact tabs below, and a right rail with Runner, Affected repos and Audit.
- The six v3 stage cards are gone. Nothing they showed is lost: artifacts, revisions, notes and extension chips with the brief modal all have a place in the new layout.
- A reviewer can approve with `A` or the button. Both send the same request bound to the revision shown. `R` takes the user to the reason field. A stale revision blocks the decision and tells the user to reload. An empty reason blocks a reject.
- The decision card has the stable anchor `#decision`, so P3's Needs-you Review link can jump to it.
- Gate semantics (BRD 07), the API, the CLI and the CSP do not change. No code sets a `style` attribute string.

## Signals of success
- **AC-P4-01**: the decision card renders only when the current stage's gate policy is `human`, its status is `ready` and the runner is not `running`, the same rule as `needs_human` today (`board.rs:636`). A test covers the shown case and at least one hidden case (delegated policy, or a stage that is not ready).
- **AC-P4-02**: pressing `A` with nothing focused sends a `POST /api/intents/{id}/gate` body identical to the Approve button's (`stage`, `decision: "approve"`, `revision`, `reason`). Pressing `A` while the reason field has focus types "a" and sends nothing. `R` with nothing focused moves focus to the reason field and sends nothing.
- **AC-P4-03**: a 409 `stale_revision` response disables Approve and Reject and shows the reload callout ("The artifact changed since this page loaded…" with a reload link), as in the design's "Decision · stale revision" state.
- **AC-P4-04**: Reject with an empty or whitespace-only reason shows "A reason is required to reject." and sends no request.
- **AC-P4-05**: the artifact tabs list exactly the stages whose row has an artifact, in stage order, and the tab for the current stage is selected on load (or the latest stage with an artifact, if the current one has none).
- **Approve label**: the button reads `Approve <short revision>`, for example "Approve a1b2c3d", the same short form as `short()`.
- **Stage cards retired**: `StagesTab` no longer renders one `.card` per stage. A grep shows no "View artifact" string in `board.rs`. `ExtBadges` chips appear in the artifact tab header, and clicking one still opens the resolved-brief modal (`GET /api/intents/{id}/extensions/{stage}`).
- **`#decision` anchor**: the decision card has `id="decision"`, so a load of `/board/intent/{id}#decision` scrolls to it.
- **States present**: runner not run (Run button), runner blocked (Retry plus a copyable `dtech-aidlc back …` command), Affected repos before Design ("chosen at Design") and with `pr_error` ("unavailable" with the reason as a tooltip), and the Telemetry tab (usage tiles plus events table). Each one renders as in `pages/intent.html` "States & variants".
- **Shortcuts help**: the `?` dialog lists `A` and `R` for the intent page.
- **Visual check**: the PR has dark and light screenshots of the intent page default state, decision stale state, decision reject-needs-reason state, runner blocked and not run states, and the Telemetry tab, each next to the matching `docs/design/pages/intent.html` state.
- **CSP unchanged**: `CSP` (`crates/web/src/monitor/http.rs:17`) and `page_csp` (`crates/web/src/monitor/server.rs:53`) are unchanged in the diff, and the existing CSP tests pass with their assertions unchanged. `grep` finds no new `style=` string set from Rust.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.

## Out of scope
- **P6:** the Vim/CodeMirror editor for the gate reason. P4 uses a plain `<textarea>`.
- **P3:** the Board Needs-you strip, the sidebar count and G1. P4 only provides the `#decision` anchor that P3 will link to.
- **P5:** the Monitor layout.
- Any change to workflow rules, gate semantics (BRD 07), the runner, the API or the CLI. Any change to the CSP.
- Responsive layouts below 1024 px (plan, "Out of scope (later)").
- Open questions 1-4 under Problem are for Design to answer.

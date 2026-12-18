# Intent: v4 UI P2: stage rail, stepper and status badges

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P2: stage rail, stepper and status badges** (scope and AC-P2-01..03). Target visuals: [docs/design/README.md](../../../docs/design/README.md), `docs/design/tokens.css` (`.rail`, `.stepper`/`.step`, `.badge.*`) and `docs/design/design-system.html#status`. P1 (tokens and shell) shipped in 2.20.0.

The repo owner opened the live intent page (`/board/intent/add-file-a-to-my-cms`) and reported that it does not match `docs/design/pages/intent.html`. The cause is that only P1 has shipped. P1 left page bodies on their v3 layout ("page bodies keep their v3 layout", plan P1), so they still use v3 progress and status visuals:

- **Six dots instead of a rail.** `StageDots` (`crates/web/src/app/board.rs:255`) draws six `.dot` items (done, current, to do) on Board task cards (`TaskCard`, `board.rs:210`). Monitor builds its own copy of the dots inline (`crates/web/src/app/monitor.rs:823`). Neither one can show the design's *awaiting you* (striped) or *blocked* states, and neither uses the stage hues.
- **Six stage cards instead of a stepper.** `StagesTab` (`board.rs:643`) renders one card per stage. The design has a six-step stepper in the intent header (`pages/intent.html:383`).
- **Plain-text statuses.** Stage statuses use `badge-ok` for `approved`/`skipped`, `font-semibold` for `ready` and plain `label` text for everything else (`board.rs:667`). The runner state is bold text, red only when `blocked` (`board.rs:842`). Monitor session outcomes use `badge-err`/`badge-ok` (`monitor.rs:904`). The v4 `.badge` variants (`ok warn err info accent plain live`) were ported in P1 (`crates/web/style/tailwind.css:153-161`) but nothing uses them yet. The old `.badge-ok`/`.badge-err` are still defined (`tailwind.css:190-191`).
- **Missing classes.** `tailwind.css` has no `.rail`, `.stepper` or `.step` classes yet.

P3 (Board), P4 (Intent page) and P5 (Monitor) all reuse these three visuals, so P2 has to land first.

Proposed by the requester (the plan fixes the shape; Design works out the details): a `StageRail { stage, state }` component that replaces `StageDots` and has the states done / current / awaiting-you (striped) / blocked, uses the stage hue on each segment, and has an aria label such as "deploy 5/6, awaiting you". A `Stepper` component for the intent header. A `Badge` component for runner and outcome states that replaces `.badge-ok`, `.badge-err` and the loose text styles. `StageRail` is used on Board cards, the Task intents table, Monitor intents rows and the Monitor sidebar list.

Open questions for Design:
1. **Where the Stepper goes in P2.** The intent page layout is P4. Does P2 put the `Stepper` on the intent page now (above the stage cards, or in place of them), or only build and test it so P4 can use it? The reported mismatch on the intent page will only be partly fixed until P4 ships either way.
2. **Which badge the not-run state gets.** `design-system.html#status` shows `pending` (neutral), `running` (info, live), `queued` (info), `awaiting_approval` (warn), `blocked` (err), `approved` (ok) and `skipped` (neutral). Is the not-run state in AC-P2-03 shown as `pending`? Stage statuses `ready` and `rejected` are also in use but have no badge in the design. Which variant does each get?
3. **Rail state on Monitor.** Monitor rows get their progress from usage events (`progress`, `monitor.rs:823`), not from the runner. Can Monitor rails show awaiting-you and blocked, or only done and current?
4. **Removing `.badge-ok`/`.badge-err`.** `crates/web/src/app/extensions.rs:247-249` also uses them, and the Extensions page belongs to P6. Does P2 remove the old classes everywhere, which means touching `extensions.rs`, or only from the surfaces P2 owns?

## Who
- **Hub owner / tech lead and reviewers (Mode 2).** They read progress and status on the Board, Task and Intent pages.
- **Developer (Mode 1).** Reads the Monitor intents table.
- The personas come from `docs/brd/00-overview.md`, section 4.
- **Asked by:** the repo owner, who wrote the v4 plan and design, and who chose to run P2 and then P4. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- Every stage-progress display (Board task cards, Task intents table, Monitor intents rows and the Monitor sidebar list) shows the v4 stage rail. The rail has one segment per stage in that stage's hue, distinct done, current, awaiting-you and blocked states, and an aria label with the stage, its position and its state. Done and closed intents show every segment as done, as they do today.
- A stepper with the six stages and their done and current states, matching `pages/intent.html`, exists for the intent header.
- Runner states and outcome states show as v4 badges, one variant per state, matching `design-system.html#status`. The old six-dot visuals and the loose status text styles are gone from the surfaces P2 covers.
- The CSP, workflow rules, API and CLI behaviour do not change. No code sets a `style` attribute string: the inline `style="color:var(--warn)"` in the mockup becomes a class.

## Signals of success
- **AC-P2-01**: `grep -rn StageDots crates/` returns nothing, and `crates/web/src` has no `class="dot"` and no `dot-done`/`dot-current`. Board cards, the Task intents table and Monitor intents rows each render `StageRail`, as an SSR test or a grep of the call sites shows.
- **AC-P2-02**: a unit test renders `StageRail` for all 6 stages × 4 states (24 cases). For each case it checks the class on each segment (`done`, `cur`, `wait` or `blocked`, or none) and the aria label, for example "deploy 5/6, awaiting you".
- **AC-P2-03**: a unit test maps the runner states `queued`, `running`, `blocked`, `awaiting_approval` and the not-run state to exactly one badge variant each, and each variant equals the one in `design-system.html#status` (`queued` → `info`, `running` → `info live`, `awaiting_approval` → `warn`, `blocked` → `err`).
- **Stepper**: an SSR or unit test renders the `Stepper` for a stage in the middle of the flow. It checks six `.step` items: the ones before that stage have `done`, the stage itself has `cur`, and the ones after have neither.
- **CSS present**: `crates/web/style/tailwind.css` defines `.rail` (with `done`, `cur`, `wait` and `blocked`) and `.stepper`/`.step` (with `done` and `cur`), with values taken from `docs/design/tokens.css`.
- **CSP unchanged**: the `CSP` constant (`crates/web/src/monitor/http.rs:17`) and `page_csp` (`crates/web/src/monitor/server.rs:53`) are unchanged in the diff, and the existing CSP tests pass with their assertions unchanged.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.
- **Visual check**: the PR has dark and light screenshots of a Board card, the Task intents table and a Monitor intents row, each next to the matching `docs/design/pages/*.html` state.

## Out of scope
- **P4, the Intent page layout (the next intent):** the decision card, the artifact tabs, the right rail with Runner, Affected repos and Audit, the Approve label with the revision, and the A/R shortcuts. Making `/board/intent/:id` fully match `pages/intent.html` is P4's job.
- **P3:** the Board layout, the Needs-you inbox, the sidebar count and G1 (`intents_detail` in `/api/tasks`).
- **P5:** the Monitor layout, KPI tiles and chart colours.
- **P6:** the Extensions and Settings layouts and the Vim editor.
- Any change to workflow rules, gates, the runner, the API or the CLI.
- Any change to the CSP, or any `style` attribute string set from Rust.
- Open questions 1-4 under Problem are for Design to answer.

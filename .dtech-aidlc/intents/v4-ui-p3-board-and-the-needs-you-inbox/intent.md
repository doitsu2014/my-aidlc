# Intent: v4 UI P3: Board and the Needs-you inbox

## Problem
Source plan: [docs/plans/v4-ui-redesign/v4-ui-redesign.md](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), phase **P3: Board and the Needs-you inbox** (scope, AC-P3-01..05, gaps G1/G2). Target design: [docs/design/pages/board.html](../../../docs/design/pages/board.html). Its "Regions & behaviour" table and "States & variants" are the basis for acceptance. Parent: `v4-ui-p4-intent-page`. P1, P2 and P4 are merged (sidebar shell, `StageRail`/`Badge`, `palette::modal_open()`, `client::reveal`, the `#decision` anchor).

Plan goal 2: "Put the human's work first: show gates awaiting a human and blocked runs on every page (the **Needs you** inbox and the sidebar count)." Today none of this exists:
- **No inbox.** `/board` (`BoardView`, `crates/web/src/app/board.rs`) shows only the v3 Kanban. A gate awaiting a human or a blocked run is only visible by opening each intent. The sidebar (`crates/web/src/app/sidebar.rs`) has no Needs-you count.
- **N+1 requests (G1).** `GET /api/tasks` returns `intents` as ids only (`core::task::list`, `crates/core/src/task.rs`). So each `TaskCard` fetches `GET /api/tasks/{id}` to get its per-intent stages (`board.rs`, "The per-intent stages come from the task's detail"). A board with N tasks makes N+1 requests. Only `task::detail` builds `intents_detail` (stage, status, repos, runner).
- **Layout gap.** The design has a Needs-you strip, Kanban columns with counts, task cards with one rail per intent and a colour-coded stage label, a restyled New task modal, and the `N` shortcut. The code has none of these in the v4 form.

Proposed by the requester (the plan fixes the shape; Design works out the details):
- G1: in `core::task::list`, add `intents_detail` to each task by reusing the row builder from `task::detail` (pulled out as one private fn). No new route. `GET /api/tasks/{id}` stays unchanged. CLI `task list --json` gets the same field (parity, BRD 01).
- G2: derive the Needs-you items on the client from the G1 data: runner `awaiting_approval` = awaiting you, runner `blocked` = blocked, task `suggest_done` = ready to close. No new endpoint (D2).
- Review link format `/board/intent/{id}#token=<t>&decision`, not a plain `#decision`. Reason given by the requester: the auth token lives in the same URL fragment, so a plain `#decision` link gets a 401 on a fresh load. P4's `client::reveal` already accepts `#token=<t>&decision`. This refines the plan's AC-P3-03 wording (`#decision`).

Open questions for Design:
1. **Token in the link.** Where does the Board get `<t>` to put in the Review href? Does it come from the current session? Is it added only when the page itself was opened with a token, or always? Any risk of exposing the token in copied links? Should a same-tab in-app navigation (already authenticated) still carry it?
2. **Refresh cadence.** What counts as "a refresh" for AC-P3-02 and the sidebar count: page load, after an action (Retry, Mark Done, Create), `/api/events`, or a timer? And how does the sidebar get the count on non-Board pages (it must not add a per-page fetch pattern that breaks "one `/api/tasks` per refresh" on the Board)?
3. **Mode 1 (repo).** D4 says Mode 1 has no Board or Needs you. Confirm the sidebar count is hidden in Mode 1.
4. **Ordering within a group** (for example, oldest first) and what the "+n more" control does (expand in place, or filter the Board).

## Who
- **Hub owner / tech lead and reviewers (Mode 2).** They approve human gates, retry blocked runs and close finished tasks (personas in `docs/brd/00-overview.md` section 4). The Board is the hub home, and the inbox tells them what is waiting on them.
- **Asked by:** the repo owner, who wrote the v4 plan and design and set the `#token=<t>&decision` requirement. **Decides:** the repo owner, at each dtech-aidlc gate.

## Outcome
- `/board` matches `pages/board.html` in dark and light: the Needs-you strip, New / Active / Done columns with counts (Done shows the latest 1 and "Show n more"), and task cards with title, mono id, a 2-line description, one `StageRail` per intent with a stage label (amber for you, red for blocked) and repo chips (max 2, then +n).
- A reviewer sees every gate awaiting them, every blocked run and every task ready to close, and acts from the Board: Review (jumps to the decision card), Retry, Mark Done.
- The sidebar shows the Needs-you count on every page.
- The Board loads with one request for tasks, not one per task. The CLI `task list --json` carries the same `intents_detail`.
- The empty-hub state, the New task modal (plain textarea) and the `N` shortcut work as in the design.
- Workflow rules, gate semantics, the runner, other API routes and the CSP do not change. No `style=` string is set from Rust. P2's `StageRail`/`Badge` and P4's shortcut and modal patterns are reused, not re-implemented.

## Signals of success
- **AC-P3-01**: a test in `crates/web/src/monitor/http.rs` shows that `GET /api/tasks` returns, for each task, `intents_detail` with `stage`, `status`, `repos` and `runner` for each intent. The existing `GET /api/tasks/{id}` test passes with its assertions unchanged.
- **G1 core test**: a test in `core::task` asserts that `list` includes `intents_detail` with the same rows as `detail` for the same task. An intent whose state can't be read shows `"status": "unreadable"`, as in `detail`.
- **CLI parity**: `dtech-aidlc task list --json` output contains `intents_detail` for a task with intents (checked by a test or a recorded run).
- **AC-P3-02**: one Board refresh makes exactly one `GET /api/tasks` request and no `GET /api/tasks/{id}` request. Checked by test or a network-tab capture in the PR. `grep` shows `TaskCard` no longer fetches `/api/tasks/{id}`.
- **AC-P3-03 (awaiting)**: an intent whose runner is `awaiting_approval` appears in Needs you. Its Review link's href is `/board/intent/{id}#token=<t>&decision`. Opening that link in a fresh tab loads without a 401 and scrolls to the decision card.
- **AC-P3-03 (blocked)**: an intent whose runner is `blocked` appears in Needs you with a Retry button. Clicking it sends `POST /api/intents/{id}/retry`.
- **AC-P3-03 (ready to close)**: a task with `suggest_done: true` appears in Needs you with Mark Done, which sends `POST /api/tasks/{id}/done`.
- **Strip order and cap**: a unit test of the Needs-you derivation shows items ordered awaiting_approval, then blocked, then ready to close. With more than 3 items, only 3 cards show, followed by "+n more" where n = total - 3.
- **AC-P3-04**: the sidebar count equals the number of Needs-you items, with the same derivation function. Checked on Board, Task, Intent, Monitor, Extensions and Settings. With 0 items, no count shows (or "0"; Design picks one, and the test asserts it).
- **AC-P3-05**: a hub with no repos shows the warning callout and the link to Settings → Repos, as in the design's "Empty hub" state. Empty columns show "No tasks. Create the first task" / "Nothing running" / "—".
- **Shortcut `N`**: pressing `N` with nothing focused opens the New task modal. Pressing `N` while an input or textarea has focus types "n". While another dialog is open (`modal_open()` is true), it does nothing. The `?` dialog lists `N` for the Board.
- **New task modal**: Title is required (max 200), with "Title is required." on an empty submit and no request sent. Description is a plain `<textarea>`. Repo hints show "No repos yet — add one in Settings → Repos." when the hub has none.
- **Visual check**: the PR has dark and light screenshots of the Board default, empty hub, and New task modal (default and validation), each next to the matching `pages/board.html` state.
- **CSP unchanged**: `CSP` (`crates/web/src/monitor/http.rs`) and `page_csp` (`crates/web/src/monitor/server.rs`) are unchanged in the diff, and the existing CSP tests pass unchanged. `grep` finds no new `style=` string set from Rust.
- **Gate**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` all pass.

## Out of scope
- **P5:** the Monitor layout. **P6:** the Vim/CodeMirror Markdown editor. The New task description stays a plain textarea; `:wq` and Vim states in `board.html` wait for P6.
- Deploy and Maintain work for this phase beyond the normal stages. No changes to the Intent page beyond what P4 shipped.
- Any server behaviour change other than adding `intents_detail` to `core::task::list` (and so `GET /api/tasks` and `task list --json`). No new routes, no server-side inbox endpoint and no CLI `inbox` command (D2).
- Drag-and-drop on the Board (plan non-goal). Responsive layouts below 1024 px.
- Changes to workflow rules, gate semantics (BRD 07), the runner, or the CSP.
- Open questions 1-4 under Problem are for Design to answer.

# Spec: v4 UI P4: Intent page

Source: [intent.md](intent.md) (plan [v4-ui-redesign P4](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), design [pages/intent.html](../../../docs/design/pages/intent.html) "Regions & behaviour" and "States & variants"). Parent: `v4-ui-p2-stage-rail-stepper-and-status-b` (`Stepper`, `Badge`, `rail_state`, `badge_class` are reused as they are). Scope: the `/board/intent/:id` page, its CSS and two shortcut keys. No core, API, CLI, CSP or BRD 07 change.

### Decisions on the open questions

| # | Question | Decision |
|---|---|---|
| Q1 | Rendered Markdown under `trusted-types 'none'` | **Keep the raw text.** The artifact body stays a text node in a `<pre class="whitespace-pre-wrap">`, which Leptos escapes, so nothing reaches `innerHTML`. No Markdown crate is added. The header gets **Copy** (the existing `client::copy_text`). **Raw** is dropped because the view is already raw. This differs from the design's rendered view and is listed under Risks for the repo owner to accept at the gate. If rendered Markdown is wanted later, the CSP-safe route is a Rust parser (for example `pulldown-cmark`) that builds Leptos nodes. That is a separate intent. |
| Q2 | Where per-stage revisions and notes go | **Revision**: in the Stepper tile status line, `<status> · <policy> · rev <short>`, as the design's `rev 1c0e`, and again as a `rev` chip in the artifact tab header. **Note**: shown as muted text in the artifact tab header of that stage, and as the `title` of that stage's step tile, so a stage with a note but no artifact still shows it. The Audit is unchanged as a source: it already carries each decision's reason. |
| Q3 | Runner model line | The rail shows **only the run's current stage**: a `Model` row in the Runner key/value list (`runner.ai[<runner stage>].model`, with `profile · model_source` as its `title`), and `AI profile <profile> · <model>` in the page header. The per-stage history (`AiLines`) is **deleted**. The Telemetry tab's Events table already has a Model column for every session, so the history is not lost. |
| Q4 | Revision for the Approve label | **Yes.** It comes from the current stage row's `revision`, as `GatePanel` does today. The server compares the gate against this same value. The label is `Approve <short(revision)>`. With no revision, the button reads `Approve`, both buttons are disabled and the text "No reported revision yet." stays, as today. |

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| R1 | **Layout.** `IntentView` renders, in order: a header (id, a `Badge` with the runner state or, with no runner, the current stage status, an `h1` title, and a meta line: `Task <link>` · `Repos` chips, or `Repo hints` chips while `repos` is empty · `AI profile <p> · <model>` when the runner has `ai` for its stage), then the `Stepper`, then the `extension_error` callout, then the view. The Stages view is a two-column grid (`minmax(0,1fr) 340px`). The main column holds the decision card (R2-R6), then the artifact tabs (R7). The rail holds Runner (R9), Affected repos (R10) and Audit (R11). The Stages/Telemetry toggle in the `PageBar` gets the `.seg` class. Telemetry keeps its content (Usage tiles and the Events table). | Outcome 1. Problem (single column) |
| R2 | **Decision card visibility.** A pure `format::decision_row(intent: &Value) -> Option<Value>` returns the current stage row when the runner state is not `running`, the row's `status` is `ready` and its `policy` is `human`. Otherwise it returns `None`. This is the rule `needs_human` uses today (`board.rs:636`), moved and unchanged. `StagesTab` renders `GatePanel` only for `Some`. | Outcome 3. AC-P4-01 |
| R3 | **Decision card content.** `GatePanel` is a `<section id="decision" class="card approve">` with: a header `"<Stage> gate is waiting for you"` and a `rev <short>` chip; the text "Gate policy human. Your decision is bound to revision `<short>` of `<artifact file>`. If the artifact changes before you submit, the decision is refused and you are asked to reload."; a Reason `<textarea id="gate-reason">` (P6 replaces it with the editor); a footer with the hint `A approve · R reject (outside the editor)` in `.kbd`, a `Reject` button (`btn-danger`) and an `Approve <short>` button (`btn-primary`). After mount, if the location hash is `#decision`, the card scrolls into view (`client::reveal("decision")`). | Outcome 3, 4. Q4 |
| R4 | **One request builder.** A pure `format::gate_body(stage, decision: Decision, revision: Option<&str>, reason: &str) -> Result<Value, &'static str>` returns the body `{stage, decision, revision, reason}`. `reason` is trimmed, and is `null` when empty. A `Reject` with a trimmed-empty reason returns `Err(REASON_REQUIRED)`, where `REASON_REQUIRED = "A reason is required to reject."`. `GatePanel` has one `decide(Decision)` closure. Both buttons and the `A` key call it, and it calls `gate_body`. On `Err` it shows the message under the editor (`role="alert"`, `err`) and sends nothing. `Decision` is a two-variant enum (`Approve`, `Reject`) with `as_str()`. | Outcome 3. AC-P4-02, AC-P4-04 |
| R5 | **Stale revision.** A `409` with `error: "stale_revision"` sets a `stale` signal in `GatePanel`. While it is set, Approve and Reject are disabled, `decide` returns at once, and a `callout err` (`role="alert"`) shows "The artifact changed since this page loaded. Your decision was not recorded." with a `Reload to review` button that bumps the page's `reload` signal (which refetches the intent and remounts the card with the new revision). Other errors keep today's text message. | Outcome 3. AC-P4-03 |
| R6 | **Shortcuts `A` / `R`.** `palette::Shortcut` gains `Approve` and `FocusReason`. `palette::shortcut()` returns them for `a`/`A` and `r`/`R` with no Ctrl, Meta or Alt, only when the target is not editable and no overlay is open (the rules it already applies to `?`). `global_keys` ignores the two (no `preventDefault`). While `GatePanel` is mounted (hydrate only), it adds one `window_event_listener(keydown)` and removes it in `on_cleanup`. The listener uses the same `shortcut()` and the shared `palette::in_editable(ev)` (moved out of `global_keys`), and ignores `ev.repeat()`. `Approve` → `preventDefault`, `decide(Approve)`. `FocusReason` → `preventDefault`, `client::focus("gate-reason")`; it never rejects. `palette::SHORTCUTS` gains `("A", "Approve the open gate (intent page)")` and `("R", "Go to the reject reason (intent page)")`. | Outcome 3. AC-P4-02. Plan cross-cutting rules |
| R7 | **Artifact tabs.** A pure `format::artifact_tabs(rows: &[Value], current: &str) -> (Vec<Value>, usize)` returns, in row (stage) order, the rows whose `artifact` is a non-empty string other than `-`. It also returns the index of the `current` stage, or of the last tab when the current stage has none (0 when there are none). A new `ArtifactTabs { id, rows, current }` component renders a WAI-ARIA tablist (the Settings pattern: `.subtab` buttons, `next_tab` for arrows/Home/End, `client::focus`). Each tab is labelled with the artifact's file name (`spec.md`). The panel loads `GET /api/intents/{id}/artifacts/{stage}` for the selected tab. Its header row shows the path (mono), a `rev <short>` chip, the stage's `ExtBadges` chips, the row note (muted) and a `Copy` button (`copy_text` of the artifact text). The body is the raw text (Q1). With no tabs, it shows "No artifacts yet.". | Outcome 1, 2. AC-P4-05. Q1, Q2 |
| R8 | **Stage cards retired.** The per-stage `.card` loop, the "View artifact" buttons, the `<pre>` viewer under the cards and the `Policy:`/`Revision:` labels leave `StagesTab`. Their content moves as follows. Status and policy: Stepper (already). Revision: Stepper line and tab chip (Q2). Note: tab header and step `title` (Q2). Artifact: tabs (R7). `ExtBadges`: tab header, with the modal unchanged. `Stepper` (`mod.rs`) adds ` · rev <short>` to the line when the row has a revision, and `title=<note>` on the `<li>` when the note is non-empty. `ExtBadges` buttons get the `chip` class; the brief modal, its `GET /api/intents/{id}/extensions/{stage}` and the `ext_stale` note are unchanged. | Outcome 2. Problem bullets 1-3 |
| R9 | **Runner (rail).** `RunnerPanel` keeps its states and actions and changes its markup. Header: "Runner" plus `Badge`. Body: a `<dl>` key/value grid with Stage, PID, Elapsed, Retries and Model (Q3); the reason, or for a `dtech-aidlc back …` reason, the command in `<code>` with a `Copy` button; the log tail in a bordered mono box (`max-h-[150px] overflow-auto`). Not run: the note plus `Run` (hidden for `done`/`closed`, as today). Blocked: `Retry`. `AiLines` is deleted. | Outcome 1. Problem "Runner". Q3 |
| R10 | **Affected repos (rail).** A compact table with the columns `#` (deploy order), `Repo` (bold name, with a muted second line `<why> · <branch>`), `PR` (`pr_cell`, unchanged) and `CI` (`Badge`, or `—` when null). The empty state stays "Affected repos: chosen at Design". `pr_error` stays "unavailable" with the reason as `title`. `format::badge_class` maps `pass` to `badge ok` and `fail` to `badge err` (the `pr_status::Ci` strings). | Outcome 1. Design states |
| R11 | **Audit (rail).** A new `Audit { history }` component renders a `.tl` timeline, newest first. Each entry is a `<div data-stage=<stage> data-action=<action>>` with: the action in bold, the stage, then muted `via · by` (`via_label`); a muted quoted reason or note line when present; a subtle mono line `local(at) · short(revision)`. The dot colour comes from CSS on those data attributes: the stage hue, or `--color-err` for `reject`. "No decisions yet." when empty. Policy is not shown, because history entries do not record it (no API change). | Outcome 1. Problem "Audit" |
| R12 | **CSS and CSP.** `crates/web/style/tailwind.css` (`@layer components`) adds `.tl`, `.tl > div`, `.tl > div::before` (from `pages/intent.html:298-301`, with tokens renamed to `--color-*`), six `.tl > [data-stage="<stage>"] { --c: var(--color-st-<stage>) }` rules, `.tl > [data-action="reject"] { --c: var(--color-err) }` (last), and `.approve` (`pages/intent.html:302`). Everything else uses existing classes and Tailwind utilities. Rust sets no `style` attribute. `CSP` (`http.rs:17`) and `page_csp` (`server.rs:53`) are unchanged. | Outcome 5. Plan cross-cutting rules |
| R13 | **Gate and visual check.** `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` pass. The PR has dark and light screenshots of each state listed in AC14. | Signals of success |

## Design

### Files

| File | Change |
|---|---|
| `crates/web/src/app/format.rs` | Adds `decision_row` (R2), `artifact_tabs` (R7), `pub enum Decision { Approve, Reject }` with `as_str`, `pub const REASON_REQUIRED` and `gate_body` (R4). `badge_class` gets `pass` → `badge ok` and `fail` → `badge err` (R10). Unit tests in the existing `tests` module. |
| `crates/web/src/app/board.rs` | `IntentView`: new header markup (R1). `PageBar` title becomes the id. The Stages/Telemetry group gets `class="seg"`. `StagesTab`: two-column grid (R1). `needs_human` is replaced by `decision_row`. The columns loop, `show_artifact`, `artifact` signal, `viewer` and inline timeline are deleted (R8). New `ArtifactTabs` (R7) and `Audit` (R11) components. `ExtBadges`: `class="chip"` on its buttons. `RunnerPanel`: rail markup (R9). `AiLines` is deleted. `AffectedRepos`: compact table (R10). `GatePanel`: R3-R6. `STALE` is no longer imported. A new `#[cfg(all(test, feature = "ssr"))] mod tests` renders `GatePanel`, `Audit`, `AffectedRepos`, `RunnerPanel` and `ArtifactTabs` with `super::super::render`. |
| `crates/web/src/app/mod.rs` | `Stepper`: ` · rev <short>` on the line, `title` = note (R8). One test is updated or added for the revision and title. |
| `crates/web/src/app/palette.rs` | `Shortcut::{Approve, FocusReason}`, `shortcut()` arms, `#[cfg(feature = "hydrate")] pub fn in_editable(ev: &KeyboardEvent) -> bool` (moved from the `global_keys` closure), and `global_keys` returns early on the two new variants. Two `SHORTCUTS` rows. Tests for the new arms. |
| `crates/web/src/app/client.rs` | `pub fn reveal(id: &str)`: when the location hash is `#<id>`, scroll the element `id` into view (hydrate only; a no-op on the server, like `focus`). |
| `crates/web/style/tailwind.css` | `.tl` rules, the data-attribute hues and `.approve` (R12). |
| `crates/web/src/monitor/server.rs` (tests only) | `tailwind_classes_match_design` adds `.tl` and `.approve` to the selector list. CSP tests are not edited. |
| Not changed | `crates/web/src/monitor/http.rs`, `server.rs` CSP code, `crates/core`, `crates/cli`, `client::STALE` (still used by `ApiError`'s `Display`). |

### Interfaces

```rust
// format.rs
pub fn decision_row(intent: &Value) -> Option<Value>;
pub fn artifact_tabs(rows: &[Value], current: &str) -> (Vec<Value>, usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision { Approve, Reject }
pub const REASON_REQUIRED: &str = "A reason is required to reject.";
pub fn gate_body(stage: &str, decision: Decision, revision: Option<&str>, reason: &str)
    -> Result<Value, &'static str>;

// palette.rs
pub enum Shortcut { OpenPalette, OpenShortcuts, Close, Approve, FocusReason }

// client.rs
pub fn reveal(id: &str);

// board.rs (private components)
fn ArtifactTabs(id: String, rows: Vec<Value>, current: String) -> impl IntoView;
fn Audit(history: Vec<Value>) -> impl IntoView;
fn GatePanel(id: String, row: Value, reload: RwSignal<u32>) -> impl IntoView; // signature unchanged
```

### Notes

- Data: every field comes from the existing `/api/intents/{id}` (`stages[]`, `history[]`, `runner`, `repos`, `repo_hints`, `task`, `extension_error`) and the existing artifact and extension endpoints. No data change.
- The decision card is mounted only when `decision_row` is `Some`, so the `A`/`R` listener exists only then. Navigating away unmounts it and `on_cleanup` removes the listener. `WindowListenerHandle::remove` is `Send + Sync` in Leptos 0.8; if it is not, wrap it in `send_wrapper`, which is already in the Leptos tree.
- Data attributes (`data-stage`, `data-action`) carry the hue choice to CSS. No class is built with `format!` and no `style` string is set, so the Tailwind `@source` scan and the CSP are unaffected.
- Copy (artifact and `back` command) uses `client::copy_text`. The Clipboard feature is already in `web-sys`.
- `next_tab` and the tablist markup follow `settings.rs:48-86`. Tab ids are `art-tab-<stage>` and the panel id is `artifact-panel`.
- ponytail: the artifact is fetched again on each tab switch, with no cache. Add a per-stage cache only if switching feels slow.

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Reviewer["Reviewer or hub owner"]
    Review["Read the artifact of a stage"]
    Approve["Approve the human gate"]
    Reject["Reject with a reason"]
    Reload["Reload after a stale revision"]
    Runner["Run or retry the runner"]
    Brief["Open the resolved extension brief"]
    Usage["See telemetry"]
    Reviewer --> Review
    Reviewer --> Approve
    Reviewer --> Reject
    Reviewer --> Reload
    Reviewer --> Runner
    Reviewer --> Brief
    Reviewer --> Usage
    Approve -->|"button or key A"| GateApi["POST /api/intents/id/gate"]
    Reject -->|"key R focuses the reason, button sends"| GateApi
    Review --> ArtApi["GET /api/intents/id/artifacts/stage"]
    Brief --> ExtApi["GET /api/intents/id/extensions/stage"]
    Runner --> RunApi["POST /api/intents/id/run or retry"]
```

Page structure (components in `board.rs` and `mod.rs`):

```mermaid
flowchart TD
    IntentView["IntentView"] --> Header["header: id, Badge, title, meta line"]
    IntentView --> Stepper["Stepper (mod.rs): status, policy, rev, note title"]
    IntentView --> Toggle{"Stages or Telemetry"}
    Toggle -->|"Telemetry"| Telemetry["Telemetry: Usage and Events (unchanged)"]
    Toggle -->|"Stages"| StagesTab["StagesTab: two-column grid"]
    StagesTab --> MainCol["main column"]
    StagesTab --> RailCol["rail column"]
    MainCol -->|"decision_row is Some"| GatePanel["GatePanel (id decision)"]
    MainCol --> ArtifactTabs["ArtifactTabs"]
    ArtifactTabs --> ExtBadges["ExtBadges chips and brief Modal"]
    RailCol --> RunnerPanel["RunnerPanel"]
    RailCol --> AffectedRepos["AffectedRepos"]
    RailCol --> Audit["Audit (.tl)"]
```

Approve with the `A` key, including the stale revision path:

```mermaid
sequenceDiagram
    actor Reviewer
    participant Window as "window keydown"
    participant Palette as "palette::shortcut"
    participant GatePanel
    participant Format as "format::gate_body"
    participant Api as "http.rs gate handler"
    participant IntentView
    Reviewer->>Window: press A, focus not in an input
    Window->>Palette: KeyPress, in_editable false, no overlay
    Palette-->>Window: Shortcut Approve
    Window->>GatePanel: decide(Approve)
    GatePanel->>Format: stage, Approve, row revision, reason
    Format-->>GatePanel: Ok body with stage, decision, revision, reason
    GatePanel->>Api: POST /api/intents/id/gate with body
    alt 200
        Api-->>GatePanel: approved
        GatePanel->>IntentView: reload + 1
        IntentView->>Api: GET /api/intents/id
    else 409 stale_revision
        Api-->>GatePanel: error stale_revision
        GatePanel->>GatePanel: stale = true, disable both buttons, show callout
        Reviewer->>GatePanel: click Reload to review
        GatePanel->>IntentView: reload + 1, card remounts with the new revision
    end
```

Reject without a reason, and `R`:

```mermaid
sequenceDiagram
    actor Reviewer
    participant Palette as "palette::shortcut"
    participant GatePanel
    participant Format as "format::gate_body"
    Reviewer->>Palette: press R, focus not in an input
    Palette-->>GatePanel: Shortcut FocusReason
    GatePanel->>GatePanel: client::focus gate-reason, nothing sent
    Reviewer->>GatePanel: click Reject with an empty reason
    GatePanel->>Format: stage, Reject, revision, empty reason
    Format-->>GatePanel: Err REASON_REQUIRED
    GatePanel->>GatePanel: show A reason is required to reject, nothing sent
```

Artifact tabs and the extension brief:

```mermaid
sequenceDiagram
    actor Reviewer
    participant IntentView
    participant Format as "format::artifact_tabs"
    participant ArtifactTabs
    participant Api as "http.rs"
    IntentView->>Api: GET /api/intents/id
    Api-->>IntentView: stages, history, runner, repos
    IntentView->>Format: stage rows, current stage
    Format-->>ArtifactTabs: rows with an artifact, selected index
    ArtifactTabs->>Api: GET /api/intents/id/artifacts/selected stage
    Api-->>ArtifactTabs: stage, path, revision, text
    ArtifactTabs->>ArtifactTabs: header with path, rev chip, ExtBadges, note, Copy, raw text body
    Reviewer->>ArtifactTabs: click an ext chip
    ArtifactTabs->>Api: GET /api/intents/id/extensions/stage
    Api-->>ArtifactTabs: resolved brief in the Modal
```

Decision card states:

```mermaid
flowchart LR
    Hidden["hidden: decision_row is None"]
    Ready["ready: buttons enabled"]
    NoRev["no revision: buttons disabled"]
    NeedsReason["reason required message"]
    Sending["request sent"]
    Stale["stale: buttons disabled, reload callout"]
    Failed["other error text"]
    Hidden -->|"stage ready, policy human, runner not running"| Ready
    Hidden -->|"same, row has no revision"| NoRev
    Ready -->|"Reject with empty reason"| NeedsReason
    NeedsReason -->|"type a reason"| Ready
    Ready -->|"Approve, key A, or Reject with reason"| Sending
    Sending -->|"200: reload"| Hidden
    Sending -->|"409 stale_revision"| Stale
    Sending -->|"other error"| Failed
    Failed -->|"try again"| Sending
    Stale -->|"Reload to review"| Ready
```

## Acceptance criteria

- **AC1 (R2, AC-P4-01)**: `cargo test -p dtech-aidlc-web --lib format::tests::decision_row` passes, with tests named `decision_row_<condition>_<expected>`. Given an intent with runner `awaiting_approval` and a current row `{status: ready, policy: human}`, `decision_row` returns that row. Given the same row with policy `delegated`, or status `pending`, or runner `running`, it returns `None`.
- **AC2 (R4, AC-P4-02)**: Given stage `deploy`, `Approve`, revision `fnv1a64:abc`, reason `"  ok  "`, when `gate_body` runs, then it returns `{"stage":"deploy","decision":"approve","revision":"fnv1a64:abc","reason":"ok"}`. With an empty reason, `reason` is `null`. A unit test asserts both.
- **AC3 (R6, AC-P4-02)**: `palette` unit tests: `shortcut("a")` and `shortcut("A")`, not editable and no overlay, give `Approve`. `shortcut("r")` gives `FocusReason`. `a` with `in_editable = true` gives `None`. `a` with Ctrl, Meta or Alt gives `None`. `a` with an overlay open gives `None`.
- **AC4 (R4, R6, AC-P4-02)**: Given a running app on an intent with a ready human gate, when the reviewer presses `A` with nothing focused, then the network panel shows one `POST /api/intents/{id}/gate` whose body is byte-identical to the one sent by clicking `Approve <short>` on the same state. When the reviewer types in the reason field, `a` appears in the field and no request is sent. When the reviewer presses `R` with nothing focused, the reason field gets focus and no request is sent. Code review confirms that the button and the key both call the single `decide` closure.
- **AC5 (R5, AC-P4-03)**: Given the decision card is shown and the artifact changes on disk (its revision changes), when the reviewer clicks Approve (or presses `A`), then the `409 stale_revision` response leaves both Approve and Reject `disabled`. The callout "The artifact changed since this page loaded. Your decision was not recorded." is shown with a `Reload to review` button. Clicking it reloads the intent, and the card shows the new revision on its Approve label. Evidence: browser screenshots. The existing `http.rs` stale tests pass unchanged.
- **AC6 (R4, AC-P4-04)**: Unit test: `gate_body(_, Reject, _, "   ")` returns `Err(REASON_REQUIRED)`. Browser: Reject with an empty reason shows "A reason is required to reject." and the network panel shows no request.
- **AC7 (R7, AC-P4-05)**: Unit tests for `artifact_tabs`. Given rows where plan, design and build have an artifact and test is `-`, with current `build`, the result is the plan, design and build rows and index 2. With current `test` (no artifact), the index is 2 (the last). With no artifacts, the result is empty and index 0. SSR test: `ArtifactTabs` renders exactly those tabs as `role="tab"`, labelled with file names, and only the selected one has `aria-selected="true"`.
- **AC8 (R3, Q4)**: SSR test: `GatePanel` with row `{stage: deploy, revision: "fnv1a64:a1b2c3d4e5f6", status: ready, policy: human}` renders `id="decision"`, a button with the text `Approve a1b2c3d4e5`, a `Reject` button, `id="gate-reason"` and the `A`/`R` hint. With no revision, both buttons are `disabled` and the HTML has "No reported revision yet.". Browser: loading `/board/intent/{id}#decision` scrolls the card into view.
- **AC9 (R8)**: `grep -n '"View artifact"\|Revision: \|Policy: ' crates/web/src/app/board.rs` prints nothing. `grep -n 'fn AiLines' crates/web/src/app/board.rs` prints nothing. SSR test: `Stepper` with a row `{revision: "fnv1a64:1c0e…", note: "rejected: fix X"}` renders ` · rev 1c0e` in that step's line and `title="rejected: fix X"` on its `<li>`. Browser: clicking an `ext: hub · …` chip in the artifact header opens the "<stage> · resolved brief" modal.
- **AC10 (R9)**: SSR tests on `RunnerPanel`. Null runner at stage `design`: renders the not-run note and a `Run` button. Runner `{state: blocked, reason: "… dtech-aidlc back I-44 build …"}`: renders `Retry`, the command in `<code>` and a `Copy` button. Runner with `ai.deploy.model = "claude-opus-5-5"` and stage `deploy`: renders a `<dt>Model</dt>` whose `<dd>` is `claude-opus-5-5`.
- **AC11 (R10)**: SSR tests on `AffectedRepos`. An empty list renders "Affected repos: chosen at Design". A repo with `pr_error: "gh: x"` renders "unavailable" with `title="gh: x"`. Unit test: `badge_class("pass") == "badge ok"` and `badge_class("fail") == "badge err"`.
- **AC12 (R11)**: SSR test on `Audit`. Given history `[approve design, reject build]` (oldest first), the first rendered entry is the reject, with `data-stage="build" data-action="reject"` and its reason. An empty history renders "No decisions yet.".
- **AC13 (R12)**: `cargo test -p dtech-aidlc-web tailwind_classes_match_design` passes with `.tl` and `.approve` added. `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs` shows no change to `CSP`, `page_csp` or any CSP test assertion. `git diff main -- crates/web/src/app | grep -n 'style='` prints nothing.
- **AC14 (R1, R13)**: The PR has dark and light screenshots of: default state (decision card shown), decision stale, decision reject-needs-reason, runner blocked, runner not run, and the Telemetry tab (Usage tiles plus Events table). Each sits next to the matching `pages/intent.html` state and shows the two-column layout with the Stepper header.
- **AC15 (R6)**: `?` with nothing focused opens the shortcuts dialog, and the dialog lists rows for `A` and `R`. SSR or unit check: `palette::SHORTCUTS` contains both keys.
- **AC16 (R13)**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` each exit 0.

## Risks

- **Critical: one-key approval.** `A` records a human gate decision (BRD 07) with a single keystroke. Mitigations: the listener exists only while the decision card is mounted; it never fires in an input, textarea, select or contenteditable, with Ctrl/Meta/Alt, on key repeat, or while the palette or shortcuts dialog is open; the request is bound to the revision shown, so a changed artifact is refused (409); and the server still applies the same gate checks (policy human, stage ready). The repo owner must accept this at the design gate. A listener left behind after navigation would be a defect (AC4 checks on a live page, and code review checks `on_cleanup`).
- **Critical: design deviation (Q1).** Artifacts show raw text, not rendered Markdown, and the Raw toggle is dropped. This keeps the CSP frozen and adds no dependency, but the screenshots will differ from `pages/intent.html` in the artifact body. The repo owner must accept it or ask for a follow-up intent.
- **Security.** Artifact text, notes and reasons are rendered as escaped text nodes. There is no `innerHTML`, no new script and no `style` attribute, so the CSP and trusted-types policy stay as they are. Copy writes only text the page already shows.
- **Data.** None. Same endpoints, same gate body shape (`stage`, `decision`, `revision`, `reason`), no core change. Gate semantics are unchanged: `decision_row` is today's `needs_human` rule.
- **Compatibility.** Removed: the stage cards, "View artifact", `AiLines` and the per-stage AI lines. The per-stage model history now lives only in Telemetry Events. Affected repos drops `Branch` as its own column and shows it in the repo cell's second line. The Stepper line gets longer (` · rev <10 chars>`). If it wraps badly in the 6-column stepper, Build may truncate it with the existing `truncate` utility and keep the full value in `title`. P3 relies on `id="decision"`.
- **Regulated items**: none.

## Skills applied

- rust-engineering: Leptos components stay small and named for what they show; pure helpers sit outside components; the clippy, test and `cargo leptos build` gate.
- clean-code: one `decide` path for button and key; a `Decision` enum instead of string flags; dead code (`AiLines`, the card loop, the viewer) deleted, not kept.
- clean-architecture: web-only change; the gate rules stay in `core` and the server, and the UI only mirrors the visibility rule through one pure function.
- clean-test: behaviour tests on pure functions (`decision_row`, `artifact_tabs`, `gate_body`, `shortcut`), SSR render tests for components, and browser evidence for the fetch-dependent states (stale, keyboard).

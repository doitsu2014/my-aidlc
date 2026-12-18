# Plan: v4 UI P4: Intent page

From: intent.md, spec.md (revision fnv1a64:2d5c0feaf7427993:28159, approved at the design gate). Base: branch `doitsu2014/fix-intent-board-design` at 60c30ce (P2 committed: `Stepper`, `Badge`, `StageRail` in `mod.rs`; `rail_state`, `badge_class` in `format.rs`). Skills applied: rust-engineering, clean-code, clean-architecture, clean-test (project extension `.dtech-aidlc/agents/dtech-aidlc-builder.md`).

Scope is the web crate only (`crates/web`, presentation layer). No change to `crates/core`, `crates/cli`, the API, `http.rs`, the CSP code in `server.rs`, or BRD 07 gate rules. Every commit message starts `v4-ui-p4-intent-page step <n>: <intent>` and ends with the attribution line.

## Steps

Steps 1-5 touch separate files and can run in parallel (separate worktrees). Steps 6-9 all edit `crates/web/src/app/board.rs` and run in order after steps 1-3. Step 10 runs last. A single builder runs them 1 → 10.

**Revision (Go back from Deploy, 2026-12-18).** Steps 1-10 are done and committed. The user sent the intent back with: "A and R must not fire while any dialog is open (extension brief modal); add a test." Only step 11 is new work. It runs alone, after step 10, on the current branch head. The other review findings (in-flight guard, hint on a disabled card, WCAG 2.1.4, `decision_row` with a blocked runner, the Windows link failure) are out of scope for this revision.

**1. Pure helpers in `format.rs` (test-first).** Layer: web, pure presentation helpers (no Leptos, no I/O).
- `pub fn decision_row(intent: &Value) -> Option<Value>`: the row of `intent["stages"]` whose `stage` equals `intent["stage"]`, cloned, when `intent["runner"]["state"] != "running"`, the row's `status == "ready"` and `policy == "human"`. Otherwise `None`. Same rule as `needs_human` at `board.rs:635-639`.
- `pub fn artifact_tabs(rows: &[Value], current: &str) -> (Vec<Value>, usize)`: rows (in given order) whose `artifact` is a string, not empty and not `-`; index = position of the row whose `stage == current` among them, else `len - 1`, else 0.
- `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Decision { Approve, Reject }` with `pub fn as_str(self) -> &'static str` (`"approve"`, `"reject"`).
- `pub const REASON_REQUIRED: &str = "A reason is required to reject.";`
- `pub fn gate_body(stage: &str, decision: Decision, revision: Option<&str>, reason: &str) -> Result<Value, &'static str>`: trims `reason`; `Reject` with an empty trimmed reason → `Err(REASON_REQUIRED)`; else `Ok(json!({"stage", "decision": decision.as_str(), "revision", "reason": <trimmed or null>}))`.
- `badge_class`: add `"pass"` to the `badge ok` arm and `"fail"` to the `badge err` arm; update its doc comment.
- Tests in the existing `format::tests` module (see Proof).

**2. Shortcuts `A` / `R` in `palette.rs` (test-first).** Layer: web, keyboard decisions (pure) plus hydrate-only DOM glue.
- `Shortcut` gains `Approve` and `FocusReason`.
- `shortcut()`: after the existing overlay and `in_editable` early returns, add `"a" | "A" if !(k.ctrl || k.meta || k.alt) => Some(Shortcut::Approve)` and `"r" | "R"` likewise → `Some(Shortcut::FocusReason)`.
- Move the `in_editable` closure out of `global_keys` into `#[cfg(feature = "hydrate")] pub fn in_editable(ev: &leptos::ev::KeyboardEvent) -> bool` (same body); `global_keys` calls it.
- `global_keys`: the two new variants return without `preventDefault` (match arm `Shortcut::Approve | Shortcut::FocusReason => return`, with `ev.prevent_default()` moved after the match so it runs only for the three existing actions).
- `SHORTCUTS` gains `("A", "Approve the open gate (intent page)")` and `("R", "Go to the reject reason (intent page)")`.
- Update the module doc line to mention `A`/`R`.

**3. `client::reveal` in `client.rs`.** Layer: web, browser adapter.
- `pub fn reveal(id: &str)`: hydrate only. When the `&`-separated parts of `location.hash` (leading `#` trimmed) include `id`, call `scroll_into_view()` on `browser::element(id)`. On the server it is a no-op (`let _ = id;`, as `focus` does).
- Interpretation, for acceptance at this gate: the token lives in the same fragment (`#token=…`, read once by `provide_session`), so a fresh load of `/board/intent/{id}#decision` has no token and gets 401. Matching `#decision` **or** `#token=<t>&decision` keeps the spec's `#decision` case and makes the deep link work on a fresh load (`token_from_hash` already splits on `&`). It mirrors `SettingsView`'s `location_hash().contains("hub-repos")`.
- No `Cargo.toml` change: `Element::scroll_into_view` needs only the `Element` web-sys feature, which Leptos already enables (`HtmlElement` is in use).

**4. CSS `.tl` and `.approve` (test-first).** Layer: web, style.
- `crates/web/src/monitor/server.rs` test `tailwind_classes_match_design`: add `".tl"` and `".approve"` to the selector list (run it, see it fail).
- `crates/web/style/tailwind.css`, `@layer components`, after the stepper rules, with a one-line comment that the hue comes from data attributes, never from Rust:
  - `.tl`, `.tl::before`, `.tl > div`, `.tl > div::before` from `docs/design/pages/intent.html:298-301`, tokens renamed (`--border` → `--color-border`, `--ok` → `--color-ok`, `--surface` → `--color-surface`).
  - `.tl > [data-stage="plan"] { --c: var(--color-st-plan); }` … one per stage (six rules), then `.tl > [data-action="reject"] { --c: var(--color-err); }` last (same specificity, so it wins).
  - `.approve` from `intent.html:302` with `--warn` → `--color-warn`.
- No other new class; everything else is Tailwind utilities or existing components (`.card`, `.card-hd`, `.card-ft`, `.chip`, `.kbd`, `.seg`, `.callout`, `.subtab`, `.badge`).

**5. `Stepper` revision and note in `mod.rs` (test-first).** Layer: web, shared component.
- The step line becomes `<status>[ · <policy>][ · rev <short(revision)>]` (rev only when the row's `revision` is a non-empty string).
- `<li title=…>`: the row's `note` when it is a non-empty string, else no attribute (`Option<String>`).
- If the line wraps badly at the visual check, add `truncate` to the `.s` div and the full line as its `title` (allowed by spec Risks); record it here if done.
- New test in `app::tests` (see Proof).

**6. `StagesTab`: grid, artifact tabs, audit (board.rs).** Layer: web, intent page components. Depends on 1 and 4.
- `StagesTab` becomes `<div class="grid grid-cols-[minmax(0,1fr)_340px] gap-4 items-start">` with a main column (`flex flex-col gap-4 min-w-0`): the decision card slot (`format::decision_row(&s).map(|row| <GatePanel …/>)`), then `<ArtifactTabs id rows current=s["stage"]/>`; and a rail column (`flex flex-col gap-4 min-w-0`): `RunnerPanel`, `AffectedRepos`, `<Audit history=rows_of(&s["history"])/>`.
- Delete: `needs_human`, the `artifact` signal, `show_artifact`, the `columns` loop (stage cards, "View artifact", `Policy:`/`Revision:` labels, the note span), the inline `timeline`, `viewer`. The `extension_error` callout moves to `IntentView` in step 9 (keep it in `StagesTab` until then so nothing is lost between commits).
- New `#[component] fn ArtifactTabs(id: String, rows: Vec<Value>, current: String)`: `let (tabs, initial) = artifact_tabs(&rows, &current)`; empty → `<p class="m-0 label">"No artifacts yet."</p>` inside a `card p-4`. Otherwise a `card p-4` with a `role="tablist" aria-label="Artifacts"` row of `<button role="tab" class="subtab" id="art-tab-<stage>" aria-controls="artifact-panel" aria-selected tabindex>` labelled with the file name (last `/` segment of `row["artifact"]`), arrows/Home/End via `next_tab` + `client::focus` as `settings.rs:48-66`; then `<section role="tabpanel" id="artifact-panel" aria-labelledby=…>`. Panel header (from the selected row, so it renders before the fetch): path in `font-mono`, `<span class="chip">rev <short></span>`, `<ExtBadges id r=row/>`, the note in `text-muted` when non-empty, a `Copy` button (`btn btn-ghost`) that calls `copy_text` on the loaded text. Body: a `LocalResource` keyed on the selected stage that GETs `/api/intents/{id}/artifacts/{stage}`, rendered in `<Suspense>` as `or_error(r, |a| <pre class="m-0 overflow-auto max-h-[70vh] text-sm whitespace-pre-wrap">{text}</pre>)` (`"(no artifact yet)"` when `text` is null). The loaded text is kept in a `RwSignal<String>` for Copy.
- New `#[component] fn Audit(history: Vec<Value>)`: `Card title="Audit"`; empty → "No decisions yet."; else `<div class="tl">` with entries newest first, each `<div data-stage=stage data-action=action>`: `<b>{action}</b>" "{stage}" · "<span class="text-muted">{via_label(via)} · {by}</span>`, then `<div class="text-xs text-muted">"\"{reason or note}\""</div>` when present, then `<div class="text-xs text-subtle font-mono">{local(at)} · {short(revision)}</div>`.
- `ExtBadges`: its buttons get `class="chip"`. The modal, its fetch and the `ext_stale` note are unchanged.
- Imports: drop what is unused (`STALE` stays until step 7, `STAGES` until step 8); clippy is the check.

**7. `GatePanel`: decision card, one `decide`, stale, `A`/`R` (board.rs, test-first for the SSR part).** Riskiest step. Depends on 1, 2, 3.
- Markup: `<section id="decision" class="card approve p-0 flex flex-col min-w-0">`; `card-hd`: `<h2 class="card-title m-0">"{Stage} gate is waiting for you"</h2>` (stage capitalised), `<span class="flex-1"></span>`, `<span class="chip" title=revision>rev <short></span>`; body `p-4 flex flex-col gap-3`: the text "Gate policy human. Your decision is bound to revision `<short>` of `<file name of row.artifact>`. If the artifact changes before you submit, the decision is refused and you are asked to reload." (short and file in `font-mono` spans), `"No reported revision yet."` when there is no revision, the `Field label="Reason"` with `<textarea id="gate-reason" rows="3" maxlength="2000" placeholder="Optional to approve, required to reject" bind:value=reason>`, the message line `<p class="m-0 text-sm err" role="alert">{msg}</p>`, and the stale callout (below); `card-ft`: `<span class="text-xs text-muted mr-auto self-center"><span class="kbd">"A"</span>" approve · "<span class="kbd">"R"</span>" reject (outside the editor)"</span>`, `<button class="btn btn-danger" disabled=…>"Reject"</button>`, `<button class="btn btn-primary" disabled=…>"Approve {short}"</button>` (`"Approve"` with no revision). `p-0` keeps `cards_keep_their_padding` green.
- State: `reason`, `msg`, `stale: RwSignal<bool>`; `ok = revision.is_some()`. Buttons `disabled=move || !ok || stale.get()`.
- One `decide` closure (`Clone`, captures stage, revision, path, session, signals): returns at once when `!ok || stale.get_untracked()` (the key mirrors the disabled buttons); `match gate_body(&stage, d, revision.as_deref(), &reason.get_untracked())`: `Err(m)` → `msg.set(m)`, send nothing; `Ok(body)` → `msg` cleared, `spawn` the POST to `/api/intents/{id}/gate`: `Ok` → `reload += 1`; `Err(ApiError::Status(409, b)) if b["error"] == "stale_revision"` → `stale.set(true)`; other `Err(e)` → `msg.set(e.to_string())`. Both buttons call `decide(Decision::…)`.
- Stale callout: `move || stale.get().then(|| <div role="alert" class="callout err">"The artifact changed since this page loaded. Your decision was not recorded."<button type="button" class="btn" on:click=reload += 1>"Reload to review"</button></div>)`. Reload refetches the intent, `IntentView` re-renders `StagesTab`, so `GatePanel` remounts with fresh signals and the new revision.
- Keys, `#[cfg(feature = "hydrate")]` only: `let overlays = use_context::<palette::OverlaySignal>();` then `let handle = window_event_listener(leptos::ev::keydown, move |ev| { … })` that returns on `ev.repeat()`, builds `palette::KeyPress`, calls `palette::shortcut(&press, palette::in_editable(&ev), overlays.and_then(|o| o.0.get_untracked()))`: `Approve` → `ev.prevent_default(); decide(Decision::Approve)`; `FocusReason` → `ev.prevent_default(); client::focus("gate-reason")`; anything else → nothing. `on_cleanup(move || handle.remove());` (`WindowListenerHandle` is `Send + Sync` in leptos_dom 0.8.8, checked).
- Deep link: `Effect::new(move |_| set_timeout(|| client::reveal("decision"), Duration::ZERO));` (after hydration and route render, as `SettingsView`).
- `STALE` leaves the `board.rs` import (still used by `ApiError`'s `Display` in `client.rs`).
- New `#[cfg(all(test, feature = "ssr"))] mod tests` at the end of `board.rs` with a `json!` fixture helper and the GatePanel tests (see Proof). Rendering uses `crate::app::render(Mode::Hub, || …)`.

**8. `RunnerPanel` and `AffectedRepos` rail markup (board.rs, test-first).** Depends on 1.
- `RunnerPanel`: a `section class="card p-4 flex flex-col gap-3 min-w-0"` with a header row (`<h2 class="card-title m-0">"Runner"</h2>`, spacer, `Badge`). Not run (null runner, stage not `done`/`closed`): `Badge state="not run"`, the existing note, `Run`. Runner present: `Badge state=run.state`; `<dl class="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">` with `dt`/`dd` pairs Stage, PID (`font-mono`), Elapsed, Retries, and Model when `run["ai"][run.stage]["model"]` is a string (`<dd class="font-mono" title="<profile> · <model_source>">`); reason: plain `<p>` for a non-`back` reason; for a `dtech-aidlc back` reason, `<code class="text-sm select-all">{reason}</code>` plus `<button class="btn btn-ghost">"Copy"</button>` calling `copy_text`; log tail in `<pre class="m-0 font-mono text-xs max-h-[150px] overflow-auto border border-border rounded-md p-2">`; `Retry` when blocked; the `role="alert"` message line. Actions unchanged.
- Delete `AiLines` and its use; drop `STAGES` from the imports if nothing else uses it.
- `AffectedRepos`: `Card title="Affected repos"`; empty → unchanged text; else `<table class="w-full border-collapse text-sm">` with headers `#`, `Repo`, `PR`, `CI`; rows: `<td class="text-subtle">{deploy_order}</td>`, `<td><b>{name}</b><div class="text-xs text-muted">{why} · {branch}</div></td>` (parts joined with ` · `, empty parts dropped), `<td>{pr_cell(r)}</td>`, `<td>` `Badge state=ci` or `"—"` when `ci` is null `</td>`. `pr_cell` unchanged.
- Tests (see Proof).

**9. `IntentView` header (board.rs).** Depends on 6-8.
- `PageBar title` = `Signal::derive(id)` (the id only). The Stages/Telemetry group gets `class="seg"` (keeps `role="group"`, `aria-pressed`).
- Body order: header, `Stepper` (unchanged call), the `extension_error` callout (moved from `StagesTab`), then the view (`StagesTab` or `Telemetry`, unchanged toggle).
- Header (a private `IntentHeader { s, state }` component): `<header class="flex flex-col gap-1">` with a row `<span class="font-mono text-xs font-medium text-subtle">{id}</span>` + `Badge` (`runner.state` when the runner is not null, else the current stage row's status); `<h2 class="m-0 text-[22px] font-[650] tracking-tight">{title}</h2>` (**user-requested change at plan acceptance**: the title is an `h2` styled as the design's `.h1` (22px, weight 650), so the page bar's `h1#page-title` stays the page's only `h1`; spec R1 said `h1`); a meta row `flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted`: `"Task "<NavLink>` when `task` is set; then `" · Repos "` + one `<span class="chip">` per `repos` name, or `" · Repo hints "` + chips of `repo_hints` while `repos` is empty (nothing when both are empty); then `" · AI profile "<b>{profile}</b>" · "<span class="font-mono">{model}</span>` when `runner.ai[runner.stage]` exists.
- A repo entry is a string or `{name}`: extract the existing closure in `repos_text` into `fn repo_name(r: &Value) -> String` and use it in both places (no duplicate rule).
- The old `info` row (`Repo hints: …`, `Repos: …` labels) is deleted.

**10. Gate and visual check.** No code change unless a check fails; a fix gets its own commit naming the step it fixes. Commands and screenshot procedure under Proof. Record any deviation here (this file), in the same commit as the deviating change.

**11. `A`/`R` are blocked while any modal dialog is open (palette.rs, board.rs; test-first).** Layer: web, keyboard decisions (pure) plus hydrate-only DOM glue. This is the fix for the Go back note.
- Root cause: `GatePanel`'s listener (`board.rs` ~1085-1089) passes `shortcut()` only the `OverlaySignal` value, and that signal knows only the palette and the shortcuts dialog. A page's own `Modal` (`mod.rs:209`, which renders `role="dialog" aria-modal="true"` inside a `<Show>`) is not tracked. So with the extension brief open (`board.rs:869`, opened from a chip button, so focus is not editable), `A` approves behind it and `R` moves focus out of it. The same is true for every other `Modal`: New task, Add intent, Expand wizard, AI profile.
- Fix: let `shortcut()` treat any open `aria-modal` dialog as an overlay. It already applies the rule "only Escape acts while an overlay is open", so `shortcut()` itself does not change.
  - `palette.rs`: `Overlay` gains a third variant, `Dialog`, with the doc line "A page's own `aria-modal` dialog (any `Modal`). Found in the DOM by `modal_open`; never stored in `OverlaySignal`." Nothing matches on `Overlay` exhaustively (it is only compared with `==`), so no other code changes.
  - `palette.rs`, next to `in_editable`: `#[cfg(feature = "hydrate")] pub fn modal_open() -> bool`. It returns whether `document.query_selector("[aria-modal=\"true\"]")` finds an element, written the same way as `lib.rs:13` (`web_sys::window().and_then(|w| w.document()).and_then(|d| d.query_selector(…).ok().flatten()).is_some()`). `Modal` and the palette mount their dialog only while open (`<Show>`), so a closed dialog is not in the DOM. The `web-sys` `Document` feature is already enabled, so `Cargo.toml` does not change.
  - `board.rs` `GatePanel` listener: the third argument becomes `overlays.and_then(|o| o.0.get_untracked()).or_else(|| modal_open().then_some(Overlay::Dialog))`, and the `palette` import adds `modal_open, Overlay`. With `Dialog`, `shortcut()` returns `Close` for Escape and `None` for everything else. The listener's `_ => {}` arm ignores `Close`, so it neither approves, moves focus nor calls `preventDefault`.
  - `global_keys` stays as it is. It already ignores `A`/`R`, and making it check `modal_open` would change `⌘K`/`?` over a modal, which the note does not ask for.
  - Module doc (palette.rs line 2): add that the card ignores `A`/`R` while any dialog is open.
- Test first, in `palette::tests`: `a_and_r_with_dialog_open_is_none`. With `Some(Overlay::Dialog)`, `plain("a")`, `plain("A")`, `plain("r")` and `plain("R")` all give `None`. With `None` (no dialog), the same `a` gives `Approve` and `r` gives `FocusReason`. Write it before the variant exists, run it, and see it fail to compile (no `Overlay::Dialog`). Then add the variant and see it pass.
- Commit: `v4-ui-p4-intent-page step 11: A/R ignore keys while any modal dialog is open`.

**Build record (pass 2).**
- Deviation, user-requested at plan acceptance: the header title is an `h2` (step 9). Spec R1 said `h1`.
- Deviation, fixed during step 10: in the 340 px rail the Affected repos table ran past the card (PR cut off, CI hidden), because the base `td` style is `whitespace-nowrap`. The Repo cell now has `whitespace-normal`, so the why and branch line wraps. This is a fix to step 8 in its own commit.
- Stepper line: it wraps to two lines (`approved · delegated · rev` / `410eb05d7e`). Every tile in the grid row has the same height, so it reads cleanly. `truncate` was not added.
- **Blocked (spec gap), resolved:** the proposed test-only fix below was accepted and committed in c5c7503. `monitor::http::tests::hub_js_strings` in `crates/web/src/monitor/http.rs` checks `board.rs` for the source markers `"Approval"` (the old card title) and `STALE` (the old import). The spec removes both: R3 replaces the "Approval" card, and the Files table says "`STALE` is no longer imported". The spec also lists `http.rs` as "Not changed". The test has failed since step 7, and it is the only failure in `cargo test --locked --workspace`. It was not edited, and the markers were not added back to `board.rs` just to pass it. Proposed fix, for human acceptance: in the `BOARD_RS` list of `hub_js_strings`, replace `"\"Approval\""` with `"gate is waiting for you"` and `"STALE"` with `"stale_revision"`. This is a test-only edit: no CSP code or CSP test changes.

## Files touched

- `crates/web/src/app/format.rs` — `decision_row`, `artifact_tabs`, `Decision`, `REASON_REQUIRED`, `gate_body`, `badge_class` pass/fail; unit tests (step 1).
- `crates/web/src/app/palette.rs` — `Shortcut::{Approve, FocusReason}`, `shortcut()` arms, `pub fn in_editable` (hydrate), `global_keys` ignores the two, `SHORTCUTS` rows; unit tests (step 2).
- `crates/web/src/app/client.rs` — `reveal(id)` (step 3).
- `crates/web/style/tailwind.css` — `.tl` rules, data-attribute hues, `.approve` (step 4).
- `crates/web/src/monitor/server.rs` — test list of `tailwind_classes_match_design` only; no CSP code or CSP test edited (step 4).
- `crates/web/src/app/mod.rs` — `Stepper` rev and note title; one SSR test (step 5).
- `crates/web/src/app/board.rs` — `StagesTab` grid, `ArtifactTabs`, `Audit`, `ExtBadges` chip (6); `GatePanel` (7); `RunnerPanel`, `AiLines` deleted, `AffectedRepos` (8); `IntentView` header, `repo_name` (9); new SSR `tests` module (7-8); the `GatePanel` listener's overlay argument and import (11).
- `crates/web/src/app/palette.rs` (step 11) — `Overlay::Dialog`, `pub fn modal_open` (hydrate), module doc line, test `a_and_r_with_dialog_open_is_none`.
- `.dtech-aidlc/intents/v4-ui-p4-intent-page/plan.md` — only if a step deviates (recorded deviations).
- Not touched: `crates/core`, `crates/cli`, `crates/web/src/monitor/http.rs`, the CSP code in `server.rs`, `Cargo.toml`/`Cargo.lock`.

## Risks

What could break:
- **One-key approval (critical, from the spec).** `A` records a human gate decision. Guards: the listener exists only while `GatePanel` is mounted and is removed in `on_cleanup`; `shortcut()` refuses it in editable targets, with Ctrl/Meta/Alt, or with an overlay open; key repeat is ignored; `decide` returns when the buttons are disabled (no revision, stale); the body carries the shown revision, so a changed artifact gets 409. A leaked listener after navigation would be a defect: the browser check navigates away and presses `A` again.
- **Two window `keydown` listeners.** `global_keys` must not `preventDefault` `A`/`R`, or the palette input and other pages would lose those letters. Covered by the step 2 arm order and the browser check that `a` types into the reason field.
- **Hydrate-only code is not compiled by the default `cargo test`/`clippy`.** The listener, `in_editable` and `reveal` are checked only by the wasm clippy and `cargo leptos build`. Both are in the gate.
- **Source checks in `server.rs`.** `app_sources_are_csp_safe` bans the substrings `style=`, `http://`, `https://`, `url(`, `inner_html` anywhere in `src/app`, test fixtures and comments included (fixtures must not use PR URLs); it also counts plain `view!` (use `ui!` only). `cards_keep_their_padding` needs a `p-…` class on every `card` class attribute (hence `card approve p-0`).
- **`#decision` deep link and the token fragment.** See step 3: a literal `#decision` on a fresh load has no token. Accept the `#token=<t>&decision` form at this gate, or say what P3 should link to.
- **Layout.** The Stepper line gets longer (` · rev <10 chars>`); the 340 px rail may squeeze tables. Fixed in step 5 / 8 only if the screenshots show it. Below 1024 px is out of scope.
- **Heading level of the title (resolved).** `PageBar` keeps `<h1 id="page-title">` (the id, focus target of the palette). R1 asked for an `h1` title in the header; at plan acceptance the user asked for an `h2` styled like the design's title instead, so the page has one `h1`. Done in step 9 and covered by its SSR test.
- **Lost per-stage extras.** Ext chips now show only for stages with an artifact. A stage without an artifact still shows its note (including core's `stale: extensions changed`) as the step `title`.
- **Copy before load.** Copy uses the loaded artifact text; before the fetch returns it copies an empty string. Acceptable; no extra state.

Riskiest step: **7** (`GatePanel`): it combines the new keyboard path, the 409 handling and the remount on reload, and part of it (the listener) is only testable in a browser.

Step 11 (revision):
- What could break: (a) If any element kept `aria-modal="true"` after its dialog closed, `A`/`R` would stay off for good. Today only `Modal` (`mod.rs:219`) and the palette (`palette.rs:386`) set it, and both are inside `<Show>`. The browser check closes the modal and then presses `A`, to prove the key still works. (b) A future dialog without `aria-modal` would not block the keys. `Modal` is the shared dialog component, so new dialogs get the attribute. (c) The listener runs one `querySelector` per keydown, and only while the decision card is mounted. That cost is negligible. (d) The listener's signature and arms do not change, so the AC4 click/key body equality is not affected.
- The fixed path can only be tested in a browser: the unit test proves the decision, `shortcut(…, Some(Dialog))` returns `None`. The DOM lookup and its wiring are proved by the headless-Chrome check (Proof, step 11), and the wasm clippy compiles them.
- Options rejected for step 11:
  - A `dialog_open: bool` parameter on `shortcut()`: it changes every call site (both listeners and about eight tests), and the existing "overlay open" rule already does the same job.
  - Registering `Modal` in `OverlaySignal`: there are six `Modal` callers, each driven by its own page signal. Each would have to set and clear the shared signal, and Escape would run `palette::close`, which handles focus for the palette. That is more code and more risk than a DOM lookup.
  - Checking `modal_open` in `global_keys` too: it would also block `⌘K`/`?` over a modal. That may be good, but it is outside the note.
  - Matching `[role="dialog"]` instead: `aria-modal="true"` is the attribute that marks the page behind as inert, which is the thing to check. Both current dialogs set both attributes.

Options considered and rejected:
- Rendered Markdown (pulldown-cmark → Leptos nodes): rejected by the spec (Q1); raw text in `<pre>`.
- Routing `A`/`R` through `global_keys` with a context slot holding the current `decide`: rejected; global mutable state for one page, and the spec asks for a listener owned by the card.
- Artifact header from the fetch response: rejected; the stage row already has path, revision, note and extensions, so the header renders at once and is SSR-testable. Only the body text and Copy need the fetch.
- A per-stage artifact cache: skipped (`ponytail:` note in spec); refetch on each tab switch.
- A `hash_has` helper in `format.rs` with its own test: rejected as a one-liner; the browser deep-link check proves it.
- `card-hd`/`card-ft` without `p-0`: fails `cards_keep_their_padding`; editing that test to allow it was rejected (no test edits outside the spec's list).
- A `.kv` class from the design: rejected; Tailwind grid utilities do the same with no new CSS (spec R12: only `.tl` and `.approve` are new).

## Proof

Per step (each test names the behaviour it proves; test-first where marked):
- **Step 1 (test-first):** `cargo test --locked -p dtech-aidlc-web --lib format::tests` with:
  - `decision_row_awaiting_approval_ready_human_returns_row`, `decision_row_delegated_policy_returns_none`, `decision_row_pending_status_returns_none`, `decision_row_runner_running_returns_none` (AC1; `cargo test -p dtech-aidlc-web --lib format::tests::decision_row` runs exactly these).
  - `gate_body_approve_trims_reason`, `gate_body_approve_empty_reason_is_null` (AC2 exact JSON for `deploy`, `fnv1a64:abc`, `"  ok  "`), `gate_body_reject_blank_reason_is_reason_required` (AC6).
  - `artifact_tabs_current_with_artifact_selects_it` (plan/design/build, test `-`, current build → 3 rows, 2), `artifact_tabs_current_without_artifact_selects_last` (current test → 2), `artifact_tabs_none_is_empty_and_zero` (AC7).
  - `badge_class_ci_pass_fail` (AC11), and the existing `badge_class` test still green.
- **Step 2 (test-first):** `cargo test --locked -p dtech-aidlc-web --lib palette::tests` with `a_and_upper_a_approve`, `r_and_upper_r_focus_reason`, `a_in_editable_is_none`, `a_with_ctrl_meta_or_alt_is_none`, `a_with_overlay_open_is_none` (AC3), `shortcuts_list_a_and_r` (AC15). Existing palette tests unchanged and green.
- **Step 3:** compiled by `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`; behaviour proved by the browser deep-link check (AC8).
- **Step 4 (test-first):** `cargo test --locked -p dtech-aidlc-web --lib tailwind_classes_match_design` fails with `.tl`/`.approve` added to the list, then passes after the CSS (AC13). Its `var()` check proves `--c` and every `--color-*` resolves.
- **Step 5 (test-first):** `cargo test --locked -p dtech-aidlc-web --lib app::tests` with `stepper_row_with_revision_and_note_shows_rev_and_title`: a `build` row `{revision: "fnv1a64:1c0e9a8b7c6d", note: "rejected: fix X"}` renders ` · rev 1c0e` in that step and `title="rejected: fix X"` on its `<li>`; no other `<li>` has a `title` (AC9). P2 stepper tests stay green.
- **Step 6:** `cargo test --locked -p dtech-aidlc-web --lib board::tests` with `artifact_tabs_render_one_tab_per_artifact_and_select_current` (three `role="tab"` labelled `intent.md`, `spec.md`, `plan.md`, exactly one `aria-selected="true"`, on `plan.md` — AC7), `audit_newest_first_reject_has_data_attributes_and_reason` and `audit_empty_says_no_decisions` (AC12). AC9 greps: `grep -n '"View artifact"\|Revision: \|Policy: ' crates/web/src/app/board.rs` prints nothing.
- **Step 7 (test-first for SSR):** `board::tests::gate_panel_with_revision_renders_anchor_buttons_and_hint` (row `{stage: deploy, revision: "fnv1a64:a1b2c3d4e5f6", status: ready, policy: human, artifact: ".dtech-aidlc/intents/x/review.md"}` → `id="decision"`, `Approve a1b2c3d4e5`, `Reject`, `id="gate-reason"`, both `kbd` keys and "reject (outside the editor)"), `gate_panel_without_revision_disables_both_buttons` (two `disabled`, "No reported revision yet."), AC8. Code review: one `decide`, called by both buttons and the `Approve` key arm; `on_cleanup` removes the handle (AC4 second half). wasm clippy compiles the listener.
- **Step 8 (test-first):** `board::tests::runner_not_run_shows_note_and_run`, `runner_blocked_back_reason_shows_retry_code_and_copy`, `runner_ai_for_stage_shows_model_row` (`<dt>Model</dt>` then `<dd …>claude-opus-5-5</dd>`) (AC10); `affected_repos_empty_says_chosen_at_design`, `affected_repos_pr_error_is_unavailable_with_title` (AC11). `grep -n 'fn AiLines' crates/web/src/app/board.rs` prints nothing (AC9).
- **Step 11 (test-first):** `cargo test --locked -p dtech-aidlc-web --lib palette::tests` first fails to compile (`Overlay::Dialog` does not exist yet), then passes with `a_and_r_with_dialog_open_is_none` and every existing palette test green. `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings` compiles `modal_open` and the listener change. After that, run the full step 10 gate below (all six items) and the browser check "Step 11 dialog check" below.
- **Step 9:** `board::tests::intent_header_title_is_h2_with_task_repos_and_ai`: the header renders no `<h1`, the title in an `<h2>`, the id, the runner badge, the task link, the repo chips (not the hints while `repos` is set) and `AI profile default · opus` (user-requested `h2`, R1). `cargo test --locked -p dtech-aidlc-web` otherwise green; header checked in the screenshots.

Step 10, the gate, from the repo root, in this order (all must exit 0):
1. `cargo fmt --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`
4. `cargo leptos build --release`
5. `cargo test --locked --workspace` (after the leptos build, so `site_css_is_csp_safe` runs on the embedded site). Known pre-existing flake: `dtech-aidlc-core` `github::tests::login_device_parses_code` (300 ms DEVICE_WAIT); if it fails, rerun it alone and with `--no-fail-fast` report every other binary green; this change does not touch `crates/core`.
6. AC13: `git diff main -- crates/web/src/monitor/http.rs crates/web/src/monitor/server.rs | grep -E '^[-+].*(const CSP|page_csp|style-src|script-src|trusted-types)'` prints nothing; `git diff main -- crates/web/src/app | grep -n 'style='` prints nothing.

Visual and browser check (AC4, AC5, AC6, AC8, AC9, AC14, AC15). All files in `/private/tmp/claude-501/s/903332067631/scratchpad/p4-shots/` (fixture under `…/scratchpad/p4-fixture/`), never in the repo:
- Build for screenshots: after `cargo leptos build --release`, rebuild the server so it embeds the site: `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr`; and `cargo build --locked --release -p dtech-aidlc` for the CLI of this tree.
- Fixture: `export DTECH_AIDLC_HOME=/private/tmp/claude-501/s/903332067631/scratchpad/p4-fixture/home`; `target/release/dtech-aidlc init --hub <fixture>/hub --name "P4 check"`; in the hub `task new "P4 check"` and three `start "<idea>" --task t-0001`. Starting under a task queues the intent: never run a server without `--no-run`, and delete or edit the scratch `$DTECH_AIDLC_HOME/dtech-aidlc.db` `runner` rows before serving (inspect the schema with `sqlite3 … .schema`). Shape the three intents:
  - **A (decision card, default):** write artifacts in its intent dir, `report`/`approve` through to a stage whose policy is human (set it in the scratch hub workflow if needed) and `report` it to `ready`; one earlier `reject` with `--note` and a re-approve so Audit has a red entry; runner row `awaiting_approval` with `ai.<stage>.model` and a `log_tail` if the schema holds them, else no row.
  - **B (runner blocked):** runner row `blocked`, reason containing `dtech-aidlc back <id> build`, a log tail.
  - **C (runner not run):** no runner row, stage `design`.
- Serve: `target/release/dtech-aidlc-web --port 7434 --no-run` (never 7420) with the scratch `DTECH_AIDLC_HOME`; the startup line must say the runner is not started. Token from the printed link. Stop the server and Chrome when done.
- Capture with headless Chrome (`--headless=new --remote-debugging-port=<p> --user-data-dir=<fixture>/chrome`) driven by a short Node script in the scratch dir (CDP `Page.navigate`, `Runtime.evaluate`, `Page.captureScreenshot`, `Fetch`/`Network` for requests), viewport 1440 wide. Dark is the default; light: set `localStorage['dtech-aidlc.theme']='light'` on the app origin and reload; mockups: `document.documentElement.dataset.theme='light'`. Before each light capture assert `document.documentElement.dataset.theme === 'light'` (dark: not `light`).
- Pairs, each dark and light, app next to the matching `docs/design/pages/intent.html` state: default (A, decision card shown); decision stale (A: load the page, append a line to the artifact on disk, click Approve → both buttons `disabled` and the callout; then `Reload to review` shows the new `Approve <short>`, AC5); reject-needs-reason (A: click Reject with an empty reason → the message, and the CDP request log has no `/gate` POST, AC6); runner blocked (B); runner not run (C); Telemetry tab (A, Usage tiles plus Events). Plus one capture of the ext-chip brief modal if A has extension chips (AC9).
- Keyboard (AC4), on A with CDP `Fetch.enable` paused on `*/gate` so nothing is recorded: click `Approve <short>`, record the POST body, fail the request; reload, press `A` with `document.activeElement === document.body`, record the body; the two bodies are byte-identical. Focus `#gate-reason`, type `a` → the field holds `a`, no POST. Press `R` with nothing focused → `document.activeElement.id === 'gate-reason'`, no POST. Navigate to `/board` and press `A` → no POST (listener removed). `?` opens the dialog listing `A` and `R` (AC15).
- Deep link (AC8): with a 1280×500 viewport, load `/board/intent/<A>#token=<t>&decision` → `#decision`'s `getBoundingClientRect().top` is near 0 and `scrollY > 0`.
- Pair check: for every dark/light pair, `shasum` of the two PNGs differ and a visual look confirms the theme changed (P2 shipped a duplicated pair). List the files and their hashes in the step 10 report; they go into the PR description at Deploy.

Step 11 dialog check (headless Chrome, throwaway hub). All files go in the scratch directory, never in the repo:
- Build: `cargo leptos build --release`, then `cargo build --locked --release -p dtech-aidlc-web --bin dtech-aidlc-web --no-default-features --features ssr` so the server embeds the new site, and `cargo build --locked --release -p dtech-aidlc`.
- Fixture: reuse `/private/tmp/claude-501/s/903332067631/scratchpad/p4-fixture/` if it is still there. Otherwise rebuild it with the recipe above. Only intent A (`add-apple-pay`, deploy `ready`/human, with `ext:` chips on its artifact header) is needed. `export DTECH_AIDLC_HOME=/private/tmp/claude-501/s/903332067631/scratchpad/p4-fixture/home` (never the real home). Before serving, check that the scratch DB has no queued or running `runner` rows.
- Serve: `target/release/dtech-aidlc-web --port 7434 --hub <fixture>/hub --no-run` (never 7420). The startup line must say `runner: not started (--no-run)`. Drive Chrome with a Node CDP script in the scratch directory (`--headless=new`, own `--user-data-dir`). Use `Fetch.enable` with pattern `*/gate*`: count every paused request, then fail it (`Fetch.failRequest`), so nothing is recorded.
- Sequence on `/board/intent/add-apple-pay#token=<t>`:
  1. Click the `ext: … ·` chip. Assert that `document.querySelector('[aria-modal="true"]')` exists and that `document.activeElement` is not an input, textarea or select.
  2. Press `A` (`Input.dispatchKeyEvent` keyDown/keyUp, key `a`). Assert 0 `/gate` requests and that the dialog is still open.
  3. Press `R`. Assert that `document.activeElement.id !== 'gate-reason'` and that there are still 0 requests.
  4. Click the modal's `Close`. Assert that no `[aria-modal="true"]` is left.
  5. Press `A` with `document.body` focused. Assert exactly 1 `/gate` request (paused, then failed). Its body must match the AC4 shape, `{"stage":"deploy","decision":"approve",…}`.
- Record the request counts and assertions under Evidence, then stop the server and Chrome.

### Evidence (pass 2, 2026-12-18)

Gate on the step 9 tree. The rail-table fix that followed changed only a class string, and the web crate was re-checked after it:
1. `cargo fmt --check`: exit 0.
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`: exit 0.
3. `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`: exit 0.
4. `cargo leptos build --release`: exit 0.
5. `cargo test --locked --workspace --no-fail-fast`: every binary passes (core 177/177, so the known `login_device_parses_code` flake did not fire) except the web lib, which is 166/167. The one failure is `monitor::http::tests::hub_js_strings` (missing `"Approval"`, `STALE`; see Blocked above).
6. AC13: the CSP grep over the `http.rs`/`server.rs` diff prints nothing. The `style=` grep over the `src/app` diff prints nothing. `http.rs` is unchanged. AC9: both `board.rs` greps print nothing.

Browser check: scratch hub and `DTECH_AIDLC_HOME` under `…/scratchpad/p4-fixture/`, `dtech-aidlc-web --port 7434 --hub hub --no-run` (startup said `runner: not started (--no-run)`), headless Chrome over CDP at 1440 px. Fixture: A `add-apple-pay` at deploy `ready`/human, with one deploy reject in its history, runner `awaiting_approval` with `ai.deploy.model` and a log. B `runner-blocked-case` at test, runner `blocked` with a `dtech-aidlc back … build` reason. C `runner-not-run-case` at design, no runner row.
- AC6: Reject with an empty reason shows "A reason is required to reject." and sends 0 `/gate` requests (dark and light).
- AC5: append to `review.md`, then click Approve. Reject and Approve are both `disabled` and the stale callout shows. The fixture then runs `report` again, as the agent would. `Reload to review` re-enables the card with the new label (`Approve 8b17dbdac1` → `Approve 1cbda68bbe`).
- AC4 (gate requests paused and failed with CDP `Fetch`, so nothing was recorded): the click body and the `A` key body (with `document.body` focused) are byte-identical: `{"stage":"deploy","decision":"approve","revision":"fnv1a64:b83895f162f0eacb:595","reason":null}`. Typing `a` in `#gate-reason` puts `a` in the field with no request. `R` focuses `gate-reason` with no request. After in-app navigation to `/board`, `A` sends no request (the listener is removed).
- AC15: `?` opens the dialog, whose last rows are `A Approve the open gate (intent page)` and `R Go to the reject reason (intent page)`.
- AC8: 1280×500, a fresh load of `#token=<t>&decision` gives `#decision` top 0 and `scrollY` 293. The control without `&decision` gives top 293 and `scrollY` 0.
- AC9: the `ext: repo · …` chip opens the "deploy · resolved brief" modal.
- AC14 pairs in `/private/tmp/claude-501/s/903332067631/scratchpad/p4-shots/` (`app-*` next to `mock-*`). Every dark/light pair has different shasums, and `data-theme` was asserted before each capture: default, decision-stale, reject-needs-reason, runner-blocked, runner-not-run, telemetry, ext-brief. There is also `app-shortcuts-dialog-dark.png`.

### Evidence, step 11 (pass 2, 2026-12-18)

Test first: `cargo test --locked -p dtech-aidlc-web --lib palette::tests` with only `a_and_r_with_dialog_open_is_none` added failed to compile (`E0599: no variant … named Dialog found for enum palette::Overlay`). After `Overlay::Dialog`, `modal_open` and the `GatePanel` listener change: 20 passed, 0 failed. Built as planned, no deviation.

Gate on the step 11 tree:
1. `cargo fmt --check`: exit 0.
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`: exit 0.
3. `cargo clippy -p dtech-aidlc-web --lib --no-default-features --features hydrate --target wasm32-unknown-unknown -- -D warnings`: exit 0 (compiles `modal_open` and the listener).
4. `cargo leptos build --release`: exit 0.
5. `cargo test --locked --workspace --no-fail-fast`: exit 0. Every binary passes: web lib 168/168, core 177/177 (the `login_device_parses_code` flake did not fire).
6. AC13: both greps print nothing.

Step 11 dialog check: fixture `…/scratchpad/p4-fixture/` reused, `DTECH_AIDLC_HOME` scratch, runner rows only `awaiting_approval` (A) and `blocked` (B). `dtech-aidlc-web --port 7434 --hub hub --no-run` said `runner: not started (--no-run)`. Headless Chrome over CDP (script `…/scratchpad/p4-dialog.mjs`, output `p4-dialog.out`), `Fetch` paused and failed every `*/gate*` request. On `add-apple-pay` (card `Reject`, `Approve b83895f162`):
1. Clicked the `ext:` chip: the `deploy · resolved brief` dialog is open (`[aria-modal="true"]` found); active element `BODY`, not editable.
2. `A`: 0 `/gate` requests; the dialog is still open.
3. `R`: `document.activeElement.id` is `""` (not `gate-reason`); 0 requests; the dialog is still open.
4. Clicked `Close`: no `[aria-modal="true"]` left.
5. `A` with `document.body` focused: exactly 1 `/gate` request (failed), body `{"stage":"deploy","decision":"approve","revision":"fnv1a64:b83895f162f0eacb:595","reason":null}`, the AC4 shape.
Server and Chrome stopped afterwards.

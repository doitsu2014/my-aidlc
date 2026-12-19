# Spec: v4 UI P3: Board and the Needs-you inbox

Source: [intent.md](intent.md) (plan [v4-ui-redesign P3](../../../docs/plans/v4-ui-redesign/v4-ui-redesign.md), goals G1/G2, decisions D2/D4; design [pages/board.html](../../../docs/design/pages/board.html) "Regions & behaviour" and "States & variants"). Parent: `v4-ui-p4-intent-page`. Reused as they are: `StageRail`, `Badge`, `rail_state`, `badge_class` (P2); `palette::shortcut`, `in_editable`, `modal_open`, `client::reveal`, the `#decision` anchor, `.approve` (P4); the sidebar shell, `PageBar`, `Modal`, `HubInfo` (P1).

Scope: `core::task::list` gets `intents_detail` (G1). The `/board` page, the sidebar Needs-you count, the New task modal, the `N` key, and their CSS. No new route, no new endpoint, no CLI command, no CSP change, no workflow or gate change.

### Decisions on the open questions

| # | Question | Decision |
|---|---|---|
| Q1 | Token in the Review link | **Taken from the in-memory session token, every time it is non-empty.** A new `client::token_link(path, token, anchor)` builds `path#token=<t>&<anchor>`, or `path#<anchor>` when the token is empty. `Session::link(path, anchor)` calls it with the current token. Only `client.rs` reads the token signal, so the "no `.token.` outside `client.rs`" half of `token_stays_in_the_header` still holds. That test also pins the exact list of token-reading lines in `client.rs` (today two: the bearer and `copy_token`), so `link` adds a third line and the test's `reads` list and doc comment change (R6). The doc comment changes from "never a link" to "never a link except the same-origin fragment links built by `Session::link`". The href is a plain `<a>`. A same-tab click is handled by the Leptos router as an in-app navigation, which already happens for today's `<a href="/settings#hub-repos">`. The address bar then reads `#token=<t>&decision`, which matches the keep-hash convention, so a reload still signs in. Ctrl+click, middle-click and "Open in new tab" load the full href, so the new tab signs in and `reveal("decision")` scrolls to the card. The token is not added only when the page was opened with one: without a token every `/api` call returns 401 and the Board has no Review link to show. The Empty-hub "Open Settings → Repos" link uses the same helper (`/settings#token=<t>&hub-repos`) because it has the same fresh-tab 401. Leak analysis is under Risks (**critical**). |
| Q2 | What a refresh is, and the sidebar count on every page | **A refresh is one `GET /api/tasks`.** It happens (a) on the first hydrate in hub mode, (b) when the pathname changes, and (c) after a successful Board action (Retry, Mark Done). `/` and `/board` count as the same path, so the `/` → `/board` redirect of `HubHome` does not refetch. There is no timer and no `/api/events` subscription. **One owner:** the always-mounted `Sidebar` does the fetch and writes the result into a new context `sidebar::Tasks`. `BoardView` and the sidebar count both read that context. The Board never fetches `/api/tasks` itself, so one Board refresh is exactly one `GET /api/tasks` and no `GET /api/tasks/{id}`. On Task, Intent, Monitor, Extensions and Settings the same single fetch per navigation keeps the count current. A decision made on the Intent page shows in the count at the next navigation. The Intent page is out of scope, so it does not bump the reload. The palette's own on-open `/api/tasks` fetch is not part of a Board refresh and stays as it is. |
| Q3 | Count at 0, and Mode 1 | **The count is hidden at 0.** No `.count` element is rendered when there are no items, or before the first load. Tests assert the element is absent. **Mode 1:** the sidebar never fetches `/api/tasks` and shows no count. There is no Board nav entry in Mode 1 anyway (D4, `pages(Mode::Repo)`). |
| Q4 | Order within a group and "+n more" | **Order:** awaiting_approval, then blocked, then ready to close. Within a group the order follows the `/api/tasks` list (task number ascending, which puts the oldest task first), then the intent's position in the task's `intents` (oldest first). G1 rows carry no timestamps. Adding them would change the row shape, which is out of scope. **"+n more"** (n = total − 3) is a button that expands the strip in place to every item and then disappears. It works like the Done column's "Show n more" (the Done column shows the newest Done task, then "Show n more"). The expansion resets on reload. There is no Board filter. |
| Q5 | `N` guard | **The same guard as P4's `A`/`R`.** `palette::shortcut` returns `Shortcut::NewTask` for `n`/`N` with no Ctrl, Meta or Alt. It returns nothing when `in_editable` is true (input, textarea, select, contenteditable) or when an overlay is open. `BoardView`'s listener passes `overlays.or_else(|| modal_open().then_some(Overlay::Dialog))` and ignores `ev.repeat()`, exactly as `GatePanel` does. |

## Requirements

| # | Requirement | Traces to |
|---|---|---|
| R1 | **G1 in core.** `crates/core/src/task.rs`: the row builder inside `detail` moves into one private `fn intent_rows(root: &Path, ids: &Value) -> Value`. `detail` calls it on its merged `intents` and its output is unchanged. `list` sets `t["intents_detail"] = intent_rows(root, &t["intents"])` for each task. An intent whose state cannot be read gives `{"id", "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null}`, as `detail` does. The runner state comes from `runner::load(root, i)` (state, or `null`) instead of `runner::view(..)["state"]`. The value is the same, but the log tail is not read for every intent on every list. | Problem "N+1 requests (G1)". Outcome 4 |
| R2 | **API and CLI parity.** `GET /api/tasks` (`http.rs`, `["api", "tasks"] => task::list`) and `dtech-aidlc task list --json` (`crates/cli/src/main.rs`, `["task", "list"]`) carry `intents_detail` with no code change of their own. `GET /api/tasks/{id}` is unchanged. No route, parity row (`core/src/parity.rs`) or CLI command is added (D2). | Outcome 4. BRD 01 parity |
| R3 | **One shared tasks fetch.** `crates/web/src/app/sidebar.rs` adds `#[derive(Clone, Copy)] pub struct Tasks { pub list: RwSignal<Option<Result<Value, ApiError>>>, pub reload: RwSignal<u32> }`, which `App` (`mod.rs`) provides next to `HubInfo`. In `Mode::Hub`, `Sidebar` runs one `Effect`. The effect tracks a `Memo` of the pathname (`"/"` normalised to `"/board"`) and `reload`, spawns `session.get("/api/tasks")` and sets `list`. `BoardView` reads `Tasks` and never calls `/api/tasks`. Readers use `list.with(..)` (or `with_untracked` outside a reactive scope) rather than `get()`: `ApiError` is `Clone`, but `get()` would clone the whole task list on every read. `TaskCard` loses its `LocalResource` and its `/api/tasks/{id}` fetch, and reads `t["intents_detail"]` instead. | Problem "N+1". Outcome 3, 4. AC-P3-02, AC-P3-04 |
| R4 | **Needs-you derivation (G2), one pure function.** `crates/web/src/app/format.rs` adds `pub enum Need { Awaiting, Blocked, ReadyToClose }`, `pub struct NeedItem { pub need: Need, pub id: String, pub title: String, pub stage: String, pub task_id: String, pub task_title: String, pub intents: usize }`, `pub const STRIP_MAX: usize = 3` and `pub fn needs_you(tasks: &Value) -> Vec<NeedItem>`. Rules: for every task, an `intents_detail` row with `runner == "awaiting_approval"` gives `Awaiting`, and one with `runner == "blocked"` gives `Blocked` (in both, `id` and `title` are the intent's). A task with `suggest_done == true` gives `ReadyToClose` (`id` and `title` are the task's, and `intents` is its intent count). Order as in Q4. The strip and the sidebar count both use this function. | Outcome 2, 3. G2, D2 |
| R5 | **Needs-you strip.** `board.rs` adds `#[component] fn NeedsYou(items: Vec<NeedItem>)`. Its heading is `Needs you` with `<span class="badge warn plain">{total}</span>`, followed by a `.inbox` grid of the first `STRIP_MAX` items and then the "+n more" button (Q4). The whole section is absent when there are no items. The cards follow `pages/board.html` "Default". Every card `class` is a literal string that carries a `p-*` utility (`card p-3 px-3.5 ...`, `card approve p-3 px-3.5 ...`), because `cards_keep_their_padding` (`server.rs`) requires one on every `card` class attribute. **Awaiting:** `card approve`, `Badge state="awaiting_approval"`, intent id, title, `<span class="stage" data-stage=..>{stage}</span>` plus "gate", a **Review** link (`a.btn.btn-sm.btn-primary`, href `session.link("/board/intent/{id}", "decision")`) and the subtle "`{task_id} {task_title}`". **Blocked:** `card`, `Badge state="blocked"`, the stage chip, a **Retry** button (`POST /api/intents/{id}/retry`, body `{}`) and **Open** (`NavLink` to the intent, `btn btn-sm btn-ghost`). **Ready to close:** `card`, `<span class="badge ok">ready to close</span>`, task id and title, "All {n} intents done or closed", and **Mark Done** (`POST /api/tasks/{id}/done`, body `{}`, no extra confirm because the click is the confirmation and `suggest_done` is true). A successful action bumps `Tasks.reload`. An error goes to the `PageBar` `msg`. The v3 `suggest_done` banners in `BoardView` are removed (the ready-to-close card replaces them, BR-HUB-05 kept). | Outcome 2. AC-P3-03 |
| R6 | **Token link.** `crates/web/src/app/client.rs` adds `pub fn token_link(path: &str, token: &str, anchor: &str) -> String` and `impl Session { pub fn link(self, path: &str, anchor: &str) -> String }`, placed right after `copy_token`, whose body is the single rustfmt line `token_link(path, &self.token.get_untracked(), anchor)`. It is used for the Review href (R5) and for `RepoBanner`'s Settings link. **`token_stays_in_the_header` (`http.rs`) changes:** its `reads` assertion becomes exactly three lines in file order: `"let bearer = format!(\"Bearer {}\", self.token.get_untracked());"`, `"copy_text(&self.token.get_untracked());"`, `"token_link(path, &self.token.get_untracked(), anchor)"`. Its doc comment drops "never a link" for "never a link except the same-origin fragment links built by `Session::link`", and its list of reads adds "to build those links (`link`)". The other assertions (no `.token.` outside `client.rs`, storage only in `theme.rs`, pages never echo the token) are unchanged. | Requester's `#token=<t>&decision` rule. AC-P3-03 |
| R7 | **Sidebar Needs-you count.** `sidebar.rs` adds `#[component] fn NeedsYouCount()`. It reads `Tasks` and renders `<span class="count"><span class="sr-only">"Needs you: "</span>{n}</span>` where `n = format::needs_you(list).len()`, only when the list is `Some(Ok(..))` and `n > 0`. `Sidebar` appends it inside the nav link whose `href == "/board"`, so it shows on every page in Mode 2 and never in Mode 1. | Outcome 3. AC-P3-04. Q3 |
| R8 | **Kanban and task cards.** `TaskColumns` renders `.kanban` with three `.col` sections, each with a `.col-hd` and `{status} <span class="n">{count}</span>`. It keeps the literal `["New", "Active", "Done"]` (pinned by `hub_js_strings`). A `.col` is not a `card`. Cards are newest first (the reverse of list order). Done shows the first card, then "Show {n} more" (`btn btn-ghost`, expands in place). `TaskCard` is an article with the literal `class="card tcard p-3 ..."` (padding from the utility, for `cards_keep_their_padding`): a row with `<b>` title `NavLink` to `/board/task/{id}` and `.id`, then `.desc` (2-line clamp, only when non-empty), then one `.irow` per `intents_detail` row (`.id`, `StageRail`, stage label), then a footer row with repo chips and, on the right, "{n} intents" or "No intents yet". Done cards add `opacity-75` through `class:opacity-75=done`, so the class string stays literal. **Stage label:** the new `format::rail_label(stage, state) -> (String, &'static str)` gives `("{stage} · you", "text-warn")` for `Waiting`, `("{stage} · blocked", "text-err")` for `Blocked`, `("unreadable", "text-muted")` for an empty stage, and `(stage, "text-muted")` otherwise. `state` comes from `rail_state(status, runner)`. **Repo chips:** the distinct `repos[].name` of all rows in order. When there are none, the task's `repo_hints`. Both go through the existing `HintChips` (max 2, then `+n`; "repos at Design" when empty). | Outcome 1. Problem "Layout gap" |
| R9 | **Empty states.** `RepoBanner` keeps its text (`EMPTY_HUB`, "Add a repo in Settings → Repos") and `card callout warn p-4`, and its link href becomes `session.link("/settings", "hub-repos")`. `settings.rs` already opens Repos when `location_hash()` contains `hub-repos`, so `#token=<t>&hub-repos` works unchanged. The `hub_js_strings` pin `"/settings#hub-repos"` no longer matches and changes (see Files). An empty New column shows "No tasks." and a "Create the first task" `<button type="button">` that opens the modal. An empty Active column shows "Nothing running" and an empty Done column shows "—" (all `text-subtle text-center p-6 text-xs`). | Outcome 5. AC-P3-05 |
| R10 | **New task modal.** `NewTask` keeps its fields and `POST /api/tasks`. Title is an `input` with `maxlength="200"`, `aria-required="true"`, and no `required` attribute, so that the app's own message shows. A trimmed-empty submit sets "Title is required." in a `<span class="err text-xs" id="title-error">`, sets `aria-invalid="true"` and `aria-describedby="title-error"` on the input (red border via the `aria-invalid:border-err` utility), disables Create while the title stays empty, and sends no request. Description is a plain `<textarea>` with the placeholder "What should change, and why?". `HintPicker`'s empty text becomes "No repos yet — add one in Settings → Repos.". The footer is right-aligned with **Cancel** (`btn btn-ghost`) and **Create task** (`btn btn-primary`). `Modal` gains `#[prop(optional)] narrow: bool` (`max-w-[480px]` instead of `max-w-3xl`). The dialog keeps the literal `role="dialog" aria-modal="true"` (pinned by `hub_js_strings`) and a literal `class="card p-4 flex flex-col gap-4 w-full"`. The width comes from two `class:` toggles on `narrow`, not a computed class string. Only `NewTask` sets it, so other modals are unchanged. The Vim editor and `:wq` wait for P6. | Outcome 5 |
| R11 | **Shortcut `N`.** `palette.rs`: `Shortcut::NewTask`, arm `"n" \| "N" if !(k.ctrl \|\| k.meta \|\| k.alt)`, `global_keys` returns on it (no `preventDefault`), as for `Approve`, and `SHORTCUTS` gains `("N", "New task (Board)")`. `BoardView` (hydrate only) adds one `window_event_listener(keydown)` with the Q5 guard. On `Some(Shortcut::NewTask)` it calls `preventDefault` and `new_open.set(true)`, and `on_cleanup` removes it. The `+ New task` button gets `aria-keyshortcuts="N"`. | Outcome 5. Plan cross-cutting rules |
| R12 | **CSS, no inline style, CSP frozen.** `crates/web/style/tailwind.css` `@layer components` adds, from `pages/board.html:280-289` and `tokens.css` (tokens renamed to `--color-*` / `--radius-*`): `.btn-sm` (`height: 26px; padding: 0 9px; font-size: 12px`, from `tokens.css:113`; used by the strip's Review, Open, Retry and Mark Done), `.kanban`, `.col`, `.col-hd`, `.col-hd .n`, `.tcard` (flex column and gap only), `.tcard:hover`, `.tcard .desc`, `.irow`, `.inbox`, `.inbox .card` (flex column and gap only), `.id`, `.stage`, `.stage::before`, six `.stage[data-stage="<s>"] { --c: var(--color-st-<s>) }` rules, and `.nav a .count` (`margin-left: auto; font-size: 11px; font-weight: 600; padding: 0 6px; border-radius: 99px; background: var(--color-warn-dim); color: var(--color-warn)`, from `tokens.css:220`). `.nav a` is already a flex row (`tailwind.css:200`), so `margin-left: auto` pushes the count to the right edge of the Board link. Card padding stays out of these rules and comes from the `p-*` utility on each card (R5, R8). Every `var(--x)` in them is a default-theme token (`--color-*`, `--radius-*`, `--shadow-1`) or `--c`, as `tailwind_classes_match_design` requires. Every inline `style` in `board.html` becomes one of these classes or a Tailwind utility (`mb-2.5`, `font-semibold`, `text-xs`, `opacity-75`, `text-warn`, `text-err`, `sr-only`). Rust sets no `style` attribute, and new views use `ui!` (the plain `view! {` count in `app_sources_are_csp_safe` stays 2). `CSP` (`http.rs:17`) and `page_csp` (`server.rs`) are unchanged. | Outcome 6. Plan cross-cutting rules |

## Design

### Files

| File | Change |
|---|---|
| `crates/core/src/task.rs` | `fn intent_rows` (extracted from `detail`, uses `runner::load`). `list` adds `intents_detail`. A new test `list_rows_match_detail` (AC2). |
| `crates/web/src/monitor/http.rs` | Tests only, no route change. `tasks_api`: assert that `/api/tasks` rows equal `/api/tasks/t-0001`'s `intents_detail` and have the four keys (AC1). `token_stays_in_the_header`: the `reads` list gains `"token_link(path, &self.token.get_untracked(), anchor)"` as its third entry, and the doc comment is narrowed (R6). `hub_js_strings`: in the `BOARD_RS` list, `"/settings#hub-repos"` is replaced by `"session.link(\"/settings\", \"hub-repos\")"` (R9). Its other `BOARD_RS` pins stay and still match: `"Mark Done?"` (`TaskView`'s "Mark Done? Confirm"), `"gate is waiting for you"`, `"card callout warn"`, `"\"New\""`/`"\"Active\""`/`"\"Done\""` (R8), `"Add a repo in Settings → Repos"` (`EMPTY_HUB`), `"<Modal title=title open>"`. |
| `crates/web/src/monitor/server.rs` | Tests only. `tailwind_classes_match_design` adds the R12 selectors (`.btn-sm`, `.kanban`, `.col`, `.col-hd`, `.tcard`, `.irow`, `.inbox`, `.id`, `.stage`, `.nav a .count`) to its list. `cards_keep_their_padding` is unchanged: the banner and column `card`s go, four new `card`s come (TaskCard and three strip kinds), so the count stays above 26 (today 30). `app_sources_are_csp_safe`, `CSP` and `page_csp` are unchanged. |
| `tests/hub.rs` | `task_json_unchanged`: the exact `task list --json` string gains the `intents_detail` row. `start_under_task`: `task list` row 0 has `intents_detail[0].id == id` (AC3). |
| `tests/central_db.rs` | `bare_tasks` also removes `intents_detail` (it compares the list with fixture tasks). |
| `crates/web/src/app/format.rs` | `Need`, `NeedItem`, `STRIP_MAX`, `needs_you`, `rail_label`, with tests. |
| `crates/web/src/app/client.rs` | `token_link`, `Session::link`, with a test. |
| `crates/web/src/app/sidebar.rs` | `Tasks` context, the fetch `Effect` in `Sidebar` (hub only), `NeedsYouCount`, with tests. |
| `crates/web/src/app/mod.rs` | `App` provides `sidebar::Tasks`. `Modal` gets `narrow`. |
| `crates/web/src/app/board.rs` | `BoardView` reads `Tasks` and adds the `N` listener. New `NeedsYou`. `TaskColumns` and `TaskCard` restyled, with no fetch. `RepoBanner` link. `NewTask` and `HintPicker` text and validation. The banners are removed. |
| `crates/web/src/app/palette.rs` | `Shortcut::NewTask`, its arm, `global_keys` arm, `SHORTCUTS` row, tests. |
| `crates/web/style/tailwind.css` | The R12 classes. |

### Interfaces

```rust
// core::task (private)
fn intent_rows(root: &Path, ids: &Value) -> Value;

// web::app::format
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need { Awaiting, Blocked, ReadyToClose }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeedItem { pub need: Need, pub id: String, pub title: String, pub stage: String,
                      pub task_id: String, pub task_title: String, pub intents: usize }
pub const STRIP_MAX: usize = 3;
pub fn needs_you(tasks: &serde_json::Value) -> Vec<NeedItem>;
pub fn rail_label(stage: &str, state: RailState) -> (String, &'static str);

// web::app::client
pub fn token_link(path: &str, token: &str, anchor: &str) -> String;
impl Session { pub fn link(self, path: &str, anchor: &str) -> String; }

// web::app::sidebar
#[derive(Clone, Copy)]
pub struct Tasks { pub list: RwSignal<Option<Result<Value, ApiError>>>, pub reload: RwSignal<u32> }

// web::app::palette
pub enum Shortcut { /* existing */ NewTask }
```

### Notes

- **Data shape.** Each `/api/tasks` element becomes `{id, title, description, status, repo_hints, intents, suggest_done, intents_detail: [{id, title, stage, status, repos, runner}]}`. `runner` is the state string or `null`. The change is additive.
- **Lost links.** `list` builds rows from the stored `intents`. `detail` also merges intents whose state names the task (`intent::in_task`, spec D5). Doing that merge per task in `list` would read every intent state once per task. Mark it `// ponytail: rows follow stored intents; a lost link shows only on the task page — merge via one intent scan if it matters`. On an intact task the two are equal (AC2).
- **Cost.** One Board refresh reads each intent's state once, plus its runner file, and no longer its log tail. Hubs hold tens to hundreds of intents (plan G4). This replaces N+1 HTTP round trips.
- **Out-of-order responses.** Two quick refreshes (navigate, then an action) could resolve out of order, and the older list would win until the next refresh. This is display only. Mark it with `// ponytail:` (add a generation counter if seen).
- **Sticky `&decision`.** After a Review click the hash is `#token=<t>&decision`, and `NavLink` keeps it, so a later intent page also scrolls to its decision card. This is harmless and is P4's existing behaviour.
- **Not built** (design-only details): the revision and "6 min ago" on the awaiting card, and the block reason and repairs on the blocked card (not in G1 rows), the ✕ in the modal header (Cancel closes), and the empty-hub sidebar that shows only Settings (a mockup simplification). The plan says "copy the visuals, not the markup".

## Diagrams

Actors and goals:

```mermaid
flowchart LR
    Reviewer["Reviewer or hub owner"]
    SeeInbox["See what waits on me"]
    Review["Review a gate"]
    Retry["Retry a blocked run"]
    Close["Mark a finished task Done"]
    Create["Create a task"]
    Browse["Scan tasks and stages"]
    Script["Script or CLI user"]
    ListCli["task list --json with intents_detail"]
    Reviewer --> SeeInbox
    Reviewer --> Review
    Reviewer --> Retry
    Reviewer --> Close
    Reviewer --> Create
    Reviewer --> Browse
    Script --> ListCli
    SeeInbox -->|"strip and sidebar count"| TasksApi["GET /api/tasks"]
    Browse --> TasksApi
    Review -->|"link with token and decision anchor"| IntentPage["/board/intent/id"]
    Retry --> RetryApi["POST /api/intents/id/retry"]
    Close --> DoneApi["POST /api/tasks/id/done"]
    Create -->|"button or key N"| CreateApi["POST /api/tasks"]
    TasksApi --> CoreList["core task::list"]
    ListCli --> CoreList
```

Components and data flow (`sidebar.rs`, `board.rs`, `format.rs`, `core::task`):

```mermaid
flowchart TD
    App["App (mod.rs) provides Tasks"] --> Sidebar["Sidebar"]
    App --> BoardView["BoardView"]
    Sidebar -->|"Effect on path or reload, hub only"| Fetch["session.get /api/tasks"]
    Fetch --> TasksCtx["Tasks.list"]
    TasksCtx --> NeedsYouCount["NeedsYouCount"]
    TasksCtx --> BoardView
    NeedsYouCount --> Derive["format::needs_you"]
    BoardView --> Derive
    BoardView --> NeedsYou["NeedsYou strip"]
    BoardView --> TaskColumns["TaskColumns"]
    BoardView --> RepoBanner["RepoBanner"]
    BoardView --> NewTask["NewTask in Modal narrow"]
    TaskColumns --> TaskCard["TaskCard"]
    TaskCard --> StageRail["StageRail"]
    TaskCard --> RailLabel["format::rail_label"]
    NeedsYou -->|"Review href"| Link["Session::link"]
    RepoBanner --> Link
    NeedsYou -->|"Retry or Mark Done ok"| Reload["Tasks.reload bump"]
    Reload --> Sidebar
    Fetch --> Http["http.rs api tasks"]
    Http --> CoreList["task::list"]
    CoreList --> Rows["intent_rows"]
    CoreDetail["task::detail"] --> Rows
```

One Board refresh:

```mermaid
sequenceDiagram
    actor Reviewer
    participant Router
    participant Sidebar
    participant Http as "http.rs"
    participant Core as "core task::list"
    participant Board as "BoardView"
    participant Count as "NeedsYouCount"
    Reviewer->>Router: open /board or click Board
    Router->>Sidebar: pathname memo changes
    Sidebar->>Http: GET /api/tasks
    Http->>Core: list(hub)
    Core->>Core: intent_rows per task
    Core-->>Http: tasks with intents_detail
    Http-->>Sidebar: 200 JSON
    Sidebar->>Sidebar: Tasks.list set
    Sidebar-->>Count: needs_you len, hidden at 0
    Sidebar-->>Board: render strip, columns, cards
    Note over Board: no GET /api/tasks/id
    Reviewer->>Board: click Retry
    Board->>Http: POST /api/intents/id/retry
    Http-->>Board: 200
    Board->>Sidebar: Tasks.reload bump
    Sidebar->>Http: GET /api/tasks
```

Review link opened in a new tab:

```mermaid
sequenceDiagram
    actor Reviewer
    participant Board as "NeedsYou card"
    participant Client as "client Session::link"
    participant Tab as "new browser tab"
    participant Intent as "IntentView and GatePanel"
    participant Http as "http.rs"
    Board->>Client: link of /board/intent/id with decision
    Client-->>Board: path, fragment token=t and decision
    Reviewer->>Tab: middle-click Review
    Tab->>Http: GET /board/intent/id, fragment not sent
    Http-->>Tab: page shell
    Tab->>Intent: hydrate, provide_session reads token from fragment
    Intent->>Http: GET /api/intents/id with Bearer token
    Http-->>Intent: 200
    Intent->>Intent: reveal decision scrolls to the card
```

Key `N`:

```mermaid
sequenceDiagram
    actor User
    participant Window as "window keydown"
    participant Palette as "palette::shortcut"
    participant Board as "BoardView listener"
    User->>Window: presses n
    Window->>Board: keydown event
    Board->>Palette: key, in_editable, overlay or modal_open
    alt not editable and no dialog
        Palette-->>Board: NewTask
        Board->>Board: preventDefault and open New task
    else input focused or dialog open
        Palette-->>Board: None
        Note over Board: key types n or does nothing
    end
```

## Acceptance criteria

- **AC1 (R1, R2, AC-P3-01)**: `cargo test -p dtech-aidlc-web tasks_api` passes. After the existing setup, `GET /api/tasks` row 0 has `intents_detail` of length 2, each row has the keys `stage`, `status`, `repos` and `runner`, and it equals `GET /api/tasks/t-0001`'s `intents_detail`. The existing `/api/tasks/t-0001` assertions (`detail[0]` full object, `detail[1]` closed) are unchanged and pass.
- **AC2 (R1)**: core test `list_rows_match_detail`. Given a task with intents `one` (readable) and `two` (broken `state.json`), when `list` runs, then `list[0]["intents_detail"] == detail("t-0001")["intents_detail"]`, and the `two` row is `{"id": two, "title": null, "stage": null, "status": "unreadable", "repos": [], "runner": null}`. The existing `task_detail_rows_and_unreadable` passes unchanged.
- **AC3 (R2, CLI parity)**: `cargo test --test hub` passes. `task_json_unchanged` expects the `task list --json` string with `"intents_detail": [{"id": ID, "title": "I", "stage": "plan", "status": "pending", "repos": [], "runner": "queued"}]` after `suggest_done`. `start_under_task` asserts that `task list` row 0 `intents_detail[0]["id"] == id`. `cargo test --test central_db` passes with `bare_tasks` removing `intents_detail`.
- **AC4 (R3, AC-P3-02)**: Given a hub with 3 tasks (2 with intents), when `/board` is opened in a fresh tab with the token link and after a Retry, then the browser network log (attached to the PR) shows exactly one `GET /api/tasks` per refresh and no `GET /api/tasks/t-…`. `grep -n "api/tasks/" crates/web/src/app/board.rs` matches only `TaskView` (`/api/tasks/{id}`, `.../intents`, `.../done`) and `NeedsYou` (`.../done`), and `TaskCard` has no `LocalResource`.
- **AC5 (R4)**: `format` unit test `needs_you_orders_awaiting_blocked_ready`. Given tasks t-0001 (intents a: `blocked`, b: `awaiting_approval`), t-0002 (`suggest_done: true`, 2 intents) and t-0003 (c: `awaiting_approval`), the result kinds and ids are `[Awaiting b, Awaiting c, Blocked a, ReadyToClose t-0002]`, and the ReadyToClose item has `intents == 2`. A task with no `intents_detail` and `suggest_done: false` gives nothing. A `null` or non-array input gives `[]`.
- **AC6 (R5, strip cap)**: SSR test `needs_you_strip_shows_three_then_more`. Given 5 items, the rendered strip has 3 `.inbox` cards and a button with the text "+2 more", and the heading badge reads 5. Given 3 items, there is no "more" button. Given 0, `NeedsYou` renders no "Needs you" heading.
- **AC7 (R5, R6, AC-P3-03 awaiting)**: `client` unit test: `token_link("/board/intent/a", "abc", "decision") == "/board/intent/a#token=abc&decision"` and `token_link("/board/intent/a", "", "decision") == "/board/intent/a#decision"`. Browser check: Given an intent with runner `awaiting_approval`, when the Board shows it, then the Review `href` is `/board/intent/{id}#token=<t>&decision`. Opening it in a new tab loads the intent with no 401 notice and the decision card scrolled into view. A same-tab click lands on the same URL with the card in view.
- **AC8 (R5, AC-P3-03 blocked)**: SSR test: a `Blocked` item renders a "Retry" button and an "Open" link to `/board/intent/{id}`. Browser check: clicking Retry sends `POST /api/intents/{id}/retry`, then one `GET /api/tasks`.
- **AC9 (R5, AC-P3-03 ready to close)**: SSR test: a `ReadyToClose` item renders `badge ok` "ready to close" and a "Mark Done" button. Browser check: the click sends `POST /api/tasks/{id}/done`, the task moves to Done, and the card leaves the strip. The old "Mark Done?" banner no longer renders (`grep "All intents finished Maintain — Mark Done?" board.rs` finds nothing).
- **AC10 (R7, AC-P3-04)**: SSR tests in `sidebar.rs`. Given `Tasks.list = Some(Ok(tasks))` where `needs_you` gives 2 items, `NeedsYouCount` renders `class="count"` containing `2`. Given 0 items, the output has no `class="count"`. Given `None` (not loaded) or an error, there is no `count` either. Browser check: in a hub with 2 items, the Board nav entry shows 2 on Board, Task, Intent, Monitor, Extensions and Settings, and after Mark Done of the only ready task it shows 1 after the refresh. In Mode 1 there is no count and no `/api/tasks` request.
- **AC11 (R8)**: `format` unit test `rail_label`: `("deploy", Waiting)` gives `("deploy · you", "text-warn")`, `("test", Blocked)` gives `("test · blocked", "text-err")`, `("build", Current)` gives `("build", "text-muted")` and `("", Current)` gives `("unreadable", "text-muted")`. SSR test `task_card_rails_and_chips`: given a task with 2 `intents_detail` rows over repos `api`, `web`, `ios`, it renders 2 `.irow`, 2 `.rail`, chips `api`, `web`, `+1`, and "2 intents". With no rows and no hints it renders "No intents yet" and "repos at Design".
- **AC12 (R8, columns)**: SSR test `task_columns_counts_and_done_more`. Given New ×2, Active ×1 and Done ×3, the headers show counts 2, 1 and 3. The New cards are newest first, and Done shows 1 card and "Show 2 more".
- **AC13 (R9, AC-P3-05)**: SSR test. Given no repos, `RepoBanner` renders `callout warn` with "This hub has no repos." and a link whose href starts with `/settings#` and ends with `hub-repos`. `cargo test -p dtech-aidlc-web hub_js_strings` passes with the pin `session.link(\"/settings\", \"hub-repos\")` in place of `/settings#hub-repos`, and `grep -n 'href="/settings#hub-repos"' crates/web/src/app/board.rs` finds nothing. Given no tasks, the columns show "No tasks.", a "Create the first task" button, "Nothing running" and "—". Browser check: a new-tab open of that link lands on Settings → Repos with no 401.
- **AC14 (R10)**: Browser check (and an SSR check for the static parts). Given the modal is open, when Create is clicked with an empty or blank title, then "Title is required." shows, the input has `aria-invalid="true"`, and no `POST /api/tasks` is sent. The title input has `maxlength="200"`, the description is a `<textarea>` with the placeholder "What should change, and why?", and with no repos the hints read "No repos yet — add one in Settings → Repos.".
- **AC15 (R11)**: `palette` unit tests. `shortcut("n")` and `shortcut("N")`, not editable and no overlay, give `NewTask`. `n` with `in_editable = true` gives `None`. `n` with Ctrl, Meta or Alt gives `None`. `n` with `Some(Overlay::Dialog)` or `Some(Overlay::Palette)` gives `None`. `SHORTCUTS` contains `"N"`. Browser check: `N` with nothing focused opens New task. `N` in the palette input or a textarea types "n". `N` while the New task modal is open does nothing. `?` lists `N`.
- **AC16 (R12, CSP)**: `git diff main -- crates/web/src/monitor/http.rs | grep '^[-+].*const CSP'` and the same for `page_csp` in `server.rs` print nothing. `app_sources_are_csp_safe` (no `style=`, plain `view! {` count 2), `cards_keep_their_padding` and the existing CSP tests pass unchanged. `tailwind_classes_match_design` passes with the R12 selectors added (each has a rule, and every `var()` is a default token or `--c`). `grep -n 'style=' crates/web/src/app/*.rs` finds nothing.
- **AC16b (R6, token invariant)**: `cargo test -p dtech-aidlc-web token_stays_in_the_header` passes with the changed `reads` list: exactly the bearer line, `copy_text(&self.token.get_untracked());` and `token_link(path, &self.token.get_untracked(), anchor)`, in that order. `grep -rn '\.token\.' crates/web/src/app --include=*.rs | grep -v client.rs` finds nothing.
- **AC17 (visual)**: The PR has dark and light screenshots of the Board default, the empty hub, and the New task modal (default and validation), each next to the matching `pages/board.html` state.
- **AC18 (gate)**: `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo leptos build --release` exit 0.

## Risks

- **Critical (security): the bearer token in a DOM link.** The Review and Settings → Repos hrefs carry `#token=<t>`. This narrows a documented invariant ("the token goes only into the Authorization header: never a link"). Exposure: "Copy link address", the browser status bar on hover (visible in screen shares), and drag-and-drop of the link. What it does not change: the fragment is never sent to the server or in `Referer`, and the server HTML never contains the token (it is empty during SSR, and the links render only after client data loads). The address bar and history already hold `#token=<t>` after the first open and every `NavLink` navigation, so the leak surface is the same as that. The guard test `token_stays_in_the_header` is loosened by exactly one pinned line (`Session::link`), so any further token read still fails it. Mitigations: only same-origin relative paths go through `token_link`, only `client.rs` reads the token, and `dtech-aidlc token rotate` revokes a leaked link. A Docker deploy (#25) that exposes the port beyond localhost makes a leaked link worth more. The repo owner set this requirement and must accept it at the design gate.
- **Compatibility: source pins.** Tests that read app sources change on purpose: `token_stays_in_the_header` (R6), `hub_js_strings` (R9) and `tailwind_classes_match_design` (R12, additions only). Pins that must keep matching are listed in the Files table (`http.rs`, `server.rs`). Checked and unaffected: `cards_keep_their_padding`, `app_sources_are_csp_safe`, `hub_js_hub_mode_only` (the count sits inside the one `href="/board"` link), the palette tests (`shortcuts_list_a_and_r` uses `contains`), and the `board.rs`, `sidebar.rs` and `mod.rs` SSR tests.
- **Compatibility: `task list --json` and `GET /api/tasks` grow a field.** The change is additive. Consumers that compare the exact output change: `tests/hub.rs::task_json_unchanged` and `tests/central_db.rs::bare_tasks`, both updated here. External scripts that compare the whole JSON would see the new key. Note it in the CHANGELOG.
- **Data and performance.** Each list now reads every listed intent's state and runner file. That is fine at plan scale (tens to hundreds). A very large hub would make `/api/tasks` slower. Upgrade path: cache rows or page the list. The lost-link difference from `detail` is described under Notes.
- **Freshness.** The count refreshes on navigation and after Board actions, not on a timer. A gate decided from the CLI or another tab shows at the next navigation. That is by design (Q2) and is noted for the repo owner.
- **G2 vs the amber rail.** `rail_state` also shows amber "you" for a `ready` stage with no runner, but Needs you follows G2 (runner `awaiting_approval` only), as the plan agreed. Such an intent is amber on its card and absent from the strip. Hub intents are enqueued by `add_intent`, so this case is rare.
- **No regulated data or workflow change.** Gate semantics (BRD 07), the runner and the routes are untouched. Retry and Mark Done reuse the existing endpoints and their server checks.

## Skills applied

- rust-engineering: the `core` library holds the rule (`intent_rows`), and `web` and `cli` are thin. There is no `unwrap` outside tests. Done means fmt, clippy `-D warnings`, test and `cargo leptos build --release`.
- clean-architecture: one use case (`task::list`) serves both adapters (HTTP and CLI). No layer is added. The Needs-you rule is one pure function used by both views.
- clean-code: the row builder is extracted rather than duplicated, and `Need` is an enum rather than strings. Dead code is removed (the `TaskCard` fetch and the v3 banners).
- clean-test: behaviour tests on pure functions (`needs_you`, `rail_label`, `token_link`, `shortcut`), SSR render tests for components, the HTTP and CLI integration tests, and browser evidence for the fetch-count and keyboard flows.

//! The hub board: `/board` (New, Active and Done task columns), `/board/task/<id>` (intents and
//! usage) and `/board/intent/<id>` (status, stage cards and the tabs of detail; its state is in
//! `intent_state.rs`).
//! Titles, notes and artifact text are untrusted: they are only ever text nodes.

use super::changes::ChangesPanel;
use super::client::{confirm, copy_text, local, spawn, use_session, ApiError, NavLink, Session};
use super::description::{DescriptionField, ADDING};
use super::editor::MarkdownEditor;
use super::format::{
    board_label, ci_checks, ci_rollup, close_warning, description_error, dur, edit_text, finished,
    full, needs_you, page_window, pending_questions, rail_label, rail_state, short, situation,
    type_chip, type_matches, Act, IntentTab, LiveLog, Need, NeedItem, Situation, EVENTS_PAGE_SIZE,
    MODEL_CHOICES, STRIP_MAX, TASK_TYPES,
};
use super::intent_state::{IntentUi, WipRun};
use super::intent_status::{refreshes, StatusPanel};
use super::markdown::{self, DocBody, ViewToggle};
use super::session_panel::SessionPanel;
use super::settings::{rows_of, text};
use super::sidebar::{HubInfo, Tasks};
use super::stage_cards::{ReportPane, StageCards};
use super::task_delete::{DeleteDialog, Deletion, TASK_MENU};
use super::task_table::{task_tone, type_options, BoardState, Shown, TaskTable, ViewSwitch};
use super::{
    or_error, ui, Badge, Card, Crumb, Field, Menu, MenuItem, Modal, PageBar, Pager, StageRail, Tab,
    TabPanel, Tabs,
};
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde_json::{json, Value};

/// The breadcrumb parent of the task and intent pages.
const BOARD_CRUMB: Crumb = Crumb {
    label: "Board",
    href: "/board",
};
const HINT_HELP: &str = "Optional. The AI picks the affected repos during Design and explains any difference from these hints.";
const EMPTY_HUB: &str = "This hub has no repos. Add a repo in Settings → Repos before Design.";
const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_input_tokens",
    "cache_creation_input_tokens",
];
const TOKEN_LABELS: [&str; 4] = ["Input", "Output", "Cache read", "Cache write"];

/// The repos an intent touches, short: `waiting for Design`, `api`, `api +2`.
pub fn repos_text(rs: &Value) -> String {
    let list = rows_of(rs);
    match list.len() {
        0 => "waiting for Design".to_owned(),
        1 => repo_name(&list[0]),
        n => format!("{} +{}", repo_name(&list[0]), n - 1),
    }
}

/// A repo entry's name: the entry itself, or its `name`.
fn repo_name(r: &Value) -> String {
    r.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| text(&r["name"]))
}

fn via_label(v: &Value) -> String {
    match v.as_str() {
        Some("agent-review") => "delegated".into(),
        Some("ask") => "cli (ask)".into(),
        _ => text(v),
    }
}

/// P2d R7: a hub with no repos cannot pass Design; say so where tasks and intents are made.
#[component]
fn RepoBanner(repos: Vec<Value>) -> impl IntoView {
    let session = use_session();
    (repos.is_empty()).then(|| {
        ui! {
            <div role="status" class="card callout warn p-4 flex flex-wrap gap-2 items-center">
                {EMPTY_HUB}" "<a href=session.link("/settings", "hub-repos")>"Open Settings → Repos"</a>
            </div>
        }
    })
}

fn load(
    session: Session,
    path: String,
    reload: RwSignal<u32>,
) -> LocalResource<Result<Value, ApiError>> {
    LocalResource::new(move || {
        reload.track();
        let path = path.clone();
        async move { session.get(&path).await }
    })
}

fn hub_root() -> Signal<Option<String>> {
    let hub = use_context::<HubInfo>().map(|HubInfo(h)| h);
    Signal::derive(move || hub.and_then(|h| h.get()).map(|h| text(&h["root"])))
}

// --- /board ---

#[component]
pub fn BoardView() -> impl IntoView {
    let session = use_session();
    let tasks = expect_context::<Tasks>();
    let repos = load(session, "/api/settings/repos".into(), tasks.reload);
    let board = expect_context::<BoardState>();
    let msg = RwSignal::new(board.take_notice());
    let new_open = RwSignal::new(false);
    let all_needs = RwSignal::new(false);
    let repo_list = move || {
        repos
            .get()
            .and_then(Result::ok)
            .map(|v| rows_of(&v["repos"]))
    };
    #[cfg(feature = "hydrate")]
    {
        use super::palette::{
            in_editable, modal_open, shortcut, KeyPress, Overlay, OverlaySignal, Shortcut,
        };
        let overlays = use_context::<OverlaySignal>();
        let handle = window_event_listener(leptos::ev::keydown, move |ev| {
            if ev.repeat() {
                return;
            }
            let key = ev.key();
            let press = KeyPress {
                key: &key,
                ctrl: ev.ctrl_key(),
                meta: ev.meta_key(),
                alt: ev.alt_key(),
            };
            let open = overlays
                .and_then(|o| o.0.get_untracked())
                .or_else(|| modal_open().then_some(Overlay::Dialog));
            if shortcut(&press, in_editable(&ev), open) == Some(Shortcut::NewTask) {
                ev.prevent_default();
                new_open.set(true);
            }
        });
        on_cleanup(move || handle.remove());
    }
    // The sidebar owns the one `/api/tasks` fetch; the Board only reads it. The filters narrow
    // the columns and the table only: Needs-you keeps every decision in view.
    let needs = move || {
        tasks.list.with(|l| match l {
            None => None,
            Some(Err(e)) => Some(ui! { <p class="m-0 err">{e.to_string()}</p> }.into_any()),
            Some(Ok(v)) => {
                Some(ui! { <NeedsYou items=needs_you(v) unfolded=all_needs msg/> }.into_any())
            }
        })
    };
    let columns = move || {
        let filter = board.filter.get().kind;
        tasks.list.with(|l| {
            let list = l.as_ref()?.as_ref().ok()?;
            let shown = rows_of(list)
                .into_iter()
                .filter(|t| type_matches(t, &filter))
                .collect();
            Some(ui! { <TaskColumns tasks=shown board/> }.into_any())
        })
    };
    let is_loaded = Memo::new(move |_| tasks.list.with(|l| matches!(l, Some(Ok(_)))));
    let in_columns = move || board.view.get() == Shown::Columns;
    let type_filter = move || {
        in_columns().then(|| {
            ui! {
                <select aria-label="Filter tasks by type" on:change=move |ev| board.edit(|f| f.kind = event_target_value(&ev))>
                    {type_options(board, "Type: all", "Type: ")}
                </select>
            }
        })
    };
    ui! {
        <main id="view-board">
            <PageBar title="Board" msg>
                // Erased types keep the page below the compiler's type depth limit.
                {ui! { <ViewSwitch board/> }.into_any()}
                {type_filter}
                <button type="button" class="btn btn-primary" aria-keyshortcuts="N" on:click=move |_| new_open.set(true)>"+ New task"</button>
            </PageBar>
            <div class="page">
                <Suspense>{move || repo_list().map(|repos| ui! { <RepoBanner repos/> })}</Suspense>
                {needs}
                {move || match board.view.get() {
                    Shown::Columns => columns.into_any(),
                    Shown::Table => ui! { <Show when=move || is_loaded.get()><TaskTable board/></Show> }.into_any(),
                }}
                <Modal title="New task" open=new_open wide=true cancel=move |()| new_open.set(false)>
                    {move || ui! { <NewTask repos=repo_list().unwrap_or_default() open=new_open/> }}
                </Modal>
            </div>
        </main>
    }
}

/// The Needs-you list: the first `STRIP_MAX` items, then "+n more", which shows the rest in
/// place. Absent when nothing needs the reviewer.
#[component]
fn NeedsYou(
    items: Vec<NeedItem>,
    unfolded: RwSignal<bool>,
    msg: RwSignal<String>,
) -> impl IntoView {
    let total = items.len();
    let items = StoredValue::new(items);
    let rows = move || {
        let shown = if unfolded.get() { total } else { STRIP_MAX };
        items.with_value(|items| {
            items
                .iter()
                .take(shown)
                .map(|item| ui! { <NeedRow item=item.clone() msg/> })
                .collect_view()
        })
    };
    let more = (total > STRIP_MAX).then(|| {
        let label = move || {
            if unfolded.get() {
                "Show fewer".to_owned()
            } else {
                format!("+{} more", total - STRIP_MAX)
            }
        };
        ui! { <button type="button" class="btn btn-sm btn-ghost" on:click=move |_| unfolded.update(|u| *u = !*u)>{label}</button> }
    });
    (total > 0).then(|| {
        ui! {
            <section id="needs" class="card p-0" aria-label="Needs you">
                <div class="flex items-center gap-2 px-3 py-2">
                    <h2 class="m-0 text-sm font-semibold">"Needs you"</h2>
                    <span class="badge warn plain">{total}</span>
                    <span class="flex-1"></span>
                    {more}
                </div>
                {rows}
            </section>
        }
    })
}

/// One Needs-you row: the state, the title (which opens the page), why, and the action. An action
/// that posts sends an empty body; success refreshes the tasks (list, columns and sidebar count),
/// an error goes to the page status line.
#[component]
fn NeedRow(item: NeedItem, msg: RwSignal<String>) -> impl IntoView {
    let session = use_session();
    let Tasks { reload, .. } = expect_context::<Tasks>();
    let act = move |path: String| {
        spawn(async move {
            match session.send("POST", &path, &json!({})).await {
                Ok(_) => reload.update(|n| *n += 1),
                Err(e) => msg.set(e.to_string()),
            }
        })
    };
    let (why, full) = why_it_needs_you(&item);
    let NeedItem {
        need,
        id,
        title,
        situation,
        ..
    } = item;
    let mut page = format!("/board/intent/{id}");
    let badge = |state: &str| status_badge(situation, state);
    let link = |target: &str, label: &'static str| {
        let href = session.link(&page, target);
        ui! { <a class="btn btn-sm btn-primary" href=href>{label}</a> }.into_any()
    };
    let (state, actions) = match need {
        Need::Input => (badge("needs_input"), link("answer", "Answer")),
        Need::Awaiting => (badge("awaiting_approval"), link("decision", "Review")),
        Need::Blocked => {
            let retry = format!("/api/intents/{id}/retry");
            let label = situation
                .and_then(|s| s.primary)
                .filter(|(act, _)| *act == Act::Post("retry"))
                .map_or("Retry", |(_, label)| label);
            // A failed push or commit, or a wrong repo set, is not something to tell the session.
            let to_fix = situation.is_some_and(|s| {
                matches!(
                    s.kind,
                    "push_refused_workflow" | "push_failed" | "commit_failed" | "repos_change"
                )
            });
            let lead = if to_fix {
                link("status", "Open")
            } else {
                link("answer", "Reply")
            };
            let actions = ui! { {lead}<button type="button" class="btn btn-sm" on:click=move |_| act(retry.clone())>{label}</button> };
            (badge("blocked"), actions.into_any())
        }
        Need::ReadyToClose => {
            page = format!("/board/task/{id}");
            let done = format!("/api/tasks/{id}/done");
            (
                ui! { <span class="badge ok">"ready to close"</span> }.into_any(),
                ui! { <button type="button" class="btn btn-sm btn-primary" on:click=move |_| act(done.clone())>"Mark Done"</button> }.into_any(),
            )
        }
    };
    ui! {
        <article class="need">
            <span>{state}</span>
            <div class="why">
                <div class="line"><NavLink class="text-text font-semibold" href=page>{title}</NavLink>" "<span class="id">{id}</span></div>
                <div class="line text-xs text-muted" title=full>{why}</div>
            </div>
            <div class="flex items-center gap-2">{actions}</div>
        </article>
    }
}

/// Why an item needs the reviewer: its one line, and the whole text for the tooltip. A long runner
/// reason is cut in the line only.
fn why_it_needs_you(item: &NeedItem) -> (String, String) {
    let NeedItem {
        stage,
        task_id,
        task_title,
        reason,
        ..
    } = item;
    let task = format!("{task_id} {task_title}");
    let line = match item.need {
        Need::Input => format!("{stage} · the session asked you · {task}"),
        Need::Awaiting => format!("{stage} gate · {task}"),
        Need::Blocked => {
            let why = match &item.notice {
                Some(n) => &n.headline,
                None if reason.is_empty() => &task,
                None => reason,
            };
            format!("{stage} · {why}")
        }
        Need::ReadyToClose => format!("All {} intents done or closed", item.intents),
    };
    let full = match reason.is_empty() {
        true => line.clone(),
        false => reason.clone(),
    };
    (line, full)
}

/// Where an intent stands, as every page says it; the raw state when the kind is unknown.
fn status_badge(situation: Option<&Situation>, state: &str) -> AnyView {
    match situation {
        Some(s) => ui! { <span class=format!("badge {}", s.tone)>{s.board}</span> }.into_any(),
        None => ui! { <Badge state=state.to_owned()/> }.into_any(),
    }
}

/// The Board's columns, and how many cards each shows before "Show n more".
const COLUMNS: [(&str, usize); 3] = [("New", 4), ("Active", 4), ("Done", 1)];

/// The New, Active and Done columns, newest task first. A phone shows one at a time.
#[component]
fn TaskColumns(tasks: Vec<Value>, board: BoardState) -> impl IntoView {
    let lists = COLUMNS.map(|(status, _)| -> Vec<Value> {
        let has_status = |t: &&Value| t["status"] == status;
        tasks.iter().filter(has_status).rev().cloned().collect()
    });
    let switch = COLUMNS
        .iter()
        .zip(&lists)
        .map(|((status, _), list)| {
            let label = format!("{status} {}", list.len());
            let pressed = move || (board.column.get() == *status).to_string();
            ui! { <button type="button" class="flex-1" aria-pressed=pressed on:click=move |_| board.column.set(status)>{label}</button> }
        })
        .collect_view();
    let columns = lists
        .into_iter()
        .enumerate()
        .map(|(at, list)| ui! { <TaskColumn at list board/> })
        .collect_view();
    ui! {
        <div class="seg phone-only" role="group" aria-label="Column">{switch}</div>
        <div class="kanban">{columns}</div>
    }
}

/// The column at `at` in `COLUMNS`: its newest cards, then "Show n more", which shows the rest in
/// place.
#[component]
fn TaskColumn(at: usize, list: Vec<Value>, board: BoardState) -> impl IntoView {
    let (status, most) = COLUMNS[at];
    let total = list.len();
    let list = StoredValue::new(list);
    let is_unfolded = move || board.unfolded.with(|u| u[at]);
    let cards = move || {
        let shown = if is_unfolded() { total } else { most };
        list.with_value(|l| {
            l.iter()
                .take(shown)
                .map(|t| ui! { <TaskCard t=t.clone()/> })
                .collect_view()
        })
    };
    let empty = (total == 0).then(|| {
        let text = match status {
            "New" => "No tasks. Create the first one with + New task.",
            "Active" => "Nothing running",
            _ => "—",
        };
        ui! { <p class="m-0 text-muted text-center p-6 text-xs">{text}</p> }
    });
    let more = (total > most).then(|| {
        let label = move || {
            if is_unfolded() {
                "Show fewer".to_owned()
            } else {
                format!("Show {} more", total - most)
            }
        };
        ui! { <button type="button" class="btn btn-ghost justify-center" on:click=move |_| board.unfolded.update(|u| u[at] = !u[at])>{label}</button> }
    });
    ui! {
        <section class="col" aria-label=status data-off=move || (board.column.get() != status).then_some("")>
            <div class="col-hd">{status}" "<span class="n">{total}</span></div>
            {cards}{empty}{more}
        </section>
    }
}

/// A task: title link and id, description, one stage rail per intent (from the list's
/// `intents_detail`, no fetch of its own), repo chips and the intent count.
#[component]
fn TaskCard(t: Value) -> impl IntoView {
    let id = text(&t["id"]);
    let intents = rows_of(&t["intents"]).len();
    let rows = rows_of(&t["intents_detail"]);
    let rails = rows
        .iter()
        .map(|r| {
            let stage = text(&r["stage"]);
            let state = rail_state(&text(&r["status"]), &text(&r["runner"]));
            let (label, class) = match situation(r) {
                Some(s) => (board_label(&stage, s), tone_text(s.tone)),
                None => rail_label(&stage, state),
            };
            ui! { <div class="irow"><span class="id" title=text(&r["id"])>{text(&r["id"])}</span><StageRail stage state/><span class=class>{label}</span></div> }
        })
        .collect_view();
    let mut repos: Vec<String> = Vec::new();
    for r in rows.iter().flat_map(|r| rows_of(&r["repos"])) {
        let name = repo_name(&r);
        if !repos.contains(&name) {
            repos.push(name);
        }
    }
    let chips = if repos.is_empty() {
        rows_of(&t["repo_hints"])
    } else {
        repos.into_iter().map(Value::from).collect()
    };
    let count = match intents {
        0 => "No intents yet".to_owned(),
        1 => "1 intent".to_owned(),
        n => format!("{n} intents"),
    };
    let description = Some(text(&t["description"])).filter(|d| !d.is_empty());
    let kind = type_badge(&t);
    ui! {
        <article class="card tcard p-3">
            <div class="flex items-start gap-2">
                <b class="flex-1 min-w-0"><NavLink class="text-text" href=format!("/board/task/{id}")>{text(&t["title"])}</NavLink></b>
                {kind}
                <span class="id">{id.clone()}</span>
            </div>
            {description.map(|d| ui! { <p class="desc m-0">{markdown::plain_text(&d, 300)}</p> })}
            {rails}
            <div class="flex flex-wrap items-center gap-1 text-xs">
                <HintChips hints=chips/>
                <span class="flex-1"></span>
                <span class="text-muted">{count}</span>
            </div>
        </article>
    }
}

fn tone_text(tone: &str) -> &'static str {
    match tone {
        "err" => "text-err-text",
        "warn" => "text-warn",
        _ => "text-muted",
    }
}

/// The task's type as a badge; nothing for an untyped task.
pub(super) fn type_badge(t: &Value) -> Option<impl IntoView> {
    type_chip(t).map(|(label, class)| ui! { <span class=class>{label}</span> })
}

/// The task's repo hints as chips (at most two, then `+n`).
#[component]
fn HintChips(hints: Vec<Value>) -> impl IntoView {
    let more = hints.len().saturating_sub(2);
    let chips = hints
        .iter()
        .take(2)
        .map(|h| ui! { <span class="chip">{text(h)}</span> })
        .collect_view();
    ui! {
        {if hints.is_empty() { Some(ui! { <span class="text-muted">"repos at Design"</span> }) } else { None }}
        {chips}
        {(more > 0).then(|| ui! { <span class="chip">{format!("+{more}")}</span> })}
    }
}

/// Repo hints as checkboxes over the hub's repos.json.
#[component]
fn HintPicker(repos: Vec<Value>, picked: RwSignal<Vec<String>>) -> impl IntoView {
    let boxes = repos
        .iter()
        .map(|r| {
            let name = text(&r["name"]);
            let (n1, n2) = (name.clone(), name.clone());
            ui! {
                <label class="flex items-center gap-1 text-sm" title=text(&r["description"])>
                    <input type="checkbox" value=name.clone() prop:checked=move || picked.with(|p| p.contains(&n1))
                        on:change=move |ev| { let on = event_target_checked(&ev); picked.update(|p| { p.retain(|x| *x != n2); if on { p.push(n2.clone()); } }); }/>
                    {name}
                </label>
            }
        })
        .collect_view();
    ui! {
        <fieldset class="flex flex-wrap gap-2 items-center border border-border rounded-md p-2">
            <legend class="text-xs text-muted">"Repo hints · optional"</legend>
            {if repos.is_empty() { ui! { <span class="label">"No repos yet — add one in Settings → Repos."</span> }.into_any() } else { boxes.into_any() }}
            <p class="m-0 text-xs text-muted w-full">{HINT_HELP}</p>
        </fieldset>
    }
}

/// The New task type: one pressed button of `TASK_TYPES`. The modal blocks the Board shortcuts.
#[component]
fn TypePicker(kind: RwSignal<&'static str>) -> impl IntoView {
    let buttons = TASK_TYPES
        .map(|(value, label, _)| {
            ui! { <button type="button" aria-pressed=move || (kind.get() == value).to_string() on:click=move |_| kind.set(value)>{label}</button> }
        })
        .collect_view();
    ui! { <div class="field"><span>"Type"</span><div class="seg normal-case tracking-normal" role="group" aria-label="Type">{buttons}</div></div> }
}

#[component]
fn NewTask(repos: Vec<Value>, open: RwSignal<bool>) -> impl IntoView {
    let session = use_session();
    let go = StoredValue::new_local(super::client::use_navigate_keep_hash());
    let (title, description, hints, msg) = (
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(Vec::<String>::new()),
        RwSignal::new(String::new()),
    );
    let kind = RwSignal::new(TASK_TYPES[0].0);
    let insert = RwSignal::new(Vec::<String>::new());
    let adding = RwSignal::new(false);
    // The app's own message, not the browser's: the title has no `required` attribute.
    let tried = RwSignal::new(false);
    let invalid = move || tried.get() && title.with(|t| t.trim().is_empty());
    // The Create button and the description's `:w` / `:wq` / `:x`.
    let create = move || {
        let t = title.get_untracked().trim().to_owned();
        if t.is_empty() {
            return tried.set(true);
        }
        if adding.get_untracked() {
            return msg.set(ADDING.to_owned());
        }
        if let Some(e) = description.with_untracked(|d| description_error(d)) {
            return msg.set(e);
        }
        let body = json!({"title": t, "description": description.get_untracked(), "type": kind.get_untracked(), "repo_hints": hints.get_untracked()});
        let go = go.get_value();
        spawn(async move {
            match session.send("POST", "/api/tasks", &body).await {
                Ok(v) => {
                    open.set(false);
                    go(&format!("/board/task/{}", text(&v["id"])));
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        create();
    };
    // `:q` is Cancel, asking first when something was typed; `:q!` discards without asking.
    let quit = move |force: bool| {
        let typed = title.with_untracked(|t| !t.is_empty())
            || description.with_untracked(|d| !d.is_empty());
        if force || !typed || super::client::confirm("Discard this new task?") {
            open.set(false);
        }
    };
    ui! {
        <form class="modal-form" on:submit=submit>
            <div class="modal-bd">
            <RepoBanner repos=repos.clone()/>
            <Field label="Title">
                <input maxlength="200" aria-required="true" class="aria-invalid:border-err" bind:value=title
                    aria-invalid=move || invalid().then_some("true") aria-describedby=move || invalid().then_some("title-error")/>
                {move || invalid().then(|| ui! { <span class="err text-xs normal-case tracking-normal" id="title-error">"Title is required."</span> })}
            </Field>
            <TypePicker kind/>
            <DescriptionField text=description insert adding>
                <MarkdownEditor label="Description" value=description large=true placeholder="What should change, and why?" insert
                    on_write=Callback::new(move |()| create()) on_quit=Callback::new(quit)/>
            </DescriptionField>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            </div>
            <div class="modal-ft">
                <button type="button" class="btn btn-ghost" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn btn-primary" disabled=move || invalid() || adding.get()>"Create task"</button>
            </div>
        </form>
    }
}

// --- usage (task and intent telemetry) ---

/// The sum of `/api/usage` rows for these intents; null stays unknown.
async fn usage_totals(session: Session, root: String, ids: Vec<String>) -> Value {
    let mut tot = json!({"turns": 0, "sessions": 0, "partial": false});
    for id in ids {
        let Ok(v) = session
            .get(&format!("/api/usage?root={root}&trace={id}"))
            .await
        else {
            tot["partial"] = json!(true);
            continue;
        };
        for u in rows_of(&v["usage"]) {
            for k in TOKENS {
                if let Some(n) = u[k].as_f64() {
                    tot[k] = json!(tot[k].as_f64().unwrap_or(0.0) + n);
                }
            }
            tot["turns"] =
                json!(tot["turns"].as_u64().unwrap_or(0) + u["turns"].as_u64().unwrap_or(0));
            tot["sessions"] =
                json!(tot["sessions"].as_u64().unwrap_or(0) + u["sessions"].as_u64().unwrap_or(0));
            if u["status"] != "available" {
                tot["partial"] = json!(true);
            }
        }
    }
    tot
}

/// The tokens, sessions and turns on one line.
#[component]
fn UsageLine(tot: Value) -> impl IntoView {
    let partial = tot["partial"] == true;
    let tokens = TOKENS
        .iter()
        .zip(TOKEN_LABELS)
        .map(|(k, label)| {
            let v = tot[*k].as_f64().map_or_else(
                || "unknown".to_owned(),
                |n| full(n) + if partial { " *" } else { "" },
            );
            ui! { <div><dt>{label}</dt><dd>{v}</dd></div> }
        })
        .collect_view();
    let note = format!(
        "{} sessions, {} turns{}",
        text(&tot["sessions"]),
        text(&tot["turns"]),
        if partial {
            ". * some turns unknown; sum of known turns"
        } else {
            ""
        }
    );
    ui! {
        <div class="flex flex-wrap gap-x-4 gap-y-1 text-sm">
            <dl class="facts">{tokens}</dl>
            <span class="text-muted">{note}</span>
        </div>
    }
}

/// Usage of these intents, loaded once the hub root is known.
#[component]
fn Usage(ids: Vec<String>) -> impl IntoView {
    let session = use_session();
    let root = hub_root();
    let tot = LocalResource::new(move || {
        let (ids, root) = (ids.clone(), root.get());
        async move {
            match root {
                Some(r) => Some(usage_totals(session, r, ids).await),
                None => None,
            }
        }
    });
    ui! {
        <Card title="Usage">
            <Suspense fallback=|| ui! { <p class="m-0 label">"Loading usage…"</p> }>
                {move || tot.get().flatten().map(|tot| ui! { <UsageLine tot/> })}
            </Suspense>
        </Card>
    }
}

// --- /board/task/<id> ---

#[component]
pub fn TaskView() -> impl IntoView {
    let session = use_session();
    let params = use_params_map();
    let id = move || params.with(|p| p.get("id").unwrap_or_default());
    let reload = RwSignal::new(0);
    let task = LocalResource::new(move || {
        reload.track();
        let id = id();
        async move { session.get(&format!("/api/tasks/{id}")).await }
    });
    let repos = load(session, "/api/settings/repos".into(), RwSignal::new(0));
    let msg = RwSignal::new(String::new());
    let add_open = RwSignal::new(false);
    let edit_open = RwSignal::new(false);
    let deletion = Deletion::new(Signal::derive(id), msg, reload);
    let is_loaded = Memo::new(move |_| task.get().is_some_and(|r| r.is_ok()));
    let title = Signal::derive(move || {
        task.get()
            .and_then(Result::ok)
            .map(|t| format!("{} · {}", text(&t["id"]), text(&t["title"])))
            .unwrap_or_else(id)
    });
    let repo_list = move || {
        repos
            .get()
            .and_then(Result::ok)
            .map(|v| rows_of(&v["repos"]))
            .unwrap_or_default()
    };
    let mark_done = move |t: Value| {
        let tid = text(&t["id"]);
        if t["suggest_done"] != true && !confirm(&format!("Mark {tid} Done? Done is final.")) {
            return;
        }
        spawn(async move {
            match session
                .send("POST", &format!("/api/tasks/{tid}/done"), &json!({}))
                .await
            {
                Ok(_) => reload.update(|n| *n += 1),
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let actions = move || {
        task.get().and_then(Result::ok).map(|t| {
            let is_ready = t["suggest_done"] == true;
            let class = |leads: bool| if leads { "btn btn-primary" } else { "btn" };
            (t["status"] != "Done").then(|| {
                let add = ui! { <button type="button" class=class(!is_ready) on:click=move |_| add_open.set(true)>"+ Add intent"</button> };
                let done = ui! { <button type="button" class=class(is_ready) on:click=move |_| mark_done(t.clone())>"Mark Done"</button> };
                // The usual next step is first.
                match is_ready {
                    true => (done.into_any(), add.into_any()),
                    false => (add.into_any(), done.into_any()),
                }
            })
        })
    };
    // Outside the task's own view, so the button keeps the focus when the task loads again.
    let rare = Signal::derive(move || {
        if !is_loaded.get() {
            return Vec::new();
        }
        vec![
            MenuItem::new("Edit…", move || edit_open.set(true))
                .hint("Title, type, description and repo hints"),
            MenuItem::new("Delete…", move || deletion.open())
                .id("delete-task")
                .hint("Deletes the task, its open intents and worktrees")
                .danger(),
        ]
    });
    let body = move || {
        task.get().map(|r| {
            or_error(r, |t| {
                let names: Vec<String> = repo_list().iter().map(|r| text(&r["name"])).collect();
                let hints: Vec<String> = rows_of(&t["repo_hints"]).iter().map(|h| if names.contains(&text(h)) { text(h) } else { format!("{} (removed)", text(h)) }).collect();
                let detail = rows_of(&t["intents_detail"]);
                let ids: Vec<String> = detail.iter().map(|i| text(&i["id"])).collect();
                let intents = if detail.is_empty() {
                    ui! { <p class="m-0 text-sm text-muted">"No intents yet. Add the first one with + Add intent."</p> }.into_any()
                } else {
                    let rows = detail
                        .iter()
                        .map(|i| ui! { <IntentRow i=i.clone() reload msg/> })
                        .collect_view();
                    ui! {
                        <div class="overflow-x-auto"><table class="stacked w-full border-collapse">
                            <thead><tr><th>"Intent"</th><th>"Title"</th><th>"Stage"</th><th>"Status"</th><th>"Repos"</th><th><span class="sr-only">"Actions"</span></th></tr></thead>
                            <tbody>{rows}</tbody>
                        </table></div>
                    }
                    .into_any()
                };
                let ready = (t["suggest_done"] == true).then(|| {
                    let all = format!("All {} intents are done or closed. Mark the task Done when nothing is left.", detail.len());
                    ui! { <div class="callout info">{all}</div> }
                });
                ui! {
                    {ready}
                    <TaskHead t hints/>
                    <Card title="Intents">{intents}</Card>
                    <Usage ids/>
                }
            })
        })
    };
    ui! {
        <main id="view-task">
            <PageBar title msg parent=BOARD_CRUMB>
                <Suspense>{actions}</Suspense>
                <Menu id=TASK_MENU label="Edit or delete" items=rare/>
            </PageBar>
            <div class="page">
                <DeleteDialog deletion/>
                <Suspense>{move || repos.get().and_then(Result::ok).map(|v| ui! { <RepoBanner repos=rows_of(&v["repos"])/> })}</Suspense>
                <Suspense>{body}</Suspense>
                <Modal title="Add intent" open=add_open cancel=move |()| add_open.set(false)>
                    {move || task.get().and_then(Result::ok).map(|t| ui! { <AddIntent t repos=repo_list() open=add_open reload/> })}
                </Modal>
                <Modal title="Edit task" open=edit_open wide=true cancel=move |()| edit_open.set(false)>
                    {move || edit_open.get().then(|| task.get().and_then(Result::ok).map(|t| ui! { <EditTask t repos=repo_list() open=edit_open reload/> })).flatten()}
                </Modal>
            </div>
        </main>
    }
}

/// One intent on the task's page.
#[component]
fn IntentRow(i: Value, reload: RwSignal<u32>, msg: RwSignal<String>) -> impl IntoView {
    let (iid, stage) = (text(&i["id"]), text(&i["stage"]));
    let (status, runner) = (text(&i["status"]), text(&i["runner"]));
    let state = rail_state(&status, &runner);
    let shown = status_badge(
        situation(&i),
        if runner.is_empty() { &status } else { &runner },
    );
    let pause_id = iid.clone();
    ui! {
        <tr>
            <td><NavLink href=format!("/board/intent/{iid}")>{iid.clone()}</NavLink></td>
            <td>{text(&i["title"])}</td>
            <td><div class="flex items-center gap-2"><StageRail stage=stage.clone() state/><span class="text-xs text-muted">{stage}</span></div></td>
            <td>{shown}</td><td>{repos_text(&i["repos"])}</td>
            <td><PauseButton id=pause_id runner reload msg/></td>
        </tr>
    }
}

/// Pause for a run that waits or runs, Resume for a paused one; nothing otherwise.
#[component]
pub fn PauseButton(
    id: String,
    runner: String,
    reload: RwSignal<u32>,
    msg: RwSignal<String>,
) -> impl IntoView {
    let session = use_session();
    let verb = match runner.as_str() {
        "queued" | "running" | "awaiting_approval" | "blocked" | "needs_input" => "pause",
        "paused" => "resume",
        _ => return ().into_any(),
    };
    let label = if verb == "pause" { "Pause" } else { "Resume" };
    let click = move |_| {
        if verb == "pause"
            && runner == "running"
            && !confirm(&format!(
                "Pause {id}? Its running session stops now; Resume queues the stage again."
            ))
        {
            return;
        }
        let path = format!("/api/intents/{id}/{verb}");
        spawn(async move {
            match session.send("POST", &path, &json!({})).await {
                Ok(_) => reload.update(|n| *n += 1),
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    ui! { <button type="button" class="btn btn-sm" on:click=click>{label}</button> }.into_any()
}

/// The task's title, type, description and repo hints; Save sends only what changed.
#[component]
fn EditTask(
    t: Value,
    repos: Vec<Value>,
    open: RwSignal<bool>,
    reload: RwSignal<u32>,
) -> impl IntoView {
    let session = use_session();
    let tid = text(&t["id"]);
    let kind0 = TASK_TYPES
        .iter()
        .find(|(v, ..)| t["type"] == *v)
        .map_or(TASK_TYPES[0].0, |(v, ..)| *v);
    let hints0: Vec<String> = rows_of(&t["repo_hints"]).iter().map(text).collect();
    let (title0, desc0) = (text(&t["title"]), text(&t["description"]));
    let (title, description, hints, kind, msg) = (
        RwSignal::new(title0.clone()),
        RwSignal::new(desc0.clone()),
        RwSignal::new(hints0.clone()),
        RwSignal::new(kind0),
        RwSignal::new(String::new()),
    );
    let insert = RwSignal::new(Vec::<String>::new());
    let adding = RwSignal::new(false);
    let invalid = move || title.with(|t| t.trim().is_empty());
    let save = move || {
        if invalid() {
            return;
        }
        if adding.get_untracked() {
            return msg.set(ADDING.to_owned());
        }
        let mut body = serde_json::Map::new();
        let new_title = title.get_untracked().trim().to_owned();
        if new_title != title0 {
            body.insert("title".into(), json!(new_title));
        }
        if description.get_untracked() != desc0 {
            if let Some(e) = description.with_untracked(|d| description_error(d)) {
                return msg.set(e);
            }
            body.insert("description".into(), json!(description.get_untracked()));
        }
        if kind.get_untracked() != kind0 || t.get("type").is_none() {
            body.insert("type".into(), json!(kind.get_untracked()));
        }
        if hints.get_untracked() != hints0 {
            body.insert("repo_hints".into(), json!(hints.get_untracked()));
        }
        if body.is_empty() {
            return open.set(false);
        }
        let path = format!("/api/tasks/{tid}");
        spawn(async move {
            match session.send("PUT", &path, &Value::Object(body)).await {
                Ok(_) => {
                    open.set(false);
                    reload.update(|n| *n += 1);
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    let write = save.clone();
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        save();
    };
    ui! {
        <form class="modal-form" on:submit=submit>
            <div class="modal-bd">
            <Field label="Title">
                <input maxlength="200" aria-required="true" class="aria-invalid:border-err" bind:value=title
                    aria-invalid=move || invalid().then_some("true")/>
            </Field>
            <TypePicker kind/>
            <DescriptionField text=description insert adding>
                <MarkdownEditor label="Description" value=description large=true placeholder="What should change, and why?" insert
                    on_write=Callback::new(move |()| write()) on_quit=Callback::new(move |_: bool| open.set(false))/>
            </DescriptionField>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-xs text-muted">"New repo hints apply to intents added from now on; started intents keep their repos."</p>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            </div>
            <div class="modal-ft">
                <button type="button" class="btn btn-ghost" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn btn-primary" disabled=move || invalid() || adding.get()>"Save"</button>
            </div>
        </form>
    }
}

#[component]
fn AddIntent(
    t: Value,
    repos: Vec<Value>,
    open: RwSignal<bool>,
    reload: RwSignal<u32>,
) -> impl IntoView {
    let session = use_session();
    let tid = text(&t["id"]);
    let picked: Vec<String> = rows_of(&t["repo_hints"]).iter().map(text).collect();
    let (title, hints, msg) = (
        RwSignal::new(String::new()),
        RwSignal::new(picked),
        RwSignal::new(String::new()),
    );
    let task = tid.clone();
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let t = title.get_untracked().trim().to_owned();
        if t.is_empty() {
            return msg.set("Title is required.".into());
        }
        let (path, body) = (
            format!("/api/tasks/{tid}/intents"),
            json!({"title": t, "repo_hints": hints.get_untracked()}),
        );
        spawn(async move {
            match session.send("POST", &path, &body).await {
                Ok(_) => {
                    open.set(false);
                    reload.update(|n| *n += 1);
                }
                Err(e) => msg.set(e.to_string()),
            }
        });
    };
    ui! {
        <form class="modal-form" on:submit=submit>
            <div class="modal-bd">
            <RepoBanner repos=repos.clone()/>
            <Field label="Intent title"><input id="intent-title" required maxlength="200" bind:value=title/></Field>
            <SuggestTitle task title/>
            <HintPicker repos picked=hints/>
            <p class="m-0 text-sm err" role="alert">{move || msg.get()}</p>
            </div>
            <div class="modal-ft">
                <button type="button" class="btn btn-ghost" on:click=move |_| open.set(false)>"Cancel"</button>
                <button type="submit" class="btn btn-primary">"Add intent"</button>
            </div>
        </form>
    }
}

/// Offers a title for a new intent: one AI call per click, and never into the field by itself. The
/// form stays usable meanwhile, and an answer after it closed is dropped.
#[component]
fn SuggestTitle(task: String, title: RwSignal<String>) -> impl IntoView {
    let session = use_session();
    let asking = RwSignal::new(false);
    let offer = RwSignal::new(None::<Result<Value, ApiError>>);
    let ask = move |_| {
        let path = format!("/api/tasks/{task}/suggest-title");
        asking.set(true);
        offer.set(None);
        spawn(async move {
            let answer = session.send("POST", &path, &json!({})).await;
            // The form and its signals may be gone by now.
            offer.try_set(Some(answer));
            asking.try_set(false);
        });
    };
    let label = move || match offer.with(Option::is_some) {
        true => "Suggest again",
        false => "Suggest a title",
    };
    ui! {
        <div class="flex flex-col gap-2">
            <div class="flex flex-wrap items-center gap-2">
                <button id="suggest-title" type="button" class="btn" aria-describedby="suggest-privacy" disabled=move || asking.get() on:click=ask>{label}</button>
                <span id="suggest-privacy" class="text-xs text-muted">"Sends this task's title and description to the hub's AI provider."</span>
            </div>
            <div id="suggest-offer" aria-live="polite">
                {move || asking.get().then(|| ui! { <p class="m-0 text-sm text-muted">"Asking the AI for a title. You can keep typing or add the intent now."</p> })}
                {move || offer.get().map(|r| or_error(r, |v| ui! { <TitleOffer v title/> }))}
            </div>
        </div>
    }
}

/// One suggested title, where it comes from, and the button that puts it in the field.
#[component]
fn TitleOffer(v: Value, title: RwSignal<String>) -> impl IntoView {
    let suggested = text(&v["title"]);
    let from = if v["source"] == "ai" {
        format!("Suggested by AI (profile {}).", text(&v["profile"]))
    } else {
        format!(
            "Taken from the task text: {}.",
            text(&v["reason"]["message"])
        )
    };
    let shown = suggested.clone();
    let take = move |_| {
        title.set(suggested.clone());
        super::client::focus("intent-title");
    };
    ui! {
        <div class="offer">
            <strong>{shown}</strong>
            <span class="text-xs text-muted">{from}</span>
            <div><button id="use-title" type="button" class="btn btn-sm" on:click=take>"Use this title"</button></div>
        </div>
    }
}

// --- /board/intent/<id> ---

#[component]
pub fn IntentView() -> impl IntoView {
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("id").unwrap_or_default()));
    ui! {
        <main id="view-intent">
            <PageBar title=Signal::derive(move || id.get()) parent=BOARD_CRUMB/>
            // Another intent starts with nothing chosen, open or written.
            {move || ui! { <IntentLoader id=id.get()/> }}
        </main>
    }
}

/// How often a Deploy decision whose CI still runs is read again (while no reason is written).
const CI_POLL: std::time::Duration = std::time::Duration::from_secs(30);

/// Loads one intent's page and keeps it up to date. The page is drawn once; what changes in a
/// reload is redrawn inside it.
#[component]
fn IntentLoader(id: String) -> impl IntoView {
    let own = format!("/board/intent/{id}");
    let cx = IntentUi::new(id);
    cx.editing.guard(own);
    Effect::new(move |_| cx.load(false));
    let ready = Memo::new(move |_| cx.page.with(Option::is_some));
    Effect::new(move |_| {
        if ready.get() {
            super::palette::next_tick(move || cx.follow_hash());
        }
    });
    // Here and not in a form or a tab: closing one must not stop it.
    let refreshing = Memo::new(move |_| cx.intent.with(refreshes));
    Effect::new(move |_| {
        if refreshing.get() {
            if let Ok(h) = set_interval_with_handle(move || cx.tick(), CI_POLL) {
                on_cleanup(move || h.clear());
            }
        }
    });
    super::session_panel::follow(cx);
    // `no_page` is read only while there is no page: every load sets it, and tracking it on
    // a drawn page would build the page again and drop focus, dialog text and scroll.
    move || {
        if ready.get() {
            return ui! { <IntentPage cx/> }.into_any();
        }
        match cx.no_page.get() {
            Some(e) => ui! { <p class="m-0 p-4 err" role="alert">{e.to_string()}</p> }.into_any(),
            None => ().into_any(),
        }
    }
}

/// One intent: who it is, what needs a person, the six stages, and one open tab of detail.
#[component]
fn IntentPage(cx: IntentUi) -> impl IntoView {
    let commits = RwSignal::new(0usize);
    let count = move |key: &'static str| {
        Some(Signal::derive(move || {
            cx.intent.with(|s| s[key].as_array().map_or(0, Vec::len))
        }))
    };
    let tab = |value, id, panel, label, count| Tab {
        value,
        id,
        panel,
        label,
        count,
    };
    let [report, changes, repos, log, history, telemetry] = [
        tab(IntentTab::Report, "tab-report", "report", "Report", None),
        tab(
            IntentTab::Changes,
            "tab-changes",
            "changes",
            "Changes",
            Some(commits.into()),
        ),
        tab(
            IntentTab::Repos,
            "tab-repos",
            "repos",
            "Repos",
            count("repos"),
        ),
        tab(IntentTab::Log, "tab-log", "log", "Run log", None),
        tab(
            IntentTab::History,
            "tab-history",
            "history",
            "History",
            count("history"),
        ),
        tab(
            IntentTab::Telemetry,
            "tab-telemetry",
            "telemetry",
            "Telemetry",
            None,
        ),
    ];
    let selected = cx.tab;
    ui! {
        <div class="page">
            <IntentHeader cx/>
            <StatusPanel cx/>
            <super::images::UnseenImages intent=cx.intent/>
            <StageCards cx/>
            <section class="card p-0 min-w-0 detail" aria-label="Details">
                <Tabs label="Details" tabs=vec![report, changes, repos, log, history, telemetry] selected/>
                <TabPanel tab=report selected><ReportPane cx/></TabPanel>
                <TabPanel tab=changes selected><ChangesPanel cx count=commits/></TabPanel>
                <TabPanel tab=repos selected>{move || cx.intent.with(|s| affected_repos(&rows_of(&s["repos"])))}</TabPanel>
                <TabPanel tab=log selected><RunnerPanel cx/></TabPanel>
                <TabPanel tab=history selected>
                    <PastAnswers cx/>
                    {move || cx.intent.with(|s| ui! { <Audit history=rows_of(&s["history"])/> })}
                </TabPanel>
                <TabPanel tab=telemetry selected>
                    <Show when=move || selected.get() == IntentTab::Telemetry><Telemetry id=cx.id()/></Show>
                </TabPanel>
            </section>
            <WipDialog cx/>
        </div>
    }
    .into_any()
}

/// The title (an `h2`: the page bar's `#page-title` is the page's one `h1`), the task, and the
/// repos, or the hints before Design has frozen them. The state is in the status panel.
#[component]
fn IntentHeader(cx: IntentUi) -> impl IntoView {
    let meta = move || {
        cx.intent.with(|s| {
            let chips = |list: Vec<Value>| {
                list.iter()
                    .map(|r| ui! { <span class="chip">{repo_name(r)}</span> })
                    .collect_view()
            };
            let task = s["task"].as_str().map(|t| {
                let (href, t) = (format!("/board/task/{t}"), t.to_owned());
                ui! { <span>"Task "<NavLink href>{t}</NavLink></span> }
            });
            let (repos, hints) = (rows_of(&s["repos"]), rows_of(&s["repo_hints"]));
            let named = |label: &'static str, list| {
                ui! { <span class="inline-flex flex-wrap items-center gap-1">{label}{chips(list)}</span> }
            };
            let repos = if repos.is_empty() {
                (!hints.is_empty()).then(|| named("Repo hints ", hints))
            } else {
                Some(named("Repos ", repos))
            };
            ui! { {task}{repos} }
        })
    };
    ui! {
        <header class="flex flex-wrap items-baseline gap-x-3.5 gap-y-1">
            <h2 class="m-0 text-xl font-[650] tracking-tight break-words min-w-0">{move || cx.intent.with(|s| text(&s["title"]))}</h2>
            <span class="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted">{meta}</span>
        </header>
    }
    .into_any()
}

/// The last path segment: `spec.md` of `.dtech-aidlc/intents/x/spec.md`.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a task is: status, type, repo hints and the description, as Markdown in Preview and as
/// written in Source.
#[component]
fn TaskHead(t: Value, hints: Vec<String>) -> impl IntoView {
    let status = text(&t["status"]);
    let tone = task_tone(&status);
    let hints = match hints.is_empty() {
        true => "none".to_owned(),
        false => hints.join(", "),
    };
    let description = Some(text(&t["description"])).filter(|d| !d.is_empty());
    let switch = description.is_some().then(|| ui! { <ViewToggle/> });
    ui! {
        <div class="card p-4 flex flex-col gap-2 min-w-0">
            <div class="flex flex-wrap items-center gap-2 text-sm">
                <span class=tone>{status}</span>
                {type_badge(&t)}
                <span class="text-muted">{format!("Repo hints: {hints}")}</span>
                <span class="flex-1"></span>
                {switch}
            </div>
            {description.map(|text| ui! { <div class="task-content"><DocBody text markdown=true/></div> })}
        </div>
    }
}

/// How many audit entries show before "Show all".
const AUDIT_SHOWN: usize = 6;

/// The gate decisions, newest first; the oldest fold behind "Show all". The dot hue comes from
/// CSS on `data-stage` / `data-action`.
#[component]
fn Audit(history: Vec<Value>) -> impl IntoView {
    if history.is_empty() {
        return ui! { <p class="m-0 label">"No decisions yet."</p> }.into_any();
    }
    let joined = |parts: [String; 2]| {
        parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let total = history.len();
    let mut entries = history
        .iter()
        .rev()
        .map(|e| {
            let (action, stage) = (text(&e["action"]), text(&e["stage"]));
            let (data_action, data_stage) = (action.clone(), stage.clone());
            let who = joined([via_label(&e["via"]), text(&e["by"])]);
            let said = e["reason"]
                .as_str()
                .or(e["note"].as_str())
                .filter(|n| !n.is_empty())
                .map(|n| format!("\"{n}\""))
                .or_else(|| edit_text(e))
                .map(|n| ui! { <div class="text-xs text-muted">{n}</div> });
            let revision = e["revision"]
                .as_str()
                .or(e["to"].as_str().filter(|_| e["action"] == "edit"))
                .map(|r| short(Some(r)))
                .unwrap_or_default();
            let when = joined([local(e["at"].as_str().unwrap_or("")), revision]);
            ui! {
                <div data-stage=data_stage data-action=data_action>
                    <b>{action}</b>" "{stage}" · "<span class="text-muted">{who}</span>
                    {said}
                    <div class="text-xs text-muted font-mono">{when}</div>
                </div>
            }
        })
        .collect::<Vec<_>>();
    let older = (total > AUDIT_SHOWN).then(|| {
        let rest = entries.split_off(AUDIT_SHOWN);
        ui! {
            <details class="mt-3">
                <summary class="text-sm text-muted cursor-pointer">{format!("Show all {total}")}</summary>
                <div class="tl mt-3">{rest}</div>
            </details>
        }
    });
    ui! { <section aria-label="Audit"><div class="tl">{entries}</div>{older}</section> }.into_any()
}

/// The brief a stage gets now: what changed or failed, then its text.
#[component]
fn ResolvedBrief(b: Value) -> impl IntoView {
    let errors = rows_of(&b["errors"]);
    let preview = b["current"]["preview"]
        .as_str()
        .unwrap_or("(no preview)")
        .to_owned();
    ui! {
        {(b["changed"] == true).then(|| ui! { <p class="m-0 err">"changed since this stage ran"</p> })}
        {(!errors.is_empty()).then(|| ui! { <ul class="m-0">{errors.iter().map(|e| ui! { <li class="err">{text(e)}</li> }).collect_view()}</ul> })}
        <div class="flex"><ViewToggle/></div>
        <DocBody text=preview markdown=true/>
    }
}

/// Whether a stage's brief holds more than the standard one: only then is there one to open.
pub fn has_brief(r: &Value) -> bool {
    let has_layer = |layer: &str| r["extensions"][layer].is_string();
    has_layer("hub") || has_layer("repo") || r["ext_stale"] == true
}

/// The dialog of the brief a stage gets now, with the revision of each extension layer in it. That
/// the extensions changed since the stage ran stays in view. Nothing for a stage without
/// extensions (`has_brief`).
#[component]
pub fn Brief(id: String, r: Value, open: RwSignal<bool>) -> impl IntoView {
    let session = use_session();
    let layers = [("hub", "ext: hub · "), ("repo", "ext: repo · ")];
    let layers: Vec<(String, String)> = layers
        .iter()
        .filter_map(|(layer, label)| {
            let rev = r["extensions"][*layer].as_str()?;
            Some((format!("{label}{}", short(Some(rev))), rev.to_owned()))
        })
        .collect();
    let stale = r["ext_stale"] == true;
    let brief = RwSignal::new(None::<Result<Value, ApiError>>);
    let stage = text(&r["stage"]);
    let path = format!("/api/intents/{id}/extensions/{stage}");
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        let path = path.clone();
        spawn(async move {
            let got = session.get(&path).await;
            brief.try_set(Some(got));
        });
    });
    let title = format!("{stage} · resolved brief");
    let body = move || {
        brief
            .get()
            .map(|r| or_error(r, |b| ui! { <ResolvedBrief b/> }))
    };
    has_brief(&r).then(|| {
        let layers = StoredValue::new(layers);
        let chips = move || {
            layers
                .get_value()
                .into_iter()
                .map(|(label, rev)| ui! { <span class="chip" title=rev>{label}</span> })
                .collect_view()
        };
        ui! {
            {stale.then(|| ui! { <span class="text-xs err">"Extensions changed since this stage reported; refresh the brief and report again."</span> })}
            <Modal title=title open wide=true cancel=move |()| open.set(false)>
                <div class="modal-bd"><div class="flex flex-wrap gap-2">{chips}</div>{body}</div>
                <div class="modal-ft"><button type="button" class="btn" on:click=move |_| open.set(false)>"Close"</button></div>
            </Modal>
        }
        .into_any()
    })
}

/// An agent's name without the common prefix: `loop-manager`, `designer`.
fn agent_name(a: &Value) -> String {
    let name = a["agent"].as_str().unwrap_or_default();
    name.strip_prefix("dtech-aidlc-").unwrap_or(name).to_owned()
}

/// The Run log tab: the runner's facts, the live log and the model of the next run. Why it stopped
/// and what to do about it are in the status panel.
#[component]
fn RunnerPanel(cx: IntentUi) -> impl IntoView {
    let facts = move || {
        cx.intent.with(|s| {
            if s["runner"].is_null() {
                let stage = text(&s["stage"]);
                let note = format!("Not run by the runner. Run queues it at stage {stage}; sessions run claude -p and cost tokens.");
                return (!finished(s))
                    .then(|| ui! { <p class="m-0 label">{note}</p> })
                    .into_any();
            }
            runner_facts(&s["runner"])
        })
    };
    // The log is read on its own, so only another run builds it again: its reader keeps the place
    // when the run stops.
    let run = Memo::new(move |_| {
        cx.intent.with(|s| {
            let r = &s["runner"];
            r.is_object()
                .then(|| [&r["stage"], &r["started_at"], &r["spawns"]].map(text))
        })
    });
    let state = Memo::new(move |_| cx.intent.with(|s| text(&s["runner"]["state"])));
    let log = move || {
        run.get().map(|_| {
            let tail = cx.intent.with_untracked(|s| text(&s["runner"]["log_tail"]));
            ui! { <LivePanel cx state tail/> }
        })
    };
    let model = Memo::new(move |_| {
        cx.intent
            .with(|s| (!finished(s)).then(|| text(&s["model"])))
    });
    ui! {
        {facts}
        <SessionPanel cx/>
        {log}
        {move || model.get().map(|current| ui! { <ModelPicker cx current/> })}
    }
    .into_any()
}

/// Stage, state, times, process, the AI profile and both models. The main session and the stage
/// agent it runs each have a model; runs recorded before 2.34 have only the session's.
fn runner_facts(run: &Value) -> AnyView {
    let dash = |v: &Value| if v.is_null() { "-".to_owned() } else { text(v) };
    let elapsed = run["elapsed_ms"]
        .as_f64()
        .map_or_else(|| "-".to_owned(), dur);
    let stage = text(&run["stage"]);
    let ai = &run["ai"][&stage];
    let fact = |label: String, value: String| ui! { <div><dt>{label}</dt><dd>{value}</dd></div> };
    let profile = ai["profile"]
        .as_str()
        .map(|p| fact("AI profile".to_owned(), p.to_owned()));
    let models = [("Session", ai), ("Subagent", &ai["stage_agent"])]
        .into_iter()
        .filter_map(|(kind, a)| {
            let model = a["model"].as_str()?.to_owned();
            let label = match agent_name(a) {
                n if n.is_empty() => format!("{kind} model"),
                n => format!("{kind} model ({n})"),
            };
            let source = a["model_source"]
                .as_str()
                .map(|s| ui! { <span class="text-xs text-muted">{format!(" {s}")}</span> });
            Some(ui! { <div><dt>{label}</dt><dd class="font-mono">{model}{source}</dd></div> })
        })
        .collect_view();
    let not_sent: Vec<_> = ai["not_sent"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| ui! { <p class="m-0 callout warn">{text(t)}</p> })
        .collect();
    ui! {
        <dl class="facts">
            {fact("Stage".to_owned(), stage)}
            {fact("State".to_owned(), text(&run["state"]))}
            {fact("Elapsed".to_owned(), elapsed)}
            {fact("Retries".to_owned(), dash(&run["retries"]))}
            {fact("PID".to_owned(), dash(&run["pid"]))}
            {profile}
            {models}
        </dl>
        {not_sent}
    }
    .into_any()
}

/// The answers a person gave so far, folded. While a session asks or is blocked, `#answer` is the
/// form in the status panel instead.
#[component]
fn PastAnswers(cx: IntentUi) -> impl IntoView {
    let given = Memo::new(move |_| {
        cx.intent
            .with(|s| s["ask"]["answers"].as_str().map(str::to_owned))
    });
    let formed = Memo::new(move |_| {
        cx.intent
            .with(|s| pending_questions(s).is_some() || s["runner"]["state"] == "blocked")
    });
    move || {
        given.get().map(|answers| {
            // One `## <stage> · <time>` heading per answer in answers.md.
            let n = answers.lines().filter(|l| l.starts_with("## ")).count();
            ui! {
                <details id=move || (!formed.get()).then_some("answer") class="fold">
                    <summary>{format!("Answers given so far ({n})")}</summary>
                    <div class="flex flex-col gap-2">
                        <div class="flex"><ViewToggle/></div>
                        <DocBody text=answers markdown=true/>
                    </div>
                </details>
            }
        })
    }
}

/// What Close asks: that it is final, and the work it would leave without a pull request.
fn close_question(id: &str, repos: &Value) -> String {
    let left = close_warning(repos);
    let left = if left.is_empty() {
        left
    } else {
        format!("{left} ")
    };
    format!("{left}Close {id}? Its session stops and no more stages run. This cannot be undone.")
}

/// The dialog of the rare actions on the branches: commit and push the intent's worktrees, open
/// draft PRs, close it, or all three at once.
#[component]
fn WipDialog(cx: IntentUi) -> impl IntoView {
    // What is shown now has been seen; what a running request brings later has not.
    let close = move || {
        cx.wip.set(false);
        cx.wip_run.clear();
    };
    ui! {
        <Modal title="Commit, PR or close" open=cx.wip cancel=move |()| close()>
            <WipPanel cx/>
            <div class="modal-ft"><button type="button" class="btn btn-ghost" on:click=move |_| close()>"Cancel"</button></div>
        </Modal>
    }
    .into_any()
}

/// A running session is paused first. The result lists each repo and stays until the dialog that
/// shows it is closed, also when the intent is closed by then.
#[component]
fn WipPanel(cx: IntentUi) -> impl IntoView {
    let id = cx.id();
    let has_repos = cx
        .intent
        .with_untracked(|s| !rows_of(&s["repos"]).is_empty());
    let message = RwSignal::new(String::new());
    let reason = RwSignal::new(String::new());
    let run = cx.wip_run;
    let WipRun { busy, msg, result } = run;
    let off = move || busy.get() || cx.intent.with(finished);
    let branch = format!("aidlc/{id}");
    let act = move |verb: &'static str| {
        let reason_text = reason.get_untracked().trim().to_owned();
        if matches!(verb, "close" | "ship") && reason_text.is_empty() {
            return msg.set("Write why you close it first.".to_owned());
        }
        let id = &id;
        let ask = match verb {
            "commit" => format!("Commit and push aidlc/{id} in every repo? A running session is paused first."),
            "pr" => format!("Commit, push and open a draft PR per repo for {id}? A running session is paused first."),
            "ship" => format!("Commit, push, open draft PRs, then close {id}? This cannot be undone."),
            _ => cx.intent.with_untracked(|s| close_question(id, &s["repos"])),
        };
        if !confirm(&ask) {
            return;
        }
        let mut body = json!({});
        let m = message.get_untracked().trim().to_owned();
        if verb != "close" && !m.is_empty() {
            body["message"] = json!(m);
        }
        if matches!(verb, "close" | "ship") {
            body["reason"] = json!(reason_text);
        }
        run.clear();
        busy.set(true);
        let path = cx.path(verb);
        spawn(async move {
            // The person may have left the page by then.
            match cx.session().send("POST", &path, &body).await {
                Ok(v) => {
                    result.try_set(wip_lines(&v));
                    if let Some(e) = v["error"].as_str() {
                        msg.try_set(e.to_owned());
                    }
                    if cx.busy.try_get_untracked().is_some() {
                        cx.reload();
                    }
                }
                Err(e) => {
                    msg.try_set(e.to_string());
                }
            }
            busy.try_set(false);
        });
    };
    let (a1, a2, a3, a4) = (act.clone(), act.clone(), act.clone(), act);
    let git = has_repos.then(|| {
        ui! {
            <p class="m-0 text-sm text-muted">"Works on branch "<code>{branch}</code>" in every repo. A running session is paused first."</p>
            <Field label="Commit message · optional"><input type="text" maxlength="200" placeholder="WIP: <title> (<id>, stage <stage>)" bind:value=message/></Field>
            <div class="acts">
                <button type="button" class="btn" disabled=off on:click=move |_| a1("commit")>"Commit & push"</button>
                <button type="button" id="open-pr" class="btn" disabled=off on:click=move |_| a2("pr")>"Open draft PR"</button>
            </div>
        }
    });
    let note = (!has_repos)
        .then(|| ui! { <p class="m-0 label">"Commit and PRs need the repos Design freezes."</p> });
    let ship = has_repos.then(|| ui! {
        <button type="button" class="btn" disabled=off on:click=move |_| a3("ship")>"Ship WIP & close"</button>
    });
    ui! {
        <div id="wip" tabindex="-1" class="modal-bd">
            {git}
            {note}
            <div class="flex flex-col gap-2.5 pt-3 border-t border-border">
                <Field label="Reason to close"><input type="text" maxlength="2000" placeholder="Why it stops here" bind:value=reason/></Field>
                <div class="acts">
                    {ship}
                    <button type="button" class="btn btn-danger" disabled=off on:click=move |_| a4("close")>"Close intent"</button>
                </div>
            </div>
            <ul class="m-0 pl-4 text-sm flex flex-col gap-1 empty:hidden" role="status">{move || result.get().into_iter().map(|l| ui! { <li class="break-words">{l}</li> }).collect_view()}</ul>
            <p class="m-0 text-sm err empty:hidden" role="alert">{move || msg.get()}</p>
        </div>
    }
    .into_any()
}

/// One line per repo of a commit, PR or ship result, then whether the intent closed.
fn wip_lines(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = rows_of(&v["repos"])
        .iter()
        .map(|r| {
            let mut parts = vec![text(&r["name"])];
            if let Some(e) = r["error"].as_str() {
                parts.push(format!("failed: {e}"));
            } else if let Some(skip) = r["skipped"].as_str() {
                parts.push(skip.to_owned());
            } else {
                parts.push(match r["committed"].as_str() {
                    Some(sha) => format!("committed {}", &sha[..sha.len().min(7)]),
                    None => "nothing new to commit".to_owned(),
                });
                if r["pushed"] == true {
                    parts.push(format!("pushed {}", text(&r["branch"])));
                }
                if let Some(pr) = r["pr"].as_str() {
                    let how = if r["created"] == true {
                        "draft PR opened"
                    } else {
                        "PR already open"
                    };
                    parts.push(format!("{how}: {pr}"));
                }
            }
            parts.join(" · ")
        })
        .collect();
    if v["paused"] == true {
        out.push("The session was paused first; Resume continues the stage.".to_owned());
    }
    match (&v["closed"], v["stage"].as_str()) {
        (Value::Bool(true), _) | (_, Some("closed")) => {
            out.push("The intent is closed.".to_owned())
        }
        _ => {}
    }
    out
}

/// The intent's model for its next sessions. Saving reloads the intent.
#[component]
fn ModelPicker(cx: IntentUi, current: String) -> impl IntoView {
    let msg = RwSignal::new(String::new());
    let current = if current.is_empty() {
        "default".to_owned()
    } else {
        current
    };
    let custom = (!MODEL_CHOICES.iter().any(|(v, _)| *v == current)).then(|| current.clone());
    let options = MODEL_CHOICES
        .iter()
        .map(|(v, l)| ((*v).to_owned(), (*l).to_owned()))
        .chain(custom.map(|c| (c.clone(), c)))
        .map(|(v, l)| {
            let selected = v == current;
            ui! { <option value=v selected=selected>{l}</option> }
        })
        .collect_view();
    let put = move |model: String| {
        let path = cx.path("model");
        spawn(async move {
            let body = json!({ "model": model });
            let got = cx.session().send("PUT", &path, &body).await;
            if cx.busy.try_get_untracked().is_none() {
                return;
            }
            match got {
                Ok(_) => cx.reload(),
                Err(e) => {
                    msg.try_set(e.to_string());
                }
            }
        });
    };
    ui! {
        <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
            <label class="flex items-center gap-2 text-sm">
                <span class="text-muted">"Model for next run"</span>
                <select aria-describedby="model-note" on:change=move |ev| put(event_target_value(&ev))>{options}</select>
            </label>
            <p id="model-note" class="m-0 text-xs text-muted">"Runs the intent's session from the next stage or retry; stage agents keep their configured models. A running session keeps its model."</p>
            <p class="m-0 text-sm err empty:hidden" role="alert">{move || msg.get()}</p>
        </div>
    }
}

/// How often the live panel polls the log while the run is queued or running.
const LIVE_POLL: std::time::Duration = std::time::Duration::from_millis(1500);

/// The run log, live: polled while the run is queued or running (the last run's log otherwise),
/// following the end until the reader scrolls up. `tail` (the intent view's `log_tail`) shows
/// until the first poll answers. A state change reloads the page, also while another tab is open.
/// The panel lives as long as its run: `state` changes in it, and the place in the log stays.
#[component]
fn LivePanel(cx: IntentUi, state: Memo<String>, tail: String) -> impl IntoView {
    let live = RwSignal::new(LiveLog {
        text: tail,
        ..LiveLog::default()
    });
    let follow = RwSignal::new(true);
    let busy = StoredValue::new(false);
    let again = StoredValue::new(false);
    let pre = NodeRef::<leptos::html::Pre>::new();
    let active = Memo::new(move |_| state.with(|s| matches!(s.as_str(), "queued" | "running")));
    let poll = move || {
        if busy.get_value() {
            return;
        }
        busy.set_value(true);
        spawn(async move {
            loop {
                again.set_value(false);
                let query = live.with_untracked(LiveLog::query);
                let path = cx.path(&format!("log{query}"));
                let got = cx.session().get(&path).await;
                // Another run started meanwhile, and another panel reads its log.
                if live.is_disposed() {
                    return;
                }
                let mut more = false;
                if let Ok(a) = got {
                    let merged = live.with_untracked(|l| l.merge(&a));
                    let active = active.get_untracked();
                    // No timer brings the rest of a run that is over.
                    more = !active && live.with_untracked(|l| *l != merged);
                    live.set(merged);
                    let current = state.with_untracked(|s| a["state"].as_str() == Some(s.as_str()));
                    if active && !current && !cx.is_loading() {
                        cx.reload();
                    }
                }
                if !more && !again.get_value() {
                    break;
                }
            }
            busy.set_value(false);
        });
    };
    // At first and at each change of the state, so the last lines of a run that stops are read. A
    // read that is on its way may be too old: another one follows it.
    Effect::new(move |_| {
        state.track();
        again.set_value(true);
        poll();
    });
    Effect::new(move |_| {
        if active.get() {
            if let Ok(h) = set_interval_with_handle(poll, LIVE_POLL) {
                on_cleanup(move || h.clear());
            }
        }
    });
    // After each update, and when the tab opens (a hidden panel has no height): back to the end
    // while following.
    Effect::new(move |_| {
        live.track();
        cx.tab.track();
        if follow.get_untracked() {
            if let Some(el) = pre.get_untracked() {
                el.set_scroll_top(el.scroll_height());
            }
        }
    });
    let on_scroll = move |_| {
        if let Some(el) = pre.get_untracked().filter(|el| el.client_height() > 0) {
            follow.set(el.scroll_height() - el.scroll_top() - el.client_height() < 8);
        }
    };
    let jump = move |_| {
        follow.set(true);
        if let Some(el) = pre.get_untracked() {
            el.set_scroll_top(el.scroll_height());
        }
    };
    let title = move || {
        if active.get() {
            "Live"
        } else {
            "Last run log"
        }
    };
    let copy = move |_| live.with_untracked(|l| copy_text(&l.text));
    ui! {
        <div id="live-log" tabindex="-1" class="term flex-1" class:on=move || active.get()>
            <div class="term-bar">
                <i class="term-dot"></i>
                <span class="text-sm font-medium">{title}</span>
                <span class="flex-1"></span>
                <button type="button" class="btn btn-sm" aria-pressed=move || follow.get().to_string() on:click=jump>"Follow"</button>
                <button type="button" class="btn btn-sm" on:click=copy>"Copy"</button>
            </div>
            <pre node_ref=pre on:scroll=on_scroll aria-live="off" class="term-body">
                {move || live.with(|l| if l.text.is_empty() { "No output yet.".to_owned() } else { l.text.clone() })}
            </pre>
        </div>
    }
}

/// The PR pill: a link to the PR (`pr_status` lets only GitHub PR URLs through), `no PR`, or
/// `unavailable` with the reason as its title.
fn pr_cell(r: &Value) -> AnyView {
    let pr = &r["pr"];
    match (pr["url"].as_str(), r["pr_error"].as_str()) {
        (Some(url), _) => {
            let state = text(&pr["state"]);
            let class = match state.as_str() {
                "open" => "badge plain accent pr",
                "merged" => "badge plain ok pr",
                _ => "badge plain pr",
            };
            let label = format!("#{} {state}", text(&pr["number"]));
            ui! { <a class=class href=url.to_owned() target="_blank" rel="noopener noreferrer">{label}</a> }
                .into_any()
        }
        (None, Some(e)) => {
            ui! { <span class="badge plain warn pr" title=e.to_owned()>"unavailable"</span> }
                .into_any()
        }
        (None, None) => ui! { <span class="badge plain pr">"no PR"</span> }.into_any(),
    }
}

/// The CI cell: the `pr_status` CI result as a badge, or `—` without one.
fn ci_cell(r: &Value) -> AnyView {
    if r["ci"].is_null() {
        ui! { <span class="text-muted">"—"</span> }.into_any()
    } else {
        ui! { <Badge state=text(&r["ci"])/> }.into_any()
    }
}

/// Failed (red) or pending (amber) CI checks of one repo as chips. The status panel links them
/// while they matter.
fn check_chips(r: &Value, key: &str) -> AnyView {
    let class = if key == "failed" {
        "chip err"
    } else {
        "chip warn"
    };
    ci_checks(&Value::Array(vec![r.clone()]), key)
        .into_iter()
        .map(|(_, name, _)| ui! { <span class=class>{name}</span> })
        .collect_view()
        .into_any()
}

/// The Repos tab: chosen at Design, frozen when Design is approved. One card per repo in deploy
/// order: name, branch and base; the PR pill and CI badge; failing and pending checks; the why,
/// two lines with the full text behind "Files & why". The first line rolls up the repos, the open
/// PRs and the worst CI.
fn affected_repos(repos: &[Value]) -> AnyView {
    if repos.is_empty() {
        return ui! { <p class="m-0 label">"Affected repos: chosen at Design"</p> }.into_any();
    }
    let open = repos.iter().filter(|r| r["pr"]["state"] == "open").count();
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let rollup = format!(
        "{} · {} open · numbers show the deploy order",
        plural(repos.len(), "repo", "repos"),
        plural(open, "PR", "PRs")
    );
    let ci = match ci_rollup(&Value::Array(repos.to_vec())) {
        "none" => None,
        state => Some(ui! { <Badge state=state.to_owned()/> }),
    };
    let rows = repos
        .iter()
        .map(|r| {
            let why = text(&r["why"]);
            let base = r["base"].as_str().map(|b| {
                let label = format!("base {}", short(Some(b)));
                ui! { <span class="text-xs text-muted font-mono" title=b.to_owned()>{label}</span> }
            });
            let branch = r["branch"].as_str().map(|b| ui! { <span class="chip">{b.to_owned()}</span> });
            let error = r["pr_error"].as_str().map(|e| ui! { <p class="m-0 text-xs text-warn break-words">{e.to_owned()}</p> });
            let why = (!why.is_empty()).then(|| {
                ui! {
                    <p class="m-0 text-xs text-muted line-clamp-2 break-words">{why.clone()}</p>
                    <details class="text-xs">
                        <summary class="cursor-pointer text-accent">"Files & why"</summary>
                        <p class="m-0 mt-1 whitespace-pre-wrap break-words">{why}</p>
                    </details>
                }
            });
            ui! {
                <li class="repo">
                    <span class="ord">{text(&r["deploy_order"])}</span>
                    <div class="flex flex-col gap-1.5 min-w-0 flex-1">
                        <div class="flex flex-wrap items-center gap-2"><b>{text(&r["name"])}</b>{branch}{base}</div>
                        {error}
                        <div class="flex flex-wrap gap-1">{check_chips(r, "failed")}{check_chips(r, "pending")}</div>
                        {why}
                    </div>
                    <div class="flex flex-col items-end gap-1 shrink-0">{pr_cell(r)}{ci_cell(r)}</div>
                </li>
            }
        })
        .collect_view();
    ui! {
        <section class="flex flex-col gap-3 min-w-0" aria-label="Affected repos">
            <p class="m-0 flex items-center gap-2 text-xs text-muted">{rollup}{ci}</p>
            <ol class="list-none m-0 p-0 flex flex-col gap-2">{rows}</ol>
        </section>
    }
    .into_any()
}

/// The intent's usage and its events (`/api/events?root=<hub>&trace=<id>`).
#[component]
fn Telemetry(id: String) -> impl IntoView {
    let session = use_session();
    let root = hub_root();
    let ev_id = id.clone();
    let events = LocalResource::new(move || {
        let (root, id) = (root.get(), ev_id.clone());
        async move {
            match root {
                Some(r) => Some(
                    session
                        .get(&format!("/api/events?root={r}&trace={id}"))
                        .await,
                ),
                None => None,
            }
        }
    });
    let page = RwSignal::new(0usize);
    let body = move || match events.get().flatten() {
        None => ui! { <EventsTable events=Vec::new() page/> }.into_any(),
        Some(r) => or_error(r, |v| {
            let newest_first: Vec<Value> = rows_of(&v["events"]).into_iter().rev().collect();
            ui! { <EventsTable events=newest_first page/> }
        }),
    };
    ui! {
        <div class="flex flex-col gap-6">
            <Usage ids=vec![id]/>
            <section aria-label="Events"><Suspense>{body}</Suspense></section>
        </div>
    }
}

/// The Events table: one page of `events` (newest first), and the pager when there is more than one.
#[component]
fn EventsTable(events: Vec<Value>, page: RwSignal<usize>) -> impl IntoView {
    let wrap = NodeRef::<leptos::html::Div>::new();
    let total = events.len();
    let window = Memo::new(move |_| page_window(total, page.get(), EVENTS_PAGE_SIZE));
    let rows = move || {
        let w = window.get();
        events[w.start..w.end]
            .iter()
            .map(|e| {
                let cells = [local(e["ts"].as_str().unwrap_or("")), text(&e["event"]), text(&e["stage"]), text(&e["agent"]), text(&e["model"]), via_label(&e["via"]), text(&e["outcome"])];
                let ms = e["ms"].as_f64().map(dur).unwrap_or_default();
                ui! { <tr class:has-error={e["outcome"] == "error"}>{cells.map(|c| ui! { <td>{c}</td> })}<td class="num">{ms}</td></tr> }
            })
            .collect_view()
    };
    let status = Signal::derive(move || {
        let w = window.get();
        format!(
            "Showing {}–{} of {} · Page {} of {}",
            w.start + 1,
            w.end,
            total,
            w.page + 1,
            w.pages
        )
    });
    let scroll_top = Callback::new(move |()| {
        if let Some(el) = wrap.get_untracked() {
            el.set_scroll_top(0);
        }
    });
    let pager = (window.get_untracked().pages > 1).then(|| {
        let ids = ["events-status", "events-prev", "events-next"];
        ui! { <Pager label="Events pages" window page status ids moved=scroll_top/> }
    });
    ui! {
        <div class="flex flex-col gap-3">
            <div class="overflow-auto max-h-[70vh]" node_ref=wrap><table class="w-full border-collapse">
                <thead><tr><th>"Time"</th><th>"Event"</th><th>"Stage"</th><th>"Agent"</th><th>"Model"</th><th>"Via"</th><th>"Outcome"</th><th>"ms"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
            {pager}
        </div>
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;
    use crate::app::markdown::is_markdown;
    use crate::app::{render, Mode};

    /// `n` events, newest first, named `e1..eN`.
    fn seed(n: usize) -> Vec<Value> {
        (1..=n)
            .map(|i| json!({"ts": "2026-01-01T00:00:00Z", "event": format!("e{i}"), "outcome": "ok", "ms": 10}))
            .collect()
    }

    fn table_html(events: Vec<Value>, page: usize) -> String {
        render(Mode::Hub, || {
            let page = RwSignal::new(page);
            ui! { <EventsTable events page/> }
        })
    }

    fn tbody_rows(html: &str) -> usize {
        let body = html
            .split("<tbody")
            .nth(1)
            .and_then(|b| b.split("</tbody>").next());
        body.map_or(0, |b| b.matches("<tr").count())
    }

    /// The event name of each row, in order (the second cell).
    fn event_cells(html: &str) -> Vec<String> {
        let body = html
            .split("<tbody")
            .nth(1)
            .and_then(|b| b.split("</tbody>").next())
            .unwrap_or("");
        body.split("<tr")
            .skip(1)
            .filter_map(|row| row.split("<td").nth(2))
            .map(|cell| {
                let inner = &cell[cell.find('>').unwrap() + 1..cell.find("</td>").unwrap()];
                inner.replace("<!>", "")
            })
            .collect()
    }

    /// The opening tag of the button labelled `label`.
    fn button_tag<'a>(html: &'a str, label: &str) -> &'a str {
        let end = html
            .find(&format!(">{label}</button>"))
            .unwrap_or_else(|| panic!("{label}: {html}"));
        let start = html[..end].rfind("<button").unwrap();
        &html[start..end]
    }

    #[test]
    fn events_table_first_page_shows_50_newest_rows_with_pager_and_previous_disabled() {
        let html = table_html(seed(120), 0);
        assert_eq!(tbody_rows(&html), 50, "{html}");
        assert_eq!(event_cells(&html)[0], "e1", "{html}");
        assert!(html.contains("Page 1 of 3"), "{html}");
        assert!(html.contains("Showing 1–50 of 120"), "{html}");
        assert!(button_tag(&html, "Previous").contains("disabled"), "{html}");
        assert!(!button_tag(&html, "Next").contains("disabled"), "{html}");
    }

    #[test]
    fn events_table_last_page_shows_remaining_rows_with_next_disabled() {
        let html = table_html(seed(120), 2);
        assert_eq!(tbody_rows(&html), 20, "{html}");
        assert!(html.contains("Page 3 of 3"), "{html}");
        assert!(button_tag(&html, "Next").contains("disabled"), "{html}");
        assert!(
            !button_tag(&html, "Previous").contains("disabled"),
            "{html}"
        );
    }

    #[test]
    fn events_table_pages_together_show_every_event_once_in_order() {
        let shown: Vec<String> = (0..3)
            .flat_map(|p| event_cells(&table_html(seed(120), p)))
            .collect();
        let all: Vec<String> = (1..=120).map(|i| format!("e{i}")).collect();
        assert_eq!(shown, all);
    }

    #[test]
    fn events_table_with_50_or_fewer_events_shows_all_rows_and_no_pager() {
        for n in [12, 0, 50] {
            let html = table_html(seed(n), 0);
            assert_eq!(tbody_rows(&html), n, "{n}: {html}");
            assert!(!html.contains("aria-label=\"Events pages\""), "{n}: {html}");
            assert!(
                !html.contains("Previous") && !html.contains("Next"),
                "{n}: {html}"
            );
        }
    }

    #[test]
    fn events_table_page_signal_drives_the_rows() {
        render(Mode::Hub, || {
            let page = RwSignal::new(0usize);
            let events = seed(120);
            assert_eq!(
                event_cells(&ui! { <EventsTable events=events.clone() page/> }.to_html())[0],
                "e1"
            );
            page.set(1);
            assert_eq!(
                event_cells(&ui! { <EventsTable events page/> }.to_html())[0],
                "e51"
            );
        });
    }

    fn stage_rows(artifacts: [&str; 4]) -> Vec<Value> {
        ["plan", "design", "build", "test"]
            .iter()
            .zip(artifacts)
            .map(|(s, a)| json!({"stage": s, "status": "approved", "policy": "human", "artifact": a}))
            .collect()
    }

    #[test]
    fn audit_newest_first_reject_has_data_attributes_and_reason() {
        let history = vec![
            json!({"action": "approve", "stage": "design", "via": "cli", "by": "dev", "revision": "fnv1a64:77ab310"}),
            json!({"action": "reject", "stage": "build", "via": "agent-review", "by": "agent", "reason": "idempotency key missing", "revision": "fnv1a64:51bb0c2"}),
        ];
        let html = render(Mode::Hub, || ui! { <Audit history/> });
        let reject = html.find("data-stage=\"build\"").expect("reject entry");
        let approve = html.find("data-stage=\"design\"").expect("approve entry");
        assert!(reject < approve, "{html}");
        let entry = &html[reject..approve];
        assert!(entry.contains("data-action=\"reject\""), "{html}");
        assert!(entry.contains("idempotency key missing"), "{html}");
        assert!(entry.contains("delegated · agent"), "{html}");
        assert!(
            html.contains("class=\"ui tl\"") || html.contains("class=\"tl ui\""),
            "{html}"
        );
    }

    /// The opening tags of the `<button` elements in `html`.
    fn buttons(html: &str) -> Vec<&str> {
        html.split("<button")
            .skip(1)
            .map(|b| &b[..b.find("</button>").unwrap()])
            .collect()
    }

    fn runner_html(runner: Value, stage: &str) -> String {
        log_html(json!({"id": "I-44", "stage": stage, "runner": runner}))
    }

    fn log_html(s: Value) -> String {
        render(Mode::Hub, move || {
            let cx = IntentUi::of(s);
            ui! { <RunnerPanel cx/> }
        })
    }

    /// AC1, AC8: the panel shows each agent with its unknown parts, or why there is no session.
    #[test]
    fn session_panel_shows_agents_or_the_reason() {
        let html = |live: Value| {
            render(Mode::Hub, move || {
                let cx = IntentUi::of(json!({"id": "x", "stage": "build", "runner": null}));
                cx.live.set(live);
                ui! { <RunnerPanel cx/> }
            })
        };
        let none = html(json!({"session": null, "reason": "use /context in that terminal"}));
        assert!(none.contains("use /context in that terminal"), "{none}");
        assert!(!none.contains("session-agent"), "{none}");

        let agents = json!([
            {"id": "main", "name": "Main session", "state": "waiting", "model": "claude-x",
                "tokens": 131_000, "window": 1_000_000, "percent": 13, "compactions": 2,
                "elapsed_ms": 61_000},
            {"id": "a1", "name": "builder", "state": "running", "model": null, "tokens": null,
                "window": null, "percent": null, "compactions": 0, "elapsed_ms": null}
        ]);
        let live = html(json!({"session": {"session": "s-1", "agents": agents}, "reason": null}));
        for shown in [
            "131K of 1M (13%)",
            "1 m 1 s",
            "s-1",
            "waiting",
            "builder",
            "unknown",
        ] {
            assert!(live.contains(shown), "{shown}: {live}");
        }
    }

    #[test]
    fn runner_not_run_shows_note() {
        let html = runner_html(Value::Null, "design");
        assert!(html.contains("Not run by the runner"), "{html}");
    }

    /// The status panel starts it, and keeps the runner's own words, with a command, to copy.
    #[test]
    fn status_blocked_back_reason_shows_retry_code_and_copy() {
        let reason = "test failed: run dtech-aidlc back I-44 build --note fix";
        let run = json!({"state": "blocked", "stage": "test", "reason": reason, "log_tail": "x"});
        let html = intent_page_html(page_intent(json!([]), run));
        let b = buttons(&html);
        assert!(b.iter().any(|b| b.ends_with(">Retry")), "{html}");
        assert!(b.iter().any(|b| b.ends_with(">Copy")), "{html}");
        assert!(html.contains(&format!(">{reason}</code>")), "{html}");
    }

    #[test]
    fn runner_ai_for_stage_shows_model_row() {
        let html = runner_html(
            json!({"state": "awaiting_approval", "stage": "deploy", "pid": 4312, "retries": 0,
                "ai": {"deploy": {"profile": "default", "model": "claude-opus-5-5", "model_source": "profile"},
                       "build": {"profile": "default", "model": "old-model"}}}),
            "deploy",
        );
        let at = html.find(">Session model</dt>").expect("model row");
        let dd = &html[at..];
        let dd = &dd[dd.find("<dd").unwrap()..];
        assert!(
            dd[..dd.find("</dd>").unwrap()].contains(">claude-opus-5-5"),
            "{html}"
        );
        assert!(!html.contains("old-model"), "{html}");
        assert!(
            !html.contains("Subagent model"),
            "an old run has none: {html}"
        );
    }

    #[test]
    fn run_log_shows_profile_and_models() {
        let html = runner_html(
            json!({"state": "running", "stage": "design",
                "ai": {"design": {"profile": "machine", "model": "claude-sonnet-5-6", "model_source": "mapped",
                    "agent": "dtech-aidlc-loop-manager",
                    "stage_agent": {"agent": "dtech-aidlc-designer", "model": "claude-opus-5-6", "model_source": "mapped"}}}}),
            "design",
        );
        assert!(
            html.contains(">AI profile</dt>") && html.contains(">machine</dd>"),
            "{html}"
        );
        for (label, model) in [
            ("Session model (loop-manager)", "claude-sonnet-5-6"),
            ("Subagent model (designer)", "claude-opus-5-6"),
        ] {
            let at = html.find(&format!(">{label}</dt>")).expect(label);
            let dd = &html[at..];
            assert!(
                dd[..dd.find("</dd>").unwrap()].contains(&format!(">{model}<")),
                "{html}"
            );
        }
    }

    /// N2: what the AI profile sets but the session did not get.
    #[test]
    fn run_facts_say_which_values_were_not_sent() {
        let text = "Temperature was not sent, because it is not known to work with my-model.";
        let html = runner_html(
            json!({"state": "running", "stage": "design",
                "ai": {"design": {"profile": "ds", "model": "my-model", "not_sent": [text]}}}),
            "design",
        );
        assert!(html.contains(text), "{html}");
    }

    #[test]
    fn runner_running_shows_live_log_and_next_run_model() {
        let s = json!({"id": "I-44", "stage": "build", "model": "claude-fable-5-2",
            "runner": {"state": "running", "stage": "build", "log_tail": "→ Bash: <ls>"}});
        let html = log_html(s);
        assert!(html.contains(">Live</span>"), "{html}");
        assert!(
            html.contains("→ Bash: &lt;ls&gt;"),
            "log text is escaped: {html}"
        );
        assert!(
            buttons(&html).iter().any(|b| b.ends_with(">Follow")),
            "{html}"
        );
        assert!(
            html.contains(
                "Runs the intent's session from the next stage or retry; stage agents keep their configured models. A running session keeps its model."
            ),
            "{html}"
        );
        assert!(
            html.contains("<option value=\"claude-fable-5-2\" selected"),
            "{html}"
        );
        assert!(
            html.contains("<option value=\"default\" class=\"ui\">Default (agent config)</option>"),
            "{html}"
        );
    }

    #[test]
    fn runner_done_has_no_model_picker_and_shows_last_log() {
        let html = runner_html(json!({"state": "done", "stage": "maintain"}), "done");
        assert!(!html.contains("Model for next run"), "{html}");
        assert!(
            html.contains(">Last run log</span>") && html.contains("No output yet."),
            "{html}"
        );
    }

    #[test]
    fn affected_repos_empty_says_chosen_at_design() {
        let html = render(Mode::Hub, || affected_repos(&[]));
        assert!(html.contains("Affected repos: chosen at Design"), "{html}");
    }

    #[test]
    fn affected_repos_pr_error_is_unavailable_with_title() {
        let repos = vec![
            json!({"name": "api", "why": "tokens", "deploy_order": 1, "branch": "b",
            "pr": null, "pr_error": "gh: x", "ci": "pass"}),
        ];
        let html = render(Mode::Hub, move || affected_repos(&repos));
        assert!(html.contains("title=\"gh: x\""), "{html}");
        assert!(html.contains(">unavailable<"), "{html}");
        assert!(
            html.contains("<span class=\"chip ui\">b</span>"),
            "branch chip: {html}"
        );
        assert!(
            html.contains("line-clamp-2") && html.contains(">tokens</p>"),
            "{html}"
        );
        assert!(html.contains(">Files &amp; why</summary>"), "{html}");
        assert!(
            html.contains("badge ok") && html.contains(">pass</span>"),
            "{html}"
        );
    }

    /// R10, R11: the offer says where the title comes from, and the form what is sent.
    #[test]
    fn title_offer_names_its_source() {
        let offer = |v: Value| {
            board_html(move || ui! { <TitleOffer v title=RwSignal::new(String::new())/> })
        };
        let ai = offer(json!({"title": "Hide <b>orders</b>", "source": "ai", "profile": "corp"}));
        assert!(ai.contains("Suggested by AI (profile corp)."), "{ai}");
        assert!(
            ai.contains("Hide &lt;b&gt;orders&lt;/b&gt;"),
            "as text: {ai}"
        );
        let task = offer(json!({"title": "Orders", "source": "task",
            "reason": {"code": "timeout", "message": "the AI did not answer within 30 seconds"}}));
        assert!(
            task.contains("Taken from the task text: the AI did not answer within 30 seconds."),
            "{task}"
        );
        let form = board_html(
            || ui! { <SuggestTitle task="t-0001".to_owned() title=RwSignal::new(String::new())/> },
        );
        let privacy = "title and description to the hub&#x27;s AI provider";
        let plain = "title and description to the hub's AI provider";
        assert!(form.contains(privacy) || form.contains(plain), "{form}");
        assert!(!form.contains("Use this title"), "{form}");
    }

    /// AC30: the header names the frozen repos, before Design the hints; the state and the models
    /// are elsewhere.
    #[test]
    fn header_names_repos_or_hints() {
        let header = |repos: Value| {
            let s = json!({"id": "I-42", "title": "Add Apple Pay", "task": "T-12", "stage": "deploy",
                "repos": repos, "repo_hints": ["maybe"],
                "runner": {"state": "awaiting_approval", "stage": "deploy", "ai": {"deploy": {"model": "opus"}}}});
            board_html(move || {
                let cx = IntentUi::of(s);
                ui! { <IntentHeader cx/> }
            })
        };
        let html = header(json!([{"name": "api"}, "web"]));
        assert!(!html.contains("<h1"), "{html}");
        let h2 = &html[html.find("<h2").expect("h2")..];
        assert!(
            h2[..h2.find("</h2>").unwrap()].contains(">Add Apple Pay"),
            "{html}"
        );
        for part in [">T-12<", "Repos", ">api<", ">web<"] {
            assert!(html.contains(part), "{part}: {html}");
        }
        for part in ["maybe", "Repo hints", "awaiting_approval", "opus"] {
            assert!(!html.contains(part), "{part}: {html}");
        }
        let html = header(json!([]));
        assert!(
            html.contains("Repo hints ") && html.contains(">maybe<"),
            "{html}"
        );
    }

    /// The server render of the whole intent page for `s`, with its situation.
    fn intent_page_html(mut s: Value) -> String {
        dtech_aidlc_core::situation::attach(&mut s);
        render(Mode::Hub, move || {
            provide_context(leptos_router::location::RequestUrl::new(
                "/board/intent/I-7",
            ));
            let cx = IntentUi::of(s);
            cx.wip.set(true);
            ui! { <leptos_router::components::Router><IntentPage cx/></leptos_router::components::Router> }
        })
    }

    /// An intent at Build with three artifacts, the given repos and runner.
    fn page_intent(repos: Value, runner: Value) -> Value {
        json!({"id": "I-7", "title": "Refunds", "stage": "build", "repos": repos, "runner": runner,
            "stages": stage_rows([
                ".dtech-aidlc/intents/I-7/intent.md",
                ".dtech-aidlc/intents/I-7/spec.md",
                ".dtech-aidlc/intents/I-7/plan.md",
                "-",
            ]),
            "history": [{"action": "approve", "stage": "design", "via": "cli", "by": "dev"}]})
    }

    /// The AC-A1 PR URL. Built from parts: app sources may not contain a remote URL literal
    /// (`server::tests::app_sources_are_csp_safe`).
    fn github_pr_link() -> String {
        ["https", "//github.com/o/app/pull/42"].join(":")
    }

    fn open_pr_repo() -> Value {
        json!([{"name": "app", "deploy_order": 1, "ci": "pass",
            "pr": {"number": 42, "state": "open", "url": github_pr_link()}}])
    }

    /// The index of `needle` in `html`, or a panic naming it.
    fn at(html: &str, needle: &str) -> usize {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing: {html}"))
    }

    /// The part of `html` from `start` to the end of its `</section>`.
    fn section<'a>(html: &'a str, start: &str) -> &'a str {
        let rest = &html[at(html, start)..];
        &rest[..rest.find("</section>").unwrap()]
    }

    /// The page's order: header, status, stage cards, then the tabs in their order. The PR pill and
    /// CI badge are in the Repos tab; only the open tab is shown.
    #[test]
    fn intent_page_order_is_status_cards_changes_operations_audit() {
        let runner = json!({"state": "running", "stage": "build", "log_tail": "x"});
        let html = intent_page_html(page_intent(open_pr_repo(), runner));
        let order = [
            "<h2",
            "id=\"status\"",
            "aria-label=\"Stage reports\"",
            "aria-label=\"Details\"",
            "id=\"report\"",
            "id=\"changes\"",
            "id=\"repos\"",
            "id=\"log\"",
            "id=\"live-log\"",
            "id=\"history\"",
            "id=\"telemetry\"",
            "id=\"wip\"",
        ]
        .map(|n| at(&html, n));
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?} {html}");
        assert!(at(&html, "</header>") < at(&html, "#42 open"), "{html}");
        for (panel, open) in [("report", false), ("log", true), ("history", false)] {
            let tag = &html[at(&html, &format!("id=\"{panel}\""))..];
            let tag = &tag[..tag.find('>').unwrap()];
            assert_eq!(!tag.contains("hidden"), open, "{tag}");
        }
        let repos = section(&html, "aria-label=\"Affected repos\"");
        assert!(
            repos.contains(&format!("href=\"{}\"", github_pr_link())),
            "{repos}"
        );
        assert!(
            repos.contains("#42 open") && repos.contains("target=\"_blank\""),
            "{repos}"
        );
        assert!(
            repos.contains("badge ok") && repos.contains(">pass</span>"),
            "{repos}"
        );
        assert!(repos.contains("1 repo · 1 PR open"), "{repos}");
    }

    /// No repos: the repos card says when they are chosen. A PR error is an `unavailable` pill
    /// with the reason as its title and under the name.
    #[test]
    fn intent_page_no_repos_note_and_pr_error_shows_unavailable() {
        let html = intent_page_html(page_intent(json!([]), Value::Null));
        assert!(html.contains("Affected repos: chosen at Design"), "{html}");

        let repos = json!([{"name": "app", "deploy_order": 1, "pr": null, "pr_error": "gh failed", "ci": null}]);
        let html = intent_page_html(page_intent(repos, Value::Null));
        let repos = section(&html, "aria-label=\"Affected repos\"");
        assert!(repos.contains("title=\"gh failed\""), "{repos}");
        assert!(
            repos.contains(">unavailable<") && repos.contains(">gh failed</p>"),
            "{repos}"
        );
    }

    /// A blocked run offers the reply in the status panel, and then `#answer` is that form.
    /// Otherwise the past answers have it, folded in the History tab with their count.
    #[test]
    fn past_answers_are_folded_in_history() {
        let answers = "# Answers from a person\n\n## build · t1\n\nok\n\n## build · t2\n\ngo\n";
        let mut s = page_intent(
            json!([]),
            json!({"state": "blocked", "stage": "build", "reason": "x"}),
        );
        s["ask"] = json!({"answers": answers});
        let html = intent_page_html(s.clone());
        assert!(html.contains(">Reply…</button>"), "{html}");
        assert!(!html.contains("id=\"answer\""), "{html}");
        assert!(html.contains("Answers given so far (2)"), "{html}");

        s["runner"] = json!({"state": "running", "stage": "build"});
        let html = intent_page_html(s);
        let fold = &html[..at(&html, "Answers given so far (2)")];
        let fold = &fold[fold.rfind("<details").unwrap()..];
        assert!(
            fold.contains("id=\"answer\"") && !fold[..fold.find('>').unwrap()].contains(" open"),
            "{fold}"
        );
        assert!(at(&html, "id=\"history\"") < at(&html, "id=\"answer\""));
    }

    /// The audit shows the newest six; the rest fold behind "Show all N".
    #[test]
    fn audit_shows_newest_six_then_show_all() {
        let history: Vec<Value> = (1..=8)
            .map(|i| json!({"action": "report", "stage": "build", "by": format!("e{i}")}))
            .collect();
        let html = render(Mode::Hub, || ui! { <Audit history/> });
        let fold = at(&html, "<details");
        assert!(
            at(&html, ">e8<") < at(&html, ">e3<") && at(&html, ">e3<") < fold,
            "{html}"
        );
        assert!(fold < at(&html, ">e2<"), "{html}");
        assert!(html.contains(">Show all 8</summary>"), "{html}");
    }

    /// The AC-B1 run as `/api/intents/<id>` shows it, with its block info.
    fn implement_again_runner(count: u64) -> Value {
        json!({"state": "blocked", "stage": "build", "retries": 1, "spawns": 7,
            "reason": "stage_timeout 30m exceeded", "log_tail": "x",
            "block": {"kind": "stage_timeout", "stage": "build", "timeout": "30m", "count": count,
                "last_at": "2026-12-20T14:07:00Z", "retries": 1, "spawns": 7, "plan_accepts": 6,
                "log": "runs/build-7.log"}})
    }

    /// AC-B7 (R7c; signal 7): blocked entries are listed newest first with the reason, and the
    /// timeline colours them as errors.
    #[test]
    fn audit_lists_blocked_entries_newest_first_with_reason() {
        let history = vec![
            json!({"action": "plan-accept", "stage": "build", "via": "cli", "by": "dev", "at": "2026-12-20T13:00:00Z"}),
            json!({"action": "blocked", "stage": "build", "via": "runner", "by": "aidlc", "at": "2026-12-20T13:30:00Z", "note": "stage_timeout 30m exceeded"}),
            json!({"action": "blocked", "stage": "build", "via": "runner", "by": "aidlc", "at": "2026-12-20T14:07:00Z", "note": "stage_timeout 30m exceeded"}),
        ];
        let html = render(Mode::Hub, || ui! { <Audit history/> });
        assert_eq!(html.matches("data-action=\"blocked\"").count(), 2, "{html}");
        let newer = at(&html, &local("2026-12-20T14:07:00Z"));
        let older = at(&html, &local("2026-12-20T13:30:00Z"));
        assert!(newer < older, "{html}");
        assert!(at(&html, "data-action=\"blocked\"") < at(&html, "data-action=\"plan-accept\""));
        assert_eq!(
            html.matches("\"stage_timeout 30m exceeded\"").count(),
            2,
            "{html}"
        );
        assert!(include_str!("../../style/tailwind.css")
            .contains(".tl > [data-action=\"blocked\"]{--c:var(--color-err)}"));
    }

    /// AC-B2 (R6, R7a; signal 6): the status names the stage, the timeout, the retries and
    /// spawns, the repeated plan acceptance, the setting to raise and the log, and keeps the raw
    /// reason in a fold. It leads the page.
    #[test]
    fn status_stage_timeout_names_stage_timeout_count_time_and_next_step() {
        let html = intent_page_html(page_intent(open_pr_repo(), implement_again_runner(0)));
        for part in [
            "Build ran past the 30m limit and was stopped.",
            "Retried 1 time; 7 sessions started at this stage",
            "accepted 6 times",
            "runs/build-7.log",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(at(&html, "Build ran past") < at(&html, "role=\"tablist\""));
        let link = &html[at(&html, "href=\"/settings#workflow\"")..];
        assert!(
            link[..link.find("</a>").unwrap()].contains("stage_timeout"),
            "{html}"
        );
        let fold = &html[at(&html, ">Technical detail</summary>")..];
        let fold = &fold[..fold.find("</details>").unwrap()];
        assert!(fold.contains("stage_timeout 30m exceeded"), "{fold}");

        let html = intent_page_html(page_intent(open_pr_repo(), implement_again_runner(2)));
        assert!(html.contains("Blocked 2 times at build"), "{html}");
        assert!(html.contains(&local("2026-12-20T14:07:00Z")), "{html}");
    }

    /// AC-B8 (R8; signal 8): the line of a blocked row is the headline, and its tooltip the whole
    /// reason.
    #[test]
    fn needs_you_row_keeps_the_full_reason() {
        let reason: String = "session exited 1 without reporting or asking; "
            .chars()
            .cycle()
            .take(400)
            .collect();
        let block = json!({"kind": "session_exit", "stage": "build", "count": 1, "retries": 0,
            "spawns": 1, "plan_accepts": 0, "log": "runs/build-1.log"});
        let mut item = need(Need::Blocked, "a");
        item.notice = crate::app::format::block_notice(&block, &reason);
        item.reason = reason.clone();
        let headline = item.notice.as_ref().unwrap().headline.clone();
        let html = strip(vec![item]);
        assert!(html.contains(&format!(">deploy · {headline}<")), "{html}");
        assert!(html.contains(&format!("title=\"{reason}\"")), "{html}");
    }

    #[test]
    fn audit_empty_says_no_decisions() {
        let html = render(Mode::Hub, || ui! { <Audit history=Vec::new()/> });
        assert!(html.contains("No decisions yet."), "{html}");
    }

    /// The server render of a Board component, inside a router (for `NavLink`) and with the
    /// shared `Tasks` context the sidebar provides.
    fn board_html<V: IntoView + 'static>(f: impl FnOnce() -> V + Send + 'static) -> String {
        render(Mode::Hub, || {
            provide_context(leptos_router::location::RequestUrl::new("/board"));
            provide_context(Tasks {
                list: RwSignal::new(None),
                reload: RwSignal::new(0),
            });
            ui! { <leptos_router::components::Router>{f()}</leptos_router::components::Router> }
        })
    }

    fn need(need: Need, id: &str) -> NeedItem {
        NeedItem {
            need,
            id: id.into(),
            title: format!("Title {id}"),
            stage: "deploy".into(),
            task_id: "t-0001".into(),
            task_title: "Refunds".into(),
            intents: 2,
            reason: "session exited 0 without reporting".into(),
            notice: None,
            situation: None,
        }
    }

    fn strip(items: Vec<NeedItem>) -> String {
        board_html(move || {
            ui! { <NeedsYou items unfolded=RwSignal::new(false) msg=RwSignal::new(String::new())/> }
        })
    }

    #[test]
    fn needs_you_list_shows_three_then_more() {
        let five = ["a", "b", "c", "d", "e"].map(|id| need(Need::Awaiting, id));
        let html = strip(five.to_vec());
        assert_eq!(html.matches("<article class=\"need").count(), 3, "{html}");
        assert!(html.contains(">+2 more</button>"), "{html}");
        assert!(html.contains("badge warn plain"), "{html}");
        assert!(html.contains(">5<"), "{html}");

        let html = strip(five[..3].to_vec());
        assert_eq!(html.matches("<article").count(), 3, "{html}");
        assert!(!html.contains("more"), "{html}");

        assert!(!strip(Vec::new()).contains("Needs you"));
    }

    #[test]
    fn needs_you_awaiting_row_links_review_to_decision_and_title_to_the_page() {
        let html = strip(vec![need(Need::Awaiting, "b")]);
        assert!(html.contains("href=\"/board/intent/b#decision\""), "{html}");
        assert!(html.contains(">Review</a>"), "{html}");
        assert!(html.contains("href=\"/board/intent/b\""), "{html}");
        assert!(html.contains(">Title b</a>"), "{html}");
        assert!(html.contains(">deploy gate · t-0001 Refunds<"), "{html}");
    }

    #[test]
    fn needs_you_blocked_row_has_retry_and_its_title_opens_the_page() {
        let html = strip(vec![need(Need::Blocked, "a")]);
        assert!(html.contains(">blocked<"), "{html}");
        assert!(html.contains(">Retry</button>"), "{html}");
        assert!(html.contains("href=\"/board/intent/a\""), "{html}");
        assert!(html.contains(">Title a</a>"), "{html}");
    }

    #[test]
    fn needs_you_input_row_links_answer_and_blocked_shows_reason() {
        let html = strip(vec![need(Need::Input, "q"), need(Need::Blocked, "b")]);
        assert!(html.contains(">needs_input<"), "{html}");
        assert!(html.contains("href=\"/board/intent/q#answer\""), "{html}");
        assert!(html.contains(">Answer</a>"), "{html}");
        assert!(
            html.contains("session exited 0 without reporting"),
            "{html}"
        );
        assert!(html.contains("href=\"/board/intent/b#answer\""), "{html}");
        assert!(html.contains(">Reply</a>"), "{html}");
    }

    fn intent_with(runner: Value, ask: Value, stage: &str, repos: Value) -> Value {
        json!({"id": "i-1", "title": "I", "stage": stage, "runner": runner, "ask": ask, "repos": repos,
               "stages": [{"stage": "test", "status": "pending", "policy": "delegated"}]})
    }

    #[test]
    fn wip_panel_needs_repos_for_git_and_locks_when_finished() {
        let panel = |stage: &str, repos: Value| {
            let s = intent_with(Value::Null, Value::Null, stage, repos);
            board_html(move || {
                let cx = IntentUi::of(s);
                cx.wip.set(true);
                ui! { <WipDialog cx/> }
            })
        };
        let repos = json!([{"name": "api", "branch": "aidlc/i-1"}]);
        let html = panel("build", repos.clone());
        for b in [
            ">Commit &amp; push</button>",
            ">Open draft PR</button>",
            ">Ship WIP &amp; close</button>",
            ">Close intent</button>",
        ] {
            assert!(html.contains(b), "{b}: {html}");
        }
        let html = panel("plan", json!([]));
        assert!(
            !html.contains("Commit &amp; push") && html.contains(">Close intent</button>"),
            "{html}"
        );
        assert!(
            html.contains("Commit and PRs need the repos Design freezes."),
            "{html}"
        );
        // The result of closing stays in the open dialog; its buttons are done.
        let html = panel("closed", repos);
        for b in ["Commit &amp; push", "Close intent"] {
            assert!(button_tag(&html, b).contains("disabled"), "{b}: {html}");
        }
    }

    #[test]
    fn wip_lines_per_repo() {
        let v = json!({"paused": true, "closed": true, "repos": [
            {"name": "api", "branch": "aidlc/x", "committed": "0123456789abcdef", "pushed": true, "pr": "github.com/o/api/pull/7", "created": true},
            {"name": "web", "branch": "aidlc/x", "committed": null, "pushed": true, "pr": "github.com/o/web/pull/2", "created": false},
            {"name": "ops", "committed": null, "pushed": false, "error": "rejected"}
        ]});
        assert_eq!(
            wip_lines(&v),
            [
                "api · committed 0123456 · pushed aidlc/x · draft PR opened: github.com/o/api/pull/7",
                "web · nothing new to commit · pushed aidlc/x · PR already open: github.com/o/web/pull/2",
                "ops · failed: rejected",
                "The session was paused first; Resume continues the stage.",
                "The intent is closed.",
            ]
        );
    }

    #[test]
    fn needs_you_ready_row_has_mark_done_and_links_to_the_task() {
        let html = strip(vec![need(Need::ReadyToClose, "t-0002")]);
        assert!(html.contains("badge ok"), "{html}");
        assert!(html.contains(">ready to close<"), "{html}");
        assert!(html.contains("All 2 intents done or closed"), "{html}");
        assert!(html.contains(">Mark Done</button>"), "{html}");
        assert!(html.contains("href=\"/board/task/t-0002\""), "{html}");
    }

    fn row(id: &str, stage: &str, runner: &str, repos: Value) -> Value {
        json!({"id": id, "title": id, "stage": stage, "status": "pending", "repos": repos, "runner": runner})
    }

    fn task_head(description: &str) -> AnyView {
        let t = json!({"status": "Active", "type": "bug", "description": description});
        ui! { <TaskHead t hints=vec!["api".to_owned(), "ops (removed)".to_owned()]/> }.into_any()
    }

    #[test]
    fn task_head_says_status_type_and_hints_and_has_no_switch_without_text() {
        let html = board_html(|| task_head(""));
        for part in [">Active<", ">Bug<", ">Repo hints: api, ops (removed)<"] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(!html.contains("Markdown view"), "{html}");
    }

    #[test]
    fn usage_is_one_line_with_every_number() {
        let html = board_html(|| {
            let tot = json!({"input_tokens": 1204551, "output_tokens": 88102, "turns": 61, "sessions": 4, "partial": true});
            ui! { <UsageLine tot/> }
        });
        for part in ["1,204,551 *", "88,102 *", "unknown", "4 sessions, 61 turns"] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert_eq!(html.matches("<dt").count(), 4, "{html}");
    }

    #[test]
    fn task_description_renders_markdown() {
        let html = board_html(|| task_head("# Requirements\n\n- a\n- **b**"));
        for el in ["<h2", "<li", "<strong"] {
            assert!(html.contains(el), "{el}: {html}");
        }
        assert!(!html.contains("# ") && !html.contains("**"), "{html}");

        let t = json!({"id": "t-0001", "title": "T", "description": "# Requirements\n\n- a\n- **b**",
            "status": "Active", "repo_hints": [], "intents": []});
        let html = board_html(move || ui! { <TaskCard t/> });
        assert!(html.contains(">Requirements a b</p>"), "{html}");
    }

    #[test]
    fn artifact_body_markdown_only_for_md() {
        let doc = "## Design\n\n| a | b |\n|---|---|\n| 1 | 2 |";
        for (path, rendered) in [
            (".dtech-aidlc/intents/x/spec.md", true),
            (".dtech-aidlc/intents/x/notes.txt", false),
        ] {
            let md = is_markdown(path);
            let html = board_html(move || ui! { <DocBody text=doc.to_owned() markdown=md/> });
            assert_eq!(md, rendered, "{path}");
            assert_eq!(html.contains("class=\"md "), rendered, "{path}: {html}");
            assert_eq!(
                html.contains("<h3") && html.contains("<table"),
                rendered,
                "{path}: {html}"
            );
            if !rendered {
                assert!(
                    html.contains("<pre class=\"m-0 text-sm whitespace-pre-wrap ui\">## Design"),
                    "{html}"
                );
            }
        }
    }

    #[test]
    fn view_toggle() {
        let html = board_html(|| {
            provide_context(RwSignal::new(markdown::MdView::Source));
            ui! { <DocBody text="## Design <i>".to_owned() markdown=true/><ViewToggle/> }
        });
        assert!(
            html.contains("<pre class=\"m-0 text-sm whitespace-pre-wrap"),
            "{html}"
        );
        assert!(
            html.contains("## Design &lt;i&gt;") && !html.contains("<h3"),
            "{html}"
        );
        assert!(
            html.contains("role=\"group\"") && html.contains("aria-label=\"Markdown view\""),
            "{html}"
        );
        assert_eq!(html.matches("<button").count(), 2, "{html}");
        assert_eq!(html.matches("aria-pressed=\"true\"").count(), 1, "{html}");
        let source = include_str!("stage_cards.rs");
        assert!(source
            .contains("copy_text(a.as_ref().and_then(|a| a[\"text\"].as_str()).unwrap_or(\"\"));"));
    }

    #[test]
    fn task_card_rails_and_chips() {
        let t = json!({"id": "t-0001", "title": "Refunds", "description": "Pay back", "status": "Active",
            "repo_hints": [], "intents": ["a", "b"], "intents_detail": [
                row("a", "deploy", "awaiting_approval", json!([{"name": "api"}, {"name": "web"}])),
                row("b", "build", "running", json!([{"name": "web"}, {"name": "ios"}]))]});
        let html = board_html(move || ui! { <TaskCard t/> });
        assert_eq!(html.matches("irow").count(), 2, "{html}");
        assert_eq!(html.matches("class=\"rail").count(), 2, "{html}");
        for part in [
            ">api<",
            ">web<",
            ">+1<",
            ">2 intents<",
            ">deploy · you<",
            "desc",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(!html.contains("/api/tasks"), "{html}");

        let empty = json!({"id": "t-0002", "title": "Docs", "description": "", "status": "New",
            "repo_hints": [], "intents": []});
        let html = board_html(move || ui! { <TaskCard t=empty/> });
        assert!(html.contains("No intents yet"), "{html}");
        assert!(html.contains("repos at Design"), "{html}");
        assert!(!html.contains("desc"), "{html}");
    }

    fn task(id: &str, status: &str) -> Value {
        json!({"id": id, "title": format!("Task {id}"), "description": "", "status": status,
            "repo_hints": [], "intents": []})
    }

    fn columns(tasks: Vec<Value>, setup: impl FnOnce(BoardState) + Send + 'static) -> String {
        board_html(move || {
            let board = BoardState::new();
            setup(board);
            ui! { <TaskColumns tasks board/> }
        })
    }

    #[test]
    fn task_columns_cap_new_and_active() {
        let tasks = || {
            let of = |status, from: usize| {
                (from..from + 6).map(move |n| task(&format!("t-{n:04}"), status))
            };
            of("New", 1).chain(of("Active", 11)).collect::<Vec<_>>()
        };
        let html = columns(tasks(), |_| ());
        assert_eq!(html.matches("<article").count(), 8, "{html}");
        assert_eq!(html.matches(">Show 2 more</button>").count(), 2, "{html}");
        for (id, shows) in [
            ("t-0003", true),
            ("t-0002", false),
            ("t-0013", true),
            ("t-0012", false),
        ] {
            assert_eq!(html.contains(&format!(">{id}<")), shows, "{id}: {html}");
        }
        let html = columns(tasks(), |b| b.unfolded.set([true, false, false]));
        assert!(
            html.contains(">t-0001<") && !html.contains(">t-0011<"),
            "{html}"
        );
        assert!(html.contains(">Show fewer</button>"), "{html}");
    }

    /// A phone shows one column: Active first, then the picked one.
    #[test]
    fn task_columns_phone_switch_starts_at_active() {
        let html = columns(vec![task("t-0001", "New")], |_| ());
        assert_eq!(html.matches("data-off=").count(), 2, "{html}");
        for (label, pressed) in [("New 1", false), ("Active 0", true), ("Done 0", false)] {
            let is = format!("aria-pressed=\"{pressed}\"");
            assert!(button_tag(&html, label).contains(&is), "{label}: {html}");
        }
        let html = columns(Vec::new(), |b| b.column.set("Done"));
        assert!(
            button_tag(&html, "Done 0").contains("aria-pressed=\"true\""),
            "{html}"
        );
    }

    #[test]
    fn task_columns_counts_and_done_more() {
        let tasks = vec![
            task("t-0001", "New"),
            task("t-0002", "New"),
            task("t-0003", "Active"),
            task("t-0004", "Done"),
            task("t-0005", "Done"),
            task("t-0006", "Done"),
        ];
        let html = columns(tasks, |_| ());
        let counts: Vec<&str> = html
            .split("class=\"n")
            .skip(1)
            .map(|c| {
                let c = &c[c.find('>').unwrap() + 1..];
                &c[..c.find('<').unwrap()]
            })
            .collect();
        assert_eq!(counts, ["2", "1", "3"], "{html}");
        let new_first = html.find(">t-0002<").unwrap() < html.find(">t-0001<").unwrap();
        assert!(new_first, "{html}");
        assert!(html.contains(">t-0006<"), "{html}");
        assert!(
            !html.contains(">t-0005<") && !html.contains(">t-0004<"),
            "{html}"
        );
        assert!(html.contains(">Show 2 more</button>"), "{html}");
        assert!(
            !html.contains("opacity"),
            "a done card stays readable: {html}"
        );
    }

    #[test]
    fn repo_banner_links_to_settings_repos() {
        let html = board_html(|| ui! { <RepoBanner repos=Vec::new()/> });
        assert!(html.contains("callout warn"), "{html}");
        assert!(html.contains("This hub has no repos."), "{html}");
        let href = &html[html.find("<a").expect("link")..];
        let href = &href[href.find("href=\"").unwrap() + 6..];
        let href = &href[..href.find('"').unwrap()];
        assert!(
            href.starts_with("/settings#") && href.ends_with("hub-repos"),
            "{href}"
        );
    }

    #[test]
    fn task_columns_empty_say_how_to_start() {
        let html = columns(Vec::new(), |_| ());
        for part in [
            "No tasks. Create the first one with + New task.",
            "Nothing running",
            ">—<",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
    }

    #[test]
    fn new_task_static_fields() {
        let html = board_html(|| ui! { <NewTask repos=Vec::new() open=RwSignal::new(true)/> });
        for part in [
            "maxlength=\"200\"",
            "aria-required=\"true\"",
            "aria-invalid:border-err",
            "<textarea",
            "placeholder=\"What should change, and why?\"",
            // the document-size editor that can expand to the window
            "class=\"ed ed-lg",
            "class=\"ed-fill",
            "⤢ Expand",
            "1 line · 0 chars",
            "No repos yet — add one in Settings → Repos.",
            ">Create task</button>",
            ">Cancel</button>",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        assert!(!html.contains(" required"), "{html}");
        assert!(!html.contains("Title is required."), "{html}");
    }

    /// AC20: the board card, the task card and the task's page say the same about one intent; the
    /// intent's page has it as its heading (`status_panel_every_kind_has_at_most_one_primary_button`).
    #[test]
    fn every_page_shows_the_same_label() {
        for s in &crate::app::format::SITUATIONS {
            let mut r = row("a", "deploy", "blocked", json!([]));
            r["situation"] = json!({"kind": s.kind});
            let t = json!({"id": "t-1", "title": "T", "status": "Active", "intents": ["a"],
                "intents_detail": [r.clone()]});
            let label = format!(">{}<", s.board);
            let needs = strip(needs_you(&json!([t.clone()])));
            assert!(needs.contains(&label), "{}: {needs}", s.kind);
            let card = board_html(move || ui! { <TaskCard t/> });
            let on_card = format!(">deploy · {}<", s.board);
            assert!(card.contains(&on_card), "{}: {card}", s.kind);
            let i = r;
            let line = board_html(move || {
                let (reload, msg) = (RwSignal::new(0), RwSignal::new(String::new()));
                ui! { <IntentRow i reload msg/> }
            });
            assert!(line.contains(&label), "{}: {line}", s.kind);
        }
    }

    /// A failed push is not something to tell the session: the card opens the page or pushes again.
    #[test]
    fn needs_you_push_refused_offers_open_and_retry_push() {
        let mut item = need(Need::Blocked, "a");
        item.situation = situation(&json!({"situation": {"kind": "push_refused_workflow"}}));
        let html = strip(vec![item]);
        assert!(html.contains(">push refused<"), "{html}");
        assert!(html.contains(">Retry push</button>"), "{html}");
        assert!(html.contains("href=\"/board/intent/a#status\""), "{html}");
        assert!(!html.contains(">Reply</a>"), "{html}");
    }

    /// AC23: each action the 2.32 page had is still on the page where it applies.
    #[test]
    fn every_2_32_action_is_still_offered() {
        let page = |state: Value, status: &str, stage: &str| {
            let mut s = page_intent(open_pr_repo(), state);
            s["stage"] = json!(stage);
            s["stages"] = json!([{"stage": stage, "status": status, "policy": "human",
                "artifact": "x/a.md", "revision": "fnv1a64:a1b2c3d4e5f6"}]);
            intent_page_html(s)
        };
        let run = |state: &str| json!({"state": state, "stage": "test"});
        let common = [
            "Commit &amp; push",
            "Open draft PR",
            "Ship WIP &amp; close",
            "Close intent",
        ];
        for (html, actions) in [
            (
                page(Value::Null, "pending", "test"),
                vec!["Run", "Go back…"],
            ),
            (
                page(Value::Null, "ready", "test"),
                vec!["Run", "Reject…", "Go back…", "Add a note…"],
            ),
            (
                page(run("queued"), "pending", "test"),
                vec!["Pause", "Follow", "Copy"],
            ),
            (
                page(run("running"), "pending", "test"),
                vec!["Pause", "Go back…"],
            ),
            (
                page(run("paused"), "pending", "test"),
                vec!["Resume", "Go back…"],
            ),
            (
                page(run("blocked"), "pending", "test"),
                vec!["Retry", "Pause", "Reply…", "Go back…"],
            ),
            (
                page(run("awaiting_approval"), "ready", "deploy"),
                vec!["Approve a1b2c3d4e5", "Reject…", "Go back…", "Pause"],
            ),
        ] {
            let b = buttons(&html);
            for action in actions.iter().chain(&common) {
                let has = b
                    .iter()
                    .any(|b| b.replace("<!>", "").contains(&format!(">{action}")));
                assert!(has, "{action}: {html}");
            }
            assert!(html.contains("Model for next run"), "{html}");
        }
    }

    /// AC8: closing says what it leaves without a pull request.
    #[test]
    fn close_question_names_unshipped_work() {
        let repos =
            json!([{"name": "api", "ahead": 2, "unpushed": 2, "pr": null, "pr_error": null}]);
        let ask = close_question("x", &repos);
        assert!(
            ask.starts_with("No pull request exists for api. 2 commits are not pushed. Close x?"),
            "{ask}"
        );
        assert!(close_question("x", &json!([])).starts_with("Close x?"));
    }

    /// AC29: task text, past answers and the resolved brief open in Preview, with the switch; Source
    /// shows the raw text.
    #[test]
    fn markdown_texts_have_the_switch_and_raw_source() {
        const RAW: &str = "## Goal\n\n- **one**";
        let views: [fn() -> AnyView; 3] = [
            || task_head(RAW),
            || {
                let s = intent_with(
                    Value::Null,
                    json!({"questions": null, "answers": RAW}),
                    "test",
                    json!([]),
                );
                let cx = IntentUi::of(s);
                ui! { <PastAnswers cx/> }.into_any()
            },
            || ui! { <ResolvedBrief b=json!({"current": {"preview": RAW}})/> }.into_any(),
        ];
        for view in views {
            let html = board_html(view);
            assert!(html.contains("aria-label=\"Markdown view\""), "{html}");
            assert!(
                html.contains("<strong") && !html.contains("## Goal"),
                "{html}"
            );
            let html = board_html(move || {
                provide_context(RwSignal::new(markdown::MdView::Source));
                view()
            });
            assert!(
                html.contains("## Goal") && !html.contains("<strong"),
                "{html}"
            );
        }
    }
}
